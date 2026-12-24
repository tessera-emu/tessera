//! The 2C02 PPU, dot by dot (or whole tiles where that's the same), and its PAL and Dendy versions, which draw
//! more lines.
//!
//! The background comes through the hardware's shift registers and the
//! "loopy" scroll registers (v, t, x, w), so mid-frame scroll and split
//! screens work as on hardware. Sprites are found over dots 65 to 256 of the
//! line before, through the hardware's second, 32-byte sprite memory, with
//! its bugs, and their patterns fetched over dots 257 to 320, which is what
//! MMC3-style scanline counters watch for.
//!
//! All of that is worked out late, whole tiles and lines at a time, as long
//! as nothing happens in the middle of it. What a game can do to it there
//! (turning drawing off and on, 0x2003, 0x2004, 0x2006 and 0x2007 while
//! drawing) goes dot by dot. Those parts follow what AccuracyCoin, a test ROM
//! (100thCoin, MIT), says of the hardware.

use tessera_core::{Framebuffer, StateError, StateReader, StateWriter};

use crate::Tv;
use crate::cartridge::Cartridge;
use crate::vs::Vs;

pub const WIDTH: u32 = 256;
pub const HEIGHT: u32 = 240;
pub const DOTS_PER_LINE: u16 = 341;
/// How long the register latch holds a bit, about 600 ms. It varies from
/// console to console, and with its temperature.
const LATCH_DOTS: u64 = 3_200_000;

/// Each bit of a byte as a byte of its own, the highest first in memory.
static SPREAD: [u64; 256] = {
    let mut table = [0; 256];
    let mut v = 0;
    while v < 256 {
        let mut bit = 0;
        while bit < 8 {
            table[v] |= ((v >> (7 - bit)) as u64 & 1) << (bit * 8);
            bit += 1;
        }
        v += 1;
    }
    table
};

/// In a laid-out sprite pixel, above its palette entry: it goes behind the
/// background, and it's the first sprite's.
const SPRITE_BEHIND: u8 = 0x20;
const SPRITE_ZERO: u8 = 0x40;

/// Dots from a write of 0x2001 to the drawing starting or stopping, from the
/// second write of 0x2006 to v changing, and from a read of 0x2007 to the
/// memory being read, while drawing.
const MASK_DELAY: u8 = 3;
const V_DELAY: u8 = 3;
const DATA_DELAY: u8 = 5;

#[derive(Debug, Clone, Copy, Default)]
struct LineSprite {
    /// Dots of the line until it's drawn, and whether it is: see
    /// [`Ppu::plain`].
    x: u8,
    active: bool,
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
    /// Drawing is on: `mask` says so, some dots ago.
    on: bool,
    /// The dots until `on`, `v` (to `next_v`) and the read buffer change, or 0.
    mask_in: u8,
    v_in: u8,
    data_in: u8,
    next_v: u16,
    /// The low half of the PPU's address, held outside it while the same pins
    /// have the data, and the last data.
    low: u8,
    data: u8,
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
    /// The sprites being drawn: the hardware's eight, and any beyond them
    /// that `sprite_limit` would leave out.
    sprites: [LineSprite; 64],
    /// Draw at most eight sprites a line, as the hardware does.
    pub sprite_limit: bool,
    sprite_count: usize,
    /// `sprites` are as they were loaded for this line, each to be drawn from
    /// its `x` on. Otherwise they're as the hardware has them now: `x` counts
    /// down, and what's been drawn is shifted out.
    plain: bool,
    /// The dot after the last one was left out, and every sprite's first
    /// pixel comes at once.
    late: bool,
    /// Those sprites' pixels, if `line_ready`; worked out as they're needed.
    sprite_line: [u8; WIDTH as usize],
    line_ready: bool,
    line_empty: bool,
    /// The second sprite memory, the next place in it, and whether it's full.
    oam2: [u8; 32],
    oam2_addr: u8,
    oam2_full: bool,
    /// The last byte read of either sprite memory.
    oam_out: u8,
    /// The next dot of the search for sprites: it runs late.
    search: u16,
    /// It won't find too many on this line: see [`Self::overflow_known`].
    few_sprites: bool,
    /// Which byte of a sprite is copied next, all of them have been looked
    /// at, and the first one looked at is on the line.
    copying: u8,
    searched: bool,
    zero_next: bool,
    /// The lines without drawing have just ended.
    starting: bool,
    /// The Y and tile of the sprite being fetched.
    fetch_y: u8,
    fetch_tile: u8,
    /// 0x2002 was read just as vblank began: the flag stays clear.
    miss_vblank: bool,
    frame_ready: bool,
    pub frames: u64,
    /// Dots since power-on, for boards that time what the PPU does.
    dots: u64,
    /// The dot of the last read from the cartridge or nametables.
    last_read: u64,
    frame: Framebuffer,
    colors: Box<[[u8; 4]; 512]>,
    /// It's an arcade machine's.
    vs: Option<Vs>,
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
            on: false,
            mask_in: 0,
            v_in: 0,
            data_in: 0,
            next_v: 0,
            low: 0,
            data: 0,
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
            sprite_count: 8,
            sprite_line: [0; WIDTH as usize],
            line_ready: false,
            line_empty: false,
            plain: false,
            late: false,
            oam2: [0xFF; 32],
            oam2_addr: 0,
            oam2_full: false,
            oam_out: 0,
            search: 0,
            few_sprites: false,
            copying: 0,
            searched: false,
            zero_next: false,
            starting: false,
            fetch_y: 0,
            fetch_tile: 0,
            miss_vblank: false,
            frame_ready: false,
            frames: 0,
            dots: 0,
            last_read: 0,
            frame: Framebuffer::new(WIDTH, HEIGHT),
            colors: crate::palette::generate(),
            vs: None,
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

    /// Whether a light gun pointed at a pixel sees light: something bright
    /// near it that the beam drew a moment ago.
    pub fn lit(&self, x: u32, y: u32) -> bool {
        // How far the gun sees around where it points, how bright is bright,
        // and how many lines it takes the gun's sensor to settle. The last
        // two are Mesen's.
        const REACH: u32 = 3;
        const BRIGHT: u32 = 85;
        const LINES: u32 = 20;
        let line = self.scanline as u32;
        // Whole lines only: one half drawn has the last frame's other half.
        (y.saturating_sub(REACH)..=(y + REACH).min(HEIGHT - 1))
            .filter(|&py| line > py && line - py <= LINES)
            .any(|py| {
                (x.saturating_sub(REACH)..=(x + REACH).min(WIDTH - 1)).any(|px| {
                    let at = ((py * WIDTH + px) * 4) as usize;
                    let rgb = &self.frame.pixels[at..at + 3];
                    rgb.iter().map(|&c| c as u32).sum::<u32>() / 3 >= BRIGHT
                })
            })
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

    fn read(&mut self, cart: &mut Cartridge, addr: u16) -> u8 {
        self.show(cart, addr & 0x3FFF);
        self.read_shown(cart, addr & 0x3FFF)
    }

    /// The first of a read's two dots: the address.
    #[inline]
    fn show(&mut self, cart: &mut Cartridge, addr: u16) {
        self.last_read = self.dots;
        cart.ppu_address(addr, self.dots);
    }

    /// The second: the data.
    #[inline]
    fn read_shown(&mut self, cart: &mut Cartridge, addr: u16) -> u8 {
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
                if !self.overflow_known() {
                    self.search_sprites();
                }
                let mut v = self.status;
                // Only the vblank flag is held from the start of the read:
                // the others can still go before its end.
                if self.scanline == self.pre_render && self.dot == 1 {
                    v &= !0x60;
                }
                self.status &= !0x80;
                self.w = false;
                if self.scanline == self.vblank_line && self.dot == 1 {
                    self.miss_vblank = true;
                }
                match self.vs.and_then(Vs::id) {
                    Some(id) => (0xFF, v & 0xE0 | id),
                    None => (0xE0, v),
                }
            }
            4 => (0xFF, self.read_oam()),
            7 => {
                let addr = self.v & 0x3FFF;
                let drawing = self.drawing();
                let read = if addr >= 0x3F00 {
                    // Palette reads come at once; the buffer gets the
                    // nametable byte underneath.
                    if !drawing {
                        self.read_buffer = self.read(cart, addr - 0x1000);
                    }
                    let gray = self.shade().0;
                    (0x3F, self.palette[Self::palette_index(addr)] & gray)
                } else {
                    let v = self.read_buffer;
                    if !drawing {
                        self.read_buffer = self.read(cart, addr);
                    }
                    (0xFF, v)
                };
                if drawing {
                    self.data_in = DATA_DELAY;
                } else {
                    self.increment_v();
                    self.show_v(cart);
                }
                read
            }
            _ => (0, 0),
        };
        self.drive_latch(driven, v);
        self.latch
    }

    pub fn set_vs(&mut self, vs: Option<Vs>) {
        self.vs = vs;
        if let Some(vs) = vs {
            self.colors = crate::palette::arcade(vs.colors());
        }
    }

    pub fn write_register(&mut self, cart: &mut Cartridge, reg: u16, v: u8) {
        self.drive_latch(0xFF, v);
        let swap = reg & 6 == 0 && self.vs.is_some_and(Vs::swapped);
        match reg & 7 ^ swap as u16 {
            0 => {
                // The sprites' size matters to it.
                if (self.ctrl ^ v) & 0x20 != 0 {
                    self.search_sprites();
                }
                self.ctrl = v;
                cart.ppu_control(v);
                self.t = (self.t & 0xF3FF) | ((v as u16 & 3) << 10);
            }
            1 => {
                self.mask = v;
                self.mask_in = if self.rendering() != self.on {
                    MASK_DELAY
                } else {
                    0
                };
            }
            3 => {
                self.search_sprites();
                self.oam_addr = v;
            }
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
                    if self.drawing() {
                        (self.v_in, self.next_v) = (V_DELAY, self.t);
                    } else {
                        self.v = self.t;
                        self.show_v(cart);
                    }
                }
                self.w = !self.w;
            }
            7 => {
                let addr = self.v;
                self.write(cart, addr, v);
                if self.drawing() {
                    self.increment_x();
                    self.increment_y();
                } else {
                    self.increment_v();
                }
                self.show_v(cart);
            }
            _ => {}
        }
    }

    fn drawing(&self) -> bool {
        self.on && (self.scanline < 240 || self.scanline == self.pre_render)
    }

    /// What a CPU read of 0x2004 sees.
    fn read_oam(&mut self) -> u8 {
        if !self.drawing() {
            return self.oam[self.oam_addr as usize];
        }
        self.search_sprites();
        match self.dot {
            2..=65 => 0xFF,
            66..=321 => self.oam_out,
            _ => self.oam2[self.oam2_addr as usize],
        }
    }

    /// OAM DMA's writes go through 0x2004.
    pub fn write_oam(&mut self, v: u8) {
        if self.drawing() {
            // Nothing is written, and the address moves on by a sprite.
            self.search_sprites();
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

    /// A tile's pixels go in below those being drawn.
    fn load_shifters(&mut self) {
        self.shift_lo = (self.shift_lo & 0xFF00) | self.pattern_lo as u16;
        self.shift_hi = (self.shift_hi & 0xFF00) | self.pattern_hi as u16;
        let fill = |bit: bool| if bit { 0xFF } else { 0x00 };
        self.shift_attr_lo = (self.shift_attr_lo & 0xFF00) | fill(self.attr & 1 != 0);
        self.shift_attr_hi = (self.shift_attr_hi & 0xFF00) | fill(self.attr & 2 != 0);
    }

    /// With no tile loaded in time, ones come in behind the high plane, and
    /// the last tile's palette goes on.
    fn shift(&mut self) {
        self.shift_lo <<= 1;
        self.shift_hi = self.shift_hi << 1 | 1;
        self.shift_attr_lo = self.shift_attr_lo << 1 | self.shift_attr_lo & 1;
        self.shift_attr_hi = self.shift_attr_hi << 1 | self.shift_attr_hi & 1;
    }

    fn tile_address(&self) -> u16 {
        0x2000 | (self.v & 0x0FFF)
    }

    fn attr_address(&self) -> u16 {
        let v = self.v;
        0x23C0 | (v & 0x0C00) | ((v >> 4) & 0x38) | ((v >> 2) & 0x07)
    }

    fn set_attr(&mut self, byte: u8) {
        self.attr = byte >> (self.v >> 4 & 4 | self.v & 2) & 3;
    }

    fn pattern_address(&self) -> u16 {
        self.background_table() + self.tile as u16 * 16 + ((self.v >> 12) & 7)
    }

    /// What the current dot's read is of, from dot 1 on, while drawing: two
    /// dots for each, the first for the address and the second for the data.
    #[inline]
    fn fetch_address(&self) -> u16 {
        let sprites = (257..=320).contains(&self.dot);
        match (self.dot - 1) & 6 {
            _ if self.dot > 336 => self.tile_address(),
            0 => self.tile_address(),
            2 if sprites => self.tile_address(),
            2 => self.attr_address(),
            n => {
                let row = if sprites {
                    let slot = (self.dot as usize - 257) / 8;
                    self.sprite_row(self.sprites[slot].attr).0
                } else {
                    self.pattern_address()
                };
                row + (n & 2) * 4
            }
        }
    }

    /// One dot of the reads.
    #[inline]
    fn fetch(&mut self, cart: &mut Cartridge, buffer: bool) {
        let addr = self.fetch_address();
        let dot = self.dot;
        if dot & 1 == 1 {
            self.show(cart, addr);
            if buffer {
                // The address is being set and data read at once, on the
                // same pins: what was on them stays.
                self.low = self.data;
                self.data = self.read_shown(cart, addr & 0x3F00 | self.low as u16);
                self.read_buffer = self.data;
            } else {
                self.low = addr as u8;
            }
            return;
        }
        let v = self.read_shown(cart, addr & 0x3F00 | self.low as u16);
        self.data = v;
        if buffer {
            self.read_buffer = v;
        }
        if dot > 336 {
            return;
        }
        if (257..=320).contains(&dot) {
            let slot = (dot as usize - 257) / 8;
            let shown = self.sprite_row(self.sprites[slot].attr).1;
            let v = if shown { v } else { 0 };
            match dot & 7 {
                6 => self.sprites[slot].set(false, v),
                0 => self.sprites[slot].set(true, v),
                _ => {}
            }
            return;
        }
        match dot & 7 {
            2 => self.tile = v,
            4 => self.set_attr(v),
            6 => self.pattern_lo = v,
            _ => self.pattern_hi = v,
        }
    }

    fn background_table(&self) -> u16 {
        if self.ctrl & 0x10 != 0 { 0x1000 } else { 0 }
    }

    fn sprite_height(&self) -> u16 {
        if self.ctrl & 0x20 != 0 { 16 } else { 8 }
    }

    /// Dot 257: back to the line's left, and the sprites drawn are replaced.
    fn start_sprites(&mut self, cart: &Cartridge, visible: bool) {
        self.v = (self.v & !0x041F) | (self.t & 0x041F);
        self.unsettle_sprites(WIDTH as u16);
        self.sprite_count = 8;
        if visible && !self.sprite_limit {
            self.find_more_sprites(cart);
        }
    }

    fn copy_vertical(&mut self) {
        self.v = (self.v & !0x7BE0) | (self.t & 0x7BE0);
    }

    /// The line, as sprites are looked for: eight bits of it.
    fn sprite_line_number(&self) -> u8 {
        self.scanline as u8
    }

    fn on_line(&self, y: u8) -> bool {
        let line = self.sprite_line_number();
        line >= y && ((line - y) as u16) < self.sprite_height()
    }

    /// Where the row of the sprite being fetched is, and if it's on the line.
    fn sprite_row(&self, attr: u8) -> (u16, bool) {
        let (y, tile) = (self.fetch_y, self.fetch_tile);
        (self.row_address(y, tile, attr), self.on_line(y))
    }

    fn row_address(&self, y: u8, tile: u8, attr: u8) -> u16 {
        let height = self.sprite_height();
        let mut row = self.sprite_line_number().wrapping_sub(y) as u16 & (height - 1);
        if attr & 0x80 != 0 {
            row = height - 1 - row;
        }
        let tile = tile as u16;
        if height == 16 {
            (tile & 1) * 0x1000 + (tile & 0xFE) * 16 + (row & 8) * 2 + (row & 7)
        } else {
            ((self.ctrl as u16 & 0x08) << 9) + tile * 16 + row
        }
    }

    /// Those the sprite limit leaves out. They come from nowhere the hardware
    /// knows, so the board doesn't see them.
    fn find_more_sprites(&mut self, cart: &Cartridge) {
        let mut found = 0;
        for n in 0..64 {
            let [y, tile, attr, x] = self.oam.as_chunks::<4>().0[n];
            if !self.on_line(y) {
                continue;
            }
            found += 1;
            if found > 8 {
                let addr = self.row_address(y, tile, attr);
                let mut s = LineSprite {
                    x,
                    attr,
                    active: true,
                    ..Default::default()
                };
                s.set(false, cart.chr_peek(addr));
                s.set(true, cart.chr_peek(addr + 8));
                self.sprites[self.sprite_count] = s;
                self.sprite_count += 1;
            }
        }
    }

    // ----- the search for the next line's sprites ----------------------------------

    /// Bring the search up to the current dot.
    fn search_sprites(&mut self) {
        self.few_sprites = false;
        let to = self.dot.min(257);
        if self.drawing() {
            if self.search <= 1 && to == 257 {
                self.search_line();
            }
            while self.search < to {
                self.search_dot(self.search);
                self.search += 1;
            }
        }
        self.search = self.dot;
    }

    /// The search can't change the overflow flag any more on this line. Games
    /// that wait for the first sprite's flag read it over and over.
    fn overflow_known(&mut self) -> bool {
        if !self.few_sprites {
            self.few_sprites = !self.drawing()
                || self.status & 0x20 != 0
                || self.scanline == self.pre_render
                || self.search >= 257
                || self.search <= 1
                    && self.oam_addr == 0
                    && !self.oam2_full
                    // After eight, it goes on looking, in the wrong places.
                    && self.all_on_line().count_ones() < 8;
        }
        self.few_sprites
    }

    /// A bit for each sprite on the line.
    fn all_on_line(&self) -> u64 {
        let (line, height) = (self.scanline as u8, self.sprite_height() as u8);
        let mut hits = [0; 64];
        for (hit, s) in hits.iter_mut().zip(self.oam.as_chunks::<4>().0) {
            *hit = (line >= s[0]) as u8 & (line.wrapping_sub(s[0]) < height) as u8;
        }
        // Eight bytes of 0 or 1 to eight bits.
        let bits = |b: &[u8; 8]| u64::from_le_bytes(*b).wrapping_mul(0x0102_0408_1020_4080) >> 56;
        let bytes = hits.as_chunks::<8>().0.iter().rev();
        bytes.fold(0, |all, b| all << 8 | bits(b))
    }

    /// As much of a whole line as goes the usual way: all of it, unless there
    /// are eight sprites on it.
    fn search_line(&mut self) {
        if self.oam2_full || self.oam_addr != 0 || self.scanline == self.pre_render {
            return;
        }
        let mut on_line = self.all_on_line();
        let sprites = self.oam.as_chunks::<4>().0;
        self.zero_next = on_line & 1 != 0;
        let last = on_line >> 63 != 0;
        self.oam2 = [0xFF; 32];
        self.copying = 0;
        let mut found = 0;
        while on_line != 0 {
            let n = on_line.trailing_zeros() as usize;
            on_line &= on_line - 1;
            self.oam2[found * 4..][..4].copy_from_slice(&sprites[n]);
            found += 1;
            if found == 8 {
                self.oam2_addr = 0;
                self.oam2_full = true;
                self.oam_addr = (n as u8 + 1).wrapping_mul(4);
                self.searched = n == 63;
                self.search = 65 + 2 * (n as u16 + 1 + 8 * 3);
                return;
            }
        }
        // The last Y looked at was copied too, on the line or not.
        if !last {
            self.oam2[found * 4] = sprites[63][0];
        }
        self.oam_addr = ((96 - (64 + found * 3)) * 4) as u8;
        self.searched = true;
        self.oam_out = self.oam2[found * 4];
        self.oam2_addr = 0;
        self.search = 257;
    }

    /// One dot of it. From 65 on each byte takes two: one to read it, and one
    /// to copy it, or to read the second memory if there's no copying.
    fn search_dot(&mut self, dot: u16) {
        let at = self.oam2_addr as usize;
        if dot == 0 {
            return;
        }
        if dot <= 64 {
            if dot & 1 == 0 {
                self.oam2[at] = 0xFF;
                if !self.oam2_full {
                    self.oam2_addr = (self.oam2_addr + 1) & 31;
                }
            }
            if dot == 64 {
                self.oam2_addr = 0;
                self.oam2_full = false;
            }
            return;
        }
        if dot == 65 {
            self.copying = 0;
            self.searched = false;
        }
        if dot & 1 == 1 {
            self.oam_out = self.oam[self.oam_addr as usize];
            return;
        }
        if self.scanline != self.pre_render {
            self.search_step(dot, at);
        }
        if dot == 256 {
            self.oam2_addr = 0;
            self.oam2_full = false;
        }
    }

    fn search_step(&mut self, dot: u16, at: usize) {
        let byte = self.oam_out;
        let on_line = self.on_line(byte);
        let addr = self.oam_addr;
        let next_sprite = addr.wrapping_add(4) & 0xFC;
        if dot == 66 {
            self.zero_next = on_line;
        }
        if self.searched {
            self.oam_out = self.oam2[at];
            self.oam_addr = next_sprite;
            return;
        }
        if self.oam2_full {
            self.oam_out = self.oam2[at];
        } else {
            self.oam2[at] = byte;
        }
        let first = self.copying == 0;
        self.oam_addr = if first && !on_line {
            if self.oam2_full {
                // The hardware's bug: the byte in the sprite moves on too.
                next_sprite | addr.wrapping_add(1) & 3
            } else {
                next_sprite
            }
        } else if self.copying == 3 && !on_line {
            addr.wrapping_add(1) & 0xFC
        } else {
            addr.wrapping_add(1)
        };
        if addr >= 0xFC && self.oam_addr < 4 {
            self.searched = true;
        }
        if first && !on_line {
            return;
        }
        if self.oam2_full {
            self.status |= 0x20;
            self.searched |= self.copying == 3;
        } else {
            self.oam2_addr = (self.oam2_addr + 1) & 31;
            self.oam2_full = self.oam2_addr == 0;
        }
        self.copying = (self.copying + 1) & 3;
    }

    /// Dots 257 to 320: a sprite's four bytes come out of the second memory
    /// in the first four of its eight dots.
    fn take_sprite(&mut self) {
        let at = self.dot as usize - 257;
        let sprite = &mut self.sprites[at / 8];
        let byte = self.oam2[self.oam2_addr as usize];
        self.oam_out = byte;
        match at % 8 {
            0 => {
                self.fetch_y = byte;
                sprite.zero = at == 0 && self.zero_next;
            }
            1 => self.fetch_tile = byte,
            2 => sprite.attr = byte,
            _ => sprite.x = byte,
        }
        if matches!(at % 8, 0..=2 | 7) && !self.oam2_full {
            self.oam2_addr = (self.oam2_addr + 1) & 31;
            self.oam2_full = self.oam2_addr == 0;
        }
        // Games count on this: a copy into sprite memory after a drawn line
        // starts at its beginning.
        self.oam_addr = 0;
    }

    /// The two sprite memories share their lines, and the pre-render line
    /// starts in the middle of a read of the first, to read the second: a row
    /// is copied over another. Turning drawing on in the middle of the picture
    /// could do the same, but blargg's 5.Emulator, which ran on a console,
    /// needs it not to.
    fn corrupt_oam(&mut self) {
        let (from, to) = (self.oam_addr as usize / 8, self.oam2_addr as usize);
        if from != to {
            self.oam.copy_within(from * 8..from * 8 + 8, to * 8);
            self.oam2[to] = self.oam2[from];
        }
    }

    // ----- the sprites being drawn -------------------------------------------------

    /// From how they were loaded to how the hardware has them, once `done`
    /// pixels of the line are drawn.
    fn unsettle_sprites(&mut self, done: u16) {
        if !std::mem::take(&mut self.plain) {
            return;
        }
        for s in &mut self.sprites[..self.sprite_count] {
            let past = done as i32 - s.x as i32;
            s.active = past > 0;
            if past > 0 {
                s.x = 0;
                s.lo = s.lo.checked_shl(past as u32).unwrap_or(0);
                s.hi = s.hi.checked_shl(past as u32).unwrap_or(0);
            } else {
                s.x -= done as u8;
            }
        }
    }

    /// `n` pixels go by: they count down even with drawing off.
    fn count_sprites(&mut self, n: u16) {
        for s in &mut self.sprites[..self.sprite_count] {
            if !s.active {
                s.active = (s.x as u16) < n;
                s.x = (s.x as u16).saturating_sub(n) as u8;
            }
        }
    }

    fn no_sprites(&self) -> bool {
        self.sprites[..self.sprite_count]
            .iter()
            .all(|s| s.lo | s.hi == 0)
    }

    // ----- pixels ------------------------------------------------------------------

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
                let offset = match self.plain {
                    true => x.wrapping_sub(s.x as u16),
                    false if s.active || self.late => 0,
                    false => 8,
                };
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

    /// What the mask does to colors: the bits kept, and the emphasis.
    fn shade(&self) -> (u8, usize) {
        let gray = if self.mask & 0x01 != 0 { 0x30 } else { 0x3F };
        let mut emphasis = self.mask as usize >> 5;
        if self.tv != Tv::Ntsc {
            // Red and green are swapped.
            emphasis = emphasis & 4 | (emphasis & 1) << 1 | emphasis >> 1 & 1;
        }
        (gray, emphasis << 6)
    }

    /// With rendering off: the backdrop, or the palette entry v points at.
    fn backdrop(&self) -> u8 {
        if self.v & 0x3F00 == 0x3F00 {
            self.palette[Self::palette_index(self.v)]
        } else {
            self.palette[0]
        }
    }

    fn put_pixel(&mut self, x: u16, color: u8) {
        let (gray, emphasis) = self.shade();
        let index = emphasis | (color & gray) as usize;
        let rgba = self.colors[index];
        let i = (self.scanline as usize * WIDTH as usize + x as usize) * 4;
        self.frame.pixels[i..i + 4].copy_from_slice(&rgba);
    }

    // ----- many dots at once ------------------------------------------------------

    /// How many dots can go by before anything but the PPU itself could
    /// notice that they haven't been run: vblank beginning, or a board that
    /// watches the PPU's bus asking for an interrupt. At least one.
    pub fn quiet_dots(&self, cart: &Cartridge) -> u32 {
        if self.busy() {
            return 1;
        }
        let line = DOTS_PER_LINE as u32;
        let at = self.scanline as u32 * line + self.dot as u32;
        let vblank = self.vblank_line as u32 * line + 2;
        // From vblank to the end of the frame, whose last dot may be left
        // out. What happens there shows only through registers.
        let end = self.pre_render as u32 * line + 339;
        let mut dots = if at < vblank {
            vblank - at
        } else {
            end.saturating_sub(at)
        };
        if cart.fetches() {
            dots = dots.min(self.steady_dots(at));
        }
        dots.min(cart.quiet_dots(self.drawing())).max(1)
    }

    /// For a board that notices the PPU's reads starting and stopping: the
    /// dots until they could.
    fn steady_dots(&self, at: u32) -> u32 {
        let line = DOTS_PER_LINE as u32;
        if !self.drawing() {
            let pre = self.pre_render as u32 * line;
            // With drawing off only a register can start it.
            return if at < pre { pre - at } else { u32::MAX };
        }
        if self.tv == Tv::Pal {
            // The board counts CPU cycles, which PAL's dots don't line up with.
            1
        } else if self.scanline == self.pre_render {
            line - self.dot as u32
        } else {
            (239 * line + 338).saturating_sub(at)
        }
    }

    /// How many dots ago the PPU last read.
    pub fn dots_since_read(&self) -> u64 {
        self.dots.wrapping_sub(self.last_read)
    }

    /// Run `n` dots: as many calls of [`Self::tick`], but whole tiles and
    /// empty stretches go in one step.
    pub fn run(&mut self, cart: &mut Cartridge, mut n: u32) {
        while n > 0 {
            let left = n.min(DOTS_PER_LINE as u32) as u16;
            let done = self.run_some(cart, left);
            n -= done as u32;
        }
    }

    /// Runs at least one dot, and at most `left`. Returns how many.
    #[inline]
    fn run_some(&mut self, cart: &mut Cartridge, left: u16) -> u16 {
        let dot = self.dot;
        let visible = self.scanline < 240;
        let pre = self.scanline == self.pre_render;
        if self.busy() {
            self.tick(cart);
            return 1;
        }
        if (visible || pre) && self.on {
            let tiles = (1..=256).contains(&dot) || (321..=336).contains(&dot);
            if tiles && !(pre && dot == 1) {
                let draw = visible && dot < 257;
                if !draw || self.plain || (!self.late && self.no_sprites()) {
                    // To the end of the tile, if there's that much to run.
                    let rest = 8 - ((dot - 1) & 7);
                    if rest == 8 && left >= 8 {
                        self.run_tile(cart, draw);
                        return 8;
                    }
                    let n = left.min(rest);
                    self.run_part(cart, n, draw);
                    return n;
                }
            }
            if dot == 337 && left >= 4 && !pre {
                self.end_line(cart);
                return 4;
            }
            if dot == 0 {
                self.skip(1);
                return 1;
            }
            if (257..=320).contains(&dot) && (dot - 257) & 7 == 0 && left >= 8 {
                let slot = (dot as usize - 257) / 8;
                if slot == 0 {
                    self.search_sprites();
                }
                // The sprites found come out in order.
                if self.oam2_addr as usize == slot * 4 && !self.oam2_full {
                    if slot == 0 && left >= 64 {
                        self.run_sprite_fetches(cart, visible);
                        return 64;
                    }
                    self.fetch_sprite(cart, slot, visible);
                    return 8;
                }
            }
        } else if visible {
            let n = left.min(DOTS_PER_LINE - dot);
            self.fill_backdrop(dot, dot + n);
            let drawn = (dot + n).min(257).saturating_sub(dot.max(1));
            self.count_sprites(drawn);
            self.skip(n);
            return n;
        } else {
            // The dots where something happens, and the end of the line.
            let next = [1, if pre { 339 } else { 1 }, DOTS_PER_LINE]
                .into_iter()
                .find(|&d| d >= dot)
                .unwrap_or(DOTS_PER_LINE);
            if next > dot {
                let n = left.min(next - dot);
                self.skip(n);
                return n;
            }
        }
        self.tick(cart);
        1
    }

    /// Dots that change nothing.
    fn skip(&mut self, n: u16) {
        self.dots += n as u64;
        self.dot += n;
        self.wrap_line();
    }

    /// Eight dots of background fetches, from the first of a tile's, and
    /// the pixels they draw.
    fn run_tile(&mut self, cart: &mut Cartridge, draw: bool) {
        let start = self.dots + 1;
        if draw {
            self.draw_tile();
            if !self.plain {
                self.count_sprites(8);
            }
        }
        if cart.plain_chr() {
            self.read_tile(cart, start);
        } else {
            self.fetch_whole_tile(cart, start);
        }
        self.shift_lo <<= 8;
        self.shift_hi <<= 8;
        self.shift_attr_lo <<= 8;
        self.shift_attr_hi <<= 8;
        self.load_shifters();
        self.dots = start + 7;
        self.increment_x();
        if self.dot == 249 {
            self.increment_y();
        }
        self.dot += 8;
    }

    /// `n` dots of a tile's eight, from any of them, to its end at most.
    #[inline(never)]
    fn run_part(&mut self, cart: &mut Cartridge, n: u16, draw: bool) {
        self.starting = false;
        if draw {
            self.draw_part(n as usize);
            if !self.plain {
                self.count_sprites(n);
            }
        }
        for _ in 0..n {
            self.dots += 1;
            self.fetch(cart, false);
            self.shift();
            self.dot += 1;
        }
        let last = self.dot - 1;
        if last & 7 == 0 {
            self.load_shifters();
            self.increment_x();
        }
        if last == 256 {
            self.increment_y();
        }
    }

    /// The same reads as [`Self::fetch_whole_tile`], of boards that don't
    /// mind them. One that watches the address lines sees them change twice.
    fn read_tile(&mut self, cart: &mut Cartridge, start: u64) {
        let v = self.v;
        let table = 8 + (v >> 10 & 3) as usize;
        cart.ppu_address(0x2000, start);
        self.tile = cart.window(table, v);
        self.set_attr(cart.window(table, 0x3C0 | v >> 4 & 0x38 | v >> 2 & 7));
        let row = self.pattern_address();
        cart.ppu_address(row, start + 4);
        [self.pattern_lo, self.pattern_hi] = cart.tile_row(row);
        self.low = row as u8 + 8;
        self.data = self.pattern_hi;
        self.last_read = start + 6;
    }

    fn fetch_whole_tile(&mut self, cart: &mut Cartridge, start: u64) {
        self.dots = start;
        self.tile = self.read(cart, self.tile_address());
        self.dots = start + 2;
        let attr = self.read(cart, self.attr_address());
        self.set_attr(attr);
        self.dots = start + 4;
        let row = self.pattern_address();
        self.pattern_lo = self.read(cart, row);
        self.dots = start + 6;
        self.pattern_hi = self.read(cart, row + 8);
        self.low = row as u8 + 8;
        self.data = self.pattern_hi;
    }

    /// The eight pixels from the current dot on.
    #[inline(never)]
    fn draw_tile(&mut self) {
        self.draw_part(8);
    }

    /// The `n` pixels from the current dot on, all in one tile.
    #[inline(always)]
    fn draw_part(&mut self, n: usize) {
        let x = self.dot as usize - 1;
        let edge = x < 8;
        // A byte a pixel: the palette and color, 0 to 15.
        let mut bg = 0;
        if self.mask & 0x08 != 0 && !(edge && self.mask & 0x02 == 0) {
            let plane = |shifter: u16| SPREAD[(shifter << self.fine_x >> 8) as usize];
            bg = plane(self.shift_lo)
                | plane(self.shift_hi) << 1
                | plane(self.shift_attr_lo) << 2
                | plane(self.shift_attr_hi) << 3;
        }
        let mut sprites = 0;
        if self.plain && self.mask & 0x10 != 0 && !(edge && self.mask & 0x04 == 0) {
            if !self.line_ready {
                self.lay_out_sprites();
            }
            if !self.line_empty {
                let mut bytes = [0; 8];
                bytes[..n].copy_from_slice(&self.sprite_line[x..x + n]);
                sprites = u64::from_le_bytes(bytes);
            }
        }
        let (gray, emphasis) = self.shade();
        let i = (self.scanline as usize * WIDTH as usize + x) * 4;
        let row = self.frame.pixels[i..i + n * 4].as_chunks_mut::<4>().0;
        for (k, out) in row.iter_mut().enumerate() {
            let mut entry = (bg >> (k * 8)) as u8;
            let opaque = entry & 3 != 0;
            if !opaque {
                entry = 0;
            }
            let s = (sprites >> (k * 8)) as u8;
            if s != 0 {
                if opaque && s & SPRITE_ZERO != 0 && x + k != 255 {
                    self.status |= 0x40;
                }
                if !opaque || s & SPRITE_BEHIND == 0 {
                    entry = s & 0x1F;
                }
            }
            let color = self.palette[entry as usize & 0x1F] & gray;
            *out = self.colors[(emphasis | color as usize) & 0x1FF];
        }
    }

    /// The line's sprite pixels, the frontmost at each place.
    fn lay_out_sprites(&mut self) {
        self.line_ready = true;
        self.line_empty = self.no_sprites();
        if self.line_empty {
            return;
        }
        self.sprite_line = [0; WIDTH as usize];
        for s in &self.sprites[..self.sprite_count] {
            let flags = 0x10
                | (s.attr & 3) << 2
                | if s.attr & 0x20 != 0 { SPRITE_BEHIND } else { 0 }
                | if s.zero { SPRITE_ZERO } else { 0 };
            for (k, out) in self.sprite_line[s.x as usize..]
                .iter_mut()
                .take(8)
                .enumerate()
            {
                let color = (s.hi >> (7 - k) & 1) << 1 | s.lo >> (7 - k) & 1;
                if color != 0 && *out == 0 {
                    *out = flags | color;
                }
            }
        }
    }

    /// Dots 257 to 320, while drawing, with the second sprite memory read from
    /// its beginning.
    fn run_sprite_fetches(&mut self, cart: &mut Cartridge, visible: bool) {
        for slot in 0..8 {
            self.fetch_sprite(cart, slot, visible);
        }
    }

    /// The eight dots that fetch one of the next line's sprites, from 257 on.
    fn fetch_sprite(&mut self, cart: &mut Cartridge, slot: usize, visible: bool) {
        let at = self.dots + 1;
        // The first address goes out before the dot's copy into `v`.
        let shown = self.tile_address();
        if slot == 0 {
            self.start_sprites(cart, visible);
        }
        // Dots 280 to 304 of the line before the first all copy the same.
        if !visible && (3..=5).contains(&slot) {
            self.copy_vertical();
        }
        let [y, tile, attr, x] = self.oam2.as_chunks::<4>().0[slot];
        (self.fetch_y, self.fetch_tile) = (y, tile);
        let nametable = self.tile_address();
        self.dots = at;
        self.show(cart, shown);
        self.read_shown(cart, nametable & 0x3F00 | shown & 0xFF);
        self.dots = at + 2;
        self.read(cart, nametable);
        let (row, on_line) = self.sprite_row(attr);
        self.dots = at + 4;
        let lo = self.read(cart, row);
        self.dots = at + 6;
        let hi = self.read(cart, row + 8);
        self.low = row as u8 + 8;
        self.data = hi;
        let s = &mut self.sprites[slot];
        (s.x, s.attr) = (x, attr);
        s.zero = slot == 0 && self.zero_next;
        s.set(false, if on_line { lo } else { 0 });
        s.set(true, if on_line { hi } else { 0 });
        if !visible && (2..=5).contains(&slot) {
            self.copy_vertical();
        }
        self.oam_addr = 0;
        self.oam_out = x;
        self.oam2_addr = (slot as u8 * 4 + 4) & 31;
        self.oam2_full = slot == 7;
        self.dot += 8;
        self.dots = at + 7;
    }

    /// The sprites just loaded start counting down.
    fn ready_sprites(&mut self) {
        self.oam2_addr = 0;
        self.oam2_full = false;
        for s in &mut self.sprites[..self.sprite_count] {
            s.active = false;
        }
        self.plain = true;
        self.line_ready = false;
    }

    /// Dots 337 to 340, while drawing: two more nametable bytes, which go
    /// nowhere.
    fn end_line(&mut self, cart: &mut Cartridge) {
        let start = self.dots + 1;
        let addr = self.tile_address();
        self.dots = start;
        self.read(cart, addr);
        self.dots = start + 2;
        self.data = self.read(cart, addr);
        self.low = addr as u8;
        self.ready_sprites();
        self.dots = start + 3;
        self.dot = DOTS_PER_LINE;
        self.wrap_line();
    }

    /// What shows while nothing's drawn, for dots `from` up to `to`.
    fn fill_backdrop(&mut self, from: u16, to: u16) {
        let (from, to) = (from.max(1) as usize - 1, to.clamp(1, 257) as usize - 1);
        if from >= to {
            return;
        }
        let (gray, emphasis) = self.shade();
        let color = self.colors[emphasis | (self.backdrop() & gray) as usize];
        let line = self.scanline as usize * WIDTH as usize * 4;
        for out in self.frame.pixels[line + from * 4..line + to * 4]
            .as_chunks_mut::<4>()
            .0
        {
            *out = color;
        }
    }

    /// Something a register started is still to happen.
    fn busy(&self) -> bool {
        self.mask_in | self.v_in | self.data_in != 0
    }

    /// What the registers started some dots ago happens. Returns whether the
    /// read buffer is filled on this dot.
    fn take_effect(&mut self, cart: &mut Cartridge) -> bool {
        let now = |left: &mut u8| {
            let last = *left == 1;
            *left = left.saturating_sub(1);
            last
        };
        if now(&mut self.mask_in) {
            self.search_sprites();
            if self.on {
                let done = if self.dot > 338 {
                    0
                } else {
                    self.dot.clamp(1, 257) - 1
                };
                self.unsettle_sprites(done);
            }
            self.on = self.rendering();
        }
        if now(&mut self.v_in) {
            self.v = self.next_v;
            self.show_v(cart);
        }
        now(&mut self.data_in)
    }

    /// Advance one dot.
    fn tick(&mut self, cart: &mut Cartridge) {
        self.dots += 1;
        let buffer = self.busy() && self.take_effect(cart);
        let visible = self.scanline < 240;
        let pre = self.scanline == self.pre_render;
        let dot = self.dot;
        let on = self.on && (visible || pre);
        if on && dot > 0 {
            if std::mem::take(&mut self.starting) && dot == 1 {
                self.corrupt_oam();
            }
            if dot == 257 {
                self.search_sprites();
            }
            self.fetch(cart, buffer);
            if dot == 257 {
                self.start_sprites(cart, visible);
            }
            if (257..=320).contains(&dot) {
                self.take_sprite();
            }
            if pre && (280..=304).contains(&dot) {
                self.copy_vertical();
            }
            if dot == 339 {
                self.ready_sprites();
            }
        } else if buffer {
            self.read_buffer = self.read(
                cart,
                self.v
                    & if self.v & 0x3F00 == 0x3F00 {
                        0x2FFF
                    } else {
                        0x3FFF
                    },
            );
        }
        if visible && (1..=256).contains(&dot) {
            if !self.plain {
                self.count_sprites(1);
            }
            if on {
                self.render_pixel();
                if !self.plain {
                    for s in &mut self.sprites[..self.sprite_count] {
                        if s.active || self.late {
                            s.lo <<= 1;
                            s.hi <<= 1;
                        }
                    }
                }
            } else {
                self.put_pixel(dot - 1, self.backdrop());
            }
            self.late = false;
        }
        if on && ((1..=256).contains(&dot) || (321..=336).contains(&dot)) {
            self.shift();
            if dot & 7 == 0 {
                self.load_shifters();
                self.increment_x();
            }
            if dot == 256 {
                self.increment_y();
            }
        }
        if buffer {
            if on {
                self.increment_x();
                self.increment_y();
            } else {
                self.increment_v();
                self.show_v(cart);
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
        // It looks a dot ahead of the rest at whether that's on.
        let on = if self.mask_in == 1 {
            self.rendering()
        } else {
            self.on
        };
        if self.tv == Tv::Ntsc && pre && dot == 339 && self.odd_frame && on {
            self.dot = 340;
            if !self.no_sprites() {
                self.unsettle_sprites(0);
                self.late = true;
            }
        }
        self.dot += 1;
        self.wrap_line();
    }

    fn wrap_line(&mut self) {
        if self.dot == DOTS_PER_LINE {
            self.dot = 0;
            self.search = 0;
            self.few_sprites = false;
            self.scanline += 1;
            self.starting = self.scanline == self.pre_render;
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
        for v in [
            self.tile,
            self.attr,
            self.pattern_lo,
            self.pattern_hi,
            self.mask_in,
            self.v_in,
            self.data_in,
            self.low,
            self.data,
            self.oam2_addr,
            self.oam_out,
            self.copying,
            self.fetch_y,
            self.fetch_tile,
        ] {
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
            for v in [s.x, s.lo, s.hi, s.attr] {
                w.u8(v);
            }
            w.bool(s.zero);
            w.bool(s.active);
        }
        w.bool(self.miss_vblank);
        w.u64(self.frames);
        w.u64(self.dots);
        w.bytes(&self.oam2);
        w.u16(self.next_v);
        w.u16(self.search);
        for v in [
            self.on,
            self.plain,
            self.late,
            self.oam2_full,
            self.searched,
            self.zero_next,
            self.starting,
        ] {
            w.bool(v);
        }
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
            &mut self.mask_in,
            &mut self.v_in,
            &mut self.data_in,
            &mut self.low,
            &mut self.data,
            &mut self.oam2_addr,
            &mut self.oam_out,
            &mut self.copying,
            &mut self.fetch_y,
            &mut self.fetch_tile,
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
        self.sprite_count = (r.u8()? as usize).clamp(8, 64);
        self.line_ready = false;
        for s in &mut self.sprites[..self.sprite_count] {
            for v in [&mut s.x, &mut s.lo, &mut s.hi, &mut s.attr] {
                *v = r.u8()?;
            }
            s.zero = r.bool()?;
            s.active = r.bool()?;
        }
        self.miss_vblank = r.bool()?;
        self.frames = r.u64()?;
        self.dots = r.u64()?;
        self.last_read = 0;
        r.bytes_into(&mut self.oam2)?;
        self.oam2_addr &= 31;
        self.next_v = r.u16()?;
        self.search = r.u16()?;
        self.few_sprites = false;
        for v in [
            &mut self.on,
            &mut self.plain,
            &mut self.late,
            &mut self.oam2_full,
            &mut self.searched,
            &mut self.zero_next,
            &mut self.starting,
        ] {
            *v = r.bool()?;
        }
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
        ppu.run(&mut c, 8);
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

    #[test]
    fn a_whole_line_of_sprite_search_matches_dot_by_dot() {
        let mut c = cart();
        let mut seed = 7u32;
        for turn in 0..3000 {
            let mut ppus = [Ppu::new(Tv::Ntsc), Ppu::new(Tv::Ntsc)];
            for at in 0..256 {
                seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                let v = (seed >> 24) as u8;
                // From few sprites on the line to many.
                let v = if at % 4 == 0 { v >> (turn % 4) } else { v };
                ppus.iter_mut().for_each(|p| p.oam[at] = v);
            }
            for p in &mut ppus {
                (p.on, p.mask, p.scanline) = (true, 0x18, 20);
            }
            let [a, b] = &mut ppus;
            for _ in 0..257 {
                a.tick(&mut c);
                b.tick(&mut c);
                b.search_sprites();
                // Half the time, a game waits for a flag from some dot on.
                if turn % 8 >= 4 && a.dot > turn / 8 {
                    if !a.overflow_known() {
                        a.search_sprites();
                    }
                    assert_eq!(a.status, b.status, "turn {turn}, dot {}", a.dot);
                }
            }
            a.search_sprites();
            let state = |p: &Ppu| {
                (
                    p.oam2,
                    p.oam_addr,
                    p.oam_out,
                    p.status,
                    p.zero_next,
                    p.copying,
                    p.searched,
                )
            };
            assert_eq!(state(a), state(b), "turn {turn}");
        }
    }

    #[test]
    fn many_dots_at_once_match_one_at_a_time() {
        for tv in [Tv::Ntsc, Tv::Pal, Tv::Dendy] {
            let (mut ca, mut cb) = (cart(), cart());
            let (mut a, mut b) = (Ppu::new(tv), Ppu::new(tv));
            let mut seed = 1u32;
            let mut random = || {
                seed ^= seed << 13;
                seed ^= seed >> 17;
                seed ^= seed << 5;
                seed
            };
            for at in 0..0x3000 {
                let v = random() as u8;
                ca.chr_write(at & 0x1FFF, v);
                cb.chr_write(at & 0x1FFF, v);
                ca.nametable_write(0x2000 | at & 0xFFF, v);
                cb.nametable_write(0x2000 | at & 0xFFF, v);
            }
            for i in 0..32 {
                let v = random() as u8 & 0x3F;
                (a.palette[i], b.palette[i]) = (v, v);
            }
            for i in 0..256 {
                let v = random() as u8;
                (a.oam[i], b.oam[i]) = (v, v);
            }
            for turn in 0..6000 {
                // A register written or read, now and then.
                if turn % 4 == 0 {
                    let (reg, mut v) =
                        ([0, 1, 3, 4, 5, 6, 7][random() as usize % 7], random() as u8);
                    if reg == 1 && random() % 4 != 0 {
                        v |= 0x18;
                    }
                    a.write_register(&mut ca, reg, v);
                    b.write_register(&mut cb, reg, v);
                    let reg = [2, 4, 7][random() as usize % 3];
                    if random() % 3 == 0 {
                        assert_eq!(a.read_register(&mut ca, reg), b.read_register(&mut cb, reg));
                    }
                }
                let n = random() % if turn % 7 == 0 { 3000 } else { 40 };
                a.run(&mut ca, n);
                for _ in 0..n {
                    b.tick(&mut cb);
                }
                let state = |p: &Ppu| {
                    let mut w = StateWriter::new();
                    p.save(&mut w);
                    w.into_bytes()
                };
                assert!(state(&a) == state(&b), "{tv:?}, turn {turn}");
                assert!(a.frame.pixels == b.frame.pixels, "{tv:?}, turn {turn}");
            }
        }
    }
}
