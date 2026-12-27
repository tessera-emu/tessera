//! The picture: the two PPU chips, seen through their registers at
//! `$2100-$213F`.
//!
//! The picture is drawn up to the dot the processor has reached whenever
//! a register is about to change, and at each line's end: a write in the
//! middle of a line takes effect at its dot, and a line nobody touches is
//! drawn in one piece. Pixel `x` of a line is drawn at dot `14 + x` (where
//! bsnes has the registers take effect; the television shows it later).
//! A background's tiles are fetched a column at a time ahead of where
//! they show, with the scroll of that moment (after bsnes), so a write in
//! the middle of a line lands on the tile the chip would land it on.
//! Sprites are found for the line to come while the line before is drawn,
//! one every eight ticks, and their tiles fetched once it is, as the chip
//! does it (after bsnes): with the picture off at a sprite's moment, that
//! sprite is missed.
//!
//! Written from the SNESdev wiki's PPU pages and fullsnes; mode 7's
//! arithmetic and the offset-per-tile lookups follow bsnes (GPL-3.0).

use tessera_core::{StateError, StateReader, StateWriter};

/// The widest picture, in the modes with 512 pixels a line.
pub const WIDTH: usize = 512;
/// The most lines shown: 239 with overscan.
pub const HEIGHT: usize = 239;

/// The tick at which the fetch of the next line's sprites begins, and
/// how far along it is.
const FETCH_AT: u16 = 1080;
const FETCH_WAITING: u8 = 0;
const FETCH_RUNNING: u8 = 1;
const FETCH_DONE: u8 = 2;

/// Columns of tiles fetched for a line: one every 32 ticks.
const COLUMNS: usize = 34;

/// The dot at which a line's first pixel is drawn.
const FIRST_DOT: u16 = 14;

const SRC_OBJ: u8 = 4;
const SRC_BACK: u8 = 5;
/// A sprite in palettes 0-3, which color math leaves alone.
const SRC_OBJ_LOW: u8 = 6;

/// Sprite sizes by OBSEL's top three bits: small, then large.
const OBJ_SIZES: [[(u8, u8); 2]; 8] = [[(8, 8), (16, 16)], [(8, 8), (32, 32)], [(8, 8), (64, 64)], [(16, 16), (32, 32)], [(16, 16), (64, 64)], [(32, 32), (64, 64)], [(16, 32), (32, 64)], [(16, 32), (32, 32)]];

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
struct Bg {
    /// Tilemap: where it starts, in words, and which ways it's doubled.
    map: u16,
    wide: bool,
    tall: bool,
    /// Where its tiles' pictures start, in words.
    tiles: u16,
    big: bool,
    mosaic: bool,
    hofs: u16,
    vofs: u16,
}

/// What a background has at a pixel: a color number within its palette
/// (0 is nothing), the palette, and whether the tile is in front.
#[derive(Debug, Clone, Copy, Default)]
struct Tile {
    /// What it was looked up for: the tile's column and the row's pixel.
    key: u32,
    pixels: [u8; 8],
    palette: u8,
    front: bool,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
struct Window {
    /// For each of BG1-4, sprites and color: window 1 and 2's enable and
    /// invert bits, as the registers have them.
    select: [u8; 6],
    logic: [u8; 6],
    left: [u8; 2],
    right: [u8; 2],
}

#[derive(Clone)]
pub struct Ppu {
    pub vram: Vec<u16>,
    pub cgram: [u16; 256],
    pub oam: [u8; 544],
    /// A 50 Hz console.
    pub pal: bool,

    // $2100
    blank: bool,
    brightness: u8,
    // $2101
    obj_size: u8,
    obj_base: u16,
    obj_gap: u16,
    // $2102-$2104
    oam_reload: u16,
    oam_addr: u16,
    oam_rotate: bool,
    oam_latch: u8,
    // $2105-$2106
    mode: u8,
    bg3_front: bool,
    mosaic_size: u8,
    bg: [Bg; 4],
    /// The backgrounds as the chip saw them when it fetched each column
    /// of tiles of the line being drawn, and how many columns it has
    /// fetched: a tile is fetched a while before it shows, so a write
    /// between the two comes too late for it.
    seen: [[Bg; COLUMNS]; 4],
    seen_count: [u8; 4],
    /// How far into its first tile each background's line starts, as
    /// taken when the line began.
    fine: [u8; 4],
    bg_latch: u8,
    hofs_latch: u8,
    // $2115-$2119
    vram_step: u16,
    vram_on_high: bool,
    vram_remap: u8,
    vram_addr: u16,
    vram_latch: u16,
    // $211A-$2120
    m7_flip_h: bool,
    m7_flip_v: bool,
    m7_repeat: u8,
    m7: [i16; 4],
    m7_x: i16,
    m7_y: i16,
    m7_hofs: i16,
    m7_vofs: i16,
    m7_latch: u8,
    // $2121-$2122
    cg_addr: u8,
    cg_second: bool,
    cg_latch: u8,
    window: Window,
    // $212C-$212F
    main: u8,
    sub: u8,
    main_window: u8,
    sub_window: u8,
    // $2130-$2132
    clip: u8,
    prevent: u8,
    add_sub: bool,
    direct: bool,
    subtract: bool,
    half: bool,
    math: u8,
    fixed: u16,
    // $2133
    pub interlace: bool,
    obj_interlace: bool,
    pub overscan: bool,
    pseudo_hires: bool,
    extbg: bool,

    // $2137, $213C-$213F
    latch_h: u16,
    latch_v: u16,
    latched: bool,
    latch_h_second: bool,
    latch_v_second: bool,
    time_over: bool,
    range_over: bool,
    /// What the chips last drove onto the bus.
    mdr1: u8,
    mdr2: u8,

    /// Which of a frame's two fields this is.
    pub field: bool,
    /// How far along the line being drawn the picture is.
    drawn: usize,
    /// The sprites of the line being drawn: a color number (0 is nothing)
    /// and a priority for each pixel.
    obj_color: [u8; 256],
    obj_prio: [u8; 256],
    /// The search for the next line's sprites: where it starts (the
    /// rotation, as the line began), how many of the 128 have been looked
    /// at, and which were found (a 33rd is counted and not kept).
    obj_first: u8,
    obj_looked: u8,
    obj_found: [u8; 32],
    obj_count: u8,
    /// The fetch of their tiles, from the last found to the first: not
    /// begun, under way or done (`FETCH_*`); the sprite and the tile of
    /// it that are next; the tick that happens at; and the tiles so far.
    obj_stage: u8,
    obj_item: u8,
    obj_column: u8,
    obj_time: u16,
    obj_tiles: u8,
    /// The place in the sprite memory the chip last used, which is where
    /// a read or write goes while the picture is drawn.
    oam_seen: u16,
    /// The lines of each field, as RGBA.
    lines: Vec<u32>,
    /// The picture as it stood when its field ended: what's shown, for
    /// the next field's lines may be drawn before anyone looks.
    shown: Vec<u32>,
    /// The main screen's pixel before the one being drawn, and how it
    /// was mixed (`CARRY_*`): with 512 pixels, the sub screen's pixel is
    /// mixed with these.
    carry_color: u16,
    carry: u8,
    /// Whether any line this frame had 512 pixels.
    hires: bool,
    hires_shown: bool,
    interlace_shown: bool,
    height_shown: usize,
}

impl Ppu {
    /// A line for the debug overlay: how the screen is set.
    pub fn describe(&self) -> String {
        format!("ppu: mode {}, {}, layers {:05b} main {:05b} sub", self.mode, if self.blank { "blanked".to_string() } else { format!("brightness {}", self.brightness) }, self.main, self.sub)
    }

    pub fn new(pal: bool) -> Self {
        Self {
            vram: vec![0; 0x8000],
            cgram: [0; 256],
            oam: [0; 544],
            pal,
            blank: true,
            brightness: 0,
            obj_size: 0,
            obj_base: 0,
            obj_gap: 0,
            oam_reload: 0,
            oam_addr: 0,
            oam_rotate: false,
            oam_latch: 0,
            mode: 0,
            bg3_front: false,
            mosaic_size: 1,
            bg: [Bg::default(); 4],
            seen: [[Bg::default(); COLUMNS]; 4],
            seen_count: [0; 4],
            fine: [0; 4],
            bg_latch: 0,
            hofs_latch: 0,
            vram_step: 1,
            vram_on_high: false,
            vram_remap: 0,
            vram_addr: 0,
            vram_latch: 0,
            m7_flip_h: false,
            m7_flip_v: false,
            m7_repeat: 0,
            m7: [0; 4],
            m7_x: 0,
            m7_y: 0,
            m7_hofs: 0,
            m7_vofs: 0,
            m7_latch: 0,
            cg_addr: 0,
            cg_second: false,
            cg_latch: 0,
            window: Window::default(),
            main: 0,
            sub: 0,
            main_window: 0,
            sub_window: 0,
            clip: 0,
            prevent: 0,
            add_sub: false,
            direct: false,
            subtract: false,
            half: false,
            math: 0,
            fixed: 0,
            interlace: false,
            obj_interlace: false,
            overscan: false,
            pseudo_hires: false,
            extbg: false,
            latch_h: 0,
            latch_v: 0,
            latched: false,
            latch_h_second: false,
            latch_v_second: false,
            time_over: false,
            range_over: false,
            mdr1: 0,
            mdr2: 0,
            field: false,
            drawn: 0,
            obj_color: [0; 256],
            obj_prio: [0; 256],
            obj_first: 0,
            obj_looked: 0,
            obj_found: [0; 32],
            obj_count: 0,
            obj_stage: FETCH_WAITING,
            obj_item: 0,
            obj_column: 0,
            obj_time: 0,
            obj_tiles: 0,
            oam_seen: 0,
            lines: vec![0xFF00_0000; WIDTH * HEIGHT * 2],
            shown: vec![0xFF00_0000; WIDTH * HEIGHT * 2],
            carry_color: 0,
            carry: 0,
            hires: false,
            hires_shown: false,
            interlace_shown: false,
            height_shown: 224,
        }
    }

    /// The first line of vertical blanking: 225, or 240 with overscan.
    pub fn vdisp(&self) -> u16 {
        if self.overscan { 240 } else { 225 }
    }

    fn hires_mode(&self) -> bool {
        self.mode == 5 || self.mode == 6
    }

    // ---- Registers ----

    /// Keep the processor's place for `$213C/D`: `$2137`, or the pin.
    pub fn latch_counters(&mut self, hdot: u16, v: u16) {
        self.latch_h = hdot;
        self.latch_v = v;
        self.latched = true;
    }

    /// STAT78 read while the program holds the latch's pin down: the
    /// counters read as latched, and the flag stays as it is.
    pub fn read_status_held(&mut self) -> u8 {
        let latched = std::mem::replace(&mut self.latched, true);
        let value = self.read(0x3F, 0, 0, 0);
        self.latched = latched;
        value
    }

    /// Read a register. `open` is what the bus had on it, for the
    /// registers that can't be read.
    pub fn read(&mut self, addr: u8, open: u8, hdot: u16, v: u16) -> u8 {
        match addr {
            // The registers that give back what PPU1 last had on the bus.
            0x04..=0x06 | 0x08..=0x0A | 0x14..=0x16 | 0x18..=0x1A | 0x24..=0x26 | 0x28..=0x2A => self.mdr1,
            // MPYL/M/H: M7A times the top byte of M7B, signed.
            0x34..=0x36 => {
                let product = (self.m7[0] as i32 * (self.m7[1] >> 8) as i8 as i32) as u32;
                self.mdr1 = (product >> (8 * (addr - 0x34))) as u8;
                self.mdr1
            }
            0x37 => {
                self.latch_counters(hdot, v);
                open
            }
            0x38 => {
                let at = self.oam_place(self.oam_addr, !self.blank && v < self.vdisp());
                self.mdr1 = self.oam[at];
                self.oam_addr = (self.oam_addr + 1) & 0x3FF;
                self.mdr1
            }
            0x39 | 0x3A => {
                let high = addr == 0x3A;
                self.mdr1 = if high { (self.vram_latch >> 8) as u8 } else { self.vram_latch as u8 };
                if high == self.vram_on_high {
                    self.vram_latch = self.vram[self.vram_at()];
                    self.vram_addr = self.vram_addr.wrapping_add(self.vram_step);
                }
                self.mdr1
            }
            0x3B => {
                let color = self.cgram[self.cg_addr as usize];
                if self.cg_second {
                    self.cg_addr = self.cg_addr.wrapping_add(1);
                    self.mdr2 = self.mdr2 & 0x80 | (color >> 8) as u8 & 0x7F;
                } else {
                    self.mdr2 = color as u8;
                }
                self.cg_second = !self.cg_second;
                self.mdr2
            }
            0x3C => {
                self.mdr2 = if self.latch_h_second { self.mdr2 & 0xFE | (self.latch_h >> 8) as u8 & 1 } else { self.latch_h as u8 };
                self.latch_h_second = !self.latch_h_second;
                self.mdr2
            }
            0x3D => {
                self.mdr2 = if self.latch_v_second { self.mdr2 & 0xFE | (self.latch_v >> 8) as u8 & 1 } else { self.latch_v as u8 };
                self.latch_v_second = !self.latch_v_second;
                self.mdr2
            }
            // STAT77: the sprite limits passed, and the chip's version.
            0x3E => {
                self.mdr1 = (self.time_over as u8) << 7 | (self.range_over as u8) << 6 | self.mdr1 & 0x10 | 0x01;
                self.mdr1
            }
            // STAT78
            0x3F => {
                self.mdr2 = (self.field as u8) << 7 | (self.latched as u8) << 6 | self.mdr2 & 0x20 | (self.pal as u8) << 4 | 0x03;
                self.latched = false;
                self.latch_h_second = false;
                self.latch_v_second = false;
                self.mdr2
            }
            _ => open,
        }
    }

    fn vram_at(&self) -> usize {
        let a = self.vram_addr;
        (match self.vram_remap {
            0 => a,
            1 => a & 0xFF00 | (a & 0x001F) << 3 | a >> 5 & 7,
            2 => a & 0xFE00 | (a & 0x003F) << 3 | a >> 6 & 7,
            _ => a & 0xFC00 | (a & 0x007F) << 3 | a >> 7 & 7,
        } & 0x7FFF) as usize
    }

    /// Where in the sprite memory an address reaches: while the picture
    /// is drawn, the place the chip itself last used.
    fn oam_place(&self, addr: u16, active: bool) -> usize {
        let addr = if active { self.oam_seen } else { addr } as usize;
        if addr & 0x200 != 0 { 0x200 | addr & 0x1F } else { addr }
    }

    /// Write a register, on line `v`: the video memory can't be written
    /// while the picture is being drawn.
    pub fn write(&mut self, addr: u8, value: u8, v: u16) {
        let active = v < self.vdisp() && !self.blank;
        match addr {
            0x00 => {
                // The sprite memory's address goes back as blanking begins
                // only with the picture on; turning it on that line does it.
                if self.blank && v == self.vdisp() {
                    self.oam_addr = self.oam_reload;
                }
                self.blank = value & 0x80 != 0;
                self.brightness = value & 0x0F;
            }
            0x01 => {
                self.obj_size = value >> 5;
                self.obj_base = (value as u16 & 7) << 13;
                self.obj_gap = ((value as u16 >> 3 & 3) + 1) << 12;
            }
            0x02 => {
                self.oam_reload = self.oam_reload & 0x200 | (value as u16) << 1;
                self.oam_addr = self.oam_reload;
            }
            0x03 => {
                self.oam_reload = self.oam_reload & 0x1FE | (value as u16 & 1) << 9;
                self.oam_rotate = value & 0x80 != 0;
                self.oam_addr = self.oam_reload;
            }
            0x04 => {
                let at = self.oam_addr;
                if at & 1 == 0 {
                    self.oam_latch = value;
                }
                if at & 0x200 != 0 {
                    let place = self.oam_place(at, active);
                    self.oam[place] = value;
                } else if at & 1 != 0 {
                    let place = self.oam_place(at - 1, active);
                    self.oam[place] = self.oam_latch;
                    let place = self.oam_place(at, active);
                    self.oam[place] = value;
                }
                self.oam_addr = (at + 1) & 0x3FF;
            }
            0x05 => {
                self.mode = value & 7;
                self.bg3_front = value & 0x08 != 0;
                for (i, bg) in self.bg.iter_mut().enumerate() {
                    bg.big = value & 0x10 << i != 0;
                }
            }
            0x06 => {
                self.mosaic_size = (value >> 4) + 1;
                for (i, bg) in self.bg.iter_mut().enumerate() {
                    bg.mosaic = value & 1 << i != 0;
                }
            }
            0x07..=0x0A => {
                let bg = &mut self.bg[addr as usize - 7];
                bg.map = (value as u16 & 0xFC) << 8;
                bg.wide = value & 1 != 0;
                bg.tall = value & 2 != 0;
            }
            0x0B | 0x0C => {
                let i = (addr as usize - 0x0B) * 2;
                self.bg[i].tiles = (value as u16 & 0x0F) << 12;
                self.bg[i + 1].tiles = (value as u16 >> 4) << 12;
            }
            0x0D..=0x14 => {
                let i = (addr as usize - 0x0D) / 2;
                if addr & 1 != 0 {
                    // Horizontal: its low three bits come a write late.
                    self.bg[i].hofs = (value as u16) << 8 | (self.bg_latch & !7) as u16 | (self.hofs_latch & 7) as u16;
                    self.hofs_latch = value;
                    if i == 0 {
                        self.m7_hofs = sign13((value as u16) << 8 | self.m7_latch as u16);
                        self.m7_latch = value;
                    }
                } else {
                    self.bg[i].vofs = (value as u16) << 8 | self.bg_latch as u16;
                    if i == 0 {
                        self.m7_vofs = sign13((value as u16) << 8 | self.m7_latch as u16);
                        self.m7_latch = value;
                    }
                }
                self.bg_latch = value;
            }
            0x15 => {
                self.vram_on_high = value & 0x80 != 0;
                self.vram_remap = value >> 2 & 3;
                self.vram_step = [1, 32, 128, 128][value as usize & 3];
            }
            0x16 | 0x17 => {
                self.vram_addr = if addr == 0x16 { self.vram_addr & 0xFF00 | value as u16 } else { self.vram_addr & 0x00FF | (value as u16) << 8 };
                self.vram_latch = self.vram[self.vram_at()];
            }
            0x18 | 0x19 => {
                let high = addr == 0x19;
                if !active {
                    let at = self.vram_at();
                    self.vram[at] = if high { self.vram[at] & 0x00FF | (value as u16) << 8 } else { self.vram[at] & 0xFF00 | value as u16 };
                }
                if high == self.vram_on_high {
                    self.vram_addr = self.vram_addr.wrapping_add(self.vram_step);
                }
            }
            0x1A => {
                self.m7_flip_h = value & 1 != 0;
                self.m7_flip_v = value & 2 != 0;
                self.m7_repeat = value >> 6;
            }
            0x1B..=0x20 => {
                let word = ((value as u16) << 8 | self.m7_latch as u16) as i16;
                self.m7_latch = value;
                match addr {
                    0x1B..=0x1E => self.m7[addr as usize - 0x1B] = word,
                    0x1F => self.m7_x = sign13(word as u16),
                    _ => self.m7_y = sign13(word as u16),
                }
            }
            0x21 => {
                self.cg_addr = value;
                self.cg_second = false;
            }
            0x22 => {
                if self.cg_second {
                    self.cgram[self.cg_addr as usize] = (value as u16 & 0x7F) << 8 | self.cg_latch as u16;
                    self.cg_addr = self.cg_addr.wrapping_add(1);
                } else {
                    self.cg_latch = value;
                }
                self.cg_second = !self.cg_second;
            }
            0x23..=0x25 => {
                let i = (addr as usize - 0x23) * 2;
                self.window.select[i] = value & 0x0F;
                self.window.select[i + 1] = value >> 4;
            }
            0x26..=0x29 => {
                let i = addr as usize - 0x26;
                if i & 1 == 0 {
                    self.window.left[i / 2] = value;
                } else {
                    self.window.right[i / 2] = value;
                }
            }
            0x2A => {
                for (i, logic) in self.window.logic.iter_mut().enumerate().take(4) {
                    *logic = value >> (2 * i) & 3;
                }
            }
            0x2B => {
                self.window.logic[4] = value & 3;
                self.window.logic[5] = value >> 2 & 3;
            }
            0x2C => self.main = value & 0x1F,
            0x2D => self.sub = value & 0x1F,
            0x2E => self.main_window = value & 0x1F,
            0x2F => self.sub_window = value & 0x1F,
            0x30 => {
                self.clip = value >> 6;
                self.prevent = value >> 4 & 3;
                self.add_sub = value & 2 != 0;
                self.direct = value & 1 != 0;
            }
            0x31 => {
                self.subtract = value & 0x80 != 0;
                self.half = value & 0x40 != 0;
                self.math = value & 0x3F;
            }
            0x32 => {
                let level = value as u16 & 0x1F;
                if value & 0x20 != 0 {
                    self.fixed = self.fixed & !0x001F | level;
                }
                if value & 0x40 != 0 {
                    self.fixed = self.fixed & !0x03E0 | level << 5;
                }
                if value & 0x80 != 0 {
                    self.fixed = self.fixed & !0x7C00 | level << 10;
                }
            }
            0x33 => {
                self.interlace = value & 0x01 != 0;
                self.obj_interlace = value & 0x02 != 0;
                self.overscan = value & 0x04 != 0;
                self.pseudo_hires = value & 0x08 != 0;
                self.extbg = value & 0x40 != 0;
            }
            _ => {}
        }
    }

    // ---- Drawing ----

    /// A frame begins: line 0, which isn't shown.
    pub fn start_frame(&mut self) {
        self.field = !self.field;
        self.hires = false;
        self.time_over = false;
        self.range_over = false;
    }

    /// Vertical blanking begins: the frame is whole.
    pub fn end_frame(&mut self) {
        self.hires_shown = self.hires;
        self.interlace_shown = self.interlace;
        self.height_shown = self.vdisp() as usize - 1;
        let from = if self.interlace && self.field { HEIGHT * WIDTH } else { 0 };
        self.shown[from..from + HEIGHT * WIDTH].copy_from_slice(&self.lines[from..from + HEIGHT * WIDTH]);
        // The sprite memory's address goes back to where it was set.
        if !self.blank {
            self.oam_addr = self.oam_reload;
        }
    }

    /// Bring line `v` up to tick `h` of it: its pixels, the search for
    /// the next line's sprites, and the fetch of their tiles.
    pub fn run_to(&mut self, v: u16, h: u16) {
        if v >= self.vdisp() {
            return;
        }
        self.look_at_tiles(h);
        self.look_for_sprites(v, h);
        let to = ((h >> 2).saturating_sub(FIRST_DOT) as usize).min(256);
        if to > self.drawn {
            if v > 0 {
                self.draw(v, self.drawn, to);
            }
            self.drawn = to;
        }
        self.fetch_sprites(v, h);
    }

    /// The line is over.
    pub fn end_line(&mut self, v: u16) {
        self.run_to(v, u16::MAX);
        self.drawn = 0;
        self.seen_count = [0; 4];
        for i in 0..4 {
            self.fine[i] = (self.bg[i].hofs & 7) as u8;
        }
        self.obj_first = if self.oam_rotate { (self.oam_addr >> 2) as u8 & 0x7F } else { 0 };
        self.obj_looked = 0;
        self.obj_count = 0;
        self.obj_stage = FETCH_WAITING;
    }

    /// Fetch the columns of tiles whose turn has come by tick `h`: one
    /// every 32 ticks for each background, at a place among them that
    /// goes by the mode (after bsnes).
    fn look_at_tiles(&mut self, h: u16) {
        for i in 0..4 {
            let at = match (self.mode, i) {
                (0, _) => 12 - 4 * i as u16,
                (1, _) => 8u16.saturating_sub(4 * i as u16),
                // Where offsets per tile are fetched, for BG3.
                (_, 2) => 8,
                _ => 4 - 4 * (i as u16 & 1),
            };
            while (self.seen_count[i] as usize) < COLUMNS && self.seen_count[i] as u16 * 32 + at < h {
                self.seen[i][self.seen_count[i] as usize] = self.bg[i];
                self.seen_count[i] += 1;
            }
        }
    }

    /// Background `i` as it was when the column holding pixel `x` (of
    /// 256) was fetched, with that column, and its scroll across as it
    /// goes for the pixel: the whole tiles of then and the part of a tile
    /// the line started with.
    fn seen_at(&self, i: usize, x: u32) -> (Bg, u32, u32) {
        let across = x + self.fine[i] as u32;
        let column = (across >> 3) as usize;
        let bg = self.seen[i][column.min(COLUMNS - 1)];
        (bg, column as u32, (bg.hofs as u32 & !7) + self.fine[i] as u32)
    }

    /// Look at the sprites whose turn has come by tick `h` of line `v`,
    /// one every eight ticks, for those on the line after: the first 32
    /// are kept.
    fn look_for_sprites(&mut self, v: u16, h: u16) {
        let to = ((h as u32 + 7) >> 3).min(128) as u8;
        while self.obj_looked < to {
            let i = ((self.obj_first + self.obj_looked) & 0x7F) as usize;
            self.obj_looked += 1;
            if self.blank || self.obj_count > 32 {
                continue;
            }
            let (x, _, width, height) = self.sprite(i);
            let height = if self.obj_interlace { height / 2 } else { height };
            if (v as u8).wrapping_sub(self.oam[i * 4 + 1]) as u16 >= height {
                continue;
            }
            // Off the left edge altogether, unless it sits at 256 exactly.
            if x > 256 && x + width - 1 < 512 {
                continue;
            }
            self.oam_seen = i as u16;
            if self.obj_count < 32 {
                self.obj_found[self.obj_count as usize] = i as u8;
            }
            self.obj_count += 1;
        }
    }

    /// Fetch the tiles of the sprites found, as far as tick `h` of line
    /// `v`, and draw them into the next line's buffer: eight ticks a
    /// tile, from the last sprite found to the first, so that the first
    /// end up in front and are the ones dropped past the limit of 34.
    fn fetch_sprites(&mut self, v: u16, h: u16) {
        if h < FETCH_AT || self.obj_stage == FETCH_DONE {
            return;
        }
        if self.obj_stage == FETCH_WAITING {
            self.obj_stage = FETCH_RUNNING;
            self.obj_color = [0; 256];
            self.obj_item = self.obj_count.min(32);
            self.obj_column = 0;
            self.obj_time = FETCH_AT;
            self.obj_tiles = 0;
        }
        while self.obj_item > 0 {
            if self.obj_time >= h {
                return;
            }
            let i = self.obj_found[self.obj_item as usize - 1] as usize;
            let (x, attr, width, height) = self.sprite(i);
            if self.obj_column == 0 {
                // With the picture off, or no line to come, a sprite's
                // turn passes with nothing fetched.
                if self.blank || v + 1 >= self.vdisp() {
                    self.obj_time += 8;
                    self.obj_item -= 1;
                    continue;
                }
                self.oam_seen = 0x200 + (i as u16 >> 2);
            }
            let column = self.obj_column as u16;
            self.obj_column += 1;
            if self.obj_column as u16 >= width / 8 {
                self.obj_column = 0;
                self.obj_item -= 1;
            }
            let left = (x + column * 8) & 511;
            if x != 256 && left >= 256 && left + 7 < 512 {
                continue;
            }
            self.obj_tiles = self.obj_tiles.saturating_add(1);
            if self.obj_tiles > 34 {
                // Past the limit: the rest of this sprite isn't fetched.
                if self.obj_column != 0 {
                    self.obj_column = 0;
                    self.obj_item -= 1;
                }
                continue;
            }
            self.obj_time += 8;
            if self.blank {
                continue;
            }
            let mut row = (v as u8).wrapping_sub(self.oam[i * 4 + 1]) as u16;
            if self.obj_interlace {
                row <<= 1;
            }
            if attr & 0x80 != 0 {
                // A sprite taller than wide is flipped in halves.
                row = if width == height {
                    (height - 1).wrapping_sub(row)
                } else if row < width {
                    width - 1 - row
                } else {
                    (width * 3 - 1).wrapping_sub(row)
                };
            }
            if self.obj_interlace {
                row = if attr & 0x80 == 0 { row.wrapping_add(self.field as u16) } else { row.wrapping_sub(self.field as u16) };
            }
            row &= 0xFF;
            let tile = self.oam[i * 4 + 2] as u16;
            let base = self.obj_base.wrapping_add(if attr & 1 != 0 { self.obj_gap } else { 0 });
            let (palette, prio) = (128 + (attr >> 1 & 7) * 16, attr >> 4 & 3);
            let across = if attr & 0x40 != 0 { width / 8 - 1 - column } else { column };
            // Tiles wrap within a sheet 16 across and 16 down.
            let number = (tile + across) & 0x0F | (tile + ((row / 8) << 4)) & 0xF0;
            let at = (base.wrapping_add(number * 16) & 0xFFF0) as usize + (row & 7) as usize;
            let (low, high) = (self.vram[at & 0x7FFF], self.vram[(at + 8) & 0x7FFF]);
            for px in 0..8u16 {
                let bit = if attr & 0x40 != 0 { px } else { 7 - px };
                let color = (low >> bit & 1) | (low >> (8 + bit) & 1) << 1 | (high >> bit & 1) << 2 | (high >> (8 + bit) & 1) << 3;
                let sx = (left + px) & 511;
                if color != 0 && sx < 256 {
                    self.obj_color[sx as usize] = palette + color as u8;
                    self.obj_prio[sx as usize] = prio;
                }
            }
        }
        self.obj_stage = FETCH_DONE;
        self.time_over |= self.obj_tiles > 34;
        self.range_over |= self.obj_count > 32;
    }

    /// A sprite's place across (0-511), attributes, and size.
    fn sprite(&self, i: usize) -> (u16, u8, u16, u16) {
        let extra = self.oam[0x200 + i / 4] >> (i % 4 * 2);
        let large = (extra >> 1 & 1) as usize;
        let (w, mut h) = OBJ_SIZES[self.obj_size as usize][large];
        // A quirk of the chip: the small sprites of the two odd sizes are
        // square when sprites are interlaced.
        if large == 0 && self.obj_interlace && self.obj_size >= 6 {
            h = 16;
        }
        (self.oam[i * 4] as u16 | (extra as u16 & 1) << 8, self.oam[i * 4 + 3], w as u16, h as u16)
    }

    /// How deep each layer sits in this mode: the two priorities of each
    /// background, and the four of sprites. More is nearer.
    fn depths(&self) -> ([[u8; 2]; 4], [u8; 4]) {
        match self.mode {
            0 => ([[8, 11], [7, 10], [2, 5], [1, 4]], [3, 6, 9, 12]),
            1 => ([[6, 9], [5, 8], [1, if self.bg3_front { 11 } else { 3 }], [0, 0]], [2, 4, 7, 10]),
            2..=5 => ([[3, 7], [1, 5], [0, 0], [0, 0]], [2, 4, 6, 8]),
            6 => ([[2, 5], [0, 0], [0, 0], [0, 0]], [1, 3, 4, 6]),
            _ => ([[3, 3], [1, 5], [0, 0], [0, 0]], [2, 4, 6, 7]),
        }
    }

    /// Bits a pixel of each background, by mode. 0: no such background.
    fn bits(&self, bg: usize) -> u8 {
        [[2, 2, 2, 2], [4, 4, 2, 0], [4, 4, 0, 0], [8, 4, 0, 0], [8, 2, 0, 0], [4, 2, 0, 0], [4, 0, 0, 0], [8, 8, 0, 0]][self.mode as usize][bg]
    }

    /// The tilemap entry of `bg` at a place in its plane, in pixels.
    fn map_entry(&self, bg: &Bg, px: u32, py: u32, tile_w: u32, tile_h: u32) -> u16 {
        let (tx, ty) = (px / tile_w, py / tile_h);
        let mut at = (ty & 31) << 5 | tx & 31;
        if bg.wide && tx & 32 != 0 {
            at += 0x400;
        }
        if bg.tall && ty & 32 != 0 {
            at += if bg.wide { 0x800 } else { 0x400 };
        }
        self.vram[(bg.map as u32 + at) as usize & 0x7FFF]
    }

    /// Look up the eight pixels of `bg`'s plane that hold (`px`, `py`).
    fn fetch(&self, i: usize, bg: &Bg, px: u32, py: u32, key: u32) -> Tile {
        let bits = self.bits(i) as u32;
        let tile_w = if bg.big || self.hires_mode() { 16 } else { 8 };
        let tile_h = if bg.big { 16 } else { 8 };
        let entry = self.map_entry(bg, px, py, tile_w, tile_h);
        let (flip_h, flip_v) = (entry & 0x4000 != 0, entry & 0x8000 != 0);
        let (mut sx, mut sy) = (px % tile_w, py % tile_h);
        if flip_h {
            sx = tile_w - 1 - sx;
        }
        if flip_v {
            sy = tile_h - 1 - sy;
        }
        // A big tile is four small ones, side by side on the sheet.
        let number = (entry as u32 + (sx >> 3) + ((sy >> 3) << 4)) & 0x3FF;
        let at = bg.tiles as u32 + number * 4 * bits + (sy & 7);
        let mut planes = [0u16; 4];
        for (p, plane) in planes.iter_mut().enumerate().take(bits as usize / 2) {
            *plane = self.vram[(at as usize + p * 8) & 0x7FFF];
        }
        let mut pixels = [0u8; 8];
        for (n, pixel) in pixels.iter_mut().enumerate() {
            let bit = if flip_h { n } else { 7 - n };
            for (p, plane) in planes.iter().enumerate().take(bits as usize / 2) {
                *pixel |= ((plane >> bit & 1) as u8) << (2 * p) | ((plane >> (8 + bit) & 1) as u8) << (2 * p + 1);
            }
        }
        Tile { key, pixels, palette: (entry >> 10 & 7) as u8, front: entry & 0x2000 != 0 }
    }

    /// A background pixel's color, as 15 bits.
    fn color(&self, i: usize, tile: &Tile, pixel: u8) -> u16 {
        match self.bits(i) {
            2 => self.cgram[(if self.mode == 0 { i * 32 } else { 0 }) + tile.palette as usize * 4 + pixel as usize],
            4 => self.cgram[tile.palette as usize * 16 + pixel as usize],
            _ if self.direct => direct_color(pixel, tile.palette),
            _ => self.cgram[pixel as usize],
        }
    }

    /// Whether each pixel of `x0..x1` is inside the window of a layer.
    fn window(&self, layer: usize, x0: usize, x1: usize, out: &mut [bool; 256]) {
        let select = self.window.select[layer];
        let inside = |w: usize, x: usize| (x >= self.window.left[w] as usize && x <= self.window.right[w] as usize) != (select >> (2 * w) & 1 != 0);
        for (x, o) in out.iter_mut().enumerate().take(x1).skip(x0) {
            *o = match (select & 2 != 0, select & 8 != 0) {
                (false, false) => false,
                (true, false) => inside(0, x),
                (false, true) => inside(1, x),
                (true, true) => {
                    let (a, b) = (inside(0, x), inside(1, x));
                    match self.window.logic[layer] {
                        0 => a | b,
                        1 => a & b,
                        2 => a ^ b,
                        _ => a == b,
                    }
                }
            };
        }
    }

    /// Draw pixels `x0..x1` of line `v`.
    #[allow(clippy::needless_range_loop)]
    fn draw(&mut self, v: u16, x0: usize, x1: usize) {
        let hires = self.pseudo_hires || self.hires_mode();
        self.hires |= hires && !self.blank;
        if x0 == 0 {
            // A line starts with nothing before it, which leaves the
            // first of its 512 pixels black.
            self.carry_color = self.cgram[0];
            self.carry = 0;
        }
        let field = self.interlace && self.field;
        let row = (v as usize - 1 + if field { HEIGHT } else { 0 }) * WIDTH;
        if self.blank {
            self.lines[row + x0 * 2..row + x1 * 2].fill(0xFF00_0000);
            return;
        }

        let mut main = Screen { color: [self.cgram[0]; 256], depth: [0; 256], source: [SRC_BACK; 256] };
        // Where the sub screen has nothing it shows the backdrop too; the
        // fixed color stands in for it only in color math.
        let mut sub = Screen { color: [self.cgram[0]; 256], depth: [0; 256], source: [SRC_BACK; 256] };
        let (bg_depth, obj_depth) = self.depths();
        let mut inside = [false; 256];

        for i in 0..4 {
            let on = (self.main | self.sub) & 1 << i != 0;
            if !on || self.bits(i) == 0 || (self.mode == 7 && i == 1 && !self.extbg) {
                continue;
            }
            let to_main = self.main & 1 << i != 0;
            let to_sub = self.sub & 1 << i != 0;
            let mask_main = self.main_window & 1 << i != 0;
            let mask_sub = self.sub_window & 1 << i != 0;
            if mask_main || mask_sub {
                self.window(i, x0, x1, &mut inside);
            }
            if self.mode == 7 {
                for x in x0..x1 {
                    let Some((color, front)) = self.mode7(i, x, v) else { continue };
                    let depth = bg_depth[i][front as usize];
                    if to_main && !(mask_main && inside[x]) {
                        main.plot(x, color, depth, i as u8);
                    }
                    if to_sub && !(mask_sub && inside[x]) {
                        sub.plot(x, color, depth, i as u8);
                    }
                }
                continue;
            }
            let mut tile = Tile { key: u32::MAX, ..Tile::default() };
            if self.hires_mode() {
                // Twice the pixels: the even ones go to the sub screen and
                // the odd ones to the main.
                for x in x0..x1 {
                    for half in 0..2 {
                        let (target, on, mask) = if half == 0 { (&mut sub, to_sub, mask_sub) } else { (&mut main, to_main, mask_main) };
                        if !on || (mask && inside[x]) {
                            continue;
                        }
                        let pixel = self.pixel(i, x * 2 + half, v, &mut tile);
                        if pixel != 0 {
                            target.plot(x, self.color(i, &tile, pixel), bg_depth[i][tile.front as usize], i as u8);
                        }
                    }
                }
                continue;
            }
            // The plain case, a tile at a time: no mosaic and no offsets
            // per tile.
            let plain = !(self.bg[i].mosaic && self.mosaic_size > 1) && !matches!(self.mode, 2 | 4 | 6);
            let mut x = x0;
            while x < x1 {
                let count = if plain {
                    let (bg, _, hofs) = self.seen_at(i, x as u32);
                    let (px, py) = (x as u32 + hofs, v as u32 + bg.vofs as u32);
                    tile = self.fetch(i, &bg, px, py, 0);
                    (8 - (px as usize & 7)).min(x1 - x)
                } else {
                    self.pixel(i, x, v, &mut tile);
                    1
                };
                let first = if plain { (x + self.fine[i] as usize) & 7 } else { 0 };
                let depth = bg_depth[i][tile.front as usize];
                for n in 0..count {
                    let pixel = if plain { tile.pixels[first + n] } else { self.pixel(i, x, v, &mut tile) };
                    let at = x + n;
                    if pixel == 0 {
                        continue;
                    }
                    let color = self.color(i, &tile, pixel);
                    if to_main && !(mask_main && inside[at]) {
                        main.plot(at, color, depth, i as u8);
                    }
                    if to_sub && !(mask_sub && inside[at]) {
                        sub.plot(at, color, depth, i as u8);
                    }
                }
                x += count;
            }
        }

        if (self.main | self.sub) & 0x10 != 0 {
            if (self.main_window | self.sub_window) & 0x10 != 0 {
                self.window(4, x0, x1, &mut inside);
            }
            for x in x0..x1 {
                let index = self.obj_color[x];
                if index == 0 {
                    continue;
                }
                let (color, depth) = (self.cgram[index as usize], obj_depth[self.obj_prio[x] as usize]);
                let source = if index >= 192 { SRC_OBJ } else { SRC_OBJ_LOW };
                if self.main & 0x10 != 0 && !(self.main_window & 0x10 != 0 && inside[x]) {
                    main.plot(x, color, depth, source);
                }
                if self.sub & 0x10 != 0 && !(self.sub_window & 0x10 != 0 && inside[x]) {
                    sub.plot(x, color, depth, source);
                }
            }
        }

        // Color math, where the color window allows.
        self.window(5, x0, x1, &mut inside);
        let region = |mode: u8, inside: bool| match mode {
            0 => false,
            1 => !inside,
            2 => inside,
            _ => true,
        };
        // Each channel's level at this brightness: the nearest of the
        // console's own 32 levels (as bsnes has it), spread over 0-255.
        let level: [u32; 32] = std::array::from_fn(|c| (c as u32 * self.brightness as u32 * 2 + 15) / 30).map(|c| c << 3 | c >> 2);
        let rgba = |color: u16| 0xFF00_0000 | level[(color >> 10 & 31) as usize] << 16 | level[(color >> 5 & 31) as usize] << 8 | level[(color & 31) as usize];
        // Nothing to mix: the main screen as it is.
        if !hires && self.clip == 0 && (self.math == 0 || self.prevent == 3) {
            for x in x0..x1 {
                let pixel = rgba(main.color[x]);
                self.lines[row + x * 2] = pixel;
                self.lines[row + x * 2 + 1] = pixel;
            }
            if x1 > x0 {
                self.carry_color = main.color[x1 - 1];
                self.carry = CARRY_SHOWN;
            }
            return;
        }
        for x in x0..x1 {
            let clip = region(self.clip, inside[x]);
            let prevent = region(self.prevent, inside[x]);
            // Whether the main screen's layer here takes part in the math.
            let source = main.source[x];
            let enabled = !prevent && source != SRC_OBJ_LOW && self.math & 1 << source.min(5) != 0;
            let color = if clip { 0 } else { main.color[x] };
            // Nothing on the sub screen: the fixed color, whole.
            let blend = self.add_sub && sub.source[x] != SRC_BACK;
            let half = self.half && !clip && (blend || !self.add_sub);
            let right = if enabled { mix(color, if blend { sub.color[x] } else { self.fixed }, self.subtract, half) } else { color };
            // With 512 pixels, the sub screen's is the left of each pair.
            // The hardware works its mixing out a pixel late: it is mixed
            // the other way round, with the main screen's pixel before
            // this one and by that pixel's rules (as bsnes does it).
            let left = if !hires {
                right
            } else {
                let under = if self.carry & CARRY_SHOWN != 0 { sub.color[x] } else { 0 };
                if self.carry & CARRY_MATH != 0 {
                    let other = if self.carry & CARRY_BLEND != 0 { self.carry_color } else { self.fixed };
                    mix(under, other, self.subtract, self.carry & CARRY_HALF != 0)
                } else {
                    under
                }
            };
            self.carry_color = main.color[x];
            self.carry = if clip { 0 } else { CARRY_SHOWN } | if enabled { CARRY_MATH } else { 0 } | if blend { CARRY_BLEND } else { 0 } | if half { CARRY_HALF } else { 0 };
            self.lines[row + x * 2] = rgba(left);
            self.lines[row + x * 2 + 1] = rgba(right);
        }
    }

    /// The pixel of background `i` at screen position `x` (0-511 in the
    /// wide modes) of line `v`, with its tile left in `tile`.
    fn pixel(&self, i: usize, x: usize, v: u16, tile: &mut Tile) -> u8 {
        let mosaic = self.bg[i].mosaic;
        let wide = self.hires_mode();
        let (mut x, mut y) = (x as u32, v as u32);
        // With 512 pixels across, the mosaic's blocks are twice as wide
        // in them, so even the smallest size shows: the main screen's
        // pixel of each pair repeats the sub screen's.
        if mosaic && (self.mosaic_size > 1 || wide) {
            let size = self.mosaic_size as u32;
            let across = if wide { size * 2 } else { size };
            x -= x % across;
            y -= (y - 1) % size;
        }
        if wide && self.interlace {
            // A layer with the mosaic on shows the same lines in both
            // fields.
            y = y << 1 | (self.field && !mosaic) as u32;
        }
        let (bg, column, hofs) = self.seen_at(i, if wide { x >> 1 } else { x });
        let bg = &bg;
        let hofs = if wide { hofs << 1 } else { hofs };
        let (mut px, mut py) = (x + hofs, y + bg.vofs as u32);
        // Offset per tile: BG3's map says how far each column after the
        // first is moved.
        if matches!(self.mode, 2 | 4 | 6) {
            let scale = if wide { 2 } else { 1 };
            let across = x / scale + self.fine[i] as u32;
            if across >= 8 {
                // Fetched with the column before.
                let bg3 = &self.seen[2][(column as usize - 1).min(COLUMNS - 1)];
                let size = if bg3.big { 16 } else { 8 };
                let valid = 0x2000 << i;
                let column = across - 8 + (bg3.hofs as u32 & !7);
                let first = self.map_entry(bg3, column, bg3.vofs as u32, size, size);
                if self.mode == 4 {
                    if first & valid != 0 {
                        if first & 0x8000 != 0 {
                            py = y + first as u32;
                        } else {
                            px = (across + (first as u32 & !7)) * scale + (x & (scale - 1));
                        }
                    }
                } else {
                    let second = self.map_entry(bg3, column, bg3.vofs as u32 + 8, size, size);
                    if first & valid != 0 {
                        px = (across + (first as u32 & !7)) * scale + (x & (scale - 1));
                    }
                    if second & valid != 0 {
                        py = y + second as u32;
                    }
                }
            }
        }
        let key = (px >> 3) << 12 | py & 0xFFF;
        if tile.key != key {
            *tile = self.fetch(i, bg, px, py, key);
        }
        tile.pixels[px as usize & 7]
    }

    /// Mode 7's pixel: one plane, turned and scaled. `None` where it shows
    /// nothing. BG2 is the same plane, its top bit a priority.
    fn mode7(&self, i: usize, x: usize, v: u16) -> Option<(u16, bool)> {
        let bg = &self.bg[i];
        let (mut x, mut y) = (x as i32, v as i32);
        if bg.mosaic && self.mosaic_size > 1 {
            let size = self.mosaic_size as i32;
            x -= x % size;
            y -= (y - 1) % size;
        }
        if self.m7_flip_h {
            x = 255 - x;
        }
        if self.m7_flip_v {
            y = 255 - y;
        }
        let [a, b, c, d] = self.m7.map(|m| m as i32);
        let clip = |n: i32| if n & 0x2000 != 0 { n | !0x3FF } else { n & 0x3FF };
        let (h, w) = (clip(self.m7_hofs as i32 - self.m7_x as i32), clip(self.m7_vofs as i32 - self.m7_y as i32));
        let origin_x = ((a * h) & !63) + ((b * w) & !63) + ((b * y) & !63) + ((self.m7_x as i32) << 8);
        let origin_y = ((c * h) & !63) + ((d * w) & !63) + ((d * y) & !63) + ((self.m7_y as i32) << 8);
        let (px, py) = ((origin_x + a * x) >> 8, (origin_y + c * x) >> 8);
        let outside = (px | py) & !1023 != 0;
        if outside && self.m7_repeat == 2 {
            return None;
        }
        let tile = if outside && self.m7_repeat == 3 { 0 } else { self.vram[((py >> 3 & 127) << 7 | px >> 3 & 127) as usize] as u8 };
        let pixel = (self.vram[(tile as usize) << 6 | (py as usize & 7) << 3 | px as usize & 7] >> 8) as u8;
        if i == 1 {
            let color = pixel & 0x7F;
            return (color != 0).then(|| (self.cgram[color as usize], pixel & 0x80 != 0));
        }
        if pixel == 0 {
            return None;
        }
        Some((if self.direct { direct_color(pixel, 0) } else { self.cgram[pixel as usize] }, false))
    }

    /// The finished frame's size and pixels, as RGBA bytes: 256 or 512
    /// across, and twice the lines when interlaced.
    pub fn frame(&self, out: &mut Vec<u8>) -> (u32, u32) {
        let width = if self.hires_shown { 512 } else { 256 };
        let fields = if self.interlace_shown { 2 } else { 1 };
        let step = WIDTH / width;
        out.resize(width * self.height_shown * fields * 4, 0);
        for (n, to) in out.chunks_exact_mut(width * 4).enumerate() {
            let row = &self.shown[(n / fields + n % fields * HEIGHT) * WIDTH..][..WIDTH];
            // Of each pair of a narrow line, the second: the main screen's.
            for (pixel, from) in to.as_chunks_mut::<4>().0.iter_mut().zip(row[step - 1..].iter().step_by(step)) {
                pixel.copy_from_slice(&from.to_le_bytes());
            }
        }
        (width as u32, (self.height_shown * fields) as u32)
    }

    pub fn save_state(&self, w: &mut StateWriter) {
        for &word in &self.vram {
            w.u16(word);
        }
        for &color in &self.cgram {
            w.u16(color);
        }
        w.bytes(&self.oam);
        for v in [self.blank, self.oam_rotate, self.bg3_front, self.vram_on_high, self.m7_flip_h, self.m7_flip_v, self.cg_second, self.add_sub, self.direct, self.subtract, self.half, self.interlace, self.obj_interlace, self.overscan, self.pseudo_hires, self.extbg, self.latched, self.latch_h_second, self.latch_v_second, self.time_over, self.range_over, self.field, self.hires] {
            w.bool(v);
        }
        for v in [self.brightness, self.obj_size, self.oam_latch, self.mode, self.mosaic_size, self.bg_latch, self.hofs_latch, self.vram_remap, self.m7_repeat, self.m7_latch, self.cg_addr, self.cg_latch, self.main, self.sub, self.main_window, self.sub_window, self.clip, self.prevent, self.math, self.mdr1, self.mdr2, self.carry] {
            w.u8(v);
        }
        for v in [self.obj_base, self.obj_gap, self.oam_reload, self.oam_addr, self.vram_step, self.vram_addr, self.vram_latch, self.fixed, self.latch_h, self.latch_v, self.carry_color, self.drawn as u16] {
            w.u16(v);
        }
        for v in self.m7.into_iter().chain([self.m7_x, self.m7_y, self.m7_hofs, self.m7_vofs]) {
            w.u16(v as u16);
        }
        w.bytes(&self.seen_count);
        w.bytes(&self.fine);
        for bg in self.bg.iter().chain(self.seen.iter().flatten()) {
            for v in [bg.map, bg.tiles, bg.hofs, bg.vofs] {
                w.u16(v);
            }
            for v in [bg.wide, bg.tall, bg.big, bg.mosaic] {
                w.bool(v);
            }
        }
        w.bytes(&self.window.select);
        w.bytes(&self.window.logic);
        w.bytes(&self.window.left);
        w.bytes(&self.window.right);
        w.bytes(&self.obj_color);
        w.bytes(&self.obj_prio);
        w.bytes(&self.obj_found);
        w.bytes(&[self.obj_first, self.obj_looked, self.obj_count, self.obj_stage, self.obj_item, self.obj_column, self.obj_tiles]);
        w.u16(self.obj_time);
        w.u16(self.oam_seen);
    }

    pub fn load_state(&mut self, r: &mut StateReader) -> Result<(), StateError> {
        for word in &mut self.vram {
            *word = r.u16()?;
        }
        for color in &mut self.cgram {
            *color = r.u16()?;
        }
        r.bytes_into(&mut self.oam)?;
        for v in [&mut self.blank, &mut self.oam_rotate, &mut self.bg3_front, &mut self.vram_on_high, &mut self.m7_flip_h, &mut self.m7_flip_v, &mut self.cg_second, &mut self.add_sub, &mut self.direct, &mut self.subtract, &mut self.half, &mut self.interlace, &mut self.obj_interlace, &mut self.overscan, &mut self.pseudo_hires, &mut self.extbg, &mut self.latched, &mut self.latch_h_second, &mut self.latch_v_second, &mut self.time_over, &mut self.range_over, &mut self.field, &mut self.hires] {
            *v = r.bool()?;
        }
        for v in [&mut self.brightness, &mut self.obj_size, &mut self.oam_latch, &mut self.mode, &mut self.mosaic_size, &mut self.bg_latch, &mut self.hofs_latch, &mut self.vram_remap, &mut self.m7_repeat, &mut self.m7_latch, &mut self.cg_addr, &mut self.cg_latch, &mut self.main, &mut self.sub, &mut self.main_window, &mut self.sub_window, &mut self.clip, &mut self.prevent, &mut self.math, &mut self.mdr1, &mut self.mdr2, &mut self.carry] {
            *v = r.u8()?;
        }
        let mut drawn = 0;
        for v in [&mut self.obj_base, &mut self.obj_gap, &mut self.oam_reload, &mut self.oam_addr, &mut self.vram_step, &mut self.vram_addr, &mut self.vram_latch, &mut self.fixed, &mut self.latch_h, &mut self.latch_v, &mut self.carry_color, &mut drawn] {
            *v = r.u16()?;
        }
        self.drawn = drawn as usize;
        for v in self.m7.iter_mut().chain([&mut self.m7_x, &mut self.m7_y, &mut self.m7_hofs, &mut self.m7_vofs]) {
            *v = r.u16()? as i16;
        }
        r.bytes_into(&mut self.seen_count)?;
        r.bytes_into(&mut self.fine)?;
        for i in 0..4 {
            self.seen_count[i] = self.seen_count[i].min(COLUMNS as u8);
            self.fine[i] &= 7;
        }
        for bg in self.bg.iter_mut().chain(self.seen.iter_mut().flatten()) {
            for v in [&mut bg.map, &mut bg.tiles, &mut bg.hofs, &mut bg.vofs] {
                *v = r.u16()?;
            }
            for v in [&mut bg.wide, &mut bg.tall, &mut bg.big, &mut bg.mosaic] {
                *v = r.bool()?;
            }
        }
        r.bytes_into(&mut self.window.select)?;
        r.bytes_into(&mut self.window.logic)?;
        r.bytes_into(&mut self.window.left)?;
        r.bytes_into(&mut self.window.right)?;
        r.bytes_into(&mut self.obj_color)?;
        r.bytes_into(&mut self.obj_prio)?;
        r.bytes_into(&mut self.obj_found)?;
        let mut search = [0; 7];
        r.bytes_into(&mut search)?;
        [self.obj_first, self.obj_looked, self.obj_count, self.obj_stage, self.obj_item, self.obj_column, self.obj_tiles] = search;
        self.obj_time = r.u16()?;
        self.oam_seen = r.u16()? & 0x3FF;
        self.obj_first &= 0x7F;
        self.obj_looked = self.obj_looked.min(128);
        self.obj_count = self.obj_count.min(33);
        self.obj_stage = self.obj_stage.min(FETCH_DONE);
        self.obj_item = self.obj_item.min(self.obj_count.min(32));
        self.obj_column &= 7;
        self.obj_found.iter_mut().for_each(|i| *i &= 0x7F);
        // A state is taken at a frame's end: the mosaic and sizes of the
        // frame shown come back with the next.
        self.mosaic_size = self.mosaic_size.max(1);
        self.oam_addr &= 0x3FF;
        self.cgram.iter_mut().for_each(|c| *c &= 0x7FFF);
        self.mode &= 7;
        self.obj_size &= 7;
        self.vram_remap &= 3;
        self.drawn = self.drawn.min(256);
        Ok(())
    }
}

/// What `Ppu::carry` holds of the pixel before: whether the main screen
/// showed there (the window didn't force it black), whether its layer
/// took part in the color math, whether that was with the sub screen
/// and not the fixed color, and whether the result was halved.
const CARRY_SHOWN: u8 = 1;
const CARRY_MATH: u8 = 2;
const CARRY_BLEND: u8 = 4;
const CARRY_HALF: u8 = 8;

/// One of the two screens being put together: for each pixel a color, how
/// near its layer is, and which layer.
struct Screen {
    color: [u16; 256],
    depth: [u8; 256],
    source: [u8; 256],
}

impl Screen {
    fn plot(&mut self, x: usize, color: u16, depth: u8, source: u8) {
        if depth > self.depth[x] {
            self.color[x] = color;
            self.depth[x] = depth;
            self.source[x] = source;
        }
    }
}

fn sign13(v: u16) -> i16 {
    ((v << 3) as i16) >> 3
}

/// A color given by the pixel itself, with three bits from the palette.
fn direct_color(pixel: u8, palette: u8) -> u16 {
    let (pixel, palette) = (pixel as u16, palette as u16);
    let r = (pixel & 0x07) << 2 | (palette & 1) << 1;
    let g = (pixel >> 3 & 0x07) << 2 | palette & 2;
    let b = (pixel >> 6) << 3 | palette & 4;
    b << 10 | g << 5 | r
}

/// Add or subtract two colors a channel at a time, halved or not, each
/// channel stopping at its ends.
fn mix(a: u16, b: u16, subtract: bool, half: bool) -> u16 {
    let mut out = 0;
    for shift in [0, 5, 10] {
        let (x, y) = ((a >> shift & 31) as i16, (b >> shift & 31) as i16);
        let mut sum = if subtract { x - y } else { x + y };
        if half {
            sum >>= 1;
        }
        out |= (sum.clamp(0, 31) as u16) << shift;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn colors_add_and_stop_at_their_ends() {
        assert_eq!(mix(0x7FFF, 0x0421, false, false), 0x7FFF);
        assert_eq!(mix(0x0421, 0x0842, true, false), 0);
        assert_eq!(mix(0x001F, 0x001F, false, true), 0x001F);
        assert_eq!(mix(0x0010, 0x0008, true, true), 0x0004);
    }

    #[test]
    fn scroll_keeps_its_low_bits_a_write_late() {
        let mut ppu = Ppu::new(false);
        ppu.write(0x0D, 0x34, 300);
        ppu.write(0x0D, 0x01, 300);
        assert_eq!(ppu.bg[0].hofs & 0x3FF, 0x134);
        ppu.write(0x0E, 0x56, 300);
        ppu.write(0x0E, 0x00, 300);
        assert_eq!(ppu.bg[0].vofs & 0x3FF, 0x056);
    }

    #[test]
    fn video_memory_reads_come_a_word_late() {
        let mut ppu = Ppu::new(false);
        ppu.vram[0x100] = 0x1234;
        ppu.vram[0x101] = 0x5678;
        ppu.write(0x15, 0x80, 300);
        ppu.write(0x16, 0x00, 300);
        ppu.write(0x17, 0x01, 300);
        let word = |ppu: &mut Ppu| u16::from_le_bytes([ppu.read(0x39, 0, 0, 0), ppu.read(0x3A, 0, 0, 0)]);
        assert_eq!(word(&mut ppu), 0x1234);
        assert_eq!(word(&mut ppu), 0x1234, "the word at the address when it was set, twice");
        assert_eq!(word(&mut ppu), 0x5678);
    }

    #[test]
    fn a_backdrop_fills_a_line() {
        let mut ppu = Ppu::new(false);
        ppu.cgram[0] = 0x001F;
        ppu.write(0x00, 0x0F, 300);
        ppu.end_line(0);
        ppu.end_line(1);
        ppu.end_frame();
        let mut out = Vec::new();
        assert_eq!(ppu.frame(&mut out), (256, 224));
        assert_eq!(&out[..4], &[0xFF, 0, 0, 0xFF]);
    }

    #[test]
    fn a_scroll_written_in_a_line_misses_the_tiles_already_fetched() {
        // A map whose second row is a white tile, over a black backdrop.
        let mut ppu = Ppu::new(false);
        ppu.cgram[1] = 0x7FFF;
        ppu.bg[0].tiles = 0x1000;
        for column in 0..32 {
            ppu.vram[32 + column] = 1;
        }
        for row in 0..8 {
            ppu.vram[0x1000 + 8 + row] = 0x00FF;
        }
        ppu.main = 1;
        ppu.write(0x00, 0x0F, 300);
        ppu.end_line(0);
        // By tick 320 ten columns are fetched, and 66 pixels drawn. The
        // scroll moves down a tile: the columns still to fetch get it.
        ppu.run_to(1, 320);
        ppu.bg[0].vofs = 8;
        ppu.end_line(1);
        ppu.end_frame();
        let mut out = Vec::new();
        ppu.frame(&mut out);
        let pixel = |x: usize| out[x * 4];
        assert_eq!((pixel(0), pixel(66), pixel(79)), (0, 0, 0), "fetched before the write");
        assert_eq!((pixel(80), pixel(255)), (0xFF, 0xFF), "fetched after it");
    }
}
