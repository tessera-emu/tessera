//! The CD-ROM controller: its four registers (each with four meanings, by
//! the index), the command, parameter, response and data FIFOs, and the
//! commands a BIOS and games use to find their way around a disc and read
//! it (psx-spx's "CDROM Controller").
//!
//! Each command answers with interrupt 3 and, for those that take a
//! while, interrupt 2 later; reading delivers each sector with interrupt 1.
//! Only one interrupt is up at a time: the next waits until the CPU
//! acknowledges it. The times are round figures near DuckStation's, not
//! measured (docs/systems/psx/plan.md, step 3).
//!
//! CD audio (Play) and XA audio (ADPCM sectors interleaved with data,
//! played while XA is on) go to the sound chip at 44.1 kHz, through
//! [`Cdrom::audio`].
//!
//! Changing discs opens the lid ([`Cdrom::take`]) and closes it on the
//! next ([`Cdrom::insert`]).
//!
//! Play reports where it is every ten sectors when the mode asks, and
//! pauses at the end of its track.
//!
//! The drive's volume matrix mixes each side of its audio from both
//! (mono, swapped or quieter), applied when the game says, and XA can be
//! muted on its own.
//!
//! The drive reports where the head is from each sector's subchannel Q,
//! and keeps the last it could read when one fails its check: LibCrypt's
//! protection, which games test with GetlocP ([`Disc::subq_damaged`]).

use std::collections::VecDeque;
use tessera_core::disc::{SECTOR_BYTES, msf, sector_at};
use tessera_core::{Disc, Track, TrackKind};

/// CPU cycles from a command to its first answer.
const ACK: u32 = 25_000;
/// A sector's time at normal speed: the CPU clock over 75.
const SECTOR: u32 = 33_868_800 / 75;
const SEEK: u32 = 150_000;

/// Interrupt numbers, as the flag register has them.
const INT_DATA: u8 = 1;
const INT_COMPLETE: u8 = 2;
const INT_ACK: u8 = 3;
/// Play reached the end of its track (auto pause).
const INT_END: u8 = 4;
const INT_ERROR: u8 = 5;

mod stat {
    pub const ERROR: u8 = 1 << 0;
    pub const MOTOR: u8 = 1 << 1;
    pub const SHELL_OPEN: u8 = 1 << 4;
    pub const READING: u8 = 1 << 5;
    pub const SEEKING: u8 = 1 << 6;
    pub const PLAYING: u8 = 1 << 7;
}

/// An interrupt waiting to be raised: after `delay` more cycles, once the
/// one before is acknowledged.
#[derive(Debug, Clone, Default)]
struct Answer {
    delay: u32,
    int: u8,
    bytes: Vec<u8>,
}

pub struct Cdrom {
    disc: Option<Box<dyn Disc>>,
    index: u8,
    params: VecDeque<u8>,
    response: VecDeque<u8>,
    data: VecDeque<u8>,
    int_enable: u8,
    int_flag: u8,
    /// A command is waiting for its first answer.
    busy: bool,
    answers: VecDeque<Answer>,
    stat: u8,
    mode: u8,
    filter: (u8, u8),
    /// Where Setloc pointed, not yet sought.
    target: Option<u32>,
    /// The next sector to read.
    position: u32,
    reading: bool,
    /// Cycles until a read starts, once its seek is done. Apart from the
    /// answers: games poll GetStat while the head seeks, and that mustn't
    /// call the read off.
    read_after: Option<u32>,
    /// Playing CD audio from `position`.
    playing: bool,
    /// Mute and Demute (0Bh, 0Ch): no sound to the sound chip.
    muted: bool,
    /// The volume matrix in use, left to left, left to right, right to
    /// right and right to left (ATV0-3; 80h is full), and as written, until
    /// the game applies it.
    volume: [u8; 4],
    volume_next: [u8; 4],
    /// XA muted on its own (ADPCTL bit 0).
    xa_muted: bool,
    xa: Xa,
    /// Sound for the sound chip, stereo at 44.1 kHz.
    pub audio: VecDeque<(i16, i16)>,
    /// Cycles to the next sector while reading.
    sector_wait: u32,
    sector: Box<[u8; SECTOR_BYTES]>,
    /// A sector read while an interrupt was still up, raised once it's
    /// acknowledged.
    sector_waiting: bool,
    /// The last sector read whose subchannel Q could be: GetlocP's answer
    /// when the one just read can't be (LibCrypt).
    subq_at: u32,
    /// Commands and the interrupts they raise to stderr, for finding out
    /// what a stuck game waits for (`psx_picture`'s `TESSERA_CD_TRACE`).
    pub trace: bool,
}

impl Default for Cdrom {
    fn default() -> Self {
        Self::new()
    }
}

impl Cdrom {
    pub fn new() -> Self {
        Self {
            disc: None,
            index: 0,
            params: VecDeque::new(),
            response: VecDeque::new(),
            data: VecDeque::new(),
            int_enable: 0,
            int_flag: 0,
            busy: false,
            answers: VecDeque::new(),
            stat: stat::SHELL_OPEN,
            mode: 0,
            filter: (0, 0),
            target: None,
            position: 0,
            reading: false,
            read_after: None,
            playing: false,
            muted: false,
            volume: [0x80, 0, 0x80, 0],
            volume_next: [0x80, 0, 0x80, 0],
            xa_muted: false,
            xa: Xa::default(),
            audio: VecDeque::new(),
            sector_wait: 0,
            sector: Box::new([0; SECTOR_BYTES]),
            sector_waiting: false,
            subq_at: 0,
            trace: false,
        }
    }

    /// Put a disc in (or take it out), lid closed, motor running.
    pub fn insert(&mut self, disc: Option<Box<dyn Disc>>) {
        self.stat = if disc.is_some() {
            stat::MOTOR
        } else {
            stat::SHELL_OPEN
        };
        self.disc = disc;
        self.reading = false;
    }

    /// Open the lid and take the disc out.
    pub fn take(&mut self) -> Option<Box<dyn Disc>> {
        self.stat = stat::SHELL_OPEN;
        self.reading = false;
        self.playing = false;
        self.disc.take()
    }

    /// Put `disc` where the drive's is, changing nothing else: a save
    /// state's drive gets back the disc it had. The one there comes out.
    pub fn swap_disc(&mut self, disc: Option<Box<dyn Disc>>) -> Option<Box<dyn Disc>> {
        std::mem::replace(&mut self.disc, disc)
    }

    /// Whether the interrupt line is up.
    pub fn irq(&self) -> bool {
        self.int_flag & self.int_enable & 0x1F != 0
    }

    // --- Registers ---------------------------------------------------------

    pub fn read(&mut self, reg: u32) -> u8 {
        match (reg & 3, self.index & 1) {
            (0, _) => {
                self.index
                    | (self.params.is_empty() as u8) << 3
                    | ((self.params.len() < 16) as u8) << 4
                    | (!self.response.is_empty() as u8) << 5
                    | (!self.data.is_empty() as u8) << 6
                    | (self.busy as u8) << 7
            }
            (1, _) => self.response.pop_front().unwrap_or(0),
            (2, _) => self.data.pop_front().unwrap_or(0),
            (_, 0) => self.int_enable | 0xE0,
            _ => self.int_flag | 0xE0,
        }
    }

    pub fn write(&mut self, reg: u32, value: u8) {
        match (reg & 3, self.index) {
            (0, _) => self.index = value & 3,
            (1, 0) => self.command(value),
            (2, 0) => {
                if self.params.len() < 16 {
                    self.params.push_back(value);
                }
            }
            (2, 1) => self.int_enable = value & 0x1F,
            (3, 0) => {
                // Request register: bit 7 moves the newest sector into the
                // data FIFO; clear, the FIFO is emptied. While it still
                // holds bytes, asking again keeps them: games read a
                // sector in pieces across two interrupts (Quake II, and
                // Army Men's header first, its data at the next sector).
                if value & 0x80 == 0 {
                    self.data.clear();
                } else if self.data.is_empty() {
                    self.load_data();
                }
            }
            (3, 1) => {
                self.int_flag &= !(value & 0x1F);
                if value & 0x40 != 0 {
                    self.params.clear();
                }
                if self.int_flag == 0 && self.sector_waiting {
                    self.sector_waiting = false;
                    self.raise(INT_DATA, vec![self.stat]);
                }
            }
            // The volume matrix, applied by ADPCTL bit 5 (bit 0 mutes XA).
            (2, 2) => self.volume_next[0] = value,
            (3, 2) => self.volume_next[1] = value,
            (1, 3) => self.volume_next[2] = value,
            (2, 3) => self.volume_next[3] = value,
            (3, 3) => {
                self.xa_muted = value & 1 != 0;
                if value & 0x20 != 0 {
                    self.volume = self.volume_next;
                }
            }
            // The sound map (sectors written by the CPU): not modeled.
            _ => {}
        }
    }

    /// The audio from `from` on through the volume matrix: each side the
    /// sum of both, 80h full, clipped (psx-spx: it saturates up to double,
    /// as here); silent if `mute`.
    fn mix(&mut self, from: usize, mute: bool) {
        let [ll, lr, rr, rl] = self.volume.map(i32::from);
        if !mute && (ll, lr, rr, rl) == (0x80, 0, 0x80, 0) {
            return;
        }
        for s in self.audio.range_mut(from..) {
            let (l, r) = (s.0 as i32, s.1 as i32);
            *s = if mute {
                (0, 0)
            } else {
                (
                    ((l * ll + r * rl) >> 7).clamp(-0x8000, 0x7FFF) as i16,
                    ((l * lr + r * rr) >> 7).clamp(-0x8000, 0x7FFF) as i16,
                )
            };
        }
    }

    /// The data FIFO, as DMA reads it: four bytes a word.
    pub fn dma_word(&mut self) -> u32 {
        u32::from_le_bytes([0; 4].map(|_| self.data.pop_front().unwrap_or(0)))
    }

    /// Cycles until [`Cdrom::tick`] next does something: an answer, the
    /// read starting, a sector. An answer waits for the one before to be
    /// acknowledged, which is a write.
    pub fn next_event(&self) -> u32 {
        let mut next = u32::MAX;
        if let Some(a) = self.answers.front()
            && self.int_flag == 0
        {
            next = a.delay;
        }
        if let Some(wait) = self.read_after {
            next = next.min(wait);
        }
        if self.playing || self.reading {
            next = next.min(self.sector_wait);
        }
        next
    }

    /// Let `cycles` pass: answers come due and sectors are read. The same
    /// however they're split: the first sector's time starts when the
    /// seek ends, and one that comes due early in them is followed by the
    /// next on time.
    pub fn tick(&mut self, cycles: u32) {
        if let Some(a) = self.answers.front_mut() {
            a.delay = a.delay.saturating_sub(cycles);
            if a.delay == 0 && self.int_flag == 0 {
                let a = self.answers.pop_front().unwrap();
                if a.int == INT_ACK || a.int == INT_ERROR {
                    self.busy = false;
                }
                self.raise(a.int, a.bytes);
            }
        }
        // Of them, those since the seek ended.
        let mut since = cycles;
        if let Some(wait) = self.read_after {
            if wait > cycles {
                self.read_after = Some(wait - cycles);
            } else {
                since = cycles - wait;
                self.read_after = None;
                self.stat = (self.stat & !stat::SEEKING) | stat::READING;
                self.reading = true;
                self.sector_wait = self.sector_time();
            }
        }
        if self.playing || self.reading {
            if self.sector_wait > since {
                self.sector_wait -= since;
            } else {
                let late = since - self.sector_wait;
                if self.playing {
                    self.sector_wait = SECTOR.saturating_sub(late).max(1);
                    self.play_sector();
                } else {
                    self.sector_wait = self.sector_time().saturating_sub(late).max(1);
                    self.read_sector();
                }
            }
        }
    }

    // --- Inside ------------------------------------------------------------

    fn raise(&mut self, int: u8, bytes: Vec<u8>) {
        if self.trace && int != INT_DATA {
            eprintln!("cd   int {int} {bytes:02x?}");
        }
        self.int_flag = int;
        self.response = bytes.into();
    }

    fn answer(&mut self, delay: u32, int: u8, bytes: Vec<u8>) {
        self.answers.push_back(Answer {
            delay,
            int,
            bytes,
        });
    }

    fn sector_time(&self) -> u32 {
        if self.mode & 0x80 != 0 {
            SECTOR / 2
        } else {
            SECTOR
        }
    }

    fn read_sector(&mut self) {
        let Some(disc) = &mut self.disc else { return };
        let at = self.position;
        self.position += 1;
        if !disc.subq_damaged(at) {
            self.subq_at = at;
        }
        if disc.read_sector(at, &mut self.sector).is_err() {
            self.reading = false;
            self.stat = (self.stat & !stat::READING) | stat::ERROR;
            self.raise(INT_ERROR, vec![self.stat, 0x04]);
            return;
        }
        // With XA on, XA audio sectors go to the sound chip, not the CPU:
        // those of the file and channel the filter names, if it's on.
        let submode = self.sector[18];
        if self.mode & 0x40 != 0 && self.sector[15] == 2 && submode & 0x44 == 0x44 {
            let wanted = self.mode & 0x08 == 0 || (self.sector[16], self.sector[17]) == self.filter;
            if wanted {
                // Decoded even when muted, so its filter stays in step.
                let from = self.audio.len();
                self.xa.decode(&self.sector, &mut self.audio);
                self.mix(from, self.muted || self.xa_muted);
            }
            return;
        }
        if self.int_flag != 0 {
            self.sector_waiting = true;
        } else {
            self.raise(INT_DATA, vec![self.stat]);
        }
    }

    /// A sector of CD audio: 588 stereo samples.
    fn play_sector(&mut self) {
        let Some(disc) = &mut self.disc else { return };
        let at = self.position;
        self.position += 1;
        if !disc.subq_damaged(at) {
            self.subq_at = at;
        }
        if at >= disc.lead_out() || disc.read_sector(at, &mut self.sector).is_err() {
            self.playing = false;
            self.stat &= !stat::PLAYING;
            return;
        }
        let Some(track) = disc.track_at(at).cloned() else { return };
        let s = |i: usize| i16::from_le_bytes([self.sector[i], self.sector[i + 1]]);
        if track.kind == TrackKind::Audio {
            let from = self.audio.len();
            self.audio
                .extend((0..588).map(|i| (s(4 * i), s(4 * i + 2))));
            self.mix(from, self.muted);
        }
        let s = |i: usize| i16::from_le_bytes([self.sector[i], self.sector[i + 1]]);
        // Reports (mode bit 2): where the head is, every ten sectors, as
        // Mednafen has it: the absolute position, then the track's own
        // (seconds with bit 7 set) when the frame's tens digit is odd; and
        // the loudest sample, of one channel and then the other.
        let (_, second, frame) = msf(at);
        if self.mode & 0x04 != 0 && frame % 10 == 0 && self.int_flag == 0 {
            let right = second & 1 != 0;
            let peak = (0..588)
                .map(|i| s(4 * i + if right { 2 } else { 0 }).unsigned_abs())
                .max()
                .unwrap_or(0)
                .min(0x7FFF);
            let (m, sec, f) = if (frame / 10) & 1 != 0 {
                let rel = at.saturating_sub(track.start);
                let (m, sec, f) = (rel / 75 / 60, rel / 75 % 60, rel % 75);
                (bcd(m as u8), bcd(sec as u8) | 0x80, bcd(f as u8))
            } else {
                let (m, sec, f) = msf(at);
                (bcd(m), bcd(sec), bcd(f))
            };
            let index = u8::from(at >= track.start);
            let hi = (peak >> 8) as u8 | u8::from(right) << 7;
            let report = vec![self.stat, bcd(track.number), index, m, sec, f, peak as u8, hi];
            self.raise(INT_DATA, report);
        }
        // Auto pause (mode bit 1): the end of the track pauses, and says so.
        if self.mode & 0x02 != 0 && at + 1 >= track.end() {
            self.playing = false;
            self.stat &= !stat::PLAYING;
            self.answer(1, INT_END, vec![self.stat]);
        }
    }

    /// The sector's data, or all of it but the sync with mode bit 5.
    fn load_data(&mut self) {
        let (from, len) = if self.mode & 0x20 != 0 {
            (12, 0x924)
        } else if self.sector[15] == 1 {
            (16, 0x800)
        } else {
            (24, 0x800)
        };
        self.data.extend(&self.sector[from..from + len]);
    }

    fn param(&mut self) -> u8 {
        self.params.pop_front().unwrap_or(0)
    }

    fn command(&mut self, cmd: u8) {
        if self.trace {
            eprintln!("cd {cmd:02x} {:02x?} at {}", self.params, self.position);
        }
        self.busy = true;
        // Anything that moves the head or stops ends CD audio.
        if matches!(cmd, 0x06 | 0x08 | 0x09 | 0x0A | 0x15 | 0x16 | 0x1B) {
            self.playing = false;
            self.stat &= !stat::PLAYING;
        }
        // And a read still seeking, as does playing.
        if matches!(cmd, 0x03 | 0x06 | 0x08 | 0x09 | 0x0A | 0x15 | 0x16 | 0x1B) {
            self.read_after = None;
        }
        self.answers.clear();
        self.response.clear();
        let has_disc = self.disc.is_some();
        let s = self.stat;
        match cmd {
            0x01 => self.answer(ACK, INT_ACK, vec![s]),
            // Setloc: minutes, seconds, sectors in BCD.
            0x02 => {
                let [m, sec, f] = [self.param(), self.param(), self.param()]
                    .map(|b| (b >> 4) as u32 * 10 + (b & 0xF) as u32);
                self.target = sector_at(m, sec, f).or(Some(0));
                self.answer(ACK, INT_ACK, vec![s]);
            }
            // ReadN, ReadS: seek where Setloc pointed, then read.
            0x06 | 0x1B => {
                if !has_disc {
                    self.answer(ACK, INT_ERROR, vec![s | stat::ERROR, 0x80]);
                } else {
                    self.reading = false;
                    // A new read starts with an empty data FIFO.
                    self.data.clear();
                    let seek = self.target.take().map(|t| {
                        self.position = t;
                        SEEK
                    });
                    self.stat |= stat::MOTOR;
                    if seek.is_some() {
                        self.stat |= stat::SEEKING;
                    }
                    self.answer(ACK, INT_ACK, vec![self.stat]);
                    // Reading starts once the acknowledgment and the seek
                    // are done: no interrupt of its own, the first sector
                    // says it.
                    self.read_after = Some(ACK + seek.unwrap_or(0) + 1);
                }
            }
            0x07 => {
                self.stat |= stat::MOTOR;
                self.answer(ACK, INT_ACK, vec![s]);
                self.answer(ACK, INT_COMPLETE, vec![self.stat]);
            }
            0x08 => {
                self.reading = false;
                self.answer(ACK, INT_ACK, vec![s]);
                self.stat &= !(stat::MOTOR | stat::READING | stat::SEEKING);
                self.answer(ACK * 4, INT_COMPLETE, vec![self.stat]);
            }
            0x09 => {
                let was_reading = self.reading;
                self.reading = false;
                self.sector_waiting = false;
                self.answer(ACK, INT_ACK, vec![s]);
                self.stat &= !(stat::READING | stat::SEEKING);
                self.answer(
                    if was_reading {
                        self.sector_time()
                    } else {
                        7_000
                    },
                    INT_COMPLETE,
                    vec![self.stat],
                );
            }
            0x0A => {
                self.reading = false;
                self.mode = 0;
                self.answer(ACK, INT_ACK, vec![s]);
                if has_disc {
                    self.stat = stat::MOTOR;
                }
                self.answer(ACK * 4, INT_COMPLETE, vec![self.stat]);
            }
            0x0B | 0x0C => {
                self.muted = cmd == 0x0B;
                self.answer(ACK, INT_ACK, vec![s]);
            }
            0x0D => {
                self.filter = (self.param(), self.param());
                self.answer(ACK, INT_ACK, vec![s]);
            }
            0x0E => {
                self.mode = self.param();
                self.answer(ACK, INT_ACK, vec![s]);
            }
            0x0F => self.answer(
                ACK,
                INT_ACK,
                vec![s, self.mode, 0, self.filter.0, self.filter.1],
            ),
            // GetlocL: the last sector's header and subheader.
            0x10 => {
                let header = self.sector[12..20].to_vec();
                self.answer(ACK, INT_ACK, header);
            }
            // GetlocP: where the head is, from the last subchannel Q read.
            0x11 => {
                let at = self.position.saturating_sub(1);
                let at = if self.disc.as_ref().is_some_and(|d| d.subq_damaged(at)) { self.subq_at } else { at };
                let (number, start) = self.track_at(at).map_or((1, 0), |t| (t.number, t.start));
                let rel = at.saturating_sub(start);
                let (rm, rs, rf) = (
                    (rel / 75 / 60) as u8,
                    (rel / 75 % 60) as u8,
                    (rel % 75) as u8,
                );
                let (am, as_, af) = msf(at);
                let bytes = [number, 1, rm, rs, rf, am, as_, af].map(bcd).to_vec();
                self.answer(ACK, INT_ACK, bytes);
            }
            0x13 => {
                let last = self
                    .disc
                    .as_ref()
                    .and_then(|d| d.tracks().last().map(|t| t.number))
                    .unwrap_or(1);
                self.answer(ACK, INT_ACK, vec![s, bcd(1), bcd(last)]);
            }
            // GetTD: where a track starts; track 0 is the lead-out.
            0x14 => {
                let track = self.param();
                let track = (track >> 4) * 10 + (track & 0xF);
                let at = match &self.disc {
                    Some(d) if track == 0 => Some(d.lead_out()),
                    Some(d) => d
                        .tracks()
                        .iter()
                        .find(|t| t.number == track)
                        .map(|t| t.start),
                    None => None,
                };
                match at {
                    Some(at) => {
                        let (m, sec, _) = msf(at);
                        self.answer(ACK, INT_ACK, vec![s, bcd(m), bcd(sec)]);
                    }
                    None => self.answer(ACK, INT_ERROR, vec![s | stat::ERROR, 0x10]),
                }
            }
            // SeekL, SeekP.
            0x15 | 0x16 => {
                self.reading = false;
                if let Some(t) = self.target.take() {
                    self.position = t;
                }
                self.stat = (self.stat | stat::SEEKING) & !stat::READING;
                self.answer(ACK, INT_ACK, vec![self.stat]);
                self.stat &= !stat::SEEKING;
                self.answer(SEEK, INT_COMPLETE, vec![self.stat]);
            }
            0x19 => match self.param() {
                // The controller's version: 1994-09-19, version C0.
                0x20 => self.answer(ACK, INT_ACK, vec![0x94, 0x09, 0x19, 0xC0]),
                _ => self.answer(ACK, INT_ACK, vec![s]),
            },
            // GetID: licensed, and for which region.
            0x1A => {
                if has_disc {
                    let region = self.region();
                    self.answer(ACK, INT_ACK, vec![s]);
                    self.answer(
                        ACK * 2,
                        INT_COMPLETE,
                        vec![s, 0x00, 0x20, 0x00, b'S', b'C', b'E', region],
                    );
                } else {
                    self.answer(ACK, INT_ACK, vec![s]);
                    self.answer(ACK * 2, INT_ERROR, vec![0x08, 0x40, 0, 0, 0, 0, 0, 0]);
                }
            }
            0x1E => {
                self.answer(ACK, INT_ACK, vec![s]);
                self.answer(ACK * 20, INT_COMPLETE, vec![s]);
            }
            // Play, Forward, Backward: CD audio, not yet.
            // Play: from a track's start (the parameter, in BCD), or where
            // Setloc pointed, or on from here.
            0x03 => {
                let track = self
                    .params
                    .front()
                    .map(|&b| (b >> 4) * 10 + (b & 0xF))
                    .filter(|&t| t != 0);
                let start = match (&self.disc, track) {
                    (Some(d), Some(t)) => {
                        d.tracks().iter().find(|x| x.number == t).map(|x| x.start)
                    }
                    _ => None,
                };
                if let Some(p) = start.or(self.target.take()) {
                    self.position = p;
                }
                self.reading = false;
                self.playing = true;
                self.sector_wait = SECTOR;
                self.stat = (self.stat | stat::MOTOR | stat::PLAYING) & !stat::READING;
                self.answer(ACK, INT_ACK, vec![self.stat]);
            }
            // Forward, Backward: not yet.
            0x04 | 0x05 => self.answer(ACK, INT_ACK, vec![s]),
            _ => self.answer(ACK, INT_ERROR, vec![s | stat::ERROR, 0x40]),
        }
        self.params.clear();
    }

    fn track_at(&self, sector: u32) -> Option<Track> {
        self.disc.as_ref()?.track_at(sector).cloned()
    }

    fn region(&mut self) -> u8 {
        match &mut self.disc {
            Some(d) => disc_region(d.as_mut()),
            None => b'A',
        }
    }
}

/// The last letter of GetID's "SCEx" for `disc`: the region the license
/// text in sector 4 names (A for America, E for Europe, I for Japan).
pub fn disc_region(disc: &mut dyn Disc) -> u8 {
    if disc
        .tracks()
        .first()
        .is_none_or(|t| t.kind == TrackKind::Audio)
    {
        return b'A';
    }
    let mut sector = [0; SECTOR_BYTES];
    if disc.read_sector(4, &mut sector).is_err() {
        return b'A';
    }
    let text: String = sector[24..24 + 2048]
        .iter()
        .filter(|b| b.is_ascii_graphic())
        .map(|&b| b as char)
        .collect();
    match text
        .find("SonyComputerEntertainment")
        .map(|at| &text[at + 25..])
    {
        Some(r) if r.starts_with("Euro") => b'E',
        Some(r) if r.starts_with("Inc") => b'I',
        _ => b'A',
    }
}

fn bcd(n: u8) -> u8 {
    (n / 10) << 4 | (n % 10)
}

crate::state::fields!(Answer { delay, int, bytes });
crate::state::fields!(Xa { old, phase, last });
// Not the disc: it goes back in as it is.
crate::state::fields!(Cdrom {
    index,
    params,
    response,
    data,
    int_enable,
    int_flag,
    busy,
    answers,
    stat,
    mode,
    filter,
    target,
    position,
    reading,
    read_after,
    playing,
    muted,
    volume,
    volume_next,
    xa_muted,
    xa,
    audio,
    sector_wait,
    sector,
    sector_waiting,
    subq_at,
});

#[cfg(test)]
mod tests {
    use super::*;
    use tessera_core::DiscError;
    use tessera_core::disc::cooked_sector;

    /// A data disc of `n` sectors, each holding its own number.
    struct Numbered(Vec<Track>);

    impl Disc for Numbered {
        fn tracks(&self) -> &[Track] {
            &self.0
        }
        fn read_sector(
            &mut self,
            sector: u32,
            out: &mut [u8; SECTOR_BYTES],
        ) -> Result<(), DiscError> {
            cooked_sector(TrackKind::Mode2, sector, &sector.to_le_bytes(), out);
            Ok(())
        }
    }

    fn drive() -> Cdrom {
        let mut cd = Cdrom::new();
        let track = Track {
            number: 1,
            kind: TrackKind::Mode2,
            start: 0,
            pregap: 0,
            length: 1000,
        };
        cd.insert(Some(Box::new(Numbered(vec![track]))));
        cd.write(0, 1);
        cd.write(2, 0x1F); // all interrupts on
        cd.write(0, 0);
        cd
    }

    /// Run until an interrupt is up; which, and the response.
    fn next(cd: &mut Cdrom) -> (u8, Vec<u8>) {
        for _ in 0..10_000 {
            cd.tick(1000);
            if cd.irq() {
                cd.write(0, 1);
                let int = cd.read(3) & 7;
                cd.write(3, 0x1F);
                cd.write(0, 0);
                return (int, cd.response.drain(..).collect());
            }
        }
        panic!("no interrupt");
    }

    #[test]
    fn setloc_and_read_deliver_that_sector() {
        let mut cd = drive();
        for p in [0x00, 0x02, 0x20] {
            cd.write(2, p); // 00:02:20, sector 20
        }
        cd.write(1, 0x02);
        assert_eq!(next(&mut cd).0, INT_ACK);
        cd.write(1, 0x06);
        assert_eq!(next(&mut cd).0, INT_ACK);
        let (int, response) = next(&mut cd);
        assert_eq!(int, INT_DATA);
        assert_ne!(response[0] & stat::READING, 0);
        cd.write(3, 0x80);
        assert_eq!(cd.dma_word(), 20);
        // Asking again keeps the FIFO where it was.
        cd.write(3, 0x80);
        assert_eq!(cd.dma_word(), 0);
        // Emptied, it takes the next sector.
        assert_eq!(next(&mut cd).0, INT_DATA);
        cd.write(3, 0x00);
        cd.write(3, 0x80);
        assert_eq!(cd.dma_word(), 21);
    }

    /// [`Numbered`] with sector 21's subchannel Q damaged, as LibCrypt's.
    struct Marked(Vec<Track>);

    impl Disc for Marked {
        fn tracks(&self) -> &[Track] {
            &self.0
        }
        fn read_sector(&mut self, sector: u32, out: &mut [u8; SECTOR_BYTES]) -> Result<(), DiscError> {
            cooked_sector(TrackKind::Mode2, sector, &sector.to_le_bytes(), out);
            Ok(())
        }
        fn subq_damaged(&self, sector: u32) -> bool {
            sector == 21
        }
    }

    #[test]
    fn getlocp_keeps_the_last_position_it_could_read() {
        let mut cd = drive();
        let tracks = cd.disc.as_ref().unwrap().tracks().to_vec();
        cd.insert(Some(Box::new(Marked(tracks))));
        for p in [0x00, 0x02, 0x20] {
            cd.write(2, p);
        }
        cd.write(1, 0x02);
        assert_eq!(next(&mut cd).0, INT_ACK);
        cd.write(1, 0x06);
        assert_eq!(next(&mut cd).0, INT_ACK);
        // The absolute position, the last three bytes: 00:02:20, then 21
        // can't be read, then 22.
        for frame in [0x20, 0x20, 0x22] {
            assert_eq!(next(&mut cd).0, INT_DATA);
            cd.write(1, 0x11);
            let (int, response) = next(&mut cd);
            assert_eq!(int, INT_ACK);
            assert_eq!(response[5..], [0x00, 0x02, frame]);
        }
    }

    #[test]
    fn an_xa_sector_makes_its_time_of_sound() {
        // Mono, 4-bit, 37.8 kHz: 4,032 samples, 0.107 s, so about 4,704
        // at 44.1 kHz; one sample of 0x1000 (shift 0, no filter).
        let mut sector = [0u8; SECTOR_BYTES];
        sector[24 + 16] = 0x01;
        let mut out = VecDeque::new();
        Xa::default().decode(&sector, &mut out);
        assert!((4_700..=4_710).contains(&out.len()), "{}", out.len());
        assert!(
            out.iter().any(|&(l, r)| l > 0 && r == l),
            "the sample comes through, on both sides"
        );
    }

    #[test]
    fn asking_the_status_while_seeking_leaves_the_read_on() {
        // Castlevania: Symphony of the Night polls GetStat through every
        // seek, which had called the read off.
        let mut cd = drive();
        for p in [0x00, 0x02, 0x20] {
            cd.write(2, p);
        }
        cd.write(1, 0x02);
        assert_eq!(next(&mut cd).0, INT_ACK);
        cd.write(1, 0x06);
        let (int, response) = next(&mut cd);
        assert_eq!(int, INT_ACK);
        assert_ne!(response[0] & stat::SEEKING, 0);
        cd.write(1, 0x01);
        assert_eq!(next(&mut cd).0, INT_ACK);
        assert_eq!(next(&mut cd).0, INT_DATA);
        cd.write(3, 0x80);
        assert_eq!(cd.dma_word(), 20);
    }

    #[test]
    fn play_reports_where_it_is_and_pauses_at_the_track_end() {
        // Rayman waits for the reports before it goes on from its logo.
        let mut cd = drive();
        cd.write(2, 0x06); // report and auto pause
        cd.write(1, 0x0E);
        assert_eq!(next(&mut cd).0, INT_ACK);
        for p in [0x00, 0x15, 0x00] {
            cd.write(2, p); // 00:15:00, sector 975 of 1,000
        }
        cd.write(1, 0x02);
        assert_eq!(next(&mut cd).0, INT_ACK);
        cd.write(1, 0x03);
        assert_eq!(next(&mut cd).0, INT_ACK);
        // Sector 975's frame is 0: where it is on the disc.
        let (int, report) = next(&mut cd);
        assert_eq!(int, INT_DATA);
        assert_eq!(&report[1..6], &[0x01, 0x01, 0x00, 0x15, 0x00]);
        // Ten on, in the track: 985 is 13 s and 10 frames from its start.
        let (int, report) = next(&mut cd);
        assert_eq!(int, INT_DATA);
        assert_eq!(&report[3..6], &[0x00, 0x13 | 0x80, 0x10]);
        assert_eq!(next(&mut cd).0, INT_DATA);
        let (int, response) = next(&mut cd);
        assert_eq!(int, INT_END);
        assert_eq!(response[0] & stat::PLAYING, 0);
    }

    #[test]
    fn the_volume_matrix_mixes_both_sides_once_applied() {
        let mut cd = drive();
        cd.write(0, 2);
        cd.write(2, 0x40); // left to left
        cd.write(3, 0x40); // left to right
        cd.write(0, 3);
        cd.write(1, 0x40); // right to right
        cd.write(2, 0x40); // right to left
        cd.audio.push_back((0x1000, 0));
        cd.mix(0, false);
        assert_eq!(cd.audio[0], (0x1000, 0), "not yet applied");
        cd.write(3, 0x20);
        cd.mix(0, false);
        assert_eq!(cd.audio[0], (0x800, 0x800), "mono");
        cd.mix(0, true);
        assert_eq!(cd.audio[0], (0, 0));
    }

    #[test]
    fn get_id_names_the_region() {
        let mut cd = drive();
        cd.write(1, 0x1A);
        assert_eq!(next(&mut cd).0, INT_ACK);
        let (int, response) = next(&mut cd);
        assert_eq!(int, INT_COMPLETE);
        assert_eq!(&response[4..8], b"SCEA");
    }
}

/// XA ADPCM: 18 groups of 128 bytes in a form 2 sector, each 8 units of
/// 28 four-bit samples (or 4 of eight-bit), left and right alternating in
/// stereo; 37.8 or 18.9 kHz, taken to 44.1 kHz here.
#[derive(Default)]
struct Xa {
    /// Each channel's last two samples, for the filter.
    old: [[i32; 2]; 2],
    /// Where the next output sample falls between the input's, 16 bits of
    /// fraction, and the input samples around it.
    phase: u32,
    last: (i16, i16),
}

impl Xa {
    fn decode(&mut self, sector: &[u8; SECTOR_BYTES], out: &mut VecDeque<(i16, i16)>) {
        const POS: [i32; 4] = [0, 60, 115, 98];
        const NEG: [i32; 4] = [0, 0, -52, -55];
        let coding = sector[19];
        let (stereo, half_rate, eight_bit) = (coding & 1 != 0, coding & 4 != 0, coding & 0x10 != 0);
        let units = if eight_bit { 4 } else { 8 };
        let mut samples: Vec<(i16, i16)> = Vec::with_capacity(4032);
        let mut mono = Vec::new();
        for g in 0..18 {
            let group = &sector[24 + g * 128..24 + (g + 1) * 128];
            for u in 0..units {
                let header = group[4 + u];
                let shift = (header & 0xF).min(12);
                let filter = ((header >> 4) & 3) as usize;
                let ch = if stereo { u & 1 } else { 0 };
                let mut block = [0i16; 28];
                for (j, slot) in block.iter_mut().enumerate() {
                    let raw = if eight_bit {
                        ((group[16 + j * 4 + u] as i16) << 8) >> shift
                    } else {
                        let b = group[16 + j * 4 + u / 2];
                        let n = if u % 2 == 0 { b & 0xF } else { b >> 4 };
                        ((n as i16) << 12) >> shift
                    } as i32;
                    let old = &mut self.old[ch];
                    let s = (raw + ((old[0] * POS[filter] + old[1] * NEG[filter] + 32) >> 6))
                        .clamp(-0x8000, 0x7FFF);
                    old[1] = old[0];
                    old[0] = s;
                    *slot = s as i16;
                }
                if stereo {
                    if u % 2 == 0 {
                        samples.extend(block.iter().map(|&l| (l, 0)));
                    } else {
                        let start = samples.len() - 28;
                        for (k, &r) in block.iter().enumerate() {
                            samples[start + k].1 = r;
                        }
                    }
                } else {
                    mono.extend_from_slice(&block);
                }
            }
        }
        if !stereo {
            samples = mono.into_iter().map(|m| (m, m)).collect();
        }
        // Linear resampling to 44.1 kHz.
        let rate = if half_rate { 18_900 } else { 37_800 };
        let step = (rate << 16) / 44_100;
        for s in samples {
            while self.phase < 1 << 16 {
                let f = self.phase as i32;
                let mix = |a: i16, b: i16| (a as i32 + (((b as i32 - a as i32) * f) >> 16)) as i16;
                out.push_back((mix(self.last.0, s.0), mix(self.last.1, s.1)));
                self.phase += step;
            }
            self.phase -= 1 << 16;
            self.last = s;
        }
    }
}
