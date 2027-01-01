//! The picture chip (LSPC): its memory, how the processor reaches it, the
//! beam, and the two interrupts that come from that. It has no backgrounds:
//! all there is are sprites, a layer of text in front and a color behind.
//!
//! How the sprites work is from Geolith by Rupert Carmichael and MAME by
//! Bryan McPhail, Ernesto Corvi, Andrew Prime and Zsolt Vasvari (both
//! BSD-3-Clause).

use tessera_core::{Framebuffer, StateError, StateReader, StateWriter};

use crate::guard::TextBanks;

/// Ticks of the board's crystal in a dot and a line, and lines in a picture.
const DOT: u64 = 4;
pub const LINE: u64 = 384 * DOT;
const LINES: u16 = 264;
/// The lines that show.
const SHOWN: std::ops::Range<u16> = 16..240;
pub const WIDTH: u32 = 320;
pub const HEIGHT: u32 = (SHOWN.end - SHOWN.start) as u32;
/// How far into the line after them the processor is told, and the counter
/// starts over: as MAME has it.
const TOLD: u64 = 58;
const RELOAD: u64 = 1146;

/// The sprites there are, from 1, and how many fit on a line.
const SPRITES: usize = 382;
const ON_A_LINE: usize = 96;
/// How many lines early the sprites on one are looked up.
const EARLY: u16 = 2;
/// Which of a tile's 16 dots are left, by how narrow it is; bit 0 the left.
const SHRUNK: [u16; 16] = [
    0x0100, 0x0110, 0x1110, 0x1114, 0x5114, 0x5154, 0x5554, 0x5555, 0x5755, 0x575D, 0xD75D, 0xD7DD,
    0xF7DD, 0xF7DF, 0xFFDF, 0xFFFF,
];
/// Where the palettes in the shadow are, in the mixed colors.
const SHADOW: usize = 0x2000;

/// What the interrupts are, by the bit that puts each out.
pub const POWERED: u8 = 1;
pub const COUNTED: u8 = 2;
pub const ENDED: u8 = 4;

// What the mode register says: the tiles that move by themselves don't,
// and of the counter. Its upper half is how long those take.
const STILL: u16 = 8;
const ASKS: u16 = 0x10;
const ON_WRITE: u16 = 0x20;
const ON_END: u16 = 0x40;
const ON_ZERO: u16 = 0x80;

const NEVER: u64 = u64::MAX;

/// What the board tells the picture: the text's tiles, the sprites' ones,
/// the table of which lines are left of a shrunk sprite, and the lines of
/// the system latch that reach it.
pub struct Wiring<'a> {
    pub tiles: &'a [u8],
    pub text_banks: TextBanks,
    pub sprites: Tiles<'a>,
    pub shrink: &'a [u8],
    pub shadow: bool,
    pub second_palette: bool,
    /// Nothing is shown at all, as the CD can have it.
    pub dark: bool,
}

pub struct Video {
    /// 32 K words of it, and 2 K of a faster kind from $8000.
    pub memory: Box<[u16; 0x8800]>,
    /// Two palettes of 4,096 colors.
    pub colors: Box<[u16; 0x2000]>,
    /// The same as the screen has them, and again in the shadow.
    shown: Box<[[u8; 4]; 0x4000]>,
    levels: [[u8; 32]; 4],
    /// The sprites on an even line and an odd one: their colors and 1, or 0.
    lines: [[u16; WIDTH as usize]; 2],
    /// Which of their eight pictures the moving tiles show, and how many
    /// more times they do.
    step_of_tiles: u8,
    again: u8,
    addr: u16,
    step: u16,
    mode: u16,
    /// The line the beam is on, when it began, and when the chip next has
    /// something to do.
    pub line: u16,
    began: u64,
    pub next: u64,
    told_at: u64,
    reload_at: u64,
    counted_at: u64,
    reload: u32,
    /// The interrupts asked for.
    pub asking: u8,
    /// The last line that shows is over, since this was cleared.
    pub ended: bool,
    pub picture: Framebuffer,
    line_drawn: [[u8; 4]; WIDTH as usize],
}

/// The sprites' tiles, their dots side by side: 16 lines of eight bytes.
#[derive(Clone, Copy)]
pub struct Tiles<'a>(pub &'a [u8]);

impl Tiles<'_> {
    /// A line of a tile, the left dot in the lowest four bits. The tiles
    /// repeat after as many as fill a power of two.
    fn row(self, tile: usize, line: usize) -> u64 {
        let all = self.0.len().next_power_of_two();
        let at = (tile * 128 + line * 8) & (all - 1);
        let row = self.0.get(at..).and_then(|rest| rest.first_chunk());
        row.map_or(0, |row| u64::from_le_bytes(*row))
    }
}

/// Puts a tile's dots side by side. As the chips have it, a line's right
/// half comes 64 bytes before the left, and each bit of eight dots is a byte.
pub fn arrange(tiles: &mut [u8]) {
    for tile in tiles.as_chunks_mut::<128>().0 {
        let was = *tile;
        for (line, to) in tile.as_chunks_mut::<8>().0.iter_mut().enumerate() {
            let half = |at: usize| {
                let bits = |byte: usize| spread(was[at + line * 4 + byte]);
                bits(0) | bits(2) << 1 | bits(1) << 2 | bits(3) << 3
            };
            *to = (u64::from(half(64)) | u64::from(half(0)) << 32).to_le_bytes();
        }
    }
}

/// Whether the BIOS is testing the memory for colors, as it does when the power
/// comes on: it holds one of the test's two patterns or its own addresses. The
/// real machine shows that, in green, until all its memory is tested. Either
/// end is enough, as the test may be at the other.
fn under_test(colors: &[u16; 0x1000]) -> bool {
    [1..16, 0xFF1..0x1000]
        .into_iter()
        .any(|mut end| end.all(|at| [0x5555, 0xAAAA, at as u16 * 2].contains(&colors[at])))
}

/// Which 4,096 tiles a line of text has, in a game with a list of them: each
/// is two entries, and one that changes it takes a line more.
fn bank_of_line(memory: &[u16; 0x8800], row: usize) -> u16 {
    let wanted = (row + 30) % 32;
    let (mut bank, mut line) = (0, 0);
    for entry in (0..64).step_by(2) {
        let to = memory[0x7580 + entry];
        if memory[0x7500 + entry] == 0x200 && to & 0xFF00 == 0xFF00 {
            bank = to & 3;
            line += 1;
        }
        if line >= wanted {
            break;
        }
        line += 1;
    }
    bank ^ 3
}

/// Every bit in the lowest of four.
pub fn spread(byte: u8) -> u32 {
    let v = u32::from(byte);
    let v = (v | v << 12) & 0x000F_000F;
    let v = (v | v << 6) & 0x0303_0303;
    (v | v << 3) & 0x1111_1111
}

/// Where a word of it is: the fast part repeats.
fn place(addr: u16) -> usize {
    usize::from(if addr & 0x8000 != 0 {
        addr & 0x87FF
    } else {
        addr
    })
}

impl Video {
    pub fn new() -> Video {
        Video {
            memory: Box::new([0; 0x8800]),
            colors: Box::new([0; 0x2000]),
            shown: Box::new([[0, 0, 0, 255]; 0x4000]),
            levels: std::array::from_fn(|i| levels(i & 1 != 0, i & 2 != 0)),
            lines: [[0; WIDTH as usize]; 2],
            step_of_tiles: 0,
            again: 0,
            addr: 0,
            step: 0,
            mode: 0,
            line: 0,
            began: 0,
            next: LINE,
            told_at: NEVER,
            reload_at: NEVER,
            counted_at: NEVER,
            reload: 0,
            asking: POWERED,
            ended: false,
            picture: Framebuffer::new(WIDTH, HEIGHT),
            line_drawn: [[0; 4]; WIDTH as usize],
        }
    }

    fn plan(&mut self) {
        self.next = (self.began + LINE)
            .min(self.told_at)
            .min(self.reload_at)
            .min(self.counted_at);
    }

    /// Has the chip do what it does up to `clock`.
    pub fn run_to(&mut self, clock: u64, wiring: &Wiring) {
        while self.next <= clock {
            let now = self.next;
            if now == self.counted_at {
                self.counted_at = NEVER;
                if self.mode & ASKS != 0 {
                    self.asking |= COUNTED;
                }
                if self.mode & ON_ZERO != 0 {
                    self.count_from(now);
                }
            }
            if now == self.told_at {
                self.told_at = NEVER;
                self.asking |= ENDED;
            }
            if now == self.reload_at {
                self.reload_at = NEVER;
                if self.mode & ON_END != 0 {
                    self.count_from(now);
                }
            }
            if now == self.began + LINE {
                if SHOWN.contains(&self.line) {
                    self.draw(wiring);
                    self.show();
                }
                if SHOWN.contains(&(self.line + EARLY)) {
                    self.sprites(self.line + EARLY, wiring);
                }
                self.began = now;
                self.line = (self.line + 1) % LINES;
                if self.line == 0 {
                    let over = self.again == 0;
                    self.step_of_tiles = (self.step_of_tiles + u8::from(over)) & 7;
                    self.again = if over {
                        (self.mode >> 8) as u8
                    } else {
                        self.again - 1
                    };
                }
                if self.line == SHOWN.end {
                    self.ended = true;
                    self.told_at = now + TOLD;
                    self.reload_at = now + RELOAD;
                }
            }
            self.plan();
        }
    }

    fn count_from(&mut self, now: u64) {
        self.counted_at = now + (u64::from(self.reload) + 1) * DOT;
    }

    pub fn read(&self, addr: u32) -> u16 {
        match addr >> 1 & 3 {
            0 | 1 => self.memory[place(self.addr)],
            2 => self.step,
            _ => {
                // Lines count to $1FF from $F8, and the first is $100.
                let line = self.line + 0x100;
                let line = if line >= 0x200 { line - LINES } else { line };
                line << 7 | u16::from(self.step_of_tiles)
            }
        }
    }

    pub fn write(&mut self, addr: u32, value: u16, clock: u64) {
        match addr >> 1 & 7 {
            0 => self.addr = value,
            1 => {
                self.memory[place(self.addr)] = value;
                // It stays in its half of the addresses.
                self.addr = self.addr & 0x8000 | self.addr.wrapping_add(self.step) & 0x7FFF;
            }
            2 => self.step = value,
            3 => self.mode = value,
            4 => self.reload = self.reload & 0xFFFF | u32::from(value) << 16,
            5 => {
                self.reload = self.reload & 0xFFFF_0000 | u32::from(value);
                if self.mode & ON_WRITE != 0 {
                    self.count_from(clock);
                    self.plan();
                }
            }
            6 => self.asking &= !(value as u8),
            _ => {}
        }
    }

    /// Put a color in the palette, as `half` has the bits to change.
    pub fn set_color(&mut self, at: usize, value: u16, half: u16) {
        let color = self.colors[at] & !half | value & half;
        self.colors[at] = color;
        self.mix(at, color);
    }

    fn mix(&mut self, at: usize, color: u16) {
        // Five bits of each, whose lowest are apart from the rest, and one
        // that makes all three a little darker.
        let dark = usize::from(color >> 15);
        for (shadow, shown) in [at, at | SHADOW].into_iter().enumerate() {
            let level = |high: u16, low: u16| {
                let five = (color >> high & 0xF) << 1 | color >> low & 1;
                self.levels[shadow << 1 | dark][usize::from(five)]
            };
            self.shown[shown] = [level(8, 14), level(4, 13), level(0, 12), 255];
        }
    }

    /// Leave the outer column of text on each side out of the picture, or not.
    pub fn hide_edges(&mut self, hide: bool) {
        self.picture = Framebuffer::new(WIDTH - u32::from(hide) * 16, HEIGHT);
    }

    /// The line drawn goes in the picture.
    fn show(&mut self) {
        let wide = self.picture.width as usize;
        let drawn = &self.line_drawn[(WIDTH as usize - wide) / 2..][..wide];
        let to = usize::from(self.line - SHOWN.start) * wide * 4;
        self.picture.pixels[to..to + wide * 4].copy_from_slice(drawn.as_flattened());
    }

    /// One line: the text, of 40 columns, over the sprites, over one color.
    fn draw(&mut self, wiring: &Wiring) {
        let bank = usize::from(wiring.second_palette) << 12 | usize::from(wiring.shadow) * SHADOW;
        let colors = self.shown[bank..].first_chunk::<0x1000>().unwrap();
        let (row, y) = (usize::from(self.line / 8), usize::from(self.line % 8));
        let dots = &mut self.line_drawn;
        if wiring.dark || under_test(self.colors[bank & 0x1000..].first_chunk().unwrap()) {
            dots.fill([0, 0, 0, 255]);
            return;
        }
        // Where there's none, this is the last color, which is behind them.
        for (dot, color) in dots.iter_mut().zip(&self.lines[usize::from(self.line & 1)]) {
            *dot = colors[usize::from(color.wrapping_sub(1) & 0xFFF)];
        }
        let of_line = match wiring.text_banks {
            TextBanks::Lines => bank_of_line(&self.memory, row),
            _ => 0,
        };
        for (column, dots) in dots.as_chunks_mut::<8>().0.iter_mut().enumerate() {
            let entry = usize::from(self.memory[0x7000 + column * 32 + row]);
            let bank = match wiring.text_banks {
                TextBanks::None => 0,
                TextBanks::Lines => of_line,
                TextBanks::Tiles => {
                    let six = self.memory[0x7500 + (row + 31) % 32 + column / 6 * 32];
                    !six >> ((5 - column % 6) * 2) & 3
                }
            };
            let tile = (usize::from(bank) << 12 | entry & 0xFFF) * 32 + y;
            for (x, dots) in dots.as_chunks_mut::<2>().0.iter_mut().enumerate() {
                // The tile's columns are two dots each, the third one first.
                let two = wiring.tiles.get(tile + [0x10, 0x18, 0, 8][x]);
                let two = usize::from(two.copied().unwrap_or(0));
                for (dot, color) in dots.iter_mut().zip([two & 0xF, two >> 4]) {
                    if color != 0 {
                        *dot = colors[(entry >> 8 & 0xF0) + color];
                    }
                }
            }
        }
    }

    /// Finds the sprites on a line and draws them: strips a tile wide, of up
    /// to 32 tiles, the later ones in front.
    fn sprites(&mut self, line: u16, wiring: &Wiring) {
        let memory = &self.memory;
        let to = &mut self.lines[usize::from(line & 1)];
        to.fill(0);
        let step = self.step_of_tiles;
        let (mut x, mut y, mut tall, mut shrink_y, mut shrink_x) = (0, 0, 0, 0, 0);
        let mut found = 0;
        for sprite in 1..SPRITES {
            let (shrink, place) = (memory[0x8000 + sprite], memory[0x8200 + sprite]);
            if place & 0x40 != 0 {
                // It goes to the right of the one before.
                x += shrink_x + 1;
            } else {
                x = usize::from(memory[0x8400 + sprite] >> 7);
                y = place >> 7;
                tall = place & 0x3F;
                shrink_y = shrink & 0xFF;
            }
            shrink_x = usize::from(shrink >> 8 & 0xF);
            let row = (line + y) & 0x1FF;
            if row >= tall * 16 {
                continue;
            }
            if found == ON_A_LINE {
                break;
            }
            found += 1;
            x &= 0x1FF;
            if (WIDTH as usize..=0x1F0).contains(&x) {
                continue;
            }
            // The lower half is the upper one's mirror image.
            let mut below = row > 0xFF;
            let mut row = if below { row ^ 0x1FF } else { row };
            if tall > 32 {
                // And this height has what's left of it again and again.
                let again = (shrink_y + 1) * 2;
                row %= again;
                if row > shrink_y {
                    row = again - 1 - row;
                    below = !below;
                }
            }
            let at = wiring.shrink.get(usize::from(shrink_y << 8 | row));
            let at = usize::from(at.copied().unwrap_or(0)) ^ if below { 0x1FF } else { 0 };
            let entry = sprite * 64 + (at >> 4) * 2;
            let look = memory[entry + 1];
            let mut tile = usize::from(memory[entry]) | usize::from(look & 0xF0) << 12;
            if self.mode & STILL == 0 {
                let moving = match look >> 2 & 3 {
                    0 => 0,
                    1 => 3,
                    _ => 7,
                };
                tile = tile & !moving | usize::from(step) & moving;
            }
            let line_in = at & 0xF ^ if look & 2 != 0 { 0xF } else { 0 };
            let mut dots = wiring.sprites.row(tile, line_in);
            if dots == 0 {
                continue;
            }
            if look & 1 != 0 {
                dots = dots.swap_bytes();
                dots = dots >> 4 & 0x0F0F_0F0F_0F0F_0F0F | (dots & 0x0F0F_0F0F_0F0F_0F0F) << 4;
            }
            let palette = (look >> 8 << 4) + 1;
            let mut at = x;
            for i in 0..16 {
                if SHRUNK[shrink_x] >> i & 1 != 0 {
                    let color = (dots >> (i * 4) & 0xF) as u16;
                    if color != 0 && at & 0x1FF < WIDTH as usize {
                        to[at & 0x1FF] = palette + color;
                    }
                    at += 1;
                }
            }
        }
    }

    pub fn save_state(&self, w: &mut StateWriter) {
        self.memory.iter().for_each(|v| w.u16(*v));
        self.colors.iter().for_each(|v| w.u16(*v));
        self.lines.iter().flatten().for_each(|v| w.u16(*v));
        w.u8(self.step_of_tiles);
        w.u8(self.again);
        w.u16(self.addr);
        w.u16(self.step);
        w.u16(self.mode);
        w.u16(self.line);
        w.u64(self.began);
        w.u64(self.told_at);
        w.u64(self.reload_at);
        w.u64(self.counted_at);
        w.u32(self.reload);
        w.u8(self.asking);
    }

    pub fn load_state(&mut self, r: &mut StateReader) -> Result<(), StateError> {
        for v in self.memory.iter_mut().chain(self.colors.iter_mut()) {
            *v = r.u16()?;
        }
        for at in 0..self.colors.len() {
            self.mix(at, self.colors[at]);
        }
        for v in self.lines.iter_mut().flatten() {
            *v = r.u16()?;
        }
        self.step_of_tiles = r.u8()? & 7;
        self.again = r.u8()?;
        self.addr = r.u16()?;
        self.step = r.u16()?;
        self.mode = r.u16()?;
        self.line = r.u16()? % LINES;
        self.began = r.u64()?;
        self.told_at = r.u64()?;
        self.reload_at = r.u64()?;
        self.counted_at = r.u64()?;
        self.reload = r.u32()?;
        self.asking = r.u8()?;
        self.plan();
        Ok(())
    }
}

/// What a part of a color comes to on the screen, by its five bits. Each
/// has a resistor to the output, and two more pull that down: one for the
/// darker half of the colors, and one for the whole picture's shadow.
fn levels(dark: bool, shadow: bool) -> [u8; 32] {
    let parts = [3900.0, 2200.0, 1000.0, 470.0, 220.0].map(|ohms: f64| 1.0 / ohms);
    let all: f64 = parts.iter().sum();
    let down = f64::from(u8::from(dark)) / 8200.0 + f64::from(u8::from(shadow)) / 150.0;
    std::array::from_fn(|five| {
        let on = parts
            .iter()
            .enumerate()
            .filter(|(bit, _)| five >> bit & 1 != 0);
        let on: f64 = on.map(|(_, part)| part).sum();
        (255.0 * on / (all + down)).round() as u8
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const BARE: Wiring = Wiring {
        text_banks: TextBanks::None,
        tiles: &[],
        sprites: Tiles(&[]),
        shrink: &[],
        shadow: false,
        second_palette: false,
        dark: false,
    };

    #[test]
    fn the_test_of_the_colors_is_told_from_a_picture() {
        let own: [u16; 0x1000] = std::array::from_fn(|at| at as u16 * 2);
        assert!(under_test(&own) && under_test(&[0x5555; 0x1000]));
        // Halfway through, and then a picture that has some such colors.
        let mut colors = own;
        colors[9] = 0x7FFF;
        assert!(under_test(&colors));
        colors[0xFF9] = 0x7FFF;
        assert!(!under_test(&colors) && !under_test(&[0; 0x1000]));
    }

    #[test]
    fn its_memory_is_reached_a_word_at_a_time_in_two_halves() {
        let mut video = Video::new();
        video.write(4, 0x20, 0);
        video.write(0, 0x7FF0, 0);
        video.write(2, 0x1234, 0);
        // On past the end of the first half is its start.
        video.write(2, 0x5678, 0);
        assert_eq!((video.memory[0x7FF0], video.memory[0x10]), (0x1234, 0x5678));
        video.write(0, 0x8FFF, 0);
        video.write(2, 0x9ABC, 0);
        assert_eq!(video.memory[0x87FF], 0x9ABC);
        assert_eq!(video.addr, 0x901F);
    }

    #[test]
    fn the_processor_is_told_once_a_picture_and_when_it_counted() {
        let mut video = Video::new();
        video.write(0xC, 7, 0);
        assert_eq!(video.read(6), 0x8000);
        // The end of what shows is line $1F0.
        video.run_to(240 * LINE, &BARE);
        assert_eq!(
            (video.read(6) >> 7, video.ended, video.asking),
            (0x1F0, true, 0)
        );
        video.run_to(240 * LINE + TOLD, &BARE);
        assert_eq!(video.asking, ENDED);
        video.run_to(256 * LINE, &BARE);
        assert_eq!(video.read(6) >> 7, 0xF8);
        // A hundred dots on, and again and again.
        video.write(0xC, 7, 0);
        video.write(6, ASKS | ON_WRITE | ON_ZERO, 0);
        let start = 300 * LINE;
        video.run_to(start, &BARE);
        video.write(8, 0, start);
        video.write(10, 99, start);
        for round in 1..4 {
            video.run_to(start + 400 * round - 1, &BARE);
            assert_eq!(video.asking, 0);
            video.run_to(start + 400 * round, &BARE);
            assert_eq!(video.asking, COUNTED);
            video.write(0xC, 2, 0);
        }
    }

    #[test]
    fn strips_join_shrink_turn_around_and_stop_at_96_to_a_line() {
        // Tile 1 has the colors 0 to 15 across, and 4 the same one dot over.
        let mut tiles = vec![0; 8 * 128];
        for (tile, over) in [(1, 0), (4, 1)] {
            for line in 0..16 {
                for x in 0..16 {
                    let at = tile * 128 + line * 4 + if x < 8 { 64 } else { 0 };
                    for (bit, byte) in [0, 2, 1, 3].into_iter().enumerate() {
                        tiles[at + byte] |= (((x + over) >> bit & 1) << (x % 8)) as u8;
                    }
                }
            }
        }
        arrange(&mut tiles);
        // No line is left out.
        let shrink: Vec<u8> = (0..0x1_0000).map(|i| i as u8).collect();
        let wiring = Wiring {
            sprites: Tiles(&tiles),
            shrink: &shrink,
            ..BARE
        };
        let mut video = Video::new();
        // Dots of color n of palette 2 come out as n.
        (0..16).for_each(|n| video.shown[0x20 + n] = [n as u8; 4]);
        let put = |video: &mut Video, sprite: usize, tile: u16, look: u16, scb: [u16; 3]| {
            video.memory[sprite * 64] = tile;
            video.memory[sprite * 64 + 1] = 0x200 | look;
            (0..3).for_each(|i| video.memory[0x8000 + i * 0x200 + sprite] = scb[i]);
        };
        // One tile high, on the lines from 20 on, at 2 dots off the left; a
        // turned one, four dots wide, joined to it; and a moving one.
        let y = (512 - 20) << 7 | 1;
        put(&mut video, 1, 1, 0, [0x0FFF, y, 510 << 7]);
        put(&mut video, 2, 1, 1, [0x03FF, 0x40, 0]);
        put(&mut video, 3, 5, 4, [0x0FFF, 0x40, 0]);
        let row = |video: &mut Video, line: u16| {
            video.sprites(line, &wiring);
            video.lines[usize::from(line & 1)].map(|c| c.saturating_sub(0x21))
        };
        assert_eq!(row(&mut video, 19), [0; 320]);
        assert_eq!(row(&mut video, 36), [0; 320]);
        let got = row(&mut video, 20);
        assert_eq!(got[..14], [2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15]);
        assert_eq!(got[14..18], [13, 11, 7, 3]);
        assert_eq!(got[18..22], [1, 2, 3, 4]);
        // The moving one goes on to 5, which is empty, unless it's still.
        video.step_of_tiles = 1;
        assert_eq!(row(&mut video, 20)[18..22], [0; 4]);
        // 94 more on the line are one too many.
        for sprite in 4..98 {
            put(&mut video, sprite, 1, 0, [0x0FFF, y, 100 << 7]);
        }
        put(&mut video, 97, 1, 0, [0x0FFF, y, 200 << 7]);
        assert_eq!(row(&mut video, 20)[201], 0);
        put(&mut video, 96, 1, 0, [0x0FFF, y, 200 << 7]);
        assert_eq!(row(&mut video, 20)[201], 1);
    }

    #[test]
    fn a_color_is_what_its_resistors_make() {
        let mut video = Video::new();
        for (at, color) in [0x7FFF, 0xFFFF, 0x4F00, 0x0000].into_iter().enumerate() {
            video.set_color(at, color, 0xFFFF);
        }
        assert_eq!(
            video.shown[..4],
            [
                [255, 255, 255, 255],
                [251, 251, 251, 255],
                [255, 0, 0, 255],
                [0, 0, 0, 255]
            ]
        );
        // The shadow leaves a little more than half.
        assert_eq!(video.shown[SHADOW], [142, 142, 142, 255]);
        // Half a word leaves the other.
        video.set_color(0, 0, 0xFF);
        assert_eq!(video.colors[0], 0x7F00);
    }
}
