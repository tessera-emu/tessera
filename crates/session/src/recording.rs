//! Recordings of play: the machine as it was, and the buttons pressed on
//! every frame after. Playing one back runs the game again with the same
//! input, so it's exact and small (a few KB a minute), and works only while
//! the emulation is exactly the same. A checksum each second says when it
//! isn't.
//!
//! The file (`recordings/<game>-001.trec`), little-endian:
//!
//! ```text
//! "TREC" | version u16 | system id (u8 len + bytes) | game's CRC-32 u32
//! cheats in effect: u32 count, then a u32-prefixed string each
//! state: a u32-prefixed save state
//! input: u32 runs, then each: frames u32, buttons u32, more u8,
//!        and when that has 1, six i16: left x y, right x y, triggers l r,
//!        and when it has 2, the light gun: u8 (1 its trigger, 2 it's on
//!        the screen) and two i16, where; and when it has 4, the system's
//!        own keyboard: a u64. Version 1 has no guns, and 2 no keys.
//! checks: u32 count, then a u32 each
//! ```

use std::path::Path;

use tessera_core::{Gun, InputState, StateError, StateReader, StateWriter, System};

pub(crate) const MAGIC: [u8; 4] = *b"TREC";
const VERSION: u16 = 3;
/// Frames between checksums of the machine's memory.
const CHECK_INTERVAL: u32 = 60;

/// Buttons held on one frame, as a file keeps them. The sticks and triggers
/// are rounded; the game gets the same rounding while it's recorded.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Frame {
    buttons: u32,
    analog: [i16; 6],
    /// The light gun's trigger, whether it's on the screen, and where.
    gun: (bool, bool, [i16; 2]),
    keys: u64,
}

impl Frame {
    pub fn of(i: &InputState) -> Self {
        let round = |v: f32| (v.clamp(-1.0, 1.0) * 32767.0).round() as i16;
        let (l, r, t) = (i.left_stick, i.right_stick, i.triggers);
        let (x, y) = i.gun.at.unwrap_or_default();
        Self {
            buttons: i.bits(),
            analog: [l.0, l.1, r.0, r.1, t.0, t.1].map(round),
            gun: (i.gun.trigger, i.gun.at.is_some(), [x, y].map(round)),
            keys: i.keys,
        }
    }

    pub fn input(&self) -> InputState {
        let [lx, ly, rx, ry, tl, tr] = self.analog.map(|v| f32::from(v) / 32767.0);
        let mut i = InputState::from_bits(self.buttons);
        (i.left_stick, i.right_stick, i.triggers) = ((lx, ly), (rx, ry), (tl, tr));
        let (trigger, on_screen, at) = self.gun;
        let [x, y] = at.map(|v| f32::from(v) / 32767.0);
        i.gun = Gun { at: on_screen.then_some((x, y)), trigger };
        i.keys = self.keys;
        i
    }
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Recording {
    pub system: String,
    /// The CRC-32 of the game it's of.
    pub game: u32,
    /// The codes of the cheats in effect.
    pub cheats: Vec<String>,
    /// The machine as it started.
    pub state: Vec<u8>,
    runs: Vec<(u32, Frame)>,
    checks: Vec<u32>,
    frames: u32,
}

impl Recording {
    pub fn new(system: &str, game: u32, cheats: Vec<String>, state: Vec<u8>) -> Self {
        Self { system: system.into(), game, cheats, state, ..Self::default() }
    }

    /// How many frames it's of.
    pub fn frames(&self) -> u32 {
        self.frames
    }

    /// Add a frame, before the game runs it.
    pub fn push(&mut self, frame: Frame) {
        self.frames += 1;
        match self.runs.last_mut() {
            Some((n, last)) if *last == frame => *n += 1,
            _ => self.runs.push((1, frame)),
        }
    }

    /// Note the machine's memory, after it ran the last frame added.
    pub fn check(&mut self, system: &dyn System) {
        if self.frames.is_multiple_of(CHECK_INTERVAL) {
            self.checks.push(checksum(system));
        }
    }

    pub fn to_bytes(&self) -> Vec<u8> {
        let mut w = StateWriter::new();
        w.section(MAGIC, VERSION);
        w.u8(self.system.len() as u8);
        w.bytes(self.system.as_bytes());
        w.u32(self.game);
        w.u32(self.cheats.len() as u32);
        self.cheats.iter().for_each(|c| w.blob(c.as_bytes()));
        w.blob(&self.state);
        w.u32(self.runs.len() as u32);
        for (n, f) in &self.runs {
            w.u32(*n);
            w.u32(f.buttons);
            let analog = f.analog != [0; 6];
            let (trigger, on_screen, at) = f.gun;
            let gun = trigger || on_screen;
            w.u8(analog as u8 | (gun as u8) << 1 | ((f.keys != 0) as u8) << 2);
            if analog {
                f.analog.iter().for_each(|v| w.u16(*v as u16));
            }
            if gun {
                w.u8(trigger as u8 | (on_screen as u8) << 1);
                at.iter().for_each(|v| w.u16(*v as u16));
            }
            if f.keys != 0 {
                w.u64(f.keys);
            }
        }
        w.u32(self.checks.len() as u32);
        self.checks.iter().for_each(|c| w.u32(*c));
        w.into_bytes()
    }

    pub fn from_bytes(data: &[u8]) -> Result<Self, String> {
        Self::parse(data).map_err(|e| match e {
            StateError::BadMagic { .. } => "it isn't a Tessera recording".into(),
            StateError::UnsupportedVersion { version, .. } => format!("it's from a newer Tessera (version {version})"),
            StateError::UnexpectedEof => "the file is cut short".into(),
            StateError::NotYet | StateError::OtherBios => e.to_string(),
        })
    }

    fn parse(data: &[u8]) -> Result<Self, StateError> {
        let mut r = StateReader::new(data);
        let version = r.section(MAGIC)?;
        if !(1..=VERSION).contains(&version) {
            return Err(StateError::UnsupportedVersion { section: MAGIC, version });
        }
        let text = |b: &[u8]| String::from_utf8_lossy(b).into_owned();
        let mut system = vec![0; r.u8()? as usize];
        r.bytes_into(&mut system)?;
        let mut rec = Self { system: text(&system), game: r.u32()?, ..Self::default() };
        // Counts come from the file: nothing is set aside for them up front.
        for _ in 0..r.u32()? {
            rec.cheats.push(text(r.blob()?));
        }
        rec.state = r.blob()?.to_vec();
        for _ in 0..r.u32()? {
            let n = r.u32()?;
            let mut f = Frame { buttons: r.u32()?, ..Frame::default() };
            let more = r.u8()?;
            if more & 1 != 0 {
                for v in &mut f.analog {
                    *v = r.u16()? as i16;
                }
            }
            if more & 2 != 0 {
                let flags = r.u8()?;
                f.gun = (flags & 1 != 0, flags & 2 != 0, [r.u16()? as i16, r.u16()? as i16]);
            }
            if more & 4 != 0 {
                f.keys = r.u64()?;
            }
            rec.frames = rec.frames.saturating_add(n);
            rec.runs.push((n, f));
        }
        for _ in 0..r.u32()? {
            rec.checks.push(r.u32()?);
        }
        Ok(rec)
    }

    pub fn read(path: &Path) -> Result<Self, String> {
        std::fs::read(path).map_err(|e| e.to_string()).and_then(|d| Self::from_bytes(&d))
    }
}

/// A recording being played back.
pub struct Playback {
    rec: Recording,
    run: usize,
    /// Frames of that run already played.
    of_run: u32,
    played: u32,
    /// The first frame the machine wasn't as recorded.
    strayed: Option<u32>,
}

impl Playback {
    pub fn new(rec: Recording) -> Self {
        Self { rec, run: 0, of_run: 0, played: 0, strayed: None }
    }

    pub fn recording(&self) -> &Recording {
        &self.rec
    }

    pub fn played(&self) -> u32 {
        self.played
    }

    pub fn strayed(&self) -> Option<u32> {
        self.strayed
    }

    /// The next frame's input; `None` at the end.
    pub fn advance(&mut self) -> Option<InputState> {
        while self.rec.runs.get(self.run).is_some_and(|(n, _)| self.of_run >= *n) {
            self.run += 1;
            self.of_run = 0;
        }
        let (_, frame) = self.rec.runs.get(self.run)?;
        self.of_run += 1;
        self.played += 1;
        Some(frame.input())
    }

    /// Compare the machine with the recording after a frame. True the first
    /// time they differ.
    pub fn check(&mut self, system: &dyn System) -> bool {
        if self.strayed.is_some() || !self.played.is_multiple_of(CHECK_INTERVAL) {
            return false;
        }
        let at = (self.played / CHECK_INTERVAL) as usize - 1;
        let strayed = self.rec.checks.get(at).is_some_and(|c| *c != checksum(system));
        self.strayed = strayed.then_some(self.played);
        strayed
    }
}

/// A checksum of all the system's memory, as its regions show it.
pub fn checksum(system: &dyn System) -> u32 {
    let mut buf = Vec::new();
    system.memory_regions().iter().fold(0, |sum, r| {
        buf.resize(r.size, 0);
        system.read_memory(r.id, 0, &mut buf);
        sum.rotate_left(1) ^ tessera_loader::crc32(&buf)
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use tessera_core::Button;

    #[test]
    fn frames_come_back_in_order_from_a_file() {
        let mut held = InputState::default();
        held.set(Button::Start, true);
        let mut tilted = held;
        tilted.left_stick = (0.5, -1.0);
        let mut aimed = held;
        aimed.gun = Gun { at: Some((0.25, 0.75)), trigger: true };
        aimed.keys = 1 << 60 | 1;
        let given = [InputState::default(), InputState::default(), held, tilted, tilted, aimed];
        let mut rec = Recording::new("gb", 0x1234, vec!["014200C1".into()], vec![1, 2, 3]);
        given.iter().for_each(|i| rec.push(Frame::of(i)));
        assert_eq!((rec.frames(), rec.runs.len()), (6, 4));

        let back = Recording::from_bytes(&rec.to_bytes()).unwrap();
        assert_eq!(back, rec);
        let mut play = Playback::new(back);
        for i in &given {
            // As the game got it while recording.
            assert_eq!(play.advance().unwrap(), Frame::of(i).input());
        }
        assert_eq!((play.advance(), play.played()), (None, 6));
    }

    #[test]
    fn other_files_are_refused() {
        let bytes = Recording::new("gb", 1, Vec::new(), vec![0; 50]).to_bytes();
        for n in 0..bytes.len() {
            assert!(Recording::from_bytes(&bytes[..n]).is_err(), "cut at {n}");
        }
        assert!(Recording::from_bytes(b"TSST\x01\x00").unwrap_err().contains("isn't"));
        assert!(Recording::from_bytes(b"TREC\x09\x00").unwrap_err().contains("newer"));
        // A count far past the file's end.
        let mut huge = bytes.clone();
        let n = huge.len();
        huge[n - 4..].copy_from_slice(&u32::MAX.to_le_bytes());
        assert!(Recording::from_bytes(&huge).is_err());
    }
}
