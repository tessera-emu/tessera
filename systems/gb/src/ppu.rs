//! Picture processing unit, DMG and CGB.
//!
//! In CGB mode (a Color game) VRAM has two banks, the background map's
//! second bank holds each tile's attributes (palette, bank, flips,
//! priority), colors come from 8 background and 8 sprite palettes of 15-bit
//! RGB, and LCDC bit 0 becomes the background's master priority.
//!
//! Timing: each of the 154 lines is 456 dots (T-cycles). Visible lines 0-143
//! go OAM scan (mode 2, 80 dots) → drawing (mode 3, 172 dots plus the
//! scroll, window and sprite penalties) → HBlank (mode 0); lines 144-153 are
//! VBlank (mode 1). STAT interrupts fire on the rising edge of the combined
//! STAT line, which reproduces the "STAT blocking" behavior games rely on.
//!
//! Mode 3 runs a pixel FIFO dot by dot (`fifo`), so registers changed in
//! the middle of a line show where hardware shows them. Not modeled yet:
//! the blank first frame after enabling the LCD.
//!
//! The CPU is kept out of VRAM and OAM while the PPU uses them, to the dot
//! (`vram_read_blocked` and the rest).

use tessera_core::{Framebuffer, StateError, StateReader, StateWriter};
use tessera_cpu::sm83::irq;

use crate::{SCREEN_H, SCREEN_W};

mod fifo;

use fifo::Mode3;

const DOTS_PER_LINE: u32 = 456;
const MODE2_END: u32 = 80;
/// Where mode 3 ends with no scroll, window or sprites.
const VBLANK_START: u8 = 144;
/// Where the dot counter starts when the LCD is switched on. Starting at 3
/// puts the CPU's accesses 3 dots into each 4-dot step of a line, where
/// Mooneye's `intr_2_mode0_timing_sprites` says they fall.
const LCD_ON_DOT: u32 = 3;
/// LY reads the next line this many dots before the line ends.
const LY_EARLY: u32 = 4;
/// On a Color, the dot of line 143 where the mode 2 STAT source fires for
/// line 144: an M-cycle before VBlank.
const COLOR_LINE_144_OAM: u32 = DOTS_PER_LINE - 4;
/// The dot of a line where the next line's mode 2 STAT interrupt fires, for
/// lines 1-143: a dot before mode 2 (SameBoy's timing; Mealybug Tearoom's
/// tests make up for line 0's coming later).
const EARLY_OAM: u32 = DOTS_PER_LINE - 1;
/// The mode 0 STAT interrupt fires this many dots after STAT shows mode 0
/// (SameBoy's timing; Mooneye's `hblank_ly_scx_timing` checks it).
const HBLANK_IRQ_DELAY: u32 = 1;
/// A halted DMG samples interrupts this many dots into each M-cycle, and
/// sees later ones an M-cycle later (SameBoy's CPU).
const HALT_SAMPLE: u32 = 2;
/// Line 153 reads as LY 153 for this many dots, then as 0 (the LY=153 quirk).
const LY_153_DOTS: u32 = 4;
const LINES: u8 = 154;
const MAX_SPRITES_PER_LINE: usize = 10;

/// The four shades of the original DMG screen, lightest first.
pub const DMG_SHADES: [[u8; 4]; 4] =
    [[0xE0, 0xF8, 0xD0, 0xFF], [0x88, 0xC0, 0x70, 0xFF], [0x34, 0x68, 0x56, 0xFF], [0x08, 0x18, 0x20, 0xFF]];

/// Selectable screen palettes: (setting id, label, shades lightest first).
pub const PALETTES: &[(&str, &str, [[u8; 4]; 4])] = &[
    ("dmg", "Original (green)", DMG_SHADES),
    ("pocket", "Pocket (gray)", [[0xC4, 0xCF, 0xA1, 0xFF], [0x8B, 0x95, 0x6D, 0xFF], [0x4D, 0x53, 0x3C, 0xFF], [0x1F, 0x1F, 0x1F, 0xFF]]),
    ("gray", "Grayscale", [[0xFF, 0xFF, 0xFF, 0xFF], [0xAA, 0xAA, 0xAA, 0xFF], [0x55, 0x55, 0x55, 0xFF], [0x00, 0x00, 0x00, 0xFF]]),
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

// OAM attribute bits (and the CGB background map's, for flips and priority)
const ATTR_CGB_PALETTE: u8 = 0x07;
const ATTR_CGB_BANK: u8 = 1 << 3;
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
    /// Two 8 KiB banks; the DMG only uses the first.
    pub vram: Box<[u8; 0x4000]>,
    pub oam: [u8; 0xA0],
    /// CGB mode: a Color game on a Color.
    pub cgb: bool,
    /// Game Boy Color hardware, in CGB mode or running an original game.
    pub color_hw: bool,
    /// VBK (0xFF4F): the bank the CPU sees at 0x8000.
    pub vram_bank: u8,
    /// Palette RAM: 8 palettes x 4 colors x 2 bytes (RGB555, low byte
    /// first), and the index registers (bit 7 auto-increment).
    bg_pal: [u8; 64],
    obj_pal: [u8; 64],
    /// Palette RAM as RGBA, kept in step with it.
    bg_rgba: [[u8; 4]; 32],
    obj_rgba: [[u8; 4]; 32],
    bcps: u8,
    ocps: u8,
    /// OPRI (0xFF6C): 0 sprites by OAM order (CGB), 1 by X (DMG).
    opri: u8,
    /// Mimic the Color's LCD, which washes colors out (a user setting).
    color_correction: bool,
    /// Mode 3 just ended on a visible line: HDMA moves a block.
    hblank_started: bool,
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
    /// The first line after the LCD was switched on, which has no OAM scan.
    first_line: bool,
    /// STAT's LY=LYC bit as it stood when the LCD was switched off; it
    /// holds until the LCD is back on.
    lyc_flag_off: bool,
    /// Mode 3's pixel pipeline (`fifo`).
    m3: Box<Mode3>,
    /// LY has matched WY with the window on this frame: the window can
    /// start on this and later lines.
    wy_triggered: bool,
    /// `boundary()`, cached for `tick`'s fast path.
    next_boundary: u32,
    /// The window's internal line counter: one up each time the window
    /// starts on a line, from 0xFF at the frame's start.
    window_line: u8,
    /// Previous state of the combined STAT interrupt line.
    stat_line: bool,
    /// The CPU is halted (set by the system before each CPU step): it sees
    /// some interrupts later (`sample_irqs`, `update_stat_line`).
    pub cpu_halted: bool,
    /// The first dot of this line's HBlank, the one after mode 3's last.
    hblank_dot: u32,
    /// Interrupts a halted DMG sees an M-cycle late (`HALT_SAMPLE`).
    late_irqs: u8,
    frame: Framebuffer,
    frame_ready: bool,
    /// The shades drawn (0-3, after the palettes), for a Super Game Boy to
    /// color; `None` on the others.
    pub shades_out: Option<Box<[u8; (SCREEN_W * SCREEN_H) as usize]>>,
    /// Colors for the four shades (a user setting, not saved in states).
    shades: [[u8; 4]; 4],
    /// Colors the Color's boot ROM picked for an original game, as palette
    /// RAM bytes: background palette 0, then OBJ palettes 0 and 1 (see
    /// `set_boot_colors`; not saved in states).
    boot_colors: Option<[u8; 24]>,
    /// What original games are drawn in: the four colors for the
    /// background, OBJ palette 0 and OBJ palette 1. Worked out from
    /// `shades` or `boot_colors`.
    dmg_colors: [[[u8; 4]; 4]; 3],
}

impl Ppu {
    /// State at boot-ROM handoff.
    pub fn new() -> Self {
        let mut ppu = Self {
            vram: Box::new([0; 0x4000]),
            oam: [0; 0xA0],
            cgb: false,
            color_hw: false,
            vram_bank: 0,
            // The CGB boot ROM leaves the background palettes white.
            bg_pal: std::array::from_fn(|i| if i % 2 == 0 { 0xFF } else { 0x7F }),
            obj_pal: [0xFF; 64],
            bg_rgba: [[0; 4]; 32],
            obj_rgba: [[0; 4]; 32],
            bcps: 0,
            ocps: 0,
            opri: 0,
            color_correction: true,
            hblank_started: false,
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
            first_line: false,
            lyc_flag_off: false,
            m3: Box::default(),
            wy_triggered: false,
            next_boundary: MODE2_END,
            window_line: 0xFF,
            stat_line: false,
            cpu_halted: false,
            hblank_dot: 0,
            late_irqs: 0,
            frame: Framebuffer::new(SCREEN_W, SCREEN_H),
            frame_ready: false,
            shades_out: None,
            shades: DMG_SHADES,
            boot_colors: None,
            dmg_colors: [DMG_SHADES; 3],
        };
        ppu.update_cgb_colors();
        ppu.clear_frame();
        ppu
    }

    /// Put the PPU at `dot` of line `ly`, in VBlank, where a boot ROM leaves
    /// it as the game starts.
    pub fn hand_off(&mut self, ly: u8, dot: u32) {
        self.mode = Mode::VBlank;
        self.ly = ly;
        self.dot = dot;
        self.next_boundary = self.next_work();
    }

    /// The line and the dot in it.
    #[cfg(test)]
    pub fn position(&self) -> (u8, u32) {
        (self.ly, self.dot)
    }

    pub fn frame(&self) -> &Framebuffer {
        &self.frame
    }

    pub fn set_shades(&mut self, shades: [[u8; 4]; 4]) {
        self.shades = shades;
        self.update_dmg_colors();
    }

    pub fn set_color_correction(&mut self, on: bool) {
        self.color_correction = on;
        self.update_dmg_colors();
        self.update_cgb_colors();
    }

    /// Draw original games in the colors the Color's boot ROM picked
    /// (`boot_palettes` from a run of it), or in the screen palette (`None`).
    pub fn set_boot_colors(&mut self, colors: Option<[u8; 24]>) {
        self.boot_colors = colors;
        self.update_dmg_colors();
    }

    /// The palettes the Color's boot ROM sets up for an original game:
    /// background palette 0, then OBJ palettes 0 and 1.
    /// Put BG palette 0 and OBJ palettes 0 and 1 (24 bytes, as
    /// `boot_palettes` returns them) in palette RAM, with the palette index
    /// registers where the Color's boot ROM leaves them for an original
    /// game (BCPS 0x88, OCPS 0x90: it wrote 8 and 16 bytes).
    pub fn set_compat_palettes(&mut self, palettes: [u8; 24]) {
        self.bg_pal[..8].copy_from_slice(&palettes[..8]);
        self.obj_pal[..16].copy_from_slice(&palettes[8..]);
        self.update_cgb_colors();
        self.bcps = 0x88;
        self.ocps = 0x90;
    }

    /// BCPS or OCPS as a Color in DMG compatibility mode reads them: their
    /// data registers are locked, but the index registers still read back.
    pub fn compat_palette_index(&self, addr: u16) -> u8 {
        0x40 | if addr == 0xFF68 { self.bcps } else { self.ocps }
    }

    pub fn boot_palettes(&self) -> [u8; 24] {
        let mut out = [0; 24];
        out[..8].copy_from_slice(&self.bg_pal[..8]);
        out[8..].copy_from_slice(&self.obj_pal[..16]);
        out
    }

    fn update_dmg_colors(&mut self) {
        self.dmg_colors = match self.boot_colors {
            Some(raw) => {
                let mut ram = [0u8; 64];
                ram[..24].copy_from_slice(&raw);
                std::array::from_fn(|p| std::array::from_fn(|i| self.color(&ram, p as u8, i as u8)))
            }
            None => [self.shades; 3],
        };
    }

    fn update_cgb_colors(&mut self) {
        self.bg_rgba = std::array::from_fn(|i| self.color(&self.bg_pal, i as u8 / 4, i as u8 % 4));
        self.obj_rgba = std::array::from_fn(|i| self.color(&self.obj_pal, i as u8 / 4, i as u8 % 4));
    }

    /// True once after each visible line's drawing ends; clears the flag.
    pub fn take_hblank(&mut self) -> bool {
        std::mem::take(&mut self.hblank_started)
    }

    /// The VRAM byte the CPU sees at `addr` (0x8000-0x9FFF).
    pub fn vram_index(&self, addr: u16) -> usize {
        self.vram_bank as usize * 0x2000 + (addr - 0x8000) as usize
    }

    /// Where the CPU can't reach VRAM and OAM (blocked reads give 0xFF and
    /// blocked writes are lost), as Mooneye's `lcdon_timing` and
    /// `lcdon_write_timing` map it. The first line after the LCD is switched
    /// on has no OAM scan, so nothing is blocked before its mode 3.
    ///
    /// VRAM reads: mode 3, and the last 4 dots of the scan before it.
    pub fn vram_read_blocked(&self) -> bool {
        self.vram_write_blocked() || (self.scanning() && self.dot >= MODE2_END - 4)
    }

    /// VRAM writes: mode 3.
    pub fn vram_write_blocked(&self) -> bool {
        self.lcd_on() && self.mode == Mode::Drawing
    }

    /// OAM reads: the scan, mode 3, and the last 4 dots of a line whose
    /// next line scans (as LY changes).
    pub fn oam_read_blocked(&self) -> bool {
        let next_scan = self.lcd_on()
            && self.mode == Mode::HBlank
            && self.ly + 1 < VBLANK_START
            && self.dot >= DOTS_PER_LINE - LY_EARLY;
        self.vram_write_blocked() || self.scanning() || next_scan
    }

    /// OAM writes: the scan but its last 4 dots, and mode 3.
    pub fn oam_write_blocked(&self) -> bool {
        self.vram_write_blocked() || (self.scanning() && self.dot < MODE2_END - 4)
    }

    /// In a line's OAM scan, with the LCD on.
    fn scanning(&self) -> bool {
        self.lcd_on() && self.mode == Mode::OamScan && !self.first_line
    }

    /// The DMG's OAM corruption bug: an M-cycle in which the CPU reads OAM
    /// (`read`), or writes it or puts an OAM address on the bus from its
    /// increment/decrement unit (otherwise), during the OAM scan scrambles
    /// the rows around the one the scan reads then, a row of 8 bytes per
    /// M-cycle. Only the pattern depends on what the CPU did, not the
    /// address or the value. The patterns are SameBoy's, from hardware (Pan
    /// Docs describes the write one and a simpler read one); reads differ
    /// between DMG revisions, and these are the DMG-CPU B's.
    pub fn oam_bug(&mut self, read: bool) {
        if !self.scanning() {
            return;
        }
        // The scan reads row 1 in the first M-cycle (row 0, objects 0 and
        // 1, is never corrupted) and row 20, past the end, in the last.
        let row = (self.dot / 4) as usize + 1;
        if row >= 20 {
            return;
        }
        if read { self.oam_bug_read(row * 8) } else { self.oam_bug_write(row * 8) }
    }

    /// The 16-bit word `i` words from byte `at` of OAM.
    fn oam_word(&self, at: usize, i: isize) -> u16 {
        let a = at.wrapping_add_signed(2 * i);
        u16::from_le_bytes([self.oam[a], self.oam[a + 1]])
    }

    fn set_oam_word(&mut self, at: usize, i: isize, v: u16) {
        let a = at.wrapping_add_signed(2 * i);
        self.oam[a..a + 2].copy_from_slice(&v.to_le_bytes());
    }

    /// Copy the 8-byte row at byte `from` to byte `to`.
    fn copy_oam_row(&mut self, from: usize, to: usize) {
        self.oam.copy_within(from..from + 8, to);
    }

    /// A write (or an increment): the row at byte `r` gets a scrambled
    /// first word and the preceding row's other three.
    fn oam_bug_write(&mut self, r: usize) {
        let w = |i| self.oam_word(r, i);
        let (a, b, c) = (w(0), w(-4), w(-2));
        self.set_oam_word(r, 0, ((a ^ c) & (b ^ c)) ^ c);
        self.oam.copy_within(r - 6..r, r + 2);
    }

    /// A read: the preceding row is scrambled, how depending on where the
    /// row is, and copied over this one (and, for some rows, the ones
    /// before it).
    fn oam_bug_read(&mut self, r: usize) {
        let w = |s: &Self, i| s.oam_word(r, i);
        match r & 0x18 {
            0x10 => {
                if r < 0x98 {
                    let (a, b, c, d) = (w(self, -8), w(self, -4), w(self, 0), w(self, -2));
                    self.set_oam_word(r, -4, (b & (a | c | d)) | (a & c & d));
                    self.copy_oam_row(r - 8, r - 16);
                }
            }
            0x00 => {
                if r < 0x98 {
                    let v = if r == 0x40 {
                        // SameBoy's DMG that reads zeros where others vary.
                        let (b, c, d, e) = (w(self, 0), w(self, -2), w(self, -3), w(self, -4));
                        let (f, g, h) = (w(self, -7), w(self, -8), w(self, -16));
                        (e & (h | g | (!d & f) | c | b)) | (c & g & h)
                    } else {
                        let (a, b, c, d, e) = (w(self, 0), w(self, -2), w(self, -4), w(self, -8), w(self, -16));
                        match r {
                            0x20 => (c & (a | b | d | e)) | (a & b & d & e),
                            0x60 => (c & (a | b | d | e)) | (b & d & e),
                            _ => c | (a & b & d & e),
                        }
                    };
                    self.set_oam_word(r, -4, v);
                    self.copy_oam_row(r - 8, r - 16);
                    self.copy_oam_row(r - 8, r - 32);
                }
            }
            _ => {
                let (a, b, c) = (w(self, 0), w(self, -4), w(self, -2));
                let v = b | (a & c);
                self.set_oam_word(r, -4, v);
                self.set_oam_word(r, 0, v);
            }
        }
        self.copy_oam_row(r - 8, r);
        if r == 0x80 {
            self.copy_oam_row(r, 0);
        }
    }

    /// STAT's mode bits. The first line after the LCD is switched on reads
    /// mode 0 where its scan would be (Mooneye's `lcdon_timing`).
    fn stat_mode(&self) -> u8 {
        match self.mode {
            _ if !self.lcd_on() => 0,
            Mode::OamScan if self.first_line => 0,
            mode => mode as u8,
        }
    }

    /// STAT's LY=LYC bit, which reads 0 while LY changes (the last 4 dots
    /// of a line).
    fn coincidence(&self) -> bool {
        if !self.lcd_on() {
            return self.lyc_flag_off;
        }
        self.ly_compared() == self.lyc && self.dot < DOTS_PER_LINE - LY_EARLY
    }

    pub fn lcd_on(&self) -> bool {
        self.lcdc & LCDC_LCD_ON != 0
    }

    /// True once per VBlank; clears the flag.
    pub fn take_frame_ready(&mut self) -> bool {
        std::mem::take(&mut self.frame_ready)
    }

    fn clear_frame(&mut self) {
        let blank = if self.cgb { [0xFF; 4] } else { self.dmg_colors[0][0] };
        for px in self.frame.pixels.as_chunks_mut::<4>().0 {
            px.copy_from_slice(&blank);
        }
    }

    /// Advance by `cycles` dots. Returns interrupt bits to request.
    #[inline]
    pub fn tick(&mut self, cycles: u64) -> u8 {
        if !self.lcd_on() {
            return 0;
        }
        // Most ticks fall between boundaries, where nothing but the dot
        // counter changes.
        if self.dot as u64 + cycles < self.next_boundary as u64 {
            self.dot += cycles as u32;
            return 0;
        }
        self.tick_to_boundaries(cycles)
    }

    #[inline(never)]
    fn tick_to_boundaries(&mut self, cycles: u64) -> u8 {
        let mut irqs = std::mem::take(&mut self.late_irqs);
        let mut left = cycles;
        while left > 0 {
            let raised = if self.mode == Mode::Drawing {
                // Mode 3 lasts until its pipeline has put out the line.
                let to = self.dot + left as u32;
                self.run_mode3_to(to);
                if !self.m3.done() {
                    self.dot = to;
                    break;
                }
                let end = self.m3.at.max(self.dot);
                if end > to {
                    self.dot = to;
                    break;
                }
                left -= (end - self.dot) as u64;
                self.dot = end;
                self.advance()
            } else {
                let boundary = self.boundary();
                let step = (boundary - self.dot).min(left as u32);
                self.dot += step;
                left -= step as u64;
                if self.dot < boundary {
                    break;
                }
                let mode_end = if self.mode == Mode::OamScan { MODE2_END } else { DOTS_PER_LINE };
                if boundary < mode_end { self.update_stat_line() } else { self.advance() }
            };
            irqs |= self.sample_irqs(raised, cycles - left);
        }
        self.next_boundary = self.next_work();
        irqs
    }

    /// Which of the interrupts raised `at` dots into this tick the CPU sees
    /// now; a halted DMG's late ones wait for the next tick.
    fn sample_irqs(&mut self, raised: u8, at: u64) -> u8 {
        if self.cpu_halted && !self.color_hw && at > HALT_SAMPLE as u64 {
            self.late_irqs |= raised;
            return 0;
        }
        raised
    }

    /// Where `tick` has to stop next: at once with interrupts to deliver,
    /// else at the next boundary.
    fn next_work(&self) -> u32 {
        if self.late_irqs != 0 { self.dot } else { self.boundary() }
    }

    /// The next dot where `tick` has work: a mode change, a new line, or
    /// line 153's LY turning to 0.
    fn boundary(&self) -> u32 {
        match self.mode {
            Mode::OamScan => MODE2_END,
            Mode::Drawing => self.mode3_end_bound().max(self.dot),
            Mode::VBlank if self.ly == LINES - 1 && self.dot < LY_153_DOTS => LY_153_DOTS,
            Mode::HBlank if self.dot < self.hblank_dot + HBLANK_IRQ_DELAY => self.hblank_dot + HBLANK_IRQ_DELAY,
            Mode::HBlank if self.color_hw && self.ly == VBLANK_START - 1 && self.dot < COLOR_LINE_144_OAM => COLOR_LINE_144_OAM,
            Mode::HBlank if self.ly + 1 < VBLANK_START && self.dot < EARLY_OAM => EARLY_OAM,
            Mode::HBlank | Mode::VBlank => DOTS_PER_LINE,
        }
    }

    /// LY as the CPU reads it: the next line's number from `LY_EARLY` dots
    /// before the line ends (Mooneye's `hblank_ly_scx_timing`).
    fn ly_read(&self) -> u8 {
        if !self.lcd_on() {
            return self.ly;
        }
        if self.dot >= DOTS_PER_LINE - LY_EARLY {
            return if self.ly + 1 == LINES { 0 } else { self.ly + 1 };
        }
        self.ly_compared()
    }

    /// LY as LYC sees it: line 153 reads as 0 after its first
    /// `LY_153_DOTS` dots, so LYC=0 matches there, a line early.
    fn ly_compared(&self) -> u8 {
        if self.ly == LINES - 1 && self.dot >= LY_153_DOTS { 0 } else { self.ly }
    }

    /// Handle reaching the end of the current mode.
    fn advance(&mut self) -> u8 {
        let mut irqs = 0;
        match self.mode {
            Mode::OamScan => {
                self.mode = Mode::Drawing;
                self.start_mode3();
            }
            Mode::Drawing => {
                self.finish_mode3();
                self.mode = Mode::HBlank;
                self.hblank_started = true;
                self.hblank_dot = self.dot + 1;
            }
            Mode::HBlank | Mode::VBlank => {
                self.dot = 0;
                self.ly += 1;
                self.first_line = false;
                if self.ly == VBLANK_START {
                    self.mode = Mode::VBlank;
                    self.frame_ready = true;
                    irqs |= irq::VBLANK;
                } else if self.ly == LINES {
                    self.ly = 0;
                    self.window_line = 0xFF;
                    self.wy_triggered = false;
                    self.mode = Mode::OamScan;
                } else if self.mode == Mode::HBlank {
                    self.mode = Mode::OamScan;
                }
                self.wy_check();
            }
        }
        irqs | self.update_stat_line()
    }

    /// The window can start from the line where LY matches WY with the
    /// window on, until the frame ends.
    fn wy_check(&mut self) {
        if self.lcd_on() && self.lcdc & LCDC_WIN_ON != 0 && self.ly == self.wy && self.ly < VBLANK_START {
            self.wy_triggered = true;
        }
    }

    /// Recompute the STAT interrupt line; request STAT on a rising edge.
    fn update_stat_line(&mut self) -> u8 {
        // With the LCD off the line holds where it was, so switching it
        // back on only interrupts if the line rises then (Mooneye's
        // `stat_lyc_onoff`).
        if !self.lcd_on() {
            return 0;
        }
        // The mode 2 source also fires as line 144 starts, with VBlank, or on
        // a Color an M-cycle before it (Mooneye's `vblank_stat_intr-GS` and
        // `-C`).
        let line_144 = if self.color_hw {
            self.ly == VBLANK_START - 1 && self.dot >= COLOR_LINE_144_OAM
        } else {
            self.ly == VBLANK_START && self.dot == 0
        };
        // On lines 1-143 it fires a dot before mode 2 shows, at the end of
        // the line before; line 0's fires as it starts. A halted CPU sees
        // the early one an M-cycle later, as if it fired with line 0's
        // timing: a DMG by `HALT_SAMPLE`, and a Color because it takes an
        // M-cycle to wake (SameBoy's CPU; Mooneye's
        // `intr_2_mode0_timing_sprites` checks it).
        let early = self.mode == Mode::HBlank && self.ly + 1 < VBLANK_START && self.dot >= EARLY_OAM && !(self.color_hw && self.cpu_halted);
        let oam = (self.mode == Mode::OamScan && !self.first_line) || early || line_144;
        let line = (self.stat & STAT_LYC != 0 && self.ly_compared() == self.lyc)
            || (self.stat & STAT_HBLANK != 0 && self.mode == Mode::HBlank && self.dot >= self.hblank_dot + HBLANK_IRQ_DELAY)
            || (self.stat & STAT_VBLANK != 0 && self.mode == Mode::VBlank)
            || (self.stat & STAT_OAM != 0 && oam);
        let rising = line && !self.stat_line;
        self.stat_line = line;
        if rising { irq::STAT } else { 0 }
    }

    pub fn read(&self, addr: u16) -> u8 {
        match addr {
            0xFF40 => self.lcdc,
            0xFF41 => 0x80 | self.stat | (self.coincidence() as u8) << 2 | self.stat_mode(),
            0xFF42 => self.scy,
            0xFF43 => self.scx,
            0xFF44 => self.ly_read(),
            0xFF45 => self.lyc,
            0xFF47 => self.bgp,
            0xFF48 => self.obp0,
            0xFF49 => self.obp1,
            0xFF4A => self.wy,
            0xFF4B => self.wx,
            0xFF4F if self.cgb => 0xFE | self.vram_bank,
            0xFF68 if self.cgb => 0x40 | self.bcps,
            0xFF69 if self.cgb => self.bg_pal[(self.bcps & 0x3F) as usize],
            0xFF6A if self.cgb => 0x40 | self.ocps,
            0xFF6B if self.cgb => self.obj_pal[(self.ocps & 0x3F) as usize],
            0xFF6C if self.cgb => 0xFE | self.opri,
            _ => 0xFF,
        }
    }

    /// Store a palette byte and step the index if auto-increment is on.
    fn write_palette(ram: &mut [u8; 64], index: &mut u8, value: u8) {
        ram[(*index & 0x3F) as usize] = value;
        if *index & 0x80 != 0 {
            *index = 0x80 | (index.wrapping_add(1) & 0x3F);
        }
    }

    /// Returns interrupt bits to request (writes can trigger STAT).
    pub fn write(&mut self, addr: u16, value: u8) -> u8 {
        let draws = matches!(addr, 0xFF40 | 0xFF42 | 0xFF43 | 0xFF47..=0xFF4B | 0xFF69 | 0xFF6B);
        let lcd_off = addr == 0xFF40 && value & LCDC_LCD_ON == 0;
        if draws && !lcd_off && self.lcd_on() && self.mode == Mode::Drawing && !self.m3.done() {
            self.write_in_mode3(addr, value);
        } else {
            // These reach the pipeline too, at no particular dot.
            if matches!(addr, 0xFF4A | 0xFF6C) {
                self.catch_up();
            }
            self.set_register(addr, value);
        }
        self.next_boundary = self.next_work();
        self.update_stat_line()
    }

    /// A register mode 3 reads, written while it runs. The pipeline catches
    /// up to the write first, and where in the M-cycle the new value lands
    /// depends on the register and the model: SameBoy's write conflicts
    /// (`Core/sm83_cpu.c`), with the dot the M-cycle starts on as `d`.
    fn write_in_mode3(&mut self, addr: u16, value: u8) {
        // The value it already has changes nothing, whenever it lands.
        if matches!(addr, 0xFF42 | 0xFF43 | 0xFF47..=0xFF49) && self.read(addr) == value {
            return;
        }
        let d = self.dot;
        let dmg = !self.color_hw;
        match addr {
            // DMG palettes: for a dot, the old and new values ORed.
            0xFF47..=0xFF49 if dmg => {
                self.run_mode3(d.saturating_sub(2));
                let old = self.read(addr);
                self.set_register(addr, old | value);
                self.run_mode3(d.saturating_sub(1));
                self.set_register(addr, value);
            }
            0xFF47..=0xFF49 => {
                self.run_mode3(d.saturating_sub(1));
                self.set_register(addr, value);
            }
            // DMG LCDC: it lands 2 dots early, but for the first of them the
            // background can only turn on, the window can only turn off, and
            // objects don't change (fitted to Mealybug Tearoom's tests;
            // SameBoy holds all bits but the background's for that dot).
            0xFF40 if dmg => {
                let mut old = self.lcdc;
                self.run_mode3(d.saturating_sub(2));
                let objects_off = value & LCDC_OBJ_ON == 0;
                if objects_off && (self.m3.at_line_start() || self.m3.during_obj_fetch) {
                    old &= !LCDC_OBJ_ON;
                }
                // The line's first pixel sees the background bit at once.
                if self.m3.at_line_start() {
                    old = (old & !LCDC_BG_ON) | (value & LCDC_BG_ON);
                }
                let first = (value & !(LCDC_OBJ_ON | LCDC_WIN_ON))
                    | (old & (LCDC_OBJ_ON | LCDC_BG_ON))
                    | (old & value & LCDC_WIN_ON);
                if old & LCDC_WIN_ON != 0 && value & LCDC_WIN_ON == 0 && self.m3.window_fetching() {
                    self.m3.no_window_insertion = true;
                }
                self.set_register(addr, first);
                self.run_mode3(d.saturating_sub(1));
                self.set_register(addr, value);
            }
            // A Color's LCDC: while bit 4 changes, the fetcher reads
            // glitched data for a dot (`tile_sel_glitch`), and the object
            // size lands a dot after the rest (fitted to Mealybug Tearoom's
            // m3_lcdc_obj_size_change_scx).
            0xFF40 => {
                let old = self.lcdc;
                self.run_mode3(d);
                self.set_register(addr, (value & !LCDC_OBJ_TALL) | (old & LCDC_OBJ_TALL));
                self.m3.tile_sel_glitch = (old ^ value) & LCDC_TILES_LO != 0;
                self.run_mode3(d + 1);
                self.m3.tile_sel_glitch = false;
                self.set_register(addr, value);
            }
            // DMG SCY: 2 dots early (fitted to Mealybug's m3_scy_change;
            // SameBoy has 1).
            0xFF42 if dmg => {
                self.run_mode3(d.saturating_sub(2));
                self.set_register(addr, value);
            }
            0xFF43 if dmg => {
                self.run_mode3(d.saturating_sub(2));
                self.set_register(addr, value);
            }
            0xFF4B if dmg => {
                self.run_mode3(d);
                self.set_register(addr, value);
                self.m3.wx_just_changed = true;
                self.run_mode3(d + 1);
                self.m3.wx_just_changed = false;
            }
            0xFF4B => {
                self.run_mode3(d + 1);
                self.set_register(addr, value);
            }
            _ => {
                self.run_mode3(d);
                self.set_register(addr, value);
            }
        }
    }

    fn set_register(&mut self, addr: u16, value: u8) {
        match addr {
            0xFF40 => {
                let was_on = self.lcd_on();
                let lyc_flag = self.coincidence();
                // A DMG turning objects off stops an object fetch.
                if !self.color_hw && self.lcdc & !value & LCDC_OBJ_ON != 0 && self.mode == Mode::Drawing {
                    self.abort_obj_fetch();
                }
                self.lcdc = value;
                if was_on && !self.lcd_on() {
                    self.lyc_flag_off = lyc_flag;
                    self.ly = 0;
                    self.dot = 0;
                    self.mode = Mode::HBlank;
                    self.wy_triggered = false;
                    self.clear_frame();
                    self.frame_ready = true;
                } else if !was_on && self.lcd_on() {
                    self.ly = 0;
                    self.dot = LCD_ON_DOT;
                    self.window_line = 0xFF;
                    self.wy_triggered = false;
                    self.m3.end_line_window(false);
                    self.mode = Mode::OamScan;
                    self.first_line = true;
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
            0xFF4F if self.cgb => self.vram_bank = value & 1,
            0xFF68 if self.cgb => self.bcps = value & 0xBF,
            0xFF69 if self.cgb => {
                let i = (self.bcps & 0x3F) / 2;
                Self::write_palette(&mut self.bg_pal, &mut self.bcps, value);
                self.bg_rgba[i as usize] = self.color(&self.bg_pal, i / 4, i % 4);
            }
            0xFF6A if self.cgb => self.ocps = value & 0xBF,
            0xFF6B if self.cgb => {
                let i = (self.ocps & 0x3F) / 2;
                Self::write_palette(&mut self.obj_pal, &mut self.ocps, value);
                self.obj_rgba[i as usize] = self.color(&self.obj_pal, i / 4, i % 4);
            }
            0xFF6C if self.cgb => self.opri = value & 1,
            _ => {}
        }
        if matches!(addr, 0xFF40 | 0xFF4A) {
            self.wy_check();
        }
    }

    // ----- rendering --------------------------------------------------------

    /// A palette color as RGBA. With correction, the Color LCD's look
    /// (higan's formula): colors mixed a little and the brightest toned down.
    fn color(&self, ram: &[u8; 64], palette: u8, index: u8) -> [u8; 4] {
        let at = (palette as usize * 4 + index as usize) * 2;
        let c = ram[at] as u16 | (ram[at + 1] as u16) << 8;
        let (r, g, b) = ((c & 0x1F) as u32, (c >> 5 & 0x1F) as u32, (c >> 10 & 0x1F) as u32);
        if self.color_correction {
            let mix = |v: u32| (v.min(960) >> 2) as u8;
            [mix(r * 26 + g * 4 + b * 2), mix(g * 24 + b * 8), mix(r * 6 + g * 4 + b * 22), 0xFF]
        } else {
            let up = |v: u32| (v << 3 | v >> 2) as u8;
            [up(r), up(g), up(b), 0xFF]
        }
    }

    // ----- save states ------------------------------------------------------

    pub fn save(&self, w: &mut StateWriter) {
        w.bytes(&self.vram[..]);
        w.bool(self.cgb);
        w.u8(self.vram_bank);
        w.bytes(&self.bg_pal);
        w.bytes(&self.obj_pal);
        w.u8(self.bcps);
        w.u8(self.ocps);
        w.u8(self.opri);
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
        w.bool(self.first_line);
        w.bool(self.lyc_flag_off);
        w.bool(self.wy_triggered);
        self.m3.save(w);
    }

    /// `version` 4 states are from before CGB support: one VRAM bank.
    pub fn load(&mut self, r: &mut StateReader, version: u16) -> Result<(), StateError> {
        if version < 5 {
            r.bytes_into(&mut self.vram[..0x2000])?;
            // Saved by a DMG-mode machine, whatever this one runs as.
            self.cgb = false;
            self.vram_bank = 0;
        } else {
            r.bytes_into(&mut self.vram[..])?;
            self.cgb = r.bool()?;
            self.vram_bank = r.u8()? & 1;
            r.bytes_into(&mut self.bg_pal)?;
            r.bytes_into(&mut self.obj_pal)?;
            self.bcps = r.u8()?;
            self.ocps = r.u8()?;
            self.opri = r.u8()?;
        }
        self.update_cgb_colors();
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
        self.dot = r.u32()?.min(DOTS_PER_LINE - 1);
        self.stat_line = r.bool()?;
        self.first_line = version >= 7 && r.bool()?;
        self.lyc_flag_off = version >= 7 && r.bool()?;
        if version >= 7 {
            self.wy_triggered = r.bool()?;
            self.m3.load(r)?;
        } else {
            // The window's line counter counted lines drawn; now it counts
            // from 0xFF. Mode 3 in progress starts over from the line's start.
            self.window_line = self.window_line.wrapping_sub(1);
            self.wy_triggered = self.lcdc & LCDC_WIN_ON != 0 && self.ly >= self.wy;
            if self.mode == Mode::Drawing {
                self.start_mode3();
                self.run_mode3(self.dot);
            }
        }
        self.next_boundary = self.next_work();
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

    /// Tile 1 = solid color 3, tile 2 = solid color 1.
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
    fn line_144s_mode_2_stat_comes_an_m_cycle_early_on_a_color() {
        for color_hw in [false, true] {
            let mut p = Ppu::new();
            p.color_hw = color_hw;
            p.write(0xFF41, STAT_OAM);
            // Past line 143's own mode 2 interrupt.
            p.tick(DOTS_PER_LINE as u64 * 143 + MODE2_END as u64);
            let early = p.tick(DOTS_PER_LINE as u64 - 4 - MODE2_END as u64);
            let at_vblank = p.tick(4);
            assert_eq!(at_vblank & irq::VBLANK, irq::VBLANK);
            let stat = if color_hw { early } else { at_vblank };
            assert_eq!(stat & irq::STAT, irq::STAT, "color_hw {color_hw}");
            assert_eq!((early | at_vblank) & irq::STAT, irq::STAT, "once");
            if color_hw {
                assert_eq!(at_vblank & irq::STAT, 0, "not again at VBlank");
            }
        }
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
    fn palette_change_in_mode_3_shows_from_that_column() {
        let mut p = ppu_with_tiles();
        p.vram[0x1800..0x1C00].fill(1); // every map tile solid color 3
        // Pixel x goes out on dot 92 + x, and a DMG takes a palette write
        // a dot before the M-cycle it's made in.
        p.tick(80 + 12 + 100);
        p.write(0xFF47, 0); // every color now shade 0
        p.tick(DOTS_PER_LINE as u64);
        assert_eq!(shade_at(&p, 98, 0), 3);
        assert_eq!(shade_at(&p, 99, 0), 0);
        assert_eq!(shade_at(&p, 159, 0), 0);
    }

    #[test]
    fn line_153_reads_as_0_after_4_dots() {
        let mut p = Ppu::new();
        p.write(0xFF45, 0);
        p.write(0xFF41, STAT_LYC);
        // `Ppu::new` starts on line 0 with LY=LYC, so the line is already high.
        p.tick(DOTS_PER_LINE as u64 * 153);
        assert_eq!(p.read(0xFF44), 153);
        assert_eq!(p.read(0xFF41) & 0x04, 0);
        let irqs = p.tick(LY_153_DOTS as u64);
        assert_eq!(p.read(0xFF44), 0);
        assert_eq!(p.read(0xFF41) & 0x04, 0x04);
        assert_eq!(irqs & irq::STAT, irq::STAT);
        // Line 0 itself doesn't interrupt again: the line stays high.
        assert_eq!(p.tick((DOTS_PER_LINE - LY_153_DOTS) as u64 + 8) & irq::STAT, 0);
        assert_eq!(p.read(0xFF44), 0);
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
            p.vram[0x1000 + row * 2 + 1] = 0xFF; // color 2
        }
        p.tick(DOTS_PER_LINE as u64);
        assert_eq!(shade_at(&p, 0, 0), 2);
    }

    #[test]
    fn window_overlays_background() {
        let mut p = ppu_with_tiles();
        p.write(0xFF40, 0x91 | LCDC_WIN_ON | LCDC_WIN_MAP_HI);
        p.vram[0x1C00..0x1C20].fill(2); // window row 0 = tile 2 (color 1)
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
        // Sprite 0: solid color 1 at x=10. Sprite 1: solid color 3 at x=6.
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
    fn behind_bg_sprite_only_shows_over_color_0() {
        let mut p = ppu_with_tiles();
        p.write(0xFF40, 0x91 | LCDC_OBJ_ON);
        p.write(0xFF48, 0b11_10_01_00);
        p.vram[0x1800] = 1; // BG tile at x 0..8 is color 3
        p.oam[0..4].copy_from_slice(&[16, 8 + 4, 2, ATTR_BEHIND_BG]);
        p.tick(DOTS_PER_LINE as u64);
        assert_eq!(shade_at(&p, 5, 0), 3, "hidden behind non-zero BG");
        assert_eq!(shade_at(&p, 9, 0), 1, "visible over BG color 0");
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

    fn rgb_at(ppu: &Ppu, x: u32, y: u32) -> [u8; 4] {
        let i = ((y * SCREEN_W + x) * 4) as usize;
        ppu.frame.pixels[i..i + 4].try_into().unwrap()
    }

    /// A CGB PPU with BG palette 2 color 3 = pure red and OBJ palette 5
    /// color 1 = pure blue, raw colors.
    fn cgb_ppu() -> Ppu {
        let mut p = Ppu::new();
        p.cgb = true;
        p.set_color_correction(false);
        p.write(0xFF68, 0x80 | (2 * 8 + 3 * 2));
        p.write(0xFF69, 0x1F);
        p.write(0xFF69, 0x00);
        p.write(0xFF6A, 5 * 8 + 2); // palette 5, color 1, low byte
        p.write(0xFF6B, 0x00);
        p.write(0xFF6A, 5 * 8 + 3);
        p.write(0xFF6B, 0x7C);
        p
    }

    #[test]
    fn cgb_palettes_and_tile_attributes() {
        let mut p = cgb_ppu();
        assert_eq!(p.read(0xFF68), 0x40 | 0x80 | (2 * 8 + 3 * 2 + 2), "auto-increment stepped twice");
        // Tile 1 in VRAM bank 1: solid color 3 in its top row only.
        p.vram[0x2000 + 16] = 0xFF;
        p.vram[0x2000 + 17] = 0xFF;
        p.vram[0x1800] = 1;
        p.vram[0x2000 + 0x1800] = 2 | ATTR_CGB_BANK; // palette 2, bank 1
        p.vram[0x1801] = 1;
        p.vram[0x2000 + 0x1801] = 2 | ATTR_CGB_BANK | ATTR_YFLIP; // flipped: row 0 is blank
        p.tick(DOTS_PER_LINE as u64);
        assert_eq!(rgb_at(&p, 0, 0), [0xFF, 0, 0, 0xFF], "red from palette 2, tile from bank 1");
        assert_ne!(rgb_at(&p, 8, 0), [0xFF, 0, 0, 0xFF], "y-flipped tile shows its blank row");
    }

    #[test]
    fn cgb_sprite_priority() {
        let mut p = cgb_ppu();
        p.write(0xFF40, 0x91 | LCDC_OBJ_ON);
        for row in 0..8 {
            p.vram[16 + row * 2] = 0xFF; // tile 1: color 1
            p.vram[32 + row * 2] = 0xFF; // tile 2: color 3
            p.vram[32 + row * 2 + 1] = 0xFF;
        }
        p.vram[0x1800] = 2; // BG x 0..8: color 3
        p.vram[0x2000 + 0x1800] = 2 | ATTR_BEHIND_BG; // with BG priority
        p.oam[0..4].copy_from_slice(&[16, 8, 1, 5]); // sprite at x 0, OBJ palette 5
        p.oam[4..8].copy_from_slice(&[16, 8 + 8, 1, 5]); // sprite at x 8, over BG color 0
        p.tick(DOTS_PER_LINE as u64);
        assert_eq!(rgb_at(&p, 2, 0), [0xFF, 0, 0, 0xFF], "the BG tile's priority bit wins");
        assert_eq!(rgb_at(&p, 10, 0), [0, 0, 0xFF, 0xFF], "the sprite shows over color 0");
        p.write(0xFF40, 0x90 | LCDC_OBJ_ON); // master priority off
        p.write(0xFF41, 0);
        p.tick(FRAME);
        assert_eq!(rgb_at(&p, 2, 0), [0, 0, 0xFF, 0xFF], "LCDC bit 0 clear: sprites on top");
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
