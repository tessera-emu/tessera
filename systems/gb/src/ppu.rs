//! DMG picture processing unit.
//!
//! Timing: each of the 154 lines is 456 dots (T-cycles). Visible lines 0-143
//! go OAM scan (mode 2, 80 dots) → drawing (mode 3, fixed 172 dots here) →
//! HBlank (mode 0); lines 144-153 are VBlank (mode 1). STAT interrupts fire
//! on the rising edge of the combined STAT line, which reproduces the
//! "STAT blocking" behaviour games rely on.
//!
//! Rendering is per scanline: the whole line is drawn when mode 3 ends,
//! using register values at that moment. That handles nearly every game,
//! including mid-frame scroll and window effects done from HBlank or LYC
//! interrupts. Not modelled yet: variable mode 3 length (sprite/scroll
//! penalties), mid-scanline register changes, VRAM/OAM access blocking,
//! the LY=153 quirk, and the blank first frame after enabling the LCD.

use tessera_core::{Framebuffer, StateError, StateReader, StateWriter};
use tessera_cpu::sm83::irq;

use crate::{SCREEN_H, SCREEN_W};

const DOTS_PER_LINE: u32 = 456;
const MODE2_END: u32 = 80;
const MODE3_END: u32 = MODE2_END + 172;
const VBLANK_START: u8 = 144;
const LINES: u8 = 154;
const MAX_SPRITES_PER_LINE: usize = 10;

/// The four shades of the original DMG screen, lightest first.
pub const DMG_SHADES: [[u8; 4]; 4] =
    [[0xE0, 0xF8, 0xD0, 0xFF], [0x88, 0xC0, 0x70, 0xFF], [0x34, 0x68, 0x56, 0xFF], [0x08, 0x18, 0x20, 0xFF]];

/// Selectable screen palettes: (setting id, label, shades lightest first).
pub const PALETTES: &[(&str, &str, [[u8; 4]; 4])] = &[
    ("dmg", "Original (green)", DMG_SHADES),
    ("pocket", "Pocket (grey)", [[0xC4, 0xCF, 0xA1, 0xFF], [0x8B, 0x95, 0x6D, 0xFF], [0x4D, 0x53, 0x3C, 0xFF], [0x1F, 0x1F, 0x1F, 0xFF]]),
    ("grey", "Greyscale", [[0xFF, 0xFF, 0xFF, 0xFF], [0xAA, 0xAA, 0xAA, 0xFF], [0x55, 0x55, 0x55, 0xFF], [0x00, 0x00, 0x00, 0xFF]]),
    ("backlit", "Backlit (teal)", [[0xB0, 0xF0, 0xE0, 0xFF], [0x50, 0xC8, 0xA8, 0xFF], [0x20, 0x80, 0x68, 0xFF], [0x00, 0x38, 0x28, 0xFF]]),
    ("sgb", "Super Game Boy", [[0xF8, 0xE8, 0xC8, 0xFF], [0xD8, 0x90, 0x48, 0xFF], [0xA8, 0x28, 0x20, 0xFF], [0x30, 0x18, 0x50, 0xFF]]),
    ("amber", "Amber", [[0xFF, 0xB0, 0x00, 0xFF], [0xC0, 0x78, 0x00, 0xFF], [0x70, 0x40, 0x00, 0xFF], [0x20, 0x10, 0x00, 0xFF]]),
    ("blue", "Blue", [[0xE0, 0xF0, 0xFF, 0xFF], [0x80, 0xA8, 0xE0, 0xFF], [0x38, 0x58, 0xA0, 0xFF], [0x10, 0x18, 0x38, 0xFF]]),
    ("inverted", "Inverted (dark)", [[0x08, 0x18, 0x20, 0xFF], [0x34, 0x68, 0x56, 0xFF], [0x88, 0xC0, 0x70, 0xFF], [0xE0, 0xF8, 0xD0, 0xFF]]),
];

// LCDC bits
const LCDC_BG_ON: u8 = 1 << 0;
const LCDC_OBJ_ON: u8 = 1 << 1;
const LCDC_OBJ_TALL: u8 = 1 << 2;
const LCDC_BG_MAP_HI: u8 = 1 << 3;
const LCDC_TILES_LO: u8 = 1 << 4;
const LCDC_WIN_ON: u8 = 1 << 5;
const LCDC_WIN_MAP_HI: u8 = 1 << 6;
const LCDC_LCD_ON: u8 = 1 << 7;

// STAT interrupt source bits
const STAT_HBLANK: u8 = 1 << 3;
const STAT_VBLANK: u8 = 1 << 4;
const STAT_OAM: u8 = 1 << 5;
const STAT_LYC: u8 = 1 << 6;

// OAM attribute bits
const ATTR_PALETTE1: u8 = 1 << 4;
const ATTR_XFLIP: u8 = 1 << 5;
const ATTR_YFLIP: u8 = 1 << 6;
const ATTR_BEHIND_BG: u8 = 1 << 7;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum Mode {
    HBlank = 0,
    VBlank = 1,
    OamScan = 2,
    Drawing = 3,
}

pub struct Ppu {
    pub vram: Box<[u8; 0x2000]>,
    pub oam: [u8; 0xA0],
    lcdc: u8,
    /// Only the writable interrupt-select bits (3-6) are stored.
    stat: u8,
    scy: u8,
    scx: u8,
    ly: u8,
    lyc: u8,
    bgp: u8,
    obp0: u8,
    obp1: u8,
    wy: u8,
    wx: u8,
    mode: Mode,
    /// Position within the current line, 0..456.
    dot: u32,
    /// Internal window line counter: only advances on lines where the
    /// window was actually drawn.
    window_line: u8,
    /// Previous state of the combined STAT interrupt line.
    stat_line: bool,
    frame: Framebuffer,
    frame_ready: bool,
    /// Colours for the four shades (a user setting, not saved in states).
    shades: [[u8; 4]; 4],
}

impl Ppu {
    /// State at boot-ROM handoff.
    pub fn new() -> Self {
        let mut ppu = Self {
            vram: Box::new([0; 0x2000]),
            oam: [0; 0xA0],
            lcdc: 0x91,
            stat: 0,
            scy: 0,
            scx: 0,
            ly: 0,
            lyc: 0,
            bgp: 0xFC,
            obp0: 0xFF,
            obp1: 0xFF,
            wy: 0,
            wx: 0,
            mode: Mode::OamScan,
            dot: 0,
            window_line: 0,
            stat_line: false,
            frame: Framebuffer::new(SCREEN_W, SCREEN_H),
            frame_ready: false,
            shades: DMG_SHADES,
        };
        ppu.clear_frame();
        ppu
    }

    pub fn frame(&self) -> &Framebuffer {
        &self.frame
    }

    pub fn set_shades(&mut self, shades: [[u8; 4]; 4]) {
        self.shades = shades;
    }

    pub fn lcd_on(&self) -> bool {
        self.lcdc & LCDC_LCD_ON != 0
    }

    /// True once per VBlank; clears the flag.
    pub fn take_frame_ready(&mut self) -> bool {
        std::mem::take(&mut self.frame_ready)
    }

    fn clear_frame(&mut self) {
        for px in self.frame.pixels.as_chunks_mut::<4>().0 {
            px.copy_from_slice(&self.shades[0]);
        }
    }

    /// Advance by `cycles` dots. Returns interrupt bits to request.
    pub fn tick(&mut self, mut cycles: u64) -> u8 {
        if !self.lcd_on() {
            return 0;
        }
        let mut irqs = 0;
        while cycles > 0 {
            let boundary = match self.mode {
                Mode::OamScan => MODE2_END,
                Mode::Drawing => MODE3_END,
                Mode::HBlank | Mode::VBlank => DOTS_PER_LINE,
            };
            let step = (boundary - self.dot).min(cycles as u32);
            self.dot += step;
            cycles -= step as u64;
            if self.dot == boundary {
                irqs |= self.advance();
            }
        }
        irqs
    }

    /// Handle reaching the end of the current mode.
    fn advance(&mut self) -> u8 {
        let mut irqs = 0;
        match self.mode {
            Mode::OamScan => self.mode = Mode::Drawing,
            Mode::Drawing => {
                self.render_line();
                self.mode = Mode::HBlank;
            }
            Mode::HBlank | Mode::VBlank => {
                self.dot = 0;
                self.ly += 1;
                if self.ly == VBLANK_START {
                    self.mode = Mode::VBlank;
                    self.frame_ready = true;
                    irqs |= irq::VBLANK;
                } else if self.ly == LINES {
                    self.ly = 0;
                    self.window_line = 0;
                    self.mode = Mode::OamScan;
                } else if self.mode == Mode::HBlank {
                    self.mode = Mode::OamScan;
                }
            }
        }
        irqs | self.update_stat_line()
    }

    /// Recompute the STAT interrupt line; request STAT on a rising edge.
    fn update_stat_line(&mut self) -> u8 {
        let line = self.lcd_on()
            && ((self.stat & STAT_LYC != 0 && self.ly == self.lyc)
                || (self.stat & STAT_HBLANK != 0 && self.mode == Mode::HBlank)
                || (self.stat & STAT_VBLANK != 0 && self.mode == Mode::VBlank)
                || (self.stat & STAT_OAM != 0 && self.mode == Mode::OamScan));
        let rising = line && !self.stat_line;
        self.stat_line = line;
        if rising { irq::STAT } else { 0 }
    }

    pub fn read(&self, addr: u16) -> u8 {
        match addr {
            0xFF40 => self.lcdc,
            0xFF41 => {
                let mode = if self.lcd_on() { self.mode as u8 } else { 0 };
                let coincidence = ((self.ly == self.lyc) as u8) << 2;
                0x80 | self.stat | coincidence | mode
            }
            0xFF42 => self.scy,
            0xFF43 => self.scx,
            0xFF44 => self.ly,
            0xFF45 => self.lyc,
            0xFF47 => self.bgp,
            0xFF48 => self.obp0,
            0xFF49 => self.obp1,
            0xFF4A => self.wy,
            0xFF4B => self.wx,
            _ => 0xFF,
        }
    }

    /// Returns interrupt bits to request (writes can trigger STAT).
    pub fn write(&mut self, addr: u16, value: u8) -> u8 {
        match addr {
            0xFF40 => {
                let was_on = self.lcd_on();
                self.lcdc = value;
                if was_on && !self.lcd_on() {
                    self.ly = 0;
                    self.dot = 0;
                    self.mode = Mode::HBlank;
                    self.clear_frame();
                    self.frame_ready = true;
                } else if !was_on && self.lcd_on() {
                    self.ly = 0;
                    self.dot = 0;
                    self.window_line = 0;
                    self.mode = Mode::OamScan;
                }
            }
            0xFF41 => self.stat = value & 0x78,
            0xFF42 => self.scy = value,
            0xFF43 => self.scx = value,
            0xFF44 => {} // read-only
            0xFF45 => self.lyc = value,
            0xFF47 => self.bgp = value,
            0xFF48 => self.obp0 = value,
            0xFF49 => self.obp1 = value,
            0xFF4A => self.wy = value,
            0xFF4B => self.wx = value,
            _ => {}
        }
        self.update_stat_line()
    }

    // ----- rendering --------------------------------------------------------

    /// 2-bit colour index of pixel (`x`, `row`) of a tile, `x` 0 = leftmost.
    fn tile_pixel(&self, tile_addr: usize, row: usize, x: usize) -> u8 {
        let lo = self.vram[tile_addr + row * 2];
        let hi = self.vram[tile_addr + row * 2 + 1];
        let bit = 7 - x;
        (((hi >> bit) & 1) << 1) | ((lo >> bit) & 1)
    }

    /// VRAM offset of a BG/window tile, honouring LCDC's addressing mode.
    fn bg_tile_addr(&self, index: u8) -> usize {
        if self.lcdc & LCDC_TILES_LO != 0 {
            index as usize * 16
        } else {
            (0x1000 + (index as i8 as isize) * 16) as usize
        }
    }

    fn map_pixel(&self, map_hi: bool, x: u8, y: u8) -> u8 {
        let map = if map_hi { 0x1C00 } else { 0x1800 };
        let index = self.vram[map + (y as usize / 8) * 32 + x as usize / 8];
        self.tile_pixel(self.bg_tile_addr(index), y as usize % 8, x as usize % 8)
    }

    fn render_line(&mut self) {
        let ly = self.ly;
        let width = SCREEN_W as usize;
        // Colour indices before palette mapping; sprites need raw BG index 0.
        let mut bg = [0u8; SCREEN_W as usize];

        // On DMG, LCDC bit 0 turns off both background and window.
        if self.lcdc & LCDC_BG_ON != 0 {
            let y = self.scy.wrapping_add(ly);
            for (x, px) in bg.iter_mut().enumerate() {
                *px = self.map_pixel(self.lcdc & LCDC_BG_MAP_HI != 0, self.scx.wrapping_add(x as u8), y);
            }

            let window_visible = self.lcdc & LCDC_WIN_ON != 0 && ly >= self.wy && self.wx <= 166;
            if window_visible {
                let start = self.wx as i32 - 7;
                for (x, px) in bg.iter_mut().enumerate().skip(start.max(0) as usize) {
                    let wx = (x as i32 - start) as u8;
                    *px = self.map_pixel(self.lcdc & LCDC_WIN_MAP_HI != 0, wx, self.window_line);
                }
                self.window_line += 1;
            }
        }

        // Sprites: one pass collecting the winning sprite pixel per column.
        // `None` = no sprite pixel; otherwise (colour index, attributes).
        let mut obj: [Option<(u8, u8)>; SCREEN_W as usize] = [None; SCREEN_W as usize];
        if self.lcdc & LCDC_OBJ_ON != 0 {
            let height: i32 = if self.lcdc & LCDC_OBJ_TALL != 0 { 16 } else { 8 };
            // First 10 sprites in OAM order that overlap this line.
            let mut chosen: Vec<(usize, i32, i32)> = (0..40)
                .filter_map(|i| {
                    let y = self.oam[i * 4] as i32 - 16;
                    let x = self.oam[i * 4 + 1] as i32 - 8;
                    (ly as i32 >= y && (ly as i32) < y + height).then_some((i, x, y))
                })
                .take(MAX_SPRITES_PER_LINE)
                .collect();
            // DMG priority: smaller X wins, ties go to lower OAM index.
            chosen.sort_by_key(|&(i, x, _)| (x, i));

            for (i, sx, sy) in chosen {
                let mut tile = self.oam[i * 4 + 2];
                let attr = self.oam[i * 4 + 3];
                let mut row = ly as i32 - sy;
                if attr & ATTR_YFLIP != 0 {
                    row = height - 1 - row;
                }
                if height == 16 {
                    tile = (tile & 0xFE) + (row / 8) as u8;
                }
                for col in 0..8 {
                    let x = sx + col;
                    if !(0..width as i32).contains(&x) || obj[x as usize].is_some() {
                        continue;
                    }
                    let tx = if attr & ATTR_XFLIP != 0 { 7 - col } else { col };
                    let c = self.tile_pixel(tile as usize * 16, (row % 8) as usize, tx as usize);
                    if c != 0 {
                        obj[x as usize] = Some((c, attr));
                    }
                }
            }
        }

        for x in 0..width {
            let shade = match obj[x] {
                Some((c, attr)) if attr & ATTR_BEHIND_BG == 0 || bg[x] == 0 => {
                    let pal = if attr & ATTR_PALETTE1 != 0 { self.obp1 } else { self.obp0 };
                    (pal >> (c * 2)) & 3
                }
                _ => (self.bgp >> (bg[x] * 2)) & 3,
            };
            self.frame.set_pixel(x as u32, ly as u32, self.shades[shade as usize]);
        }
    }

    // ----- save states ------------------------------------------------------

    pub fn save(&self, w: &mut StateWriter) {
        w.bytes(&self.vram[..]);
        w.bytes(&self.oam);
        for v in [
            self.lcdc,
            self.stat,
            self.scy,
            self.scx,
            self.ly,
            self.lyc,
            self.bgp,
            self.obp0,
            self.obp1,
            self.wy,
            self.wx,
            self.mode as u8,
            self.window_line,
        ] {
            w.u8(v);
        }
        w.u32(self.dot);
        w.bool(self.stat_line);
    }

    pub fn load(&mut self, r: &mut StateReader) -> Result<(), StateError> {
        r.bytes_into(&mut self.vram[..])?;
        r.bytes_into(&mut self.oam)?;
        for v in [
            &mut self.lcdc,
            &mut self.stat,
            &mut self.scy,
            &mut self.scx,
            &mut self.ly,
            &mut self.lyc,
            &mut self.bgp,
            &mut self.obp0,
            &mut self.obp1,
            &mut self.wy,
            &mut self.wx,
        ] {
            *v = r.u8()?;
        }
        self.mode = match r.u8()? & 3 {
            0 => Mode::HBlank,
            1 => Mode::VBlank,
            2 => Mode::OamScan,
            _ => Mode::Drawing,
        };
        self.window_line = r.u8()?;
        self.dot = r.u32()?;
        self.stat_line = r.bool()?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const FRAME: u64 = DOTS_PER_LINE as u64 * LINES as u64;

    fn shade_at(ppu: &Ppu, x: u32, y: u32) -> usize {
        let i = ((y * SCREEN_W + x) * 4) as usize;
        DMG_SHADES.iter().position(|s| s[..] == ppu.frame.pixels[i..i + 4]).unwrap()
    }

    /// Tile 1 = solid colour 3, tile 2 = solid colour 1.
    fn ppu_with_tiles() -> Ppu {
        let mut p = Ppu::new();
        p.write(0xFF47, 0b11_10_01_00); // identity BG palette
        for row in 0..8 {
            p.vram[16 + row * 2] = 0xFF;
            p.vram[16 + row * 2 + 1] = 0xFF;
            p.vram[32 + row * 2] = 0xFF;
        }
        p
    }

    #[test]
    fn vblank_fires_once_per_frame_at_line_144() {
        let mut p = Ppu::new();
        let irqs = p.tick(DOTS_PER_LINE as u64 * 144 - 1);
        assert_eq!(irqs & irq::VBLANK, 0);
        assert_eq!(p.tick(1) & irq::VBLANK, irq::VBLANK);
        assert!(p.take_frame_ready());
        assert_eq!(p.read(0xFF41) & 3, Mode::VBlank as u8);
        assert_eq!(p.tick(FRAME - 1) & irq::VBLANK, 0);
        assert_eq!(p.tick(1) & irq::VBLANK, irq::VBLANK);
    }

    #[test]
    fn mode_sequence_within_a_line() {
        let mut p = Ppu::new();
        assert_eq!(p.read(0xFF41) & 3, 2);
        p.tick(80);
        assert_eq!(p.read(0xFF41) & 3, 3);
        p.tick(172);
        assert_eq!(p.read(0xFF41) & 3, 0);
        p.tick(204);
        assert_eq!(p.read(0xFF44), 1);
        assert_eq!(p.read(0xFF41) & 3, 2);
    }

    #[test]
    fn lyc_stat_interrupt() {
        let mut p = Ppu::new();
        p.write(0xFF45, 10);
        p.write(0xFF41, STAT_LYC);
        let irqs = p.tick(DOTS_PER_LINE as u64 * 10);
        assert_eq!(irqs & irq::STAT, irq::STAT);
        assert_eq!(p.read(0xFF41) & 0x04, 0x04);
    }

    #[test]
    fn background_scrolls() {
        let mut p = ppu_with_tiles();
        p.vram[0x1800] = 1; // map (0,0) = solid tile
        p.write(0xFF43, 4); // SCX = 4: tile now covers x 0..4 only
        p.tick(DOTS_PER_LINE as u64);
        assert_eq!(shade_at(&p, 0, 0), 3);
        assert_eq!(shade_at(&p, 3, 0), 3);
        assert_eq!(shade_at(&p, 4, 0), 0);
    }

    #[test]
    fn signed_tile_addressing() {
        let mut p = ppu_with_tiles();
        p.write(0xFF40, 0x81); // LCD on, BG on, 0x8800 addressing
        // Tile index 0 in signed mode lives at 0x9000 (VRAM offset 0x1000).
        for row in 0..8 {
            p.vram[0x1000 + row * 2 + 1] = 0xFF; // colour 2
        }
        p.tick(DOTS_PER_LINE as u64);
        assert_eq!(shade_at(&p, 0, 0), 2);
    }

    #[test]
    fn window_overlays_background() {
        let mut p = ppu_with_tiles();
        p.write(0xFF40, 0x91 | LCDC_WIN_ON | LCDC_WIN_MAP_HI);
        p.vram[0x1C00..0x1C20].fill(2); // window row 0 = tile 2 (colour 1)
        p.write(0xFF4A, 0); // WY
        p.write(0xFF4B, 7 + 80); // window starts at x = 80
        p.tick(DOTS_PER_LINE as u64);
        assert_eq!(shade_at(&p, 79, 0), 0);
        assert_eq!(shade_at(&p, 80, 0), 1);
    }

    #[test]
    fn sprite_priority_and_transparency() {
        let mut p = ppu_with_tiles();
        p.write(0xFF40, 0x91 | LCDC_OBJ_ON);
        p.write(0xFF48, 0b11_10_01_00);
        // Sprite 0: solid colour 1 at x=10. Sprite 1: solid colour 3 at x=6.
        p.oam[0..4].copy_from_slice(&[16, 8 + 10, 2, 0]);
        p.oam[4..8].copy_from_slice(&[16, 8 + 6, 1, 0]);
        p.tick(DOTS_PER_LINE as u64);
        // Smaller X wins where they overlap (x 10..14).
        assert_eq!(shade_at(&p, 6, 0), 3);
        assert_eq!(shade_at(&p, 12, 0), 3);
        assert_eq!(shade_at(&p, 15, 0), 1);
        assert_eq!(shade_at(&p, 20, 0), 0);
    }

    #[test]
    fn behind_bg_sprite_only_shows_over_colour_0() {
        let mut p = ppu_with_tiles();
        p.write(0xFF40, 0x91 | LCDC_OBJ_ON);
        p.write(0xFF48, 0b11_10_01_00);
        p.vram[0x1800] = 1; // BG tile at x 0..8 is colour 3
        p.oam[0..4].copy_from_slice(&[16, 8 + 4, 2, ATTR_BEHIND_BG]);
        p.tick(DOTS_PER_LINE as u64);
        assert_eq!(shade_at(&p, 5, 0), 3, "hidden behind non-zero BG");
        assert_eq!(shade_at(&p, 9, 0), 1, "visible over BG colour 0");
    }

    #[test]
    fn ten_sprite_limit() {
        let mut p = ppu_with_tiles();
        p.write(0xFF40, 0x91 | LCDC_OBJ_ON);
        p.write(0xFF48, 0b11_10_01_00);
        for i in 0..11 {
            p.oam[i * 4..i * 4 + 4].copy_from_slice(&[16, 8 + 10 * i as u8, 1, 0]);
        }
        p.tick(DOTS_PER_LINE as u64);
        assert_eq!(shade_at(&p, 90, 0), 3);
        assert_eq!(shade_at(&p, 100, 0), 0, "11th sprite is dropped");
    }

    #[test]
    fn lcd_off_blanks_and_freezes() {
        let mut p = Ppu::new();
        p.tick(1000);
        p.write(0xFF40, 0x11);
        assert_eq!(p.read(0xFF44), 0);
        assert_eq!(p.read(0xFF41) & 3, 0);
        assert_eq!(p.tick(FRAME), 0);
        assert_eq!(p.read(0xFF44), 0);
    }
}
