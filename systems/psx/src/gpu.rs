//! The GPU: 1 MB of VRAM (1024×512 pixels of 15-bit color), its two
//! command ports (GP0 draws and moves pictures, GP1 sets up the display),
//! and the software rasterizer, which stays the reference for any faster
//! renderer (docs/systems/psx/plan.md, steps 2 and 7).
//!
//! The rasterizer follows Mednafen's arithmetic (as DuckStation's and
//! SwanStation's software renderers do): polygon edges in 32.32 fixed point
//! with its rounding, colors and texture coordinates from the triangle's
//! plane at 12 bits of fraction, measured from its leftmost vertex. Where
//! ps1-tests' pictures of VRAM from hardware disagreed, hardware decided
//! (systems/psx/tests/ps1_tests.rs).
//!
//! Commands draw at once, but the GPU stays busy for as long as hardware
//! takes to draw them (psx-spx's "Drawing Timings", measured on the v2 GPU
//! of every console but the first Japanese one), and textures are read
//! through the texture cache, as Mednafen has it.

use tessera_core::Framebuffer;

use crate::draws::{DisplayInfo, Draw, DrawState, FineCorners, Recording, TextureState};
use crate::gte::Fine;

pub const VRAM_WIDTH: usize = 1024;
pub const VRAM_HEIGHT: usize = 512;

/// Ordered dithering, added to 8-bit color before it's cut to 5 bits.
const DITHER: [[i32; 4]; 4] = [
    [-4, 0, -3, 1],
    [2, -2, 3, -1],
    [-3, 1, -4, 0],
    [3, -1, 2, -2],
];

#[derive(Debug, Clone, Copy, Default)]
struct Vertex {
    x: i32,
    y: i32,
    /// Where the GTE put it, finer (PGXP), in 1/65536 of a pixel, the
    /// drawing offset added; then its depth.
    fine: Option<[i32; 3]>,
    /// Color, 8 bits a channel.
    c: [i32; 3],
    u: i32,
    v: i32,
}

/// How a primitive's pixels are colored.
#[derive(Debug, Clone, Copy)]
struct Shading {
    /// Semi-transparency mode (0 to 3), or `None` for opaque.
    semi: Option<u32>,
    texture: Option<Texture>,
    /// Texels as they are, not tinted by the color.
    raw: bool,
    dither: bool,
}

#[derive(Debug, Clone, Copy)]
struct Texture {
    /// Texture page: x in 64-pixel units, y in 256-line units, depth.
    page_x: usize,
    page_y: usize,
    depth: u32,
    /// The palette's start, in halfwords.
    clut_x: usize,
    clut_y: usize,
}

/// A transfer of pixels in progress: through GP0 into VRAM, or out of it
/// through GPUREAD.
#[derive(Debug, Clone, Copy, Default)]
struct Transfer {
    x: usize,
    y: usize,
    w: usize,
    h: usize,
    /// Pixels done.
    at: usize,
}

impl Transfer {
    fn new(xy: u32, wh: u32) -> Self {
        let w = ((wh & 0xFFFF).wrapping_sub(1) & 0x3FF) + 1;
        let h = ((wh >> 16).wrapping_sub(1) & 0x1FF) + 1;
        Self {
            x: (xy & 0x3FF) as usize,
            y: (xy >> 16 & 0x1FF) as usize,
            w: w as usize,
            h: h as usize,
            at: 0,
        }
    }

    fn done(&self) -> bool {
        self.at >= self.w * self.h
    }

    /// The next pixel's place in VRAM.
    fn next(&mut self) -> usize {
        let (dx, dy) = (self.at % self.w, self.at / self.w);
        self.at += 1;
        ((self.y + dy) & 0x1FF) * VRAM_WIDTH + ((self.x + dx) & 0x3FF)
    }
}

pub struct Gpu {
    pub vram: Box<[u16]>,
    /// The GP0 command being collected.
    command: Vec<u32>,
    /// Beside each of its words, the finer corner DMA found with it (PGXP).
    command_fine: Vec<Option<Fine>>,
    /// Pixels coming in through GP0 after a CPU-to-VRAM command.
    upload: Option<Transfer>,
    /// Pixels going out through GPUREAD after a VRAM-to-CPU command.
    download: Option<Transfer>,
    gpuread: u32,
    /// The palette as last loaded: a 4- or 8-bit texture reads its colors
    /// from here, reloaded only for another CLUT address, for an 8-bit
    /// texture after a 4-bit one loaded 16, or after GP0(01) (ps1-tests'
    /// clut-cache).
    clut_cache: Box<[u16; 256]>,
    clut_key: u32,
    clut_loaded: usize,

    /// GP0(E1): texture page, dithering, drawing to the display, texture
    /// disable and the rectangle flips.
    draw_mode: u32,
    /// GP0(E2), in 8-pixel units: mask x and y, offset x and y.
    texture_window: u32,
    draw_left: i32,
    draw_top: i32,
    draw_right: i32,
    draw_bottom: i32,
    offset_x: i32,
    offset_y: i32,
    /// GP0(E6): set the mask bit on drawn pixels, skip pixels that have it.
    force_mask: bool,
    check_mask: bool,
    /// Since the last [`Gpu::take_new_picture`], the display moved to other
    /// VRAM or something was drawn, filled, copied or loaded where it is:
    /// the game showed a new picture. For the FPS counter only, so not in
    /// save states.
    new_picture: bool,
    /// GP1(09): GP0(E1) may turn textures off.
    allow_texture_disable: bool,

    pub irq: bool,
    display_disabled: bool,
    dma_direction: u32,
    pub display_x: u32,
    pub display_y: u32,
    h_range: u32,
    v_range: u32,
    /// GP1(08).
    pub display_mode: u32,
    /// The last GP0(E2) to GP0(E5) as GP1(10) reads them back.
    info: [u32; 4],

    /// Drawing time left, in hundredths of a CPU cycle, and how much of it
    /// is the last command's (see [`Gpu::queued`]).
    busy: u64,
    last: u64,
    /// The texture cache: 256 lines of four halfwords of VRAM, each tagged
    /// with the address of its first. 4-bit textures use it as 4 lines
    /// across by 64 down, the others 8 by 32 (Mednafen; psx-spx's 64×64,
    /// 32×64 and 32×32 texels).
    tex_tags: Box<[u32; 256]>,
    tex_lines: Box<[[u16; 4]; 256]>,
    /// Texture cache misses in the primitive being drawn, for its time.
    misses: u64,
    /// The field the TV shows, which drawing in 480i leaves alone (see
    /// [`Gpu::skips`]). Set by the bus.
    pub field: bool,
    /// The parity of the VRAM rows the last drawing command drew, when it
    /// left out the TV's field; `None` when it drew every line. For the
    /// picture only (`DisplayInfo::fresh`), so not in save states.
    drawn_rows: Option<u32>,
    /// The last picture [`Gpu::display`] made before filling in the older
    /// field, to see where the newer one moved; and a spare.
    woven: (Vec<u8>, Vec<u8>),
    /// What's drawn, while a hardware renderer wants it (`draws.rs`). Not
    /// in save states: loading one starts the list over from all of VRAM.
    /// PGXP is on: triangles are recorded with their finer corners.
    pub pgxp: bool,
    pub recording: Option<Recording>,
}

/// What drawing takes on the v2 GPU, in hundredths of a CPU cycle (psx-spx's
/// "Drawing Timings"): a primitive's setup, then each row and pixel drawn.
mod cost {
    /// A texture cache line read from VRAM. An uncached texture costs 9.8
    /// to 10.9 cycles a line more than a cached one at every depth in
    /// psx-spx's table; ps1-tests' `gpu/bandwidth` comes to 8.5 to 9 in
    /// its 4-bit rectangle and 15-bit quad, and is what's checked.
    pub const MISS: u64 = 900;
    /// Loading the CLUT: 16 colors, or 256.
    pub const CLUT_16: u64 = 4000;
    pub const CLUT_256: u64 = 27000;
}

impl Default for Gpu {
    fn default() -> Self {
        Self::new()
    }
}

impl Gpu {
    pub fn new() -> Self {
        let mut gpu = Self {
            vram: vec![0; VRAM_WIDTH * VRAM_HEIGHT].into_boxed_slice(),
            command: Vec::with_capacity(16),
            command_fine: Vec::with_capacity(16),
            upload: None,
            download: None,
            gpuread: 0,
            clut_cache: Box::new([0; 256]),
            clut_key: u32::MAX,
            clut_loaded: 0,
            draw_mode: 0,
            texture_window: 0,
            draw_left: 0,
            draw_top: 0,
            draw_right: 0,
            draw_bottom: 0,
            new_picture: false,
            offset_x: 0,
            offset_y: 0,
            force_mask: false,
            check_mask: false,
            allow_texture_disable: false,
            irq: false,
            display_disabled: true,
            dma_direction: 0,
            display_x: 0,
            display_y: 0,
            h_range: 0,
            v_range: 0,
            display_mode: 0,
            info: [0; 4],
            busy: 0,
            last: 0,
            tex_tags: Box::new([u32::MAX; 256]),
            tex_lines: Box::new([[0; 4]; 256]),
            misses: 0,
            field: false,
            drawn_rows: None,
            woven: (Vec::new(), Vec::new()),
            recording: None,
            pgxp: false,
        };
        gpu.gp1(0);
        gpu
    }

    /// GPUSTAT. `odd_line` is bit 31: the line being sent to the TV, or
    /// interlaced, the odd field outside vblank. `odd_field` is the field.
    pub fn status(&self, odd_line: bool, odd_field: bool) -> u32 {
        self.status_at(self.busy, odd_line, odd_field)
    }

    /// GPUSTAT as it will read `cycles` from now if nothing is sent
    /// meanwhile, and for how many cycles after that it surely still will
    /// (only the drawing time running out changes it, and bit 31 and the
    /// field, at the frame's events).
    pub fn status_after(&self, cycles: u32, odd_line: bool, odd_field: bool) -> (u32, u32) {
        let busy = self.busy.saturating_sub(u64::from(cycles) * 100);
        let ends = [busy, busy.saturating_sub(self.last)].map(|t| t.div_ceil(100) as u32);
        let stays = ends.into_iter().filter(|&t| t > 0).min().unwrap_or(u32::MAX);
        (self.status_at(busy, odd_line, odd_field), stays)
    }

    /// GPUSTAT with `busy` hundredths of a cycle of drawing left.
    fn status_at(&self, busy: u64, odd_line: bool, odd_field: bool) -> u32 {
        let mut s = self.draw_mode & 0x7FF;
        s |= (self.force_mask as u32) << 11 | (self.check_mask as u32) << 12;
        // Interlace field: 1 while not interlaced, else 0 in the odd field
        // (OpenBIOS's 2024 shell waits for bits 13 and 31 to differ).
        s |= ((self.display_mode & 1 << 5 == 0 || !odd_field) as u32) << 13;
        s |= (self.draw_mode >> 11 & 1) << 15;
        let m = self.display_mode;
        s |= (m >> 6 & 1) << 16 | (m & 3) << 17 | (m >> 2 & 1) << 19 | (m >> 3 & 1) << 20;
        s |= (m >> 4 & 1) << 21 | (m >> 5 & 1) << 22;
        s |= (self.display_disabled as u32) << 23 | (self.irq as u32) << 24;
        // Ready for a command when done drawing, with no command or
        // transfer under way; for a DMA block once nothing waits behind
        // what's being drawn (Mednafen: the FIFO holds no whole command);
        // to send while a download has pixels left.
        let idle = busy == 0 && self.command.is_empty() && self.upload.is_none();
        let ready = busy.saturating_sub(self.last) == 0;
        let send = self.download.is_some() as u32;
        s |= (idle as u32) << 26 | send << 27 | (ready as u32) << 28;
        let request = match self.dma_direction {
            0 => 0,
            1 => 1,
            2 => ready as u32,
            _ => send,
        };
        s |= request << 25 | self.dma_direction << 29;
        s | (odd_line as u32) << 31
    }

    pub fn read(&mut self) -> u32 {
        if let Some(t) = &mut self.download {
            let lo = self.vram[t.next()] as u32;
            let hi = self.vram[t.next()] as u32;
            if t.done() {
                self.download = None;
            }
            self.gpuread = lo | hi << 16;
        }
        self.gpuread
    }

    /// The VRAM the display shows: x, y, width and height in halfwords.
    fn shown(&self) -> (i32, i32, i32, i32) {
        let m = self.display_mode;
        let width = if m & 1 << 6 != 0 { 368 } else { [256, 320, 512, 640][m as usize & 3] };
        let width = if m & 1 << 4 != 0 { width * 3 / 2 } else { width };
        let lines = (self.v_range >> 10 & 0x3FF).saturating_sub(self.v_range & 0x3FF).min(288);
        let height = if m & 0x24 == 0x24 { lines * 2 } else { lines };
        (self.display_x as i32, self.display_y as i32, width, height.max(1) as i32)
    }

    /// Drawing time passing.
    pub fn advance(&mut self, cycles: u32) {
        self.busy = self.busy.saturating_sub(u64::from(cycles) * 100);
    }

    /// The CPU cycles until the GPU is done drawing.
    pub fn busy(&self) -> u32 {
        self.busy.div_ceil(100) as u32
    }

    /// The CPU cycles until the GPU starts on the last command it was
    /// sent: until then, that command waits in its FIFO.
    pub fn queued(&self) -> u32 {
        self.busy.saturating_sub(self.last).div_ceil(100) as u32
    }

    /// Nothing for the GPU to do until `cycles` from now: what it's sent
    /// next starts then (a DMA's node arriving later).
    pub fn idle_until(&mut self, cycles: u32) {
        self.busy = self.busy.max(u64::from(cycles) * 100);
    }

    /// A command's drawing time, in hundredths of a cycle.
    fn charge(&mut self, time: u64) {
        self.busy += time;
        self.last = time;
    }

    fn clear_texture_cache(&mut self) {
        self.tex_tags.fill(u32::MAX);
    }

    /// GP0(E1)'s texture page bits, from it or a textured polygon. Another
    /// page, or a change between 4-bit textures and others (which use the
    /// cache another way), or textures turned off or on, clear the texture
    /// cache (Mednafen).
    fn set_page(&mut self, mode: u32) {
        let old = self.draw_mode;
        let changed = |m: u32| (m & 0x1F, m >> 7 & 3 == 0, m >> 11 & 1);
        if changed(old) != changed(mode) {
            self.clear_texture_cache();
        }
        self.draw_mode = mode;
    }

    /// Whether drawing leaves out line `y`: in 480i, unless GP0(E1) allows
    /// drawing to the display, the lines of the field the TV shows
    /// (Mednafen's `LineSkipTest`), so a game can draw the other field.
    fn skips(&self, y: i32) -> bool {
        self.display_mode & 0x24 == 0x24
            && self.draw_mode & 1 << 10 == 0
            && (y & 1) as u32 == (self.display_y + self.field as u32) & 1
    }

    /// The display's horizontal and vertical ranges, GP1(06h) and (07h).
    pub fn ranges(&self) -> (u32, u32) {
        (self.h_range, self.v_range)
    }

    /// Whether the game showed a new picture since the last call.
    pub fn take_new_picture(&mut self) -> bool {
        std::mem::take(&mut self.new_picture)
    }

    /// The picture on the TV: the lines a TV shows of the standard the GPU
    /// is set to, 16 to 256 in NTSC and 20 to 308 in PAL (as DuckStation
    /// crops them), with the display area of VRAM on the lines its vertical
    /// range puts it and black around it; twice the lines when interlaced
    /// at 480. Gran Turismo's PAL movies sit in the middle of the 288 lines
    /// so, not low in 240. The width is the display mode's. Black while
    /// the display is off.
    ///
    /// In 480i while drawing leaves out the TV's field, the two fields in
    /// VRAM are a frame apart, and showing both at once draws lines through
    /// anything that moves or fades (both BIOSes' intros, every 480i game in
    /// motion); a TV shows one field at a time and never shows them. So
    /// where the newer field changed since its last frame, the older one's
    /// lines are made from the newer lines above and below; where nothing
    /// moved, both stay, at full detail (a motion-adaptive deinterlacer).
    /// Only the picture: VRAM is as the console leaves it.
    pub fn display(&mut self, fb: &mut Framebuffer) {
        self.weave(fb);
        let Some(fresh) = self.display_info().fresh else {
            return;
        };
        let (mut woven, prev) = (std::mem::take(&mut self.woven.1), std::mem::take(&mut self.woven.0));
        woven.clear();
        woven.extend_from_slice(&fb.pixels);
        let (w, h) = (fb.width as usize * 4, fb.height as usize);
        let known = prev.len() == woven.len();
        for y in (0..h).filter(|&y| (self.display_y as usize + y) as u32 & 1 != fresh) {
            let up = if y > 0 { y - 1 } else { y + 1 };
            let down = if y + 1 < h { y + 1 } else { up };
            for x in (0..w).step_by(4) {
                let (a, b) = (up * w + x, down * w + x);
                let moved = !known || woven[a..a + 4] != prev[a..a + 4] || woven[b..b + 4] != prev[b..b + 4];
                if moved {
                    for c in 0..3 {
                        fb.pixels[y * w + x + c] = (woven[a + c] as u16 + woven[b + c] as u16).div_ceil(2) as u8;
                    }
                }
            }
        }
        self.woven = (woven, prev);
    }

    /// Both fields as VRAM has them.
    fn weave(&self, fb: &mut Framebuffer) {
        let m = self.display_mode;
        let width = if m & 1 << 6 != 0 {
            368
        } else {
            [256, 320, 512, 640][m as usize & 3]
        };
        let (first, last) = if m & 1 << 3 != 0 { (20, 308) } else { (16, 256) };
        let (top, bottom) = (self.v_range & 0x3FF, self.v_range >> 10 & 0x3FF);
        let scale = if m & 0x24 == 0x24 { 2 } else { 1 };
        let height = (last - first) * scale;
        if (fb.width, fb.height) != (width, height) {
            *fb = Framebuffer::new(width, height);
        }
        if self.display_disabled {
            fb.pixels.fill(0);
            return;
        }
        let deep = m & 1 << 4 != 0;
        let x0 = self.display_x as usize;
        // A line at a time, each VRAM row a whole array, so wrapping past
        // its end needs no other check.
        for (y, out) in fb.pixels.chunks_exact_mut(width as usize * 4).enumerate() {
            let line = first + y as u32 / scale;
            if line < top || line >= bottom {
                out.as_chunks_mut::<4>().0.fill([0, 0, 0, 0xFF]);
                continue;
            }
            let shown = ((line - top) * scale) as usize + y % scale as usize;
            let at = ((self.display_y as usize + shown) & 0x1FF) * VRAM_WIDTH;
            let row: &[u16; VRAM_WIDTH] = self.vram[at..at + VRAM_WIDTH].try_into().expect("a row");
            if deep {
                // 24-bit: three bytes a pixel, packed across the 16-bit
                // words.
                let byte = |i: usize| (row[(x0 + i / 2) & 0x3FF] >> (8 * (i & 1))) as u8;
                for (x, p) in out.as_chunks_mut::<4>().0.iter_mut().enumerate() {
                    *p = [byte(3 * x), byte(3 * x + 1), byte(3 * x + 2), 0xFF];
                }
            } else {
                for (x, p) in out.as_chunks_mut::<4>().0.iter_mut().enumerate() {
                    let v = row[(x0 + x) & 0x3FF];
                    let c = |s: u16| {
                        let c = (v >> s & 0x1F) as u8;
                        c << 3 | c >> 2
                    };
                    *p = [c(0), c(5), c(10), 0xFF];
                }
            }
        }
    }

    /// What [`Gpu::display`] shows, described for the hardware renderer.
    pub fn display_info(&self) -> DisplayInfo {
        let m = self.display_mode;
        let width = if m & 1 << 6 != 0 { 368 } else { [256, 320, 512, 640][m as usize & 3] };
        let (first, last) = if m & 1 << 3 != 0 { (20, 308) } else { (16, 256) };
        let lines = if m & 0x24 == 0x24 { 2 } else { 1 };
        DisplayInfo {
            width,
            height: (last - first) * lines,
            x: self.display_x,
            y: self.display_y,
            first,
            top: self.v_range & 0x3FF,
            bottom: self.v_range >> 10 & 0x3FF,
            lines,
            deep: m & 1 << 4 != 0,
            disabled: self.display_disabled,
            fresh: self.drawn_rows.filter(|_| lines == 2 && !self.display_disabled && m & 1 << 4 == 0),
        }
    }

    // --- GP1 ---------------------------------------------------------------

    pub fn gp1(&mut self, value: u32) {
        match value >> 24 & 0x3F {
            0x00 => {
                self.gp1(0x0100_0000);
                self.gp1(0x0200_0000);
                self.gp1(0x0300_0001);
                self.gp1(0x0400_0000);
                self.gp1(0x0500_0000);
                self.gp1(0x0600_0000 | 0x200 | (0x200 + 256 * 10) << 12);
                self.gp1(0x0700_0000 | 0x10 | (0x10 + 240) << 10);
                self.gp1(0x0800_0000);
                for e in 0xE1..=0xE6u32 {
                    self.gp0(e << 24);
                }
                self.allow_texture_disable = false;
                self.clear_texture_cache();
            }
            0x01 => {
                self.command.clear();
                self.upload = None;
                self.clut_key = u32::MAX;
                (self.busy, self.last) = (0, 0);
            }
            0x02 => self.irq = false,
            0x03 => self.display_disabled = value & 1 != 0,
            0x04 => self.dma_direction = value & 3,
            0x05 => {
                let (x, y) = (value & 0x3FE, value >> 10 & 0x1FF);
                self.new_picture |= (x, y) != (self.display_x, self.display_y);
                (self.display_x, self.display_y) = (x, y);
            }
            0x06 => self.h_range = value & 0xFF_FFFF,
            0x07 => self.v_range = value & 0xF_FFFF,
            0x08 => self.display_mode = value & 0xFF,
            0x09 => self.allow_texture_disable = value & 1 != 0,
            // GPU info: what GP0(E2) to GP0(E5) set, and the version (2).
            0x10..=0x1F => match value & 7 {
                2..=5 => self.gpuread = self.info[(value & 7) as usize - 2],
                7 => self.gpuread = 2,
                _ => {}
            },
            _ => {}
        }
    }

    // --- GP0 ---------------------------------------------------------------

    pub fn gp0(&mut self, word: u32) {
        self.gp0_fine(word, None);
    }

    /// A GP0 word, with where the GTE projected it finer if it's a corner
    /// (PGXP), for the recording.
    pub fn gp0_fine(&mut self, word: u32, fine: Option<Fine>) {
        if let Some(t) = &mut self.upload {
            let rect = (t.x, t.y, t.w, t.h);
            // 0.62 cycles a pixel and 1 a row: `dma/chopping`'s uploads in
            // big blocks on hardware (psx-spx's 0.87 is with blocks of 16,
            // the DMA's own speed). The last 16 words wait in the FIFO
            // while the DMA ends, as there the GPU still reads busy.
            let mut time = 0;
            for pixel in [word as u16, (word >> 16) as u16] {
                time += 62 + if t.at.is_multiple_of(t.w) { 100 } else { 0 };
                let at = t.next();
                if !(self.check_mask && self.vram[at] & 0x8000 != 0) {
                    self.vram[at] = pixel | (self.force_mask as u16) << 15;
                }
                if t.done() {
                    self.upload = None;
                    break;
                }
            }
            self.busy += time;
            self.last = self.busy.min(16 * 124);
            if self.upload.is_none() {
                self.record_pixels(rect);
            }
            return;
        }
        self.command.push(word);
        // A command begun before a state was loaded has none for its
        // words before.
        self.command_fine.resize(self.command.len() - 1, None);
        self.command_fine.push(fine);
        let op = self.command[0] >> 24;
        let complete = match op {
            0x02 => self.command.len() == 3,
            0x20..=0x3F => self.command.len() == polygon_words(op),
            0x40..=0x5F => self.line_complete(op),
            0x60..=0x7F => self.command.len() == rectangle_words(op),
            0x80..=0x9F => self.command.len() == 4,
            0xA0..=0xDF => self.command.len() == 3,
            _ => true,
        };
        if complete {
            let command = std::mem::take(&mut self.command);
            self.run(&command);
            self.command = command;
            self.command.clear();
            self.command_fine.clear();
        }
    }

    fn line_complete(&self, op: u32) -> bool {
        let shaded = op & 0x10 != 0;
        let len = self.command.len();
        if op & 0x08 == 0 {
            return len == if shaded { 4 } else { 3 };
        }
        // Polylines end at a word of 0x5xxx5xxx where a vertex (or, when
        // shaded, its color) would start, after the first two.
        let (group, first) = if shaded { (2, 5) } else { (1, 4) };
        len >= first
            && (len - 1).is_multiple_of(group)
            && self.command[len - 1] & 0xF000_F000 == 0x5000_5000
            || len >= 256
    }

    fn run(&mut self, c: &[u32]) {
        let op = c[0] >> 24;
        // Where it writes: a drawing command anywhere in the drawing area.
        let written = match op {
            0x02 => Some(((c[1] & 0x3F0) as i32, (c[1] >> 16 & 0x1FF) as i32, (c[2] & 0x3FF) as i32, (c[2] >> 16 & 0x1FF) as i32)),
            0x20..=0x7F => Some((self.draw_left, self.draw_top, self.draw_right - self.draw_left + 1, self.draw_bottom - self.draw_top + 1)),
            0x80..=0x9F => Some(((c[2] & 0x3FF) as i32, (c[2] >> 16 & 0x1FF) as i32, (c[3] & 0x3FF) as i32, (c[3] >> 16 & 0x1FF) as i32)),
            0xA0..=0xBF => Some(((c[1] & 0x3FF) as i32, (c[1] >> 16 & 0x1FF) as i32, (c[2] & 0x3FF) as i32, (c[2] >> 16 & 0x1FF) as i32)),
            _ => None,
        };
        if let Some((x, y, w, h)) = written {
            let (dx, dy, dw, dh) = self.shown();
            let shown = x < dx + dw && dx < x + w.max(1) && y < dy + dh && dy < y + h.max(1);
            self.new_picture |= shown;
            // Uploads and copies write every line: a movie has no older field.
            if shown && op >= 0x80 {
                self.drawn_rows = None;
            }
        }
        if matches!(op, 0x02 | 0x20..=0x7F) {
            let skipping = self.display_mode & 0x24 == 0x24 && self.draw_mode & 1 << 10 == 0;

            self.drawn_rows = skipping.then_some((self.display_y + self.field as u32 + 1) & 1);
        }
        match op {
            0x02 => self.fill(c),
            0x01 => {
                self.clut_key = u32::MAX;
                self.clear_texture_cache();
            }
            0x1F => self.irq = true,
            0x20..=0x3F => self.polygon(c),
            0x40..=0x5F => self.line(c),
            0x60..=0x7F => self.rectangle(c),
            0x80..=0x9F => self.copy(c),
            0xA0..=0xBF => {
                self.upload = Some(Transfer::new(c[1], c[2]));
                self.clear_texture_cache();
                self.charge(8000);
            }
            0xC0..=0xDF => {
                // 40 cycles, 2 a row and 1.09 a pixel.
                let t = Transfer::new(c[1], c[2]);
                self.download = Some(t);
                self.clear_texture_cache();
                self.charge(4000 + 200 * t.h as u64 + 109 * (t.w * t.h) as u64);
            }
            0xE1 => {
                let mut mode = c[0] & 0x3FFF;
                if !self.allow_texture_disable {
                    mode &= !(1 << 11);
                }
                self.set_page(mode);
            }
            0xE2 => {
                self.texture_window = c[0] & 0xF_FFFF;
                self.info[0] = self.texture_window;
            }
            0xE3 => {
                self.draw_left = (c[0] & 0x3FF) as i32;
                self.draw_top = (c[0] >> 10 & 0x1FF) as i32;
                self.info[1] = c[0] & 0xF_FFFF;
            }
            0xE4 => {
                self.draw_right = (c[0] & 0x3FF) as i32;
                self.draw_bottom = (c[0] >> 10 & 0x1FF) as i32;
                self.info[2] = c[0] & 0xF_FFFF;
            }
            0xE5 => {
                self.offset_x = sign11(c[0]);
                self.offset_y = sign11(c[0] >> 11);
                self.info[3] = c[0] & 0x3F_FFFF;
            }
            0xE6 => {
                self.force_mask = c[0] & 1 != 0;
                self.check_mask = c[0] & 2 != 0;
            }
            _ => {}
        }
    }

    /// GP0(02): a rectangle of one color, ignoring the drawing area and the
    /// mask; x and the width in steps of 16.
    fn fill(&mut self, c: &[u32]) {
        let color = rgb15(c[0]);
        let (x0, y0) = ((c[1] & 0x3F0) as usize, (c[1] >> 16 & 0x1FF) as usize);
        let w = (((c[2] & 0x3FF) + 15) & !15) as usize;
        let h = (c[2] >> 16 & 0x1FF) as usize;
        // 10 cycles, 5 a row and 0.08 a pixel.
        let mut time = 1000;
        for y in 0..h {
            if self.skips((y0 + y) as i32 & 0x1FF) {
                continue;
            }
            time += 500 + 8 * w as u64;
            let row = ((y0 + y) & 0x1FF) * VRAM_WIDTH;
            for x in 0..w {
                self.vram[row + ((x0 + x) & 0x3FF)] = color;
            }
        }
        self.charge(time);
        self.record_pixels((x0, y0, w, h));
    }

    /// GP0(80): a rectangle of VRAM copied elsewhere in it, with the mask.
    /// Each row goes through a buffer of 128 pixels, read before written
    /// (Mednafen), which decides what overlapping copies leave.
    fn copy(&mut self, c: &[u32]) {
        let from = Transfer::new(c[1], c[3]);
        let to = Transfer::new(c[2], c[3]);
        // 50 cycles, 21 for each VRAM page a row opens (one every 128
        // pixels across), and 1.26 a pixel, 0.25 more checking the mask.
        let pages = (from.h * from.w.div_ceil(128)) as u64;
        let pixels = (from.w * from.h) as u64;
        let pixel = if self.check_mask { 151 } else { 126 };
        self.charge(5000 + 2100 * pages + pixel * pixels);
        self.clear_texture_cache();
        let mut buffer = [0u16; 128];
        for dy in 0..from.h {
            let (src_row, dst_row) = (
                ((from.y + dy) & 0x1FF) * VRAM_WIDTH,
                ((to.y + dy) & 0x1FF) * VRAM_WIDTH,
            );
            for start in (0..from.w).step_by(128) {
                let n = (from.w - start).min(128);
                for (i, p) in buffer[..n].iter_mut().enumerate() {
                    *p = self.vram[src_row + ((from.x + start + i) & 0x3FF)];
                }
                for (i, &p) in buffer[..n].iter().enumerate() {
                    let dst = dst_row + ((to.x + start + i) & 0x3FF);
                    if !(self.check_mask && self.vram[dst] & 0x8000 != 0) {
                        self.vram[dst] = p | (self.force_mask as u16) << 15;
                    }
                }
            }
        }
        self.record_pixels((to.x, to.y, from.w, from.h));
    }

    // --- Recording ---------------------------------------------------------

    /// VRAM's rectangle at `(x, y, w, h)`, wrapping, recorded as it is now.
    fn record_pixels(&mut self, (x, y, w, h): (usize, usize, usize, usize)) {
        let Some(rec) = &mut self.recording else { return };
        let (x, y) = (x & 0x3FF, y & 0x1FF);
        let (w, h) = (w.min(VRAM_WIDTH), h.min(VRAM_HEIGHT));
        // Up to four pieces, where it wraps past the right and bottom.
        let xs = [(x, w.min(VRAM_WIDTH - x)), (0, (x + w).saturating_sub(VRAM_WIDTH))];
        let ys = [(y, h.min(VRAM_HEIGHT - y)), (0, (y + h).saturating_sub(VRAM_HEIGHT))];
        for &(py, ph) in &ys {
            for &(px, pw) in &xs {
                if pw == 0 || ph == 0 {
                    continue;
                }
                let mut data = Vec::with_capacity(pw * ph);
                for row in py..py + ph {
                    data.extend_from_slice(&self.vram[row * VRAM_WIDTH + px..row * VRAM_WIDTH + px + pw]);
                }
                rec.draws.push(Draw::Pixels { x: px as u16, y: py as u16, w: pw as u16, h: ph as u16, data });
            }
        }
    }

    /// How `shading` and the GPU's state now draw, for the recording.
    fn draw_state(&self, s: &Shading) -> DrawState {
        let interlaced = self.display_mode & 0x24 == 0x24 && self.draw_mode & 1 << 10 == 0;
        DrawState {
            area: [self.draw_left as u16, self.draw_top as u16, self.draw_right as u16, self.draw_bottom as u16],
            texture: s.texture.map(|t| TextureState {
                page_x: t.page_x as u16,
                page_y: t.page_y as u16,
                depth: t.depth as u8,
                clut_x: t.clut_x as u16,
                clut_y: t.clut_y as u16,
                window: self.texture_window,
            }),
            raw: s.raw,
            semi: s.semi.map(|m| m as u8),
            dither: s.dither,
            force_mask: self.force_mask,
            check_mask: self.check_mask,
            skip: interlaced.then_some(((self.display_y + self.field as u32) & 1) as u8),
        }
    }

    fn record(&mut self, draw: impl FnOnce(&Self) -> Draw) {
        if self.recording.is_some() {
            let d = draw(self);
            if let Some(rec) = &mut self.recording {
                rec.draws.push(d);
            }
        }
    }

    // --- Primitives --------------------------------------------------------

    fn polygon(&mut self, c: &[u32]) {
        let op = c[0] >> 24;
        let (shaded, quad, textured) = (op & 0x10 != 0, op & 0x08 != 0, op & 0x04 != 0);
        let mut v = [Vertex::default(); 4];
        let mut at = 1;
        let mut texture = None;
        for (i, vertex) in v.iter_mut().take(if quad { 4 } else { 3 }).enumerate() {
            let color = if i == 0 || !shaded {
                c[0]
            } else {
                at += 1;
                c[at - 1]
            };
            vertex.c = [
                (color & 0xFF) as i32,
                (color >> 8 & 0xFF) as i32,
                (color >> 16 & 0xFF) as i32,
            ];
            vertex.x = sign11(c[at]) + self.offset_x;
            vertex.y = sign11(c[at] >> 16) + self.offset_y;
            vertex.fine = self.fine_at(at);
            at += 1;
            if textured {
                let uv = c[at];
                vertex.u = (uv & 0xFF) as i32;
                vertex.v = (uv >> 8 & 0xFF) as i32;
                match i {
                    0 => texture = Some(uv >> 16),
                    // The second vertex's carries the texture page, which
                    // becomes GP0(E1)'s.
                    1 => {
                        let keep = self.draw_mode & !0x9FF;
                        let mut page = uv >> 16 & 0x9FF;
                        if !self.allow_texture_disable {
                            page &= !(1 << 11);
                        }
                        self.set_page(keep | page);
                    }
                    _ => {}
                }
                at += 1;
            }
        }
        let textured = textured && self.draw_mode & 1 << 11 == 0;
        let raw = op & 0x01 != 0;
        let shading = Shading {
            semi: (op & 0x02 != 0).then_some(self.draw_mode >> 5 & 3),
            texture: if textured {
                Some(self.texture(texture.unwrap_or(0)))
            } else {
                None
            },
            raw,
            dither: self.draw_mode & 1 << 9 != 0 && (shaded || (textured && !raw)),
        };
        // Setup, then each row and pixel; a quad's setup is more than one
        // triangle's, and each of its triangles costs its rows.
        let semi = shading.semi.is_some();
        let (setup, row, pixel) = match (textured, shaded) {
            (false, false) => (5000, if semi { 500 } else { 200 }, if semi { 78 } else { 52 }),
            (false, true) => (if quad { 33500 } else { 20000 }, if semi { 300 } else { 200 }, if semi { 104 } else { 101 }),
            (true, false) => (if quad { 21500 } else { 13000 }, if semi { 300 } else { 200 }, if semi { 104 } else { 101 }),
            (true, true) => (if quad { 49500 } else { 29500 }, if semi { 300 } else { 200 }, if semi { 104 } else { 101 }),
        };
        self.misses = 0;
        let (mut rows, mut pixels) = self.triangle([v[0], v[1], v[2]], shading);
        if quad {
            let (r, p) = self.triangle([v[1], v[2], v[3]], shading);
            (rows, pixels) = (rows + r, pixels + p);
        }
        self.charge(setup + row * rows + pixel * pixels + cost::MISS * self.misses);
    }

    /// The texture a primitive uses, its palette loaded into the cache.
    fn texture(&mut self, clut: u32) -> Texture {
        let m = self.draw_mode;
        let depth = m >> 7 & 3;
        let (key, count) = (clut & 0x7FFF, if depth == 0 { 16 } else { 256 });
        if depth < 2 && (key != self.clut_key || count > self.clut_loaded) {
            self.busy += if count == 16 { cost::CLUT_16 } else { cost::CLUT_256 };
            let (x, y) = ((clut as usize & 0x3F) * 16, clut as usize >> 6 & 0x1FF);
            for (i, c) in self.clut_cache.iter_mut().take(count).enumerate() {
                *c = self.vram[y * VRAM_WIDTH + ((x + i) & 0x3FF)];
            }
            (self.clut_key, self.clut_loaded) = (key, count);
        }
        Texture {
            page_x: (m as usize & 0xF) * 64,
            page_y: (m as usize >> 4 & 1) * 256,
            depth: m >> 7 & 3,
            clut_x: (clut as usize & 0x3F) * 16,
            clut_y: clut as usize >> 6 & 0x1FF,
        }
    }

    /// One triangle drawn; the rows and pixels it took.
    fn triangle(&mut self, mut v: [Vertex; 3], shading: Shading) -> (u64, u64) {
        if v[0].y > v[1].y {
            v.swap(0, 1);
        }
        if v[1].y > v[2].y {
            v.swap(1, 2);
        }
        if v[0].y > v[1].y {
            v.swap(0, 1);
        }
        let (min_x, max_x) = (
            v.iter().map(|p| p.x).min().unwrap(),
            v.iter().map(|p| p.x).max().unwrap(),
        );
        if max_x - min_x >= 1024 || v[2].y - v[0].y >= 512 {
            return (0, 0);
        }
        let (a, b, cc) = (v[0], v[1], v[2]);
        let denom =
            (b.x - a.x) as i64 * (cc.y - b.y) as i64 - (cc.x - b.x) as i64 * (b.y - a.y) as i64;
        // With PGXP, whatever corners have a finer place: the renderer
        // settles which triangles are drawn at them (`hw::settle`).
        let fine = self.pgxp.then(|| {
            Box::new(FineCorners {
                v: v.map(|p| p.fine.map_or([p.x << 16, p.y << 16], |f| [f[0], f[1]])),
                z: v.map(|p| p.fine.map_or(0, |f| f[2])),
                values: v.map(|p| [p.c[0], p.c[1], p.c[2], p.u, p.v]),
            })
        });
        if denom == 0 {
            // No pixels here, but up to one across at its finer corners:
            // left out, the ground seen nearly edge on had holes (Spyro
            // the Dragon).
            if fine.as_ref().is_some_and(|f| f.z.iter().all(|&z| z > 0)) {
                self.record(|g| Draw::Triangle {
                    v: v.map(|p| [p.x, p.y]),
                    core: [a.x, a.y],
                    base: [0; 5],
                    slopes: [[0; 2]; 5],
                    state: g.draw_state(&shading),
                    fine,
                });
            }
            return (0, 0);
        }
        // Each attribute's change a pixel right and a line down, 12 bits of
        // fraction, cut toward zero (exact on ps1-tests' triangle and
        // uv-interpolation).
        let slope = |f: fn(&Vertex) -> i32| -> (i64, i64) {
            let (fa, fb, fc) = (f(&a) as i64, f(&b) as i64, f(&cc) as i64);
            let dx = (fb - fa) * (cc.y - b.y) as i64 - (fc - fb) * (b.y - a.y) as i64;
            let dy = (b.x - a.x) as i64 * (fc - fb) - (cc.x - b.x) as i64 * (fb - fa);
            ((dx << 12) / denom, (dy << 12) / denom)
        };
        let fields: [fn(&Vertex) -> i32; 5] =
            [|p| p.c[0], |p| p.c[1], |p| p.c[2], |p| p.u, |p| p.v];
        let slopes = fields.map(slope);
        // Measured from the leftmost vertex, where the values are exact.
        let core = if b.x <= a.x {
            if cc.x <= b.x { cc } else { b }
        } else if cc.x < a.x {
            cc
        } else {
            a
        };
        let base = fields.map(|f| ((f(&core) as i64) << 12) + (1 << 11));
        self.record(|g| Draw::Triangle {
            v: [[a.x, a.y], [b.x, b.y], [cc.x, cc.y]],
            core: [core.x, core.y],
            base: base.map(|b| b as i32),
            slopes: slopes.map(|(dx, dy)| [dx.clamp(i32::MIN as i64, i32::MAX as i64) as i32, dy.clamp(i32::MIN as i64, i32::MAX as i64) as i32]),
            state: g.draw_state(&shading),
            fine,
        });

        let long_step = edge_step(cc.x - a.x, cc.y - a.y);
        let (upper_step, right_facing) = if b.y == a.y {
            (0, b.x > a.x)
        } else {
            let s = edge_step(b.x - a.x, b.y - a.y);
            (s, s > long_step)
        };
        let lower_step = if cc.y == b.y {
            0
        } else {
            edge_step(cc.x - b.x, cc.y - b.y)
        };

        let y_start = a.y.max(self.draw_top);
        let y_end = cc.y.min(self.draw_bottom + 1);
        let (mut rows, mut pixels) = (0, 0);
        for y in y_start..y_end {
            if self.skips(y) {
                continue;
            }
            let long = edge_x(a.x) + long_step * (y - a.y) as i64;
            let short = if y < b.y {
                edge_x(a.x) + upper_step * (y - a.y) as i64
            } else {
                edge_x(b.x) + lower_step * (y - b.y) as i64
            };
            let (left, right) = if right_facing {
                (long, short)
            } else {
                (short, long)
            };
            let x_start = ((left >> 32) as i32).max(self.draw_left);
            let x_end = ((right >> 32) as i32).min(self.draw_right + 1);
            if x_end > x_start {
                rows += 1;
                pixels += (x_end - x_start) as u64;
            }
            for x in x_start..x_end {
                let at = |i: usize| -> i32 {
                    let (dx, dy) = slopes[i];
                    ((base[i] + dx * (x - core.x) as i64 + dy * (y - core.y) as i64) >> 12) as i32
                        & 0xFF
                };
                self.pixel(x, y, [at(0), at(1), at(2)], (at(3), at(4)), shading);
            }
        }
        (rows, pixels)
    }

    /// The command's word `at` as a corner the GTE projected (PGXP): x and
    /// y in 1/65536 of a pixel with the drawing offset added, and its depth.
    fn fine_at(&self, at: usize) -> Option<[i32; 3]> {
        let f = self.command_fine.get(at).copied().flatten()?;
        Some([f.x + (self.offset_x << 16), f.y + (self.offset_y << 16), f.z])
    }

    fn line(&mut self, c: &[u32]) {
        let op = c[0] >> 24;
        let shaded = op & 0x10 != 0;
        let shading = Shading {
            semi: (op & 0x02 != 0).then_some(self.draw_mode >> 5 & 3),
            texture: None,
            raw: false,
            // Even one-color lines are dithered (ps1-tests' lines).
            dither: self.draw_mode & 1 << 9 != 0,
        };
        let mut points = Vec::new();
        let mut at = 1;
        let mut color = c[0];
        while at < c.len() {
            if shaded && !points.is_empty() {
                if c[at] & 0xF000_F000 == 0x5000_5000 && points.len() >= 2 {
                    break;
                }
                color = c[at];
                at += 1;
            } else if c[at] & 0xF000_F000 == 0x5000_5000 && points.len() >= 2 {
                break;
            }
            let Some(&xy) = c.get(at) else { break };
            points.push(Vertex {
                x: sign11(xy) + self.offset_x,
                y: sign11(xy >> 16) + self.offset_y,
                fine: self.fine_at(at),
                c: [
                    (color & 0xFF) as i32,
                    (color >> 8 & 0xFF) as i32,
                    (color >> 16 & 0xFF) as i32,
                ],
                ..Vertex::default()
            });
            at += 1;
        }
        // 60 cycles a segment (more shaded), 1.02 a pixel, and 3.84 for
        // each row it moves to (6.6 semi-transparent): what a vertical
        // line's 4.86 a pixel and a 1:2 slope's 3.09 come to.
        let setup = if shaded { 12500 } else { 6000 };
        let row = if shading.semi.is_some() { 660 } else { 384 };
        let mut time = 0;
        for pair in points.windows(2) {
            let (pixels, rows) = self.segment(pair[0], pair[1], shading);
            time += setup + 102 * pixels + row * rows;
        }
        self.charge(time);
    }

    /// One line drawn; its pixels, and the rows it moves to.
    fn segment(&mut self, mut p0: Vertex, mut p1: Vertex, shading: Shading) -> (u64, u64) {
        let (dx, dy) = ((p1.x - p0.x).abs(), (p1.y - p0.y).abs());
        if dx >= 1024 || dy >= 512 {
            return (0, 0);
        }
        let k = dx.max(dy);
        if p0.x >= p1.x && k > 0 {
            std::mem::swap(&mut p0, &mut p1);
        }
        let step = |d: i32| -> i64 {
            if k == 0 {
                return 0;
            }
            let mut d = (d as i64) << 32;
            if d < 0 {
                d -= k as i64 - 1;
            } else if d > 0 {
                d += k as i64 - 1;
            }
            d / k as i64
        };
        let (sx, sy) = (step(p1.x - p0.x), step(p1.y - p0.y));
        let color_step = |i: usize| {
            if k == 0 {
                0
            } else {
                (((p1.c[i] - p0.c[i]) as i64) << 12) / k as i64
            }
        };
        let sc = [color_step(0), color_step(1), color_step(2)];
        // With PGXP and an end the GTE projected, the line at its finer
        // ends, for the renderer; else its pixels as they're drawn.
        // Both ends: one alone may be a 2D line's that happens to hold a
        // corner's value (Spyro's portals show their sky as lines, and
        // those that moved left gaps across it).
        let fine = p0.fine.is_some() && p1.fine.is_some();
        if fine {
            let at = |p: Vertex| p.fine.map_or([p.x << 16, p.y << 16], |f| [f[0], f[1]]);
            self.record(|g| Draw::Line {
                v: [at(p0), at(p1)],
                colors: [p0.c.map(|c| c as u8), p1.c.map(|c| c as u8)],
                state: g.draw_state(&shading),
            });
        }
        // Half a pixel in, a hair less for x (drawn left to right) and for
        // a y that falls: where hardware's steps land (ps1-tests' lines).
        let start = |p: i32| ((p as i64) << 32) + (1 << 31);
        let (mut x, mut y) = (
            start(p0.x) - 1024,
            start(p0.y) - if sy < 0 { 1024 } else { 0 },
        );
        let mut col = p0.c.map(|c| ((c as i64) << 12) | 1 << 11);
        for _ in 0..=k {
            let (px, py) = (sign11((x >> 32) as u32), sign11((y >> 32) as u32));
            if (self.draw_left..=self.draw_right).contains(&px)
                && (self.draw_top..=self.draw_bottom).contains(&py)
                && !self.skips(py)
            {
                let color = col.map(|c| (c >> 12) as i32 & 0xFF);
                self.pixel(px, py, color, (0, 0), shading);
                if !fine {
                    self.record(|g| Draw::Rect {
                        x: px,
                        y: py,
                        w: 1,
                        h: 1,
                        u: 0,
                        v: 0,
                        flip_x: false,
                        flip_y: false,
                        color: color.map(|c| c as u8),
                        state: g.draw_state(&shading),
                    });
                }
            }
            x += sx;
            y += sy;
            for i in 0..3 {
                col[i] += sc[i];
            }
        }
        (k as u64 + 1, dy as u64)
    }

    fn rectangle(&mut self, c: &[u32]) {
        let op = c[0] >> 24;
        let textured = op & 0x04 != 0 && self.draw_mode & 1 << 11 == 0;
        let x0 = sign11(c[1]) + self.offset_x;
        let y0 = sign11(c[1] >> 16) + self.offset_y;
        let (u0, v0, clut) = if op & 0x04 != 0 {
            ((c[2] & 0xFF) as i32, (c[2] >> 8 & 0xFF) as i32, c[2] >> 16)
        } else {
            (0, 0, 0)
        };
        let (w, h) = match op >> 3 & 3 {
            0 => {
                let wh = c[c.len() - 1];
                ((wh & 0x3FF) as i32, (wh >> 16 & 0x1FF) as i32)
            }
            1 => (1, 1),
            2 => (8, 8),
            _ => (16, 16),
        };
        let color = [
            (c[0] & 0xFF) as i32,
            (c[0] >> 8 & 0xFF) as i32,
            (c[0] >> 16 & 0xFF) as i32,
        ];
        let shading = Shading {
            semi: (op & 0x02 != 0).then_some(self.draw_mode >> 5 & 3),
            texture: if textured {
                Some(self.texture(clut))
            } else {
                None
            },
            raw: op & 0x01 != 0,
            dither: false,
        };
        let (flip_x, flip_y) = (self.draw_mode & 1 << 12 != 0, self.draw_mode & 1 << 13 != 0);
        let (du, dv) = (if flip_x { -1 } else { 1 }, if flip_y { -1 } else { 1 });
        // Flipped, a rectangle starts one texel over when u is even (as
        // Mednafen has it, and ps1-tests' texture-flip shows).
        let u0 = if flip_x { u0 | 1 } else { u0 };
        // Even with PGXP a rectangle keeps whole pixels: 2D's tiles found
        // by value among the GTE's recent corners would move a fraction
        // and open seams (and games don't `SWC2` a sprite's corner).
        self.record(|g| Draw::Rect {
            x: x0,
            y: y0,
            w,
            h,
            u: u0 as u8,
            v: v0 as u8,
            flip_x,
            flip_y,
            color: color.map(|c| c as u8),
            state: g.draw_state(&shading),
        });
        let (x_start, x_end) = (x0.max(self.draw_left), (x0 + w).min(self.draw_right + 1));
        let (y_start, y_end) = (y0.max(self.draw_top), (y0 + h).min(self.draw_bottom + 1));
        // 50 cycles, 2 a row (8 semi-transparent and untextured) and 0.53
        // a pixel (0.78); opaque, in pairs, an odd width costing the even
        // one below it.
        let semi = shading.semi.is_some() && !textured;
        let (row, pixel) = if semi { (800, 78) } else { (200, 53) };
        let width = (x_end - x_start).max(0) as u64;
        let width = if shading.semi.is_some() { width } else { width & !1 };
        self.misses = 0;
        let mut rows = 0;
        for y in y_start..y_end {
            if self.skips(y) {
                continue;
            }
            rows += 1;
            let v = (v0 + dv * (y - y0)) & 0xFF;
            for x in x_start..x_end {
                let u = (u0 + du * (x - x0)) & 0xFF;
                self.pixel(x, y, color, (u, v), shading);
            }
        }
        let rows = if width > 0 { rows } else { 0 };
        self.charge(5000 + row * rows + pixel * width * rows + cost::MISS * self.misses);
    }

    // --- Pixels ------------------------------------------------------------

    fn texel(&mut self, t: &Texture, u: i32, v: i32) -> u16 {
        let w = self.texture_window;
        let (mask_x, mask_y, off_x, off_y) =
            (w & 0x1F, w >> 5 & 0x1F, w >> 10 & 0x1F, w >> 15 & 0x1F);
        let u = (u as u32 & !(mask_x * 8)) | ((off_x & mask_x) * 8);
        let v = (v as u32 & !(mask_y * 8)) | ((off_y & mask_y) * 8);
        let x = (t.page_x + (u >> (2 - t.depth.min(2))) as usize) & 0x3FF;
        let word = self.cached(((t.page_y + v as usize) & 0x1FF) * VRAM_WIDTH + x, t.depth == 0);
        match t.depth {
            0 => self.clut_cache[(word >> ((u & 3) * 4) & 0xF) as usize],
            1 => self.clut_cache[(word >> ((u & 1) * 8) & 0xFF) as usize],
            _ => word,
        }
    }

    /// The halfword of VRAM at `at`, through the texture cache: a line of
    /// four read on a miss, and kept until it's replaced or the cache
    /// cleared, though VRAM changes under it.
    fn cached(&mut self, at: usize, four_bit: bool) -> u16 {
        let line = at & !3;
        let index = if four_bit {
            (at >> 2 & 0x3) | (at >> 8 & 0xFC)
        } else {
            (at >> 2 & 0x7) | (at >> 7 & 0xF8)
        };
        if self.tex_tags[index] != line as u32 {
            self.tex_tags[index] = line as u32;
            self.tex_lines[index].copy_from_slice(&self.vram[line..line + 4]);
            self.misses += 1;
        }
        self.tex_lines[index][at & 3]
    }

    fn pixel(&mut self, x: i32, y: i32, color: [i32; 3], (u, v): (i32, i32), s: Shading) {
        let at = (y as usize & 0x1FF) * VRAM_WIDTH + (x as usize & 0x3FF);
        let back = self.vram[at];
        if self.check_mask && back & 0x8000 != 0 {
            return;
        }
        let dither = if s.dither {
            DITHER[y as usize & 3][x as usize & 3]
        } else {
            0
        };
        let cut = |c: i32| ((c + dither).clamp(0, 255) >> 3) as u16;
        let (mut out, semi) = match &s.texture {
            Some(t) => {
                let texel = self.texel(t, u, v);
                if texel == 0 {
                    return;
                }
                let out = if s.raw {
                    texel
                } else {
                    let ch = |i: u32| ((texel >> (5 * i) & 0x1F) as i32 * color[i as usize]) >> 4;
                    cut(ch(0)) | cut(ch(1)) << 5 | cut(ch(2)) << 10 | (texel & 0x8000)
                };
                (out, s.semi.filter(|_| texel & 0x8000 != 0))
            }
            None => (
                cut(color[0]) | cut(color[1]) << 5 | cut(color[2]) << 10,
                s.semi,
            ),
        };
        if let Some(mode) = semi {
            let mut blended = out & 0x8000;
            for shift in [0, 5, 10] {
                let (b, f) = ((back >> shift & 0x1F) as i32, (out >> shift & 0x1F) as i32);
                let c = match mode {
                    0 => (b + f) >> 1,
                    1 => b + f,
                    2 => b - f,
                    _ => b + (f >> 2),
                };
                blended |= (c.clamp(0, 31) as u16) << shift;
            }
            out = blended;
        }
        self.vram[at] = out | (self.force_mask as u16) << 15;
    }
}

fn polygon_words(op: u32) -> usize {
    let vertices = if op & 0x08 != 0 { 4 } else { 3 };
    let textured = (op & 0x04 != 0) as usize;
    let shaded = op & 0x10 != 0;
    1 + vertices * (1 + textured) + if shaded { vertices - 1 } else { 0 }
}

fn rectangle_words(op: u32) -> usize {
    2 + (op & 0x04 != 0) as usize + (op >> 3 & 3 == 0) as usize
}

/// The low 11 bits, signed.
fn sign11(v: u32) -> i32 {
    ((v << 21) as i32) >> 21
}

fn rgb15(c: u32) -> u16 {
    ((c >> 3 & 0x1F) | (c >> 11 & 0x1F) << 5 | (c >> 19 & 0x1F) << 10) as u16
}

/// An edge's x at a vertex, in 32.32 fixed point, just short of the next
/// whole pixel: pixels from there rightward are inside.
fn edge_x(x: i32) -> i64 {
    ((x as i64) << 32) + ((1 << 32) - (1 << 11))
}

/// An edge's change in x a line, rounded away from zero.
fn edge_step(dx: i32, dy: i32) -> i64 {
    let mut d = (dx as i64) << 32;
    if d < 0 {
        d -= dy as i64 - 1;
    } else if d > 0 {
        d += dy as i64 - 1;
    }
    d / dy as i64
}

crate::state::fields!(Transfer { x, y, w, h, at });
crate::state::fields!(Gpu {
    command,
    upload,
    download,
    gpuread,
    clut_cache,
    clut_key,
    clut_loaded,
    draw_mode,
    texture_window,
    draw_left,
    draw_top,
    draw_right,
    draw_bottom,
    offset_x,
    offset_y,
    force_mask,
    check_mask,
    allow_texture_disable,
    irq,
    display_disabled,
    dma_direction,
    display_x,
    display_y,
    h_range,
    v_range,
    display_mode,
    info,
    busy,
    last,
    tex_tags,
    tex_lines,
    field,
});

#[cfg(test)]
mod tests {
    use super::*;

    fn gpu() -> Gpu {
        let mut g = Gpu::new();
        g.gp0(0xE300_0000);
        g.gp0(0xE400_0000 | 511 << 10 | 1023);
        g
    }

    #[test]
    fn a_triangle_leaves_out_its_right_and_bottom_edges() {
        let mut g = gpu();
        // A flat white right triangle with its corner at (10, 10).
        for w in [0x20FF_FFFF, 10 | 10 << 16, 14 | 10 << 16, 10 | 14 << 16] {
            g.gp0(w);
        }
        let white = 0x7FFF;
        let px = |g: &Gpu, x: usize, y: usize| g.vram[y * VRAM_WIDTH + x];
        assert_eq!(px(&g, 10, 10), white);
        assert_eq!(px(&g, 13, 10), white);
        assert_eq!(px(&g, 14, 10), 0);
        assert_eq!(px(&g, 10, 13), white);
        assert_eq!(px(&g, 10, 14), 0);
        let drawn = g.vram.iter().filter(|&&p| p == white).count();
        assert_eq!(drawn, 4 + 3 + 2 + 1);
    }

    #[test]
    fn a_triangle_flat_in_whole_pixels_is_recorded_only_with_finer_corners() {
        // Along line 20 in whole pixels; half a pixel tall finer.
        let corners = [(10, 20, 0), (30, 20, 0x8000), (50, 20, 0)];
        let recorded = |pgxp: bool, depth: i32| {
            let mut g = gpu();
            g.pgxp = pgxp;
            g.recording = Some(Recording { draws: Vec::new(), full: false });
            g.gp0(0x20FF_FFFF);
            for (x, y, past) in corners {
                let word = x as u32 | (y as u32) << 16;
                g.gp0_fine(word, (depth > 0).then_some(Fine { word, x: x << 16, y: (y << 16) + past, z: depth }));
            }
            assert!(g.vram.iter().all(|&p| p == 0), "the console draws nothing");
            g.recording.unwrap().draws.len()
        };
        assert_eq!(recorded(true, 4096), 1);
        assert_eq!(recorded(true, 0), 0);
        assert_eq!(recorded(false, 4096), 0);
    }

    #[test]
    fn a_new_picture_is_a_flip_or_a_draw_where_the_display_is() {
        let mut g = Gpu::new();
        g.gp1(0x0800_0001); // 320 wide
        g.take_new_picture();
        // Drawing area at y 256, the display at 0: the back buffer.
        g.gp0(0xE300_0000 | 256 << 10);
        g.gp0(0xE400_0000 | 319 | 495 << 10);
        g.gp0(0x6000_00FF);
        g.gp0(0);
        g.gp0(16 | 16 << 16);
        assert!(!g.take_new_picture());
        // Flip to it: a new picture; flipping to where it is isn't.
        g.gp1(0x0500_0000 | 256 << 10);
        assert!(g.take_new_picture());
        g.gp1(0x0500_0000 | 256 << 10);
        assert!(!g.take_new_picture());
        // A fill where it's shown (a movie's frame loaded there, say) is.
        g.gp0(0x0200_0000);
        g.gp0(260 << 16);
        g.gp0(16 | 16 << 16);
        assert!(g.take_new_picture());
    }

    /// `display` as it was first written, a pixel at a time: the faster
    /// one must match it.
    fn display_by_pixel(g: &Gpu, fb: &mut Framebuffer) {
        let m = g.display_mode;
        let width = if m & 1 << 6 != 0 { 368 } else { [256, 320, 512, 640][m as usize & 3] };
        let (first, last) = if m & 1 << 3 != 0 { (20, 308) } else { (16, 256) };
        let (top, bottom) = (g.v_range & 0x3FF, g.v_range >> 10 & 0x3FF);
        let scale = if m & 0x24 == 0x24 { 2 } else { 1 };
        let height = (last - first) * scale;
        *fb = Framebuffer::new(width, height);
        if g.display_disabled {
            return;
        }
        let deep = m & 1 << 4 != 0;
        for y in 0..height as usize {
            let line = first + y as u32 / scale;
            if line < top || line >= bottom {
                for x in 0..width {
                    fb.set_pixel(x, y as u32, [0, 0, 0, 0xFF]);
                }
                continue;
            }
            let shown = ((line - top) * scale) as usize + y % scale as usize;
            let row = ((g.display_y as usize + shown) & 0x1FF) * VRAM_WIDTH;
            for x in 0..width as usize {
                let rgb = if deep {
                    let byte = |i: usize| {
                        let word = g.vram[row + ((g.display_x as usize + i / 2) & 0x3FF)];
                        (word >> (8 * (i & 1))) as u8
                    };
                    [byte(3 * x), byte(3 * x + 1), byte(3 * x + 2)]
                } else {
                    let p = g.vram[row + ((g.display_x as usize + x) & 0x3FF)];
                    [0, 5, 10].map(|s| {
                        let c = (p >> s & 0x1F) as u8;
                        c << 3 | c >> 2
                    })
                };
                fb.set_pixel(x as u32, y as u32, [rgb[0], rgb[1], rgb[2], 0xFF]);
            }
        }
    }

    #[test]
    fn the_display_matches_converting_a_pixel_at_a_time() {
        let mut g = gpu();
        let mut seed = 0x2545_F491_4F6C_DD1Du64;
        let mut next = move || {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            seed as u32
        };
        for v in g.vram.iter_mut() {
            *v = next() as u16;
        }
        g.gp1(0x0300_0000);
        for mode in 0..0x80u32 {
            // The area anywhere, wrapping past VRAM's right and bottom
            // edges too, and the vertical range anywhere.
            let (x, y) = (next() & 0x3FE, next() & 0x1FF);
            g.gp1(0x0500_0000 | x | y << 10);
            let (top, len) = (next() % 300, next() % 300);
            g.gp1(0x0700_0000 | top | (top + len).min(0x3FF) << 10);
            g.gp1(0x0800_0000 | mode);
            let (mut fast, mut slow) = (Framebuffer::new(1, 1), Framebuffer::new(1, 1));
            g.display(&mut fast);
            display_by_pixel(&g, &mut slow);
            assert_eq!((fast.width, fast.height), (slow.width, slow.height), "mode {mode:#x}");
            assert!(fast.pixels == slow.pixels, "mode {mode:#x}, area at ({x}, {y}), lines {top} to {}", top + len);
        }
    }

    #[test]
    fn the_display_shows_its_area_of_vram() {
        let mut g = gpu();
        g.gp1(0x0300_0000); // display on
        g.gp1(0x0500_0000 | 16 | 8 << 10); // starts at (16, 8)
        g.gp1(0x0800_0001); // 320 wide
        g.vram[8 * VRAM_WIDTH + 17] = 0x1F; // red, one pixel in
        let mut fb = Framebuffer::new(1, 1);
        g.display(&mut fb);
        assert_eq!((fb.width, fb.height), (320, 240));
        assert_eq!(&fb.pixels[4..8], &[0xFF, 0, 0, 0xFF]);
        assert_eq!(&fb.pixels[..4], &[0, 0, 0, 0xFF]);
    }

    #[test]
    fn pal_shows_288_lines_with_the_area_on_its_own() {
        let mut g = gpu();
        g.gp1(0x0300_0000);
        g.gp1(0x0500_0000);
        g.gp1(0x0800_0009); // 320 wide, PAL
        g.gp1(0x0700_0000 | 68 | 260 << 10); // lines 68 to 260
        g.vram[0] = 0x1F; // red, the area's first pixel
        let mut fb = Framebuffer::new(1, 1);
        g.display(&mut fb);
        assert_eq!((fb.width, fb.height), (320, 288));
        let at = |y: usize| fb.pixels[y * 320 * 4..y * 320 * 4 + 4].to_vec();
        assert_eq!(at(47), [0, 0, 0, 0xFF], "line 67, above the area");
        assert_eq!(at(48), [0xFF, 0, 0, 0xFF]);
    }

    #[test]
    fn pixels_go_in_and_come_back_out() {
        let mut g = gpu();
        g.gp0(0xA000_0000);
        g.gp0(5 | 7 << 16);
        g.gp0(3 | 1 << 16);
        g.gp0(0x0002_0001);
        g.gp0(0x0000_0003);
        assert_eq!(
            &g.vram[7 * VRAM_WIDTH + 5..7 * VRAM_WIDTH + 9],
            &[1, 2, 3, 0]
        );
        g.gp0(0xC000_0000);
        g.gp0(5 | 7 << 16);
        g.gp0(2 | 1 << 16);
        assert_ne!(g.status(false, false) & 1 << 27, 0);
        assert_eq!(g.read(), 0x0002_0001);
        assert_eq!(g.status(false, false) & 1 << 27, 0);
    }

    #[test]
    fn status_after_matches_the_time_passing() {
        // Two rectangles of 5,550 cycles, DMA requests following room.
        let drawing = || {
            let mut g = gpu();
            g.gp1(0x0400_0002);
            for _ in 0..2 {
                g.gp0(0x6000_0000);
                g.gp0(0);
                g.gp0(100 | 100 << 16);
            }
            g
        };
        let g = drawing();
        // From cycles along, what it reads stays until it says.
        for cycles in [0, 1, 5549, 5550, 5551, 11_099, 11_100, 11_101, 20_000] {
            let (status, stays) = g.status_after(cycles, true, false);
            for later in [0, 1, stays.saturating_sub(1), stays].into_iter().map(|d| cycles.saturating_add(d)).filter(|&t| t < 30_000) {
                let mut h = drawing();
                h.advance(later);
                let same = h.status(true, false) == status;
                assert_eq!(same, later - cycles < stays, "{cycles} + {}", later - cycles);
            }
        }
    }

    #[test]
    fn drawing_keeps_the_gpu_busy_for_its_time() {
        let mut g = gpu();
        assert_ne!(g.status(false, false) & 1 << 26, 0);
        // A flat 100×100 rectangle: 50 cycles, 2 a row, 0.53 a pixel.
        g.gp0(0x6000_0000);
        g.gp0(0);
        g.gp0(100 | 100 << 16);
        assert_eq!(g.busy(), 50 + 200 + 5300);
        assert_eq!(g.status(false, false) & 1 << 26, 0);
        assert_ne!(g.status(false, false) & 1 << 28, 0);
        // Another waits behind it: no room for a DMA block until it starts.
        g.gp0(0x6000_0000);
        g.gp0(0);
        g.gp0(100 | 100 << 16);
        assert_eq!(g.status(false, false) & 1 << 28, 0);
        g.advance(5550);
        assert_ne!(g.status(false, false) & 1 << 28, 0);
        g.advance(5550);
        assert_ne!(g.status(false, false) & 1 << 26, 0);
    }

    #[test]
    fn textures_come_through_the_cache_until_it_is_cleared() {
        let mut g = gpu();
        let texel = |g: &mut Gpu| {
            // A raw 15-bit 1×1 rectangle from texture page 1 (64, 0).
            g.gp0(0xE100_0101);
            g.gp0(0x6500_0000);
            g.gp0(0);
            g.gp0(0);
            g.gp0(1 | 1 << 16);
            g.vram[0]
        };
        g.vram[64] = 0x1234;
        assert_eq!(texel(&mut g), 0x1234);
        // A fill leaves the cache as it was; GP0(01) clears it.
        g.gp0(0x0200_00FF);
        g.gp0(64);
        g.gp0(16 | 1 << 16);
        assert_eq!(texel(&mut g), 0x1234);
        g.gp0(0x0100_0000);
        assert_eq!(texel(&mut g), 0x001F);
    }

    #[test]
    fn drawing_in_480i_leaves_the_shown_field_alone() {
        let mut g = gpu();
        g.gp1(0x0800_0027);
        let fill = |g: &mut Gpu| {
            g.gp0(0x0200_00FF);
            g.gp0(0);
            g.gp0(16 | 4 << 16);
        };
        // The even field shown: only odd lines drawn.
        fill(&mut g);
        let column = |g: &Gpu| (0..4).map(|y| g.vram[y * VRAM_WIDTH]).collect::<Vec<_>>();
        assert_eq!(column(&g), [0, 0x1F, 0, 0x1F]);
        // Drawing to the display allowed: every line.
        g.gp0(0xE100_0400);
        fill(&mut g);
        assert_eq!(column(&g), [0x1F; 4]);
    }
}
