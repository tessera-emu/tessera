//! The 2C02 PPU, dot by dot, and its PAL and Dendy versions, which draw
//! more lines.
//!
//! The background comes through the hardware's shift registers and the
//! "loopy" scroll registers (v, t, x, w), so mid-frame scroll and split
//! screens work as on hardware. Sprites are found for each line at dot 257
//! (all at once, not over dots 65 to 256), and their patterns fetched over
//! dots 257 to 320 as the hardware does, which is what MMC3-style scanline
//! counters watch for. Sprite 0 hit and the overflow flag (without its
//! hardware bug) follow from that list.
//! Not modeled: reads and writes of 0x2007 while rendering.

use tessera_core::{Framebuffer, StateError, StateReader, StateWriter};

use crate::Tv;
use crate::cartridge::Cartridge;

pub const WIDTH: u32 = 256;
pub const HEIGHT: u32 = 240;
pub const DOTS_PER_LINE: u16 = 341;
/// How long the register latch holds a bit, about 600 ms. It varies from
/// console to console, and with its temperature.
const LATCH_DOTS: u64 = 3_200_000;

#[derive(Debug, Clone, Copy, Default)]
struct LineSprite {
    /// Where its row of the pattern is.
    addr: u16,
    x: u8,
    lo: u8,
    hi: u8,
    attr: u8,
    zero: bool,
}

impl LineSprite {
    fn set(&mut self, high: bool, v: u8) {
        let v = if self.attr & 0x40 != 0 {
            v.reverse_bits()
        } else {
            v
        };
        if high {
            self.hi = v;
        } else {
            self.lo = v;
        }
    }
}

pub struct Ppu {
    ctrl: u8,
    mask: u8,
    status: u8,
    oam_addr: u8,
    v: u16,
    t: u16,
    fine_x: u8,
    w: bool,
    read_buffer: u8,
    /// The last value written to or read from a register. Each bit fades to
    /// 0 some time after it was last driven, on the dot in `latch_fades`.
    latch: u8,
    latch_fades: [u64; 8],
    /// `mask` had drawing on, as of the last dot.
    was_rendering: bool,
    tv: Tv,
    /// The line vblank starts on, and the last, before the picture.
    vblank_line: u16,
    pre_render: u16,
    pub palette: [u8; 32],
    pub oam: [u8; 256],
    scanline: u16,
    dot: u16,
    odd_frame: bool,
    // Background fetches and shift registers.
    tile: u8,
    attr: u8,
    pattern_lo: u8,
    pattern_hi: u8,
    shift_lo: u16,
    shift_hi: u16,
    shift_attr_lo: u16,
    shift_attr_hi: u16,
    sprites: [LineSprite; 64],
    /// Draw at most eight sprites a line, as the hardware does.
    pub sprite_limit: bool,
    sprite_count: usize,
    /// 0x2002 was read just as vblank began: the flag stays clear.
    miss_vblank: bool,
    frame_ready: bool,
    pub frames: u64,
    /// Dots since power-on, for boards that time what the PPU does.
    dots: u64,
    frame: Framebuffer,
    colors: Box<[[u8; 4]; 512]>,
}

impl Ppu {
    pub fn new(tv: Tv) -> Self {
        let mut ppu = Self {
            ctrl: 0,
            mask: 0,
            status: 0,
            oam_addr: 0,
            v: 0,
            t: 0,
            fine_x: 0,
            w: false,
            read_buffer: 0,
            latch: 0,
            latch_fades: [0; 8],
            was_rendering: false,
            tv,
            vblank_line: 0,
            pre_render: 0,
            palette: [0; 32],
            oam: [0; 256],
            scanline: 0,
            dot: 0,
            odd_frame: false,
            tile: 0,
            attr: 0,
            pattern_lo: 0,
            pattern_hi: 0,
            shift_lo: 0,
            shift_hi: 0,
            shift_attr_lo: 0,
            shift_attr_hi: 0,
            sprites: [LineSprite::default(); 64],
            sprite_limit: true,
            sprite_count: 0,
            miss_vblank: false,
            frame_ready: false,
            frames: 0,
            dots: 0,
            frame: Framebuffer::new(WIDTH, HEIGHT),
            colors: crate::palette::generate(),
        };
        ppu.set_tv(tv);
        ppu
    }

    pub fn set_tv(&mut self, tv: Tv) {
        self.tv = tv;
        self.vblank_line = tv.vblank_line();
        self.pre_render = tv.lines() - 1;
        if self.scanline > self.pre_render {
            self.scanline = self.vblank_line;
            self.dot = 0;
        }
    }

    pub fn frame(&self) -> &Framebuffer {
        &self.frame
    }

    /// The NMI line: held through vblank while NMIs are on.
    pub fn nmi_line(&self) -> bool {
        self.status & self.ctrl & 0x80 != 0
    }

    pub fn take_frame_ready(&mut self) -> bool {
        std::mem::take(&mut self.frame_ready)
    }

    pub fn position(&self) -> (u16, u16) {
        (self.scanline, self.dot)
    }

    fn rendering(&self) -> bool {
        self.mask & 0x18 != 0
    }

    // ----- memory --------------------------------------------------------------

    fn palette_index(addr: u16) -> usize {
        let i = addr as usize & 0x1F;
        // The sprite palettes' first entries are the background's.
        if i & 0x13 == 0x10 { i & 0x0F } else { i }
    }

    fn read(&self, cart: &mut Cartridge, addr: u16) -> u8 {
        let addr = addr & 0x3FFF;
        cart.ppu_address(addr, self.dots);
        match addr {
            0x0000..=0x1FFF => cart.chr_read(addr),
            0x2000..=0x3EFF => cart.nametable_read(addr),
            _ => self.palette[Self::palette_index(addr)],
        }
    }

    fn write(&mut self, cart: &mut Cartridge, addr: u16, v: u8) {
        let addr = addr & 0x3FFF;
        match addr {
            0x0000..=0x1FFF => cart.chr_write(addr, v),
            0x2000..=0x3EFF => cart.nametable_write(addr, v),
            _ => self.palette[Self::palette_index(addr)] = v & 0x3F,
        }
    }

    /// The bits of the latch in `bits` are driven to `v`'s.
    fn drive_latch(&mut self, bits: u8, v: u8) {
        self.latch = (self.latch & !bits) | (v & bits);
        for (i, fades) in self.latch_fades.iter_mut().enumerate() {
            if bits & 1 << i != 0 {
                *fades = self.dots + LATCH_DOTS;
            }
        }
    }

    fn fade_latch(&mut self) {
        for (i, &fades) in self.latch_fades.iter().enumerate() {
            if self.dots >= fades {
                self.latch &= !(1 << i);
            }
        }
    }

    // ----- registers -------------------------------------------------------------

    /// A CPU read of 0x2000 to 0x2007 (mirrored up to 0x3FFF).
    pub fn read_register(&mut self, cart: &mut Cartridge, reg: u16) -> u8 {
        self.fade_latch();
        let (driven, v) = match reg & 7 {
            2 => {
                let v = self.status;
                self.status &= !0x80;
                self.w = false;
                if self.scanline == self.vblank_line && self.dot == 1 {
                    self.miss_vblank = true;
                }
                (0xE0, v)
            }
            4 => (0xFF, self.oam[self.oam_addr as usize]),
            7 => {
                let addr = self.v & 0x3FFF;
                let read = if addr >= 0x3F00 {
                    // Palette reads come at once; the buffer gets the
                    // nametable byte underneath.
                    self.read_buffer = self.read(cart, addr - 0x1000);
                    (0x3F, self.read(cart, addr))
                } else {
                    let v = self.read_buffer;
                    self.read_buffer = self.read(cart, addr);
                    (0xFF, v)
                };
                self.increment_v();
                self.show_v(cart);
                read
            }
            _ => (0, 0),
        };
        self.drive_latch(driven, v);
        self.latch
    }

    pub fn write_register(&mut self, cart: &mut Cartridge, reg: u16, v: u8) {
        self.drive_latch(0xFF, v);
        match reg & 7 {
            0 => {
                self.ctrl = v;
                cart.ppu_control(v);
                self.t = (self.t & 0xF3FF) | ((v as u16 & 3) << 10);
            }
            1 => self.mask = v,
            3 => self.oam_addr = v,
            4 => {
                self.write_oam(v);
            }
            5 => {
                if !self.w {
                    self.t = (self.t & !0x001F) | (v as u16 >> 3);
                    self.fine_x = v & 7;
                } else {
                    self.t = (self.t & 0x8C1F) | ((v as u16 & 7) << 12) | ((v as u16 & 0xF8) << 2);
                }
                self.w = !self.w;
            }
            6 => {
                if !self.w {
                    self.t = (self.t & 0x00FF) | ((v as u16 & 0x3F) << 8);
                } else {
                    self.t = (self.t & 0xFF00) | v as u16;
                    self.v = self.t;
                    self.show_v(cart);
                }
                self.w = !self.w;
            }
            7 => {
                let addr = self.v;
                self.write(cart, addr, v);
                self.increment_v();
                self.show_v(cart);
            }
            _ => {}
        }
    }

    fn drawing(&self) -> bool {
        self.rendering() && (self.scanline < 240 || self.scanline == self.pre_render)
    }

    /// OAM DMA's writes go through 0x2004.
    pub fn write_oam(&mut self, v: u8) {
        if self.drawing() {
            // Nothing is written, and the address moves on by a sprite.
            self.oam_addr = self.oam_addr.wrapping_add(4) & 0xFC;
            return;
        }
        // Three bits of a sprite's attributes don't exist.
        let v = if self.oam_addr & 3 == 2 { v & 0xE3 } else { v };
        self.oam[self.oam_addr as usize] = v;
        self.oam_addr = self.oam_addr.wrapping_add(1);
    }

    /// While it isn't drawing, the PPU's bus has `v` on it.
    fn show_v(&self, cart: &mut Cartridge) {
        if !self.drawing() {
            cart.ppu_address(self.v & 0x3FFF, self.dots);
        }
    }

    fn increment_v(&mut self) {
        let step = if self.ctrl & 0x04 != 0 { 32 } else { 1 };
        self.v = self.v.wrapping_add(step) & 0x7FFF;
    }

    // ----- scrolling ---------------------------------------------------------------

    fn increment_x(&mut self) {
        if self.v & 0x001F == 31 {
            self.v &= !0x001F;
            self.v ^= 0x0400;
        } else {
            self.v += 1;
        }
    }

    fn increment_y(&mut self) {
        if self.v & 0x7000 != 0x7000 {
            self.v += 0x1000;
            return;
        }
        self.v &= !0x7000;
        let mut y = (self.v & 0x03E0) >> 5;
        if y == 29 {
            y = 0;
            self.v ^= 0x0800;
        } else if y == 31 {
            y = 0;
        } else {
            y += 1;
        }
        self.v = (self.v & !0x03E0) | (y << 5);
    }

    // ----- rendering -----------------------------------------------------------------

    fn load_shifters(&mut self) {
        self.shift_lo = (self.shift_lo & 0xFF00) | self.pattern_lo as u16;
        self.shift_hi = (self.shift_hi & 0xFF00) | self.pattern_hi as u16;
        let fill = |bit: bool| if bit { 0xFF } else { 0x00 };
        self.shift_attr_lo = (self.shift_attr_lo & 0xFF00) | fill(self.attr & 1 != 0);
        self.shift_attr_hi = (self.shift_attr_hi & 0xFF00) | fill(self.attr & 2 != 0);
    }

    fn shift(&mut self) {
        self.shift_lo <<= 1;
        self.shift_hi <<= 1;
        self.shift_attr_lo <<= 1;
        self.shift_attr_hi <<= 1;
    }

    fn fetch_background(&mut self, cart: &mut Cartridge) {
        match (self.dot - 1) % 8 {
            0 => {
                self.load_shifters();
                self.tile = self.read(cart, 0x2000 | (self.v & 0x0FFF));
            }
            2 => {
                let v = self.v;
                let addr = 0x23C0 | (v & 0x0C00) | ((v >> 4) & 0x38) | ((v >> 2) & 0x07);
                let mut at = self.read(cart, addr);
                if v & 0x40 != 0 {
                    at >>= 4;
                }
                if v & 0x02 != 0 {
                    at >>= 2;
                }
                self.attr = at & 3;
            }
            4 => {
                let addr = self.background_table() + self.tile as u16 * 16 + ((self.v >> 12) & 7);
                self.pattern_lo = self.read(cart, addr);
            }
            6 => {
                let addr =
                    self.background_table() + self.tile as u16 * 16 + ((self.v >> 12) & 7) + 8;
                self.pattern_hi = self.read(cart, addr);
            }
            7 => self.increment_x(),
            _ => {}
        }
    }

    fn background_table(&self) -> u16 {
        if self.ctrl & 0x10 != 0 { 0x1000 } else { 0 }
    }

    fn sprite_height(&self) -> u16 {
        if self.ctrl & 0x20 != 0 { 16 } else { 8 }
    }

    /// Find the sprites on the next line.
    fn evaluate_sprites(&mut self) {
        let height = self.sprite_height();
        let line = self.scanline;
        self.sprite_count = 0;
        for n in 0..64 {
            let y = self.oam[n * 4] as u16;
            let row = line.wrapping_sub(y);
            if row >= height {
                continue;
            }
            if self.sprite_count >= 8 {
                self.status |= 0x20;
                if self.sprite_limit {
                    break;
                }
            }
            let tile = self.oam[n * 4 + 1] as u16;
            let attr = self.oam[n * 4 + 2];
            let x = self.oam[n * 4 + 3];
            let row = if attr & 0x80 != 0 {
                height - 1 - row
            } else {
                row
            };
            let addr = if height == 16 {
                let table = (tile & 1) * 0x1000;
                let tile = (tile & 0xFE) + row / 8;
                table + tile * 16 + (row & 7)
            } else {
                let table = if self.ctrl & 0x08 != 0 { 0x1000 } else { 0 };
                table + tile * 16 + row
            };
            self.sprites[self.sprite_count] = LineSprite {
                addr,
                x,
                lo: 0,
                hi: 0,
                attr,
                zero: n == 0,
            };
            self.sprite_count += 1;
        }
    }

    /// The sprite fetches of dots 257 to 320: eight dots for each of eight
    /// sprites, the first four spent on nametable bytes that go nowhere.
    /// With fewer sprites the empty places fetch tile 0xFF.
    fn fetch_sprites(&mut self, cart: &mut Cartridge) {
        let at = self.dot as usize - 257;
        let slot = at / 8;
        let high = match at % 8 {
            0 => {
                self.read(cart, 0x2000 | (self.v & 0x0FFF));
                return;
            }
            2 => {
                self.read(cart, 0x23C0 | (self.v & 0x0C00));
                return;
            }
            4 => false,
            6 => true,
            _ => return,
        };
        let addr = if slot < self.sprite_count {
            self.sprites[slot].addr
        } else if self.sprite_height() == 16 {
            0x1FE0
        } else if self.ctrl & 0x08 != 0 {
            0x1FF0
        } else {
            0x0FF0
        };
        let v = self.read(cart, addr + if high { 8 } else { 0 });
        if slot < self.sprite_count {
            self.sprites[slot].set(high, v);
        }
        if slot == 7 && high {
            // Those the sprite limit would leave out come from nowhere the
            // hardware knows, so the board doesn't see them.
            for s in &mut self.sprites[..self.sprite_count].iter_mut().skip(8) {
                s.set(false, cart.chr_peek(s.addr));
                s.set(true, cart.chr_peek(s.addr + 8));
            }
        }
    }

    fn render_pixel(&mut self) {
        let x = self.dot - 1;
        let mut bg = 0u8;
        let mut bg_palette = 0u8;
        if self.mask & 0x08 != 0 && (x >= 8 || self.mask & 0x02 != 0) {
            let bit = 0x8000 >> self.fine_x;
            let p0 = (self.shift_lo & bit != 0) as u8;
            let p1 = (self.shift_hi & bit != 0) as u8;
            bg = p1 << 1 | p0;
            let a0 = (self.shift_attr_lo & bit != 0) as u8;
            let a1 = (self.shift_attr_hi & bit != 0) as u8;
            bg_palette = a1 << 1 | a0;
        }
        let mut sprite = 0u8;
        let mut sprite_attr = 0u8;
        let mut sprite_zero = false;
        if self.mask & 0x10 != 0 && (x >= 8 || self.mask & 0x04 != 0) {
            for s in &self.sprites[..self.sprite_count] {
                let offset = x.wrapping_sub(s.x as u16);
                if offset >= 8 {
                    continue;
                }
                let shift = 7 - offset;
                let px = ((s.hi >> shift) & 1) << 1 | ((s.lo >> shift) & 1);
                if px != 0 {
                    sprite = px;
                    sprite_attr = s.attr;
                    sprite_zero = s.zero;
                    break;
                }
            }
        }
        if sprite_zero && bg != 0 && x != 255 {
            self.status |= 0x40;
        }
        let addr = match (bg, sprite) {
            (0, 0) => 0,
            (0, _) => 0x10 | (sprite_attr & 3) << 2 | sprite,
            (_, 0) => bg_palette << 2 | bg,
            _ if sprite_attr & 0x20 != 0 => bg_palette << 2 | bg,
            _ => 0x10 | (sprite_attr & 3) << 2 | sprite,
        };
        self.put_pixel(x, self.palette[Self::palette_index(addr as u16)]);
    }

    fn put_pixel(&mut self, x: u16, color: u8) {
        let gray = if self.mask & 0x01 != 0 { 0x30 } else { 0x3F };
        let mut emphasis = self.mask as usize >> 5;
        if self.tv != Tv::Ntsc {
            // Red and green are swapped.
            emphasis = emphasis & 4 | (emphasis & 1) << 1 | emphasis >> 1 & 1;
        }
        let index = emphasis << 6 | (color & gray) as usize;
        let rgba = self.colors[index];
        let i = (self.scanline as usize * WIDTH as usize + x as usize) * 4;
        self.frame.pixels[i..i + 4].copy_from_slice(&rgba);
    }

    /// Advance one dot.
    pub fn tick(&mut self, cart: &mut Cartridge) {
        self.dots += 1;
        let visible = self.scanline < 240;
        let pre = self.scanline == self.pre_render;
        let dot = self.dot;
        if visible || pre {
            if self.rendering() {
                if (2..=257).contains(&dot) || (322..=337).contains(&dot) {
                    self.shift();
                }
                if (1..=256).contains(&dot) || (321..=336).contains(&dot) {
                    self.fetch_background(cart);
                }
                if dot == 256 {
                    self.increment_y();
                }
                if dot == 257 {
                    self.load_shifters();
                    self.v = (self.v & !0x041F) | (self.t & 0x041F);
                    if visible {
                        self.evaluate_sprites();
                    } else {
                        self.sprite_count = 0;
                    }
                }
                if (257..=320).contains(&dot) {
                    self.fetch_sprites(cart);
                    // Games count on this: a copy into sprite memory after a
                    // drawn line starts at its beginning.
                    self.oam_addr = 0;
                }
                // Two more nametable bytes that go nowhere.
                if dot == 337 || dot == 339 {
                    self.read(cart, 0x2000 | (self.v & 0x0FFF));
                }
                if pre && (280..=304).contains(&dot) {
                    self.v = (self.v & !0x7BE0) | (self.t & 0x7BE0);
                }
            }
            if visible && (1..=256).contains(&dot) {
                if self.rendering() {
                    self.render_pixel();
                } else {
                    // With rendering off, the backdrop, or the palette entry
                    // v points at.
                    let color = if self.v & 0x3F00 == 0x3F00 {
                        self.palette[Self::palette_index(self.v)]
                    } else {
                        self.palette[0]
                    };
                    self.put_pixel(dot - 1, color);
                }
            }
        }
        if self.scanline == self.vblank_line && dot == 1 {
            if !std::mem::take(&mut self.miss_vblank) {
                self.status |= 0x80;
            }
            self.frame_ready = true;
            self.frames += 1;
        }
        if pre && dot == 1 {
            self.status &= !0xE0;
        }

        // NTSC's odd frames skip the pre-render line's last dot while rendering.
        if self.tv == Tv::Ntsc && pre && dot == 339 && self.odd_frame && self.was_rendering {
            self.dot = 340;
        }
        self.was_rendering = self.rendering();
        self.dot += 1;
        if self.dot == DOTS_PER_LINE {
            self.dot = 0;
            self.scanline += 1;
            if self.scanline > self.pre_render {
                self.scanline = 0;
                self.odd_frame = !self.odd_frame;
            }
        }
    }

    pub fn save(&self, w: &mut StateWriter) {
        for v in [
            self.ctrl,
            self.mask,
            self.status,
            self.oam_addr,
            self.fine_x,
            self.read_buffer,
            self.latch,
        ] {
            w.u8(v);
        }
        w.u16(self.v);
        w.u16(self.t);
        w.bool(self.w);
        w.bytes(&self.palette);
        w.bytes(&self.oam);
        w.u16(self.scanline);
        w.u16(self.dot);
        w.bool(self.odd_frame);
        for v in [self.tile, self.attr, self.pattern_lo, self.pattern_hi] {
            w.u8(v);
        }
        for v in [
            self.shift_lo,
            self.shift_hi,
            self.shift_attr_lo,
            self.shift_attr_hi,
        ] {
            w.u16(v);
        }
        w.u8(self.sprite_count as u8);
        for s in &self.sprites[..self.sprite_count] {
            w.u16(s.addr);
            for v in [s.x, s.lo, s.hi, s.attr] {
                w.u8(v);
            }
            w.bool(s.zero);
        }
        w.bool(self.miss_vblank);
        w.u64(self.frames);
        w.u64(self.dots);
        w.bool(self.was_rendering);
        for v in self.latch_fades {
            w.u64(v);
        }
    }

    pub fn load(&mut self, r: &mut StateReader) -> Result<(), StateError> {
        for v in [
            &mut self.ctrl,
            &mut self.mask,
            &mut self.status,
            &mut self.oam_addr,
            &mut self.fine_x,
            &mut self.read_buffer,
            &mut self.latch,
        ] {
            *v = r.u8()?;
        }
        self.v = r.u16()?;
        self.t = r.u16()?;
        self.w = r.bool()?;
        r.bytes_into(&mut self.palette)?;
        r.bytes_into(&mut self.oam)?;
        self.scanline = r.u16()? % (self.pre_render + 1);
        self.dot = r.u16()? % DOTS_PER_LINE;
        self.odd_frame = r.bool()?;
        for v in [
            &mut self.tile,
            &mut self.attr,
            &mut self.pattern_lo,
            &mut self.pattern_hi,
        ] {
            *v = r.u8()?;
        }
        for v in [
            &mut self.shift_lo,
            &mut self.shift_hi,
            &mut self.shift_attr_lo,
            &mut self.shift_attr_hi,
        ] {
            *v = r.u16()?;
        }
        self.sprite_count = (r.u8()? as usize).min(64);
        for s in &mut self.sprites[..self.sprite_count] {
            s.addr = r.u16()?;
            for v in [&mut s.x, &mut s.lo, &mut s.hi, &mut s.attr] {
                *v = r.u8()?;
            }
            s.zero = r.bool()?;
        }
        self.miss_vblank = r.bool()?;
        self.frames = r.u64()?;
        self.dots = r.u64()?;
        self.was_rendering = r.bool()?;
        for v in &mut self.latch_fades {
            *v = r.u64()?;
        }
        self.frame_ready = false;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cartridge::tests::rom;

    fn cart() -> Cartridge {
        Cartridge::from_bytes(&rom(0, 1, 0, 0)).unwrap()
    }

    #[test]
    fn a_frame_is_341_by_262_dots_and_raises_nmi() {
        let cart = cart();
        let mut ppu = Ppu::new(Tv::Ntsc);
        let mut c = cart;
        ppu.write_register(&mut c, 0, 0x80);
        let mut dots = 0;
        while !ppu.take_frame_ready() {
            ppu.tick(&mut c);
            dots += 1;
        }
        assert_eq!(dots, 241 * 341 + 2);
        assert!(ppu.nmi_line());
        let mut dots = 0;
        while !ppu.take_frame_ready() {
            ppu.tick(&mut c);
            dots += 1;
        }
        assert_eq!(dots, 341 * 262, "rendering off: no dot skipped");
    }

    #[test]
    fn a_drawn_line_starts_the_sprite_address_over() {
        let mut c = cart();
        let mut ppu = Ppu::new(Tv::Ntsc);
        ppu.scanline = 10;
        ppu.write_register(&mut c, 3, 4);
        ppu.write_register(&mut c, 1, 0x18);
        ppu.write_register(&mut c, 4, 0x55);
        assert_eq!((ppu.oam[4], ppu.oam_addr), (0, 8), "not while drawing");
        for _ in 0..330 {
            ppu.tick(&mut c);
        }
        assert_eq!(ppu.oam_addr, 0);
    }

    #[test]
    fn pal_and_dendy_frames_are_longer() {
        for (tv, vblank) in [(Tv::Pal, 241), (Tv::Dendy, 291)] {
            let mut c = cart();
            let mut ppu = Ppu::new(tv);
            let mut dots = [0; 2];
            for n in &mut dots {
                while !ppu.take_frame_ready() {
                    ppu.tick(&mut c);
                    *n += 1;
                }
            }
            assert_eq!(dots, [vblank * 341 + 2, 341 * 312], "{tv:?}");
        }
    }

    #[test]
    fn reading_status_clears_vblank_and_the_latch() {
        let mut c = cart();
        let mut ppu = Ppu::new(Tv::Ntsc);
        while !ppu.take_frame_ready() {
            ppu.tick(&mut c);
        }
        assert_eq!(ppu.read_register(&mut c, 2) & 0x80, 0x80);
        assert_eq!(ppu.read_register(&mut c, 2) & 0x80, 0);
        // The first write of 0x2006 again after the read.
        ppu.write_register(&mut c, 6, 0x21);
        ppu.read_register(&mut c, 2);
        ppu.write_register(&mut c, 6, 0x23);
        ppu.write_register(&mut c, 6, 0x45);
        assert_eq!(ppu.v, 0x2345);
    }

    #[test]
    fn vram_reads_are_buffered_but_palette_reads_are_not() {
        let mut c = cart();
        let mut ppu = Ppu::new(Tv::Ntsc);
        ppu.write_register(&mut c, 6, 0x20);
        ppu.write_register(&mut c, 6, 0x00);
        ppu.write_register(&mut c, 7, 0x11);
        ppu.write_register(&mut c, 7, 0x22);
        ppu.write_register(&mut c, 6, 0x20);
        ppu.write_register(&mut c, 6, 0x00);
        ppu.read_register(&mut c, 7);
        assert_eq!(ppu.read_register(&mut c, 7), 0x11);
        assert_eq!(ppu.read_register(&mut c, 7), 0x22);
        ppu.write_register(&mut c, 6, 0x3F);
        ppu.write_register(&mut c, 6, 0x10);
        ppu.write_register(&mut c, 7, 0x2A);
        ppu.write_register(&mut c, 6, 0x3F);
        ppu.write_register(&mut c, 6, 0x00);
        assert_eq!(ppu.read_register(&mut c, 7), 0x2A, "0x3F10 mirrors 0x3F00");
    }

    fn poke(ppu: &mut Ppu, c: &mut Cartridge, addr: u16, data: &[u8]) {
        ppu.write_register(c, 6, (addr >> 8) as u8);
        ppu.write_register(c, 6, addr as u8);
        for &v in data {
            ppu.write_register(c, 7, v);
        }
    }

    #[test]
    fn draws_tiles_and_sprites_and_sees_sprite_zero_hit() {
        let mut c = cart(); // CHR RAM
        let mut ppu = Ppu::new(Tv::Ntsc);
        // Tile 1: solid color 1.
        poke(&mut ppu, &mut c, 0x0010, &[0xFF; 8]);
        // Top-left nametable entry is tile 1.
        poke(&mut ppu, &mut c, 0x2000, &[1]);
        // Backdrop black; background color 1 white; sprite palette 0 color 1 red.
        poke(&mut ppu, &mut c, 0x3F00, &[0x0F, 0x30]);
        poke(&mut ppu, &mut c, 0x3F11, &[0x16]);
        // Sprite 0: y 8 (drawn from line 9), tile 1, x 4.
        ppu.oam[..4].copy_from_slice(&[8, 1, 0, 4]);
        ppu.write_register(&mut c, 0, 0);
        ppu.write_register(&mut c, 5, 0);
        ppu.write_register(&mut c, 5, 0);
        ppu.write_register(&mut c, 1, 0x1E);
        for _ in 0..2 {
            while !ppu.take_frame_ready() {
                ppu.tick(&mut c);
            }
        }
        let px = |x: usize, y: usize| ppu.frame().pixels[(y * 256 + x) * 4..][..3].to_vec();
        let white = ppu.colors[0x30][..3].to_vec();
        let black = ppu.colors[0x0F][..3].to_vec();
        let red = ppu.colors[0x16][..3].to_vec();
        assert_eq!(px(0, 0), white, "tile 1 at the top left");
        assert_eq!(px(8, 0), black, "tile 0 is empty: the backdrop");
        assert_eq!(px(4, 9), red, "the sprite, over the background");
        assert_eq!(px(11, 9), red, "the sprite runs to x 11 over the backdrop");
        assert_eq!(px(12, 9), black);
        assert_eq!(px(3, 9), black, "line 9 is outside tile 1's eight lines");
        assert_eq!(
            ppu.read_register(&mut c, 2) & 0x40,
            0,
            "the sprite never meets the background"
        );
        // Moved up onto the tile, it hits.
        ppu.oam[0] = 2;
        while !ppu.take_frame_ready() {
            ppu.tick(&mut c);
        }
        assert_eq!(ppu.read_register(&mut c, 2) & 0x40, 0x40, "sprite 0 hit");
    }

    #[test]
    fn scroll_writes_fill_t_and_fine_x() {
        let mut c = cart();
        let mut ppu = Ppu::new(Tv::Ntsc);
        ppu.write_register(&mut c, 0, 0x01);
        ppu.write_register(&mut c, 5, 0x7D);
        ppu.write_register(&mut c, 5, 0x5E);
        assert_eq!(ppu.fine_x, 5);
        assert_eq!(ppu.t, 0x0400 | 0x0F | (0x0B << 5) | (6 << 12));
    }
}
