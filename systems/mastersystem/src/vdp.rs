//! The video chip: the SG-1000's with a mode of its own, which has 448
//! tiles in 16 colors, scrolling, and 64 sprites, eight to a line. The
//! Game Gear's has more colors to choose from and shows the middle of the
//! picture.
//!
//! Written from Charles MacDonald's notes on the chip, with the time of
//! its counters and interrupts as the Genesis's chip has them in the same
//! mode.
//!
//! A line's scrolling and sprites are settled as it starts, 16 clocks
//! before its first dot. The rest of it is drawn as the beam goes: what a
//! game changes in the middle of a line shows from there on.

use tessera_core::{Framebuffer, StateError, StateReader, StateWriter};
use tessera_sg1000::vdp as older;

use crate::{CLOCKS_PER_LINE, Model};

pub const WIDTH: usize = 256;

/// The status: the picture is finished, a ninth sprite was on a line, two
/// sprites touched.
const FRAME: u8 = 0x80;
const TOO_MANY: u8 = 0x40;
const TOUCHED: u8 = 0x20;

/// The older modes' fifteen colors, as this chip makes them.
const OLDER_COLORS: [u8; 16] = [
    0x00, 0x00, 0x08, 0x0C, 0x10, 0x30, 0x01, 0x3C, 0x02, 0x03, 0x05, 0x0F, 0x04, 0x33, 0x15, 0x3F,
];

/// Clocks between a line's start and its first dot.
const LEAD: u32 = 16;

pub struct Vdp {
    model: Model,
    /// A Game Gear with the picture and colors of its own, not a Master
    /// System's.
    small: bool,
    vram: Box<[u8; 0x4000]>,
    /// Two sets of 16 colors, as the Game Gear has them: four bits each
    /// for red, green and blue. The Master System uses six bits in all.
    colors: [u16; 32],
    /// The first half of a Game Gear color, waiting for the second.
    color_half: u8,
    registers: [u8; 16],
    status: u8,
    line_interrupt: bool,
    /// Lines until the next line interrupt.
    until: u8,
    addr: u16,
    code: u8,
    ahead: u8,
    half: bool,
    /// The line the beam is on, and how many there are.
    line: u16,
    lines: u16,
    /// What the port gives for how far across the beam is: held when a
    /// controller's TH line falls.
    across: u8,
    /// The scrolling, which holds for a line or the whole picture.
    scroll_x: u8,
    scroll_y: u8,
    /// How much of the line is drawn; its sprites, by color, and the dots
    /// two of them share.
    drawn: usize,
    sprites: [u8; WIDTH],
    touching: [bool; WIDTH],
    /// The older modes' lines are drawn at once.
    older: [u8; WIDTH],
    /// Whether this picture is shown, or left as the last was.
    pub shown: bool,
    frame: Framebuffer,
}

impl Vdp {
    pub fn new(model: Model, small: bool, pal: bool) -> Vdp {
        let mut vdp = Vdp {
            model,
            small,
            vram: Box::new([0; 0x4000]),
            colors: [0; 32],
            color_half: 0,
            // As the console's own ROM leaves them.
            registers: [
                0x36, 0x80, 0xFF, 0xFF, 0xFF, 0xFF, 0xFB, 0, 0, 0, 0xFF, 0, 0, 0, 0, 0,
            ],
            status: 0,
            line_interrupt: false,
            until: 0xFF,
            addr: 0,
            code: 0,
            ahead: 0,
            half: false,
            line: 0,
            lines: if pal { 313 } else { 262 },
            across: 0,
            scroll_x: 0,
            scroll_y: 0,
            drawn: WIDTH,
            sprites: [0; WIDTH],
            touching: [false; WIDTH],
            older: [0; WIDTH],
            shown: true,
            frame: Framebuffer::new(1, 1),
        };
        vdp.fit_frame();
        vdp
    }

    /// Give the picture the size the mode has.
    fn fit_frame(&mut self) {
        let (width, height) = if self.small {
            (160, 144)
        } else {
            (WIDTH, self.height())
        };
        if (self.frame.width, self.frame.height) != (width as u32, height as u32) {
            self.frame = Framebuffer::new(width as u32, height as u32);
            for pixel in self.frame.pixels.as_chunks_mut::<4>().0 {
                pixel[3] = 0xFF;
            }
        }
    }

    pub fn set_pal(&mut self, pal: bool) {
        self.lines = if pal { 313 } else { 262 };
        self.line %= self.lines;
    }

    pub fn set_model(&mut self, model: Model) {
        self.model = model;
    }

    pub fn pal(&self) -> bool {
        self.lines == 313
    }

    pub fn framebuffer(&self) -> &Framebuffer {
        &self.frame
    }

    pub fn line(&self) -> usize {
        self.line.into()
    }

    /// The mode this chip added.
    fn mode_4(&self) -> bool {
        self.registers[0] & 4 != 0
    }

    /// How many lines the picture has: 192, or in the later chips' two
    /// taller modes 224 and 240.
    pub fn height(&self) -> usize {
        match (self.registers[0] & 6, self.registers[1] & 0x18) {
            (6, 0x10) if self.model != Model::First => 224,
            (6, 0x08) if self.model != Model::First => 240,
            _ => 192,
        }
    }

    /// Whether it's asking the processor for an interrupt.
    #[inline]
    pub fn interrupts(&self) -> bool {
        self.status & FRAME != 0 && self.registers[1] & 0x20 != 0
            || self.line_interrupt && self.registers[0] & 0x10 != 0
    }

    // ----- the ports -------------------------------------------------------
    //
    // `clock` is how far into the line the beam is, in the processor's
    // clocks.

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

    pub fn write_data(&mut self, value: u8, clock: u32) {
        self.half = false;
        self.draw_to(clock);
        // It goes through the byte read ahead on its way.
        self.ahead = value;
        if self.code == 3 {
            self.write_color(value);
        } else {
            self.vram[usize::from(self.addr)] = value;
        }
        self.addr = (self.addr + 1) & 0x3FFF;
    }

    fn write_color(&mut self, value: u8) {
        if !self.small {
            let two = |shift: u8| u16::from(value >> shift & 3) * 5;
            self.colors[usize::from(self.addr & 0x1F)] = two(0) | two(2) << 4 | two(4) << 8;
        } else if self.addr & 1 == 0 {
            self.color_half = value;
        } else {
            self.colors[usize::from(self.addr >> 1 & 0x1F)] =
                u16::from(value & 0xF) << 8 | u16::from(self.color_half);
        }
    }

    pub fn read_status(&mut self, clock: u32) -> u8 {
        self.half = false;
        // Sprites touch as the beam draws them.
        self.draw_to(clock);
        let status = if self.mode_4() {
            self.status | 0x1F
        } else {
            self.status
        };
        self.status &= 0x1F;
        self.line_interrupt = false;
        status
    }

    pub fn write_control(&mut self, value: u8, clock: u32) {
        self.half = !self.half;
        if self.half {
            self.addr = self.addr & 0x3F00 | u16::from(value);
            return;
        }
        let first = self.addr as u8;
        self.addr = u16::from(value & 0x3F) << 8 | u16::from(first);
        self.code = value >> 6;
        match self.code {
            0 => self.read_ahead(),
            2 => {
                self.draw_to(clock);
                self.registers[usize::from(value & 0xF)] = first;
            }
            _ => {}
        }
    }

    /// The line counter's port. It has eight bits for more lines than
    /// that, and goes back a way after the picture.
    pub fn line_port(&self) -> u8 {
        let jump = match (self.pal(), self.height()) {
            (false, 192) => 0xDA,
            (false, 224) => 0xEA,
            (false, _) => 0x105,
            (true, 192) => 0xF2,
            (true, 224) => 0x102,
            (true, _) => 0x10A,
        };
        if self.line > jump {
            // The last line is $FF whatever it went back to.
            (self.line + 0x100 - self.lines) as u8
        } else {
            self.line as u8
        }
    }

    pub fn across_port(&self) -> u8 {
        self.across
    }

    /// A controller's TH line fell: hold where the beam is.
    pub fn hold_across(&mut self, clock: u32) {
        self.across = across(clock);
    }

    /// The same for a dot of the picture, which a light gun saw.
    pub fn hold_dot(&mut self, x: u32) {
        self.across = across((x * 2).div_ceil(3) + LEAD);
    }

    // ----- time ------------------------------------------------------------

    /// The next line starts. Says whether the picture has just finished.
    pub fn next_line(&mut self) -> bool {
        self.draw_to(CLOCKS_PER_LINE);
        self.line = (self.line + 1) % self.lines;
        let (line, height) = (self.line(), self.height());
        // The counter runs through the picture and the line after it.
        if line > height {
            self.until = self.registers[10];
        } else if self.until == 0 {
            self.until = self.registers[10];
            self.line_interrupt = true;
        } else {
            self.until -= 1;
        }
        if line == 0 {
            self.scroll_y = self.registers[9];
            self.fit_frame();
        }
        if line == height + 1 {
            self.status |= FRAME;
        }
        self.scroll_x = self.registers[8];
        if line < height {
            self.drawn = 0;
            if self.mode_4() {
                self.find_sprites(line);
            } else {
                self.draw_older(line);
            }
        }
        line == height + 1
    }

    // ----- the picture -----------------------------------------------------

    /// Draw what the beam has gone over by `clock`.
    fn draw_to(&mut self, clock: u32) {
        if self.drawn == WIDTH {
            return;
        }
        let end = ((clock.saturating_sub(LEAD) * 3 / 2) as usize).min(WIDTH);
        if end <= self.drawn {
            return;
        }
        let from = std::mem::replace(&mut self.drawn, end);
        let line = self.line();
        let backdrop = 0x10 | self.registers[7] & 0xF;
        let mut dots = [backdrop; WIDTH];
        let on = self.registers[1] & 0x40 != 0;
        if on && self.mode_4() {
            self.draw_tiles(line, from, end, &mut dots);
            if self.registers[0] & 0x20 != 0 {
                dots[..8].fill(backdrop);
            }
            if self.touching[from..end].contains(&true) {
                self.status |= TOUCHED;
            }
        } else if on {
            for (dot, &older) in dots[from..end].iter_mut().zip(&self.older[from..end]) {
                if older != 0 {
                    *dot = 0x10 | older;
                }
            }
        }
        if self.shown {
            self.show(line, from, end, &dots);
        }
    }

    /// Put a line's dots in the picture shown.
    fn show(&mut self, line: usize, from: usize, end: usize, dots: &[u8; WIDTH]) {
        let (left, top) = if self.small {
            (48, (self.height() - 144) / 2)
        } else {
            (0, 0)
        };
        let (width, height) = (self.frame.width as usize, self.frame.height as usize);
        let Some(y) = line.checked_sub(top).filter(|&y| y < height) else {
            return;
        };
        let older = !self.mode_4() && !self.small;
        let shown = dots.iter().enumerate().take(end.min(left + width));
        for (x, &dot) in shown.skip(from.max(left)) {
            let dot = usize::from(dot);
            let color = if older {
                let c = u16::from(OLDER_COLORS[dot & 0xF]);
                ((c & 3) * 5) | ((c >> 2 & 3) * 0x50) | ((c >> 4 & 3) * 0x500)
            } else {
                self.colors[dot]
            };
            let at = (y * width + x - left) * 4;
            for (i, out) in self.frame.pixels[at..at + 3].iter_mut().enumerate() {
                *out = (color >> (i * 4) & 0xF) as u8 * 0x11;
            }
        }
    }

    fn draw_older(&mut self, line: usize) {
        self.sprites = [0; WIDTH];
        self.touching = [false; WIDTH];
        self.older = [0; WIDTH];
        let registers: [u8; 8] = std::array::from_fn(|i| {
            self.registers[i] & [0x03, 0xFB, 0x0F, 0xFF, 0x07, 0x7F, 0x07, 0xFF][i]
        });
        older::draw_background(&registers, &self.vram, line, &mut self.older);
        if registers[1] & 0x10 == 0 {
            older::draw_sprites(
                &registers,
                &self.vram,
                &mut self.status,
                line,
                &mut self.older,
            );
        }
    }

    /// The dots of a line between two places, with the sprites found for
    /// it: a color's number for each.
    fn draw_tiles(&self, line: usize, from: usize, end: usize, dots: &mut [u8; WIDTH]) {
        let r = &self.registers;
        let tall = self.height() != 192;
        // The two rows at the top can stay put.
        let scroll_x = if r[0] & 0x40 != 0 && line < 16 {
            0
        } else {
            usize::from(self.scroll_x)
        };
        let rows = if tall { 256 } else { 224 };
        let names = if tall {
            usize::from(r[2] & 0xC) << 10 | 0x700
        } else {
            usize::from(r[2] & 0xE) << 10
        };
        // In the first chip the register's lowest bit is one of the
        // address's.
        let mask = if self.model == Model::First && r[2] & 1 == 0 {
            !0x400
        } else {
            !0
        };
        let (coarse, fine) = (scroll_x >> 3, scroll_x & 7);
        let mut x = from;
        while x < end {
            // Columns move with the fine scroll; what comes in at the left
            // is the one before the first.
            let column = (x + 8 - fine) / 8;
            let within = (x + 8 - fine) % 8;
            // And the eight at the right.
            let scroll_y = if r[0] & 0x80 != 0 && column > 24 {
                0
            } else {
                usize::from(self.scroll_y)
            };
            let y = (line + scroll_y) % rows;
            let at = names + y / 8 * 64 + (column + 31 - coarse) % 32 * 2;
            let at = at & mask;
            let name = u16::from_le_bytes([self.vram[at], self.vram[at + 1]]);
            let down = if name & 0x400 != 0 { 7 - y % 8 } else { y % 8 };
            let tile = usize::from(name & 0x1FF) * 32 + down * 4;
            let planes: [u8; 4] = std::array::from_fn(|i| self.vram[tile + i]);
            let palette = (name >> 7 & 0x10) as u8;
            let in_front = name & 0x1000 != 0;
            for within in within..8 {
                if x == end {
                    break;
                }
                let bit = if name & 0x200 != 0 {
                    within
                } else {
                    7 - within
                };
                let color = planes
                    .iter()
                    .enumerate()
                    .map(|(i, p)| (p >> bit & 1) << i)
                    .sum::<u8>();
                let sprite = self.sprites[x];
                dots[x] = if sprite != 0 && !(in_front && color != 0) {
                    0x10 | sprite
                } else {
                    palette | color
                };
                x += 1;
            }
        }
    }

    /// The sprites on a line, the first in the list in front.
    fn find_sprites(&mut self, line: usize) {
        self.sprites = [0; WIDTH];
        self.touching = [false; WIDTH];
        // With the picture off it looks for none.
        if self.registers[1] & 0x40 == 0 {
            return;
        }
        let r = &self.registers;
        let list = usize::from(r[5] & 0x7E) << 7;
        let tiles = usize::from(r[6] & 4) << 11;
        let large = r[1] & 2 != 0;
        let magnified = usize::from(r[1] & 1);
        let size = if large { 16 } else { 8 };
        let left = if r[0] & 8 != 0 { 8 } else { 0 };
        let ends = self.height() == 192;
        let mut taken = [false; WIDTH];
        let mut count = 0;
        for sprite in 0..64 {
            let y = self.vram[list + sprite];
            if ends && y == 0xD0 {
                break;
            }
            let down = (line + 255 - usize::from(y)) & 0xFF;
            if down >= size << magnified {
                continue;
            }
            count += 1;
            if count == 9 {
                self.status |= TOO_MANY;
                break;
            }
            // The first chip widens only a line's first four.
            let wide = if self.model == Model::First && count > 4 {
                0
            } else {
                magnified
            };
            let down = down >> magnified;
            let [x, tile] = [0x80, 0x81].map(|at| self.vram[list + at + sprite * 2]);
            let tile = usize::from(if large { tile & 0xFE } else { tile });
            let at = tiles + tile * 32 + down * 4;
            let planes: [u8; 4] = std::array::from_fn(|i| self.vram[at + i]);
            for i in 0..8usize << wide {
                let Some(x) = (usize::from(x) + i)
                    .checked_sub(left)
                    .filter(|&x| x < WIDTH)
                else {
                    continue;
                };
                let bit = 7 - (i >> wide);
                let color = planes
                    .iter()
                    .enumerate()
                    .map(|(i, p)| (p >> bit & 1) << i)
                    .sum::<u8>();
                if color == 0 {
                    continue;
                }
                if std::mem::replace(&mut taken[x], true) {
                    self.touching[x] = true;
                } else {
                    self.sprites[x] = color;
                }
            }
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
        for color in self.colors {
            w.u16(color);
        }
        w.u8(self.color_half);
        w.bytes(&self.registers);
        w.u8(self.status);
        w.bool(self.line_interrupt);
        w.u8(self.until);
        w.u16(self.addr);
        w.u8(self.code);
        w.u8(self.ahead);
        w.bool(self.half);
        w.u16(self.line);
        w.u16(self.lines);
        w.u8(self.across);
        w.u8(self.scroll_x);
        w.u8(self.scroll_y);
        w.bool(self.shown);
    }

    /// States are taken between pictures, when no line is half drawn.
    pub fn load_state(&mut self, r: &mut StateReader) -> Result<(), StateError> {
        r.bytes_into(&mut self.vram[..])?;
        for color in &mut self.colors {
            *color = r.u16()? & 0xFFF;
        }
        self.color_half = r.u8()?;
        r.bytes_into(&mut self.registers)?;
        self.status = r.u8()?;
        self.line_interrupt = r.bool()?;
        self.until = r.u8()?;
        self.addr = r.u16()? & 0x3FFF;
        self.code = r.u8()? & 3;
        self.ahead = r.u8()?;
        self.half = r.bool()?;
        let line = r.u16()?;
        self.lines = if r.u16()? == 313 { 313 } else { 262 };
        self.line = line % self.lines;
        self.across = r.u8()?;
        self.scroll_x = r.u8()?;
        self.scroll_y = r.u8()?;
        self.shown = r.bool()?;
        self.drawn = WIDTH;
        self.fit_frame();
        Ok(())
    }
}

/// What the port says of a clock of the line: half the dots gone by, from
/// $F4 as the line starts, with a gap where the beam goes back.
fn across(clock: u32) -> u8 {
    match clock * 3 / 4 % 171 {
        n @ 0..12 => (0xF4 + n) as u8,
        n @ 12..160 => (n - 12) as u8,
        n => (0xE9 + n - 160) as u8,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const AT: u32 = 0;

    fn set(vdp: &mut Vdp, register: u8, value: u8) {
        vdp.write_control(value, AT);
        vdp.write_control(0x80 | register, AT);
    }

    fn put(vdp: &mut Vdp, at: u16, bytes: &[u8]) {
        vdp.write_control(at as u8, AT);
        vdp.write_control(0x40 | (at >> 8) as u8, AT);
        bytes.iter().for_each(|&b| vdp.write_data(b, AT));
    }

    fn color(vdp: &mut Vdp, at: u8, bytes: &[u8]) {
        vdp.write_control(at, AT);
        vdp.write_control(0xC0, AT);
        bytes.iter().for_each(|&b| vdp.write_data(b, AT));
    }

    fn picture(vdp: &mut Vdp) {
        while !vdp.next_line() {}
        while !vdp.next_line() {}
    }

    /// Color n of the first set is n of red's and green's 16 shades, and
    /// the second's have blue as well: so a dot says which it is.
    fn chip(model: Model) -> Vdp {
        let mut vdp = Vdp::new(model, false, false);
        for i in 0..32u16 {
            vdp.colors[usize::from(i)] = i & 0xF | (i >> 4) << 8;
        }
        for (register, value) in [
            (0, 0x04),
            (1, 0x40),
            (2, 0xFF),
            (5, 0xFF),
            (6, 0xFB),
            (7, 5),
            (10, 0xFF),
        ] {
            set(&mut vdp, register, value);
        }
        // Tile 1 is all color 1, tile 2 color 2 in its left column.
        put(&mut vdp, 32, &[0xFF, 0, 0, 0].repeat(8));
        put(&mut vdp, 64, &[0, 0x80, 0, 0].repeat(8));
        put(&mut vdp, 0x3F00, &[0xD0]);
        vdp
    }

    fn dot(vdp: &Vdp, x: usize, y: usize) -> u8 {
        let at = (y * vdp.frame.width as usize + x) * 4;
        let p = &vdp.frame.pixels[at..at + 3];
        (p[0] / 0x11) | (p[2] / 0x11 << 4)
    }

    #[test]
    fn tiles_scroll_and_turn_over() {
        let mut vdp = chip(Model::Later);
        // Tile 2 at the top left, turned over beside it, and in the second
        // colors two rows down.
        put(&mut vdp, 0x3800, &[2, 0, 2, 2]);
        put(&mut vdp, 0x3880, &[2, 8]);
        picture(&mut vdp);
        assert_eq!(
            [(0, 0), (1, 0), (15, 7), (8, 0), (0, 16)].map(|(x, y)| dot(&vdp, x, y)),
            [2, 0, 2, 0, 0x12]
        );
        // Right by eleven, and up by sixteen.
        set(&mut vdp, 8, 11);
        set(&mut vdp, 9, 16);
        picture(&mut vdp);
        assert_eq!([10, 11, 12].map(|x| dot(&vdp, x, 0)), [0, 0x12, 0x10]);
        // The top stays, and the left column is covered.
        set(&mut vdp, 0, 0x64);
        set(&mut vdp, 9, 0);
        picture(&mut vdp);
        assert_eq!((dot(&vdp, 0, 0), dot(&vdp, 15, 0)), (0x15, 2));
        assert_eq!(dot(&vdp, 11, 16), 0x12);
        // Rows come round after 28.
        set(&mut vdp, 0, 0x04);
        set(&mut vdp, 8, 0);
        set(&mut vdp, 9, 216);
        picture(&mut vdp);
        assert_eq!((dot(&vdp, 0, 7), dot(&vdp, 0, 8)), (0, 2));
        // The right side doesn't go up and down with the rest.
        put(&mut vdp, 0x3800 + 48, &[2, 0, 2, 0]);
        put(&mut vdp, 0x3800 + 46, &[2, 0]);
        set(&mut vdp, 0, 0x84);
        picture(&mut vdp);
        assert_eq!(
            [(184, 0), (184, 8), (192, 0), (192, 8)].map(|(x, y)| dot(&vdp, x, y)),
            [0, 2, 2, 0]
        );
    }

    #[test]
    fn sprites_eight_to_a_line_and_touching() {
        let mut vdp = chip(Model::Later);
        put(&mut vdp, 0x2020, &[0xFF, 0, 0, 0].repeat(8));
        put(&mut vdp, 0x3F00, &[9; 9]);
        put(&mut vdp, 0x3F09, &[0xD0]);
        for i in 0..9 {
            put(&mut vdp, 0x3F80 + i * 2, &[i as u8 * 8, 1]);
        }
        picture(&mut vdp);
        assert_eq!(
            [(0, 9), (0, 10), (63, 17), (64, 10), (0, 18)].map(|(x, y)| dot(&vdp, x, y)),
            [0, 0x11, 0x11, 0, 0]
        );
        assert_eq!(vdp.read_status(0), FRAME | TOO_MANY | 0x1F);
        // Two that share a dot.
        put(&mut vdp, 0x3F02, &[0xD0]);
        put(&mut vdp, 0x3F82, &[7]);
        picture(&mut vdp);
        assert_eq!(vdp.read_status(0), FRAME | TOUCHED | 0x1F);
        // A tile in front covers them, but for its first color.
        put(&mut vdp, 0x3800 + 64, &[2, 0x10]);
        picture(&mut vdp);
        assert_eq!((dot(&vdp, 0, 10), dot(&vdp, 1, 10)), (2, 0x11));
        // Doubled.
        set(&mut vdp, 1, 0x41);
        picture(&mut vdp);
        assert_eq!(
            [(22, 25), (23, 25), (22, 26)].map(|(x, y)| dot(&vdp, x, y)),
            [0x11, 0, 0]
        );
    }

    #[test]
    fn the_first_chip_widens_four_sprites() {
        for (model, sixth) in [(Model::First, 0), (Model::Later, 0x11)] {
            let mut vdp = chip(model);
            put(&mut vdp, 0x2020, &[0xFF, 0, 0, 0].repeat(8));
            put(&mut vdp, 0x3F00, &[0; 6]);
            put(&mut vdp, 0x3F06, &[0xD0]);
            for i in 0..6 {
                put(&mut vdp, 0x3F80 + i * 2, &[i as u8 * 16, 1]);
            }
            set(&mut vdp, 1, 0x41);
            picture(&mut vdp);
            assert_eq!([55, 80, 88].map(|x| dot(&vdp, x, 1)), [0x11, 0x11, sixth]);
        }
    }

    #[test]
    fn a_change_in_the_middle_of_a_line_shows_from_there() {
        let mut vdp = chip(Model::Later);
        set(&mut vdp, 1, 0);
        picture(&mut vdp);
        while vdp.next_line() || vdp.line() != 50 {}
        // 128 dots in.
        vdp.write_control(6, 101);
        vdp.write_control(0x87, 101 + 1);
        picture(&mut vdp);
        let _ = vdp.next_line();
        // The picture after it has the new color all over.
        assert_eq!(dot(&vdp, 0, 50), 0x16);
        set(&mut vdp, 7, 5);
        while !vdp.next_line() {}
        while vdp.line() != 50 {
            vdp.next_line();
        }
        vdp.write_control(6, 101);
        vdp.write_control(0x87, 102);
        while !vdp.next_line() {}
        assert_eq!(
            [(255, 49), (128, 50), (129, 50), (0, 51)].map(|(x, y)| dot(&vdp, x, y)),
            [0x15, 0x15, 0x16, 0x16]
        );
    }

    #[test]
    fn the_line_counter_and_its_interrupt() {
        let mut vdp = chip(Model::Later);
        set(&mut vdp, 10, 15);
        set(&mut vdp, 0, 0x14);
        while !vdp.next_line() {}
        vdp.read_status(0);
        let mut at = Vec::new();
        while !vdp.next_line() {
            if vdp.interrupts() {
                at.push(vdp.line());
                vdp.read_status(0);
            }
        }
        assert_eq!(at, (0..12).map(|i| i * 16 + 15).collect::<Vec<_>>());
        for (pal, mode, last, back) in [
            (false, [0x04, 0x40], 0xDA, 0xD5),
            (false, [0x06, 0x50], 0xEA, 0xE5),
            (true, [0x04, 0x40], 0xF2, 0xBA),
            (true, [0x06, 0x50], 0x02, 0xCA),
            (true, [0x06, 0x48], 0x0A, 0xD2),
        ] {
            vdp.set_pal(pal);
            set(&mut vdp, 0, mode[0]);
            set(&mut vdp, 1, mode[1]);
            while vdp.line() != 0 {
                vdp.next_line();
            }
            let mut seen = vec![0];
            while vdp.line() + 1 < vdp.lines.into() {
                vdp.next_line();
                seen.push(vdp.line_port());
            }
            let turn = seen
                .windows(2)
                .find(|w| w[1] != w[0].wrapping_add(1))
                .unwrap();
            assert_eq!((turn, *seen.last().unwrap()), (&[last, back][..], 0xFF));
        }
        assert_eq!(
            [0, 15, 16, 210, 212, 214, 227].map(across),
            [0xF4, 0xFF, 0x00, 0x91, 0x93, 0xE9, 0xF3]
        );
    }

    #[test]
    fn the_game_gear_shows_the_middle_in_more_colors() {
        let mut vdp = Vdp::new(Model::Later, true, false);
        assert_eq!((vdp.frame.width, vdp.frame.height), (160, 144));
        set(&mut vdp, 0, 4);
        set(&mut vdp, 1, 0x40);
        set(&mut vdp, 2, 0xFF);
        put(&mut vdp, 32, &[0xFF, 0, 0, 0].repeat(8));
        put(&mut vdp, 0x3F00, &[0xD0]);
        put(&mut vdp, 0x3800 + 3 * 64 + 12, &[1]);
        // The first half waits for the second.
        color(&mut vdp, 2, &[0x21]);
        assert_eq!(vdp.colors[1], 0);
        color(&mut vdp, 3, &[0xF3]);
        picture(&mut vdp);
        assert_eq!(vdp.frame.pixels[..4], [0x11, 0x22, 0x33, 0xFF]);
        assert_eq!(vdp.frame.pixels[32..36], [0, 0, 0, 0xFF]);
    }
}
