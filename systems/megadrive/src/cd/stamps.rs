//! The graphics chip: it draws a picture into the shared memory out of a
//! map of stamps, 16 or 32 dots square, walking across the map from a
//! start and by a step that the program gives for each line. Turned and
//! scaled floors and sprites are made this way.
//!
//! Where each dot comes from and goes, and how long a picture takes,
//! follow BlastEm's `cd_graphics.c` (GPL-3.0-or-later), by Michael Pavone.
//! The chip draws a line's dots a few at a time; here a line is drawn
//! whole when the time for it has passed.

use tessera_core::{StateError, StateReader, StateWriter};

/// The stamps are 32 dots square, the map is 4096 dots square and not 256,
/// and the map goes round at its edges.
const LARGE: u8 = 0x02;
const WIDE: u8 = 0x04;
const AROUND: u8 = 0x01;

#[derive(Clone, Default)]
pub struct Stamps {
    /// The registers, as the program wrote them. The lines left and the
    /// place of the next line's start and step move as lines are drawn.
    kind: u8,
    map: u16,
    cells: u8,
    picture: u16,
    offset: u8,
    across: u16,
    lines: u8,
    trace: u16,
    /// A picture is being drawn, and the processor's cycles until it is
    /// said to be done.
    pub drawing: bool,
    left: u32,
    /// Cycles a line takes, and those passed toward the next.
    line: u32,
    passed: u32,
    /// The line of the picture being drawn.
    down: u16,
}

impl Stamps {
    /// A byte of the registers, from 0x58 of the gate array's.
    pub fn read(&self, at: usize) -> u8 {
        let word = match at & !1 {
            0x58 => u16::from(self.kind) | u16::from(self.drawing) << 15,
            0x5A => self.map,
            0x5C => u16::from(self.cells),
            0x5E => self.picture,
            0x60 => u16::from(self.offset),
            0x62 => self.across,
            0x64 => u16::from(self.lines),
            _ => self.trace,
        };
        word.to_be_bytes()[at & 1]
    }

    /// A byte to the registers. The last of them starts a picture.
    pub fn write(&mut self, at: usize, value: u8) {
        let put = |word: u16| if at & 1 == 0 { word & 0xFF | u16::from(value) << 8 } else { word & 0xFF00 | u16::from(value) };
        match at & !1 {
            0x58 if at & 1 != 0 => self.kind = value & 7,
            0x58 => {}
            0x5A => self.map = put(self.map) & 0xFFE0,
            0x5C => self.cells = put(u16::from(self.cells)) as u8 & 0x1F,
            0x5E => self.picture = put(self.picture) & 0xFFF8,
            0x60 => self.offset = put(u16::from(self.offset)) as u8 & 0x3F,
            0x62 => self.across = put(self.across) & 0x1FF,
            0x64 => self.lines = put(u16::from(self.lines)) as u8,
            _ => {
                self.trace = put(self.trace) & 0xFFFE;
                if at & 1 != 0 && !self.drawing {
                    self.start();
                }
            }
        }
    }

    fn start(&mut self) {
        let (across, shift) = (u32::from(self.across), u32::from(self.offset & 7));
        // What the chip was measured to take for a line.
        self.line = 13 + 2 * shift + 9 * (across + shift).saturating_sub(1);
        self.left = u32::from(self.lines) * self.line;
        self.passed = 0;
        self.down = u16::from(self.offset >> 3);
        self.drawing = true;
    }

    /// So many of the processor's cycles pass. `word` is the shared
    /// memory, when it is whole and this side's: the chip can use it no
    /// other way. True when a picture has just been finished. Kept out of
    /// the gate array's count, as the sound chip's sample is.
    #[inline(never)]
    pub fn run(&mut self, cycles: u32, mut word: Option<&mut [u8]>, priority: u8) -> bool {
        if !self.drawing {
            return false;
        }
        // Never nothing, whatever a state says.
        let line = self.line.max(13);
        self.passed += cycles;
        while self.lines != 0 && self.passed >= line {
            self.passed -= line;
            if let Some(word) = word.as_deref_mut() {
                self.draw_line(word, priority);
            }
            self.down += 1;
            self.lines -= 1;
            self.trace = self.trace.wrapping_add(2);
        }
        self.left = self.left.saturating_sub(cycles);
        if self.left == 0 {
            self.drawing = false;
        }
        !self.drawing
    }

    fn draw_line(&self, word: &mut [u8], priority: u8) {
        let get = |word: &[u8], at: u32| {
            let at = (at as usize * 2) & (word.len() - 2);
            u16::from_be_bytes([word[at], word[at + 1]])
        };
        // The line's start in the map, with three bits below the dot, and
        // its step, with eleven.
        let from = u32::from(self.trace) << 1;
        let mut x = u32::from(get(word, from)) << 8;
        let mut y = u32::from(get(word, from + 1)) << 8;
        let dx = i32::from(get(word, from + 2) as i16) as u32;
        let dy = i32::from(get(word, from + 3) as i16) as u32;
        let first = u32::from(self.offset & 7);
        for to in first..first + u32::from(self.across) {
            let dot = self.dot(word, &get, x >> 11, y >> 11);
            x = x.wrapping_add(dx) & 0xFF_FFFF;
            y = y.wrapping_add(dy) & 0xFF_FFFF;
            // The picture is kept as tiles: columns eight dots across, each
            // all the way down before the next.
            let at = (u32::from(self.picture) << 1) + (u32::from(self.down) << 1) + (to >> 2 & 1) + (((to >> 3) * (u32::from(self.cells) + 1)) << 4);
            let at = (at as usize * 2) & (word.len() - 2);
            let (byte, shift) = (at + (to as usize >> 1 & 1), 4 - 4 * (to & 1));
            let there = word[byte] >> shift & 0xF;
            let put = match priority {
                0 => true,
                // Under what is there, over it, and nothing at all.
                1 => dot != 0 && there == 0,
                2 => dot != 0,
                _ => false,
            };
            if put {
                word[byte] = word[byte] & !(0xF << shift) | dot << shift;
            }
        }
    }

    /// The dot at a place in the map.
    fn dot(&self, word: &[u8], get: &impl Fn(&[u8], u32) -> u16, x: u32, y: u32) -> u8 {
        let (shift, number): (u32, u16) = if self.kind & LARGE != 0 { (5, 0x7FC) } else { (4, 0x7FF) };
        let inside = (1 << shift) - 1;
        let (size, base, row) = if self.kind & WIDE != 0 {
            (4096 >> shift, 0xE000u16 << ((5 - shift) << 1), 12 - shift)
        } else {
            (256 >> shift, 0xFFE0u16 << ((5 - shift) << 1), 8 - shift)
        };
        let (mut sx, mut sy) = (x >> shift, y >> shift);
        if sx >= size || sy >= size {
            if self.kind & AROUND == 0 {
                return 0;
            }
            sx &= size - 1;
            sy &= size - 1;
        }
        let stamp = get(word, (u32::from(self.map & base) << 1) + (sy << row) + sx);
        // The first stamp is none.
        if stamp & number == 0 {
            return 0;
        }
        let (mut px, mut py) = (x & inside, y & inside);
        if stamp & 0x8000 != 0 {
            px = inside - px;
        }
        // Turned by quarters.
        (px, py) = match stamp >> 13 & 3 {
            0 => (px, py),
            1 => (inside - py, px),
            2 => (inside - px, inside - py),
            _ => (py, inside - px),
        };
        let at = (u32::from(stamp & number) << 6) + (py << 1) + ((px >> 3) << (shift + 1)) + (px >> 2 & 1);
        (get(word, at) >> (12 - 4 * (px & 3))) as u8 & 0xF
    }

    pub fn save_state(&self, w: &mut StateWriter) {
        for byte in [self.kind, self.cells, self.offset, self.lines] {
            w.u8(byte);
        }
        for word in [self.map, self.picture, self.across, self.trace, self.down] {
            w.u16(word);
        }
        w.bool(self.drawing);
        for long in [self.left, self.line, self.passed] {
            w.u32(long);
        }
    }

    pub fn load_state(&mut self, r: &mut StateReader) -> Result<(), StateError> {
        self.kind = r.u8()? & 7;
        self.cells = r.u8()? & 0x1F;
        self.offset = r.u8()? & 0x3F;
        self.lines = r.u8()?;
        self.map = r.u16()? & 0xFFE0;
        self.picture = r.u16()? & 0xFFF8;
        self.across = r.u16()? & 0x1FF;
        self.trace = r.u16()? & 0xFFFE;
        self.down = r.u16()?;
        self.drawing = r.bool()?;
        const MOST: u32 = 13 + 14 + 9 * 0x206;
        self.left = r.u32()?.min(MOST * 0xFF);
        self.line = r.u32()?.min(MOST);
        self.passed = r.u32()?.min(MOST * 0x100);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn word_at(stamps: &mut Stamps, at: usize, value: u16) {
        let [high, low] = value.to_be_bytes();
        stamps.write(at, high);
        stamps.write(at + 1, low);
    }

    fn put(word: &mut [u8], at: usize, value: u16) {
        word[at..at + 2].copy_from_slice(&value.to_be_bytes());
    }

    /// Memory with one stamp of 16 dots, the second, whose dots count up
    /// along its top line and are 5 below it; a map at 0x8000 with that
    /// stamp at its top left, and turned a quarter beside it; and two
    /// lines to draw from 0x10000 into a picture at 0x20000.
    fn set() -> (Stamps, Vec<u8>) {
        let mut word = vec![0u8; 0x4_0000];
        // A stamp's two tiles side by side, each 16 lines of two words:
        // the left tile first, all the way down.
        for tile in 0..2 {
            for line in 0..16 {
                let at = 0x80 + tile * 64 + line * 4;
                let (a, b) = if line == 0 { ([0x1234, 0x9ABC][tile], [0x5678, 0xDEF1][tile]) } else { (0x5555, 0x5555) };
                put(&mut word, at, a);
                put(&mut word, at + 2, b);
            }
        }
        put(&mut word, 0x8000, 0x0001);
        put(&mut word, 0x8002, 0x2001);
        let mut stamps = Stamps::default();
        word_at(&mut stamps, 0x58, 0);
        word_at(&mut stamps, 0x5A, 0x8000 >> 2);
        word_at(&mut stamps, 0x5C, 0);
        word_at(&mut stamps, 0x5E, 0x8000);
        word_at(&mut stamps, 0x60, 0);
        word_at(&mut stamps, 0x62, 16);
        word_at(&mut stamps, 0x64, 2);
        (stamps, word)
    }

    /// Runs a picture to its end, and says how many cycles it took.
    fn draw(stamps: &mut Stamps, word: &mut [u8], priority: u8) -> u32 {
        word_at(stamps, 0x66, 0x4000);
        assert_eq!(stamps.read(0x58) & 0x80, 0x80);
        let mut cycles = 0;
        while !stamps.run(1, Some(word), priority) {
            cycles += 1;
        }
        cycles + 1
    }

    #[test]
    fn a_line_goes_across_the_map_a_dot_at_a_time() {
        let (mut stamps, mut word) = set();
        // From the top left, a dot to a dot; then the second line down.
        for (i, value) in [0, 0, 0x800, 0, 0, 1 << 3, 0x800, 0].into_iter().enumerate() {
            put(&mut word, 0x1_0000 + i * 2, value);
        }
        // Two lines of 16 dots: 13 and nine for each dot but one.
        assert_eq!(draw(&mut stamps, &mut word, 0), 2 * (13 + 9 * 15));
        // The picture's first column of eight dots, then its second, which
        // with one cell down is 32 bytes on.
        assert_eq!(word[0x2_0000..0x2_0008], [0x12, 0x34, 0x56, 0x78, 0x55, 0x55, 0x55, 0x55]);
        assert_eq!(word[0x2_0020..0x2_0028], [0x9A, 0xBC, 0xDE, 0xF1, 0x55, 0x55, 0x55, 0x55]);
        assert_eq!((stamps.read(0x65), stamps.read(0x58) & 0x80), (0, 0), "no lines left, and done");
    }

    #[test]
    fn a_stamp_can_be_turned_and_a_line_can_be_scaled() {
        let (mut stamps, mut word) = set();
        // Along the top of the second stamp, which is the first turned a
        // quarter: its top line is the first's right edge going down.
        for (i, value) in [16 << 3, 0, 0x800, 0].into_iter().enumerate() {
            put(&mut word, 0x1_0000 + i * 2, value);
        }
        word_at(&mut stamps, 0x64, 1);
        draw(&mut stamps, &mut word, 0);
        assert_eq!(word[0x2_0000..0x2_0004], [0x15, 0x55, 0x55, 0x55]);
        assert_eq!(word[0x2_0020..0x2_0024], [0x55, 0x55, 0x55, 0x55]);
        // Half a dot of the map to a dot of the picture.
        for (i, value) in [0, 0, 0x400, 0].into_iter().enumerate() {
            put(&mut word, 0x1_0000 + i * 2, value);
        }
        word_at(&mut stamps, 0x64, 1);
        draw(&mut stamps, &mut word, 0);
        assert_eq!(word[0x2_0000..0x2_0004], [0x11, 0x22, 0x33, 0x44]);
    }

    #[test]
    fn dots_can_go_under_or_over_what_is_there() {
        let (mut stamps, mut word) = set();
        for (i, value) in [0, 0, 0x800, 0].into_iter().enumerate() {
            put(&mut word, 0x1_0000 + i * 2, value);
        }
        // Outside the map nothing is drawn, unless the map goes round.
        put(&mut word, 0x1_0000, 256 << 3);
        word[0x2_0000..0x2_0002].copy_from_slice(&[0x0F, 0xF0]);
        word_at(&mut stamps, 0x64, 1);
        draw(&mut stamps, &mut word, 2);
        assert_eq!(word[0x2_0000..0x2_0002], [0x0F, 0xF0], "nothing, over");
        word_at(&mut stamps, 0x64, 1);
        draw(&mut stamps, &mut word, 0);
        assert_eq!(word[0x2_0000..0x2_0002], [0x00, 0x00], "nothing, written");
        word_at(&mut stamps, 0x58, u16::from(AROUND));
        word[0x2_0000..0x2_0002].copy_from_slice(&[0x0F, 0xF0]);
        word_at(&mut stamps, 0x64, 1);
        draw(&mut stamps, &mut word, 1);
        assert_eq!(word[0x2_0000..0x2_0002], [0x1F, 0xF4], "round, and under");
    }

    #[test]
    fn a_picture_takes_its_time_with_no_memory_to_draw_in() {
        let (mut stamps, _) = set();
        word_at(&mut stamps, 0x66, 0x4000);
        assert!(!stamps.run(2 * (13 + 9 * 15) - 1, None, 0));
        assert!(stamps.run(1, None, 0));
        assert!(!stamps.run(1000, None, 0));
    }
}
