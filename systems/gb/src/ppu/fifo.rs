//! Mode 3 dot by dot: the background fetcher, the background and object
//! pixel FIFOs, and object fetches.
//!
//! A port of SameBoy's (Lior Halphon, MIT: `Core/display.c`): which
//! register each step reads, and on which dot. SameBoy fails 9 of Mealybug
//! Tearoom's 24 tests on a DMG; where this differs from it, it's to pass
//! them, partly after DocBoy (Docheinstein, MIT: `ppu.cpp`), which does.
//!
//! The pipeline runs behind the rest of the PPU: it catches up when the CPU
//! writes a register it reads (see `Ppu::write`), and otherwise only when
//! mode 3 could end (`mode3_end_bound`).

use tessera_core::{StateError, StateReader, StateWriter};

use super::{
    ATTR_BEHIND_BG, ATTR_CGB_BANK, ATTR_CGB_PALETTE, ATTR_PALETTE1, ATTR_XFLIP, ATTR_YFLIP, LCDC_BG_MAP_HI, LCDC_BG_ON,
    LCDC_OBJ_ON, LCDC_OBJ_TALL, LCDC_TILES_LO, LCDC_WIN_MAP_HI, LCDC_WIN_ON, MAX_SPRITES_PER_LINE, MODE2_END, Mode,
    Ppu, SCREEN_W,
};

/// The line dot mode 3's pipeline starts on: 4 dots into mode 3 as STAT
/// shows it (fitted to Mooneye's mode 3 timing and Mealybug Tearoom's).
pub(super) const START: u32 = MODE2_END + 4;

/// How far before the M-cycle it's made in a register write can land.
const WRITE_LAG: u32 = 2;

/// Fetcher steps. A VRAM read takes 2 dots: the address on the first, the
/// byte on the second.
const TILE_T1: u8 = 0;
const TILE_T2: u8 = 1;
const LOW_T1: u8 = 2;
const LOW_T2: u8 = 3;
const HIGH_T1: u8 = 4;
const HIGH_T2: u8 = 5;
const PUSH: u8 = 6;

/// Where the pixel position starts: 16 before the screen's left edge, the
/// first 8 being the junk the first fetch replaces.
const POS_START: u8 = (-16i8) as u8;

#[derive(Clone, Copy, Default)]
struct BgPixel {
    color: u8,
    palette: u8,
    priority: bool,
}

#[derive(Clone, Copy, Default)]
struct ObjPixel {
    color: u8,
    palette: u8,
    behind_bg: bool,
    /// CGB OAM-order priority: the lower wins. 0 for all under the DMG's
    /// X-order, where the first fetched wins.
    order: u8,
}

/// Where the pipeline resumes after a wait.
#[derive(Clone, Copy, PartialEq, Eq, Default, Debug)]
enum Step {
    /// A new dot: does the window start here?
    #[default]
    Window,
    /// The rest of the dot's setup, then objects.
    Insert,
    /// An object to fetch at this position, else a pixel.
    Objects,
    /// An object's fetch waits for the background fetch to finish.
    ObjWait,
    ObjAttrs,
    ObjLow,
    ObjHigh,
    ObjPush,
    /// A pixel out, and the fetcher on.
    Pixel,
    Done,
}

impl Step {
    const ALL: [Step; 10] = [
        Step::Window,
        Step::Insert,
        Step::Objects,
        Step::ObjWait,
        Step::ObjAttrs,
        Step::ObjLow,
        Step::ObjHigh,
        Step::ObjPush,
        Step::Pixel,
        Step::Done,
    ];
}

/// Mode 3's state on the current line.
#[derive(Clone, Default)]
pub(super) struct Mode3 {
    bg: [BgPixel; 8],
    bg_head: u8,
    bg_len: u8,
    obj: [ObjPixel; 8],
    obj_head: u8,
    obj_len: u8,
    /// The fetcher's position in the line, from `POS_START` (wrapping).
    pos: u8,
    /// The LCD's column, which a DMG can make lag `pos`.
    lcd_x: u8,
    fetcher: u8,
    tile: u8,
    attrs: u8,
    data: [u8; 2],
    map_addr: u16,
    data_addr: u16,
    /// LCDC bit 4 at the last tile data fetch, and the last byte fetched
    /// with it on or for an object (`tile_sel_glitch`).
    last_tileset: bool,
    glitch_data: u8,
    /// The window has started on this line (SameBoy's `wx_triggered`).
    window: bool,
    window_tile_x: u8,
    window_fetching: bool,
    insert_bg_pixel: bool,
    fractional: bool,
    /// This line's objects, as (OAM X, OAM Y, index): by X descending, the
    /// next to fetch last.
    objs: [[u8; 3]; MAX_SPRITES_PER_LINE],
    n_objs: u8,
    obj_tile: u8,
    obj_flags: u8,
    obj_addr: u16,
    obj_data: [u8; 2],
    pub(super) during_obj_fetch: bool,
    /// A Color's fetcher skips its reads on the dot WX matches.
    wx_glitch: bool,
    step: Step,
    sleep: u32,
    /// The line dot the pipeline has reached.
    pub(super) at: u32,
    /// Set for a dot by some register writes (`Ppu::write`).
    pub(super) wx_just_changed: bool,
    pub(super) tile_sel_glitch: bool,
    pub(super) no_window_insertion: bool,
}

impl Mode3 {
    pub(super) fn done(&self) -> bool {
        self.step == Step::Done
    }

    pub(super) fn at_line_start(&self) -> bool {
        self.pos == 0
    }

    pub(super) fn window_fetching(&self) -> bool {
        self.window_fetching
    }

    /// Whether the window carries on into the next line.
    pub(super) fn end_line_window(&mut self, on: bool) {
        self.window = on;
    }

    fn bg_pop(&mut self) -> BgPixel {
        let p = self.bg[self.bg_head as usize];
        self.bg_head = (self.bg_head + 1) & 7;
        self.bg_len -= 1;
        p
    }

    fn obj_pop(&mut self) -> ObjPixel {
        let p = self.obj[self.obj_head as usize];
        self.obj[self.obj_head as usize] = ObjPixel::default();
        self.obj_head = (self.obj_head + 1) & 7;
        self.obj_len -= 1;
        p
    }

    /// The position objects are fetched at: their OAM X.
    fn obj_match_x(&self) -> u8 {
        let x = self.pos.wrapping_add(8);
        if x > (-16i8) as u8 { 0 } else { x }
    }

    fn next_obj(&self) -> Option<[u8; 3]> {
        self.n_objs.checked_sub(1).map(|i| self.objs[i as usize])
    }

    pub(super) fn save(&self, w: &mut StateWriter) {
        for p in &self.bg {
            w.u8(p.color | p.palette << 2 | (p.priority as u8) << 5);
        }
        for p in &self.obj {
            w.u8(p.color | p.palette << 2 | (p.behind_bg as u8) << 5);
            w.u8(p.order);
        }
        for o in &self.objs {
            w.bytes(o);
        }
        for v in [
            self.bg_head,
            self.bg_len,
            self.obj_head,
            self.obj_len,
            self.pos,
            self.lcd_x,
            self.fetcher,
            self.tile,
            self.attrs,
            self.data[0],
            self.data[1],
            self.glitch_data,
            self.window_tile_x,
            self.n_objs,
            self.obj_tile,
            self.obj_flags,
            self.obj_data[0],
            self.obj_data[1],
            self.step as u8,
        ] {
            w.u8(v);
        }
        for v in [
            self.last_tileset,
            self.window,
            self.window_fetching,
            self.insert_bg_pixel,
            self.fractional,
            self.during_obj_fetch,
            self.wx_glitch,
            self.wx_just_changed,
            self.tile_sel_glitch,
            self.no_window_insertion,
        ] {
            w.bool(v);
        }
        w.u16(self.map_addr);
        w.u16(self.data_addr);
        w.u16(self.obj_addr);
        w.u32(self.sleep);
        w.u32(self.at);
    }

    pub(super) fn load(&mut self, r: &mut StateReader) -> Result<(), StateError> {
        for p in &mut self.bg {
            let v = r.u8()?;
            *p = BgPixel { color: v & 3, palette: v >> 2 & 7, priority: v & 0x20 != 0 };
        }
        for p in &mut self.obj {
            let v = r.u8()?;
            *p = ObjPixel { color: v & 3, palette: v >> 2 & 7, behind_bg: v & 0x20 != 0, order: r.u8()? };
        }
        for o in &mut self.objs {
            r.bytes_into(o)?;
            o[2] = o[2].min(39);
        }
        self.bg_head = r.u8()? & 7;
        self.bg_len = r.u8()?.min(8);
        self.obj_head = r.u8()? & 7;
        self.obj_len = r.u8()?.min(8);
        self.pos = r.u8()?;
        self.lcd_x = r.u8()?;
        self.fetcher = r.u8()?.min(PUSH);
        self.tile = r.u8()?;
        self.attrs = r.u8()?;
        self.data = [r.u8()?, r.u8()?];
        self.glitch_data = r.u8()?;
        self.window_tile_x = r.u8()? & 0x1F;
        self.n_objs = r.u8()?.min(MAX_SPRITES_PER_LINE as u8);
        self.obj_tile = r.u8()?;
        self.obj_flags = r.u8()?;
        self.obj_data = [r.u8()?, r.u8()?];
        self.step = Step::ALL.get(r.u8()? as usize).copied().unwrap_or(Step::Done);
        for v in [
            &mut self.last_tileset,
            &mut self.window,
            &mut self.window_fetching,
            &mut self.insert_bg_pixel,
            &mut self.fractional,
            &mut self.during_obj_fetch,
            &mut self.wx_glitch,
            &mut self.wx_just_changed,
            &mut self.tile_sel_glitch,
            &mut self.no_window_insertion,
        ] {
            *v = r.bool()?;
        }
        self.map_addr = r.u16()? & 0x1FFF;
        self.data_addr = r.u16()? & 0x3FFF;
        self.obj_addr = r.u16()? & 0x3FFE;
        self.sleep = r.u32()?.min(8);
        self.at = r.u32()?;
        Ok(())
    }
}

impl Ppu {
    /// Set up mode 3 as the OAM scan ends: the FIFO holds 8 junk pixels,
    /// and the objects the scan found wait in X order.
    pub(super) fn start_mode3(&mut self) {
        let height: i32 = if self.lcdc & LCDC_OBJ_TALL != 0 { 16 } else { 8 };
        let ly = self.ly as i32;
        let mut objs = [[0u8; 3]; MAX_SPRITES_PER_LINE];
        let mut n = 0;
        for i in 0..40 {
            if n == MAX_SPRITES_PER_LINE {
                break;
            }
            let (y, x) = (self.oam[i * 4], self.oam[i * 4 + 1]);
            let top = y as i32 - 16;
            if !(top..top + height).contains(&ly) {
                continue;
            }
            // Before the first with X at or below this one's: the lower X
            // and, on a tie, the lower index come last, fetched first.
            let j = objs[..n].iter().position(|o| o[0] <= x).unwrap_or(n);
            objs.copy_within(j..n, j + 1);
            objs[j] = [x, y, i as u8];
            n += 1;
        }
        let m = &mut self.m3;
        m.objs = objs;
        m.n_objs = n as u8;
        m.bg = [BgPixel::default(); 8];
        m.bg_head = 0;
        m.bg_len = 8;
        m.obj = [ObjPixel::default(); 8];
        m.obj_head = 0;
        m.obj_len = 0;
        m.pos = POS_START;
        m.lcd_x = 0;
        m.fetcher = TILE_T1;
        m.fractional = false;
        m.insert_bg_pixel = false;
        m.window_fetching = false;
        m.during_obj_fetch = false;
        m.no_window_insertion = false;
        m.step = Step::Window;
        m.sleep = 0;
        m.at = START;
    }

    /// Run mode 3 up to line dot `to`, or to its end.
    pub(super) fn run_mode3(&mut self, to: u32) {
        loop {
            if self.m3.sleep > 0 {
                let n = self.m3.sleep.min(to.saturating_sub(self.m3.at));
                self.m3.sleep -= n;
                self.m3.at += n;
                if self.m3.sleep > 0 {
                    return;
                }
            }
            if self.m3.at >= to || self.m3.step == Step::Done {
                return;
            }
            if self.m3.step == Step::Window && self.tile_at_once(to) {
                continue;
            }
            self.mode3_step();
        }
    }

    /// Run mode 3 as time reaches line dot `to`. The pipeline stays
    /// `WRITE_LAG` dots behind, because a register write can land up to
    /// that many dots before the M-cycle it's made in (`Ppu::write`). Near
    /// the line's end it looks ahead, so mode 3 ends on its dot: if the
    /// pipeline finishes by `to`, that run stands.
    pub(super) fn run_mode3_to(&mut self, to: u32) {
        self.run_mode3(to.saturating_sub(WRITE_LAG));
        let near_end = (SCREEN_W as u8 - WRITE_LAG as u8..POS_START).contains(&self.m3.pos);
        if self.m3.done() || !near_end {
            return;
        }
        let (m3, window_line) = ((*self.m3).clone(), self.window_line);
        self.run_mode3(to);
        if !self.m3.done() {
            *self.m3 = m3;
            self.window_line = window_line;
        }
    }

    /// Run mode 3 to its end, however long the line has left.
    pub(super) fn finish_mode3(&mut self) {
        // Mode 3 is never longer than 300 dots; the bound stops a runaway.
        let mut guard = 0;
        while !self.m3.done() && guard < 400 {
            self.run_mode3(self.m3.at + self.m3.sleep.max(1));
            guard += 1;
        }
        if !self.m3.done() {
            self.end_mode3();
        }
    }

    /// Bring the pipeline up to the current dot, as far as `tick` would have:
    /// before something it reads changes other than through `write`.
    pub fn catch_up(&mut self) {
        if self.lcd_on() && self.mode == Mode::Drawing && !self.m3.done() {
            self.run_mode3(self.dot.saturating_sub(WRITE_LAG));
        }
    }

    /// The earliest dot mode 3 can end on: a pixel a dot from here. Nothing
    /// outside can tell how far the pipeline is before then, so it's left
    /// to run in one go.
    pub(super) fn mode3_end_bound(&self) -> u32 {
        let m = &self.m3;
        if m.done() {
            return m.at;
        }
        // Before the screen's edge, the fine scroll can skip to the last 8.
        let pos = m.pos as u32;
        let pixels = if pos < SCREEN_W { SCREEN_W - pos } else { SCREEN_W + (256 - pos).min(8) };
        m.at + pixels - 1
    }

    /// Stop an object fetch: a DMG turning objects off in the middle of
    /// one (SameBoy's `object_fetch_aborted`).
    pub(super) fn abort_obj_fetch(&mut self) {
        if self.m3.during_obj_fetch && !self.m3.done() {
            self.m3.sleep = 0;
            self.m3.step = Step::Pixel;
        }
    }

    fn mode3_step(&mut self) {
        match self.m3.step {
            Step::Window => {
                self.window_check();
                // A dot's steps run together: only a sleep can part them.
                if self.m3.sleep == 0 {
                    self.start_dot();
                    if !self.obj_fetch_due() {
                        self.pixel_dot();
                    } else {
                        self.m3.step = Step::ObjWait;
                    }
                }
            }
            Step::Insert => self.start_dot(),
            Step::Objects => {
                self.m3.step = if self.obj_fetch_due() { Step::ObjWait } else { Step::Pixel };
            }
            Step::ObjWait => {
                // The background fetch finishes first.
                let m = &self.m3;
                let ready = !(m.fetcher < HIGH_T2 || m.bg_len == 0);
                self.advance_fetcher();
                self.m3.sleep = 1;
                if ready {
                    self.m3.step = Step::ObjAttrs;
                }
            }
            Step::ObjAttrs => {
                self.advance_fetcher();
                let i = self.m3.next_obj().map_or(0, |o| o[2]) as usize * 4;
                self.m3.obj_tile = self.oam[i + 2];
                self.m3.obj_flags = self.oam[i + 3];
                self.m3.sleep = 2;
                self.m3.step = Step::ObjLow;
            }
            Step::ObjLow => {
                self.m3.obj_addr = self.obj_line_addr();
                self.m3.obj_data[0] = self.vram[self.m3.obj_addr as usize];
                self.m3.sleep = 2;
                self.m3.step = Step::ObjHigh;
            }
            Step::ObjHigh => {
                self.m3.during_obj_fetch = false;
                self.m3.obj_addr = self.obj_line_addr();
                self.m3.obj_data[1] = self.vram[self.m3.obj_addr as usize + 1];
                self.m3.sleep = 1;
                self.m3.step = Step::ObjPush;
            }
            Step::ObjPush => {
                self.push_obj_row();
                self.m3.glitch_data = self.vram[self.m3.obj_addr as usize + 1];
                self.m3.n_objs -= 1;
                self.m3.step = Step::Objects;
            }
            Step::Pixel => self.pixel_dot(),
            Step::Done => {}
        }
    }

    /// The rest of a dot's setup, then objects.
    fn start_dot(&mut self) {
        let m = &mut self.m3;
        if self.wx == m.pos.wrapping_add(7)
            && m.window
            && !m.window_fetching
            && m.fetcher == TILE_T1
            && m.bg_len == 8
        {
            // A pixel of color 0 slips in at the FIFO's end. SameBoy
            // has it on a Color only for WX 0; Mealybug's
            // m3_wx_4_change_sprites shows it for others.
            m.insert_bg_pixel = true;
        }
        let x = m.obj_match_x();
        while m.next_obj().is_some_and(|o| o[0] < x) {
            m.n_objs -= 1;
        }
        m.during_obj_fetch = true;
        m.step = Step::Objects;
    }

    /// Whether an object waits to be fetched at this position.
    fn obj_fetch_due(&self) -> bool {
        let m = &self.m3;
        let objects_on = self.lcdc & LCDC_OBJ_ON != 0 || self.color_hw;
        objects_on && m.next_obj().is_some_and(|o| o[0] == m.obj_match_x())
    }

    /// A dot's end: a pixel out, and the fetcher on.
    fn pixel_dot(&mut self) {
        self.m3.during_obj_fetch = false;
        self.render_pixel();
        self.advance_fetcher();
        if self.m3.pos == SCREEN_W as u8 {
            self.end_mode3();
        } else {
            self.m3.sleep = 1;
            self.m3.step = Step::Window;
        }
    }

    /// The start of a dot: the window starts where WX says.
    fn window_check(&mut self) {
        let scx_fine = self.scx & 7;
        let m = &mut self.m3;
        m.step = Step::Insert;
        if m.window || !self.wy_triggered || self.lcdc & LCDC_WIN_ON == 0 {
            return;
        }
        let pos = m.pos;
        let mut start = false;
        if self.wx == 0 {
            start = pos == (-7i8) as u8
                || (pos == POS_START && scx_fine != 0)
                || ((-15i8) as u8..=(-8i8) as u8).contains(&pos);
        } else if self.wx < 166 + self.color_hw as u8 {
            if self.wx == pos.wrapping_add(7) {
                start = true;
            } else if !self.color_hw && self.wx == pos.wrapping_add(6) && !m.wx_just_changed {
                // The DMG's LCD and PPU fall a pixel out of step.
                start = true;
                m.lcd_x = m.lcd_x.saturating_sub(1);
            }
        }
        if start {
            self.window_line = self.window_line.wrapping_add(1);
            m.window_tile_x = 0;
            m.bg_len = 0;
            m.bg_head = 0;
            m.window = true;
            m.fetcher = TILE_T1;
            m.window_fetching = true;
            if self.wx == 0 && scx_fine != 0 && !self.color_hw {
                m.sleep = 1;
            }
        } else if !self.color_hw && self.wx == 166 && self.wx == pos.wrapping_add(7) {
            self.window_line = self.window_line.wrapping_add(1);
        }
    }

    /// The line's end: what a desynced LCD didn't get is the last color.
    fn end_mode3(&mut self) {
        let m = &mut self.m3;
        m.step = Step::Done;
        m.sleep = 0;
        if m.fetcher == HIGH_T1 || m.fetcher == HIGH_T2 {
            m.data[1] = m.data[0];
        }
        let ly = self.ly as u32;
        if (m.lcd_x as u32) < SCREEN_W && self.ly < 144 {
            let last = (m.lcd_x > 0).then(|| {
                let i = ((ly * SCREEN_W + m.lcd_x as u32 - 1) * 4) as usize;
                let p = &self.frame.pixels[i..i + 4];
                [p[0], p[1], p[2], p[3]]
            });
            let fill = last.unwrap_or(self.dmg_colors[0][(self.bgp & 3) as usize]);
            for x in m.lcd_x as u32..SCREEN_W {
                self.frame.set_pixel(x, ly, fill);
            }
            if let Some(shades) = &mut self.shades_out {
                let line = &mut shades[(ly * SCREEN_W) as usize..][..SCREEN_W as usize];
                let x = m.lcd_x as usize;
                let fill = if x > 0 { line[x - 1] } else { self.bgp & 3 };
                line[x..].fill(fill);
            }
        }
        if self.ly == 143 {
            self.window_line = 0xFF;
        }
        let m = &mut self.m3;
        if !self.color_hw && self.wy_triggered && self.lcdc & LCDC_WIN_ON != 0 && self.wx == 166 {
            m.window = true;
            m.window_tile_x = 1;
            self.window_line = self.window_line.wrapping_add(1);
        } else {
            m.window = false;
        }
    }

    /// The Y the fetcher reads tiles at.
    fn fetcher_y(&self) -> u8 {
        if self.m3.window { self.window_line } else { self.ly.wrapping_add(self.scy) }
    }

    fn update_wx_glitch(&mut self) {
        if !self.color_hw {
            return;
        }
        let m = &mut self.m3;
        m.wx_glitch = if self.lcdc & LCDC_WIN_ON == 0 || !self.wy_triggered {
            false
        } else if self.wx == 0 {
            m.pos.wrapping_add(16) <= 8 || (m.pos == (-7i8) as u8 && m.fractional)
        } else {
            m.pos.wrapping_add(7).wrapping_add(m.window_fetching as u8) == self.wx
        };
    }

    /// The tile data address for the fetcher's tile, low byte.
    fn tile_data_addr(&mut self) -> u16 {
        let y = self.fetcher_y();
        let m = &mut self.m3;
        m.last_tileset = self.lcdc & LCDC_TILES_LO != 0;
        let mut addr = if m.last_tileset { m.tile as u16 * 16 } else { (0x1000 + (m.tile as i8 as i16) * 16) as u16 };
        if m.attrs & ATTR_CGB_BANK != 0 {
            addr += 0x2000;
        }
        let flip = if m.attrs & ATTR_YFLIP != 0 { 7 } else { 0 };
        addr + ((y & 7) ^ flip) as u16 * 2
    }

    /// What a Color's fetcher reads as LCDC bit 4 changes: `None` to read
    /// VRAM. Turning off, the tile's index (Matt Currie's research, as
    /// SameBoy models the CGB C). Turning on, the last byte read from
    /// 0x8000-0x8FFF, an object's or a tile's, unless the tile is in
    /// 0x8800-0x8FFF, which both settings share (DocBoy's rule).
    fn tile_sel_glitch(&self) -> Option<u8> {
        let m = &self.m3;
        if !m.tile_sel_glitch {
            return None;
        }
        if m.last_tileset {
            (m.tile & 0x80 == 0).then_some(m.tile)
        } else {
            (m.data_addr & 0x800 == 0).then_some(m.glitch_data)
        }
    }

    /// Where the next tile's number is in the map.
    fn fetch_map_addr(&mut self) {
        if self.lcdc & LCDC_WIN_ON == 0 {
            self.m3.window = false;
        }
        let window = self.m3.window;
        let hi = if window { self.lcdc & LCDC_WIN_MAP_HI } else { self.lcdc & LCDC_BG_MAP_HI } != 0;
        let map: u16 = if hi { 0x1C00 } else { 0x1800 };
        let y = self.fetcher_y();
        let m = &self.m3;
        let x = if window {
            m.window_tile_x
        } else if m.pos.wrapping_add(16) < 8 {
            self.scx >> 3
        } else {
            let back = (self.color_hw && !m.during_obj_fetch) as u8;
            (self.scx.wrapping_add(m.pos).wrapping_add(8).wrapping_sub(back) / 8) & 0x1F
        };
        self.m3.map_addr = map + x as u16 + (y as u16 / 8) * 32;
    }

    /// The tile's number and, for a Color game, its attributes.
    fn fetch_tile(&mut self) {
        let at = self.m3.map_addr as usize;
        self.m3.tile = self.vram[at];
        self.m3.attrs = if self.cgb { self.vram[0x2000 + at] } else { 0 };
    }

    fn advance_fetcher(&mut self) {
        match self.m3.fetcher {
            TILE_T1 => {
                self.update_wx_glitch();
                self.fetch_map_addr();
                self.m3.fetcher = TILE_T2;
            }
            TILE_T2 => {
                if !self.m3.wx_glitch {
                    self.fetch_tile();
                }
                self.m3.fetcher = LOW_T1;
            }
            LOW_T1 => {
                self.update_wx_glitch();
                self.m3.data_addr = self.tile_data_addr();
                self.m3.fetcher = LOW_T2;
            }
            LOW_T2 => {
                if self.m3.wx_glitch {
                    self.m3.data[0] = self.m3.data[1];
                } else {
                    let glitch = self.tile_sel_glitch();
                    let read = self.vram[self.m3.data_addr as usize];
                    self.m3.data[0] = glitch.unwrap_or(read);
                    if self.m3.last_tileset {
                        self.m3.glitch_data = read;
                    }
                }
                self.m3.fetcher = HIGH_T1;
            }
            HIGH_T1 => {
                self.update_wx_glitch();
                self.m3.data_addr = self.tile_data_addr() + 1;
                self.m3.fetcher = HIGH_T2;
            }
            HIGH_T2 => {
                let glitched = self.m3.wx_glitch;
                if glitched {
                    self.m3.data[1] = self.m3.data[0];
                } else {
                    let glitch = self.tile_sel_glitch();
                    let read = self.vram[self.m3.data_addr as usize];
                    self.m3.data[1] = glitch.unwrap_or(read);
                    if self.m3.last_tileset {
                        self.m3.glitch_data = read;
                    }
                }
                if self.m3.window {
                    self.m3.window_tile_x = (self.m3.window_tile_x + 1) & 0x1F;
                }
                if glitched {
                    self.m3.fetcher = PUSH;
                } else {
                    self.fetcher_push();
                }
            }
            _ => self.fetcher_push(),
        }
    }

    /// Push the fetched tile row once the background FIFO is empty.
    fn fetcher_push(&mut self) {
        let m = &mut self.m3;
        m.fetcher = PUSH;
        if m.bg_len > 0 {
            return;
        }
        if self.wy_triggered && self.lcdc & LCDC_WIN_ON == 0 && !self.color_hw && !m.no_window_insertion {
            // The window off where WX matches: a DMG puts out one pixel of
            // color 0 instead of the tile (SameBoy issue 278).
            let mut x = m.pos.wrapping_add(7);
            if x > 167 {
                x = 0;
            }
            if self.wx == x {
                m.bg[0] = BgPixel::default();
                m.bg_head = 0;
                m.bg_len = 1;
                return;
            }
        }
        let [mut lo, mut hi] = m.data;
        if m.attrs & ATTR_XFLIP != 0 {
            lo = lo.reverse_bits();
            hi = hi.reverse_bits();
        }
        let palette = m.attrs & ATTR_CGB_PALETTE;
        let priority = m.attrs & ATTR_BEHIND_BG != 0;
        m.bg = std::array::from_fn(|i| BgPixel { color: (lo << i >> 7) | (hi << i >> 7) << 1, palette, priority });
        m.bg_head = 0;
        m.bg_len = 8;
        m.fetcher = TILE_T1;
    }

    /// The object's tile row in VRAM, for the fetch in progress.
    fn obj_line_addr(&self) -> u16 {
        let m = &self.m3;
        let tall = self.lcdc & LCDC_OBJ_TALL != 0;
        let y = m.next_obj().map_or(0, |o| o[1]);
        let mask = if tall { 15 } else { 7 };
        let mut row = self.ly.wrapping_sub(y) & mask;
        if m.obj_flags & ATTR_YFLIP != 0 {
            row ^= mask;
        }
        let tile = if tall { m.obj_tile & 0xFE } else { m.obj_tile };
        let bank = if self.cgb && m.obj_flags & ATTR_CGB_BANK != 0 { 0x2000 } else { 0 };
        bank + tile as u16 * 16 + row as u16 * 2
    }

    /// Lay the fetched object row over the object FIFO, where no earlier
    /// object's pixel wins.
    fn push_obj_row(&mut self) {
        let index = self.m3.next_obj().map_or(0, |o| o[2]);
        let order = if !self.cgb || self.opri & 1 != 0 { 0 } else { index };
        let m = &mut self.m3;
        while (m.obj_len as usize) < 8 {
            let at = (m.obj_head + m.obj_len) as usize & 7;
            m.obj[at] = ObjPixel::default();
            m.obj_len += 1;
        }
        let flags = m.obj_flags;
        let palette = if self.cgb { flags & ATTR_CGB_PALETTE } else { (flags & ATTR_PALETTE1 != 0) as u8 };
        let [lo, hi] = m.obj_data;
        for i in 0..8 {
            let bit = 7 - i;
            let color = (lo >> bit & 1) | (hi >> bit & 1) << 1;
            let col = if flags & ATTR_XFLIP != 0 { 7 - i } else { i };
            let target = &mut m.obj[(m.obj_head as usize + col) & 7];
            if color != 0 && (target.color == 0 || target.order > order) {
                *target = ObjPixel { color, palette, behind_bg: flags & ATTR_BEHIND_BG != 0, order };
            }
        }
    }

    /// Eight dots in one go, when they're known to be a tile's pixels out
    /// and the next tile's fetch, with nothing else in them: the same state
    /// and picture as dot by dot. False, with nothing done, otherwise.
    fn tile_at_once(&mut self, to: u32) -> bool {
        let m = &mut self.m3;
        let pos = m.pos;
        let in_step = m.fetcher == TILE_T1 && m.bg_len == 8 && !m.insert_bg_pixel && !m.tile_sel_glitch;
        if !in_step || m.at + 8 > to || pos as u32 + 8 > SCREEN_W || m.lcd_x as u32 + 8 > SCREEN_W {
            return false;
        }
        // WX matches nowhere near.
        if self.wy_triggered && (pos + 6..=pos + 16).contains(&self.wx) {
            return false;
        }
        while m.next_obj().is_some_and(|o| o[0] < pos + 8) {
            m.n_objs -= 1;
        }
        let objects_on = self.lcdc & LCDC_OBJ_ON != 0 || self.color_hw;
        if objects_on && m.next_obj().is_some_and(|o| o[0] < pos + 16) {
            return false;
        }

        let row = (self.ly as u32 * SCREEN_W + m.lcd_x as u32) as usize;
        // Most tiles have no object on them, and one palette.
        let bg = m.bg;
        let plain = m.obj_len == 0 && m.bg_head == 0;
        let mut out = [0; 8 * 4];
        let mut out_shades = [0; 8];
        if plain {
            let colors: [_; 4] =
                std::array::from_fn(|c| self.mix(BgPixel { color: c as u8, ..bg[0] }, ObjPixel::default()));
            for (i, p) in bg.iter().enumerate() {
                let (rgba, shade) = colors[p.color as usize & 3];
                out[i * 4..][..4].copy_from_slice(&rgba);
                out_shades[i] = shade;
            }
        } else {
            for i in 0..8 {
                let m = &mut self.m3;
                let bg = m.bg[(m.bg_head as usize + i) & 7];
                let obj = if m.obj_len > 0 { m.obj_pop() } else { ObjPixel::default() };
                let (rgba, shade) = self.mix(bg, obj);
                out[i * 4..][..4].copy_from_slice(&rgba);
                out_shades[i] = shade;
            }
        }
        self.frame.pixels[row * 4..][..8 * 4].copy_from_slice(&out);
        if let Some(shades) = &mut self.shades_out {
            shades[row..][..8].copy_from_slice(&out_shades);
        }

        let m = &mut self.m3;
        m.bg_len = 0;
        m.window_fetching = false;
        m.during_obj_fetch = false;
        m.wx_glitch = false;
        m.lcd_x += 8;
        // The fetcher works out the map address after the first pixel, and
        // does the rest after it, with nothing to change between them.
        m.pos = pos + 1;
        self.fetch_map_addr();
        self.fetch_tile();
        let addr = self.tile_data_addr();
        let data = [self.vram[addr as usize], self.vram[addr as usize + 1]];
        let m = &mut self.m3;
        m.data_addr = addr + 1;
        m.data = data;
        if m.last_tileset {
            m.glitch_data = data[1];
        }
        if m.window {
            m.window_tile_x = (m.window_tile_x + 1) & 0x1F;
        }
        self.m3.pos = pos + 8;
        self.fetcher_push();
        self.m3.at += 7;
        if self.m3.pos == SCREEN_W as u8 {
            self.end_mode3();
        } else {
            self.m3.sleep = 1;
        }
        true
    }

    /// The color where a background and an object pixel meet (an object's
    /// color 0 is none), and its shade on a DMG.
    #[inline]
    fn mix(&self, bg: BgPixel, obj: ObjPixel) -> ([u8; 4], u8) {
        let mut color = bg.color;
        let mut priority = bg.priority || obj.behind_bg;
        if self.lcdc & LCDC_BG_ON == 0 {
            if self.cgb {
                priority = false;
            } else {
                color = 0;
            }
        }
        let object = obj.color != 0 && self.lcdc & LCDC_OBJ_ON != 0 && !(color != 0 && priority);
        if self.cgb {
            let rgba = if object {
                self.obj_rgba[(obj.palette * 4 + obj.color) as usize]
            } else {
                self.bg_rgba[(bg.palette * 4 + color) as usize]
            };
            return (rgba, 0);
        }
        let (layer, palette, color) = match (object, obj.palette) {
            (false, _) => (0, self.bgp, color),
            (true, 0) => (1, self.obp0, obj.color),
            (true, _) => (2, self.obp1, obj.color),
        };
        let shade = palette >> (color * 2) & 3;
        (self.dmg_colors[layer][shade as usize], shade)
    }

    /// Pop a pixel from the FIFOs and put it on the LCD, or drop it for
    /// the fine scroll.
    fn render_pixel(&mut self) {
        let objects_on = self.lcdc & LCDC_OBJ_ON != 0 || self.color_hw;
        // An object at X 0 holds everything up until it's fetched.
        if objects_on && self.m3.next_obj().is_some_and(|o| o[0] == 0) {
            return;
        }
        let m = &mut self.m3;
        if m.bg_len == 0 {
            return;
        }
        let bg = if std::mem::take(&mut m.insert_bg_pixel) { BgPixel::default() } else { m.bg_pop() };
        let obj = if m.obj_len > 0 { m.obj_pop() } else { ObjPixel::default() };
        if m.pos.wrapping_add(16) < 8 {
            if m.pos & 7 == self.scx & 7 || (m.window_fetching && m.pos & 7 == 6 && self.scx & 7 == 7) {
                m.pos = (-8i8) as u8;
            } else if m.pos == (-9i8) as u8 {
                m.pos = POS_START;
                return;
            } else {
                m.fractional = true;
            }
        }
        m.window_fetching = false;
        if m.pos >= SCREEN_W as u8 {
            m.pos = m.pos.wrapping_add(1);
            return;
        }
        let (rgba, shade) = self.mix(bg, obj);
        let m = &mut self.m3;
        if (m.lcd_x as u32) < SCREEN_W {
            self.frame.set_pixel(m.lcd_x as u32, self.ly as u32, rgba);
            if let Some(shades) = &mut self.shades_out {
                shades[self.ly as usize * SCREEN_W as usize + m.lcd_x as usize] = shade;
            }
        }
        m.pos += 1;
        m.lcd_x += 1;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Mode 3 from its start to its end, one step at a time.
    fn dot_by_dot(ppu: &mut Ppu) {
        while !ppu.m3.done() {
            ppu.m3.at += std::mem::take(&mut ppu.m3.sleep);
            ppu.mode3_step();
        }
    }

    /// Drawing whole tiles at once (`tile_at_once`) gives the same line, on
    /// the same dots, as drawing it dot by dot.
    #[test]
    fn whole_tiles_draw_as_dot_by_dot() {
        let mut seed = 0x2545_F491_4F6C_DD1Du64;
        let mut rand = || {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            (seed >> 32) as u8
        };
        for case in 0..4000 {
            let mut p = Ppu::new();
            p.color_hw = case % 3 != 0;
            p.cgb = case % 3 == 1;
            p.mode = Mode::Drawing;
            p.vram.iter_mut().for_each(|b| *b = rand());
            p.bg_pal.iter_mut().chain(&mut p.obj_pal).for_each(|b| *b = rand());
            p.update_cgb_colors();
            p.ly = rand() % 144;
            // Up to ten objects on the line, the rest off the screen.
            for i in 0..(rand() % 11) as usize {
                let y = (p.ly + 16).wrapping_sub(rand() % 8);
                p.oam[i * 4..][..4].copy_from_slice(&[y, rand() % 170, rand(), rand()]);
            }
            p.lcdc = rand() | 0x80;
            (p.scx, p.scy, p.bgp, p.obp0, p.obp1) = (rand(), rand(), rand(), rand(), rand());
            p.wx = rand() % 175;
            p.window_line = rand() % 144;
            p.wy_triggered = rand() & 1 != 0;

            let mut lines = [false, true].map(|tiles| {
                let mut q = Ppu::new();
                (q.color_hw, q.cgb, q.mode, q.vram, q.oam) = (p.color_hw, p.cgb, p.mode, p.vram.clone(), p.oam);
                (q.bg_rgba, q.obj_rgba, q.ly, q.lcdc, q.scx, q.scy) =
                    (p.bg_rgba, p.obj_rgba, p.ly, p.lcdc, p.scx, p.scy);
                (q.bgp, q.obp0, q.obp1, q.wx) = (p.bgp, p.obp0, p.obp1, p.wx);
                (q.window_line, q.wy_triggered) = (p.window_line, p.wy_triggered);
                q.start_mode3();
                if tiles {
                    // In pieces, as register writes split it.
                    let mut to = START;
                    while !q.m3.done() {
                        to += 1 + (rand() % 60) as u32;
                        q.run_mode3(to);
                    }
                } else {
                    dot_by_dot(&mut q);
                }
                (q.m3.at, q.window_line, q.m3.window, q.frame.pixels)
            });
            let [dots, tiles] = &mut lines;
            assert!(dots == tiles, "case {case}: ends at {} and {}", dots.0, tiles.0);
        }
    }
}
