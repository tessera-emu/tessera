//! The picture: backgrounds in all six modes, sprites, the windows, blending
//! and mosaic, drawn dot by dot.
//!
//! Each part works on its own cycles of a line, 1232 to the line, as the
//! handheld's does:
//!
//! - a tiled background reads a map entry every 32 cycles and its tile's
//!   dots in between, one background on each of four cycles;
//! - a rotated background or a bitmap reads a dot every four cycles;
//! - sprites are found and drawn a line ahead, from cycle 40, a read every
//!   other cycle, and what doesn't fit before the time runs out is left out;
//! - the windows' edges are met four cycles a dot from the line's start;
//! - dot `x` is put together at cycle 46 + 4`x` and colored two cycles on.
//!
//! Nothing is drawn until someone could tell: the machine calls
//! [`Ppu::sync`] before the game touches video memory or a video register,
//! and the picture catches up to that cycle first. So a write in the middle
//! of a line lands on the dot it should.
//!
//! Each read of video memory is remembered for a cycle, because the CPU
//! has to wait when it wants the same memory at the same time
//! ([`Ppu::busy`]).
//!
//! The cycle each thing happens on is from NanoBoyAdvance (GPL-3.0-or-later),
//! whose authors measured them on the hardware; the code here is our own.

use tessera_core::{Framebuffer, StateError, StateReader, StateWriter};

pub const WIDTH: usize = 240;
pub const HEIGHT: usize = 160;

/// Cycles in a line.
const LINE: u32 = 1232;
/// When sprites for the next line start, and `DISPCNT` is noted.
const SPRITES_AT: u32 = 40;
/// A color straight from video memory, not a place in the palette.
const DIRECT: u16 = 0x8000;
/// Layers, as the blend register numbers them.
const OBJ: u8 = 4;
const BACKDROP: u8 = 5;

/// Sprite sizes by shape, then size.
const OBJ_SIZES: [[(i32, i32); 4]; 4] = [
    [(8, 8), (16, 16), (32, 32), (64, 64)],
    [(16, 8), (32, 8), (32, 16), (64, 32)],
    [(8, 16), (8, 32), (16, 32), (32, 64)],
    // A shape that isn't one: it draws as 8 by 8.
    [(8, 8), (8, 8), (8, 8), (8, 8)],
];

/// Which video memory a read was of.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Memory {
    Palette,
    Backgrounds,
    Sprites,
    Oam,
}

/// A dot of the sprites' line.
#[derive(Clone, Copy, PartialEq)]
struct ObjDot {
    /// Place in the sprites' palette; 0 is no dot.
    color: u8,
    priority: u8,
    /// From a sprite that blends whatever the blend register says.
    alpha: bool,
    /// From a sprite that is part of the sprites' window.
    window: bool,
    mosaic: bool,
}

const NO_DOT: ObjDot = ObjDot { color: 0, priority: 4, alpha: false, window: false, mosaic: false };

/// A tiled background partway along a line.
#[derive(Clone, Copy, Default)]
struct Text {
    /// Halfwords of the tile's row still to read, and where from.
    fetches: u8,
    addr: u32,
    /// The dots read and not yet shown.
    data: u16,
    remaining: u8,
    palette: u8,
    flip: bool,
}

/// A rotated background, or the bitmap, partway along a line.
#[derive(Clone, Copy, Default)]
struct Rotated {
    x: i32,
    y: i32,
    outside: bool,
    addr: u32,
}

/// A sprite being drawn.
#[derive(Clone, Copy, Default)]
struct Drawing {
    /// Where its next dot goes, and how many are left.
    x: i32,
    left: i32,
    rotated: bool,
    /// Rotated sprites wait a cycle before their first dot.
    idle: bool,
    /// Where in the sprite the next dot comes from: whole dots, or 8.8
    /// fixed point for a rotated one.
    tx: i32,
    ty: i32,
    matrix: [i16; 4],
    width: i32,
    height: i32,
    hflip: bool,
    tile: u32,
    wide: bool,
    palette: u8,
    priority: u8,
    mode: u8,
    mosaic: bool,
    /// How long the search waits while this one draws.
    wait: i32,
    /// Where it starts, for the rotated ones' arithmetic.
    x0: i32,
    y0: i32,
    group: u32,
}

/// The search through the sprites for the next line, and the drawing.
#[derive(Clone, Copy)]
struct Sprites {
    running: bool,
    cycle: u32,
    limit: u32,
    /// The line they're for.
    line: u16,
    mosaic_y: u8,
    index: u8,
    step: u8,
    wait: i32,
    delay: bool,
    drawing: bool,
    now: Drawing,
    next: Drawing,
}

/// The dot being put together.
#[derive(Clone, Copy, Default)]
struct Merge {
    blank: bool,
    layers: [u8; 2],
    second: u16,
    color: u16,
    force: bool,
    effects: bool,
    /// How far into a mosaic block: backgrounds, then sprites.
    mosaic_x: [u8; 2],
}

pub struct Ppu {
    pub dispcnt: u16,
    pub greenswap: u16,
    /// The interrupt enables and the line to compare, as written. The
    /// flags are the machine's, which knows the time.
    pub dispstat: u16,
    pub vcount: u16,
    pub bgcnt: [u16; 4],
    pub bghofs: [u16; 4],
    pub bgvofs: [u16; 4],
    /// PA, PB, PC, PD of backgrounds 2 and 3.
    pub affine: [[i16; 4]; 2],
    /// Their reference points as written, 20.8 fixed point in 28 bits.
    pub reference: [[u32; 2]; 2],
    /// Where each has got to down the frame.
    pub current: [[i32; 2]; 2],
    /// Written since the line began: taken up when the next one does.
    written: [[bool; 2]; 2],
    pub winh: [u16; 2],
    pub winv: [u16; 2],
    pub winin: u16,
    pub winout: u16,
    pub mosaic: u16,
    pub bldcnt: u16,
    pub bldalpha: u16,
    pub bldy: u16,
    pub palette: Box<[u8; 0x400]>,
    pub vram: Box<[u8; 0x18000]>,
    pub oam: Box<[u8; 0x400]>,
    pub frame: Framebuffer,

    /// When the line began, and how many of its cycles are drawn.
    line_start: u64,
    done: u32,
    /// `DISPCNT` as it was at cycle 40 of the last three lines, oldest
    /// first. A layer shows once it's on both there and now.
    latch: [u16; 3],
    text: [Text; 4],
    rotated: [Rotated; 2],
    /// What video memory last gave a background: what it gets again from
    /// where there's none.
    bg_latch: u16,
    bg_mosaic_y: u8,
    obj_mosaic_y: u8,
    /// Each background's dots for this line: a place in the palette, or a
    /// color with `DIRECT`; 0 is no dot.
    bg_dots: Box<[[u16; WIDTH]; 4]>,
    sprites: Sprites,
    /// The sprites' dots for this line, and for the next as it's drawn.
    obj_dots: Box<[ObjDot; WIDTH]>,
    obj_next: Box<[ObjDot; WIDTH]>,
    obj_held: ObjDot,
    /// Inside each window: across, down, and both for each dot.
    win_h: [bool; 2],
    win_v: [bool; 2],
    win_dots: Box<[[bool; WIDTH]; 2]>,
    merge: Merge,
    /// When each kind of video memory was last read.
    read_at: [u64; 4],
    /// The backgrounds that are on, front to back, and what that was
    /// worked out from. Not in a saved state: it's worked out again.
    order: [u8; 4],
    order_len: usize,
    order_key: u32,
    /// A background read from where there's no memory, and got what was
    /// read last: whose read that was depends on their turns.
    read_nothing: bool,
}

/// No read yet.
const NEVER: u64 = u64::MAX - 1;

fn sign28(v: u32) -> i32 {
    ((v << 4) as i32) >> 4
}

/// 15-bit color to the frame's 8 bits a channel.
fn rgba(c: u16) -> [u8; 4] {
    let wide = |v: u16| ((v & 31) << 3 | (v & 31) >> 2) as u8;
    [wide(c), wide(c >> 5), wide(c >> 10), 255]
}

/// Red, green and blue, green with the sixth bit the handheld mixes in.
fn split(c: u16) -> [u32; 3] {
    [(c & 31) as u32, ((c >> 5 & 31) as u32) << 1, (c >> 10 & 31) as u32]
}

fn join(c: [u32; 3]) -> u16 {
    (c[0] | (c[1] >> 1) << 5 | c[2] << 10) as u16
}

const TOP: [u32; 3] = [31, 63, 31];

fn blend(a: u16, b: u16, eva: u32, evb: u32) -> u16 {
    let (a, b) = (split(a), split(b));
    join(std::array::from_fn(|i| ((a[i] * eva + b[i] * evb + 8) >> 4).min(TOP[i])))
}

fn brighten(a: u16, evy: u32) -> u16 {
    let a = split(a);
    join(std::array::from_fn(|i| a[i] + (((TOP[i] - a[i]) * evy + 8) >> 4)))
}

fn darken(a: u16, evy: u32) -> u16 {
    let a = split(a);
    join(std::array::from_fn(|i| a[i] - ((a[i] * evy + 7) >> 4)))
}

impl Default for Ppu {
    fn default() -> Self {
        Self::new()
    }
}

impl Ppu {
    pub fn new() -> Self {
        let mut ppu = Self {
            dispcnt: 0x0080,
            greenswap: 0,
            dispstat: 0,
            vcount: 0,
            bgcnt: [0; 4],
            bghofs: [0; 4],
            bgvofs: [0; 4],
            affine: [[0x100, 0, 0, 0x100]; 2],
            reference: [[0; 2]; 2],
            current: [[0; 2]; 2],
            written: [[false; 2]; 2],
            winh: [0; 2],
            winv: [0; 2],
            winin: 0,
            winout: 0,
            mosaic: 0,
            bldcnt: 0,
            bldalpha: 0,
            bldy: 0,
            palette: Box::new([0; 0x400]),
            vram: Box::new([0; 0x18000]),
            oam: Box::new([0; 0x400]),
            frame: Framebuffer::new(WIDTH as u32, HEIGHT as u32),
            line_start: 0,
            done: 0,
            latch: [0x0080; 3],
            text: [Text::default(); 4],
            rotated: [Rotated::default(); 2],
            bg_latch: 0,
            bg_mosaic_y: 0,
            obj_mosaic_y: 0,
            bg_dots: Box::new([[0; WIDTH]; 4]),
            sprites: Sprites {
                running: false,
                cycle: 0,
                limit: LINE,
                line: 0,
                mosaic_y: 0,
                index: 0,
                step: 0,
                wait: 0,
                delay: false,
                drawing: false,
                now: Drawing::default(),
                next: Drawing::default(),
            },
            obj_dots: Box::new([NO_DOT; WIDTH]),
            obj_next: Box::new([NO_DOT; WIDTH]),
            obj_held: NO_DOT,
            win_h: [false; 2],
            win_v: [false; 2],
            win_dots: Box::new([[false; WIDTH]; 2]),
            merge: Merge::default(),
            read_at: [NEVER; 4],
            order: [0; 4],
            order_len: 0,
            order_key: 0,
            read_nothing: false,
        };
        ppu.frame.pixels.fill(255);
        ppu.begin_line(0, 0);
        ppu
    }

    /// A reference point was written. It's taken up when a line begins.
    pub fn set_reference(&mut self, bg: usize, axis: usize, value: u32) {
        self.reference[bg][axis] = value & 0x0FFF_FFFF;
        self.written[bg][axis] = true;
    }

    /// The picture read this memory in the cycle that just ended at `now`:
    /// the CPU has to wait one more.
    pub fn busy(&self, memory: Memory, now: u64) -> bool {
        self.read_at[memory as usize].wrapping_add(1) == now
    }

    /// Draw up to the cycle that starts at `now`.
    pub fn sync(&mut self, now: u64) {
        let to = (now.saturating_sub(self.line_start)).min(LINE as u64) as u32;
        if self.done >= to {
            return;
        }
        // Cycle 40 has business of its own, so a stretch stops there.
        if self.done < SPRITES_AT && to > SPRITES_AT {
            self.stretch(self.done, SPRITES_AT);
            self.done = SPRITES_AT;
        }
        if self.done == SPRITES_AT {
            self.line_at_40(self.vcount);
        }
        self.stretch(self.done, to);
        self.done = to;
    }

    /// A line begins at `at`, the last one finished first.
    pub fn begin_line(&mut self, at: u64, line: u16) {
        self.sync(at);
        self.line_start = at;
        self.done = 0;
        self.vcount = line;
        for i in 0..2 {
            // Each edge is met once: a window with its top below its
            // bottom runs on down the frame and round.
            if line == self.winv[i] >> 8 {
                self.win_v[i] = true;
            }
            if line == self.winv[i] & 0xFF {
                self.win_v[i] = false;
            }
        }
        if (line as usize) < HEIGHT {
            for bg in 0..2 {
                for axis in 0..2 {
                    if line == 0 || self.written[bg][axis] {
                        self.current[bg][axis] = sign28(self.reference[bg][axis]);
                        self.written[bg][axis] = false;
                    }
                }
                self.rotated[bg] = Rotated { x: self.current[bg][0], y: self.current[bg][1], outside: false, addr: 0 };
            }
            self.text = [Text::default(); 4];
            self.bg_dots.fill([0; WIDTH]);
            self.merge.mosaic_x = [0; 2];
        }
    }

    /// Cycles `from` to `to` of the line, each part in turn. A part only
    /// needs what the others did on earlier cycles, so the order within a
    /// stretch doesn't show.
    fn stretch(&mut self, from: u32, to: u32) {
        let start = self.line_start;
        let visible = (self.vcount as usize) < HEIGHT;
        if visible {
            self.backgrounds(from, to);
        }
        if self.sprites.running {
            let s = &mut self.sprites;
            // With sprites off, or all of them seen, only the time passes.
            if self.dispcnt & 0x1000 == 0 {
                s.cycle = (s.cycle + (to - from)).min(s.limit);
            } else {
                self.sprite_turns(from, to - from);
            }
        }
        let dots = from.div_ceil(4) as u16..to.min(1024).div_ceil(4) as u16;
        if self.dispcnt & 0x6000 != 0 {
            self.windows(dots);
        } else {
            // With both windows off nobody looks at their dots: only
            // which side of its edges each ends up on matters.
            for i in 0..2 {
                let (left, right) = (self.winh[i] >> 8, self.winh[i] & 0xFF);
                match (dots.contains(&left), dots.contains(&right)) {
                    (true, true) => self.win_h[i] = left > right,
                    (true, false) => self.win_h[i] = true,
                    (false, true) => self.win_h[i] = false,
                    (false, false) => {}
                }
            }
        }
        if visible {
            let first = from.max(46).next_multiple_of(2);
            if first < to.min(1006) && !self.blanked() {
                self.order_layers();
            }
            let mut first = first;
            let to = to.min(1006);
            // All but the last whole dot at once: that one leaves behind
            // what the next stretch goes on from.
            let whole = (first - 46).div_ceil(4) as usize..(to.saturating_sub(45) / 4) as usize;
            if whole.len() > 2 && self.dots_are_plain() {
                if first & 2 == 0 {
                    // The second half of the dot before.
                    self.color(whole.start - 1, start + first as u64);
                }
                self.dots(whole.start..whole.end - 1);
                first = 46 + 4 * (whole.end as u32 - 1);
            }
            for c in (first..to).step_by(2) {
                let x = ((c - 46) >> 2) as usize;
                if (c - 46) & 2 == 0 {
                    self.pick(x, start + c as u64);
                } else {
                    self.color(x, start + c as u64);
                }
            }
        }
    }

    /// Cycle 40: `DISPCNT` is noted, the sprites drawn for this line take
    /// their place, and the search starts for the next.
    fn line_at_40(&mut self, line: u16) {
        if line <= 160 || line >= 225 {
            self.latch = [self.latch[1], self.latch[2], self.dispcnt];
        }
        if line == 227 || (line as usize) < HEIGHT {
            std::mem::swap(&mut self.obj_dots, &mut self.obj_next);
        }
        self.sprites.running = line == 227 || (line as usize) < HEIGHT - 1;
        if !self.sprites.running {
            return;
        }
        let target = (line + 1) % 228;
        if target == 0 {
            self.obj_mosaic_y = 0;
        }
        let s = &mut self.sprites;
        s.cycle = 0;
        // With the bit that frees the blank for the game, sprites stop
        // when the dots do.
        s.limit = if self.dispcnt & 0x20 != 0 { 964 } else { LINE };
        s.line = target;
        s.mosaic_y = self.obj_mosaic_y;
        (s.index, s.step, s.wait, s.delay, s.drawing) = (0, 0, 0, false, false);
        let size = (self.mosaic >> 12) as u8;
        self.obj_mosaic_y = if self.obj_mosaic_y >= size { 0 } else { self.obj_mosaic_y + 1 };
        self.obj_next.fill(NO_DOT);
    }

    /// Layers that are on now and were when `DISPCNT` was noted.
    fn shown(&self) -> u16 {
        self.latch[0] & self.dispcnt
    }

    fn blanked(&self) -> bool {
        (self.latch[0] | self.dispcnt) & 0x80 != 0
    }

    // ---- Backgrounds ----

    fn backgrounds(&mut self, from: u32, to: u32) {
        let shown = self.shown();
        let mode = self.dispcnt & 7;
        let on = |bg: usize| shown & 0x100 << bg != 0;
        if (shown & 0xF00 != 0) && mode < 6 {
            // Whose turn each cycle is, by the mode: a tiled background's
            // number, a rotated one's plus 4, the bitmap, or nobody's.
            const NONE: u8 = 0xFF;
            const BITMAP: u8 = 8;
            let mut turns = [NONE; 4];
            for (turn, whose) in turns.iter_mut().enumerate() {
                *whose = match mode {
                    0 if on(turn) => turn as u8,
                    1 if turn < 2 && on(turn) => turn as u8,
                    1 if turn >= 2 && on(2) => 4,
                    2 if on(3 - turn / 2) => 4 + (1 - turn / 2) as u8,
                    3..=5 if turn == 3 && on(2) => BITMAP,
                    _ => NONE,
                };
            }
            if !self.blanked() && self.backgrounds_apart(turns, mode, from, to) {
                if to == LINE {
                    self.line_ends(shown);
                }
                return;
            }
            for c in from..to {
                // Their cycles are counted from one.
                let cycle = c + 1;
                let t = self.line_start + c as u64;
                match turns[(cycle & 3) as usize] {
                    bg @ 0..4 => self.text(bg as usize, cycle, t),
                    bg @ 4..6 => self.rotated(bg as usize - 4, cycle, t),
                    BITMAP => self.bitmap(mode, cycle, t),
                    _ => {}
                }
            }
        }
        if to == LINE {
            self.line_ends(shown);
        }
    }

    /// The same, one background after another, which is quicker. False,
    /// with nothing done, if one of them got what another read.
    fn backgrounds_apart(&mut self, turns: [u8; 4], mode: u16, from: u32, to: u32) -> bool {
        const READ: usize = Memory::Backgrounds as usize;
        let (text, latch, read_at) = (self.text, self.bg_latch, self.read_at[READ]);
        // The last read of them all, and what it got.
        let mut last = None;
        let mut noted = |ppu: &mut Self| {
            let read = std::mem::replace(&mut ppu.read_at[READ], NEVER);
            if read != NEVER && last.is_none_or(|(t, _)| t < read) {
                last = Some((read, ppu.bg_latch));
            }
        };
        self.read_at[READ] = NEVER;
        self.read_nothing = false;
        for (bg, whose) in turns.into_iter().enumerate() {
            if whose == bg as u8 {
                self.text_turns(bg, from, to);
                if self.read_nothing {
                    (self.text, self.bg_latch, self.read_at[READ]) = (text, latch, read_at);
                    return false;
                }
                noted(self);
            }
        }
        for (turn, whose) in turns.into_iter().enumerate() {
            match whose {
                // A rotated background has two turns in a row, and what's
                // done on the second needs the first.
                4..6 if turn & 1 == 0 => {
                    self.rotated_turns(whose as usize - 4, turn as u32, from, to);
                    noted(self);
                }
                8 => {
                    for cycle in ((from + 1) | 3..=to).step_by(4) {
                        self.bitmap(mode, cycle, self.line_start + cycle as u64 - 1);
                    }
                    noted(self);
                }
                _ => {}
            }
        }
        (self.read_at[READ], self.bg_latch) = last.unwrap_or((read_at, latch));
        true
    }

    /// A tiled background's turns on cycles `from` to `to`, a whole tile at
    /// a time where one starts and ends among them.
    fn text_turns(&mut self, bg: usize, from: u32, to: u32) {
        let cnt = self.bgcnt[bg];
        let wide = cnt & 0x80 != 0;
        let fetches = if wide { 4 } else { 2 };
        let fine = (self.bghofs[bg] & 7) as u32;
        let line = self.text_line(bg);
        // Its turns are cycles 4k + bg.
        let mut k = (from + 1).saturating_sub(bg as u32).div_ceil(4);
        let end = (to + 4).saturating_sub(bg as u32) / 4;
        while k < end && !self.read_nothing {
            let s = self.text[bg];
            let entry_cycle = 4 * (k + 7) + bg as u32;
            let row = if s.flip { s.addr.wrapping_sub(fetches * 2 - 2) } else { s.addr };
            if (k + fine) & 7 != 1
                || k + 8 > end
                || (s.fetches as u32, s.remaining) != (fetches, 0)
                || entry_cycle >= 1004
                || row > 0xFFF8
            {
                let cycle = 4 * k + bg as u32;
                self.text(bg, cycle, self.line_start + cycle as u64 - 1);
                k += 1;
                continue;
            }
            let data: [u8; 8] = *self.vram[row as usize & !1..].first_chunk().unwrap();
            let dots: [u16; 8] = if wide {
                let data = u64::from_le_bytes(data);
                let data = if s.flip { data.swap_bytes() } else { data };
                data.to_le_bytes().map(u16::from)
            } else {
                let data = u64::from_le_bytes(data) as u32;
                let data = if s.flip { (data & 0x0F0F_0F0F) << 4 | data >> 4 & 0x0F0F_0F0F } else { data };
                let data = if s.flip { data.swap_bytes() } else { data };
                let palette = (s.palette as u16) << 4;
                std::array::from_fn(|i| match (data >> (4 * i)) as u16 & 15 {
                    0 => 0,
                    dot => dot | palette,
                })
            };
            // The tile's first dot goes to `k - 9`, which can be off either
            // side of the picture.
            let out = &mut self.bg_dots[bg];
            if let Some(out) = k.checked_sub(9).and_then(|x| out.get_mut(x as usize..x as usize + 8)) {
                out.copy_from_slice(&dots);
            } else {
                for (x, dot) in (k as usize..).zip(dots) {
                    if let Some(out) = x.checked_sub(9).and_then(|x| out.get_mut(x)) {
                        *out = dot;
                    }
                }
            }
            let map = self.text_map(bg, k + 7 + fine, line);
            let entry = self.bg_read(map, self.line_start + entry_cycle as u64 - 1);
            self.text[bg] = self.text_tile(cnt, entry, line, 0);
            k += 8;
        }
    }

    /// The line of its map a tiled background shows.
    fn text_line(&self, bg: usize) -> u32 {
        let line = self.vcount as u32 + self.bgvofs[bg] as u32;
        if self.bgcnt[bg] & 0x40 != 0 { line.wrapping_sub(self.bg_mosaic_y as u32) } else { line }
    }

    /// Where the map has the tile that starts after `step` dots.
    fn text_map(&self, bg: usize, step: u32, line: u32) -> u32 {
        let cnt = self.bgcnt[bg] as u32;
        let grid_x = (self.bghofs[bg] as u32 >> 3) + (step >> 3) - 1;
        let grid_y = line >> 3;
        let (across, down) = (grid_x >> 5 & 1, grid_y >> 5 & 1);
        let screen = match cnt >> 14 {
            0 => 0,
            1 => across,
            2 => down,
            _ => across + 2 * down,
        };
        ((cnt >> 8 & 31) + screen) * 0x800 + (grid_y & 31) * 64 + (grid_x & 31) * 2
    }

    /// A tile about to be read, from its entry in the map.
    fn text_tile(&self, cnt: u16, entry: u16, line: u32, data: u16) -> Text {
        let wide = cnt & 0x80 != 0;
        let flip = entry & 0x400 != 0;
        let row = if entry & 0x800 != 0 { 7 - (line & 7) } else { line & 7 };
        let tiles = (cnt as u32 >> 2 & 3) * 0x4000;
        let tile = entry as u32 & 0x3FF;
        let addr = if wide {
            tiles + tile * 64 + row * 8 + if flip { 6 } else { 0 }
        } else {
            tiles + tile * 32 + row * 4 + if flip { 2 } else { 0 }
        };
        Text { fetches: if wide { 4 } else { 2 }, addr, data, remaining: 0, palette: (entry >> 12) as u8, flip }
    }

    /// The last cycle of a line: the mosaic's count of lines moves on, and
    /// the rotated backgrounds' reference points step down a line.
    fn line_ends(&mut self, shown: u16) {
        let size = (self.mosaic >> 4 & 15) as u8;
        self.bg_mosaic_y = if self.vcount >= 159 || self.bg_mosaic_y >= size { 0 } else { self.bg_mosaic_y + 1 };
        let mode = self.dispcnt & 7;
        for bg in 0..2 {
            let rotates = if bg == 0 { (1..=5).contains(&mode) } else { mode == 2 };
            if !rotates || shown & 0x400 << bg == 0 {
                continue;
            }
            // In a mosaic it steps a block at a time.
            let lines = match (self.bgcnt[2 + bg] & 0x40 != 0, self.bg_mosaic_y) {
                (false, _) => 1,
                (true, 0) => size as i32 + 1,
                (true, _) => 0,
            };
            self.current[bg][0] += self.affine[bg][1] as i32 * lines;
            self.current[bg][1] += self.affine[bg][3] as i32 * lines;
        }
    }

    /// A read of the backgrounds' video memory. Past its end, or with the
    /// screen blanked, nothing is read.
    fn bg_read(&mut self, addr: u32, t: u64) -> u16 {
        if self.blanked() {
            return 0;
        }
        let end = if self.dispcnt & 7 >= 3 { 0x1_4000 } else { 0x1_0000 };
        let at = (addr & 0x1_FFFE) as usize;
        if at < end {
            self.bg_latch = u16::from_le_bytes([self.vram[at], self.vram[at + 1]]);
            self.read_at[Memory::Backgrounds as usize] = t;
        } else {
            self.read_nothing = true;
        }
        self.bg_latch
    }

    fn bg_read8(&mut self, addr: u32, t: u64) -> u8 {
        (self.bg_read(addr, t) >> ((addr & 1) * 8)) as u8
    }

    /// A tiled background's turn: the next dot, and every eighth turn the
    /// next tile's map entry.
    fn text(&mut self, bg: usize, cycle: u32, t: u64) {
        let cnt = self.bgcnt[bg];
        let wide = cnt & 0x80 != 0;
        let k = cycle >> 2;
        let mut s = self.text[bg];
        if s.fetches > 0 && s.remaining == 0 {
            let mut data = self.bg_read(s.addr, t);
            if s.flip {
                data = data.swap_bytes();
                if !wide {
                    data = (data & 0x0F0F) << 4 | (data & 0xF0F0) >> 4;
                }
                s.addr = s.addr.wrapping_sub(2);
            } else {
                s.addr += 2;
            }
            s.data = data;
            s.remaining = 4;
            s.fetches -= 1;
        }
        let dot = if wide {
            let dot = s.data & 0xFF;
            s.data >>= 8;
            s.remaining = s.remaining.saturating_sub(2);
            dot
        } else {
            let dot = s.data & 15;
            s.data >>= 4;
            s.remaining = s.remaining.saturating_sub(1);
            if dot != 0 { dot | (s.palette as u16) << 4 } else { 0 }
        };
        if let Some(x) = k.checked_sub(9).filter(|&x| (x as usize) < WIDTH) {
            self.bg_dots[bg][x as usize] = dot;
        }
        let step = k + (self.bghofs[bg] & 7) as u32;
        if step & 7 == 0 && step >= 8 && cycle < 1007 {
            let line = self.text_line(bg);
            let entry = self.bg_read(self.text_map(bg, step, line), t);
            // Too late in the line, the entry is read and nothing drawn
            // from it.
            if cycle < 1004 {
                s = self.text_tile(cnt, entry, line, s.data);
            }
        }
        self.text[bg] = s;
    }

    /// A rotated background's turn: on even cycles where the dot is in the
    /// map, on odd ones the dot.
    fn rotated(&mut self, id: usize, cycle: u32, t: u64) {
        if !(32..1007).contains(&cycle) {
            return;
        }
        let cnt = self.bgcnt[2 + id];
        let mut s = self.rotated[id];
        if cycle & 1 == 0 {
            let (mut x, mut y) = (s.x >> 8, s.y >> 8);
            s.x += self.affine[id][0] as i32;
            s.y += self.affine[id][2] as i32;
            let size = cnt as u32 >> 14;
            let dots = 128 << size;
            if cnt & 0x2000 != 0 {
                x &= dots - 1;
                y &= dots - 1;
                s.outside = false;
            } else {
                s.outside = (x | y) & -dots != 0;
            }
            // Outside a map that doesn't repeat, the read still happens,
            // wherever the numbers come round to.
            let (x, y) = (x as u32, y as u32);
            let map = ((cnt as u32 >> 8 & 31) * 0x800).wrapping_add((y >> 3) << (4 + size)).wrapping_add(x >> 3);
            let entry = self.bg_read8(map & 0xFFFF, t) as u32;
            s.addr = (cnt as u32 >> 2 & 3) * 0x4000 + entry * 64 + (y & 7) * 8 + (x & 7);
        } else {
            let dot = if s.outside { 0 } else { self.bg_read8(s.addr, t) };
            let x = ((cycle - 32) >> 2) as usize;
            if x < WIDTH {
                self.bg_dots[2 + id][x] = dot as u16;
            }
        }
        self.rotated[id] = s;
    }

    /// A rotated background's turns on cycles `from` to `to`, two in a row
    /// of every four, from `turn`.
    fn rotated_turns(&mut self, id: usize, turn: u32, from: u32, to: u32) {
        let cnt = self.bgcnt[2 + id] as u32;
        let size = cnt >> 14;
        let dots = 128i32 << size;
        let repeats = cnt & 0x2000 != 0;
        let map = (cnt >> 8 & 31) * 0x800;
        let tiles = (cnt >> 2 & 3) * 0x4000;
        let [pa, _, pc, _] = self.affine[id].map(i32::from);
        let mut cycle = from + 1;
        while cycle <= to {
            if cycle & 2 != turn {
                cycle += 1;
                continue;
            }
            // One of the two on its own, or off the picture.
            if cycle & 1 != 0 || cycle == to || !(32..32 + 4 * WIDTH as u32).contains(&cycle) {
                self.rotated(id, cycle, self.line_start + cycle as u64 - 1);
                cycle += 1;
                continue;
            }
            let first = ((cycle - 32) / 4) as usize;
            let count = (((to - 1 - cycle) / 4 + 1) as usize).min(WIDTH - first);
            let mut s = self.rotated[id];
            let read = |addr: u32| u16::from_le_bytes([self.vram[(addr & 0xFFFE) as usize], self.vram[(addr & 0xFFFE) as usize + 1]]);
            for out in &mut self.bg_dots[2 + id][first..first + count] {
                let (mut x, mut y) = (s.x >> 8, s.y >> 8);
                s.x += pa;
                s.y += pc;
                s.outside = !repeats && (x | y) & -dots != 0;
                if repeats {
                    x &= dots - 1;
                    y &= dots - 1;
                }
                let (x, y) = (x as u32, y as u32);
                let at = map.wrapping_add((y >> 3) << (4 + size)).wrapping_add(x >> 3) & 0xFFFF;
                s.addr = tiles + self.vram[at as usize] as u32 * 64 + (y & 7) * 8 + (x & 7);
                *out = if s.outside { 0 } else { self.vram[(s.addr & 0xFFFF) as usize] as u16 };
                self.bg_latch = read(if s.outside { at } else { s.addr });
            }
            self.rotated[id] = s;
            cycle += 4 * count as u32;
            self.read_at[Memory::Backgrounds as usize] = self.line_start + cycle as u64 - if s.outside { 5 } else { 4 };
        }
    }

    /// The bitmap modes: a dot every four cycles, through background 2's
    /// rotation.
    fn bitmap(&mut self, mode: u16, cycle: u32, t: u64) {
        if !(32..1007).contains(&cycle) {
            return;
        }
        let mut s = self.rotated[0];
        let (x, y) = (s.x >> 8, s.y >> 8);
        s.x += self.affine[0][0] as i32;
        s.y += self.affine[0][2] as i32;
        self.rotated[0] = s;
        let page: u32 = if self.dispcnt & 0x10 != 0 { 0xA000 } else { 0 };
        let (width, height) = if mode == 5 { (160, 128) } else { (240, 160) };
        let inside = (0..width).contains(&x) && (0..height).contains(&y);
        let at = (y.wrapping_mul(width).wrapping_add(x)) as u32;
        let dot = match mode {
            3 => DIRECT | self.bg_read(at.wrapping_mul(2), t),
            4 => self.bg_read8(page.wrapping_add(at), t) as u16,
            _ => DIRECT | self.bg_read(page.wrapping_add(at.wrapping_mul(2)), t),
        };
        let out = ((cycle - 32) >> 2) as usize;
        if out < WIDTH {
            self.bg_dots[2][out] = if inside { dot } else { 0 };
        }
    }

    // ---- Sprites ----

    fn oam16(&mut self, at: usize, t: u64) -> u16 {
        self.read_at[Memory::Oam as usize] = t;
        u16::from_le_bytes([self.oam[at & 0x3FF], self.oam[(at + 1) & 0x3FF]])
    }

    /// The next line's sprites over `cycles` cycles from cycle `from` of
    /// this one: a turn every other cycle, to draw and to search.
    fn sprite_turns(&mut self, from: u32, cycles: u32) {
        let s = &mut self.sprites;
        let cycles = cycles.min(s.limit.saturating_sub(s.cycle));
        // Its turns are its odd cycles, counted from one.
        let first = s.cycle & 1;
        s.cycle += cycles;
        let mut turns = cycles.saturating_sub(first).div_ceil(2);
        let mut t = self.line_start + (from + first) as u64;
        while turns > 0 {
            let s = &mut self.sprites;
            let searching = s.index < 128;
            if !searching && !s.drawing {
                break;
            }
            // While the search waits, or is over, there's only drawing.
            let quiet = if !searching {
                turns
            } else if s.delay {
                0
            } else {
                turns.min(s.wait.max(0) as u32)
            };
            let taken = if quiet == 0 {
                if searching && !s.drawing && s.step == 0 && s.wait == 0 && self.pass_over(&mut turns, &mut t) {
                    continue;
                }
                self.draw_sprite(t);
                self.search(t);
                1
            } else {
                let taken = if s.drawing { self.draw_sprite_turns(quiet, t) } else { quiet };
                if searching {
                    self.sprites.wait -= taken as i32;
                }
                taken
            };
            turns -= taken;
            t += 2 * taken as u64;
        }
    }

    /// The search goes past the sprites that aren't on the line, one a
    /// turn. False if the first one is.
    fn pass_over(&mut self, turns: &mut u32, t: &mut u64) -> bool {
        let s = &mut self.sprites;
        let mut passed = 0;
        for sprite in self.oam.as_chunks::<8>().0[s.index as usize..].iter().take(*turns as usize) {
            let [y, shape, _, size] = [sprite[0], sprite[1], sprite[2], sprite[3]];
            let (rotated, double) = (shape & 1 != 0, shape & 2 != 0);
            let height = OBJ_SIZES[(shape >> 6) as usize][(size >> 6) as usize].1 << (rotated && double) as i32;
            let y = if y as usize >= HEIGHT { y as i32 - 256 } else { y as i32 };
            let there = (rotated || !double) && shape >> 2 & 3 != 3 && (0..height).contains(&(s.line as i32 - y));
            if there {
                break;
            }
            passed += 1;
        }
        if passed == 0 {
            return false;
        }
        s.index += passed as u8;
        s.delay = false;
        *turns -= passed;
        *t += 2 * passed as u64;
        self.read_at[Memory::Oam as usize] = *t - 2;
        true
    }

    /// Up to `turns` turns of the sprite being drawn, with no search beside
    /// it. Returns how many it took.
    fn draw_sprite_turns(&mut self, turns: u32, t: u64) -> u32 {
        let mut d = self.sprites.now;
        if d.rotated || d.left <= 0 || self.dispcnt & 7 >= 3 {
            for n in 0..turns {
                self.draw_sprite(t + 2 * n as u64);
                if !self.sprites.drawing {
                    return n + 1;
                }
            }
            return turns;
        }
        let taken = turns.min((d.left as u32).div_ceil(2));
        for i in 0..2 * taken as i32 {
            let x = d.tx + i;
            let x = if d.hflip { d.width - 1 - x } else { x };
            let color = self.sprite_dot(&d, x, d.ty, t);
            self.plot(&d, d.x + i, color);
        }
        self.read_at[Memory::Sprites as usize] = t + 2 * (taken as u64 - 1);
        d.tx += 2 * taken as i32;
        d.x += 2 * taken as i32;
        d.left -= 2 * taken as i32;
        self.sprites.drawing = d.left > 0;
        self.sprites.now = d;
        taken
    }

    fn search(&mut self, t: u64) {
        let s = &mut self.sprites;
        if s.index >= 128 {
            return;
        }
        // While a sprite draws the search waits, after one more read.
        let free = std::mem::take(&mut s.delay);
        if s.wait > 0 && !free {
            s.wait -= 1;
            return;
        }
        let base = s.index as usize * 8;
        match s.step {
            0 => {
                let attr0 = self.oam16(base, t);
                let attr1 = self.oam16(base + 2, t);
                let s = &mut self.sprites;
                let rotated = attr0 & 0x100 != 0;
                let double = attr0 & 0x200 != 0;
                let mode = (attr0 >> 10 & 3) as u8;
                let (width, height) = OBJ_SIZES[(attr0 >> 14) as usize][(attr1 >> 14) as usize];
                let (span_x, span_y) = if rotated && double { (width * 2, height * 2) } else { (width, height) };
                let mut y = (attr0 & 0xFF) as i32;
                if y >= HEIGHT as i32 {
                    y -= 256;
                }
                let mut local_y = s.line as i32 - y;
                if (!rotated && double) || mode == 3 || !(0..span_y).contains(&local_y) {
                    s.index += 1;
                    return;
                }
                let mosaic = attr0 & 0x1000 != 0 && mode != 2;
                if mosaic {
                    local_y = (local_y - s.mosaic_y as i32).max(0);
                }
                let mut x = (attr1 & 0x1FF) as i32;
                if x >= 256 {
                    x -= 512;
                }
                let mut d = Drawing {
                    rotated,
                    idle: rotated,
                    width,
                    height,
                    hflip: attr1 & 0x1000 != 0,
                    wide: attr0 & 0x2000 != 0,
                    mode,
                    mosaic,
                    group: (attr1 >> 9 & 31) as u32,
                    ..Drawing::default()
                };
                if rotated {
                    let skip = (-x).max(0);
                    d.x = x + skip;
                    d.left = span_x - skip;
                    d.wait = span_x - 1 - skip;
                    d.x0 = -(span_x / 2) + skip;
                    d.y0 = local_y - span_y / 2;
                } else {
                    // Off the left edge it skips in pairs, as it draws.
                    let skip = (-x).max(0) & !1;
                    d.x = x + skip;
                    d.left = width - skip;
                    d.wait = width / 2 - 2 - skip / 2;
                    d.tx = skip;
                    d.ty = if attr1 & 0x2000 != 0 { height - 1 - local_y } else { local_y };
                }
                d.wait = d.wait.max(0);
                s.next = d;
                s.step = 1;
            }
            1 => {
                let attr2 = self.oam16(base + 4, t);
                let s = &mut self.sprites;
                s.next.tile = (attr2 & 0x3FF) as u32;
                s.next.priority = (attr2 >> 10 & 3) as u8;
                s.next.palette = (attr2 >> 12) as u8;
                if s.next.rotated {
                    s.step = 2;
                } else {
                    self.submit();
                }
            }
            step => {
                let n = step as usize - 2;
                let at = self.sprites.next.group as usize * 32 + 6 + n * 8;
                let value = self.oam16(at, t) as i16;
                let s = &mut self.sprites;
                s.next.matrix[n] = value;
                if n < 3 {
                    s.step += 1;
                } else {
                    let d = &mut s.next;
                    let [pa, pb, pc, pd] = d.matrix.map(i32::from);
                    d.tx = pa * d.x0 + pb * d.y0 + (d.width << 7);
                    d.ty = pc * d.x0 + pd * d.y0 + (d.height << 7);
                    self.submit();
                }
            }
        }
    }

    /// The sprite just read starts drawing, and the search moves on.
    fn submit(&mut self) {
        let s = &mut self.sprites;
        s.now = s.next;
        s.drawing = true;
        s.index += 1;
        s.step = 0;
        s.wait = s.now.wait;
        s.delay = true;
    }

    /// A dot of a sprite, from the sprites' video memory.
    fn sprite_dot(&mut self, d: &Drawing, x: i32, y: i32, t: u64) -> u8 {
        let (block_x, block_y) = ((x >> 3) as u32, (y >> 3) as u32);
        let one_row = self.dispcnt & 0x40 != 0;
        let step = if d.wide { 2 } else { 1 };
        let tile = if one_row {
            (d.tile + block_y * (d.width as u32 / 8) * step + block_x * step) & 0x3FF
        } else {
            let base = if d.wide { d.tile & !1 } else { d.tile };
            (d.tile + block_y * 32) & 0x3E0 | (base + block_x * step) & 0x1F
        };
        let (x, y) = (x as u32 & 7, y as u32 & 7);
        // A 256-color sprite on the last tile runs off the end of the
        // sprites' memory and comes round to its start (as mGBA has it).
        let at = 0x1_0000 + ((tile * 32 + if d.wide { y * 8 + x } else { y * 4 + x / 2 }) & 0x7FFF);
        // In the bitmap modes the picture has the first half of the tiles.
        if self.dispcnt & 7 >= 3 && at < 0x1_4000 {
            return 0;
        }
        self.read_at[Memory::Sprites as usize] = t;
        let byte = self.vram[at as usize];
        if d.wide {
            byte
        } else {
            match byte >> ((x & 1) * 4) & 15 {
                0 => 0,
                dot => dot | d.palette << 4,
            }
        }
    }

    fn plot(&mut self, d: &Drawing, x: i32, color: u8) {
        if !(0..WIDTH as i32).contains(&x) {
            return;
        }
        let dot = &mut self.obj_next[x as usize];
        if d.mode == 2 && color != 0 {
            dot.window = true;
            return;
        }
        // An empty dot of a sprite in front still takes the place: the dot
        // behind it keeps its color with this one's priority.
        if d.priority < dot.priority || dot.color == 0 {
            if color != 0 {
                dot.color = color;
                dot.alpha = d.mode == 1;
            }
            dot.mosaic = d.mosaic;
            dot.priority = d.priority;
        }
    }

    fn draw_sprite(&mut self, t: u64) {
        if !self.sprites.drawing {
            return;
        }
        let mut d = self.sprites.now;
        if d.rotated {
            if std::mem::take(&mut d.idle) {
                self.sprites.now = d;
                return;
            }
            let (x, y) = (d.tx >> 8, d.ty >> 8);
            d.tx += d.matrix[0] as i32;
            d.ty += d.matrix[2] as i32;
            let inside = (0..d.width).contains(&x) && (0..d.height).contains(&y);
            let color = if inside { self.sprite_dot(&d, x, y, t) } else { 0 };
            self.plot(&d, d.x, color);
            d.x += 1;
            d.left -= 1;
        } else {
            for i in 0..2 {
                let x = d.tx + i;
                // One all the way off the left edge has skipped past
                // its own width: it takes its turn and has no dots.
                if x >= d.width {
                    continue;
                }
                let x = if d.hflip { d.width - 1 - x } else { x };
                let color = self.sprite_dot(&d, x, d.ty, t);
                self.plot(&d, d.x + i, color);
            }
            d.tx += 2;
            d.x += 2;
            d.left -= 2;
        }
        self.sprites.drawing = d.left > 0;
        self.sprites.now = d;
    }

    // ---- Windows ----

    /// Dots pass: each window's edges are met, left then right.
    fn windows(&mut self, dots: std::ops::Range<u16>) {
        for i in 0..2 {
            let edges = [self.winh[i] >> 8, self.winh[i] & 0xFF];
            let mut x = dots.start;
            while x < dots.end {
                if x == edges[0] {
                    self.win_h[i] = true;
                }
                if x == edges[1] {
                    self.win_h[i] = false;
                }
                let next = edges.into_iter().filter(|&e| e > x).min().unwrap_or(dots.end).min(dots.end);
                let (from, to) = ((x as usize).min(WIDTH), (next as usize).min(WIDTH));
                self.win_dots[i][from..to].fill(self.win_h[i] && self.win_v[i]);
                x = next;
            }
        }
    }

    // ---- Putting a dot together ----

    fn palette_color(&mut self, color: u16, t: u64) -> u16 {
        if color & DIRECT != 0 {
            return color & 0x7FFF;
        }
        self.read_at[Memory::Palette as usize] = t;
        let at = (color as usize & 0x1FF) * 2;
        u16::from_le_bytes([self.palette[at], self.palette[at + 1]]) & 0x7FFF
    }

    /// The backgrounds front to back, for the dots of a stretch: nothing
    /// that decides it changes within one. Worked out again only when it
    /// has changed.
    fn order_layers(&mut self) {
        let mode_has: u16 = match self.dispcnt & 7 {
            0 => 0b1111,
            1 => 0b0111,
            2 => 0b1100,
            3..=5 => 0b0100,
            _ => 0,
        };
        let on = mode_has & (self.shown() >> 8);
        let key = 0x8000_0000 | on as u32 | (0..4).fold(0, |k, bg| k | (self.bgcnt[bg] as u32 & 3) << (4 + bg * 2));
        if key != self.order_key {
            self.order_key = key;
            self.order_len = 0;
            for priority in 0..4 {
                for bg in 0..4 {
                    if on & 1 << bg != 0 && self.bgcnt[bg] & 3 == priority {
                        self.order[self.order_len] = bg as u8;
                        self.order_len += 1;
                    }
                }
            }
        }
    }

    /// Which two layers are in front at dot `x`, and the front one's color.
    fn pick(&mut self, x: usize, t: u64) {
        let mut m = self.merge;
        m.blank = self.blanked();
        if m.blank {
            m.color = 0x7FFF;
            self.merge = m;
            return;
        }
        let shown = self.shown();
        let sprites_on = shown & 0x1000 != 0;
        let here = self.obj_dots[x];
        let (win0, win1) = (self.dispcnt & 0x2000 != 0, self.dispcnt & 0x4000 != 0);
        let obj_win = self.dispcnt & 0x8000 != 0 && sprites_on;
        let allowed = if !(win0 || win1 || obj_win) {
            0x3F
        } else if win0 && self.win_dots[0][x] {
            self.winin & 0x3F
        } else if win1 && self.win_dots[1][x] {
            self.winin >> 8
        } else if obj_win && here.window {
            self.winout >> 8
        } else {
            self.winout & 0x3F
        };
        m.effects = allowed & 0x20 != 0;
        let mut layers = [BACKDROP; 2];
        let mut colors = [0u16; 2];
        let mut priorities = [4u8; 2];
        let mut found = 0;
        for &bg in &self.order[..self.order_len] {
            let cnt = self.bgcnt[bg as usize];
            if allowed & 1 << bg == 0 {
                continue;
            }
            let from = if cnt & 0x40 != 0 { x - (m.mosaic_x[0] as usize).min(x) } else { x };
            let dot = self.bg_dots[bg as usize][from];
            if dot != 0 {
                (layers[found], colors[found], priorities[found]) = (bg, dot, (cnt & 3) as u8);
                found += 1;
                if found == 2 {
                    break;
                }
            }
        }
        // In a mosaic a sprite's dot is held across the block.
        let now = if sprites_on { here } else { NO_DOT };
        let held = self.obj_held;
        if !now.mosaic || !held.mosaic || now.priority < held.priority || m.mosaic_x[1] == 0 {
            self.obj_held = now;
        }
        let obj = self.obj_held;
        m.force = false;
        if obj.color != 0 && sprites_on && allowed & 0x10 != 0 {
            let color = 0x100 | obj.color as u16;
            if obj.priority <= priorities[0] {
                (layers[1], colors[1]) = (layers[0], colors[0]);
                (layers[0], colors[0]) = (OBJ, color);
                m.force = obj.alpha;
            } else if obj.priority <= priorities[1] {
                (layers[1], colors[1]) = (OBJ, color);
            }
        }
        m.layers = layers;
        m.second = colors[1];
        m.color = self.palette_color(colors[0], t);
        self.merge = m;
    }

    /// Whether dots can be put together one after another by
    /// [`Self::dots`]: nothing is held from one to the next.
    fn dots_are_plain(&self) -> bool {
        !self.blanked() && self.mosaic & 0x0F0F == 0 && self.merge.mosaic_x == [0; 2] && self.greenswap & 1 == 0
    }

    /// Whole dots, as [`Self::pick`] and [`Self::color`] put them together.
    fn dots(&mut self, xs: std::ops::Range<usize>) {
        let shown = self.shown();
        let sprites_on = shown & 0x1000 != 0;
        let (win0, win1) = (self.dispcnt & 0x2000 != 0, self.dispcnt & 0x4000 != 0);
        let obj_win = self.dispcnt & 0x8000 != 0 && sprites_on;
        let windows = win0 || win1 || obj_win;
        let (firsts, seconds) = (self.bldcnt, self.bldcnt >> 8);
        let effect = self.bldcnt >> 6 & 3;
        let (eva, evb) = ((self.bldalpha as u32 & 31).min(16), (self.bldalpha as u32 >> 8 & 31).min(16));
        let evy = (self.bldy as u32 & 31).min(16);
        // The backgrounds front to back, then what's behind them all.
        let order = &self.order[..self.order_len];
        let none = (BACKDROP, 0u16, 4u8);
        let behind = |allowed: u16, x: usize, after: usize| {
            for (n, &bg) in order.iter().enumerate().skip(after) {
                let dot = self.bg_dots[bg as usize][x];
                if dot != 0 && allowed & 1 << bg != 0 {
                    return (n + 1, (bg, dot, (self.bgcnt[bg as usize] & 3) as u8));
                }
            }
            (order.len(), none)
        };
        // When the palette was last read: with a dot's front color, or two
        // cycles later with the one behind.
        let mut read = None;
        let palette = |color: u16, at: u64, read: &mut Option<u64>| {
            if color & DIRECT != 0 {
                return color & !DIRECT;
            }
            *read = Some(at);
            let at = (color as usize & 0x1FF) * 2;
            u16::from_le_bytes([self.palette[at], self.palette[at + 1]]) & 0x7FFF
        };
        let line = &mut self.frame.pixels.as_chunks_mut::<4>().0[self.vcount as usize * WIDTH..][..WIDTH];
        for x in xs {
            let here = if sprites_on { self.obj_dots[x] } else { NO_DOT };
            let allowed = if !windows {
                0x3F
            } else if win0 && self.win_dots[0][x] {
                self.winin & 0x3F
            } else if win1 && self.win_dots[1][x] {
                self.winin >> 8
            } else if obj_win && here.window {
                self.winout >> 8
            } else {
                self.winout & 0x3F
            };
            let obj = (OBJ, 0x100 | here.color as u16, here.priority);
            let obj_there = here.color != 0 && allowed & 0x10 != 0;
            let (after, back) = behind(allowed, x, 0);
            let obj_first = obj_there && obj.2 <= back.2;
            let front = if obj_first { obj } else { back };
            // What's behind that is only looked for when it's needed.
            let second = || {
                if obj_first {
                    return back;
                }
                let next = behind(allowed, x, after).1;
                if obj_there && obj.2 <= next.2 { obj } else { next }
            };
            let t = 46 + 4 * x as u64;
            let mut color = palette(front.1, t, &mut read);
            let first = allowed & 0x20 != 0 && firsts >> front.0 & 1 != 0;
            let forced = obj_first && here.alpha;
            let mut mixed = false;
            if forced || (first && effect == 1) {
                let under = second();
                if seconds >> under.0 & 1 != 0 {
                    color = blend(color, palette(under.1, t + 2, &mut read), eva, evb);
                    mixed = true;
                }
            }
            if first && !mixed {
                match effect {
                    2 => color = brighten(color, evy),
                    3 => color = darken(color, evy),
                    _ => {}
                }
            }
            line[x] = rgba(color);
        }
        if let Some(read) = read {
            self.read_at[Memory::Palette as usize] = self.line_start + read;
        }
    }

    /// Two cycles on: the blend, and the dot goes to the screen.
    fn color(&mut self, x: usize, t: u64) {
        let mut m = self.merge;
        let mut color = m.color;
        if !m.blank {
            let second = self.bldcnt >> 8 >> m.layers[1] & 1 != 0;
            let first = self.bldcnt >> m.layers[0] & 1 != 0;
            let (eva, evb) = ((self.bldalpha as u32 & 31).min(16), (self.bldalpha as u32 >> 8 & 31).min(16));
            let evy = (self.bldy as u32 & 31).min(16);
            if m.force && second {
                let under = self.palette_color(m.second, t);
                color = blend(color, under, eva, evb);
            } else if m.effects && first {
                match self.bldcnt >> 6 & 3 {
                    1 if second => {
                        let under = self.palette_color(m.second, t);
                        color = blend(color, under, eva, evb);
                    }
                    2 => color = brighten(color, evy),
                    3 => color = darken(color, evy),
                    _ => {}
                }
            }
        }
        let at = (self.vcount as usize * WIDTH + x) * 4;
        self.frame.pixels[at..at + 4].copy_from_slice(&rgba(color));
        // Green swap: each pair of dots trades its green.
        if x & 1 == 1 && self.greenswap & 1 != 0 {
            self.frame.pixels.swap(at - 3, at + 1);
        }
        let sizes = [self.mosaic & 15, self.mosaic >> 8 & 15];
        for i in 0..2 {
            m.mosaic_x[i] = if m.mosaic_x[i] as u16 >= sizes[i] { 0 } else { m.mosaic_x[i] + 1 };
        }
        self.merge = m;
    }
}

// ---- Save states ----

/// A dot as states have it: 32 bits, with [`DIRECT`] the top one.
fn widen(dot: u16) -> u32 {
    (dot & !DIRECT) as u32 | ((dot & DIRECT) as u32) << 16
}

fn narrow(dot: u32) -> u16 {
    dot as u16 & !DIRECT | (dot >> 16) as u16 & DIRECT
}

impl ObjDot {
    fn save(&self, w: &mut StateWriter) {
        w.u8(self.color);
        w.u8(self.priority | (self.alpha as u8) << 4 | (self.window as u8) << 5 | (self.mosaic as u8) << 6);
    }

    fn load(r: &mut StateReader) -> Result<Self, StateError> {
        let (color, bits) = (r.u8()?, r.u8()?);
        Ok(Self { color, priority: bits & 7, alpha: bits & 0x10 != 0, window: bits & 0x20 != 0, mosaic: bits & 0x40 != 0 })
    }
}

impl Drawing {
    fn save(&self, w: &mut StateWriter) {
        for v in [self.x, self.left, self.tx, self.ty, self.width, self.height, self.wait, self.x0, self.y0] {
            w.u32(v as u32);
        }
        for v in self.matrix {
            w.u16(v as u16);
        }
        for v in [self.rotated, self.idle, self.hflip, self.wide, self.mosaic] {
            w.bool(v);
        }
        for v in [self.palette, self.priority, self.mode] {
            w.u8(v);
        }
        w.u32(self.tile);
        w.u32(self.group);
    }

    fn load(r: &mut StateReader) -> Result<Self, StateError> {
        let mut d = Self::default();
        for v in [&mut d.x, &mut d.left, &mut d.tx, &mut d.ty, &mut d.width, &mut d.height, &mut d.wait, &mut d.x0, &mut d.y0] {
            *v = r.u32()? as i32;
        }
        for v in &mut d.matrix {
            *v = r.u16()? as i16;
        }
        for v in [&mut d.rotated, &mut d.idle, &mut d.hflip, &mut d.wide, &mut d.mosaic] {
            *v = r.bool()?;
        }
        d.palette = r.u8()? & 15;
        d.priority = r.u8()? & 3;
        d.mode = r.u8()? & 3;
        d.tile = r.u32()? & 0x3FF;
        d.group = r.u32()? & 31;
        d.width = d.width.clamp(0, 64);
        d.height = d.height.clamp(0, 64);
        Ok(d)
    }
}

impl Ppu {
    pub fn save(&self, w: &mut StateWriter) {
        for v in [self.dispcnt, self.greenswap, self.dispstat, self.vcount] {
            w.u16(v);
        }
        for v in self.bgcnt.into_iter().chain(self.bghofs).chain(self.bgvofs) {
            w.u16(v);
        }
        for v in self.affine.as_flattened() {
            w.u16(*v as u16);
        }
        for v in self.reference.as_flattened() {
            w.u32(*v);
        }
        for v in self.current.as_flattened() {
            w.u32(*v as u32);
        }
        for v in self.written.as_flattened() {
            w.bool(*v);
        }
        for v in self.winh.into_iter().chain(self.winv) {
            w.u16(v);
        }
        for v in [self.winin, self.winout, self.mosaic, self.bldcnt, self.bldalpha, self.bldy] {
            w.u16(v);
        }
        w.bytes(&self.palette[..]);
        w.bytes(&self.vram[..]);
        w.bytes(&self.oam[..]);
        w.bytes(&self.frame.pixels);

        w.u64(self.line_start);
        w.u32(self.done);
        for v in self.latch {
            w.u16(v);
        }
        for s in &self.text {
            w.u8(s.fetches);
            w.u32(s.addr);
            w.u16(s.data);
            w.u8(s.remaining);
            w.u8(s.palette);
            w.bool(s.flip);
        }
        for s in &self.rotated {
            w.u32(s.x as u32);
            w.u32(s.y as u32);
            w.bool(s.outside);
            w.u32(s.addr);
        }
        w.u16(self.bg_latch);
        w.u8(self.bg_mosaic_y);
        w.u8(self.obj_mosaic_y);
        for x in 0..WIDTH {
            for dots in &self.bg_dots[..] {
                w.u32(widen(dots[x]));
            }
        }
        let s = &self.sprites;
        for v in [s.running, s.delay, s.drawing] {
            w.bool(v);
        }
        w.u32(s.cycle);
        w.u32(s.limit);
        w.u16(s.line);
        for v in [s.mosaic_y, s.index, s.step] {
            w.u8(v);
        }
        w.u32(s.wait as u32);
        s.now.save(w);
        s.next.save(w);
        for dot in self.obj_dots.iter().chain(self.obj_next.iter()).chain([&self.obj_held]) {
            dot.save(w);
        }
        for v in self.win_h.into_iter().chain(self.win_v).chain((0..WIDTH).flat_map(|x| [self.win_dots[0][x], self.win_dots[1][x]])) {
            w.bool(v);
        }
        let m = &self.merge;
        for v in [m.blank, m.force, m.effects] {
            w.bool(v);
        }
        for v in m.layers.into_iter().chain(m.mosaic_x) {
            w.u8(v);
        }
        w.u32(widen(m.second));
        w.u16(m.color);
        for v in self.read_at {
            w.u64(v);
        }
    }

    pub fn load(&mut self, r: &mut StateReader) -> Result<(), StateError> {
        for v in [&mut self.dispcnt, &mut self.greenswap, &mut self.dispstat, &mut self.vcount] {
            *v = r.u16()?;
        }
        for v in self.bgcnt.iter_mut().chain(&mut self.bghofs).chain(&mut self.bgvofs) {
            *v = r.u16()?;
        }
        for v in self.affine.as_flattened_mut() {
            *v = r.u16()? as i16;
        }
        for v in self.reference.as_flattened_mut() {
            *v = r.u32()?;
        }
        for v in self.current.as_flattened_mut() {
            *v = r.u32()? as i32;
        }
        for v in self.written.as_flattened_mut() {
            *v = r.bool()?;
        }
        for v in self.winh.iter_mut().chain(&mut self.winv) {
            *v = r.u16()?;
        }
        for v in [&mut self.winin, &mut self.winout, &mut self.mosaic, &mut self.bldcnt, &mut self.bldalpha, &mut self.bldy] {
            *v = r.u16()?;
        }
        r.bytes_into(&mut self.palette[..])?;
        r.bytes_into(&mut self.vram[..])?;
        r.bytes_into(&mut self.oam[..])?;
        r.bytes_into(&mut self.frame.pixels)?;

        self.line_start = r.u64()?;
        self.done = r.u32()?.min(LINE);
        // A line never has more than 228 of them.
        self.vcount %= 228;
        for v in &mut self.latch {
            *v = r.u16()?;
        }
        for s in &mut self.text {
            s.fetches = r.u8()?;
            s.addr = r.u32()?;
            s.data = r.u16()?;
            s.remaining = r.u8()?;
            s.palette = r.u8()? & 15;
            s.flip = r.bool()?;
        }
        for s in &mut self.rotated {
            s.x = r.u32()? as i32;
            s.y = r.u32()? as i32;
            s.outside = r.bool()?;
            s.addr = r.u32()?;
        }
        self.bg_latch = r.u16()?;
        self.bg_mosaic_y = r.u8()?;
        self.obj_mosaic_y = r.u8()?;
        for x in 0..WIDTH {
            for dots in &mut self.bg_dots[..] {
                dots[x] = narrow(r.u32()?);
            }
        }
        let s = &mut self.sprites;
        for v in [&mut s.running, &mut s.delay, &mut s.drawing] {
            *v = r.bool()?;
        }
        s.cycle = r.u32()?;
        s.limit = r.u32()?.min(LINE);
        s.line = r.u16()?;
        for v in [&mut s.mosaic_y, &mut s.index, &mut s.step] {
            *v = r.u8()?;
        }
        s.step = s.step.min(5);
        s.wait = r.u32()? as i32;
        s.now = Drawing::load(r)?;
        s.next = Drawing::load(r)?;
        for dot in self.obj_dots.iter_mut().chain(self.obj_next.iter_mut()).chain([&mut self.obj_held]) {
            *dot = ObjDot::load(r)?;
        }
        for v in self.win_h.iter_mut().chain(&mut self.win_v).chain(self.win_dots.as_flattened_mut()) {
            *v = r.bool()?;
        }
        let m = &mut self.merge;
        for v in [&mut m.blank, &mut m.force, &mut m.effects] {
            *v = r.bool()?;
        }
        for v in m.layers.iter_mut().chain(&mut m.mosaic_x) {
            *v = r.u8()?;
        }
        m.layers = m.layers.map(|l| l.min(BACKDROP));
        m.second = narrow(r.u32()?);
        m.color = r.u16()?;
        for v in &mut self.read_at {
            *v = r.u64()?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A screen that's on, a few lines in so `DISPCNT` has taken hold, at
    /// the start of line 10.
    fn started(dispcnt: u16) -> (Ppu, u64) {
        let mut ppu = Ppu::new();
        ppu.dispcnt = dispcnt;
        for line in 1..=10 {
            ppu.begin_line(line as u64 * LINE as u64, line);
        }
        (ppu, 10 * LINE as u64)
    }

    fn dot(ppu: &Ppu, x: usize, y: usize) -> [u8; 3] {
        let at = (y * WIDTH + x) * 4;
        [ppu.frame.pixels[at], ppu.frame.pixels[at + 1], ppu.frame.pixels[at + 2]]
    }

    fn set_sprite(ppu: &mut Ppu, index: usize, x: u16, y: u16, attr0: u16, attr1: u16) {
        let words = [y | attr0, x | attr1, 1, 0];
        for (i, word) in words.into_iter().enumerate() {
            ppu.oam[index * 8 + i * 2..][..2].copy_from_slice(&word.to_le_bytes());
        }
    }

    /// A 256-color sprite on the last tile reads past the end of the
    /// sprites' memory: it comes round to the start, and nothing breaks.
    #[test]
    fn a_sprite_on_the_last_tile_wraps() {
        let (mut ppu, start) = started(0x1040);
        // 8 by 8, 256 colors, tile 1023, on lines 11 to 18.
        let words: [u16; 4] = [11 | 0x2000, 0, 1023, 0];
        for (i, word) in words.into_iter().enumerate() {
            ppu.oam[i * 2..][..2].copy_from_slice(&word.to_le_bytes());
        }
        ppu.palette[0x200 + 2] = 0x1F;
        // Its lower half is the first tile's first 32 bytes.
        ppu.vram[0x1_0000..0x1_0020].fill(1);
        for line in 11..=20 {
            ppu.begin_line(start + (line - 10) * LINE as u64, line as u16);
        }
        assert_eq!(dot(&ppu, 0, 11), [0, 0, 0]);
        assert_eq!(dot(&ppu, 0, 15), [255, 0, 0]);
    }

    #[test]
    fn a_color_written_mid_line_starts_at_its_dot() {
        let (mut ppu, start) = started(0);
        // Dot 100's color is read at cycle 46 + 400: change it just before.
        ppu.sync(start + 446);
        ppu.palette[0] = 0x1F;
        ppu.begin_line(start + LINE as u64, 11);
        assert_eq!(dot(&ppu, 99, 10), [0, 0, 0]);
        assert_eq!(dot(&ppu, 100, 10), [255, 0, 0]);
        assert_eq!(dot(&ppu, 239, 10), [255, 0, 0]);
    }

    #[test]
    fn a_layer_turned_on_waits_and_one_turned_off_does_not() {
        // The screen leaves its blank at power on the same way.
        let mut ppu = Ppu::new();
        ppu.dispcnt = 0;
        ppu.palette[0] = 0x1F;
        for line in 1..=4 {
            ppu.begin_line(line as u64 * LINE as u64, line);
        }
        assert_eq!(dot(&ppu, 0, 0), [255, 255, 255]);
        assert_eq!(dot(&ppu, 0, 1), [255, 255, 255]);
        assert_eq!(dot(&ppu, 0, 2), [255, 0, 0]);
        ppu.dispcnt = 0x80;
        ppu.begin_line(5 * LINE as u64, 5);
        assert_eq!(dot(&ppu, 0, 4), [255, 255, 255]);
    }

    /// A sprite all the way off the left edge still takes its turn, and
    /// draws nothing: it has no dots that far along.
    #[test]
    fn a_sprite_wholly_off_the_left_edge_draws_nothing() {
        for flipped in [0, 0x1000] {
            let (mut ppu, start) = started(0x1040);
            ppu.vram[0x1_0000..0x1_8000].fill(0x11);
            ppu.palette[0x202] = 0x1F;
            ppu.oam.as_chunks_mut::<8>().0.iter_mut().for_each(|s| s[1] = 2);
            // 8 by 8, twenty dots off the edge; then one that shows.
            set_sprite(&mut ppu, 0, 512 - 20, 11, 0, flipped);
            set_sprite(&mut ppu, 1, 100, 11, 0, flipped);
            ppu.begin_line(start + LINE as u64, 11);
            ppu.begin_line(start + 2 * LINE as u64, 12);
            assert_eq!([dot(&ppu, 0, 11), dot(&ppu, 1, 11)], [[0, 0, 0]; 2], "flipped {flipped:#x}");
            assert_eq!(dot(&ppu, 100, 11), [255, 0, 0]);
        }
    }

    #[test]
    fn sprites_stop_when_the_line_runs_out_of_time() {
        // Sprites, with their tiles in one row; tile 1 is all color 1.
        let on_line_11 = |before: usize| {
            let (mut ppu, start) = started(0x1040);
            ppu.vram[0x1_0020..0x1_0040].fill(0x11);
            ppu.palette[0x202] = 0x1F;
            ppu.oam.as_chunks_mut::<8>().0.iter_mut().for_each(|s| s[1] = 2);
            // 64 by 64, rotated and doubled: the slowest kind.
            for i in 0..before {
                set_sprite(&mut ppu, i, 0, 0, 0x0300, 0xC000);
            }
            set_sprite(&mut ppu, before, 200, 11, 0, 0);
            ppu.begin_line(start + LINE as u64, 11);
            ppu.begin_line(start + 2 * LINE as u64, 12);
            dot(&ppu, 200, 11)
        };
        assert_eq!(on_line_11(2), [255, 0, 0]);
        // Each takes about 260 cycles of the 1232.
        assert_eq!(on_line_11(6), [0, 0, 0]);
    }

    #[test]
    fn green_swap_trades_green_within_a_pair() {
        let (mut ppu, start) = started(0);
        ppu.greenswap = 1;
        ppu.palette[..2].copy_from_slice(&0x03E0u16.to_le_bytes());
        // Dot 101, the second of its pair, turns black.
        ppu.sync(start + 46 + 404);
        ppu.palette[..2].fill(0);
        ppu.begin_line(start + LINE as u64, 11);
        assert_eq!(dot(&ppu, 99, 10), [0, 255, 0]);
        assert_eq!(dot(&ppu, 100, 10), [0, 0, 0]);
        assert_eq!(dot(&ppu, 101, 10), [0, 255, 0]);
    }

    /// However the machine's syncs cut up a line, it's drawn the same:
    /// a cycle at a time, nothing is done several dots at once.
    #[test]
    fn a_line_is_the_same_in_one_go_and_cycle_by_cycle() {
        let mut seed = 0x2545_F491u32;
        let mut random = move || {
            seed ^= seed << 13;
            seed ^= seed >> 17;
            seed ^= seed << 5;
            seed >> 8
        };
        for scene in 0..150 {
            let mut ppus = [Ppu::new(), Ppu::new()];
            let mut bytes = vec![0u8; 0x18000 + 0x400 + 0x400];
            // Some of it empty, as in a game.
            for b in &mut bytes {
                *b = if random() % 3 == 0 { 0 } else { random() as u8 };
            }
            let mut change = |ppus: &mut [Ppu; 2]| {
                let v: [u16; 32] = std::array::from_fn(|_| random() as u16);
                let rare = |n: usize, bits: u16| if v[n] % 4 == 0 { v[n + 1] & bits } else { 0 };
                for ppu in ppus {
                    // Modes 0 to 5, everything on more often than not.
                    ppu.dispcnt = v[0] % 6 | (v[1] | v[2]) & 0x1F70 | rare(3, 0xE000) | rare(5, 0x80) & rare(6, 0x80);
                    ppu.bgcnt = [v[8], v[9], v[10], v[11]].map(|c| if scene % 2 == 0 { c & !0x40 } else { c });
                    ppu.bghofs = [v[12], v[13], v[14], v[15]].map(|o| o & 0x1FF);
                    ppu.bgvofs = [v[16], v[17], v[18], v[19]].map(|o| o & 0x1FF);
                    ppu.affine = [[v[20] as i16 >> 6, v[21] as i16 >> 6, v[22] as i16 >> 6, v[23] as i16 >> 6]; 2];
                    (ppu.winh, ppu.winv) = ([v[24], v[25]], [v[26] & 0xFF, v[27]]);
                    (ppu.winin, ppu.winout) = (v[28] & 0x3F3F, v[29] & 0x3F3F);
                    ppu.mosaic = if scene % 2 == 0 { 0 } else { v[30] };
                    (ppu.bldcnt, ppu.bldalpha, ppu.bldy) = (v[31] & 0x3FFF, v[7], v[4] & 31);
                    ppu.greenswap = (scene % 16 == 0) as u16;
                }
            };
            for ppu in &mut ppus {
                ppu.vram.copy_from_slice(&bytes[..0x18000]);
                ppu.palette.copy_from_slice(&bytes[0x18000..0x18400]);
                ppu.oam.copy_from_slice(&bytes[0x18400..]);
            }
            change(&mut ppus);
            for line in 0..12u64 {
                let start = line * LINE as u64;
                for ppu in &mut ppus {
                    ppu.begin_line(start, line as u16);
                }
                let cut = start + 1 + (bytes[line as usize * 7] as u64 * 5) % (LINE as u64 - 1);
                for until in [cut, start + LINE as u64] {
                    ppus[0].sync(until);
                    for now in start + 1..=until {
                        ppus[1].sync(now);
                    }
                    let [quick, slow] = [&ppus[0], &ppus[1]].map(|ppu| {
                        let mut w = StateWriter::new();
                        ppu.save(&mut w);
                        w.into_bytes()
                    });
                    assert!(quick == slow, "scene {scene}, line {line}, by cycle {}", until - start);
                    if line % 3 == 1 {
                        change(&mut ppus);
                    }
                }
            }
        }
    }
}
