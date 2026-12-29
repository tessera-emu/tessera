//! The video chip, Texas Instruments' TMS9918A: 16 KB of its own memory,
//! a picture of 256 by 192 in fifteen colors, and 32 sprites, four to a
//! line. The 50 Hz consoles have the TMS9929A, which draws more lines and
//! is otherwise the same.
//!
//! Written from Texas Instruments' data manual, with what the chip does
//! in the combinations of modes the manual leaves out as others have
//! found it on real ones.
//!
//! A line is drawn whole as it starts. What a game changes in the middle
//! of one shows on the next, and memory written too fast for the chip,
//! which a real one loses, is kept.

use tessera_core::{Framebuffer, StateError, StateReader, StateWriter};

pub const WIDTH: usize = 256;
pub const HEIGHT: usize = 192;

/// The colors, of which 0 lets what is behind through: the figures
/// usually given for the voltages in the data manual, on a TV set right.
const COLORS: [[u8; 3]; 16] = [
    [0, 0, 0],
    [0, 0, 0],
    [33, 200, 66],
    [94, 220, 120],
    [84, 85, 237],
    [125, 118, 252],
    [212, 82, 77],
    [66, 235, 245],
    [252, 85, 84],
    [255, 121, 120],
    [212, 193, 84],
    [230, 206, 128],
    [33, 176, 59],
    [201, 91, 186],
    [204, 204, 204],
    [255, 255, 255],
];

/// The bits each register has.
const REGISTERS: [u8; 8] = [0x03, 0xFB, 0x0F, 0xFF, 0x07, 0x7F, 0x07, 0xFF];

/// The status: the picture is finished, a fifth sprite was on a line, two
/// sprites touched.
const FRAME: u8 = 0x80;
const FIFTH: u8 = 0x40;
const TOUCHED: u8 = 0x20;

pub struct Vdp {
    vram: Box<[u8; 0x4000]>,
    registers: [u8; 8],
    status: u8,
    /// Where memory is read or written next, and the byte read ahead.
    addr: u16,
    ahead: u8,
    /// The first byte of the two an address or a register takes has come.
    half: bool,
    /// The line of the picture that starts next, and how many there are.
    line: u16,
    lines: u16,
    frame: Framebuffer,
}

impl Vdp {
    pub fn new(pal: bool) -> Vdp {
        let mut frame = Framebuffer::new(WIDTH as u32, HEIGHT as u32);
        frame
            .pixels
            .as_chunks_mut::<4>()
            .0
            .iter_mut()
            .for_each(|p| p[3] = 0xFF);
        let mut vdp = Vdp {
            vram: Box::new([0; 0x4000]),
            registers: [0; 8],
            status: 0,
            addr: 0,
            ahead: 0,
            half: false,
            line: 0,
            lines: 0,
            frame,
        };
        vdp.set_pal(pal);
        vdp
    }

    pub fn set_pal(&mut self, pal: bool) {
        self.lines = if pal { 313 } else { 262 };
        self.line %= self.lines;
    }

    pub fn pal(&self) -> bool {
        self.lines == 313
    }

    pub fn framebuffer(&self) -> &Framebuffer {
        &self.frame
    }

    /// Whether it's asking the processor for an interrupt.
    #[inline]
    pub fn interrupts(&self) -> bool {
        self.status & FRAME != 0 && self.registers[1] & 0x20 != 0
    }

    // ----- the two ports ---------------------------------------------------

    pub fn read_data(&mut self) -> u8 {
        self.half = false;
        let value = self.ahead;
        self.read_ahead();
        value
    }

    fn read_ahead(&mut self) {
        self.ahead = self.vram[usize::from(self.addr)];
        self.addr = (self.addr + 1) & 0x3FFF;
    }

    pub fn write_data(&mut self, value: u8) {
        self.half = false;
        self.vram[usize::from(self.addr)] = value;
        self.addr = (self.addr + 1) & 0x3FFF;
        // It goes through the byte read ahead on its way.
        self.ahead = value;
    }

    pub fn read_status(&mut self) -> u8 {
        self.half = false;
        let status = self.status;
        self.status &= 0x1F;
        status
    }

    pub fn write_control(&mut self, value: u8) {
        self.half = !self.half;
        if self.half {
            self.addr = self.addr & 0x3F00 | u16::from(value);
            return;
        }
        let first = self.addr as u8;
        self.addr = u16::from(value & 0x3F) << 8 | u16::from(first);
        if value & 0x80 != 0 {
            let register = usize::from(value & 7);
            self.registers[register] = first & REGISTERS[register];
        } else if value & 0x40 == 0 {
            self.read_ahead();
        }
    }

    // ----- the picture -----------------------------------------------------

    /// The next line starts. Says whether the picture has just finished.
    pub fn start_line(&mut self) -> bool {
        let line = usize::from(self.line);
        self.line = (self.line + 1) % self.lines;
        if line < HEIGHT {
            self.draw(line);
        } else if line == HEIGHT {
            self.status |= FRAME;
        }
        line == HEIGHT
    }

    fn draw(&mut self, line: usize) {
        let backdrop = self.registers[7] & 0xF;
        let mut dots = [0u8; WIDTH];
        if self.registers[1] & 0x40 != 0 {
            self.draw_background(line, &mut dots);
            // The mode with text has no sprites.
            if self.registers[1] & 0x10 == 0 {
                self.draw_sprites(line, &mut dots);
            }
        }
        let start = line * WIDTH * 4;
        for (pixel, dot) in self.frame.pixels[start..start + WIDTH * 4]
            .as_chunks_mut::<4>()
            .0
            .iter_mut()
            .zip(dots)
        {
            pixel[..3].copy_from_slice(&COLORS[usize::from(if dot == 0 { backdrop } else { dot })]);
        }
    }

    fn draw_background(&self, line: usize, dots: &mut [u8; WIDTH]) {
        let r = self.registers.map(usize::from);
        let vram = &self.vram[..];
        let (row, fine) = (line / 8, line % 8);
        let third = line / 64 * 0x100;
        let names = r[2] << 10;
        // Graphics II has a set of patterns and colors for each third of
        // the picture, or shares them as the registers' low bits say.
        let thirds = r[0] & 2 != 0;
        let (patterns, pattern_mask) = if thirds {
            ((r[4] & 4) << 11, (r[4] & 3) << 8 | 0xFF)
        } else {
            (r[4] << 11, 0xFF)
        };
        let pattern =
            |name: u8| (usize::from(name) | if thirds { third } else { 0 }) & pattern_mask;
        let (text, blocks) = (r[1] & 0x10 != 0, r[1] & 8 != 0);

        if text {
            let (ink, paper) = (self.registers[7] >> 4, 0);
            for column in 0..40 {
                let bits = if blocks {
                    // Both at once is no mode: the chip shows bars.
                    0xF0
                } else {
                    vram[patterns + pattern(vram[names + row * 40 + column]) * 8 + fine]
                };
                for i in 0..6 {
                    dots[8 + column * 6 + i] = if bits << i & 0x80 != 0 { ink } else { paper };
                }
            }
            return;
        }
        for (column, cell) in dots.as_chunks_mut::<8>().0.iter_mut().enumerate() {
            let name = vram[names + row * 32 + column];
            if blocks {
                // Two blocks of four dots by four, a color each.
                let colors = vram[patterns + pattern(name) * 8 + (line / 4) % 8];
                cell[..4].fill(colors >> 4);
                cell[4..].fill(colors & 0xF);
                continue;
            }
            let at = pattern(name);
            let bits = vram[patterns + at * 8 + fine];
            let colors = if thirds {
                let at = (usize::from(name) | third) * 8 + fine;
                vram[(r[3] & 0x80) << 6 | at & ((r[3] & 0x7F) << 6 | 0x3F)]
            } else {
                vram[(r[3] << 6) + usize::from(name >> 3)]
            };
            for (i, dot) in cell.iter_mut().enumerate() {
                *dot = if bits << i & 0x80 != 0 {
                    colors >> 4
                } else {
                    colors & 0xF
                };
            }
        }
    }

    fn draw_sprites(&mut self, line: usize, dots: &mut [u8; WIDTH]) {
        let attributes = usize::from(self.registers[5]) << 7;
        let patterns = usize::from(self.registers[6]) << 11;
        let large = self.registers[1] & 2 != 0;
        let magnified = usize::from(self.registers[1] & 1);
        let size = if large { 16 } else { 8 };
        // Which dots a sprite is on, seen or not, and which are drawn.
        let mut taken = [false; WIDTH];
        let mut drawn = [false; WIDTH];
        let mut on_line = 0;
        let mut last = 31;
        for sprite in 0..32 {
            let [y, x, name, color] =
                std::array::from_fn(|i| self.vram[attributes + sprite * 4 + i]);
            // This height ends the list.
            if y == 0xD0 {
                last = sprite;
                break;
            }
            // The first line is 255's, and those a little less come in
            // over the top.
            let down = (line + 255 - usize::from(y)) & 0xFF;
            if down >= size << magnified {
                continue;
            }
            on_line += 1;
            if on_line == 5 {
                last = sprite;
                if self.status & (FIFTH | FRAME) == 0 {
                    self.status |= FIFTH;
                    self.status = self.status & 0xE0 | sprite as u8;
                }
                break;
            }
            let down = down >> magnified;
            let name = usize::from(if large { name & 0xFC } else { name });
            let at = patterns + name * 8 + down;
            // A large one's right half is two patterns on.
            let bits = u16::from(self.vram[at]) << 8
                | if large {
                    u16::from(self.vram[at + 16])
                } else {
                    0
                };
            // The top bit of the color moves it left, to come in from there.
            let left = i32::from(x) - i32::from(color >> 7) * 32;
            for i in 0..size << magnified {
                if bits << (i >> magnified) & 0x8000 == 0 {
                    continue;
                }
                let Some(at) = usize::try_from(left + i as i32)
                    .ok()
                    .filter(|&at| at < WIDTH)
                else {
                    continue;
                };
                if std::mem::replace(&mut taken[at], true) {
                    self.status |= TOUCHED;
                }
                // One with no color of its own hides nothing, but touches.
                if color & 0xF != 0 && !std::mem::replace(&mut drawn[at], true) {
                    dots[at] = color & 0xF;
                }
            }
        }
        // With no fifth to name, it's the last it looked at.
        if self.status & (FIFTH | FRAME) == 0 {
            self.status = self.status & 0xE0 | last as u8;
        }
    }

    // ----- states ----------------------------------------------------------

    pub fn vram(&self) -> &[u8] {
        &self.vram[..]
    }

    pub fn vram_mut(&mut self) -> &mut [u8] {
        &mut self.vram[..]
    }

    pub fn save_state(&self, w: &mut StateWriter) {
        w.bytes(&self.vram[..]);
        w.bytes(&self.registers);
        w.u8(self.status);
        w.u16(self.addr);
        w.u8(self.ahead);
        w.bool(self.half);
        w.u16(self.line);
        w.u16(self.lines);
    }

    pub fn load_state(&mut self, r: &mut StateReader) -> Result<(), StateError> {
        r.bytes_into(&mut self.vram[..])?;
        r.bytes_into(&mut self.registers)?;
        for (register, bits) in self.registers.iter_mut().zip(REGISTERS) {
            *register &= bits;
        }
        self.status = r.u8()?;
        self.addr = r.u16()? & 0x3FFF;
        self.ahead = r.u8()?;
        self.half = r.bool()?;
        let line = r.u16()?;
        self.lines = if r.u16()? == 313 { 313 } else { 262 };
        self.line = line % self.lines;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn chip(registers: [u8; 8]) -> Vdp {
        let mut vdp = Vdp::new(false);
        for (i, value) in registers.into_iter().enumerate() {
            vdp.write_control(value);
            vdp.write_control(0x80 | i as u8);
        }
        vdp
    }

    fn put(vdp: &mut Vdp, at: u16, bytes: &[u8]) {
        vdp.write_control(at as u8);
        vdp.write_control(0x40 | (at >> 8) as u8);
        for &b in bytes {
            vdp.write_data(b);
        }
    }

    fn picture(vdp: &mut Vdp) {
        while !vdp.start_line() {}
    }

    /// The color of a dot, by its number; 1 for either black.
    fn dot(vdp: &Vdp, x: usize, y: usize) -> usize {
        let at = (y * WIDTH + x) * 4;
        COLORS
            .iter()
            .rposition(|c| *c == vdp.frame.pixels[at..at + 3])
            .unwrap()
    }

    // Names at $1800, colors at $2000, patterns at 0, sprites at $1B00 and
    // their patterns at $3800; a backdrop of 4.
    const GRAPHICS_1: [u8; 8] = [0, 0xC0, 6, 0x80, 0, 0x36, 7, 4];
    const NO_SPRITES: (u16, &[u8]) = (0x1B00, &[0xD0]);

    #[test]
    fn memory_is_read_one_byte_ahead() {
        let mut vdp = Vdp::new(false);
        put(&mut vdp, 0x3FFF, &[1, 2, 3]);
        vdp.write_control(0xFF);
        vdp.write_control(0x3F);
        assert_eq!(
            [vdp.read_data(), vdp.read_data(), vdp.read_data()],
            [1, 2, 3]
        );
        // Reading the status forgets a first byte.
        vdp.write_control(0x55);
        vdp.read_status();
        vdp.write_control(0x00);
        vdp.write_control(0x00);
        assert_eq!(vdp.read_data(), 2);
    }

    #[test]
    fn the_picture_ends_with_an_interrupt_until_the_status_is_read() {
        let mut vdp = chip([0, 0xE0, 6, 0x80, 0, 0x36, 7, 4]);
        put(&mut vdp, NO_SPRITES.0, NO_SPRITES.1);
        let mut lines = 0;
        while !vdp.start_line() {
            assert!(!vdp.interrupts());
            lines += 1;
        }
        assert_eq!(lines, 192);
        assert!(vdp.interrupts());
        assert_eq!(vdp.read_status() & 0xE0, FRAME);
        assert!(!vdp.interrupts());
        lines = 1;
        while !vdp.start_line() {
            lines += 1;
        }
        assert_eq!(lines, 262);
    }

    #[test]
    fn graphics_1_colors_eight_patterns_at_a_time() {
        let mut vdp = chip(GRAPHICS_1);
        put(&mut vdp, NO_SPRITES.0, NO_SPRITES.1);
        put(&mut vdp, 9 * 8, &[0xF0; 8]);
        put(&mut vdp, 0x2001, &[0xA0]);
        put(&mut vdp, 0x1800 + 33, &[9]);
        picture(&mut vdp);
        assert_eq!(
            [(7, 8), (8, 7), (8, 8), (11, 15), (12, 8)].map(|(x, y)| dot(&vdp, x, y)),
            [4, 4, 10, 10, 4]
        );
        // Switched off, it's all backdrop.
        vdp.write_control(0x80);
        vdp.write_control(0x81);
        picture(&mut vdp);
        assert_eq!(dot(&vdp, 8, 8), 4);
    }

    #[test]
    fn graphics_2_has_a_set_of_patterns_for_each_third() {
        // Patterns at 0 and colors at $2000, three sets of each.
        let mut vdp = chip([2, 0xC0, 6, 0xFF, 3, 0x36, 7, 4]);
        put(&mut vdp, 0x1800, &[0; 768]);
        put(&mut vdp, NO_SPRITES.0, NO_SPRITES.1);
        for third in 0..3u16 {
            put(&mut vdp, third * 0x800, &[0xFF; 8]);
            put(
                &mut vdp,
                0x2000 + third * 0x800,
                &[0x20 + third as u8 * 0x10; 8],
            );
        }
        picture(&mut vdp);
        assert_eq!([0, 64, 128].map(|y| dot(&vdp, 0, y)), [2, 3, 4]);
        // One set for the three.
        for register in [[0x9F, 0x83], [0x00, 0x84]].concat() {
            vdp.write_control(register);
        }
        picture(&mut vdp);
        assert_eq!([0, 64, 128].map(|y| dot(&vdp, 0, y)), [2, 2, 2]);
    }

    #[test]
    fn text_is_forty_across_with_a_margin() {
        let mut vdp = chip([0, 0xD0, 6, 0x80, 0, 0x36, 7, 0xF4]);
        put(&mut vdp, 8, &[0xFC; 8]);
        put(&mut vdp, 0x1800 + 39, &[1, 1]);
        picture(&mut vdp);
        assert_eq!(
            [
                (7, 0),
                (241, 0),
                (242, 0),
                (247, 0),
                (248, 0),
                (8, 8),
                (14, 8)
            ]
            .map(|(x, y)| dot(&vdp, x, y)),
            [4, 4, 15, 15, 4, 15, 4]
        );
    }

    #[test]
    fn multicolor_is_blocks_of_four() {
        let mut vdp = chip([0, 0xC8, 6, 0x80, 0, 0x36, 7, 4]);
        put(&mut vdp, NO_SPRITES.0, NO_SPRITES.1);
        put(&mut vdp, 8, &[0x23, 0x56, 0x78, 0x90]);
        put(&mut vdp, 0x1800, &[1]);
        put(&mut vdp, 0x1820, &[1]);
        picture(&mut vdp);
        assert_eq!(
            [(0, 0), (4, 3), (0, 4), (0, 8), (4, 8), (0, 12), (4, 12)]
                .map(|(x, y)| dot(&vdp, x, y)),
            [2, 3, 5, 7, 8, 9, 4]
        );
    }

    #[test]
    fn sprites_four_to_a_line_and_the_fifth_named() {
        let mut vdp = chip(GRAPHICS_1);
        put(&mut vdp, 0x3800, &[0xFF; 8]);
        // Six in a row from line 10, then the end.
        let list: Vec<u8> = (0..6)
            .flat_map(|i| [9, i * 16, 0, 2 + i])
            .chain([0xD0])
            .collect();
        put(&mut vdp, 0x1B00, &list);
        picture(&mut vdp);
        assert_eq!(
            [0, 16, 32, 48, 64].map(|x| dot(&vdp, x, 10)),
            [2, 3, 4, 5, 4]
        );
        assert_eq!(
            (dot(&vdp, 0, 9), dot(&vdp, 0, 17), dot(&vdp, 0, 18)),
            (4, 2, 4)
        );
        assert_eq!(vdp.read_status(), FRAME | FIFTH | 4);
        // Without a fifth: the one that ended the list.
        put(&mut vdp, 0x1B00, &list[..12]);
        put(&mut vdp, 0x1B0C, &[0xD0]);
        picture(&mut vdp);
        assert_eq!(vdp.read_status(), FRAME | 3);
    }

    #[test]
    fn sprites_touch_and_the_first_is_in_front() {
        let mut vdp = chip(GRAPHICS_1);
        put(&mut vdp, 0x3800, &[0xFF; 8]);
        // One without a color over another; the second one's 32 left of
        // where it says.
        put(
            &mut vdp,
            0x1B00,
            &[0xFF, 0, 0, 0, 0xFF, 36, 0, 0x85, 0xFF, 6, 0, 7, 0xD0],
        );
        picture(&mut vdp);
        assert_eq!([0, 4, 6, 11, 12].map(|x| dot(&vdp, x, 0)), [4, 5, 5, 5, 7]);
        assert_eq!(vdp.read_status() & (FIFTH | TOUCHED), TOUCHED);
        put(&mut vdp, 0x1B00, &[0xFF, 0, 0, 3, 0xFF, 8, 0, 5, 0xD0]);
        picture(&mut vdp);
        assert_eq!(vdp.read_status() & TOUCHED, 0);
    }

    #[test]
    fn large_and_magnified_sprites() {
        let mut vdp = chip([0, 0xC3, 6, 0x80, 0, 0x36, 7, 4]);
        // Only the last dot of the four patterns, and one is the first.
        put(&mut vdp, 0x3800 + 31, &[1]);
        put(&mut vdp, 0x3800, &[0x80]);
        put(&mut vdp, 0x1B00, &[0xFF, 0, 3, 9, 0xD0]);
        picture(&mut vdp);
        assert_eq!(
            [
                (0, 0),
                (1, 1),
                (2, 0),
                (29, 31),
                (30, 30),
                (31, 31),
                (31, 32)
            ]
            .map(|(x, y)| dot(&vdp, x, y)),
            [9, 9, 4, 4, 9, 9, 4]
        );
    }

    #[test]
    fn a_sprite_comes_in_over_the_top() {
        let mut vdp = chip(GRAPHICS_1);
        put(&mut vdp, 0x3800, &[0, 0, 0, 0, 0, 0, 0, 0xFF]);
        put(&mut vdp, 0x1B00, &[0xF8, 0, 0, 9, 0xD0]);
        picture(&mut vdp);
        assert_eq!((dot(&vdp, 0, 0), dot(&vdp, 0, 1)), (9, 4));
    }
}
