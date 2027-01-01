//! The CD add-on: its memory, its registers, the drive and the speech chip.
//! The System Card, the program that runs the drive, is a card like any
//! other.

mod adpcm;
mod arcade;
mod drive;
mod pickup;

use tessera_core::disc::Disc;

use crate::CLOCK;
use crate::state::{Done, Io};
use adpcm::Adpcm;
use arcade::Arcade;
use drive::Drive;

const NEVER: u64 = u64::MAX;
/// Clocks a sector takes to go by.
const SECTOR: f64 = CLOCK / 75.0;
/// Clocks in a sample of the sound, which is made alongside the console's.
pub const TICK: u64 = 384;

/// How loud each is, and the console's own chip beside them, so that all
/// three fit.
const MUSIC: f32 = 0.85;
const SPEECH: f32 = 0.5;
pub const CONSOLE: f32 = 0.68;

/// The subcode's interrupt.
const SUBCODE: u8 = 0x10;

pub struct Cd {
    now: u64,
    /// When something happens by itself next.
    next: u64,
    drive: Drive,
    speech: Adpcm,
    /// In the slot with the newest System Card, for the games that want it.
    arcade: Arcade,
    /// Programs' memory: the unit's 64 KB, and a Super System Card's 192
    /// before it, or nothing.
    pub ram: Vec<u8>,
    sound_at: u64,

    enabled: u8,
    reset: u8,
    subcode: bool,
    subcode_at: u64,
    /// The sample of the audio the program can look at, which side's, and
    /// when the next is taken.
    heard: i16,
    right: bool,
    hears_at: u64,

    fader: u8,
    fades_since: u64,
    /// The speech's filters.
    filters: [f32; 3],
    pub out: Vec<[f32; 2]>,
}

const OWN: usize = 0x1_0000;
const SUPER: usize = 0x3_0000;
/// The bank on the bus the 256 KB start at.
const BANK: usize = 0x68;

impl Cd {
    /// `now` is the console's clock.
    pub fn new(disc: Option<Box<dyn Disc>>, super_card: bool, now: u64) -> Cd {
        let mut cd = Cd {
            now,
            next: 0,
            drive: Drive::new(disc),
            speech: Adpcm::new(now),
            arcade: Arcade::new(),
            ram: vec![0; OWN + if super_card { SUPER } else { 0 }],
            sound_at: (now / TICK + 1) * TICK,
            enabled: 0,
            reset: 0,
            subcode: false,
            subcode_at: now,
            heard: 0,
            right: true,
            hears_at: NEVER,
            fader: 0,
            fades_since: 0,
            filters: [0.0; 3],
            out: Vec::new(),
        };
        cd.find_next();
        cd
    }

    pub fn take_disc(&mut self) -> Option<Box<dyn Disc>> {
        self.drive.disc.take()
    }

    // ----- time ----------------------------------------------------------------

    fn find_next(&mut self) {
        self.next = self
            .drive
            .due()
            .min(self.speech.due())
            .min(self.sound_at)
            .min(self.subcode_at)
            .min(self.hears_at);
    }

    /// Clocks go by. Says whether something happened.
    #[inline]
    pub fn pass(&mut self, clocks: u32) -> bool {
        self.now += u64::from(clocks);
        let due = self.now >= self.next;
        if due {
            self.run();
        }
        due
    }

    fn run(&mut self) {
        while self.next <= self.now {
            let t = self.next;
            if self.drive.due() == t {
                self.drive.step(t);
            } else if self.speech.due() == t {
                self.speech.step(&mut self.drive, self.fader & 0x80 != 0);
            } else if self.sound_at == t {
                self.sound_at += TICK;
                self.sound(t);
            } else if self.hears_at == t {
                self.hears_at = NEVER;
                let edge = (t * 11 * SIDES / CLOCK_11) & 1;
                self.right = edge != 0;
                self.heard = self.drive.now[usize::from(self.right)];
            } else {
                self.subcode = true;
                self.subcode_at = NEVER;
            }
            self.find_next();
        }
    }

    /// How much is left of what the fader is on.
    fn fade(&self, t: u64, speech: bool) -> f32 {
        if self.fader & 8 == 0 || (self.fader & 2 != 0) != speech {
            return 1.0;
        }
        let seconds = if self.fader & 4 != 0 { 2.5 } else { 6.5 };
        let gone = t.saturating_sub(self.fades_since) as f64 / CLOCK / seconds;
        (1.0 - gone).max(0.0) as f32
    }

    fn sound(&mut self, t: u64) {
        let music = self.drive.sound(t);
        let fade = self.fade(t, false) * MUSIC;
        // The speech comes in steps, and starts and ends away from the
        // middle.
        let [was, level, smooth] = &mut self.filters;
        let v = self.speech.sound();
        *level = v - *was + 0.9975 * *level;
        *was = v;
        *smooth += 0.35 * (*level - *smooth);
        let speech = *smooth * self.fade(t, true) * SPEECH;
        self.out.push(music.map(|v| v * fade + speech));
    }

    // ----- the registers -------------------------------------------------------

    /// It asks for the processor.
    pub fn asks(&self) -> bool {
        self.requests() & self.enabled & 0x7C != 0
    }

    fn requests(&self) -> u8 {
        u8::from(self.speech.half) << 2
            | u8::from(self.speech.end) << 3
            | if self.subcode { SUBCODE } else { 0 }
            | self.drive.requests()
    }

    /// A register of bank 0xFF, from 0x1800.
    pub fn read(&mut self, port: u32) -> u8 {
        let v = match port & 0x3FF {
            0 => self.drive.signals(),
            1 => self.drive.read(),
            2 => self.enabled | u8::from(self.drive.acknowledged()) << 7,
            3 => self.requests() | u8::from(!self.right) << 1,
            4 => self.reset,
            5 => self.heard as u8,
            6 => (self.heard >> 8) as u8,
            7 => {
                let (byte, clocks) = self.drive.subcode(self.now);
                self.subcode = false;
                self.subcode_at = self.now + clocks;
                byte
            }
            8 => self.drive.take(self.now),
            port @ 9..=14 => self.speech.read(port, self.now),
            15 => self.fader,
            port @ 0xC0..=0xC3 if self.ram.len() > OWN => [0, 0xAA, 0x55, 3][port as usize & 3],
            port @ 0x200..=0x2FF if self.ram.len() > OWN => self.arcade.read(port, self.now),
            _ => 0xFF,
        };
        self.find_next();
        v
    }

    pub fn write(&mut self, port: u32, v: u8) {
        match port & 0x3FF {
            0 => self.drive.select(self.now),
            1 => self.drive.write(v),
            2 => {
                self.enabled = v & 0x7F;
                self.drive.acknowledge(self.now, v & 0x80 != 0);
            }
            4 => {
                self.reset = v & 15;
                self.drive.hold_reset(self.now, v & 2 != 0);
                if v & 2 != 0 {
                    self.subcode = false;
                    self.subcode_at = self.now;
                }
            }
            5 if self.hears_at == NEVER => {
                let edge = self.now * 11 * SIDES / CLOCK_11 + 1;
                self.hears_at = (edge * CLOCK_11).div_ceil(11 * SIDES);
            }
            port @ 8..=14 => self.speech.write(port, v, self.now, self.fader & 0x80 != 0),
            15 => {
                self.fader = v;
                self.fades_since = self.now;
            }
            port @ 0x200..=0x2FF if self.ram.len() > OWN => self.arcade.write(port, v, self.now),
            _ => {}
        }
        self.find_next();
    }

    // ----- the memory ----------------------------------------------------------

    #[inline]
    fn at(&self, addr: u32) -> Option<usize> {
        let first = BANK * 0x2000 + OWN + SUPER - self.ram.len();
        let at = (addr as usize).checked_sub(first)?;
        (at < self.ram.len()).then_some(at)
    }

    #[inline]
    pub fn read_ram(&mut self, addr: u32) -> u8 {
        if addr >> 15 == 0x40 >> 2 && self.ram.len() > OWN {
            return self.arcade.read_data(addr >> 13, self.now);
        }
        self.at(addr).map_or(0xFF, |at| self.ram[at])
    }

    #[inline]
    pub fn write_ram(&mut self, addr: u32, v: u8) {
        if addr >> 15 == 0x40 >> 2 && self.ram.len() > OWN {
            return self.arcade.write_data(addr >> 13, v, self.now);
        }
        if let Some(at) = self.at(addr) {
            self.ram[at] = v;
        }
    }

    // ----- states --------------------------------------------------------------

    pub fn save(&self, io: &mut Io) -> Done {
        Cd {
            drive: self.drive.without_disc(),
            speech: self.speech.clone(),
            arcade: self.arcade.clone(),
            ram: self.ram.clone(),
            out: Vec::new(),
            ..*self
        }
        .fields(io)
    }

    pub fn fields(&mut self, io: &mut Io) -> Done {
        io.u64(&mut self.now)?;
        // A few years.
        self.now = self.now.min(1 << 46);
        let t = self.now;
        self.drive.fields(io, t)?;
        self.speech.fields(io, t)?;
        self.arcade.fields(io, t)?;
        io.bytes(&mut self.ram)?;
        io.u8(&mut self.enabled)?;
        io.u8(&mut self.reset)?;
        io.u8(&mut self.fader)?;
        io.bool(&mut self.subcode)?;
        io.bool(&mut self.right)?;
        for v in [&mut self.sound_at, &mut self.subcode_at, &mut self.hears_at] {
            io.u64(v)?;
            *v = (*v).max(t);
        }
        io.u64(&mut self.fades_since)?;
        let mut heard = self.heard as u16;
        io.u16(&mut heard)?;
        self.heard = heard as i16;
        for v in &mut self.filters {
            io.f32(v)?;
            *v = if v.is_finite() { *v } else { 0.0 };
        }
        if io.loads() {
            self.sound_at = self.sound_at.min(t + TICK);
            self.out.clear();
        }
        self.find_next();
        Ok(())
    }
}

/// The console's clock is this many elevenths a second, and the audio
/// samples' sides change so often.
const CLOCK_11: u64 = 236_250_000;
const SIDES: u64 = 176_400;

#[cfg(test)]
mod tests {
    use super::*;
    use tessera_core::disc::{DiscError, SECTOR_BYTES, Track, TrackKind, cooked_sector};
    use tessera_core::{StateReader, StateWriter};

    /// 100 sectors of music, a loud one each second, then 100 of data whose
    /// bytes are their sector's number.
    struct Numbered(Vec<Track>);

    impl Disc for Numbered {
        fn tracks(&self) -> &[Track] {
            &self.0
        }

        fn read_sector(&mut self, n: u32, out: &mut [u8; SECTOR_BYTES]) -> Result<(), DiscError> {
            if n < 100 {
                out.fill(if n.is_multiple_of(75) { 0x30 } else { 0 });
            } else {
                cooked_sector(TrackKind::Mode1, n, &[n as u8; 2048], out);
            }
            Ok(())
        }
    }

    fn cd() -> Cd {
        let track = |number, kind, start| Track {
            number,
            kind,
            start,
            pregap: 0,
            length: 100,
        };
        let tracks = vec![
            track(1, TrackKind::Audio, 0),
            track(2, TrackKind::Mode1, 100),
        ];
        Cd::new(Some(Box::new(Numbered(tracks))), true, 0)
    }

    /// Wait for the bus to ask for a byte, or to be free.
    fn wait(cd: &mut Cd) -> u8 {
        for _ in 0..30_000_000 {
            let signals = cd.read(0);
            if signals & 0x40 != 0 || signals == 0 && cd.drive.due() > cd.now + 100_000 {
                return signals;
            }
            cd.pass(3);
        }
        panic!("the bus stays at {:02X}", cd.read(0));
    }

    /// Take the byte on the bus.
    fn shake(cd: &mut Cd) -> u8 {
        let v = cd.read(1);
        cd.write(2, 0x80);
        cd.pass(12);
        cd.write(2, 0);
        v
    }

    fn give(cd: &mut Cd, command: &[u8]) {
        cd.write(1, 0x81);
        cd.write(0, 0x81);
        cd.pass(80_000);
        for byte in command {
            assert_eq!(wait(cd), 0xD0);
            cd.write(1, *byte);
            shake(cd);
        }
    }

    /// The answer, and the status.
    fn answer(cd: &mut Cd) -> (Vec<u8>, u8) {
        let mut data = Vec::new();
        while wait(cd) == 0xC8 {
            data.push(cd.read(8));
            cd.pass(30);
        }
        assert_eq!(cd.read(0), 0xD8);
        let status = shake(cd);
        assert_eq!(wait(cd), 0xF8);
        assert_eq!(shake(cd), 0);
        cd.pass(3000);
        assert_eq!(cd.read(0), 0);
        (data, status)
    }

    #[test]
    fn it_reads_sectors_and_the_directory() {
        let mut cd = cd();
        give(&mut cd, &[8, 0, 0, 120, 3, 0]);
        let (data, status) = answer(&mut cd);
        assert_eq!((data.len(), status), (3 * 2048, 0));
        assert!((0..3).all(|i| data[i * 2048..][..2048] == [120 + i as u8; 2048]));
        for (mode, track, time) in [
            (0, 0, [1, 2, 0, 0]),
            (1, 0, [0, 4, 0x50, 0]),
            (2, 2, [0, 3, 0x25, 4]),
        ] {
            give(&mut cd, &[0xDE, mode, track, 0, 0, 0, 0, 0, 0, 0]);
            assert_eq!(answer(&mut cd), (time.to_vec(), 0));
        }
        // No such track, and why.
        give(&mut cd, &[0xDE, 2, 3, 0, 0, 0, 0, 0, 0, 0]);
        assert_eq!(answer(&mut cd), (Vec::new(), 2));
        give(&mut cd, &[3, 0, 0, 0, 10, 0]);
        assert_eq!(answer(&mut cd).0, [0x70, 0, 5, 0, 0, 0, 0, 2, 0, 0x21]);
    }

    #[test]
    fn it_plays_a_passage_and_says_when_it_ends() {
        let mut cd = cd();
        give(&mut cd, &[0xD8, 0, 0, 0, 0, 75, 0, 0, 0, 0]);
        assert_eq!(answer(&mut cd).1, 0);
        give(&mut cd, &[0xD9, 2, 0, 0, 0, 84, 0, 0, 0, 0]);
        cd.out.clear();
        // Ten sectors, the first one loud.
        assert_eq!(answer(&mut cd).1, 0);
        let loud = cd.out.iter().filter(|v| v[0] > 0.1).count() as f64;
        assert!((loud / (SECTOR / TICK as f64) - 1.0).abs() < 0.01, "{loud}");
        // It can't stop what doesn't play.
        give(&mut cd, &[0xDA, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
        assert_eq!(answer(&mut cd).1, 2);
    }

    /// A state taken anywhere in a read into the speech's memory goes on the
    /// same, and a damaged one does no harm.
    #[test]
    fn a_state_goes_on_as_the_drive_did() {
        let mut one = cd();
        one.write(0x0E, 14);
        one.write(0x0B, 2);
        give(&mut one, &[8, 0, 0, 110, 4, 0]);
        one.write(0x0D, PLAYS_ON);
        let mut random = 1u32;
        for round in 0..60 {
            one.pass(95_000);
            let mut w = StateWriter::new();
            one.save(&mut Io::Save(&mut w)).unwrap();
            let state = w.into_bytes();
            let mut other = cd();
            other
                .fields(&mut Io::Load(&mut StateReader::new(&state)))
                .unwrap();
            one.out.clear();
            let go = |cd: &mut Cd| (0..30_000).for_each(|_| _ = cd.pass(3));
            go(&mut other);
            let heard = std::mem::take(&mut other.out);
            let mut same = cd();
            same.fields(&mut Io::Load(&mut StateReader::new(&state)))
                .unwrap();
            go(&mut same);
            assert!(
                heard == same.out && same.read(0) == other.read(0),
                "{round}"
            );

            let mut bad = state;
            for _ in 0..1 + round % 20 {
                random ^= random << 13;
                random ^= random >> 17;
                random ^= random << 5;
                let at = if round % 2 == 0 { 2600 } else { bad.len() };
                let at = random as usize % at;
                bad[at] = (random >> 24) as u8;
            }
            if other
                .fields(&mut Io::Load(&mut StateReader::new(&bad)))
                .is_ok()
            {
                go(&mut other);
            }
        }
    }

    const PLAYS_ON: u8 = 0x20;
}
