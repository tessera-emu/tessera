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
//! Not yet: CD audio and XA audio (XA sectors are skipped while XA is on),
//! the drive's volume, `.sbi` subchannel data, and changing discs.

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
const INT_ERROR: u8 = 5;

mod stat {
    pub const ERROR: u8 = 1 << 0;
    pub const MOTOR: u8 = 1 << 1;
    pub const SHELL_OPEN: u8 = 1 << 4;
    pub const READING: u8 = 1 << 5;
    pub const SEEKING: u8 = 1 << 6;
}

/// An interrupt waiting to be raised: after `delay` more cycles, once the
/// one before is acknowledged.
#[derive(Debug, Clone)]
struct Answer {
    delay: u32,
    int: u8,
    bytes: Vec<u8>,
    /// Start reading when this one's raised (a read's seek is done).
    then_read: bool,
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
    /// Cycles to the next sector while reading.
    sector_wait: u32,
    sector: Box<[u8; SECTOR_BYTES]>,
    /// A sector read while an interrupt was still up, raised once it's
    /// acknowledged.
    sector_waiting: bool,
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
            sector_wait: 0,
            sector: Box::new([0; SECTOR_BYTES]),
            sector_waiting: false,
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

    /// Take the disc out.
    pub fn take(&mut self) -> Option<Box<dyn Disc>> {
        self.stat = stat::SHELL_OPEN;
        self.reading = false;
        self.disc.take()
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
            // The volume registers and the sound map: CD audio isn't
            // modeled yet.
            _ => {}
        }
    }

    /// The data FIFO, as DMA reads it: four bytes a word.
    pub fn dma_word(&mut self) -> u32 {
        u32::from_le_bytes([0; 4].map(|_| self.data.pop_front().unwrap_or(0)))
    }

    /// Let `cycles` pass: answers come due and sectors are read.
    pub fn tick(&mut self, cycles: u32) {
        if let Some(a) = self.answers.front_mut() {
            a.delay = a.delay.saturating_sub(cycles);
            if a.delay == 0 && self.int_flag == 0 {
                let a = self.answers.pop_front().unwrap();
                if a.int == INT_ACK || a.int == INT_ERROR {
                    self.busy = false;
                }
                if a.then_read {
                    self.stat = (self.stat & !stat::SEEKING) | stat::READING;
                    self.reading = true;
                    self.sector_wait = self.sector_time();
                } else {
                    self.raise(a.int, a.bytes);
                }
            }
        }
        if self.reading {
            if self.sector_wait > cycles {
                self.sector_wait -= cycles;
            } else {
                self.sector_wait = self.sector_time();
                self.read_sector();
            }
        }
    }

    // --- Inside ------------------------------------------------------------

    fn raise(&mut self, int: u8, bytes: Vec<u8>) {
        self.int_flag = int;
        self.response = bytes.into();
    }

    fn answer(&mut self, delay: u32, int: u8, bytes: Vec<u8>) {
        self.answers.push_back(Answer {
            delay,
            int,
            bytes,
            then_read: false,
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
        if disc.read_sector(at, &mut self.sector).is_err() {
            self.reading = false;
            self.stat = (self.stat & !stat::READING) | stat::ERROR;
            self.raise(INT_ERROR, vec![self.stat, 0x04]);
            return;
        }
        // With XA on, XA audio sectors go to the sound chip, not the CPU.
        let submode = self.sector[18];
        if self.mode & 0x40 != 0 && self.sector[15] == 2 && submode & 0x44 == 0x44 {
            return;
        }
        if self.int_flag != 0 {
            self.sector_waiting = true;
        } else {
            self.raise(INT_DATA, vec![self.stat]);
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
        self.busy = true;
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
                    // Reading starts once the seek is done: no interrupt of
                    // its own, the first sector says it.
                    self.answers.push_back(Answer {
                        delay: seek.unwrap_or(0) + 1,
                        int: 0,
                        bytes: vec![],
                        then_read: true,
                    });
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
            // Mute, Demute.
            0x0B | 0x0C => self.answer(ACK, INT_ACK, vec![s]),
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
            0x11 => {
                let at = self.position.saturating_sub(1);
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
            0x03..=0x05 => self.answer(ACK, INT_ACK, vec![s]),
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
