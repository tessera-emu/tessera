//! The drive: a small computer of its own, spoken to over a bus that is
//! nearly SCSI. It asks for a command byte by byte, goes where it's told,
//! and gives back data, a status and a message. CD audio plays by itself.
//!
//! After Geargrafx's (GPL-3.0-or-later, Ignacio Sanchez) and the guide its
//! author measured on a console
//! ([Turbo Tests](https://github.com/drhelius/turbo-tests/wiki)).

use tessera_core::disc::{self, Disc, LEAD_IN, SECTOR_BYTES, TrackKind};

use super::pickup::Pickup;
use super::{NEVER, SECTOR, TICK};
use crate::CLOCK;
use crate::state::{Done, Io};

/// A data sector's bytes.
const DATA: usize = 2048;

/// Clocks from one thing on the bus to the next.
const SELECTS: u64 = 75_000;
const NEXT_BYTE: u64 = 3000;
const ANSWERS: u64 = 3000;
const CONTENTS: u64 = 9000;
const ANSWER_BYTE: u64 = 900;
const MESSAGE: u64 = 1300;
const FREES: u64 = 1750;
const READY: u64 = 4400;
const AUDIO_DONE: u64 = 14_000;
const READ_DONE: u64 = 18_500;
/// A read of the port that takes its byte holds the bus so long.
const TAKES: u64 = 21;
/// The program has to have taken nearly all of a sector so long before the
/// next, or that one is missed and the disc goes round.
const MARGIN: f64 = 28_400.0;
const NEARLY_ALL: usize = 2046;
/// After a stop the state says so only then.
const IDLES: u64 = (CLOCK / 40.0) as u64;

/// What went wrong, for the program to ask about: a key and a code.
const NO_DISC: u16 = 0x020B;
const UNREADABLE: u16 = 0x0311;
const NO_COMMAND: u16 = 0x0520;
const NO_ADDRESS: u16 = 0x0521;
const NOT_NOW: u16 = 0x052C;

#[derive(Debug, Clone, Copy, PartialEq)]
enum Phase {
    Free,
    Command,
    DataIn,
    Status,
    Message,
    Busy,
}

const PHASES: [Phase; 6] = [
    Phase::Free,
    Phase::Command,
    Phase::DataIn,
    Phase::Status,
    Phase::Message,
    Phase::Busy,
];

/// What the bus does next.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Next {
    Nothing,
    Command,
    Ask,
    Good,
    DataIn,
    Message,
    Free,
}

const NEXTS: [Next; 7] = [
    Next::Nothing,
    Next::Command,
    Next::Ask,
    Next::Good,
    Next::DataIn,
    Next::Message,
    Next::Free,
];

/// A command that waits for the audio.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Waits {
    No,
    Seek,
    Repeat,
}

const WAITS: [Waits; 3] = [Waits::No, Waits::Seek, Waits::Repeat];

/// The audio's state, numbered as the drive reports it.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Audio {
    Plays,
    Idle,
    Paused,
    Stopped,
}

const AUDIO: [Audio; 4] = [Audio::Plays, Audio::Idle, Audio::Paused, Audio::Stopped];

/// What the audio does at its end.
#[derive(Debug, Clone, Copy, PartialEq)]
enum End {
    Stop,
    Repeat,
    Tell,
}

const ENDS: [End; 3] = [End::Stop, End::Repeat, End::Tell];

pub struct Drive {
    pub disc: Option<Box<dyn Disc>>,
    pickup: Pickup,

    // The bus.
    phase: Phase,
    asks: bool,
    acks: bool,
    reset: bool,
    /// The byte the drive puts on it, and the program's.
    byte: u8,
    written: u8,
    next: Next,
    next_at: u64,
    /// When an automatic acknowledgment lets go.
    takes_until: u64,

    // The command.
    command: Vec<u8>,
    /// The bytes of the answer, and how many were sent.
    data: Vec<u8>,
    sent: usize,
    error: u16,
    /// The sectors still to read, the next, and when it's there.
    reads: u32,
    sector: u32,
    reads_at: u64,
    came_at: u64,
    late: bool,
    waits: Waits,

    // The audio.
    audio: Audio,
    end: End,
    from: u32,
    to: u32,
    plays: u32,
    sample: usize,
    seeks_until: u64,
    sounds_at: u64,
    idle_since: u64,
    /// The last two samples, and how far along the way from one to the
    /// other, of [`STEPS`].
    was: [i16; 2],
    pub now: [i16; 2],
    way: u32,
    /// The sector that plays, read from the disc.
    cache: Box<[u8; SECTOR_BYTES]>,
    cached: Option<u32>,
}

/// Samples of the disc for each of the sound's: 44,100 a second, in parts of
/// the clock's 236,250,000 elevenths.
const STEPS: u32 = 236_250_000;
const STEP: u32 = 44_100 * 11 * TICK as u32;

fn bcd(v: u32) -> u8 {
    (v / 10 % 10 * 16 + v % 10) as u8
}

fn from_bcd(v: u8) -> Option<u32> {
    (v & 15 < 10 && v < 0xA0).then_some(u32::from(v >> 4) * 10 + u32::from(v & 15))
}

/// Minutes, seconds and frames.
fn time(sectors: u32) -> [u8; 3] {
    [
        bcd(sectors / 4500),
        bcd(sectors / 75 % 60),
        bcd(sectors % 75),
    ]
}

impl Drive {
    pub fn new(disc: Option<Box<dyn Disc>>) -> Drive {
        Drive {
            disc,
            pickup: Pickup::new(),
            phase: Phase::Free,
            asks: false,
            acks: false,
            reset: false,
            byte: 0,
            written: 0,
            next: Next::Nothing,
            next_at: NEVER,
            takes_until: NEVER,
            command: Vec::new(),
            data: Vec::new(),
            sent: 0,
            error: 0,
            reads: 0,
            sector: 0,
            reads_at: NEVER,
            came_at: 0,
            late: false,
            waits: Waits::No,
            audio: Audio::Stopped,
            end: End::Stop,
            from: 0,
            to: 0,
            plays: 0,
            sample: 0,
            seeks_until: NEVER,
            sounds_at: NEVER,
            idle_since: 0,
            was: [0; 2],
            now: [0; 2],
            way: 0,
            cache: Box::new([0; SECTOR_BYTES]),
            cached: None,
        }
    }

    fn sectors(&self) -> u32 {
        self.disc.as_ref().map_or(0, |d| d.lead_out())
    }

    // ----- time ----------------------------------------------------------------

    /// When something happens next by itself.
    pub fn due(&self) -> u64 {
        self.next_at
            .min(self.takes_until)
            .min(self.reads_at)
            .min(self.seeks_until)
    }

    /// What's due at `t`, [`Drive::due`]'s.
    pub fn step(&mut self, t: u64) {
        if self.next_at == t {
            self.next_at = NEVER;
            match std::mem::replace(&mut self.next, Next::Nothing) {
                Next::Nothing => {}
                Next::Command => {
                    self.phase = Phase::Free;
                    self.start(t, Phase::Command);
                }
                Next::Ask => {
                    self.asks = true;
                    self.shake(t);
                }
                Next::Good => self.status(t, 0),
                Next::DataIn => self.start(t, Phase::DataIn),
                Next::Message => {
                    self.byte = 0;
                    self.start(t, Phase::Message);
                }
                Next::Free => self.start(t, Phase::Free),
            }
        } else if self.reads_at == t {
            self.sector_came(t);
        } else if self.takes_until == t {
            self.takes_until = NEVER;
            self.acks = false;
            self.shake(t);
        } else if self.seeks_until == t {
            self.seeks_until = NEVER;
            if self.waits == Waits::Seek {
                self.waits = Waits::No;
                self.status(t, 0);
            }
            if self.audio == Audio::Plays {
                self.sounds_at = t + self.pickup.play(t);
            }
        }
    }

    fn then(&mut self, t: u64, next: Next, clocks: u64) {
        // Nothing comes before a selection's command.
        if self.next == Next::Command && !matches!(next, Next::Nothing | Next::Command) {
            return;
        }
        self.next = next;
        self.next_at = if next == Next::Nothing {
            NEVER
        } else {
            t + clocks
        };
    }

    // ----- the bus -------------------------------------------------------------

    /// The bus's signals, as the program reads them.
    pub fn signals(&self) -> u8 {
        let phase = match self.phase {
            Phase::Free => 0,
            Phase::Command => 0x90,
            Phase::DataIn => 0x88,
            Phase::Status => 0x98,
            Phase::Message => 0xB8,
            Phase::Busy => 0x80,
        };
        phase | u8::from(self.asks) << 6
    }

    /// The interrupts it asks for: a byte of data is there, or one of status
    /// or message.
    pub fn requests(&self) -> u8 {
        match self.phase {
            Phase::DataIn if self.asks => 0x40,
            Phase::Status | Phase::Message if self.asks => 0x20,
            _ => 0,
        }
    }

    pub fn read(&self) -> u8 {
        match self.phase {
            Phase::DataIn | Phase::Status | Phase::Message => self.byte,
            _ => self.written,
        }
    }

    pub fn write(&mut self, v: u8) {
        self.written = v;
    }

    pub fn acknowledged(&self) -> bool {
        self.acks
    }

    pub fn acknowledge(&mut self, t: u64, on: bool) {
        if !on {
            self.takes_until = NEVER;
        }
        if on != self.acks {
            self.acks = on;
            self.shake(t);
        }
    }

    /// A byte of data waits to be taken.
    pub fn offers(&self) -> bool {
        self.phase == Phase::DataIn && self.asks && !self.acks
    }

    /// Read a byte, and take it if it's data.
    pub fn take(&mut self, t: u64) -> u8 {
        let v = self.read();
        if self.offers() {
            self.acks = true;
            self.takes_until = t + TAKES;
            self.shake(t);
        }
        v
    }

    /// The same for the speech chip, at once.
    pub fn take_now(&mut self, t: u64) -> u8 {
        let v = self.read();
        self.acknowledge(t, true);
        self.acknowledge(t, false);
        v
    }

    /// The program wants to give a command.
    pub fn select(&mut self, t: u64) {
        if self.reset {
            return;
        }
        let last = self.sent == DATA && self.asks;
        if self.reads > 0 || self.phase == Phase::DataIn && (self.data.len() == DATA || last) {
            // A read is cut short, and says it went well.
            self.stop_reading(t);
            self.then(t, Next::Nothing, 0);
            self.status(t, 0);
        } else {
            if self.waits == Waits::Seek {
                self.waits = Waits::No;
            }
            self.then(t, Next::Command, SELECTS);
        }
    }

    /// Hold it in reset, or let go.
    pub fn hold_reset(&mut self, t: u64, on: bool) {
        if on && !self.reset {
            let disc = self.disc.take();
            let pickup = self.pickup.clone();
            *self = Drive::new(disc);
            self.pickup = pickup;
            self.pickup.seek_audio(t, 0, false);
        }
        self.reset = on;
    }

    fn start(&mut self, t: u64, phase: Phase) {
        if self.phase == phase {
            return;
        }
        self.phase = phase;
        self.asks = matches!(phase, Phase::Command | Phase::Status | Phase::Message);
        if phase == Phase::Command {
            self.reads = 0;
            self.reads_at = NEVER;
            if self.waits == Waits::Repeat {
                self.end = End::Stop;
            }
            self.waits = Waits::No;
            self.command.clear();
            self.data.clear();
        }
        self.shake(t);
    }

    /// Say how a command went: 0 for well.
    fn status(&mut self, t: u64, v: u8) {
        self.data = vec![v];
        self.sent = 0;
        self.byte = v;
        self.start(t, Phase::Status);
    }

    fn fail(&mut self, t: u64, error: u16) {
        self.error = error;
        self.status(t, 2);
    }

    /// Go on with the byte on the bus as far as it goes.
    fn shake(&mut self, t: u64) {
        loop {
            let before = (self.phase, self.asks, self.acks);
            if self.asks && self.acks {
                self.byte_taken(t);
            } else if !self.asks && !self.acks {
                self.next_byte(t);
            }
            if (self.phase, self.asks, self.acks) == before {
                return;
            }
        }
    }

    fn byte_taken(&mut self, t: u64) {
        self.asks = false;
        match self.phase {
            Phase::Command => self.command.push(self.written),
            Phase::DataIn if self.sent == NEARLY_ALL && self.reads > 0 => {
                self.late |= t as f64 > self.came_at as f64 + SECTOR - MARGIN;
            }
            _ => {}
        }
    }

    fn next_byte(&mut self, t: u64) {
        match self.phase {
            Phase::Command if !self.command.is_empty() => {
                let length = match self.command[0] {
                    0x00 | 0x03 | 0x08 => 6,
                    0xD8..=0xDA | 0xDD | 0xDE => 10,
                    _ => {
                        self.command.clear();
                        return self.fail(t, NO_COMMAND);
                    }
                };
                if self.command.len() >= length {
                    let command = std::mem::take(&mut self.command);
                    self.execute(t, &command);
                } else {
                    self.then(t, Next::Ask, NEXT_BYTE);
                }
            }
            Phase::DataIn => {
                if let Some(byte) = self.data.get(self.sent) {
                    self.byte = *byte;
                    self.sent += 1;
                    let short = self.data.len() < DATA;
                    if self.sent == self.data.len() {
                        self.data.clear();
                    }
                    if short && self.sent > 1 {
                        self.then(t, Next::Ask, ANSWER_BYTE);
                    } else {
                        self.asks = true;
                    }
                } else if self.reads == 0 && self.waits != Waits::Repeat && self.next != Next::Good
                {
                    let clocks = if self.sent < DATA { ANSWERS } else { READ_DONE };
                    self.then(t, Next::Good, clocks);
                }
            }
            Phase::Status => {
                if let Some(byte) = self.data.get(self.sent) {
                    self.byte = *byte;
                    self.sent += 1;
                    if self.sent == self.data.len() {
                        self.data.clear();
                        self.then(t, Next::Message, MESSAGE);
                    } else {
                        self.then(t, Next::Ask, MESSAGE);
                    }
                }
            }
            Phase::Message if self.next != Next::Free => self.then(t, Next::Free, FREES),
            _ => {}
        }
    }

    // ----- commands ------------------------------------------------------------

    fn answer(&mut self, t: u64, bytes: &[u8], clocks: u64) {
        self.data = bytes.to_vec();
        self.sent = 0;
        self.then(t, Next::DataIn, clocks);
    }

    fn execute(&mut self, t: u64, c: &[u8]) {
        if c[0] == 0x03 {
            let length = match c[4] {
                0 => 4,
                n => usize::from(n).min(10),
            };
            let [key, code] = std::mem::take(&mut self.error).to_be_bytes();
            let bytes = [0x70, 0, key, 0, 0, 0, 0, 2, 0, code];
            return self.answer(t, &bytes[..length], ANSWERS);
        }
        self.error = 0;
        if self.disc.is_none() {
            return self.fail(t, NO_DISC);
        }
        match c[0] {
            0x00 => self.then(t, Next::Good, READY),
            0x08 => {
                let sector = u32::from_be_bytes([0, c[1] & 0x1F, c[2], c[3]]);
                if sector >= self.sectors() {
                    return self.fail(t, NO_ADDRESS);
                }
                self.stop_audio();
                let (shows, ready) = self.pickup.seek_data(t, sector);
                self.start(t, Phase::Busy);
                self.then(t, Next::DataIn, shows);
                self.reads_at = t + ready;
                self.sector = sector;
                self.reads = match c[4] {
                    0 => 256,
                    n => n.into(),
                };
                self.late = false;
            }
            0xD8 => {
                let Some(from) = self.place(c).filter(|s| *s < self.sectors()) else {
                    return self.fail(t, NO_ADDRESS);
                };
                let plays = c[1] != 0;
                self.seeks_until = t + self.pickup.seek_audio(t, from, plays);
                self.sounds_at = NEVER;
                (self.from, self.plays, self.sample) = (from, from, 0);
                self.to = self.sectors() - 1;
                self.end = End::Stop;
                self.audio = if plays { Audio::Plays } else { Audio::Paused };
                self.waits = Waits::Seek;
                self.start(t, Phase::Busy);
            }
            0xD9 => {
                if !matches!(self.audio, Audio::Plays | Audio::Paused) {
                    return self.fail(t, NOT_NOW);
                }
                let to = self.place(c).unwrap_or(0).min(self.sectors() - 1);
                if c[1] == 0 {
                    self.stop_audio();
                    self.pickup.hold(t, self.plays);
                } else {
                    self.to = to;
                    self.end = match c[1] {
                        1 => End::Repeat,
                        2 => End::Tell,
                        _ => End::Stop,
                    };
                    if self.audio == Audio::Paused {
                        self.seeks_until = NEVER;
                        self.sounds_at = t + self.pickup.play(t);
                    }
                    self.audio = Audio::Plays;
                }
                self.start(t, Phase::Busy);
                match c[1] {
                    1 => self.waits = Waits::Repeat,
                    2 => {}
                    _ => self.then(t, Next::Good, AUDIO_DONE),
                }
            }
            0xDA => {
                if self.audio != Audio::Plays {
                    return self.fail(t, NOT_NOW);
                }
                self.audio = Audio::Idle;
                self.idle_since = t;
                self.sounds_at = NEVER;
                self.pickup.hold(t, self.plays);
                self.start(t, Phase::Busy);
                self.then(t, Next::Good, AUDIO_DONE);
            }
            0xDD => {
                let moves = self.pickup.moves(t);
                let (sector, clocks) = self.pickup.place(t);
                let state = match self.audio {
                    _ if moves => Audio::Stopped,
                    Audio::Idle if t - self.idle_since < IDLES => Audio::Stopped,
                    audio => audio,
                };
                let q = self.position(sector);
                let mut bytes = [state as u8; 10];
                bytes[1..7].copy_from_slice(&q[..6]);
                bytes[7..].copy_from_slice(&q[7..]);
                self.answer(t, &bytes, clocks);
            }
            _ => self.contents(t, c),
        }
    }

    /// Read the disc's directory.
    fn contents(&mut self, t: u64, c: &[u8]) {
        let end = self.sectors();
        let tracks = self.disc.as_ref().map_or(&[][..], |d| d.tracks());
        let time = |sector: u32| time(sector + LEAD_IN);
        let bytes = match c[1] {
            0 => {
                let number = |t: Option<&disc::Track>| t.map_or(1, |t| bcd(t.number.into()));
                Some([number(tracks.first()), number(tracks.last()), 0, 0])
            }
            1 => {
                let [m, s, f] = time(end);
                Some([m, s, f, 0])
            }
            2 => from_bcd(c[2])
                .and_then(|n| tracks.iter().find(|t| u32::from(t.number) == n))
                .map(|track| {
                    let [m, s, f] = time(track.start);
                    [m, s, f, if track.kind == TrackKind::Audio { 0 } else { 4 }]
                }),
            _ => None,
        };
        match bytes {
            Some(bytes) => self.answer(t, &bytes, CONTENTS),
            None => self.fail(t, NO_ADDRESS),
        }
    }

    /// The sector a command names, by its number, its time or a track.
    fn place(&self, c: &[u8]) -> Option<u32> {
        match c[9] & 0xC0 {
            0 => Some(u32::from_be_bytes([0, c[3], c[4], c[5]])),
            0x40 => {
                let [m, s, f] = [c[2], c[3], c[4]].map(|v| from_bcd(v).unwrap_or(0));
                disc::sector_at(m, s, f)
            }
            0x80 => {
                let n = from_bcd(c[2])?;
                let tracks = self.disc.as_ref()?.tracks();
                let track = tracks.iter().find(|t| u32::from(t.number) == n);
                let after = || (n as usize == tracks.len() + 1).then(|| self.sectors());
                track.map(|t| t.start).or_else(after)
            }
            _ => None,
        }
    }

    /// What the disc says of a sector, in its Q channel, but for the check.
    fn position(&self, sector: u32) -> [u8; 10] {
        let sector = sector.min(self.sectors().saturating_sub(1));
        let track = self.disc.as_ref().and_then(|d| d.track_at(sector));
        let (kind, number, start) = track.map_or((TrackKind::Audio, 0, 0), |t| {
            (t.kind, u32::from(t.number), t.start)
        });
        let data = if kind == TrackKind::Audio { 0 } else { 0x40 };
        let [m, s, f] = time(sector.abs_diff(start));
        let [am, as_, af] = time(sector + LEAD_IN);
        let index = u8::from(sector >= start);
        [1 | data, bcd(number), index, m, s, f, 0, am, as_, af]
    }

    /// The byte of the subcode under the pickup, and the clocks until the
    /// next.
    pub fn subcode(&self, t: u64) -> (u8, u64) {
        let (sector, i, clocks) = self.pickup.subcode(t);
        let byte = match (sector.filter(|_| self.disc.is_some()), i) {
            (None, _) => 0,
            (_, 0) => 0x1F,
            (_, 1) => 0xFD,
            (Some(sector), _) => {
                let mut q = [0; 12];
                q[..10].copy_from_slice(&self.position(sector));
                let check = !q[..10].iter().fold(0u16, |crc, b| {
                    (0..8).fold(crc ^ u16::from(*b) << 8, |crc, _| {
                        crc << 1 ^ if crc & 0x8000 != 0 { 0x1021 } else { 0 }
                    })
                });
                q[10..].copy_from_slice(&check.to_be_bytes());
                (q[(i - 2) >> 3] >> (7 - ((i - 2) & 7)) & 1) << 6
            }
        };
        (byte, clocks)
    }

    // ----- reading -------------------------------------------------------------

    fn stop_reading(&mut self, t: u64) {
        self.reads = 0;
        self.reads_at = NEVER;
        self.pickup.hold(t, self.sector);
    }

    fn sector_came(&mut self, t: u64) {
        let busy = self.phase == Phase::DataIn && self.asks;
        if !self.data.is_empty() || busy || std::mem::take(&mut self.late) {
            // It went past while the last one was still being taken.
            let (_, ready) = self.pickup.seek_data(t, self.sector);
            self.reads_at = t + ready;
            self.came_at = self.reads_at - SECTOR as u64;
            return;
        }
        let mut sector = [0; SECTOR_BYTES];
        let past = self.sector >= self.sectors();
        let disc = self.disc.as_mut().filter(|_| !past);
        let read = disc.is_some_and(|d| d.read_sector(self.sector, &mut sector).is_ok());
        let Some(data) = disc::user_data(&sector).filter(|_| read) else {
            self.stop_reading(t);
            return self.fail(t, if past { NO_ADDRESS } else { UNREADABLE });
        };
        self.data = data.to_vec();
        self.sent = 0;
        self.came_at = t;
        self.sector += 1;
        self.reads -= 1;
        if self.reads == 0 {
            self.stop_reading(t);
        } else {
            self.reads_at = t + SECTOR as u64;
        }
        self.shake(t);
    }

    // ----- the audio -----------------------------------------------------------

    fn stop_audio(&mut self) {
        self.seeks_until = NEVER;
        self.sounds_at = NEVER;
        self.audio = Audio::Stopped;
    }

    /// The sound at `t`, every [`TICK`] clocks.
    pub fn sound(&mut self, t: u64) -> [f32; 2] {
        if self.audio == Audio::Plays && t >= self.sounds_at {
            self.way += STEP;
            if self.way >= STEPS {
                self.way -= STEPS;
                self.was = self.now;
                self.now = self.next_sample(t);
            }
        } else {
            self.was = [0; 2];
            self.now = [0; 2];
        }
        let way = self.way as f32 / STEPS as f32;
        std::array::from_fn(|i| {
            let (a, b) = (f32::from(self.was[i]), f32::from(self.now[i]));
            (a + (b - a) * way) / 32768.0
        })
    }

    fn cache(&mut self) {
        if self.cached == Some(self.plays) {
            return;
        }
        self.cached = Some(self.plays);
        let disc = self.disc.as_mut();
        // A track of data is silent.
        let read = disc.is_some_and(|d| {
            d.track_at(self.plays)
                .is_some_and(|t| t.kind == TrackKind::Audio)
                && d.read_sector(self.plays, &mut self.cache).is_ok()
        });
        if !read {
            self.cache.fill(0);
        }
    }

    fn next_sample(&mut self, t: u64) -> [i16; 2] {
        self.cache();
        let b = &self.cache[self.sample * 4..][..4];
        let sample = [[b[0], b[1]], [b[2], b[3]]].map(i16::from_le_bytes);
        self.sample += 1;
        if self.sample == SECTOR_BYTES / 4 {
            self.sample = 0;
            self.plays += 1;
            if self.plays > self.to {
                self.audio_ended(t);
            }
        }
        sample
    }

    fn audio_ended(&mut self, t: u64) {
        if self.end == End::Repeat {
            self.plays = self.from;
            self.sounds_at = NEVER;
            self.seeks_until = t + self.pickup.seek_audio(t, self.from, false);
            if self.waits == Waits::Repeat && self.next != Next::Command {
                // It offers a byte each time, which nobody has to take.
                self.byte = 0;
                self.data.clear();
                self.start(t, Phase::DataIn);
                self.asks = false;
                self.then(t, Next::Ask, MESSAGE);
            }
            return;
        }
        self.plays = self.plays.min(self.sectors().saturating_sub(1));
        self.audio = Audio::Stopped;
        self.sounds_at = NEVER;
        self.pickup.hold(t, self.plays);
        let speaks = matches!(self.phase, Phase::Status | Phase::Message);
        if self.end == End::Tell && self.next != Next::Command && !speaks {
            // The command that started it is done now, whichever has the
            // bus. A byte that waits there stays, and the status follows.
            let waiting = self.offers();
            self.then(t, Next::Nothing, 0);
            self.command.clear();
            let byte = self.byte;
            self.status(t, 0);
            if waiting {
                self.data = vec![0; 2];
                self.byte = byte;
            }
        }
    }

    // ----- states --------------------------------------------------------------

    pub fn fields(&mut self, io: &mut Io, t: u64) -> Done {
        self.pickup.fields(io, t)?;
        io.one_of(&mut self.phase, &PHASES)?;
        io.one_of(&mut self.next, &NEXTS)?;
        io.one_of(&mut self.waits, &WAITS)?;
        io.one_of(&mut self.audio, &AUDIO)?;
        io.one_of(&mut self.end, &ENDS)?;
        for v in [
            &mut self.asks,
            &mut self.acks,
            &mut self.reset,
            &mut self.late,
        ] {
            io.bool(v)?;
        }
        io.u8(&mut self.byte)?;
        io.u8(&mut self.written)?;
        for v in [
            &mut self.next_at,
            &mut self.takes_until,
            &mut self.reads_at,
            &mut self.seeks_until,
            &mut self.sounds_at,
        ] {
            io.u64(v)?;
            *v = (*v).max(t);
        }
        io.u64(&mut self.came_at)?;
        io.u64(&mut self.idle_since)?;
        self.came_at = self.came_at.min(t + CLOCK as u64 * 10);
        self.idle_since = self.idle_since.min(t);
        io.list(&mut self.command, 10)?;
        io.list(&mut self.data, DATA)?;
        io.place(&mut self.sent, DATA)?;
        io.u16(&mut self.error)?;
        for v in [
            &mut self.reads,
            &mut self.sector,
            &mut self.from,
            &mut self.to,
            &mut self.plays,
            &mut self.way,
        ] {
            io.u32(v)?;
        }
        io.place(&mut self.sample, SECTOR_BYTES / 4 - 1)?;
        for v in [&mut self.was, &mut self.now] {
            for v in v {
                let mut bits = *v as u16;
                io.u16(&mut bits)?;
                *v = bits as i16;
            }
        }
        if io.loads() {
            self.reads = self.reads.min(256);
            self.sector = self.sector.min(0x1F_FFFF);
            self.plays = self.plays.min(0x1F_FFFF);
            self.way %= STEPS;
            self.cached = None;
        }
        // One byte or more waits in a read's answer.
        if self.reads == 0 {
            self.reads_at = NEVER;
        }
        Ok(())
    }

    /// All but the disc, to save.
    pub fn without_disc(&self) -> Drive {
        Drive {
            disc: None,
            pickup: self.pickup.clone(),
            command: self.command.clone(),
            data: self.data.clone(),
            cache: Box::new([0; SECTOR_BYTES]),
            ..*self
        }
    }
}
