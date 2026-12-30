//! The Sega CD's drive: a small computer of its own that is told ten
//! digits and answers ten, 75 times a second, and turns the disc.
//!
//! What it says and how long it takes are from Krikzz's logs of a real
//! drive, which came with *mcd-verificator*. A sector here is counted from
//! the first track's start, at 00:02:00, so the two seconds before it are
//! below zero.

use tessera_core::disc::{SECTOR_BYTES, SECTORS_PER_SECOND};
use tessera_core::{Disc, StateError, StateReader, StateWriter, TrackKind};

/// What the drive is doing, the first digit of every answer. Stopped is
/// what it says while it comes to rest or starts up; at rest with a disc
/// it is ready.
const STOPPED: u8 = 0x0;
const PLAYING: u8 = 0x1;
const SEEKING: u8 = 0x2;
const SCANNING: u8 = 0x3;
const PAUSED: u8 = 0x4;
const OPEN: u8 = 0x5;
const READY: u8 = 0x9;
/// Crossing the disc by a count of its turns, not to a time.
const SKIPPING: u8 = 0xA;
const NO_DISC: u8 = 0xB;
const AT_END: u8 = 0xC;

/// The second digit when the drive has nothing to report yet.
const NOTHING: u8 = 0xF;

/// Frames for a disc to come up to speed, and then to read its table of
/// contents: the logs have 60 to 80 and 10 to 100.
const SPIN_UP: u16 = 70;
const READ_CONTENTS: u16 = 30;
/// Frames before a drive told to stop says anything else.
const STOPPING: u16 = 13;
/// Frames to find a track's entry in the table of contents: the first
/// time, with the head elsewhere, and after that.
const FIND_ENTRY: u16 = 20;
const NEXT_ENTRY: u16 = 2;
/// Frames any seek takes, and as many more from the table of contents.
/// The head comes down this many sectors short and reads up to the place.
const SEEK: u32 = 17;
/// Sectors the head crosses in a frame of a long seek, about.
const SECTORS_A_FRAME: u32 = 2250;
/// The drive calls a seek done three sectors before the one asked for.
const SHORT: i32 = 3;
/// Sectors in one turn of the disc, taken as the same everywhere: there
/// are about 9 at the middle and 23 at the edge. As BlastEm has it.
const TURN: i32 = 15;
/// Sectors skipped in each frame of a fast play.
const SCAN: i32 = 30;
/// The loudest the fader goes.
const LOUDEST: u16 = 0x400;
/// Samples of one sector: 588 of left and right.
const SAMPLES: usize = SECTOR_BYTES / 2;
/// The most sound kept for a listener who isn't taking it.
const MOST_HEARD: usize = 8 * SAMPLES;

const SYNC: [u8; 12] = [0, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0];

/// The disc in the tray. A copy of a drive is made with an empty tray: a
/// disc can't be in two.
#[derive(Default)]
struct Tray(Option<Box<dyn Disc>>);

impl Clone for Tray {
    fn clone(&self) -> Tray {
        Tray(None)
    }
}

#[derive(Clone)]
pub struct Drive {
    tray: Tray,
    /// What it is doing, and what it goes on to when a seek is done.
    doing: u8,
    then: u8,
    /// What it was last asked to report, and for which track.
    report: u8,
    entry: u8,
    /// It has read the table of contents since it was reset.
    knows: bool,
    /// Frames until a drive that is starting or stopping is ready; until a
    /// seek is done; and until it has something to report.
    spinning: u16,
    seeking: u16,
    busy: u16,
    /// The head is at the table of contents, before the first track.
    at_contents: bool,
    /// The sector under the head, and the one a seek is going to.
    at: i32,
    to: i32,
    /// The console is listening, and gets an interrupt with each answer.
    pub listening: bool,
    /// Nothing has been said to it since it was reset.
    fresh: bool,
    pub says: [u8; 10],
    pub told: [u8; 10],
    /// The sector that was last under the head while playing.
    sector: Box<[u8; SECTOR_BYTES]>,
    /// The fader: where it is going and where it is.
    loud: u16,
    loud_now: u16,
    /// Sound played and not yet heard, left and right.
    heard: Vec<i16>,
    /// Enough sound has gathered to start on, and how far into the first
    /// sample the listener is.
    flowing: bool,
    into: f64,
}

fn bcd(n: u32) -> [u8; 2] {
    [(n / 10 % 10) as u8, (n % 10) as u8]
}

/// Minutes, seconds and frames as six digits.
fn time(sectors: u32) -> [u8; 6] {
    let (m, s, f) = (sectors / (60 * SECTORS_PER_SECOND), sectors / SECTORS_PER_SECOND % 60, sectors % SECTORS_PER_SECOND);
    let (m, s, f) = (bcd(m), bcd(s), bcd(f));
    [m[0], m[1], s[0], s[1], f[0], f[1]]
}

impl Drive {
    pub fn new() -> Drive {
        let mut drive = Drive {
            tray: Tray(None),
            doing: NO_DISC,
            then: PAUSED,
            report: NOTHING,
            entry: 0,
            knows: false,
            spinning: 0,
            seeking: 0,
            busy: 0,
            at_contents: true,
            at: 0,
            to: 0,
            listening: false,
            fresh: true,
            says: [0; 10],
            told: [0; 10],
            sector: Box::new([0; SECTOR_BYTES]),
            loud: LOUDEST,
            loud_now: LOUDEST,
            heard: Vec::new(),
            flowing: false,
            into: 0.0,
        };
        drive.reset();
        drive
    }

    /// A disc goes in, or the one there comes out, as if the lid had been
    /// opened and shut. The one that was there is handed back.
    pub fn insert(&mut self, disc: Option<Box<dyn Disc>>) -> Option<Box<dyn Disc>> {
        let was = std::mem::replace(&mut self.tray.0, disc);
        self.reset();
        was
    }

    /// The lid is opened by hand: whatever the drive was doing ends, it
    /// says it is open, and the disc comes out.
    pub fn open(&mut self) -> Option<Box<dyn Disc>> {
        let was = self.tray.0.take();
        self.reset();
        self.doing = OPEN;
        was
    }

    pub fn take(&mut self) -> Option<Box<dyn Disc>> {
        self.tray.0.take()
    }

    pub fn has_disc(&self) -> bool {
        self.tray.0.is_some()
    }

    /// The drive is reset. It says it is stopped until it is told
    /// something: the BIOS starts it over if it says anything else first.
    pub fn reset(&mut self) {
        self.doing = if self.has_disc() { STOPPED } else { NO_DISC };
        self.report = NOTHING;
        self.knows = false;
        self.spinning = if self.has_disc() { SPIN_UP } else { 0 };
        self.seeking = 0;
        self.busy = 0;
        self.at_contents = true;
        self.at = 0;
        self.fresh = true;
        self.says = [0, 0, 0, 0, 0, 0, 0, 0, 0, 0xF];
    }

    /// Whether what is under the head is data and not sound: so the gate
    /// array says while nothing plays, too.
    pub fn data(&self) -> bool {
        !(matches!(self.doing, PLAYING | SCANNING) && !self.on_data())
    }

    fn on_data(&self) -> bool {
        let Some(disc) = &self.tray.0 else { return false };
        let track = match u32::try_from(self.at) {
            Ok(at) => disc.track_at(at),
            Err(_) => disc.tracks().first(),
        };
        track.is_some_and(|t| t.kind != TrackKind::Audio)
    }

    // ----- what it is told ---------------------------------------------------

    /// The tenth digit has come: the ten are a command.
    pub fn tell(&mut self) {
        self.fresh = false;
        let told = self.told;
        let place = || {
            let n = |i: usize| i32::from(told[i] * 10 + told[i + 1]);
            (n(2) * 60 + n(4)) * SECTORS_PER_SECOND as i32 + n(6) - 150
        };
        if !self.has_disc() || self.doing == OPEN {
            match told[0] {
                0xC if self.doing == OPEN => self.reset(),
                0xD => self.doing = OPEN,
                _ => {}
            }
            return;
        }
        match told[0] {
            0x1 => {
                self.doing = STOPPED;
                self.spinning = 0;
                self.seeking = 0;
                self.at_contents = true;
                self.report = NOTHING;
                self.busy = STOPPING;
            }
            0x2 => {
                self.report = told[3];
                // Asked about the disc, a stopped drive starts again.
                if self.doing == STOPPED && self.spinning == 0 && self.report >= 3 {
                    self.spinning = SPIN_UP;
                }
                if self.report == 5 {
                    // The entries are only in the table of contents, and
                    // going there for one stops whatever was playing.
                    self.entry = told[4] * 10 + told[5];
                    if self.doing != STOPPED {
                        self.doing = READY;
                    }
                    self.seeking = 0;
                    self.busy = if self.at_contents { NEXT_ENTRY } else { FIND_ENTRY };
                    self.at_contents = true;
                }
            }
            0x3 => self.seek(place(), PLAYING),
            0x4 => self.seek(place(), PAUSED),
            0x6 if matches!(self.doing, PLAYING | SCANNING) => self.doing = PAUSED,
            0x7 if matches!(self.doing, PAUSED | SCANNING) => self.doing = PLAYING,
            // At rest, the head has first to find a place to be: where it
            // last was, or the start of the disc. Not in the logs.
            0x6 | 0x7 if matches!(self.doing, STOPPED | READY) => {
                let place = if self.at_contents { 0 } else { self.at } + SHORT;
                self.seek(place, if told[0] == 0x6 { PAUSED } else { PLAYING });
            }
            // So many turns of the disc inward or outward, and then a
            // pause where that comes to. The BIOS does this before a seek
            // that has far to go.
            0xA if matches!(self.doing, PLAYING | PAUSED | SCANNING | AT_END) => {
                let turns = told[4..8].iter().fold(0, |sum, &digit| sum << 4 | i32::from(digit));
                let by = if told[3] != 0 { -turns } else { turns } * TURN;
                self.seek(self.at + by + SHORT, PAUSED);
                self.doing = SKIPPING;
            }
            0x8 | 0x9 if matches!(self.doing, PLAYING | PAUSED | SCANNING) => {
                self.doing = SCANNING;
                self.then = told[0];
            }
            0xD => {
                self.doing = OPEN;
                self.seeking = 0;
                self.spinning = 0;
            }
            _ => {}
        }
    }

    fn seek(&mut self, to: i32, then: u8) {
        let Some(disc) = &self.tray.0 else { return };
        let end = disc.lead_out() as i32;
        self.to = to.clamp(-150 + SHORT, end);
        let from = if self.at_contents { -150 } else { self.at };
        let mut frames = SEEK + (self.to - from).unsigned_abs() / SECTORS_A_FRAME;
        if self.at_contents {
            frames += SEEK;
        }
        if self.doing == STOPPED {
            frames += u32::from(if self.spinning != 0 { self.spinning } else { SPIN_UP });
        }
        self.spinning = 0;
        self.knows = true;
        self.at_contents = false;
        self.seeking = frames as u16;
        self.doing = SEEKING;
        self.then = then;
        if self.report > 2 {
            self.report = 0;
        }
    }

    // ----- a frame, 75 times a second ----------------------------------------

    /// A seventy-fifth of a second passes. The data sector that went under
    /// the head, if one did: the disc controller's to take.
    pub fn frame(&mut self) -> Option<&[u8; SECTOR_BYTES]> {
        if self.spinning != 0 {
            self.spinning -= 1;
            if self.spinning == 0 && self.doing == STOPPED {
                self.doing = READY;
                if !self.knows {
                    self.knows = true;
                    self.busy = READ_CONTENTS;
                }
            }
        }
        if matches!(self.doing, SEEKING | SKIPPING) {
            self.seeking = self.seeking.saturating_sub(1);
            if self.seeking == 0 {
                self.at = self.to - SHORT;
                self.doing = self.then;
            }
        }
        // It says where the head is, and then reads what is there.
        if !self.fresh {
            self.answer();
        }
        self.busy = self.busy.saturating_sub(1);
        let was = self.heard.len();
        let read = match self.doing {
            PLAYING => self.play(1),
            SCANNING => self.play(if self.then == 0x9 { -SCAN } else { SCAN }),
            _ => false,
        };
        // The fader goes on its way with nothing to play, too.
        if self.heard.len() == was {
            let step = (SAMPLES / 2) as u16;
            self.loud_now = if self.loud_now < self.loud { (self.loud_now + step).min(self.loud) } else { self.loud_now.saturating_sub(step).max(self.loud) };
        }
        read.then_some(&*self.sector)
    }

    /// The sector the last frame read.
    pub fn sector(&self) -> &[u8; SECTOR_BYTES] {
        &self.sector
    }

    /// The sector under the head is read, and the head moves on. Whether
    /// it was one of data.
    fn play(&mut self, step: i32) -> bool {
        let Some(disc) = &mut self.tray.0 else { return false };
        let end = disc.lead_out() as i32;
        if self.at >= end {
            self.doing = AT_END;
            return false;
        }
        let at = self.at;
        self.at = (self.at + step).clamp(-150, end);
        let first = disc.tracks().first().map_or(TrackKind::Audio, |t| t.kind);
        let kind = match u32::try_from(at) {
            Ok(sector) => {
                let kind = disc.track_at(sector).map_or(TrackKind::Audio, |t| t.kind);
                if disc.read_sector(sector, &mut self.sector).is_err() {
                    self.sector.fill(0);
                }
                kind
            }
            // Before the first track there is nothing but where it is.
            Err(_) => {
                self.sector.fill(0);
                first
            }
        };
        if kind == TrackKind::Audio {
            if self.heard.len() + SAMPLES > MOST_HEARD {
                self.heard.drain(..SAMPLES);
            }
            let loud = &mut self.loud_now;
            for pair in self.sector.as_chunks::<2>().0 {
                let sample = i32::from(i16::from_le_bytes(*pair));
                self.heard.push((sample * i32::from(*loud) / i32::from(LOUDEST)) as i16);
                // The fader moves a step with each sample of the left.
                if self.heard.len() & 1 == 0 && *loud != self.loud {
                    *loud = if *loud < self.loud { *loud + 1 } else { *loud - 1 };
                }
            }
            return false;
        }
        // An image may leave out the gap before a track: a sector of
        // nothing still says where it is.
        if self.sector[..12] != SYNC {
            self.sector[..12].copy_from_slice(&SYNC);
            let t = time((at + 150) as u32);
            self.sector[12..16].copy_from_slice(&[t[0] << 4 | t[1], t[2] << 4 | t[3], t[4] << 4 | t[5], if kind == TrackKind::Mode2 { 2 } else { 1 }]);
        }
        true
    }

    /// The ten digits it says: what it is doing, what is reported, six
    /// digits of that, a digit of flags, and one that makes them add up.
    fn answer(&mut self) {
        let mut says = [0; 10];
        let Some(disc) = &self.tray.0 else {
            let doing = if self.doing == OPEN { OPEN } else { NO_DISC };
            self.says = checked([doing, NOTHING, 0, 0, 0, 0, 0, 0, 1, 0]);
            return;
        };
        let moving = matches!(self.doing, PLAYING | SEEKING | SCANNING | PAUSED);
        let flags = u8::from(moving && self.on_data()) << 2 | u8::from(!matches!(self.doing, PLAYING | SCANNING));
        says[0] = self.doing;
        says[1] = NOTHING;
        says[8] = flags;
        let quiet = !self.knows || self.busy != 0 || self.spinning != 0 && self.report == NOTHING;
        if !quiet && self.doing != OPEN {
            let track = match u32::try_from(self.at) {
                Ok(at) => disc.track_at(at),
                Err(_) => disc.tracks().first(),
            };
            match self.report {
                // Where the head is, on the disc and in its track. A drive
                // that isn't at a place has none to give.
                0 | 1 if moving && self.doing != SEEKING => {
                    let sectors = match (self.report, track) {
                        (1, Some(t)) => (self.at - t.start as i32).unsigned_abs(),
                        _ => (self.at + 150) as u32,
                    };
                    says[1] = self.report;
                    says[2..8].copy_from_slice(&time(sectors));
                }
                2 if moving && self.doing != SEEKING => {
                    let number = bcd(track.map_or(0xAA, |t| u32::from(t.number)));
                    let inside = track.is_some_and(|t| self.at >= t.start as i32);
                    says[1] = 2;
                    says[2..8].copy_from_slice(&[number[0], number[1], 0, u8::from(inside), flags, 0]);
                }
                3 => {
                    says[1] = 3;
                    says[2..8].copy_from_slice(&time(disc.lead_out() + 150));
                }
                4 => {
                    let (first, last) = (bcd(disc.tracks().first().map_or(1, |t| u32::from(t.number))), bcd(disc.tracks().last().map_or(1, |t| u32::from(t.number))));
                    says[1] = 4;
                    says[2..8].copy_from_slice(&[first[0], first[1], last[0], last[1], 0, 0]);
                }
                5 => {
                    if let Some(t) = disc.tracks().iter().find(|t| t.number == self.entry) {
                        says[1] = 5;
                        says[2..8].copy_from_slice(&time(t.start + 150));
                        // A track of data is marked in the frames' tens.
                        says[6] |= u8::from(t.kind != TrackKind::Audio) << 3;
                        says[8] = self.entry % 10;
                    }
                }
                _ => {}
            }
        }
        self.says = checked(says);
    }

    // ----- sound -------------------------------------------------------------

    /// The fader's register: how loud, in its upper bits.
    pub fn fade_to(&mut self, value: u16) {
        self.loud = (value >> 4 & 0x7FF).min(LOUDEST);
    }

    /// Whether the fader is still on its way.
    pub fn fading(&self) -> bool {
        self.loud != self.loud_now
    }

    /// Add what has played to `out`, pairs of left and right, of which
    /// `ratio` of the disc's samples go to one. A little is kept back so
    /// that the sound doesn't run dry between two sectors.
    pub fn mix(&mut self, out: &mut [f32], ratio: f64, level: f32) {
        let pairs = self.heard.len() / 2;
        if !self.flowing {
            if pairs < 2 * SAMPLES / 2 {
                return;
            }
            self.flowing = true;
            self.into = 0.0;
        }
        let mut at = self.into;
        for frame in out.as_chunks_mut::<2>().0 {
            let i = at as usize;
            if i + 1 >= pairs {
                break;
            }
            let part = (at - i as f64) as f32;
            for side in 0..2 {
                let (a, b) = (f32::from(self.heard[i * 2 + side]), f32::from(self.heard[i * 2 + 2 + side]));
                frame[side] += (a + (b - a) * part) / 32768.0 * level;
            }
            at += ratio;
        }
        let gone = (at as usize).min(pairs);
        self.heard.drain(..gone * 2);
        self.into = at - gone as f64;
        let left = self.heard.len() / 2;
        if left < 2 {
            // Run dry: whatever plays next gathers again first.
            self.flowing = false;
            self.heard.clear();
        } else if left > 4 * SAMPLES / 2 {
            // The listener fell behind, as when the app was held.
            self.heard.drain(..(left - 2 * SAMPLES / 2) * 2);
        }
    }

    /// In a few words, for the diagnostics.
    pub fn describe(&self) -> String {
        let doing = match self.doing {
            STOPPED => "stopped",
            PLAYING => "playing",
            SEEKING | SKIPPING => "seeking",
            SCANNING => "playing fast",
            PAUSED => "paused",
            OPEN => "open",
            READY => "turning",
            NO_DISC => "no disc",
            _ => "at the end",
        };
        match self.doing {
            PLAYING | SCANNING | PAUSED => {
                let t = time((self.at + 150).max(0) as u32);
                format!("drive {doing} at {}{}:{}{}:{}{}", t[0], t[1], t[2], t[3], t[4], t[5])
            }
            _ => format!("drive {doing}"),
        }
    }

    pub fn save_state(&self, w: &mut StateWriter) {
        for byte in [self.doing, self.then, self.report, self.entry] {
            w.u8(byte);
        }
        for flag in [self.knows, self.at_contents, self.listening, self.fresh, self.flowing] {
            w.bool(flag);
        }
        for word in [self.spinning, self.seeking, self.busy, self.loud, self.loud_now] {
            w.u16(word);
        }
        w.u32(self.at as u32);
        w.u32(self.to as u32);
        w.u64(self.into.to_bits());
        w.bytes(&self.says);
        w.bytes(&self.told);
        w.bytes(&self.sector[..]);
        w.blob(&self.heard.iter().flat_map(|s| s.to_le_bytes()).collect::<Vec<u8>>());
    }

    pub fn load_state(&mut self, r: &mut StateReader) -> Result<(), StateError> {
        for byte in [&mut self.doing, &mut self.then, &mut self.report] {
            *byte = r.u8()? & 0xF;
        }
        self.entry = r.u8()?;
        for flag in [&mut self.knows, &mut self.at_contents, &mut self.listening, &mut self.fresh, &mut self.flowing] {
            *flag = r.bool()?;
        }
        for word in [&mut self.spinning, &mut self.seeking, &mut self.busy, &mut self.loud, &mut self.loud_now] {
            *word = r.u16()?;
        }
        self.loud = self.loud.min(LOUDEST);
        self.loud_now = self.loud_now.min(LOUDEST);
        // A disc holds at most 100 minutes.
        let most = 100 * 60 * SECTORS_PER_SECOND as i32;
        self.at = (r.u32()? as i32).clamp(-150, most);
        self.to = (r.u32()? as i32).clamp(-150, most);
        let into = f64::from_bits(r.u64()?);
        self.into = if into.is_finite() { into.clamp(0.0, 1.0) } else { 0.0 };
        r.bytes_into(&mut self.says)?;
        r.bytes_into(&mut self.told)?;
        r.bytes_into(&mut self.sector[..])?;
        let heard = r.blob()?;
        self.heard = heard.as_chunks::<2>().0.iter().take(MOST_HEARD).map(|s| i16::from_le_bytes(*s)).collect();
        self.heard.truncate(self.heard.len() & !1);
        // A state from a console with a disc, loaded into one without.
        if !self.has_disc() && self.doing != OPEN {
            self.doing = NO_DISC;
        }
        Ok(())
    }
}

/// The ten digits with the last made to bring their sum to fifteen.
fn checked(mut says: [u8; 10]) -> [u8; 10] {
    let sum: u8 = says[..9].iter().sum();
    says[9] = !sum & 0xF;
    says
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use tessera_core::{DiscError, Track};

    /// A disc with a track of data and two of sound. Every data sector
    /// has its number in its first bytes of data, and every sample of
    /// sound is its sector's number.
    pub struct Made(Vec<Track>);

    impl Made {
        pub fn new() -> Made {
            let track = |number, kind, start, length| Track { number, kind, start, pregap: if number == 1 { 0 } else { 150 }, length };
            Made(vec![track(1, TrackKind::Mode1, 0, 1000), track(2, TrackKind::Audio, 1150, 2000), track(3, TrackKind::Audio, 3300, 500)])
        }
    }

    impl Disc for Made {
        fn tracks(&self) -> &[Track] {
            &self.0
        }

        fn read_sector(&mut self, sector: u32, out: &mut [u8; SECTOR_BYTES]) -> Result<(), DiscError> {
            match self.track_at(sector).map(|t| t.kind) {
                Some(TrackKind::Audio) => {
                    for pair in out.as_chunks_mut::<2>().0 {
                        *pair = (sector as i16).to_le_bytes();
                    }
                }
                Some(kind) => {
                    let mut data = [0; 2048];
                    data[..4].copy_from_slice(&sector.to_be_bytes());
                    data[4..8].copy_from_slice(b"SEGA");
                    tessera_core::disc::cooked_sector(kind, sector, &data, out);
                }
                None => return Err(DiscError("past the end".into())),
            }
            Ok(())
        }
    }

    fn said(drive: &Drive) -> String {
        let s = drive.says;
        let hex = |d: &[u8]| d.iter().map(|d| format!("{d:X}")).collect::<String>();
        format!("{}.{}.{}", hex(&s[..2]), hex(&s[2..8]), hex(&s[8..]))
    }

    fn tell(drive: &mut Drive, digits: &str) {
        for (i, digit) in digits.chars().filter(|c| *c != '.').enumerate() {
            drive.told[i] = digit.to_digit(16).unwrap() as u8;
        }
        drive.tell();
    }

    fn frames(drive: &mut Drive, n: u32) {
        for _ in 0..n {
            drive.frame();
        }
    }

    #[test]
    fn with_no_disc_it_says_so_once_it_is_spoken_to() {
        let mut drive = Drive::new();
        drive.frame();
        assert_eq!(said(&drive), "00.000000.0F");
        tell(&mut drive, "00.000000.0F");
        drive.frame();
        assert_eq!(said(&drive), "BF.000000.14");
    }

    #[test]
    fn it_reads_the_contents_as_the_logged_drive_did() {
        let mut drive = Drive::new();
        drive.insert(Some(Box::new(Made::new())));
        tell(&mut drive, "20.040000.09");
        drive.frame();
        assert_eq!(said(&drive), "0F.000000.1F");
        frames(&mut drive, u32::from(SPIN_UP));
        assert_eq!(said(&drive), "9F.000000.16");
        frames(&mut drive, u32::from(READ_CONTENTS));
        assert_eq!(said(&drive), "94.010300.1D");
        // The disc ends at 3800 sectors and two seconds: 00:52:50.
        tell(&mut drive, "20.030000.0A");
        drive.frame();
        assert_eq!(said(&drive), "93.005250.16");
        // Each track's start, the first marked as data.
        tell(&mut drive, "20.050100.07");
        frames(&mut drive, u32::from(NEXT_ENTRY));
        assert_eq!(said(&drive), "9F.000000.16");
        drive.frame();
        assert_eq!(said(&drive), "95.000280.16");
        tell(&mut drive, "20.050200.06");
        frames(&mut drive, u32::from(NEXT_ENTRY) + 1);
        assert_eq!(said(&drive), "95.001725.20");
    }

    #[test]
    fn it_plays_from_three_sectors_short_and_hands_on_the_data() {
        let mut drive = Drive::new();
        drive.insert(Some(Box::new(Made::new())));
        tell(&mut drive, "20.040000.09");
        frames(&mut drive, u32::from(SPIN_UP + READ_CONTENTS) + 1);
        // To 00:02:02, the third sector.
        tell(&mut drive, "30.000202.08");
        drive.frame();
        assert_eq!(said(&drive), "2F.000000.59");
        frames(&mut drive, 2 * SEEK - 2);
        assert_eq!(drive.doing, SEEKING);
        tell(&mut drive, "20.000000.0D");
        // The two seconds before the first track have their times too.
        let sector = *drive.frame().unwrap();
        assert_eq!((said(&drive), &sector[12..16]), ("10.000174.4E".into(), &[0x00, 0x01, 0x74, 0x01][..]));
        drive.frame();
        let sector = *drive.frame().unwrap();
        assert_eq!((&sector[12..16], &sector[16..24]), (&[0x00, 0x02, 0x01, 0x01][..], &[0, 0, 0, 1, b'S', b'E', b'G', b'A'][..]));
        // Paused, it stays where it is.
        tell(&mut drive, "60.000000.09");
        assert!(drive.frame().is_none());
        assert_eq!(said(&drive), "40.000202.52");
    }

    #[test]
    fn it_skips_by_turns_and_stays_stopped_once_stopped() {
        let mut drive = Drive::new();
        drive.insert(Some(Box::new(Made::new())));
        frames(&mut drive, u32::from(SPIN_UP + READ_CONTENTS) + 1);
        tell(&mut drive, "30.003000.00");
        frames(&mut drive, 60);
        assert_eq!(drive.doing, PLAYING);
        // A hundred turns back, and paused where that comes to.
        let at = drive.at;
        tell(&mut drive, "A0.0F0064.00");
        assert_eq!(drive.doing, SKIPPING);
        drive.frame();
        assert_eq!(&said(&drive)[..2], "AF");
        while drive.doing == SKIPPING {
            drive.frame();
        }
        assert_eq!((drive.doing, drive.at), (PAUSED, at - 100 * TURN));
        // Stopped, it stays so until it is asked about the disc.
        tell(&mut drive, "10.000000.00");
        frames(&mut drive, 300);
        assert_eq!(drive.doing, STOPPED);
        tell(&mut drive, "20.030000.00");
        frames(&mut drive, u32::from(SPIN_UP));
        assert_eq!(drive.doing, READY);
        // And the fader gets where it is sent with nothing playing.
        drive.fade_to(if drive.loud == 0 { 0x400 << 4 } else { 0 });
        assert!(drive.fading());
        frames(&mut drive, 4);
        assert!(!drive.fading());
    }

    #[test]
    fn sound_comes_through_the_fader() {
        let mut drive = Drive::new();
        drive.insert(Some(Box::new(Made::new())));
        tell(&mut drive, "20.040000.09");
        frames(&mut drive, u32::from(SPIN_UP + READ_CONTENTS) + 1);
        // 00:17:28 is three sectors into the second track.
        tell(&mut drive, "30.001728.02");
        while drive.doing == SEEKING {
            drive.frame();
        }
        assert!(drive.frame().is_none(), "sound isn't the disc controller's");
        assert!(!drive.data());
        drive.frame();
        let mut out = [0.0; 200];
        drive.mix(&mut out, 1.0, 1.0);
        assert!((out[0] - 1150.0 / 32768.0).abs() < 1e-6 && out[0] == out[199], "{}", out[0]);
        // Faded out, it is silent within a sector or two.
        drive.fade_to(0);
        assert!(drive.fading());
        frames(&mut drive, 2);
        assert!(!drive.fading());
        drive.heard.clear();
        drive.frame();
        assert!(drive.heard.iter().all(|s| *s == 0));
    }
}
