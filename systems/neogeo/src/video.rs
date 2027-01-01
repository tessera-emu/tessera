//! The picture chip (LSPC): its memory, how the processor reaches it, the
//! beam, and the two interrupts that come from that. So far it draws the
//! text in front and the color behind.

use tessera_core::{Framebuffer, StateError, StateReader, StateWriter};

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

/// What the interrupts are, by the bit that puts each out.
pub const POWERED: u8 = 1;
const COUNTED: u8 = 2;
const ENDED: u8 = 4;

// What the mode register says of the counter.
const ASKS: u16 = 0x10;
const ON_WRITE: u16 = 0x20;
const ON_END: u16 = 0x40;
const ON_ZERO: u16 = 0x80;

const NEVER: u64 = u64::MAX;

/// What the board tells the picture: the text's tiles, and the lines of the
/// system latch that reach it.
pub struct Wiring<'a> {
    pub tiles: &'a [u8],
    pub second_palette: bool,
}

pub struct Video {
    /// 32 K words of it, and 2 K of a faster kind from $8000.
    pub memory: Box<[u16; 0x8800]>,
    /// Two palettes of 4,096 colors.
    pub colors: Box<[u16; 0x2000]>,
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
                }
                self.began = now;
                self.line = (self.line + 1) % LINES;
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
                (if line >= 0x200 { line - LINES } else { line }) << 7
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

    /// One line: the text in front, of 40 columns, over one color.
    fn draw(&mut self, wiring: &Wiring) {
        let bank = usize::from(wiring.second_palette) * 0x1000;
        let colors = &self.colors[bank..bank + 0x1000];
        let behind = shown(colors[0xFFF]);
        let (row, y) = (usize::from(self.line / 8), usize::from(self.line % 8));
        let start = usize::from(self.line - SHOWN.start) * WIDTH as usize * 4;
        let line = &mut self.picture.pixels[start..start + WIDTH as usize * 4];
        for (column, dots) in line.as_chunks_mut::<32>().0.iter_mut().enumerate() {
            let entry = usize::from(self.memory[0x7000 + column * 32 + row]);
            let tile = (entry & 0xFFF) * 32 + y;
            for (x, dot) in dots.as_chunks_mut::<4>().0.iter_mut().enumerate() {
                // The tile's columns are two dots each, the third one first.
                let two = wiring.tiles.get(tile + [0x10, 0x18, 0, 8][x / 2]).copied();
                let color = usize::from(two.unwrap_or(0) >> (x % 2 * 4) & 0xF);
                *dot = if color == 0 {
                    behind
                } else {
                    shown(colors[(entry >> 8 & 0xF0) + color])
                };
            }
        }
    }

    pub fn save_state(&self, w: &mut StateWriter) {
        self.memory.iter().for_each(|v| w.u16(*v));
        self.colors.iter().for_each(|v| w.u16(*v));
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

/// A color as the screen has it: five bits of each, whose lowest are apart
/// from the rest, and one that makes all three a little darker.
// ponytail: straight steps; the board's resistors come with step 2.
fn shown(color: u16) -> [u8; 4] {
    let part = |high: u16, low: u16| {
        let six = (color >> high & 0xF) << 2 | (color >> low & 1) << 1 | (color >> 15 ^ 1);
        (six * 255 / 63) as u8
    };
    [part(8, 14), part(4, 13), part(0, 12), 255]
}

#[cfg(test)]
mod tests {
    use super::*;

    const BARE: Wiring = Wiring {
        tiles: &[],
        second_palette: false,
    };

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
}
