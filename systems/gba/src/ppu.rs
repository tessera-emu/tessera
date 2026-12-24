//! The picture: backgrounds in all six modes, sprites, the windows, blending
//! and mosaic.
//!
//! A line is drawn whole when its visible part ends, from the registers as
//! they stand then. That's right for everything a game sets up between
//! lines, which is nearly all of them; changes in the middle of a line
//! land on the whole line. Drawing dot by dot is still to come
//! (docs/systems/gba/plan.md).
//!
//! Not here yet: the limit on how many sprite dots fit in a line, and the
//! green swap register.

use tessera_core::{Framebuffer, StateError, StateReader, StateWriter};

pub const WIDTH: usize = 240;
pub const HEIGHT: usize = 160;

/// No dot here.
const CLEAR: u16 = 0x8000;

/// Sprite sizes by shape, then size.
const OBJ_SIZES: [[(i32, i32); 4]; 4] = [
    [(8, 8), (16, 16), (32, 32), (64, 64)],
    [(16, 8), (32, 8), (32, 16), (64, 32)],
    [(8, 16), (8, 32), (16, 32), (32, 64)],
    // A shape that isn't one: it draws as 8 by 8.
    [(8, 8), (8, 8), (8, 8), (8, 8)],
];

#[derive(Clone, Copy)]
struct ObjDot {
    color: u16,
    priority: u8,
    /// A sprite that blends whatever the blend register says.
    blends: bool,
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
}

fn sign28(v: u32) -> i32 {
    ((v << 4) as i32) >> 4
}

/// 15-bit color to the frame's 8 bits a channel.
fn rgba(c: u16) -> [u8; 4] {
    let wide = |v: u16| ((v & 31) << 3 | (v & 31) >> 2) as u8;
    [wide(c), wide(c >> 5), wide(c >> 10), 255]
}

fn blend(a: u16, b: u16, eva: u32, evb: u32) -> u16 {
    let mix = |shift: u32| ((((a >> shift) & 31) as u32 * eva + ((b >> shift) & 31) as u32 * evb) >> 4).min(31) as u16;
    mix(0) | mix(5) << 5 | mix(10) << 10
}

fn brighten(a: u16, evy: u32) -> u16 {
    let up = |shift: u32| {
        let c = ((a >> shift) & 31) as u32;
        (c + (((31 - c) * evy) >> 4)) as u16
    };
    up(0) | up(5) << 5 | up(10) << 10
}

fn darken(a: u16, evy: u32) -> u16 {
    let down = |shift: u32| {
        let c = ((a >> shift) & 31) as u32;
        (c - ((c * evy) >> 4)) as u16
    };
    down(0) | down(5) << 5 | down(10) << 10
}

impl Default for Ppu {
    fn default() -> Self {
        Self::new()
    }
}

impl Ppu {
    pub fn new() -> Self {
        Self {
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
        }
    }

    /// A reference point was written: it takes hold at once.
    pub fn set_reference(&mut self, bg: usize, axis: usize, value: u32) {
        self.reference[bg][axis] = value & 0x0FFF_FFFF;
        self.written[bg][axis] = true;
    }

    /// A line of the picture begins: at the top every reference point
    /// starts over, further down the ones written since the last line.
    pub fn start_line(&mut self, y: usize) {
        for bg in 0..2 {
            for axis in 0..2 {
                if y == 0 || self.written[bg][axis] {
                    self.current[bg][axis] = sign28(self.reference[bg][axis]);
                    self.written[bg][axis] = false;
                }
            }
        }
    }

    fn color(&self, index: usize) -> u16 {
        u16::from_le_bytes([self.palette[index * 2], self.palette[index * 2 + 1]]) & 0x7FFF
    }

    fn vram16(&self, at: usize) -> u16 {
        u16::from_le_bytes([self.vram[at], self.vram[at + 1]])
    }

    fn oam16(&self, at: usize) -> u16 {
        u16::from_le_bytes([self.oam[at], self.oam[at + 1]])
    }

    /// Draw line `y` into the frame, and move the reference points on.
    pub fn draw_line(&mut self, y: usize) {
        let row = y * WIDTH * 4;
        if self.dispcnt & 0x80 != 0 {
            // Forced blank: white.
            self.frame.pixels[row..row + WIDTH * 4].fill(255);
        } else {
            let line = self.line(y);
            for (x, c) in line.into_iter().enumerate() {
                self.frame.pixels[row + x * 4..row + x * 4 + 4].copy_from_slice(&rgba(c));
            }
        }
        // A reference point moves down a line only while its background
        // is one the mode rotates, and is on.
        let mode = self.dispcnt & 7;
        for bg in 0..2 {
            let rotates = if bg == 0 { (1..=5).contains(&mode) } else { mode == 2 };
            if rotates && self.dispcnt & 0x400 << bg != 0 {
                self.current[bg][0] += self.affine[bg][1] as i32;
                self.current[bg][1] += self.affine[bg][3] as i32;
            }
        }
    }

    fn line(&self, y: usize) -> [u16; WIDTH] {
        let mode = self.dispcnt & 7;
        let mut bg = [[CLEAR; WIDTH]; 4];
        let shown = |i: usize| self.dispcnt & 0x100 << i != 0;
        match mode {
            0 => {
                for (i, out) in bg.iter_mut().enumerate() {
                    if shown(i) {
                        self.text(i, y, out);
                    }
                }
            }
            1 => {
                for (i, out) in bg.iter_mut().enumerate().take(2) {
                    if shown(i) {
                        self.text(i, y, out);
                    }
                }
                if shown(2) {
                    self.rotated(2, &mut bg[2]);
                }
            }
            2 => {
                for (i, out) in bg.iter_mut().enumerate().skip(2) {
                    if shown(i) {
                        self.rotated(i, out);
                    }
                }
            }
            3..=5 if shown(2) => self.bitmap(mode, &mut bg[2]),
            _ => {}
        }
        let mut obj = [ObjDot { color: CLEAR, priority: 4, blends: false }; WIDTH];
        let mut obj_window = [false; WIDTH];
        if self.dispcnt & 0x1000 != 0 {
            self.sprites(y, &mut obj, &mut obj_window);
        }

        let windows = self.dispcnt & 0xE000 != 0;
        let inside = |w: usize, x: usize| {
            if self.dispcnt & 0x2000 << w == 0 {
                return false;
            }
            let within = |range: u16, at: usize| {
                let (from, to) = ((range >> 8) as usize, (range & 0xFF) as usize);
                if from <= to { at >= from && at < to } else { at >= from || at < to }
            };
            within(self.winv[w], y) && within(self.winh[w], x)
        };
        let backdrop = self.color(0);
        let mode_blend = self.bldcnt >> 6 & 3;
        let (eva, evb) = ((self.bldalpha as u32 & 31).min(16), (self.bldalpha as u32 >> 8 & 31).min(16));
        let evy = (self.bldy as u32 & 31).min(16);
        let mut out = [0; WIDTH];
        for x in 0..WIDTH {
            // What this dot's window lets through: a bit for each
            // background, the sprites, and blending.
            let mask = if !windows {
                0x3F
            } else if inside(0, x) {
                self.winin & 0x3F
            } else if inside(1, x) {
                self.winin >> 8 & 0x3F
            } else if self.dispcnt & 0x8000 != 0 && obj_window[x] {
                self.winout >> 8 & 0x3F
            } else {
                self.winout & 0x3F
            };
            // The two layers on top, as (layer, color): 0 to 3 the
            // backgrounds, 4 the sprites, 5 the backdrop.
            let mut top = [(5usize, backdrop); 2];
            let mut found = 0;
            'layers: for priority in 0..4u8 {
                if mask & 0x10 != 0 && obj[x].color != CLEAR && obj[x].priority == priority {
                    top[found] = (4, obj[x].color);
                    found += 1;
                    if found == 2 {
                        break 'layers;
                    }
                }
                for i in 0..4 {
                    if mask & 1 << i != 0 && bg[i][x] != CLEAR && (self.bgcnt[i] & 3) as u8 == priority {
                        top[found] = (i, bg[i][x]);
                        found += 1;
                        if found == 2 {
                            break 'layers;
                        }
                    }
                }
            }
            let (first, second) = (top[0], top[1]);
            let is_first = self.bldcnt & 1 << first.0 != 0;
            let is_second = self.bldcnt & 0x100 << second.0 != 0;
            out[x] = if first.0 == 4 && obj[x].blends && is_second {
                // A blending sprite does so whatever the mode, and without
                // asking the window.
                blend(first.1, second.1, eva, evb)
            } else if mask & 0x20 == 0 {
                first.1
            } else {
                match mode_blend {
                    1 if is_first && is_second => blend(first.1, second.1, eva, evb),
                    2 if is_first => brighten(first.1, evy),
                    3 if is_first => darken(first.1, evy),
                    _ => first.1,
                }
            };
        }
        out
    }

    /// The mosaic's block sizes for backgrounds or sprites: across, down.
    fn mosaic_of(&self, sprites: bool) -> (usize, usize) {
        let m = if sprites { self.mosaic >> 8 } else { self.mosaic } as usize;
        ((m & 15) + 1, (m >> 4 & 15) + 1)
    }

    /// A background of tiles that only scrolls.
    fn text(&self, i: usize, y: usize, out: &mut [u16; WIDTH]) {
        let cnt = self.bgcnt[i];
        let char_base = (cnt as usize >> 2 & 3) * 0x4000;
        let screen_base = (cnt as usize >> 8 & 31) * 0x800;
        let wide = cnt & 0x80 != 0;
        let (width, height) = match cnt >> 14 {
            0 => (256, 256),
            1 => (512, 256),
            2 => (256, 512),
            _ => (512, 512),
        };
        let (mx, my) = if cnt & 0x40 != 0 { self.mosaic_of(false) } else { (1, 1) };
        let sy = (y - y % my + self.bgvofs[i] as usize) & (height - 1);
        for x in 0..WIDTH {
            if x % mx != 0 {
                out[x] = out[x - 1];
                continue;
            }
            let sx = (x + self.bghofs[i] as usize) & (width - 1);
            let block = match cnt >> 14 {
                0 => 0,
                1 => sx >> 8,
                2 => sy >> 8,
                _ => (sx >> 8) + (sy >> 8) * 2,
            };
            let entry = self.vram16(screen_base + block * 0x800 + ((sy >> 3 & 31) * 32 + (sx >> 3 & 31)) * 2);
            let tile = entry as usize & 0x3FF;
            let px = if entry & 0x400 != 0 { 7 - (sx & 7) } else { sx & 7 };
            let py = if entry & 0x800 != 0 { 7 - (sy & 7) } else { sy & 7 };
            let index = if wide {
                let at = char_base + tile * 64 + py * 8 + px;
                // Tiles past the backgrounds' part of video RAM are empty.
                if at >= 0x10000 { 0 } else { self.vram[at] as usize }
            } else {
                let at = char_base + tile * 32 + py * 4 + px / 2;
                let nibble = if at >= 0x10000 { 0 } else { (self.vram[at] >> ((px & 1) * 4)) as usize & 15 };
                if nibble == 0 { 0 } else { (entry as usize >> 12) * 16 + nibble }
            };
            out[x] = if index == 0 { CLEAR } else { self.color(index) };
        }
    }

    /// A background of tiles that rotates and scales: 2 or 3.
    fn rotated(&self, i: usize, out: &mut [u16; WIDTH]) {
        let cnt = self.bgcnt[i];
        let char_base = (cnt as usize >> 2 & 3) * 0x4000;
        let screen_base = (cnt as usize >> 8 & 31) * 0x800;
        let size = 128i32 << (cnt >> 14);
        let wraps = cnt & 0x2000 != 0;
        let (mx, _) = if cnt & 0x40 != 0 { self.mosaic_of(false) } else { (1, 1) };
        let [pa, _, pc, _] = self.affine[i - 2];
        let [rx, ry] = self.current[i - 2];
        for x in 0..WIDTH {
            if x % mx != 0 {
                out[x] = out[x - 1];
                continue;
            }
            let (mut tx, mut ty) = ((rx + pa as i32 * x as i32) >> 8, (ry + pc as i32 * x as i32) >> 8);
            if wraps {
                tx &= size - 1;
                ty &= size - 1;
            } else if tx < 0 || ty < 0 || tx >= size || ty >= size {
                out[x] = CLEAR;
                continue;
            }
            let tile = self.vram[screen_base + ((ty >> 3) * (size >> 3) + (tx >> 3)) as usize] as usize;
            let at = char_base + tile * 64 + (ty as usize & 7) * 8 + (tx as usize & 7);
            let index = if at >= 0x10000 { 0 } else { self.vram[at] as usize };
            out[x] = if index == 0 { CLEAR } else { self.color(index) };
        }
    }

    /// Modes 3 to 5: background 2 as a picture, rotated and scaled too.
    fn bitmap(&self, mode: u16, out: &mut [u16; WIDTH]) {
        let (width, height) = if mode == 5 { (160, 128) } else { (240, 160) };
        let page = if mode != 3 && self.dispcnt & 0x10 != 0 { 0xA000 } else { 0 };
        let (mx, _) = if self.bgcnt[2] & 0x40 != 0 { self.mosaic_of(false) } else { (1, 1) };
        let [pa, _, pc, _] = self.affine[0];
        let [rx, ry] = self.current[0];
        for x in 0..WIDTH {
            if x % mx != 0 {
                out[x] = out[x - 1];
                continue;
            }
            let (tx, ty) = ((rx + pa as i32 * x as i32) >> 8, (ry + pc as i32 * x as i32) >> 8);
            if tx < 0 || ty < 0 || tx >= width || ty >= height {
                out[x] = CLEAR;
                continue;
            }
            let at = (ty * width + tx) as usize;
            out[x] = if mode == 4 {
                match self.vram[page + at] {
                    0 => CLEAR,
                    index => self.color(index as usize),
                }
            } else {
                self.vram16(page + at * 2) & 0x7FFF
            };
        }
    }

    fn sprites(&self, y: usize, out: &mut [ObjDot; WIDTH], window: &mut [bool; WIDTH]) {
        let line = y as i32;
        let (mx, my) = self.mosaic_of(true);
        let bitmap_mode = self.dispcnt & 7 >= 3;
        let one_dimension = self.dispcnt & 0x40 != 0;
        for n in 0..128 {
            let (a0, a1, a2) = (self.oam16(n * 8), self.oam16(n * 8 + 2), self.oam16(n * 8 + 4));
            let rotates = a0 & 0x100 != 0;
            if !rotates && a0 & 0x200 != 0 {
                continue;
            }
            let kind = a0 >> 10 & 3;
            if kind == 3 {
                continue;
            }
            let (w, h) = OBJ_SIZES[(a0 >> 14) as usize][(a1 >> 14) as usize];
            // The box it's drawn into: twice the size for a rotated one
            // that asks for room.
            let (bw, bh) = if rotates && a0 & 0x200 != 0 { (w * 2, h * 2) } else { (w, h) };
            let mut top = (a0 & 0xFF) as i32;
            if top >= HEIGHT as i32 {
                top -= 256;
            }
            let left = ((a1 as i32 & 0x1FF) << 23) >> 23;
            let mosaic = a0 & 0x1000 != 0;
            let at_line = if mosaic { line - line % my as i32 } else { line };
            if line < top || line >= top + bh {
                continue;
            }
            let row = (at_line - top).max(0);
            let wide = a0 & 0x2000 != 0;
            let tile = a2 as i32 & 0x3FF;
            let priority = (a2 >> 10 & 3) as u8;
            let params = if rotates {
                let p = (a1 as usize >> 9 & 31) * 32;
                Some([6, 14, 22, 30].map(|at| self.oam16(p + at) as i16 as i32))
            } else {
                None
            };
            for bx in 0..bw {
                let x = left + bx;
                if !(0..WIDTH as i32).contains(&x) {
                    continue;
                }
                let x = x as usize;
                let (tx, ty) = match params {
                    Some([pa, pb, pc, pd]) => {
                        let (dx, dy) = (bx - bw / 2, row - bh / 2);
                        let (tx, ty) = (((pa * dx + pb * dy) >> 8) + w / 2, ((pc * dx + pd * dy) >> 8) + h / 2);
                        if tx < 0 || ty < 0 || tx >= w || ty >= h {
                            continue;
                        }
                        (tx, ty)
                    }
                    None => {
                        let tx = if a1 & 0x1000 != 0 { w - 1 - bx } else { bx };
                        let ty = if a1 & 0x2000 != 0 { h - 1 - row } else { row };
                        (tx, ty)
                    }
                };
                // Tiles are counted in 32-byte steps, so a 256-color one
                // takes two numbers.
                let step = if wide { 2 } else { 1 };
                let stride = if one_dimension { (w / 8) * step } else { 32 };
                let number = (tile + (ty / 8) * stride + (tx / 8) * step) & 0x3FF;
                // The pictures of modes 3 to 5 take the first half.
                if bitmap_mode && number < 512 {
                    continue;
                }
                let base = 0x10000 + number as usize * 32;
                let (px, py) = (tx as usize & 7, ty as usize & 7);
                let index = if wide {
                    let at = base + py * 8 + px;
                    if at >= 0x18000 { 0 } else { self.vram[at] as usize }
                } else {
                    let nibble = (self.vram[base + py * 4 + px / 2] >> ((px & 1) * 4)) as usize & 15;
                    if nibble == 0 { 0 } else { (a2 as usize >> 12) * 16 + nibble }
                };
                if index == 0 {
                    continue;
                }
                if kind == 2 {
                    window[x] = true;
                } else if out[x].color == CLEAR || priority < out[x].priority {
                    out[x] = ObjDot { color: self.color(256 + index), priority, blends: kind == 1 };
                }
            }
            if mosaic && mx > 1 {
                // Across, each block shows its first dot.
                for x in 0..WIDTH {
                    if x % mx != 0 && out[x - x % mx].color != CLEAR && out[x].color != CLEAR {
                        out[x].color = out[x - x % mx].color;
                    }
                }
            }
        }
    }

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
        Ok(())
    }
}
