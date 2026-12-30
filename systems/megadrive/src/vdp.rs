//! The video chip, Sega's 315-5313 (the "VDP").
//!
//! The chip divides each line into slots of two dots, and in every slot it
//! does one thing with its memory: reads a plane's map, reads a tile's row,
//! reads a sprite, or lets the processor's queued write through. This runs
//! it slot by slot, so a write lands in the slot the chip would give it and
//! shows from the dot it would show from. A line is 3,420 master clocks:
//! 171 slots of 20 in the 256-wide mode, 210 slots in the 320-wide mode,
//! most of them 16 and the 17 around horizontal sync a little longer.
//!
//! The slot tables, the write queue, DMA, the three sprite phases, the
//! plane fetches and the window, the counters' jumps and the interrupts'
//! slots are ported from BlastEm's `vdp.c`, by Michael Pavone,
//! GPL-3.0-or-later. Where this goes its own way a comment says so. Left
//! out of the port: the debug register's layer tricks and the garbage they
//! show in the borders, the borders themselves, and the Master System's
//! modes.
//!
//! The picture is the active area only: 320 or 256 wide, 224 high, or 240
//! on a PAL machine in its tall mode, and twice that while interlace
//! doubles the lines.
//!
//! Time is the master clock, counted from power-on. The caller runs the
//! chip to the time of each port access with `run_to`, makes the access,
//! and after a write or a data read asks `settle` when the 68000 may go
//! on. Like BlastEm, an access sees the chip as it is after the last slot
//! that ended by its time, and a control write lands a slot later than a
//! data write would.
//!
//! There are two ways through a line. `step` runs one slot, and is the
//! chip as ported: the reference. While nothing can come in between (the
//! write queue empty, no DMA, no read waiting for its fetch) `fast_span`
//! runs many slots at once: a blanked line's in one go, a shown line's a
//! column pair at a time. It must leave every field exactly as the slots
//! one by one would, and a test holds it to that against random chips. The
//! idea of whole-line paths is BlastEm's too (`vdp_h40_line` and its like);
//! the code for it here is this module's own.

use tessera_core::{Framebuffer, StateError, StateReader, StateWriter};

/// What a DMA from the 68000's side reads through.
pub trait DmaSource {
    /// The word at `addr`, a 24-bit even address on the 68000's bus.
    fn dma_read(&mut self, addr: u32) -> u16;
}

/// The bus for slots the chip runs on its own, inside a port access. No
/// 68000 DMA can be going then, as the 68000 is stopped for all of one.
struct NoBus;

impl DmaSource for NoBus {
    fn dma_read(&mut self, _addr: u32) -> u16 {
        0xFFFF
    }
}

/// Master clocks in a line.
const MCLKS_LINE: u64 = 3420;
/// The lengths of the slots 230 to 246 of a 320-wide line, where the dot
/// clock slows around horizontal sync. From BlastEm.
const H40_HSYNC: [u8; 17] = [19, 20, 20, 20, 18, 20, 20, 20, 18, 20, 20, 20, 18, 20, 20, 20, 19];
/// How many slots a write waits in the queue before it can go to memory.
const FIFO_LATENCY: u64 = 3;
/// How many slots after the command a read's first fetch can happen.
const READ_LATENCY: u64 = 3;
/// How long the Z80's interrupt line stays low: BlastEm's measured 171.5
/// Z80 clocks.
const Z80_INT_MCLKS: u64 = 2573;

/// The slot where the first of the left border's dots goes out.
const BG_START_SLOT: u8 = 6;
/// Border dots to the left of the picture, and to the right.
const BORDER_LEFT: usize = 13;
const BORDER_RIGHT: usize = 14;
/// The composite line: both borders around 320 dots.
const LINEBUF: usize = 320 + BORDER_LEFT + BORDER_RIGHT;
/// The last slot that puts a dot out: the line is whole after it.
const BG_END_H40: u8 = BG_START_SLOT + (LINEBUF / 2) as u8;
const BG_END_H32: u8 = BG_START_SLOT + ((256 + BORDER_LEFT + BORDER_RIGHT) / 2) as u8;

/// The slot where the line counter steps.
const LINE_CHANGE_H40: u8 = 165;
const LINE_CHANGE_H32: u8 = 133;
const LINE_CHANGE_MODE4: u8 = 248;
/// The slot of the line after the last where the vertical interrupt's flag
/// goes up.
const VINT_SLOT: u8 = 0;
const VINT_SLOT_MODE4: u8 = 4;
/// Horizontal blanking, as the status word tells it, starts after this slot.
const HBLANK_START_H40: u8 = 178;
const HBLANK_START_H32: u8 = 233;

/// Register numbers.
const REG_MODE_1: usize = 0;
const REG_MODE_2: usize = 1;
const REG_SCROLL_A: usize = 2;
const REG_WINDOW: usize = 3;
const REG_SCROLL_B: usize = 4;
const REG_SAT: usize = 5;
const REG_BG_COLOR: usize = 7;
const REG_HINT: usize = 10;
const REG_MODE_3: usize = 11;
const REG_MODE_4: usize = 12;
const REG_HSCROLL: usize = 13;
const REG_AUTOINC: usize = 15;
const REG_SCROLL: usize = 16;
const REG_WINDOW_H: usize = 17;
const REG_WINDOW_V: usize = 18;
const REG_DMALEN_L: usize = 19;
const REG_DMALEN_H: usize = 20;
const REG_DMASRC_L: usize = 21;
const REG_DMASRC_M: usize = 22;
const REG_DMASRC_H: usize = 23;

/// Register 0.
const BIT_COL0_MASK: u8 = 0x20;
const BIT_HINT_EN: u8 = 0x10;
const BIT_MODE_4: u8 = 0x04;
const BIT_HVC_LATCH: u8 = 0x02;
/// Register 1.
const BIT_128K_VRAM: u8 = 0x80;
const BIT_DISP_EN: u8 = 0x40;
const BIT_VINT_EN: u8 = 0x20;
const BIT_DMA_ENABLE: u8 = 0x10;
const BIT_V30: u8 = 0x08;
const BIT_MODE_5: u8 = 0x04;
/// Register 11.
const BIT_EINT_EN: u8 = 0x08;
const BIT_VSCROLL: u8 = 0x04;
/// Register 12.
const BIT_H40: u8 = 0x01;
const BIT_INTERLACE: u8 = 0x02;
const BIT_DOUBLE_RES: u8 = 0x04;
const BIT_HIGHLIGHT: u8 = 0x08;

/// What register 23's top bits make of a DMA.
const DMA_TYPE_MASK: u8 = 0xC0;
const DMA_FILL: u8 = 0x80;
const DMA_COPY: u8 = 0xC0;

/// The command codes, their low four bits.
const VRAM_READ: u8 = 0x0;
const VRAM_WRITE: u8 = 0x1;
const CRAM_WRITE: u8 = 0x3;
const VSRAM_READ: u8 = 0x4;
const VSRAM_WRITE: u8 = 0x5;
const CRAM_READ: u8 = 0x8;
const VRAM_READ8: u8 = 0xC;

/// The bits of a color entry and of a scroll entry that exist.
const CRAM_BITS: u16 = 0xEEE;
const VSRAM_BITS: u16 = 0x7FF;
/// Entries in the vertical scroll memory.
const VSRAM_SIZE: usize = 40;

/// In a line buffer's byte: the tile's priority bit, above two bits of
/// palette and four of color.
const BUF_PRIORITY: u8 = 0x40;
const MAP_V_FLIP: u16 = 0x1000;
const MAP_H_FLIP: u16 = 0x0800;
/// Added to a composite dot's color index when it is in shadow or lit.
const SHADOW: u8 = 0x40;
const HIGHLIGHT: u8 = 0x80;

/// The two-column buffers the plane fetches go through.
const SCROLL_BUFFER: usize = 32;
const SCROLL_MASK: usize = SCROLL_BUFFER - 1;
const SCROLL_DRAW: u8 = 16;

const MAX_SPRITES_LINE: usize = 20;
const MAX_SPRITES_LINE_H32: usize = 16;
const MAX_SPRITES_FRAME: u8 = 80;
/// The chip's own copy of the first half of each sprite's entry.
const SAT_CACHE: usize = MAX_SPRITES_FRAME as usize * 4;

/// Where the chip is in the frame.
const INACTIVE: u8 = 0;
/// The line before the first, when the chip fetches but shows nothing.
const PREPARING: u8 = 1;
const ACTIVE: u8 = 2;

/// The output level of each of a channel's eight steps: as written, in
/// shadow, and lit.
const LEVELS: [u8; 8] = [0, 52, 87, 116, 144, 172, 206, 255];
const LEVELS_SHADOW: [u8; 8] = [0, 29, 52, 70, 87, 101, 116, 130];
const LEVELS_HIGHLIGHT: [u8; 8] = [130, 144, 158, 172, 187, 206, 228, 255];

/// A write waiting in the queue.
#[derive(Clone, Copy, Default)]
struct FifoEntry {
    /// The clock from which it may go to memory.
    clock: u64,
    address: u32,
    value: u16,
    /// The command code it was written under.
    cd: u8,
    /// 1 once half of it is done (a word to VRAM goes as two bytes), or
    /// when a fill is using it again.
    partial: u8,
}

/// A sprite found on the next line: phase one's result.
#[derive(Clone, Copy, Default)]
struct SpriteInfo {
    size: u8,
    index: u8,
}

/// A sprite ready to be drawn: phase two's result.
#[derive(Clone, Copy)]
struct SpriteDraw {
    /// The VRAM address of the row of its first cell.
    address: u16,
    /// 0 means there is nothing to draw, or that it masks.
    x_pos: i16,
    pal_priority: u8,
    h_flip: bool,
    /// In cells.
    width: u8,
    /// In dots.
    height: u8,
}

impl Default for SpriteDraw {
    fn default() -> Self {
        SpriteDraw { address: 0, x_pos: 0, pal_priority: 0, h_flip: false, width: 1, height: 8 }
    }
}

pub struct Vdp {
    pal: bool,
    /// A 32X puts its own picture under this one: a dot where nothing but
    /// the backdrop shows has no alpha. Not part of a saved state.
    pub beside: bool,
    /// The clock the chip has run to: the start of the slot `hslot`.
    clock: u64,
    /// The clock `run_to` was last asked for: the time of a port access.
    cpu_clock: u64,
    /// The clock up to which `run_to` has nothing to do: nothing the chip
    /// shows without a port access changes before it. It is what
    /// `next_event` answers. 0 when not known. Not part of a saved state.
    wake: u64,
    /// `run_to` has left slots waiting: the chip is behind `cpu_clock`.
    /// Never so when a caller calls `take_frame` after each `run_to`, as
    /// the bus does. Not part of a saved state.
    waiting: bool,
    /// Tests only: run every slot at once and one at a time, as the chip
    /// this is checked against.
    #[cfg(test)]
    reference: bool,
    /// The clock the 68000 must wait for, set by an access that had to
    /// run the chip on; 0 when there is none. `settle` hands it over.
    hold_until: u64,

    vram: Vec<u8>,
    cram: [u16; 64],
    vsram: [u16; VSRAM_SIZE],
    sat_cache: [u8; SAT_CACHE],
    regs: [u8; 24],
    /// Each color entry as RGBA, then all in shadow, then all lit.
    colors: [[u8; 4]; 256],

    fifo: [FifoEntry; 4],
    /// Where the next write goes.
    fifo_write: u8,
    /// The oldest entry, or -1 when the queue is empty. Equal to
    /// `fifo_write` when it is full.
    fifo_read: i8,
    address: u32,
    address_latch: u32,
    cd: u8,
    /// The first word of a command is in.
    cmd_pending: bool,
    /// The read buffer, and whether it holds the word a read asked for.
    prefetch: u16,
    read_fetched: bool,
    /// The first byte of a VRAM read is in the buffer.
    read_pending: bool,
    read_latency: u64,
    dma_run: bool,

    /// The horizontal counter's top eight bits: the slot.
    hslot: u8,
    /// The line counter, nine bits.
    vcounter: u16,
    hv_latch: u16,
    state: u8,
    /// The first line of vertical blanking: 224, 240, or 192 in mode 4.
    inactive_start: u16,
    double_res: bool,
    even_field: bool,
    hint_counter: u8,
    vint_pending: bool,
    hint_pending: bool,
    ext_pending: bool,
    z80_int_end: u64,
    sprite_overflow: bool,
    sprite_collide: bool,

    max_sprites_line: u8,
    sprite_info: [SpriteInfo; MAX_SPRITES_LINE],
    sprite_draw: [SpriteDraw; MAX_SPRITES_LINE],
    /// Phase one's place in the table; bit 7 marks its start.
    sprite_index: u8,
    /// How many of the draw list's places are still free.
    sprite_draws: u8,
    /// How many sprites phase one has found.
    slot_counter: u8,
    cur_slot: i8,
    sprite_x_offset: u8,
    /// A sprite with a place on the line has been seen, so x = 0 masks.
    can_mask: bool,
    masked: bool,
    /// The sprites' dots for the line being fetched.
    linebuf: [u8; 320],

    hscroll_a: u16,
    hscroll_a_fine: u16,
    hscroll_b: u16,
    hscroll_b_fine: u16,
    vscroll_latch: [u16; 2],
    window_h_latch: u8,
    window_v_latch: u8,
    /// The two map entries of the column being fetched.
    col_1: u16,
    col_2: u16,
    v_offset: u8,
    /// The column is the window's, or the first one right of it.
    window: bool,
    window_edge: bool,
    tmp_buf_a: [u8; SCROLL_BUFFER],
    tmp_buf_b: [u8; SCROLL_BUFFER],
    buf_a_off: u8,
    buf_b_off: u8,

    /// The line's mixed dots as color indexes, borders included.
    comp: [u8; LINEBUF],
    /// How far `comp` is filled, or 0 when nothing in it is waiting.
    done_composite: u16,
    /// The line's dots as they went out, without the borders.
    line_rgb: [[u8; 4]; 320],
    fb: Framebuffer,
    frame_done: bool,
    frame_signaled: bool,
}

impl Vdp {
    pub fn new(pal: bool) -> Vdp {
        // Room for the biggest picture, so a change of size never allocates.
        let mut fb = Framebuffer::new(320, 480);
        fb.width = 320;
        fb.height = 224;
        fb.pixels.truncate(320 * 224 * 4);
        for px in fb.pixels.as_chunks_mut::<4>().0 {
            px[3] = 255;
        }
        let mut vdp = Vdp {
            pal,
            beside: false,
            clock: 0,
            cpu_clock: 0,
            wake: 0,
            waiting: false,
            #[cfg(test)]
            reference: false,
            hold_until: 0,
            vram: vec![0; 0x10000],
            cram: [0; 64],
            vsram: [0; VSRAM_SIZE],
            sat_cache: [0; SAT_CACHE],
            regs: [0; 24],
            colors: [[0, 0, 0, 255]; 256],
            fifo: [FifoEntry::default(); 4],
            fifo_write: 0,
            fifo_read: -1,
            address: 0,
            address_latch: 0,
            cd: 0,
            cmd_pending: false,
            prefetch: 0,
            read_fetched: false,
            read_pending: false,
            read_latency: 0,
            dma_run: false,
            hslot: 0,
            vcounter: 0,
            hv_latch: 0,
            state: INACTIVE,
            inactive_start: 192,
            double_res: false,
            even_field: false,
            hint_counter: 0xFF,
            vint_pending: false,
            hint_pending: false,
            ext_pending: false,
            z80_int_end: 0,
            sprite_overflow: false,
            sprite_collide: false,
            max_sprites_line: MAX_SPRITES_LINE_H32 as u8,
            sprite_info: [SpriteInfo::default(); MAX_SPRITES_LINE],
            sprite_draw: [SpriteDraw::default(); MAX_SPRITES_LINE],
            sprite_index: 0,
            sprite_draws: MAX_SPRITES_LINE as u8,
            slot_counter: 0,
            cur_slot: 0,
            sprite_x_offset: 0,
            can_mask: false,
            masked: false,
            linebuf: [0; 320],
            hscroll_a: 0,
            hscroll_a_fine: 0,
            hscroll_b: 0,
            hscroll_b_fine: 0,
            vscroll_latch: [0; 2],
            window_h_latch: 0,
            window_v_latch: 0,
            col_1: 0,
            col_2: 0,
            v_offset: 0,
            window: false,
            window_edge: false,
            tmp_buf_a: [0; SCROLL_BUFFER],
            tmp_buf_b: [0; SCROLL_BUFFER],
            buf_a_off: 0,
            buf_b_off: 0,
            comp: [0; LINEBUF],
            done_composite: 0,
            line_rgb: [[0, 0, 0, 255]; 320],
            fb,
            frame_done: false,
            frame_signaled: false,
        };
        vdp.regs[REG_HINT] = 0xFF;
        vdp.update_video_params();
        vdp
    }

    /// The reset button. The chip's reset pin clears the registers, the
    /// command in progress, the queue, any DMA and the interrupts it is
    /// asking for. Its three memories, its copy of the sprite table and its
    /// counters go on as they were. (This is not from BlastEm, which leaves
    /// the chip alone on a reset.)
    pub fn reset(&mut self) {
        self.sync();
        self.regs = [0; 24];
        self.regs[REG_HINT] = 0xFF;
        self.fifo = [FifoEntry::default(); 4];
        self.fifo_write = 0;
        self.fifo_read = -1;
        self.address = 0;
        self.address_latch = 0;
        self.cd = 0;
        self.cmd_pending = false;
        self.read_fetched = false;
        self.read_pending = false;
        self.dma_run = false;
        self.vint_pending = false;
        self.hint_pending = false;
        self.ext_pending = false;
        self.z80_int_end = 0;
        self.hold_until = 0;
        self.update_video_params();
    }

    /// Another console's video: 50 Hz or 60.
    pub fn set_pal(&mut self, pal: bool) {
        self.sync();
        self.pal = pal;
        self.update_video_params();
    }

    pub fn pal(&self) -> bool {
        self.pal
    }

    /// The clock the chip has run to.
    pub fn clock(&self) -> u64 {
        self.clock
    }

    /// Run the chip up to the master clock `clock`: every slot that ends by
    /// then. Cheap when little time has passed. Call it with an access's
    /// time before each port access: the ports use that time.
    ///
    /// The slots are not always run at once. While the 68000 leaves the
    /// ports alone, nothing of the chip shows but its interrupt lines and
    /// its counters, so the slots wait until the next time one of the lines
    /// can change, or until a port is touched, and are then run together.
    pub fn run_to<S: DmaSource>(&mut self, clock: u64, src: &mut S) {
        if clock < self.cpu_clock && self.waiting {
            // Time going backwards: settle what was asked for first.
            self.catch_up(src);
        }
        self.cpu_clock = clock;
        if clock < self.wake {
            // The one thing a call that runs no slot still does.
            self.check_switch_inactive();
            self.waiting = true;
            return;
        }
        self.catch_up(src);
        self.wake = 0;
        self.find_wake();
    }

    /// Work out `wake`, if it isn't known and the chip is one `run_to` may
    /// leave slots waiting in: not with a DMA from the 68000's bus running,
    /// which needs the caller's bus for every slot.
    fn find_wake(&mut self) {
        if self.wake == 0 && self.fast() && !self.dma_from_bus() {
            self.wake = self.find_next_event();
        }
    }

    /// Whether the short cuts are taken: always, but in a test's reference
    /// chip.
    #[inline]
    fn fast(&self) -> bool {
        #[cfg(test)]
        return !self.reference;
        #[cfg(not(test))]
        true
    }

    /// Run every slot that ends by the clock `run_to` was last given. The
    /// slot-by-slot path is `step`; `fast_span` does runs of slots at once
    /// where it can, and must leave the chip exactly as `step` would.
    fn catch_up<S: DmaSource>(&mut self, src: &mut S) {
        self.waiting = false;
        let clock = self.cpu_clock;
        let fast = self.fast();
        loop {
            self.check_switch_inactive();
            if self.clock + self.slot_len() > clock {
                break;
            }
            if fast && self.quiet() && self.fast_span(clock, src) {
                continue;
            }
            self.step(src);
        }
    }

    /// Before a port access or anything else that looks at the chip or
    /// changes it: run the slots `run_to` left waiting, and no others. No
    /// DMA from the 68000's bus can be among them, as `run_to` leaves none
    /// waiting.
    fn sync(&mut self) {
        if self.waiting {
            self.catch_up(&mut NoBus);
        }
        self.wake = 0;
    }

    /// Run every slot that starts before `clock`.
    fn run_full<S: DmaSource>(&mut self, clock: u64, src: &mut S) {
        while self.clock < clock {
            self.step(src);
        }
    }

    // ---- The ports ----

    /// Read the data port. When the word asked for is not in the buffer yet
    /// the chip runs on until it is, and the 68000 waits: call `settle`
    /// afterwards for the clock it goes on at.
    pub fn read_data(&mut self) -> u16 {
        self.sync();
        if self.cmd_pending {
            self.cmd_pending = false;
            self.read_fetched = false;
            self.read_pending = false;
        }
        // A read while the port is set for writing, or from a target that
        // isn't one, locks the real machine up. This gives the buffer back.
        if !matches!(self.cd, VRAM_READ | VSRAM_READ | CRAM_READ | VRAM_READ8) {
            return self.prefetch;
        }
        let start = self.clock;
        // The limit is three frames: nothing real comes near it.
        let limit = self.clock + MCLKS_LINE * 313 * 3;
        while !self.read_fetched && self.clock < limit {
            self.step(&mut NoBus);
        }
        self.read_fetched = false;
        let slot = self.nominal_slot();
        if self.clock != start {
            // The 68000 goes on at its first clock edge at or after the
            // fetch, and how close that falls decides when the next fetch
            // can start.
            let mut cpu = self.cpu_clock.max(start);
            if self.clock > cpu {
                cpu += (self.clock - cpu).div_ceil(7) * 7;
            }
            self.read_latency = if cpu - self.clock < 2 { self.clock + slot * (READ_LATENCY - 1) } else { self.clock + slot * READ_LATENCY };
            self.hold_until = self.hold_until.max(cpu);
        } else {
            self.read_latency = self.cpu_clock.max(start) + slot * (READ_LATENCY - 1);
        }
        self.prefetch
    }

    /// Read the control port: the status word. Bits 15 to 10 (0xFC00) are
    /// not driven by the chip: they come back 0 here and the caller fills
    /// them with what was last on the 68000's bus. Bit 9 is the queue
    /// empty, 8 the queue full, 7 a vertical interrupt pending, 6 too many
    /// sprites on a line, 5 two sprites' dots meeting, 4 the odd field, 3
    /// vertical blanking (or the display off), 2 horizontal blanking, 1 a
    /// DMA under way, 0 a PAL machine. Reading clears bits 6 and 5 and the
    /// half-written command.
    pub fn read_control(&mut self) -> u16 {
        self.sync();
        let value = self.status();
        self.sprite_overflow = false;
        self.sprite_collide = false;
        self.cmd_pending = false;
        value
    }

    fn status(&self) -> u16 {
        let mut value = 0;
        if self.fifo_read < 0 {
            value |= 0x200;
        }
        if self.fifo_full() {
            value |= 0x100;
        }
        if self.vint_pending {
            value |= 0x80;
        }
        if self.sprite_overflow {
            value |= 0x40;
        }
        if self.sprite_collide {
            value |= 0x20;
        }
        if self.regs[REG_MODE_4] & BIT_INTERLACE != 0 && !self.even_field {
            value |= 0x10;
        }
        if !self.is_active() {
            value |= 0x8;
        }
        let hblank_start = if self.h40() { HBLANK_START_H40 } else { HBLANK_START_H32 };
        if self.hslot > hblank_start {
            value |= 0x4;
        }
        if self.cd & 0x20 != 0 {
            value |= 0x2;
        }
        value | self.pal as u16
    }

    /// The H and V counters: V in the top byte, H's top eight bits in the
    /// low one. With register 0's latch bit set, the pair as last latched.
    pub fn read_hv(&self) -> u16 {
        let mode_5 = self.mode_5();
        if mode_5 && self.regs[REG_MODE_1] & BIT_HVC_LATCH != 0 {
            return self.hv_latch;
        }
        let h = if mode_5 { self.hslot_now() as u16 } else { self.hv_latch & 0xFF };
        h | self.ext_vcounter()
    }

    /// The slot the chip is in at the clock `run_to` was last given. It is
    /// `hslot` but when `run_to` left slots waiting; those never reach the
    /// line counter's step.
    fn hslot_now(&self) -> u8 {
        if !self.waiting {
            return self.hslot;
        }
        let (jump_from, jump_to) = if self.h40() && self.mode_5() { (182, 229) } else { (147, 233) };
        let mut slot = self.hslot;
        let mut clock = self.clock;
        loop {
            let len = self.slot_len_of(slot);
            if clock + len > self.cpu_clock {
                return slot;
            }
            clock += len;
            slot = if slot == jump_from { jump_to } else { slot.wrapping_add(1) };
        }
    }

    /// The line counter as the port shows it. With interlace on, its low
    /// bit is replaced by the ninth.
    fn ext_vcounter(&self) -> u16 {
        let mut line = self.vcounter;
        if self.regs[REG_MODE_4] & BIT_INTERLACE != 0 {
            if self.double_res {
                line <<= 1;
            } else {
                line &= 0x1FE;
            }
            if line & 0x100 != 0 {
                line |= 1;
            }
        }
        line << 8
    }

    /// Write the data port. The word goes into the queue; when the queue is
    /// full the chip first runs on until there is room, and the 68000
    /// waits: `settle` gives the clock it goes on at.
    pub fn write_data(&mut self, value: u16) {
        self.sync();
        if self.cmd_pending {
            self.cmd_pending = false;
            self.read_fetched = false;
            self.read_pending = false;
        }
        if self.cd & 0x20 != 0 && self.regs[REG_DMASRC_H] & DMA_TYPE_MASK == DMA_FILL {
            self.dma_run = false;
        }
        if self.fifo_full() {
            while self.fifo_full() {
                self.step(&mut NoBus);
            }
            self.hold_until = self.hold_until.max(self.clock);
        }
        let cd = if self.mode_5() { self.cd } else { (self.cd & 2) | 1 };
        self.fifo_push(value, cd);
        self.increment_address();
    }

    /// Write the control port: a register, or one of the two words of a
    /// command. A command that starts a DMA from the 68000's bus stops the
    /// 68000 until it is done: call `settle`.
    pub fn write_control(&mut self, value: u16) {
        self.sync();
        // A control write takes effect after the slot the access falls in.
        if self.clock < self.cpu_clock {
            self.step(&mut NoBus);
        }
        if self.cmd_pending {
            self.address_latch = ((value as u32) << 14) & 0x1C000;
            self.address = (self.address & 0x3FFF) | self.address_latch;
            // The DMA enable bit decides whether a command can set CD5.
            let keep = if self.regs[REG_MODE_2] & BIT_DMA_ENABLE != 0 { 0x03 } else { 0x23 };
            self.cd = (self.cd & keep) | ((value >> 2) as u8 & !keep);
            self.cmd_pending = false;
            self.read_fetched = false;
            self.read_pending = false;
            let slot = self.nominal_slot();
            if self.cd & 1 == 0 {
                self.read_latency = self.cpu_clock.max(self.clock) + slot * READ_LATENCY;
            }
            if self.cd & 0x20 != 0 && self.regs[REG_DMASRC_H] & DMA_TYPE_MASK != DMA_FILL {
                if self.regs[REG_DMASRC_H] & 0x80 == 0 {
                    // From the 68000's bus: the chip has the bus at once
                    // but takes three slots to read its first word.
                    let lead = if self.mode_5() && self.h40() { 48 } else { 60 };
                    self.run_full(self.clock + lead, &mut NoBus);
                    self.hold_until = self.hold_until.max(self.clock);
                }
                self.dma_run = true;
            }
            // A fill waits for the data write that gives it its byte.
        } else {
            self.address = self.address_latch | (value as u32 & 0x3FFF);
            self.cd = (self.cd & 0x3C) | (value >> 14) as u8;
            if value & 0xC000 == 0x8000 {
                self.reg_write(((value >> 8) & 0x1F) as usize, value as u8);
            } else if self.mode_5() {
                self.cmd_pending = true;
            } else {
                self.read_fetched = false;
                self.read_pending = false;
            }
        }
    }

    fn reg_write(&mut self, reg: usize, mut value: u8) {
        // In mode 4 the registers past 10 are not there.
        if reg >= if self.mode_5() { 24 } else { 11 } {
            return;
        }
        if reg == REG_MODE_1 && value & BIT_HVC_LATCH != 0 && self.regs[reg] & BIT_HVC_LATCH == 0 {
            self.hv_latch = self.hslot as u16 | self.ext_vcounter();
        } else if reg == REG_BG_COLOR {
            value &= 0x3F;
        }
        self.regs[reg] = value;
        if reg == REG_MODE_1 || reg == REG_MODE_2 || reg == REG_MODE_4 {
            self.update_video_params();
        }
    }

    /// After a write, or a data read: when the 68000 can't go on yet (the
    /// queue was full when it wrote, the read had to wait for its fetch, or
    /// a DMA that reads the 68000's bus is running), run the chip until it
    /// can and return that clock; otherwise return `clock` unchanged. The
    /// caller rounds the result up to the 68000's own clock.
    pub fn settle<S: DmaSource>(&mut self, clock: u64, src: &mut S) -> u64 {
        let mut never = u64::MAX;
        self.settle_with_gun(clock, src, &mut never)
    }

    /// The same, with a light gun that sees the beam at `gun`: it latches
    /// the counters then, though the 68000 is held, and `gun` becomes
    /// never.
    pub fn settle_with_gun<S: DmaSource>(&mut self, clock: u64, src: &mut S, gun: &mut u64) -> u64 {
        self.sync();
        if self.dma_from_bus() {
            while self.dma_from_bus() {
                self.step(src);
                if self.clock >= *gun {
                    self.latch_hv();
                    *gun = u64::MAX;
                }
            }
            self.hold_until = self.hold_until.max(self.clock);
        }
        let until = clock.max(self.hold_until);
        self.hold_until = 0;
        until
    }

    /// Whether a DMA that reads the 68000's bus is holding the 68000 now:
    /// ask before `settle`, which runs it out.
    pub fn dma_holds(&self) -> bool {
        self.dma_from_bus()
    }

    fn dma_from_bus(&self) -> bool {
        self.dma_run && self.regs[REG_DMASRC_H] & 0x80 == 0
    }

    // ---- Interrupts ----

    /// The level of the highest interrupt the chip is asking the 68000 for
    /// now (6 vertical, 4 horizontal, 2 external), or 0. The vertical one
    /// counts from the start of its slot, a slot before the status word
    /// shows it.
    pub fn interrupt(&self) -> u8 {
        if (self.vint_pending || self.vint_due()) && self.regs[REG_MODE_2] & BIT_VINT_EN != 0 {
            6
        } else if self.hint_pending && self.regs[REG_MODE_1] & BIT_HINT_EN != 0 {
            4
        } else if self.ext_pending && self.regs[REG_MODE_3] & BIT_EINT_EN != 0 {
            2
        } else {
            0
        }
    }

    /// The next slot to run is the one that raises the vertical interrupt.
    fn vint_due(&self) -> bool {
        let (line, slot) = if self.mode_5() { (self.inactive_start, VINT_SLOT) } else { (self.inactive_start + 1, VINT_SLOT_MODE4) };
        self.hslot == slot && self.vcounter == line && !self.is_active()
    }

    /// The 68000 acknowledged an interrupt. The chip doesn't look at the
    /// level: it clears the vertical interrupt if that is pending and
    /// enabled, or else the horizontal one, whichever the 68000 meant.
    /// (The external one, cleared last, is this module's own.)
    pub fn acknowledge(&mut self, _level: u8) {
        self.sync();
        if !self.mode_5() {
            return;
        }
        if self.vint_pending && self.regs[REG_MODE_2] & BIT_VINT_EN != 0 {
            self.vint_pending = false;
        } else if self.hint_pending && self.regs[REG_MODE_1] & BIT_HINT_EN != 0 {
            self.hint_pending = false;
        } else {
            self.ext_pending = false;
        }
    }

    /// Whether the Z80's interrupt line is low now. It goes low with the
    /// vertical interrupt, enabled or not, and stays so for 2,573 master
    /// clocks, most of a line. "Now" is the time `run_to` was last given.
    pub fn z80_interrupt(&self) -> bool {
        self.vint_due() || self.cpu_clock.max(self.clock) < self.z80_int_end
    }

    /// The master clock at which `interrupt()` or `z80_interrupt()` may
    /// next change by the chip's own doing, so the caller needn't ask after
    /// every instruction. May be early, never late. A port write can change
    /// the answer: ask again after one.
    pub fn next_event(&self) -> u64 {
        // The bus asks after every cycle of the 68000: `wake`, when it is
        // known, is this very clock.
        if self.wake != 0 {
            return self.wake;
        }
        self.find_next_event()
    }

    fn find_next_event(&self) -> u64 {
        let h40 = self.h40();
        let mode_5 = self.mode_5();
        if h40 && !mode_5 {
            // A line of this mix isn't 3,420 clocks: don't guess.
            return self.clock + 16;
        }
        let offsets = if h40 { &H40_OFFSETS } else { &H32_OFFSETS };
        let here = offsets[self.hslot as usize] as i32;
        let until = |slot: u8| {
            let d = (offsets[slot as usize] as i32 - here).rem_euclid(MCLKS_LINE as i32);
            if d == 0 { MCLKS_LINE } else { d as u64 }
        };
        let (line_change, vint_slot) = match (mode_5, h40) {
            (true, true) => (LINE_CHANGE_H40, VINT_SLOT),
            (true, false) => (LINE_CHANGE_H32, VINT_SLOT),
            _ => (LINE_CHANGE_MODE4, VINT_SLOT_MODE4),
        };
        let mut next = self.clock + until(line_change).min(until(vint_slot));
        if self.vint_due() {
            next = next.min(self.clock + Z80_INT_MCLKS);
        } else if self.cpu_clock.max(self.clock) < self.z80_int_end {
            next = next.min(self.z80_int_end);
        }
        next
    }

    /// Whether the counters stop where they are when a port asks.
    pub fn holds_counters(&self) -> bool {
        self.regs[REG_MODE_1] & BIT_HVC_LATCH != 0
    }

    /// A controller port's TH line fell: latch the counters (they show
    /// while register 0's latch bit is set), and ask for the external
    /// interrupt if register 11 enables it.
    pub fn latch_hv(&mut self) {
        self.sync();
        self.hv_latch = self.hslot as u16 | self.ext_vcounter();
        if self.regs[REG_MODE_3] & BIT_EINT_EN != 0 {
            self.ext_pending = true;
        }
    }

    // ---- The picture ----

    /// When the beam is next on this line of the picture, `across` of the
    /// way (0 to 1). Ask at the end of a frame.
    pub fn beam_at(&mut self, line: u64, across: f32) -> u64 {
        self.sync();
        let h40 = self.h40() && self.mode_5();
        let (offsets, change, width) = if h40 { (&H40_OFFSETS, LINE_CHANGE_H40, 320.0) } else { (&H32_OFFSETS, LINE_CHANGE_H32, 256.0) };
        // The counter steps before the line's slots are over.
        let now = u64::from(self.vcounter) - u64::from(self.hslot >= change && self.vcounter > 0);
        let lines = if self.pal { 313 } else { 262 } + line - now.min(261);
        let slot = BG_START_SLOT as usize + (BORDER_LEFT + (across * width) as usize) / 2;
        self.clock + lines * MCLKS_LINE + u64::from(offsets[slot]) - u64::from(offsets[self.hslot as usize])
    }

    /// True once each time a frame's last visible line has been drawn (it
    /// clears the flag).
    pub fn take_frame(&mut self) -> bool {
        // This changes nothing `wake` depends on: it stays, and is found
        // again here after a port access has dropped it, as the bus calls
        // this after every one.
        if self.waiting {
            self.catch_up(&mut NoBus);
        }
        self.find_wake();
        std::mem::take(&mut self.frame_done)
    }

    /// The picture, RGBA. Whole when `take_frame` has just returned true;
    /// the chip draws the next frame into the same buffer as it runs on.
    /// Its size is that of the frame's first line: 320 or 256 wide, 224 or
    /// 240 high, or 448 or 480 while interlace doubles the lines, when each
    /// frame draws every other row. (192 high while the chip is in mode 4,
    /// which is how it powers on.)
    pub fn framebuffer(&self) -> &Framebuffer {
        &self.fb
    }

    // ---- Small questions ----

    fn h40(&self) -> bool {
        self.regs[REG_MODE_4] & BIT_H40 != 0
    }

    fn mode_5(&self) -> bool {
        self.regs[REG_MODE_2] & BIT_MODE_5 != 0
    }

    fn is_active(&self) -> bool {
        self.state != INACTIVE && self.regs[REG_MODE_2] & BIT_DISP_EN != 0
    }

    fn fifo_full(&self) -> bool {
        self.fifo_read == self.fifo_write as i8
    }

    /// A slot's usual length in the mode the registers ask for.
    fn nominal_slot(&self) -> u64 {
        if self.h40() { 16 } else { 20 }
    }

    /// The length of the slot about to run.
    fn slot_len(&self) -> u64 {
        self.slot_len_of(self.hslot)
    }

    /// The length the slot `slot` would have now.
    fn slot_len_of(&self, slot: u8) -> u64 {
        if self.h40() && (self.mode_5() || !self.is_active()) {
            if (230..247).contains(&slot) { H40_HSYNC[slot as usize - 230] as u64 } else { 16 }
        } else {
            20
        }
    }

    /// Whether the chip refreshes its memory in this slot of a blanked
    /// line, and so does nothing else. From BlastEm, whose 256-wide slots
    /// are its guess.
    fn is_refresh(&self, slot: u8) -> bool {
        if self.h40() {
            matches!(slot, 250 | 26 | 59 | 90 | 122 | 154)
        } else {
            matches!(slot, 243 | 19 | 51 | 83 | 115)
        }
    }

    /// What follows from the mode registers. Ported from BlastEm's
    /// `update_video_params`.
    fn update_video_params(&mut self) {
        let wake = |vdp: &mut Vdp| {
            // Back from being held off for want of a mode.
            if vdp.state == INACTIVE {
                if vdp.vcounter < vdp.inactive_start {
                    vdp.state = ACTIVE;
                } else if vdp.vcounter == 0x1FF {
                    vdp.state = PREPARING;
                    if vdp.done_composite == 0 {
                        vdp.comp = [0; LINEBUF];
                    }
                }
            }
        };
        if self.mode_5() {
            // The 240-line bit on an NTSC machine counts to 240 as well,
            // and then never finds its way back: the picture rolls.
            self.inactive_start = if self.regs[REG_MODE_2] & BIT_V30 != 0 { 240 } else { 224 };
            self.max_sprites_line = if self.h40() { MAX_SPRITES_LINE } else { MAX_SPRITES_LINE_H32 } as u8;
            wake(self);
        } else {
            self.inactive_start = 192;
            if self.regs[REG_MODE_1] & BIT_MODE_4 == 0 {
                // Neither mode 4 nor mode 5: the chip shows nothing.
                self.state = INACTIVE;
            } else {
                wake(self);
            }
        }
        self.double_res = self.regs[REG_MODE_4] & (BIT_INTERLACE | BIT_DOUBLE_RES) == (BIT_INTERLACE | BIT_DOUBLE_RES);
        if self.regs[REG_MODE_4] & BIT_INTERLACE == 0 {
            self.even_field = false;
        }
    }

    /// The line counter's jump: from where, to where.
    fn jump_params(&self) -> (u16, u16) {
        if self.mode_5() {
            match (self.pal, self.regs[REG_MODE_2] & BIT_V30 != 0) {
                (true, true) => (0x10B, 0x1D2),
                (true, false) => (0x103, 0x1CA),
                (false, true) => (0x100, 0x1FA),
                (false, false) => (0xEB, 0x1E5),
            }
        } else if self.pal {
            (0xF3, 0x1BA)
        } else {
            (0xDB, 0x1D5)
        }
    }

    // ---- Memory ----

    fn sat_address(&self) -> u32 {
        let mut addr = (self.regs[REG_SAT] as u32) << 9;
        if self.regs[REG_MODE_2] & BIT_128K_VRAM == 0 {
            addr &= 0xFFFF;
        }
        if self.h40() {
            addr &= 0x1FC00;
        }
        addr
    }

    /// A byte is going to VRAM: if it falls in the first half of a sprite's
    /// entry within the table's present place, the chip's copy takes it too.
    fn update_sat_byte(&mut self, mut address: u32, value: u8) {
        if !self.mode_5() || address & 4 != 0 {
            return;
        }
        if self.regs[REG_MODE_2] & BIT_128K_VRAM == 0 {
            address &= 0xFFFF;
        }
        let sat = self.sat_address();
        if address >= sat && address < sat + SAT_CACHE as u32 * 2 {
            let at = address - sat;
            self.sat_cache[((at & 3) | (at >> 1 & 0x1FC)) as usize] = value;
        }
    }

    fn write_vram_byte(&mut self, address: u32, value: u8) {
        let address = if self.mode_5() { address & 0xFFFF } else { mode4_address(address) };
        self.vram[address as usize] = value;
    }

    /// A word write with register 1's 128 KB bit set: the chip expects
    /// memory twice as wide, and of each word only one byte finds the 64 KB
    /// there is.
    fn write_vram_word(&mut self, address: u32, value: u16) {
        let address = ((address & 0x3FC) | (address >> 1 & 0xFC01) | (address >> 9 & 0x2)) ^ 1;
        self.vram[(address & 0xFFFF) as usize] = value as u8;
    }

    fn update_color(&mut self, index: usize) {
        let value = self.cram[index];
        let (r, g, b) = ((value >> 1 & 7) as usize, (value >> 5 & 7) as usize, (value >> 9 & 7) as usize);
        self.colors[index] = [LEVELS[r], LEVELS[g], LEVELS[b], 255];
        self.colors[index + SHADOW as usize] = [LEVELS_SHADOW[r], LEVELS_SHADOW[g], LEVELS_SHADOW[b], 255];
        self.colors[index + HIGHLIGHT as usize] = [LEVELS_HIGHLIGHT[r], LEVELS_HIGHLIGHT[g], LEVELS_HIGHLIGHT[b], 255];
    }

    fn write_cram(&mut self, address: u32, mut value: u16) {
        let index = if self.mode_5() {
            (address as usize / 2) & 63
        } else {
            value = (value << 1 & 0xE) | (value << 2 & 0xE0) | (value & 0xE00);
            address as usize & 0x1F
        };
        self.cram[index] = value;
        self.update_color(index);
        // The write shows as a dot of the new color where the beam is.
        if self.hslot >= BG_START_SLOT && self.hslot <= BG_END_H40 {
            let x = ((self.hslot - BG_START_SLOT) as usize * 2 + 1).wrapping_sub(BORDER_LEFT);
            if x < 320 {
                self.line_rgb[x] = self.colors[index];
            }
        }
    }

    fn increment_address(&mut self) {
        self.address = self.address.wrapping_add(self.regs[REG_AUTOINC] as u32);
        if !self.mode_5() {
            self.address = self.address.wrapping_add(1);
        }
        self.address &= 0x1FFFF;
    }

    fn fifo_push(&mut self, value: u16, cd: u8) {
        let clock = self.clock + self.nominal_slot() * FIFO_LATENCY;
        self.fifo[self.fifo_write as usize] = FifoEntry { clock, address: self.address, value, cd, partial: 0 };
        if self.fifo_read < 0 {
            self.fifo_read = self.fifo_write as i8;
        }
        self.fifo_write = (self.fifo_write + 1) & 3;
    }

    /// One step of a DMA: the source and the address move on, the length
    /// counts down, and at zero the DMA is over. The source's top register
    /// doesn't carry, so the source wraps within 128 KB.
    fn advance_dma(&mut self) {
        self.regs[REG_DMASRC_L] = self.regs[REG_DMASRC_L].wrapping_add(1);
        if self.regs[REG_DMASRC_L] == 0 {
            self.regs[REG_DMASRC_M] = self.regs[REG_DMASRC_M].wrapping_add(1);
        }
        self.address = self.address.wrapping_add(self.regs[REG_AUTOINC] as u32) & 0x1FFFF;
        let len = (((self.regs[REG_DMALEN_H] as u16) << 8) | self.regs[REG_DMALEN_L] as u16).wrapping_sub(1);
        self.regs[REG_DMALEN_H] = (len >> 8) as u8;
        self.regs[REG_DMALEN_L] = len as u8;
        if len == 0 {
            self.dma_run = false;
            self.cd &= 0xF;
        }
    }

    /// A slot the chip has free for the processor: the oldest queued write
    /// goes to memory, or a fill or copy does a byte, or a read fetches.
    /// Ported from BlastEm's `external_slot`.
    fn external_slot(&mut self) {
        let dma_type = self.regs[REG_DMASRC_H] & DMA_TYPE_MASK;
        if self.dma_run && dma_type == DMA_FILL && self.fifo_read < 0 {
            // A fill writes the last queued entry again, at the next address.
            self.fifo_read = ((self.fifo_write + 3) & 3) as i8;
            let entry = &mut self.fifo[self.fifo_read as usize];
            entry.clock = self.clock;
            entry.address = self.address;
            entry.partial = 1;
            self.advance_dma();
        }
        if self.fifo_read >= 0 && self.fifo[self.fifo_read as usize].clock <= self.clock {
            let at = self.fifo_read as usize;
            let start = self.fifo[at];
            let wide = self.regs[REG_MODE_2] & (BIT_128K_VRAM | BIT_MODE_5) == (BIT_128K_VRAM | BIT_MODE_5);
            match start.cd & 0xF {
                VRAM_WRITE => {
                    if wide {
                        if self.mode_5() && start.address & 4 == 0 {
                            let sat = self.sat_address();
                            if start.address >= sat && start.address < sat + SAT_CACHE as u32 * 2 {
                                let a = start.address - sat;
                                let a = ((a & 3) | (a >> 1 & 0x1FC)) as usize;
                                self.sat_cache[a] = (start.value >> 8) as u8;
                                self.sat_cache[a ^ 1] = start.value as u8;
                            }
                        }
                        self.write_vram_word(start.address, start.value);
                    } else {
                        // A word goes as two bytes, the low one first, each
                        // to the address with its low bit flipped. A fill's
                        // byte is the high one.
                        let byte = if start.partial == 1 { (start.value >> 8) as u8 } else { start.value as u8 };
                        let address = start.address ^ 1;
                        self.update_sat_byte(address, byte);
                        self.write_vram_byte(address, byte);
                        if start.partial == 0 {
                            self.fifo[at].address = address;
                            self.fifo[at].partial = 1;
                            return;
                        }
                    }
                }
                CRAM_WRITE => {
                    // A fill here writes not its own word but the one in
                    // the queue's next place: the write four back.
                    let value = if start.partial != 0 { self.fifo[self.fifo_write as usize].value } else { start.value };
                    self.write_cram(start.address, value);
                }
                VSRAM_WRITE => {
                    let index = (start.address as usize / 2) & 63;
                    if index < VSRAM_SIZE {
                        self.vsram[index] = if start.partial != 0 { self.fifo[self.fifo_write as usize].value } else { start.value };
                    }
                }
                _ => {
                    // A write to no memory at all still takes its slots.
                    if self.cd & 6 == 0 && start.partial == 0 && !wide {
                        self.fifo[at].partial = 1;
                        return;
                    }
                }
            }
            self.fifo_read = (self.fifo_read + 1) & 3;
            if self.fifo_read == self.fifo_write as i8 {
                if self.cd & 0x20 != 0 && dma_type == DMA_FILL {
                    self.dma_run = true;
                }
                self.fifo_read = -1;
            }
        } else if self.dma_run && dma_type == DMA_COPY {
            // A copy within VRAM: a slot to read a byte, a slot to write it.
            if self.read_fetched {
                let address = self.address ^ 1;
                let byte = self.prefetch as u8;
                // BlastEm leaves the sprite copy out of this; the chip's
                // copy listens to every write to VRAM.
                self.update_sat_byte(address, byte);
                self.write_vram_byte(address, byte);
                self.advance_dma();
                self.read_fetched = false;
            } else {
                let source = ((self.regs[REG_DMASRC_M] as usize) << 8) | (self.regs[REG_DMASRC_L] ^ 1) as usize;
                self.prefetch = self.vram[source] as u16;
                self.read_fetched = true;
            }
        } else if self.cd & 1 == 0 && !self.read_fetched && !self.cmd_pending && self.read_latency <= self.clock {
            // The bits a memory doesn't have come from the queue's next place.
            let stale = self.fifo[self.fifo_write as usize].value;
            match self.cd & 0xF {
                VRAM_READ => {
                    if self.read_pending {
                        self.prefetch |= self.vram[(self.address as usize & 0xFFFE) | 1] as u16;
                        self.read_fetched = true;
                        self.read_pending = false;
                        self.increment_address();
                    } else {
                        self.prefetch = (self.vram[self.address as usize & 0xFFFE] as u16) << 8;
                        self.read_pending = true;
                    }
                }
                VRAM_READ8 => {
                    let mut address = self.address ^ 1;
                    if !self.mode_5() {
                        address = mode4_address(address);
                    }
                    self.prefetch = self.vram[(address & 0xFFFF) as usize] as u16 | (stale & 0xFF00);
                    self.read_fetched = true;
                    self.increment_address();
                }
                CRAM_READ => {
                    self.prefetch = (self.cram[(self.address as usize / 2) & 63] & CRAM_BITS) | (stale & !CRAM_BITS);
                    self.read_fetched = true;
                    self.increment_address();
                }
                VSRAM_READ => {
                    // Past the 40 entries there are, BlastEm gives the first.
                    let mut index = (self.address as usize / 2) & 63;
                    if index >= VSRAM_SIZE {
                        index = 0;
                    }
                    self.prefetch = (self.vsram[index] & VSRAM_BITS) | (stale & !VSRAM_BITS);
                    self.read_fetched = true;
                    self.increment_address();
                }
                _ => {}
            }
        }
    }

    /// A DMA from the 68000's bus reads a word into the queue, in any slot
    /// the queue has room. On a blanked line (`slot` given) not in the slot
    /// after a refresh. Ported from BlastEm's `run_dma_src`.
    fn run_dma_src<S: DmaSource>(&mut self, src: &mut S, slot: Option<u8>) {
        if self.fifo_full() || self.regs[REG_DMASRC_H] & 0x80 != 0 {
            return;
        }
        if slot.is_some_and(|slot| self.is_refresh(slot.wrapping_sub(1))) {
            return;
        }
        let source = ((self.regs[REG_DMASRC_H] as u32 & 0x7F) << 16) | ((self.regs[REG_DMASRC_M] as u32) << 8) | self.regs[REG_DMASRC_L] as u32;
        let value = src.dma_read(source << 1);
        self.fifo_push(value, self.cd);
        self.advance_dma();
    }

    // ---- Sprites ----

    /// Phase one: walk the chip's copy of the sprite table by its links,
    /// two sprites a slot, noting those that cross the next line. Ported
    /// from BlastEm's `scan_sprite_table`.
    fn scan_sprite_table(&mut self) {
        let max = self.max_sprites_line;
        if self.sprite_index == 0 || (self.slot_counter >= max && self.sprite_overflow) {
            return;
        }
        let mut line = self.vcounter as u32 + 1;
        let (ymask, ymin, height_mult) = if self.double_res {
            line = line * 2 + self.even_field as u32;
            (0x3FF, 256, 16)
        } else {
            (0x1FF, 128, 8)
        };
        self.sprite_index &= 0x7F;
        line = (line + ymin) & ymask;
        for second in [false, true] {
            if self.sprite_index >= MAX_SPRITES_FRAME {
                self.sprite_index = 0;
                return;
            }
            let at = self.sprite_index as usize * 4;
            let y = (((self.sat_cache[at] & 3) as u32) << 8 | self.sat_cache[at + 1] as u32) & ymask;
            let height = ((self.sat_cache[at + 2] & 3) as u32 + 1) * height_mult;
            if y <= line && line < y + height {
                if self.slot_counter >= max {
                    self.sprite_overflow = true;
                    return;
                }
                self.sprite_info[self.slot_counter as usize] = SpriteInfo { size: self.sat_cache[at + 2], index: self.sprite_index };
                self.slot_counter += 1;
            }
            self.sprite_index = self.sat_cache[at + 3] & 0x7F;
            if second || self.sprite_index == 0 || self.slot_counter >= max {
                break;
            }
        }
    }

    /// Phase two: read the rest of one found sprite from VRAM, and work out
    /// which row of its tiles the line shows. Ported from BlastEm's
    /// `read_sprite_x`. The found sprites sit at the end of the line's
    /// places, so the first slots of a line with few sprites read nothing.
    #[inline]
    fn read_sprite_x(&mut self) {
        if self.cur_slot == self.max_sprites_line as i8 {
            self.cur_slot = 0;
        }
        if self.cur_slot >= 0 && (self.cur_slot as u8) < self.slot_counter && self.sprite_draws > 0 {
            let info = self.sprite_info[self.cur_slot as usize];
            let width = ((info.size >> 2) & 3) + 1;
            let mut height = ((info.size & 3) + 1) * 8;
            let mut line = self.vcounter as u32 + 1;
            let (ymask, ymin) = if self.double_res {
                line = line * 2 + self.even_field as u32;
                height *= 2;
                (0x3FFu32, 256)
            } else {
                (0x1FF, 128)
            };
            let mut index = info.index as u32;
            if !self.h40() {
                index &= 63;
            }
            let att = (self.sat_address() + index * 8 + 4) as usize;
            let byte = |off: usize| self.vram[(att + off) & 0xFFFF] as u16;
            let tileinfo = byte(0) << 8 | byte(1);
            let x_pos = ((byte(2) & 3) << 8 | byte(3)) & 0x1FF;
            let cache = info.index as usize * 4;
            line = (line + ymin) & ymask;
            let y = (((self.sat_cache[cache] as u32) << 8) | self.sat_cache[cache + 1] as u32) & ymask;
            let row = if tileinfo & MAP_V_FLIP != 0 { (y + height as u32 - 1).wrapping_sub(line) } else { line.wrapping_sub(y) };
            let row = row & (ymask >> 4);
            let tile = if self.double_res { (tileinfo & 0x3FF) << 6 } else { (tileinfo & 0x7FF) << 5 };
            let address = tile.wrapping_add(row as u16 * 4);
            self.sprite_draws -= 1;
            self.sprite_draw[self.sprite_draws as usize] =
                SpriteDraw { address, x_pos: x_pos as i16, pal_priority: ((tileinfo >> 9) & 0x70) as u8, h_flip: tileinfo & MAP_H_FLIP != 0, width, height };
        }
        self.cur_slot = self.cur_slot.saturating_add(1);
    }

    /// Phase three: draw one cell, eight dots, of one sprite into the line
    /// buffer. The slots there are for this make the limit on a line's
    /// sprite dots. Ported from BlastEm's `render_sprite_cells`.
    fn render_sprite_cells(&mut self) {
        if self.cur_slot < 0 {
            self.cur_slot += 32;
        }
        if self.cur_slot >= MAX_SPRITES_LINE as i8 {
            self.cur_slot -= 1;
            return;
        }
        let d = self.sprite_draw[self.cur_slot as usize];
        let start = d.address.wrapping_add((self.sprite_x_offset as u16).wrapping_mul(d.height as u16 * 4));
        if d.x_pos != 0 {
            let (mut x, dir): (i32, i32) = if d.h_flip {
                (d.x_pos as i32 + 7 + 8 * (d.width as i32 - self.sprite_x_offset as i32 - 1), -1)
            } else {
                (d.x_pos as i32 + self.sprite_x_offset as i32 * 8, 1)
            };
            self.can_mask = true;
            if !self.masked {
                x -= 128;
                let mut collide = 0;
                if x > -8 && x < 327 {
                    for i in 0..4 {
                        let byte = self.vram[start.wrapping_add(i) as usize];
                        for pixel in [byte >> 4, byte & 0xF] {
                            if (0..320).contains(&x) {
                                let dot = &mut self.linebuf[x as usize];
                                if *dot & 0xF == 0 {
                                    *dot = pixel | d.pal_priority;
                                } else {
                                    collide |= pixel;
                                }
                            }
                            x += dir;
                        }
                    }
                }
                if collide != 0 {
                    self.sprite_collide = true;
                }
            }
        } else if self.can_mask {
            // A sprite at x = 0 hides the rest of the line's sprites, if a
            // sprite with a place came before it: on this line, or left
            // over from a line that ran out of slots.
            self.masked = true;
            self.can_mask = false;
        }
        self.sprite_x_offset = self.sprite_x_offset.wrapping_add(1);
        if self.sprite_x_offset == d.width {
            self.sprite_draw[self.cur_slot as usize].x_pos = 0;
            self.sprite_x_offset = 0;
            self.cur_slot -= 1;
        }
    }

    /// The slot where phase three starts over: the line buffer is cleared
    /// and the places phase two left empty are marked so.
    fn start_sprite_render(&mut self, max: usize) {
        self.cur_slot = max as i8 - 1;
        self.linebuf = [0; 320];
        self.masked = false;
        while self.sprite_draws > 0 {
            self.sprite_draws -= 1;
            self.sprite_draw[self.sprite_draws as usize].x_pos = 0;
        }
    }

    // ---- Planes ----

    /// Read the two map entries of a plane's column pair, the window's in
    /// place of plane A's where the window is. Ported from BlastEm's
    /// `read_map_scroll`.
    #[inline(always)]
    fn read_map_scroll(&mut self, column: u16, plane_b: bool) {
        let which = plane_b as usize;
        let mut line = self.vcounter as u32;
        let (window_line_shift, v_offset_mask, vscroll_shift) = if self.double_res {
            line = line * 2 + self.even_field as u32;
            (4, 0xF, 4)
        } else {
            (3, 0x7, 3)
        };
        if self.regs[REG_MODE_3] & BIT_VSCROLL != 0 {
            if column == 0 {
                if self.h40() {
                    // The column left of the first has no entry of its own.
                    // What the chip uses differs from console to console;
                    // this is the AND of the first pair, as on many.
                    if !plane_b {
                        self.vscroll_latch[0] &= self.vscroll_latch[1];
                        self.vscroll_latch[1] = self.vscroll_latch[0];
                    }
                } else {
                    self.vscroll_latch = [0; 2];
                }
            } else {
                self.vscroll_latch[which] = self.vsram[(column as usize - 2 + which) % VSRAM_SIZE];
            }
        }
        if !plane_b {
            let (left_col, right_col) = if self.window_h_latch & 0x80 != 0 {
                ((self.window_h_latch as u16 & 0x1F) * 2 + 2, 42)
            } else {
                let right = (self.window_h_latch as u16 & 0x1F) * 2;
                (0, if right != 0 { right + 2 } else { 0 })
            };
            let (top_line, bottom_line) = if self.window_v_latch & 0x80 != 0 {
                ((self.window_v_latch as u32 & 0x1F) << window_line_shift, if self.double_res { 481 } else { 241 })
            } else {
                (0, (self.window_v_latch as u32 & 0x1F) << window_line_shift)
            };
            if (column >= left_col && column < right_col) || (line >= top_line && line < bottom_line) {
                let mut address = (self.regs[REG_WINDOW] as u32) << 10;
                let (line_offset, mut mask) = if self.h40() {
                    address &= 0xF000;
                    (((line >> vscroll_shift) * 64 * 2) & 0xFFF, 0x7F)
                } else {
                    address &= 0xF800;
                    (((line >> vscroll_shift) * 32 * 2) & 0xFFF, 0x3F)
                };
                if self.double_res {
                    mask = mask << 1 | 1;
                }
                let entry = |col: u16| {
                    let offset = (address + line_offset + ((col as u32 * 2) & mask)) as usize;
                    (self.vram[offset & 0xFFFF] as u16) << 8 | self.vram[(offset + 1) & 0xFFFF] as u16
                };
                self.col_1 = entry(column.wrapping_sub(2));
                self.col_2 = entry(column.wrapping_sub(1));
                self.v_offset = (line & v_offset_mask) as u8;
                self.window = true;
                return;
            } else if column == right_col {
                // The first columns of plane A right of a window on the left
                // come out wrong on the chip when A is scrolled: see
                // `render_map_output`.
                self.window_edge = true;
                self.window = false;
            } else {
                self.window = false;
                self.window_edge = false;
            }
        }
        let address = if plane_b { (self.regs[REG_SCROLL_B] as u32 & 0x7) << 13 } else { (self.regs[REG_SCROLL_A] as u32 & 0x38) << 10 };
        let hscroll_val = if plane_b { self.hscroll_b } else { self.hscroll_a };
        let mut vscroll = 0xFF | (self.regs[REG_SCROLL] as u32 & 0x30) << 4;
        if self.double_res {
            vscroll = vscroll << 1 | 1;
        }
        vscroll &= self.vscroll_latch[which] as u32 + line;
        self.v_offset = (vscroll & v_offset_mask) as u8;
        vscroll >>= vscroll_shift;
        // The plane's width in cells, less one, and the row's shift. The
        // width code 2 is no size: the chip shows one row over and over.
        const HSCROLL_MASKS: [u16; 4] = [0x1F, 0x3F, 0x1F, 0x7F];
        const V_SHIFTS: [u32; 4] = [6, 7, 16, 8];
        let size = self.regs[REG_SCROLL] as usize & 3;
        let entry = |i: u16| {
            let hscroll = column.wrapping_sub(2).wrapping_add(i).wrapping_sub((hscroll_val / 8) & 0xFFFE) & HSCROLL_MASKS[size];
            let offset = (address + (((vscroll << V_SHIFTS[size]) + hscroll as u32 * 2) & 0x1FFF)) as usize;
            (self.vram[offset] as u16) << 8 | self.vram[offset + 1] as u16
        };
        self.col_1 = entry(0);
        self.col_2 = entry(1);
    }

    /// Read a tile's row for the line: eight dots, each with the tile's
    /// palette and priority. Ported from BlastEm's `render_map`.
    fn render_map(&self, col: u16) -> [u8; 8] {
        let (address, vflip_base) = if self.double_res { ((col as usize & 0x3FF) << 6, 60) } else { ((col as usize & 0x7FF) << 5, 28) };
        // The row can be out of step with the mode for a slot when the
        // mode changes under it: wrap, where BlastEm would read on.
        let row = 4 * self.v_offset as usize;
        let address = if col & MAP_V_FLIP != 0 { address + (vflip_base + 64 - row) % 64 } else { address + row };
        let pal_priority = ((col >> 9) & 0x70) as u8;
        let mut out = [0; 8];
        for i in 0..4 {
            if col & MAP_H_FLIP != 0 {
                let byte = self.vram[(address + 3 - i) & 0xFFFF];
                out[i * 2] = pal_priority | (byte & 0xF);
                out[i * 2 + 1] = pal_priority | (byte >> 4);
            } else {
                let byte = self.vram[(address + i) & 0xFFFF];
                out[i * 2] = pal_priority | (byte >> 4);
                out[i * 2 + 1] = pal_priority | (byte & 0xF);
            }
        }
        out
    }

    fn render_map_a(&mut self, col: u16, offset: u8) {
        let dots = self.render_map(col);
        for (i, dot) in dots.into_iter().enumerate() {
            self.tmp_buf_a[(self.buf_a_off as usize + offset as usize + i) & SCROLL_MASK] = dot;
        }
    }

    fn render_map_b(&mut self, col: u16, offset: u8) {
        let dots = self.render_map(col);
        for (i, dot) in dots.into_iter().enumerate() {
            self.tmp_buf_b[(self.buf_b_off as usize + offset as usize + i) & SCROLL_MASK] = dot;
        }
    }

    /// The last slot of a column pair: plane B's second tile is read, and
    /// the sixteen dots the pair covers are mixed from the planes and the
    /// sprites. `col` 0 is the pair left of the picture, there for the
    /// scroll's sake, and mixes nothing. Ported from BlastEm's
    /// `render_map_output` and the functions under it.
    fn render_map_output(&mut self, col: u16) {
        if self.state == PREPARING {
            // The line before the first shows nothing.
            if col == 0 {
                self.comp[..BORDER_LEFT].fill(0);
                self.done_composite = BORDER_LEFT as u16;
            } else {
                let at = BORDER_LEFT + (col as usize - 2) * 8;
                self.comp[at..at + 16].fill(0);
                self.done_composite = at as u16 + 16;
            }
            return;
        }
        self.render_map_b(self.col_2, 8);
        if col == 0 {
            self.comp[..BORDER_LEFT].fill(0);
            self.done_composite = BORDER_LEFT as u16;
        } else {
            let col = col as usize - 2;
            // Where in plane A's buffer the sixteen dots start, and how the
            // index wraps. The window isn't scrolled. Right after a window
            // the chip shows the pair's own sixteen dots turned round by
            // the fine scroll, not the end of the pair before.
            let (a_base, mut a_off, a_mask) = if self.window {
                (0, self.buf_a_off as usize, SCROLL_MASK)
            } else if self.window_edge {
                (self.buf_a_off as usize, 0usize.wrapping_sub(self.hscroll_a_fine as usize), 15)
            } else {
                (0, (self.buf_a_off as usize).wrapping_sub(self.hscroll_a_fine as usize), SCROLL_MASK)
            };
            let mut b_off = (self.buf_b_off as usize).wrapping_sub(self.hscroll_b_fine as usize);
            let bg = self.backdrop();
            let highlight = self.regs[REG_MODE_4] & BIT_HIGHLIGHT != 0;
            let mut start = 0;
            let at = BORDER_LEFT + col * 8;
            if col == 0 && self.regs[REG_MODE_1] & BIT_COL0_MASK != 0 {
                // The left eight dots blanked to the backdrop. (BlastEm
                // forgets to step the planes past them when shadow and
                // highlight are on; this steps them in both.)
                self.comp[at..at + 8].fill(if highlight { SHADOW } else { 0 });
                start = 8;
                a_off = a_off.wrapping_add(8);
                b_off = b_off.wrapping_add(8);
            }
            for i in start..16 {
                let plane_a = self.tmp_buf_a[(a_base + (a_off & a_mask)) & SCROLL_MASK];
                let plane_b = self.tmp_buf_b[b_off & SCROLL_MASK];
                let sprite = self.linebuf[(col * 8 + i) % 320];
                a_off = a_off.wrapping_add(1);
                b_off = b_off.wrapping_add(1);
                let mut pixel = bg;
                if plane_b & 0xF != 0 {
                    pixel = plane_b;
                }
                if plane_a & 0xF != 0 && (plane_a & BUF_PRIORITY) >= (pixel & BUF_PRIORITY) {
                    pixel = plane_a;
                }
                self.comp[at + i] = if !highlight {
                    if sprite & 0xF != 0 && (sprite & BUF_PRIORITY) >= (pixel & BUF_PRIORITY) {
                        pixel = sprite;
                    }
                    pixel & 0x3F
                } else {
                    // A dot is in shadow unless a plane's tile there has
                    // priority. Palette 3's colors 14 and 15 in a sprite
                    // are not colors: one lights what is under it, the
                    // other shades it.
                    let mut intensity = (plane_b | plane_a) & BUF_PRIORITY;
                    if sprite & 0xF != 0 && (sprite & BUF_PRIORITY) >= (pixel & BUF_PRIORITY) {
                        match sprite & 0x3F {
                            0x3E => intensity += BUF_PRIORITY,
                            0x3F => intensity = 0,
                            _ => {
                                pixel = sprite;
                                if pixel & 0xF == 0xE {
                                    intensity = BUF_PRIORITY;
                                } else {
                                    intensity |= pixel & BUF_PRIORITY;
                                }
                            }
                        }
                    }
                    (pixel & 0x3F) + if intensity == BUF_PRIORITY << 1 { HIGHLIGHT } else if intensity != 0 { 0 } else { SHADOW }
                };
            }
            self.done_composite = at as u16 + 16;
        }
        self.buf_a_off = (self.buf_a_off + SCROLL_DRAW) & SCROLL_MASK as u8;
        self.buf_b_off = (self.buf_b_off + SCROLL_DRAW) & SCROLL_MASK as u8;
    }

    /// The slot that reads the line's horizontal scroll from its table.
    fn read_hscroll(&mut self) {
        let mut address = (self.regs[REG_HSCROLL] as usize & 0x3F) << 10;
        let mut mask = 0;
        if self.regs[REG_MODE_3] & 0x2 != 0 {
            mask |= 0xF8;
        }
        if self.regs[REG_MODE_3] & 0x1 != 0 {
            mask |= 0x7;
        }
        address += (self.vcounter as usize & mask) * 4;
        self.hscroll_a = (self.vram[address] as u16) << 8 | self.vram[address + 1] as u16;
        self.hscroll_a_fine = self.hscroll_a & 0xF;
        self.hscroll_b = (self.vram[address + 2] as u16) << 8 | self.vram[address + 3] as u16;
        self.hscroll_b_fine = self.hscroll_b & 0xF;
    }

    /// With one scroll for the whole plane, the pair of entries is taken
    /// once a line.
    fn latch_vscroll(&mut self) {
        self.vscroll_latch = [self.vsram[0], self.vsram[1]];
    }

    // ---- Dots out ----

    /// The slot's two dots go out, on a line the display is on for: the
    /// mixed line's indexes are looked up in the colors as they are now.
    /// Index 0 of any palette is the backdrop.
    fn output_active(&mut self, slot: u8, bg: u8) {
        let at = (slot - BG_START_SLOT) as usize * 2;
        for i in at..(at + 2).min(LINEBUF) {
            let pixel = self.comp[i];
            let index = if pixel & 0x3F != 0 { pixel } else { (pixel & 0xC0) | bg };
            let x = i.wrapping_sub(BORDER_LEFT);
            if x < 320 {
                self.line_rgb[x] = self.over(self.colors[index as usize], pixel);
            }
        }
    }

    /// The slot's dots on a blanked line: the backdrop, or what was mixed
    /// before the display went off in the middle of the line.
    fn output_inactive(&mut self, slot: u8, bg: u8, bg_color: [u8; 4]) {
        let at = (slot - BG_START_SLOT) as usize * 2;
        for i in at..(at + 2).min(LINEBUF) {
            let color = if self.done_composite != 0 {
                let pixel = self.comp[i];
                let index = if pixel & 0x3F != 0 { pixel } else { (pixel & 0xC0) | bg };
                if i + 1 == self.done_composite as usize {
                    self.done_composite = 0;
                    self.comp = [0; LINEBUF];
                }
                self.over(self.colors[index as usize], pixel)
            } else {
                self.over(bg_color, 0)
            };
            let x = i.wrapping_sub(BORDER_LEFT);
            if x < 320 {
                self.line_rgb[x] = color;
            }
        }
    }

    /// The color of a mixed dot, which the 32X's goes under if it's the
    /// backdrop.
    #[inline(always)]
    fn over(&self, color: [u8; 4], pixel: u8) -> [u8; 4] {
        if self.beside && pixel & 0x3F == 0 { [color[0], color[1], color[2], 0] } else { color }
    }

    /// What a dot with no plane and no sprite is mixed as.
    #[inline(always)]
    fn backdrop(&self) -> u8 {
        if self.beside { 0 } else { self.regs[REG_BG_COLOR] }
    }

    /// Give the picture a new size, black. The buffer was made big enough
    /// for any size, so this allocates nothing.
    fn size_picture(&mut self, width: usize, height: usize) {
        if self.fb.width as usize != width || self.fb.height as usize != height {
            self.fb.width = width as u32;
            self.fb.height = height as u32;
            self.fb.pixels.clear();
            self.fb.pixels.resize(width * height * 4, 0);
            for px in self.fb.pixels.as_chunks_mut::<4>().0 {
                px[3] = 255;
            }
        }
    }

    /// A line's last dot has gone out: copy the line into the picture. The
    /// frame takes its size from its first line; a line of the other width
    /// (the mode changed within the frame) is stretched or squeezed across,
    /// nearest dot. This module's own.
    fn finish_output_line(&mut self) {
        // In mode 5 the line counter has stepped already.
        let line = if self.mode_5() { self.vcounter.wrapping_sub(1) & 0x1FF } else { self.vcounter } as usize;
        let lines = self.inactive_start as usize;
        if line >= lines {
            return;
        }
        let line_width = if self.h40() { 320 } else { 256 };
        if line == 0 {
            let height = if self.double_res { lines * 2 } else { lines };
            self.size_picture(line_width, height);
        }
        let width = self.fb.width as usize;
        let row = if self.fb.height as usize > lines { line * 2 + self.even_field as usize } else { line };
        if row < self.fb.height as usize {
            let out = &mut self.fb.pixels[row * width * 4..(row + 1) * width * 4];
            if width == line_width {
                for (px, color) in out.as_chunks_mut::<4>().0.iter_mut().zip(&self.line_rgb) {
                    *px = *color;
                }
            } else {
                for (x, px) in out.as_chunks_mut::<4>().0.iter_mut().enumerate() {
                    *px = self.line_rgb[x * line_width / width];
                }
            }
        }
        if line == lines - 1 {
            self.frame_done = true;
            self.frame_signaled = true;
        }
    }

    // ---- Slots ----

    /// The line counter steps: its jump, the window's registers latched
    /// for the line, and the horizontal interrupt's count. Ported from
    /// BlastEm's `vdp_advance_line`.
    fn advance_line(&mut self) {
        let (jump_start, jump_end) = self.jump_params();
        self.vcounter += 1;
        if self.mode_5() {
            self.window_h_latch = self.regs[REG_WINDOW_H];
            self.window_v_latch = self.regs[REG_WINDOW_V];
        }
        if self.vcounter == jump_start {
            self.vcounter = jump_end;
        } else {
            self.vcounter &= 0x1FF;
        }
        if self.state == PREPARING {
            self.state = ACTIVE;
        }
        // Should a mode change have lost a frame's last line, the frame is
        // still told of, a line late.
        if self.vcounter == self.inactive_start + 1 {
            if !self.frame_signaled {
                self.frame_done = true;
            }
            self.frame_signaled = false;
        }
        if self.state != ACTIVE {
            self.hint_counter = self.regs[REG_HINT];
        } else if self.hint_counter != 0 {
            self.hint_counter -= 1;
        } else {
            self.hint_pending = true;
            self.hint_counter = self.regs[REG_HINT];
        }
    }

    /// The display's last line is over once its sprite slots are.
    fn check_switch_inactive(&mut self) {
        if self.state == ACTIVE && self.vcounter == self.inactive_start && (self.hslot >= if self.h40() { 167 } else { 135 } || self.hslot < 133) {
            self.state = INACTIVE;
            self.cur_slot = MAX_SPRITES_LINE as i8 - 1;
            self.sprite_x_offset = 0;
        }
    }

    /// Run one slot.
    fn step<S: DmaSource>(&mut self, src: &mut S) {
        self.check_switch_inactive();
        let len = self.slot_len();
        if !self.is_active() {
            self.slot_inactive(src);
        } else if !self.mode_5() {
            self.slot_mode4(src);
        } else if self.h40() {
            self.slot_h40(src);
        } else {
            self.slot_h32(src);
        }
        self.clock += len;
    }

    /// One of the eight slots of a column pair, the same in both widths:
    /// plane A's map, a free slot (or a refresh, every fourth pair), plane
    /// A's two tiles, plane B's map, a sprite's second half, plane B's two
    /// tiles and the mix. Returns false in a refresh slot, when a DMA
    /// can't read either.
    fn column_slot(&mut self, slot: u8) -> bool {
        let column = ((slot - 1) / 8) as u16 * 2 + 2;
        match (slot - 1) & 7 {
            0 => self.read_map_scroll(column, false),
            1 => {
                if column & 7 == 0 {
                    return false;
                }
                self.external_slot();
            }
            2 => self.render_map_a(self.col_1, 0),
            3 => self.render_map_a(self.col_2, 8),
            4 => self.read_map_scroll(column, true),
            5 => self.read_sprite_x(),
            6 => self.render_map_b(self.col_1, 0),
            _ => self.render_map_output(column),
        }
        true
    }

    /// The slots before the first column pair that fetch the pair left of
    /// the picture, the same numbers in both widths. The sprite scan goes
    /// on through them.
    fn left_column_slot(&mut self, slot: u8, max_sprites: usize) {
        match slot {
            249 => self.read_map_scroll(0, false),
            251 => {
                self.render_map_a(self.col_1, 0);
                self.scan_sprite_table();
            }
            252 => {
                self.render_map_a(self.col_2, 8);
                self.scan_sprite_table();
            }
            253 => self.read_map_scroll(0, true),
            255 => {
                self.render_map_b(self.col_1, 0);
                self.scan_sprite_table();
            }
            _ => {
                self.render_map_output(0);
                self.scan_sprite_table();
                // The scan fills its places from the far end: phase two
                // starts past the found ones and comes round to them.
                self.cur_slot = self.slot_counter as i8;
                self.sprite_x_offset = 0;
                self.sprite_draws = max_sprites as u8;
            }
        }
    }

    /// A slot of a 320-wide line with the display on. The table is
    /// BlastEm's `vdp_h40`.
    fn slot_h40<S: DmaSource>(&mut self, src: &mut S) {
        let slot = self.hslot;
        let bg = self.regs[REG_BG_COLOR] & 0x3F;
        // Whether a DMA from the 68000 may read a word in this slot.
        let mut dma = true;
        match slot {
            165 | 166 => {
                self.output_active(slot, bg);
                if slot == 165 && self.regs[REG_MODE_3] & BIT_VSCROLL == 0 {
                    self.latch_vscroll();
                }
                if self.state == PREPARING {
                    self.external_slot();
                } else {
                    self.render_sprite_cells();
                }
                dma = slot == 165 || self.vcounter != self.inactive_start;
            }
            167 => {
                self.output_active(slot, bg);
                self.sprite_index = 0x80;
                self.slot_counter = 0;
                self.render_sprite_cells();
                self.scan_sprite_table();
            }
            168..=182 | 229..=231 | 233..=243 | 245..=248 | 250 | 254 => {
                if slot <= BG_END_H40 {
                    self.output_active(slot, bg);
                    if slot == BG_END_H40 {
                        self.done_composite = 0;
                        self.finish_output_line();
                    }
                }
                self.render_sprite_cells();
                self.scan_sprite_table();
            }
            232 => self.external_slot(),
            244 => self.read_hscroll(),
            249 | 251..=253 | 255 | 0 => self.left_column_slot(slot, MAX_SPRITES_LINE),
            1..=160 => {
                if slot >= BG_START_SLOT {
                    self.output_active(slot, bg);
                }
                dma = self.column_slot(slot);
            }
            161 | 162 => {
                self.output_active(slot, bg);
                self.external_slot();
            }
            163 => {
                self.output_active(slot, bg);
                self.start_sprite_render(MAX_SPRITES_LINE);
                self.render_sprite_cells();
            }
            164 => {
                self.output_active(slot, bg);
                self.render_sprite_cells();
            }
            // 183 to 228 are not slots of this mode: the counter jumps
            // them. It can be left among them by a change of mode.
            _ => dma = false,
        }
        if dma && self.dma_run {
            self.run_dma_src(src, None);
        }
        self.hslot = if slot == 182 { 229 } else { slot.wrapping_add(1) };
        if slot == 164 {
            self.advance_line();
        }
    }

    /// A slot of a 256-wide line with the display on. The table is
    /// BlastEm's `vdp_h32`.
    fn slot_h32<S: DmaSource>(&mut self, src: &mut S) {
        let slot = self.hslot;
        let bg = self.regs[REG_BG_COLOR] & 0x3F;
        let mut dma = true;
        match slot {
            133 | 134 => {
                self.output_active(slot, bg);
                if self.state == PREPARING {
                    self.external_slot();
                } else {
                    self.render_sprite_cells();
                }
                dma = slot == 133 || self.vcounter != self.inactive_start;
            }
            135 => {
                self.output_active(slot, bg);
                self.sprite_index = 0x80;
                self.slot_counter = 0;
                self.render_sprite_cells();
                self.scan_sprite_table();
            }
            136..=144 | 146 | 147 | 233..=242 | 245..=248 | 250 | 254 => {
                if slot <= BG_END_H32 {
                    self.output_active(slot, bg);
                    if slot == BG_END_H32 {
                        self.done_composite = 0;
                        self.finish_output_line();
                    }
                }
                self.render_sprite_cells();
                self.scan_sprite_table();
            }
            145 => {
                self.output_active(slot, bg);
                self.external_slot();
            }
            243 => {
                if self.regs[REG_MODE_3] & BIT_VSCROLL == 0 {
                    self.latch_vscroll();
                }
                self.external_slot();
            }
            244 => self.read_hscroll(),
            249 | 251..=253 | 255 | 0 => self.left_column_slot(slot, MAX_SPRITES_LINE_H32),
            1..=128 => {
                if slot >= BG_START_SLOT {
                    self.output_active(slot, bg);
                }
                dma = self.column_slot(slot);
            }
            129 | 130 => {
                self.output_active(slot, bg);
                self.external_slot();
            }
            131 => {
                self.output_active(slot, bg);
                self.start_sprite_render(MAX_SPRITES_LINE_H32);
                self.render_sprite_cells();
            }
            132 => {
                self.output_active(slot, bg);
                self.render_sprite_cells();
            }
            // 148 to 232 are jumped.
            _ => dma = false,
        }
        if dma && self.dma_run {
            self.run_dma_src(src, None);
        }
        self.hslot = if slot == 147 { 233 } else { slot.wrapping_add(1) };
        if slot == 132 {
            self.advance_line();
        }
    }

    /// A slot of a line of the Master System's mode with the display on.
    /// The free slots, the counters and the line's end are where BlastEm's
    /// `vdp_h32_mode4` has them, so the ports keep their timing.
    ///
    /// Mode 4: step 9. The planes and sprites of this mode are not fetched
    /// or drawn: the line is the backdrop.
    fn slot_mode4<S: DmaSource>(&mut self, src: &mut S) {
        let slot = self.hslot;
        if (BG_START_SLOT..=BG_END_H32).contains(&slot) {
            let bg_color = self.colors[0x10 | (self.regs[REG_BG_COLOR] as usize & 0xF)];
            let at = (slot - BG_START_SLOT) as usize * 2;
            for x in (at..at + 2).filter_map(|i| i.checked_sub(BORDER_LEFT)).filter(|&x| x < 320) {
                self.line_rgb[x] = bg_color;
            }
        }
        let column_free = (5..133).contains(&slot) && (slot - 5) % 16 == 1;
        if matches!(slot, 133..=136 | 234..=238 | 251 | 252) || column_free {
            self.external_slot();
        }
        let exists = !(148..233).contains(&slot);
        if exists && self.dma_run {
            self.run_dma_src(src, None);
        }
        if slot == BG_END_H32 {
            self.finish_output_line();
        }
        self.hslot = if slot == 147 { 233 } else { slot.wrapping_add(1) };
        if self.hslot == LINE_CHANGE_MODE4 {
            self.advance_line();
        }
    }

    /// A slot of a line that shows nothing: vertical blanking, or the
    /// display turned off. Every slot but the refreshes is free for the
    /// processor. Ported from BlastEm's `vdp_inactive`.
    fn slot_inactive<S: DmaSource>(&mut self, src: &mut S) {
        let slot = self.hslot;
        let h40 = self.h40();
        let mode_5 = self.mode_5();
        let per_column = self.regs[REG_MODE_3] & BIT_VSCROLL != 0;
        // The slots that keep the sprite and scroll state turning over as
        // on a shown line, and the line's ends.
        let (buf_clear, index_reset, latch, bg_end, max_draws, line_change, jump) = match (mode_5, h40) {
            (true, true) => (163, 167, 165, BG_END_H40, MAX_SPRITES_LINE, LINE_CHANGE_H40, (182, 229)),
            (true, false) => (128, 132, 243, BG_END_H32, MAX_SPRITES_LINE_H32, LINE_CHANGE_H32, (147, 233)),
            (false, _) => (136, 253, 220, BG_END_H32, 8, LINE_CHANGE_MODE4, (147, 233)),
        };
        let latch = if mode_5 && per_column { 220 } else { latch };
        let (vint_line, vint_slot) = if mode_5 { (self.inactive_start, VINT_SLOT) } else { (self.inactive_start + 1, VINT_SLOT_MODE4) };
        if slot == buf_clear {
            if mode_5 {
                self.cur_slot = max_draws as i8 - 1;
            }
            self.linebuf = [0; 320];
        } else if slot == index_reset {
            if mode_5 {
                self.sprite_index = 0x80;
                self.slot_counter = 0;
            }
        } else if slot == latch {
            self.latch_vscroll();
        } else if self.vcounter == vint_line && slot == vint_slot {
            self.vint_pending = true;
            self.z80_int_end = self.clock + Z80_INT_MCLKS;
        } else if self.vcounter == self.inactive_start && slot == 1 && self.regs[REG_MODE_4] & BIT_INTERLACE != 0 {
            self.even_field = !self.even_field;
        }

        if (BG_START_SLOT..=bg_end).contains(&slot) {
            let (bg, bg_color) = if mode_5 {
                let bg = self.regs[REG_BG_COLOR] & 0x3F;
                (bg, self.colors[bg as usize])
            } else if self.regs[REG_MODE_1] & BIT_MODE_4 != 0 {
                let bg = 0x10 | (self.regs[REG_BG_COLOR] & 0xF);
                (bg, self.colors[bg as usize])
            } else {
                (0, [0, 0, 0, 255])
            };
            self.output_inactive(slot, bg, bg_color);
            if slot == bg_end {
                self.finish_output_line();
            }
        }

        if !self.is_refresh(slot) {
            self.external_slot();
            if self.dma_run {
                self.run_dma_src(src, Some(slot));
            }
        }

        self.hslot = if slot == jump.0 { jump.1 } else { slot.wrapping_add(1) };
        if self.hslot == line_change {
            self.advance_line();
            // The line before the first: the chip starts fetching, if it
            // is in a mode at all.
            if self.vcounter == 0x1FF && (mode_5 || self.regs[REG_MODE_1] & BIT_MODE_4 != 0) {
                self.state = PREPARING;
                if self.done_composite == 0 {
                    self.comp = [0; LINEBUF];
                }
            }
        }
    }

    // ---- Runs of slots at once ----
    //
    // Everything below does what `step` would do over the same slots, only
    // faster, and leaves every field as `step` would. It is used while
    // nothing can come in between: the queue empty, no DMA, no read waiting
    // for its fetch. BlastEm has the same idea in its whole-line function
    // (`vdp_h40_line`); the shape here is this module's own.

    /// Whether the slots free for the processor have nothing to do, and no
    /// DMA is running: nothing but a port access can change that.
    fn quiet(&self) -> bool {
        self.fifo_read < 0
            && !self.dma_run
            && (self.cd & 1 != 0 || self.read_fetched || self.cmd_pending || !matches!(self.cd & 0xF, VRAM_READ | VSRAM_READ | CRAM_READ | VRAM_READ8))
    }

    /// Run the slots that end by `target`, as far as the slot where the
    /// line counter steps. False when it ran none: the caller steps one.
    /// The chip must be `quiet`.
    fn fast_span<S: DmaSource>(&mut self, target: u64, src: &mut S) -> bool {
        // The last line's change to blanking is left to the slow path.
        if !self.mode_5() || (self.state == ACTIVE && self.vcounter == self.inactive_start) {
            return false;
        }
        let (offsets, slot_at, jump, line_change) =
            if self.h40() { (&H40_OFFSETS, &H40_SLOT_AT, 182..229, LINE_CHANGE_H40) } else { (&H32_OFFSETS, &H32_SLOT_AT, 147..233, LINE_CHANGE_H32) };
        let slot = self.hslot;
        if slot > jump.start && slot < jump.end {
            return false;
        }
        let here = offsets[slot as usize] as u64;
        let until = |slot: u8| (offsets[slot as usize] as u64 + MCLKS_LINE - here) % MCLKS_LINE;
        let to_change = match until(line_change) {
            0 => MCLKS_LINE,
            clocks => clocks,
        };
        let budget = target.saturating_sub(self.clock);
        let (end, span) = if budget >= to_change {
            (line_change, to_change)
        } else {
            let end = slot_at[((here + budget) % MCLKS_LINE) as usize];
            (end, until(end))
        };
        if span == 0 {
            return false;
        }
        if self.is_active() { self.active_span(span, src) } else { self.inactive_span(slot, end, span, until(0)) }
    }

    /// `span` clocks of slots of a line with the display on: a column
    /// pair's eight slots together where all eight are in the span, the
    /// same for the eight that fetch the pair left of the picture and for
    /// the runs of sprite slots, and the rest one by one.
    fn active_span<S: DmaSource>(&mut self, span: u64, src: &mut S) -> bool {
        let h40 = self.h40();
        let (last_column_slot, column_len, bg_end, max_sprites) =
            if h40 { (160, 8 * 16, BG_END_H40, MAX_SPRITES_LINE) } else { (128, 8 * 20, BG_END_H32, MAX_SPRITES_LINE_H32) };
        let bg = self.regs[REG_BG_COLOR] & 0x3F;
        // In mode 5, which this is, a slot's length is the same shown or not.
        let slot_len = |slot: u8| if !h40 {
            20
        } else if (230..247).contains(&slot) {
            H40_HSYNC[slot as usize - 230] as u64
        } else {
            16
        };
        let sprite_slot =
            |slot: u8| if h40 { matches!(slot, 168..=182 | 229..=231 | 233..=243 | 245..=248) } else { matches!(slot, 136..=144 | 146 | 147 | 233..=242 | 245..=248) };
        let mut left = span;
        while left > 0 {
            let slot = self.hslot;
            if (1..=last_column_slot).contains(&slot) && (slot - 1) & 7 == 0 && left >= column_len && self.state == ACTIVE {
                self.column_slots(slot);
                self.hslot = slot + 8;
                self.clock += column_len;
                left -= column_len;
            } else if slot == 249 && left >= column_len {
                // The pair left of the picture, with the two sprite slots
                // among its eight: as `left_column_slot` and they do.
                self.read_map_scroll(0, false);
                self.render_sprite_cells();
                self.scan_sprite_table();
                self.left_column_slot(251, max_sprites);
                self.left_column_slot(252, max_sprites);
                self.read_map_scroll(0, true);
                self.render_sprite_cells();
                self.scan_sprite_table();
                self.left_column_slot(255, max_sprites);
                self.left_column_slot(0, max_sprites);
                self.hslot = 1;
                self.clock += column_len;
                left -= column_len;
            } else if sprite_slot(slot) {
                // Slots that draw a sprite's cell and look at two sprites
                // more: as many as follow each other in the span. The
                // first of them in a line still put dots out.
                let mut slot = slot;
                loop {
                    if slot <= bg_end {
                        self.output_active(slot, bg);
                        if slot == bg_end {
                            self.done_composite = 0;
                            self.finish_output_line();
                        }
                    }
                    self.render_sprite_cells();
                    self.scan_sprite_table();
                    let len = slot_len(slot);
                    self.clock += len;
                    left -= len;
                    slot = match slot {
                        182 if h40 => 229,
                        147 if !h40 => 233,
                        slot => slot + 1,
                    };
                    if !sprite_slot(slot) || left < slot_len(slot) {
                        break;
                    }
                }
                self.hslot = slot;
            } else {
                let len = slot_len(slot);
                if h40 {
                    self.slot_h40(src);
                } else {
                    self.slot_h32(src);
                }
                self.clock += len;
                left -= len;
            }
        }
        true
    }

    /// The eight slots of a column pair, from `slot`, on a shown line: what
    /// `output_active` and `column_slot` do over them.
    fn column_slots(&mut self, slot: u8) {
        // The dots that go out during the eight slots were mixed a pair ago.
        let bg = self.regs[REG_BG_COLOR] & 0x3F;
        let first = ((slot.max(BG_START_SLOT) - BG_START_SLOT) as usize * 2).max(BORDER_LEFT);
        let past = (slot + 8 - BG_START_SLOT) as usize * 2;
        if first < past {
            let out = &mut self.line_rgb[first - BORDER_LEFT..past - BORDER_LEFT];
            for (out, &pixel) in out.iter_mut().zip(&self.comp[first..past]) {
                let index = if pixel & 0x3F != 0 { pixel } else { (pixel & 0xC0) | bg };
                *out = self.colors[index as usize];
            }
            if self.beside {
                for (out, &pixel) in out.iter_mut().zip(&self.comp[first..past]) {
                    if pixel & 0x3F == 0 {
                        out[3] = 0;
                    }
                }
            }
        }
        let column = ((slot - 1) / 8) as u16 * 2 + 2;
        self.read_map_scroll(column, false);
        self.fetch_tile(self.col_1, 0, false);
        self.fetch_tile(self.col_2, 8, false);
        self.read_map_scroll(column, true);
        self.read_sprite_x();
        self.fetch_tile(self.col_1, 0, true);
        self.fetch_tile(self.col_2, 8, true);
        self.mix_column(column as usize - 2);
        self.buf_a_off = (self.buf_a_off + SCROLL_DRAW) & SCROLL_MASK as u8;
        self.buf_b_off = (self.buf_b_off + SCROLL_DRAW) & SCROLL_MASK as u8;
    }

    /// `render_map` and the copy into the plane's buffer in one: the four
    /// bytes of the tile's row are spread into eight dots in a 64-bit word.
    #[inline(always)]
    fn fetch_tile(&mut self, col: u16, offset: u8, plane_b: bool) {
        let (address, vflip_base) = if self.double_res { ((col as usize & 0x3FF) << 6, 60) } else { ((col as usize & 0x7FF) << 5, 28) };
        let row = 4 * self.v_offset as usize;
        let address = if col & MAP_V_FLIP != 0 { address + (vflip_base + 64 - row) % 64 } else { address + row };
        let at = ((if plane_b { self.buf_b_off } else { self.buf_a_off }) as usize + offset as usize) & SCROLL_MASK;
        let row = match self.vram.get(address..address + 4) {
            Some(row) if at <= SCROLL_BUFFER - 8 => u32::from_be_bytes([row[0], row[1], row[2], row[3]]) as u64,
            _ => {
                // The row wraps round the memory's end, or the buffer's.
                if plane_b {
                    self.render_map_b(col, offset);
                } else {
                    self.render_map_a(col, offset);
                }
                return;
            }
        };
        let row = (row | row << 16) & 0x0000_FFFF_0000_FFFF;
        let row = (row | row << 8) & 0x00FF_00FF_00FF_00FF;
        let row = (row | row << 4) & 0x0F0F_0F0F_0F0F_0F0F;
        let dots = row | (((col >> 9) & 0x70) as u64 * 0x0101_0101_0101_0101);
        let dots = if col & MAP_H_FLIP != 0 { dots.to_le_bytes() } else { dots.to_be_bytes() };
        let buf = if plane_b { &mut self.tmp_buf_b } else { &mut self.tmp_buf_a };
        buf[at..at + 8].copy_from_slice(&dots);
    }

    /// The mixing of `render_map_output` for the column pair that starts
    /// `col` cells into a shown line.
    #[inline(always)]
    fn mix_column(&mut self, col: usize) {
        // The sixteen dots of each plane, as `render_map_output` finds them.
        let (a_base, a_off, a_mask) = if self.window {
            (0, self.buf_a_off as usize, SCROLL_MASK)
        } else if self.window_edge {
            (self.buf_a_off as usize, 0usize.wrapping_sub(self.hscroll_a_fine as usize), 15)
        } else {
            (0, (self.buf_a_off as usize).wrapping_sub(self.hscroll_a_fine as usize), SCROLL_MASK)
        };
        let b_off = (self.buf_b_off as usize).wrapping_sub(self.hscroll_b_fine as usize);
        // Sixteen bytes of a buffer from `start`, going round its end.
        let sixteen = |buf: &[u8; SCROLL_BUFFER], start: usize| -> [u8; 16] {
            let mut twice = [0u8; SCROLL_BUFFER * 2];
            twice[..SCROLL_BUFFER].copy_from_slice(buf);
            twice[SCROLL_BUFFER..].copy_from_slice(buf);
            let start = start & SCROLL_MASK;
            twice[start..start + 16].try_into().unwrap()
        };
        let plane_a = if a_mask == SCROLL_MASK {
            sixteen(&self.tmp_buf_a, a_off)
        } else {
            std::array::from_fn(|i| self.tmp_buf_a[(a_base + (a_off.wrapping_add(i) & a_mask)) & SCROLL_MASK])
        };
        let plane_b = sixteen(&self.tmp_buf_b, b_off);
        let sprites: &[u8; 16] = self.linebuf[col * 8..col * 8 + 16].try_into().unwrap();
        let bg = self.backdrop();
        let highlight = self.regs[REG_MODE_4] & BIT_HIGHLIGHT != 0;
        let at = BORDER_LEFT + col * 8;
        // All sixteen are mixed, also when the first eight are not shown:
        // a loop of a fixed length is one the compiler can do in one go.
        let mut out = [0u8; 16];
        if !highlight {
            for i in 0..16 {
                let (plane_a, plane_b, sprite) = (plane_a[i], plane_b[i], sprites[i]);
                let mut pixel = if plane_b & 0xF != 0 { plane_b } else { bg };
                if plane_a & 0xF != 0 && (plane_a & BUF_PRIORITY) >= (pixel & BUF_PRIORITY) {
                    pixel = plane_a;
                }
                if sprite & 0xF != 0 && (sprite & BUF_PRIORITY) >= (pixel & BUF_PRIORITY) {
                    pixel = sprite;
                }
                out[i] = pixel & 0x3F;
            }
        } else {
            for i in 0..16 {
                let (plane_a, plane_b, sprite) = (plane_a[i], plane_b[i], sprites[i]);
                let mut pixel = if plane_b & 0xF != 0 { plane_b } else { bg };
                if plane_a & 0xF != 0 && (plane_a & BUF_PRIORITY) >= (pixel & BUF_PRIORITY) {
                    pixel = plane_a;
                }
                let mut intensity = (plane_b | plane_a) & BUF_PRIORITY;
                if sprite & 0xF != 0 && (sprite & BUF_PRIORITY) >= (pixel & BUF_PRIORITY) {
                    match sprite & 0x3F {
                        0x3E => intensity += BUF_PRIORITY,
                        0x3F => intensity = 0,
                        _ => {
                            pixel = sprite;
                            if pixel & 0xF == 0xE {
                                intensity = BUF_PRIORITY;
                            } else {
                                intensity |= pixel & BUF_PRIORITY;
                            }
                        }
                    }
                }
                out[i] = (pixel & 0x3F) + if intensity == BUF_PRIORITY << 1 { HIGHLIGHT } else if intensity != 0 { 0 } else { SHADOW };
            }
        }
        if col == 0 && self.regs[REG_MODE_1] & BIT_COL0_MASK != 0 {
            // The left eight dots blanked to the backdrop.
            out[..8].fill(if highlight { SHADOW } else { 0 });
        }
        self.comp[at..at + 16].copy_from_slice(&out);
        self.done_composite = at as u16 + 16;
    }

    /// The slots from `start` up to `end`, `span` clocks of them, of a line
    /// that shows nothing. `to_slot_0` is the clocks from `start` to slot 0.
    /// False, with nothing done, when the line still has mixed dots to put
    /// out from before the display went off. What it does is what
    /// `slot_inactive` does, slot by slot.
    fn inactive_span(&mut self, start: u8, end: u8, span: u64, to_slot_0: u64) -> bool {
        if self.done_composite != 0 {
            return false;
        }
        let (slots, jump_from, jumped, line_change, bg_end, buf_clear, index_reset, latch, max_draws) = if self.h40() {
            (210, 182, 46, LINE_CHANGE_H40, BG_END_H40, 163, 167, 165, MAX_SPRITES_LINE)
        } else {
            (171, 147, 85, LINE_CHANGE_H32, BG_END_H32, 128, 132, 243, MAX_SPRITES_LINE_H32)
        };
        // A slot's place in the line, counted from the line counter's step,
        // which no span crosses.
        let place = |slot: u8| {
            let along = if slot <= jump_from { slot as u16 } else { slot as u16 - jumped };
            (along + slots - line_change as u16) % slots
        };
        let from = place(start);
        let to = if end == line_change { slots } else { place(end) };
        let has = |slot: u8| (from..to).contains(&place(slot));
        let at_vint_line = self.vcounter == self.inactive_start;

        // The end of the line before: its last dots, and the line is whole.
        let bg_color = self.colors[(self.regs[REG_BG_COLOR] & 0x3F) as usize];
        let past = to.min((bg_end - line_change) as u16 + 1);
        if from < past {
            self.backdrop_dots(line_change + from as u8, line_change + past as u8, bg_color);
        }
        if has(bg_end) {
            self.finish_output_line();
        }
        if has(latch) && self.regs[REG_MODE_3] & BIT_VSCROLL == 0 {
            self.latch_vscroll();
        }
        if has(index_reset) {
            self.sprite_index = 0x80;
            self.slot_counter = 0;
        }
        if has(VINT_SLOT) && at_vint_line {
            self.vint_pending = true;
            self.z80_int_end = self.clock + to_slot_0 + Z80_INT_MCLKS;
        }
        if has(1) && at_vint_line && self.regs[REG_MODE_4] & BIT_INTERLACE != 0 {
            self.even_field = !self.even_field;
        }
        // This line's dots, up to the line counter's step.
        let before_dots = slots - line_change as u16 + BG_START_SLOT as u16;
        let first = from.max(before_dots);
        if first < to {
            let slot = |place: u16| (place - before_dots) as u8 + BG_START_SLOT;
            self.backdrop_dots(slot(first), slot(to), bg_color);
        }
        if has(buf_clear) {
            self.cur_slot = max_draws as i8 - 1;
            self.linebuf = [0; 320];
        }
        self.hslot = end;
        self.clock += span;
        if end == line_change {
            self.advance_line();
            if self.vcounter == 0x1FF {
                self.state = PREPARING;
                self.comp = [0; LINEBUF];
            }
        }
        true
    }

    /// The backdrop goes out as the dots of the slots `first` up to `past`
    /// of a line that shows nothing.
    fn backdrop_dots(&mut self, first: u8, past: u8, color: [u8; 4]) {
        let x = |slot: u8| ((slot - BG_START_SLOT) as usize * 2).min(LINEBUF).saturating_sub(BORDER_LEFT).min(320);
        let color = self.over(color, 0);
        self.line_rgb[x(first)..x(past)].fill(color);
    }

    // ---- Save states ----

    /// Everything but the picture: a state loaded in the middle of a frame
    /// draws that frame from the line it was saved on. Slots that `run_to`
    /// left waiting are not run first, as this can't change the chip: a
    /// caller that doesn't call `take_frame` after each `run_to`, as the bus
    /// does, should call it before saving.
    pub fn save_state(&self, w: &mut StateWriter) {
        w.section(*b"MVDP", 1);
        w.bool(self.pal);
        for v in [self.clock, self.cpu_clock, self.hold_until, self.read_latency, self.z80_int_end] {
            w.u64(v);
        }
        w.bytes(&self.vram);
        for &v in self.cram.iter().chain(&self.vsram) {
            w.u16(v);
        }
        w.bytes(&self.sat_cache);
        w.bytes(&self.regs);
        for e in &self.fifo {
            w.u64(e.clock);
            w.u32(e.address);
            w.u16(e.value);
            w.u8(e.cd);
            w.u8(e.partial);
        }
        w.u32(self.address);
        w.u32(self.address_latch);
        for v in [
            self.cmd_pending,
            self.read_fetched,
            self.read_pending,
            self.dma_run,
            self.double_res,
            self.even_field,
            self.vint_pending,
            self.hint_pending,
            self.ext_pending,
            self.sprite_overflow,
            self.sprite_collide,
            self.can_mask,
            self.masked,
            self.window,
            self.window_edge,
            self.frame_done,
            self.frame_signaled,
        ] {
            w.bool(v);
        }
        for v in [
            self.fifo_write,
            self.fifo_read as u8,
            self.cd,
            self.hslot,
            self.state,
            self.hint_counter,
            self.max_sprites_line,
            self.sprite_index,
            self.sprite_draws,
            self.slot_counter,
            self.cur_slot as u8,
            self.sprite_x_offset,
            self.window_h_latch,
            self.window_v_latch,
            self.v_offset,
            self.buf_a_off,
            self.buf_b_off,
        ] {
            w.u8(v);
        }
        for v in [
            self.prefetch,
            self.vcounter,
            self.hv_latch,
            self.inactive_start,
            self.hscroll_a,
            self.hscroll_b,
            self.vscroll_latch[0],
            self.vscroll_latch[1],
            self.col_1,
            self.col_2,
            self.done_composite,
            self.fb.width as u16,
            self.fb.height as u16,
        ] {
            w.u16(v);
        }
        for s in &self.sprite_info {
            w.u8(s.size);
            w.u8(s.index);
        }
        for d in &self.sprite_draw {
            w.u16(d.address);
            w.u16(d.x_pos as u16);
            w.u8(d.pal_priority);
            w.bool(d.h_flip);
            w.u8(d.width);
            w.u8(d.height);
        }
        w.bytes(&self.linebuf);
        w.bytes(&self.tmp_buf_a);
        w.bytes(&self.tmp_buf_b);
        w.bytes(&self.comp);
        for color in &self.line_rgb {
            w.bytes(color);
        }
    }

    pub fn load_state(&mut self, r: &mut StateReader) -> Result<(), StateError> {
        let version = r.section(*b"MVDP")?;
        if version != 1 {
            return Err(StateError::UnsupportedVersion { section: *b"MVDP", version });
        }
        self.pal = r.bool()?;
        self.clock = r.u64()?;
        self.cpu_clock = r.u64()?;
        self.hold_until = r.u64()?;
        self.read_latency = r.u64()?;
        self.z80_int_end = r.u64()?;
        r.bytes_into(&mut self.vram)?;
        for v in self.cram.iter_mut().chain(&mut self.vsram) {
            *v = r.u16()?;
        }
        r.bytes_into(&mut self.sat_cache)?;
        r.bytes_into(&mut self.regs)?;
        for e in &mut self.fifo {
            *e = FifoEntry { clock: r.u64()?, address: r.u32()?, value: r.u16()?, cd: r.u8()?, partial: r.u8()? };
        }
        self.address = r.u32()? & 0x1FFFF;
        self.address_latch = r.u32()? & 0x1C000;
        for v in [
            &mut self.cmd_pending,
            &mut self.read_fetched,
            &mut self.read_pending,
            &mut self.dma_run,
            &mut self.double_res,
            &mut self.even_field,
            &mut self.vint_pending,
            &mut self.hint_pending,
            &mut self.ext_pending,
            &mut self.sprite_overflow,
            &mut self.sprite_collide,
            &mut self.can_mask,
            &mut self.masked,
            &mut self.window,
            &mut self.window_edge,
            &mut self.frame_done,
            &mut self.frame_signaled,
        ] {
            *v = r.bool()?;
        }
        // What indexes an array is brought into range, so a damaged state
        // can't take the chip outside its buffers.
        self.fifo_write = r.u8()? & 3;
        let fifo_read = r.u8()? as i8;
        self.fifo_read = if fifo_read < 0 { -1 } else { fifo_read & 3 };
        self.cd = r.u8()?;
        self.hslot = r.u8()?;
        self.state = r.u8()?.min(ACTIVE);
        self.hint_counter = r.u8()?;
        self.max_sprites_line = r.u8()?.min(MAX_SPRITES_LINE as u8);
        self.sprite_index = r.u8()?;
        self.sprite_draws = r.u8()?.min(MAX_SPRITES_LINE as u8);
        self.slot_counter = r.u8()?.min(MAX_SPRITES_LINE as u8);
        self.cur_slot = (r.u8()? as i8).clamp(-1, 100);
        self.sprite_x_offset = r.u8()?;
        self.window_h_latch = r.u8()?;
        self.window_v_latch = r.u8()?;
        self.v_offset = r.u8()? & 0xF;
        self.buf_a_off = r.u8()? & SCROLL_MASK as u8;
        self.buf_b_off = r.u8()? & SCROLL_MASK as u8;
        self.prefetch = r.u16()?;
        self.vcounter = r.u16()? & 0x1FF;
        self.hv_latch = r.u16()?;
        self.inactive_start = r.u16()?.clamp(192, 240);
        self.hscroll_a = r.u16()?;
        self.hscroll_b = r.u16()?;
        self.hscroll_a_fine = self.hscroll_a & 0xF;
        self.hscroll_b_fine = self.hscroll_b & 0xF;
        self.vscroll_latch = [r.u16()?, r.u16()?];
        self.col_1 = r.u16()?;
        self.col_2 = r.u16()?;
        self.done_composite = r.u16()?.min(LINEBUF as u16);
        let width = if r.u16()? == 320 { 320 } else { 256 };
        let height = r.u16()?.clamp(192, 480) as usize;
        for s in &mut self.sprite_info {
            *s = SpriteInfo { size: r.u8()?, index: r.u8()? };
        }
        for d in &mut self.sprite_draw {
            *d = SpriteDraw { address: r.u16()?, x_pos: r.u16()? as i16, pal_priority: r.u8()?, h_flip: r.bool()?, width: r.u8()?, height: r.u8()? };
        }
        r.bytes_into(&mut self.linebuf)?;
        r.bytes_into(&mut self.tmp_buf_a)?;
        r.bytes_into(&mut self.tmp_buf_b)?;
        r.bytes_into(&mut self.comp)?;
        for color in &mut self.line_rgb {
            r.bytes_into(color)?;
        }
        for index in 0..64 {
            self.update_color(index);
        }
        self.size_picture(width, height);
        self.wake = 0;
        self.waiting = false;
        Ok(())
    }
}

/// Where mode 4's 16 KB of VRAM addresses fall in the chip's memory: two
/// address lines change places.
fn mode4_address(address: u32) -> u32 {
    let address = address & 0x3FFF;
    (address & 0x3DFD) | (address << 8 & 0x200) | (address >> 8 & 2)
}

/// The master clock, counted from slot 0, at which each slot of a line
/// starts. The slots the counter jumps over are given the clocks that lead
/// up to the slot it jumps to.
const fn slot_offsets(h40: bool) -> [u16; 256] {
    let (jump_from, jump_to, len) = if h40 { (182, 229, 16) } else { (147, 233, 20) };
    let mut offsets = [0u16; 256];
    let mut clock = 0;
    let mut slot = 0;
    loop {
        offsets[slot] = clock;
        clock += if h40 && slot >= 230 && slot < 247 { H40_HSYNC[slot - 230] as u16 } else { len };
        if slot == 255 {
            break;
        }
        slot = if slot == jump_from { jump_to } else { slot + 1 };
    }
    let mut slot = jump_to - 1;
    while slot > jump_from {
        offsets[slot] = (offsets[slot + 1] + MCLKS_LINE as u16 - len) % MCLKS_LINE as u16;
        slot -= 1;
    }
    offsets
}

const H40_OFFSETS: [u16; 256] = slot_offsets(true);
const H32_OFFSETS: [u16; 256] = slot_offsets(false);

/// The slot that each master clock of a line, counted from slot 0, falls in.
const fn slots_at(h40: bool) -> [u8; MCLKS_LINE as usize] {
    let (jump_from, jump_to) = if h40 { (182, 229) } else { (147, 233) };
    let offsets = slot_offsets(h40);
    let mut slots = [0u8; MCLKS_LINE as usize];
    let mut slot = 0;
    loop {
        let next = if slot == jump_from { jump_to } else { slot + 1 };
        let end = if slot == 255 { MCLKS_LINE as usize } else { offsets[next] as usize };
        let mut clock = offsets[slot] as usize;
        while clock < end {
            slots[clock] = slot as u8;
            clock += 1;
        }
        if slot == 255 {
            break;
        }
        slot = next;
    }
    slots
}

const H40_SLOT_AT: [u8; MCLKS_LINE as usize] = slots_at(true);
const H32_SLOT_AT: [u8; MCLKS_LINE as usize] = slots_at(false);

#[cfg(test)]
mod tests {
    use super::*;

    /// A 68000 bus where every word is its own address, halved.
    struct Bus;

    impl DmaSource for Bus {
        fn dma_read(&mut self, addr: u32) -> u16 {
            (addr >> 1) as u16
        }
    }

    const FIRST_LINE_CHANGE_H40: u64 = 165 * 16;
    const FIRST_LINE_CHANGE_H32: u64 = 133 * 20;

    fn reg(v: &mut Vdp, reg: u8, value: u8) {
        v.write_control(0x8000 | (reg as u16) << 8 | value as u16);
    }

    /// A chip in mode 5 at clock 0, DMA and the vertical interrupt enabled,
    /// the address stepping by 2.
    fn chip(h40: bool, display: bool, pal: bool) -> Vdp {
        let mut v = Vdp::new(pal);
        reg(&mut v, 1, if display { 0x74 } else { 0x34 });
        reg(&mut v, 12, if h40 { 0x81 } else { 0x00 });
        reg(&mut v, 15, 2);
        v
    }

    /// The two words of a command.
    fn command(v: &mut Vdp, cd: u8, addr: u16) {
        v.write_control(((cd as u16 & 3) << 14) | (addr & 0x3FFF));
        v.write_control(((cd as u16 & 0x3C) << 2) | (addr >> 14));
    }

    /// Run to a clock, and the waiting slots too: the tests look inside.
    fn run(v: &mut Vdp, clock: u64) {
        v.run_to(clock, &mut Bus);
        if v.waiting {
            v.catch_up(&mut Bus);
        }
        v.wake = 0;
    }

    fn dma_len(v: &Vdp) -> u16 {
        (v.regs[REG_DMALEN_H] as u16) << 8 | v.regs[REG_DMALEN_L] as u16
    }

    #[test]
    fn a_command_is_two_words_and_a_data_write_or_a_status_read_drops_the_first() {
        let mut v = chip(true, false, false);
        command(&mut v, 0x01, 0xC123);
        assert_eq!((v.cd, v.address, v.cmd_pending), (0x01, 0xC123, false));

        v.write_control(0x4000);
        assert!(v.cmd_pending);
        v.read_control();
        assert!(!v.cmd_pending);
        // So this is a first word again, and a register write at that.
        v.write_control(0x8F04);
        assert_eq!(v.regs[15], 4);

        v.write_control(0x4000);
        v.write_data(0);
        assert!(!v.cmd_pending);
        v.write_control(0x4000);
        v.read_data();
        assert!(!v.cmd_pending);
    }

    #[test]
    fn a_register_write_sets_the_register_and_mode_4_has_only_the_first_eleven() {
        let mut v = Vdp::new(false);
        reg(&mut v, 10, 0x12);
        reg(&mut v, 12, 0x81);
        assert_eq!((v.regs[10], v.regs[12]), (0x12, 0));
        reg(&mut v, 1, 0x04);
        reg(&mut v, 12, 0x81);
        reg(&mut v, 7, 0xFF);
        assert_eq!((v.regs[12], v.regs[7]), (0x81, 0x3F));
    }

    #[test]
    fn a_vram_word_waits_three_slots_and_goes_in_as_two_bytes_then_reads_back() {
        let mut v = chip(true, false, false);
        run(&mut v, 480);
        assert_eq!(v.hslot, 30);
        command(&mut v, 0x01, 0x1000);
        v.write_data(0xABCD);
        assert_eq!(v.settle(480, &mut Bus), 480);
        assert_eq!(v.read_control() & 0x300, 0);
        run(&mut v, 543);
        assert_eq!((v.vram[0x1000], v.vram[0x1001]), (0, 0));
        run(&mut v, 544);
        assert_eq!((v.vram[0x1000], v.vram[0x1001]), (0, 0xCD));
        run(&mut v, 560);
        assert_eq!((v.vram[0x1000], v.vram[0x1001]), (0xAB, 0xCD));
        assert_eq!(v.read_control() & 0x300, 0x200);

        // The read: three slots, then a slot for each byte, and the 68000
        // waits through them.
        command(&mut v, 0x00, 0x1000);
        assert_eq!(v.read_data(), 0xABCD);
        assert_eq!(v.clock(), 640);
        assert_eq!(v.settle(560, &mut Bus), 644);
        assert_eq!(v.address, 0x1002);
    }

    #[test]
    fn color_and_scroll_words_take_one_slot_and_read_back_with_only_their_bits() {
        let mut v = chip(true, false, false);
        run(&mut v, 480);
        command(&mut v, 0x03, 0x0004);
        v.write_data(0xFFFF);
        run(&mut v, 543);
        assert_eq!(v.cram[2], 0);
        run(&mut v, 544);
        assert_eq!(v.cram[2], 0xFFFF);
        assert_eq!(v.colors[2], [255, 255, 255, 255]);
        command(&mut v, 0x08, 0x0004);
        assert_eq!(v.read_data() & 0x0FFF, 0x0EEE);

        command(&mut v, 0x05, 0x0006);
        v.write_data(0x07FF);
        // An entry past the 40th is no entry.
        command(&mut v, 0x05, 80);
        v.write_data(0x0123);
        let at = v.clock() + 16 * 8;
        run(&mut v, at);
        assert_eq!(v.vsram[3], 0x07FF);
        command(&mut v, 0x04, 0x0006);
        assert_eq!(v.read_data() & 0x07FF, 0x07FF);
        v.vsram[0] = 0x0155;
        command(&mut v, 0x04, 80);
        assert_eq!(v.read_data() & 0x07FF, 0x0155);
    }

    #[test]
    fn the_queue_holds_four_and_the_fifth_write_waits_for_a_free_slot() {
        let mut v = chip(true, true, false);
        command(&mut v, 0x01, 0);
        assert_eq!(v.read_control() & 0x300, 0x200);
        for word in 1..=4 {
            v.write_data(word);
            assert_eq!(v.settle(0, &mut Bus), 0);
        }
        assert_eq!(v.read_control() & 0x300, 0x100);
        // On a shown line the free slots are 2, 10, 18 and so on. The
        // first word's two bytes go in 10 and 18, and then there is room.
        v.write_data(5);
        assert_eq!(v.settle(0, &mut Bus), 19 * 16);
        assert_eq!((v.vram[0], v.vram[1]), (0, 1));
        assert_eq!(v.read_control() & 0x300, 0x100);
    }

    #[test]
    fn a_dma_from_the_68000_holds_it_for_the_slots_its_words_need() {
        let mut v = chip(true, false, false);
        reg(&mut v, 19, 10);
        reg(&mut v, 21, 0x00);
        reg(&mut v, 22, 0x10);
        command(&mut v, 0x21, 0x4000);
        assert_eq!(v.read_control() & 2, 2);
        // Three slots before the first read; four reads fill the queue;
        // then a word is read each time one has gone out, two slots each.
        assert_eq!(v.settle(0, &mut Bus), 18 * 16);
        assert_eq!(v.read_control() & 2, 0);
        assert_eq!((dma_len(&v), v.regs[21], v.regs[22]), (0, 0x0A, 0x10));
        run(&mut v, 3420);
        for word in 0..10 {
            let at = 0x4000 + word * 2;
            assert_eq!((v.vram[at] as usize) << 8 | v.vram[at + 1] as usize, 0x1000 + word);
        }
        assert_eq!(v.vram[0x4014], 0);
    }

    /// How many words a long DMA from the 68000 moves in one line.
    fn dma_words_in_a_line(h40: bool, display: bool, cd: u8) -> u16 {
        let mut v = chip(h40, display, false);
        run(&mut v, 3420 * 10);
        command(&mut v, cd | 0x20, 0);
        run(&mut v, 3420 * 12);
        let before = dma_len(&v);
        run(&mut v, 3420 * 13);
        before.wrapping_sub(dma_len(&v))
    }

    #[test]
    fn a_dma_from_the_68000_moves_what_the_lines_free_slots_allow() {
        // To VRAM a word takes two slots. A blanked line has 204 free
        // slots at 320 wide and 166 at 256; a shown one 18 and 16.
        assert_eq!(dma_words_in_a_line(true, false, 0x01), 102);
        assert_eq!(dma_words_in_a_line(false, false, 0x01), 83);
        assert_eq!(dma_words_in_a_line(true, true, 0x01), 9);
        assert_eq!(dma_words_in_a_line(false, true, 0x01), 8);
        // To CRAM a word takes one, and in blanking the reads are the
        // limit: none in a refresh slot or the slot after.
        assert_eq!(dma_words_in_a_line(true, false, 0x03), 198);
        assert_eq!(dma_words_in_a_line(false, false, 0x03), 161);
        assert_eq!(dma_words_in_a_line(true, true, 0x03), 18);
        assert_eq!(dma_words_in_a_line(false, true, 0x03), 16);
    }

    #[test]
    fn a_dma_source_wraps_within_128_kb() {
        let mut v = chip(true, false, false);
        reg(&mut v, 19, 2);
        reg(&mut v, 21, 0xFF);
        reg(&mut v, 22, 0xFF);
        reg(&mut v, 23, 0x01);
        command(&mut v, 0x21, 0);
        v.settle(0, &mut Bus);
        assert_eq!((v.regs[21], v.regs[22], v.regs[23]), (0x01, 0x00, 0x01));
        run(&mut v, 3420);
        assert_eq!(v.vram[..4], [0xFF, 0xFF, 0x00, 0x00]);
    }

    #[test]
    fn a_fill_writes_the_word_then_its_high_byte_over_and_over() {
        let mut v = chip(true, false, false);
        reg(&mut v, 15, 1);
        reg(&mut v, 19, 8);
        reg(&mut v, 23, 0x80);
        command(&mut v, 0x21, 0x2000);
        assert!(!v.dma_run);
        v.write_data(0x55AA);
        assert_eq!(v.settle(0, &mut Bus), 0);
        assert_eq!(v.read_control() & 2, 2);
        run(&mut v, 3420);
        assert_eq!(v.read_control() & 2, 0);
        assert_eq!(v.vram[0x2000..0x200A], [0x55, 0xAA, 0x55, 0x55, 0x55, 0x55, 0x55, 0x55, 0x00, 0x55]);
        assert_eq!(dma_len(&v), 0);
    }

    #[test]
    fn a_fill_of_colors_writes_the_word_from_four_writes_back() {
        let mut v = chip(true, false, false);
        command(&mut v, 0x03, 0x0040);
        for word in [0x0222, 0x0444, 0x0666] {
            v.write_data(word);
        }
        run(&mut v, 3420);
        reg(&mut v, 19, 3);
        reg(&mut v, 23, 0x80);
        command(&mut v, 0x23, 0x0000);
        v.write_data(0x0EEE);
        run(&mut v, 3420 * 2);
        // The queue's four places hold 0x222, 0x444, 0x666, 0xEEE, and the
        // next place to be written is the oldest.
        assert_eq!(v.cram[..4], [0x0EEE, 0x0222, 0x0222, 0x0222]);
    }

    #[test]
    fn a_copy_moves_bytes_within_vram_and_into_the_sprite_copy() {
        let mut v = chip(true, false, false);
        reg(&mut v, 5, 0x18);
        v.vram[0x2000..0x2004].copy_from_slice(&[1, 2, 3, 4]);
        reg(&mut v, 15, 1);
        reg(&mut v, 19, 4);
        reg(&mut v, 22, 0x20);
        reg(&mut v, 23, 0xC0);
        command(&mut v, 0x30, 0x3000);
        assert_eq!(v.read_control() & 2, 2);
        assert_eq!(v.settle(0, &mut Bus), 0);
        // A byte takes a slot to read and a slot to write.
        run(&mut v, 16 * 8);
        assert_eq!(v.read_control() & 2, 0);
        assert_eq!(v.vram[0x3000..0x3005], [1, 2, 3, 4, 0]);
        assert_eq!(v.sat_cache[..4], [1, 2, 3, 4]);
    }

    #[test]
    fn the_sprite_copy_takes_only_writes_inside_the_tables_place() {
        let mut v = chip(true, false, false);
        reg(&mut v, 5, 0x7C);
        command(&mut v, 0x01, 0xF808);
        for word in [0x0123, 0x0F05, 0xAAAA, 0xBBBB] {
            v.write_data(word);
        }
        run(&mut v, 3420);
        assert_eq!(v.sat_cache[4..8], [0x01, 0x23, 0x0F, 0x05]);
        // The table moves; the copy keeps what it has.
        reg(&mut v, 5, 0x60);
        command(&mut v, 0x01, 0xF808);
        v.write_data(0x0777);
        run(&mut v, 3420 * 2);
        assert_eq!(v.sat_cache[4..6], [0x01, 0x23]);
    }

    #[test]
    fn the_h_counter_jumps_from_182_to_229_at_320_wide_and_147_to_233_at_256() {
        let mut v = chip(true, false, false);
        run(&mut v, 16 * 100);
        assert_eq!(v.read_hv() & 0xFF, 100);
        run(&mut v, 16 * 183 - 1);
        assert_eq!(v.read_hv() & 0xFF, 182);
        run(&mut v, 16 * 183);
        assert_eq!(v.read_hv() & 0xFF, 229);
        // The slots through sync are longer: the line is 3,420 clocks.
        run(&mut v, 3419);
        assert_eq!(v.read_hv() & 0xFF, 255);
        run(&mut v, 3420);
        assert_eq!(v.read_hv() & 0xFF, 0);

        let mut v = chip(false, false, false);
        run(&mut v, 20 * 148 - 1);
        assert_eq!(v.read_hv() & 0xFF, 147);
        run(&mut v, 20 * 148);
        assert_eq!(v.read_hv() & 0xFF, 233);
        run(&mut v, 3420);
        assert_eq!(v.read_hv() & 0xFF, 0);
    }

    #[test]
    fn the_v_counter_steps_in_slot_165_or_133_and_jumps_back_before_the_frame_ends() {
        // (PAL machine, 240 lines, 320 wide, last line before the jump, first after)
        for (pal, v30, h40, last, first) in [
            (false, false, true, 0xEA, 0xE5),
            (false, false, false, 0xEA, 0xE5),
            (true, false, true, 0x102, 0xCA),
            (true, true, true, 0x10A, 0xD2),
            (true, true, false, 0x10A, 0xD2),
        ] {
            let mut v = chip(h40, false, pal);
            if v30 {
                reg(&mut v, 1, 0x3C);
            }
            let step = if h40 { FIRST_LINE_CHANGE_H40 } else { FIRST_LINE_CHANGE_H32 };
            run(&mut v, step - 1);
            assert_eq!(v.read_hv() >> 8, 0);
            run(&mut v, step);
            assert_eq!(v.read_hv() >> 8, 1);
            run(&mut v, step + 3420 * last - 1);
            assert_eq!(v.read_hv() >> 8, last as u16 & 0xFF);
            run(&mut v, step + 3420 * last);
            assert_eq!(v.read_hv() >> 8, first);
            assert_eq!(v.vcounter, 0x100 | first);
        }
    }

    #[test]
    fn the_v_counter_shows_its_ninth_bit_in_its_lowest_with_interlace() {
        let at_line = |mode: u8, line: u64| {
            let mut v = chip(true, false, false);
            reg(&mut v, 12, 0x81 | mode);
            run(&mut v, FIRST_LINE_CHANGE_H40 + 3420 * (line - 1));
            v.read_hv() >> 8
        };
        assert_eq!(at_line(0x02, 5), 0x04);
        assert_eq!(at_line(0x06, 5), 0x0A);
        assert_eq!(at_line(0x06, 0x85), 0x0B);
    }

    #[test]
    fn the_counters_latch_when_register_0_asks() {
        let mut v = chip(true, false, false);
        run(&mut v, 16 * 20);
        reg(&mut v, 0, 0x02);
        let latched = v.read_hv();
        run(&mut v, 16 * 60);
        assert_eq!(v.read_hv(), latched);
        v.latch_hv();
        assert_eq!(v.read_hv() & 0xFF, 60);
        reg(&mut v, 0, 0x00);
        run(&mut v, 16 * 70);
        assert_eq!(v.read_hv() & 0xFF, 70);
    }

    #[test]
    fn vertical_blanking_shows_from_slot_167_of_line_224_and_the_interrupt_comes_at_slot_0() {
        let mut v = chip(true, true, false);
        let line_224 = FIRST_LINE_CHANGE_H40 + 3420 * 223;
        run(&mut v, line_224 + 31);
        assert_eq!((v.vcounter, v.read_control() & 8), (224, 0));
        run(&mut v, line_224 + 32);
        assert_eq!(v.read_control() & 8, 8);

        let slot_0 = 3420 * 224;
        run(&mut v, slot_0 - 1);
        assert_eq!((v.interrupt(), v.z80_interrupt(), v.read_control() & 0x80), (0, false, 0));
        assert_eq!(v.next_event(), slot_0);
        run(&mut v, slot_0);
        assert_eq!((v.interrupt(), v.z80_interrupt(), v.read_control() & 0x80), (6, true, 0));
        run(&mut v, slot_0 + 16);
        assert_eq!((v.interrupt(), v.z80_interrupt(), v.read_control() & 0x80), (6, true, 0x80));
        run(&mut v, slot_0 + 2500);
        assert!(v.z80_interrupt());
        run(&mut v, slot_0 + 2600);
        assert!(!v.z80_interrupt());
        v.acknowledge(6);
        assert_eq!((v.interrupt(), v.read_control() & 0x80), (0, 0));

        // Blanking ends where line 511 begins.
        let line_511 = FIRST_LINE_CHANGE_H40 + 3420 * 260;
        run(&mut v, line_511 - 1);
        assert_eq!(v.read_control() & 8, 8);
        run(&mut v, line_511);
        assert_eq!((v.vcounter, v.read_control() & 8), (0x1FF, 0));
    }

    #[test]
    fn the_tall_pal_picture_blanks_and_interrupts_at_line_240() {
        let mut v = chip(false, true, true);
        reg(&mut v, 1, 0x7C);
        run(&mut v, 3420 * 240 - 1);
        assert_eq!(v.interrupt(), 0);
        assert_eq!(v.read_control() & 9, 9);
        run(&mut v, 3420 * 240);
        assert_eq!(v.interrupt(), 6);
    }

    #[test]
    fn enabling_a_pending_interrupt_raises_it_at_once() {
        let mut v = chip(true, true, false);
        reg(&mut v, 1, 0x54);
        run(&mut v, 3420 * 225);
        assert_eq!((v.interrupt(), v.read_control() & 0x80), (0, 0x80));
        reg(&mut v, 1, 0x74);
        assert_eq!(v.interrupt(), 6);
    }

    #[test]
    fn the_horizontal_interrupt_counts_lines_from_register_10() {
        let mut v = chip(true, true, false);
        reg(&mut v, 1, 0x54);
        reg(&mut v, 0, 0x14);
        reg(&mut v, 10, 2);
        // The counter loads in blanking, so look at the second frame.
        let frame = 3420 * 262;
        run(&mut v, frame + FIRST_LINE_CHANGE_H40 - 3420);
        assert_eq!((v.vcounter, v.hint_counter), (0, 1));
        v.hint_pending = false;
        let mut lines = Vec::new();
        for line in 1..=225u64 {
            let change = frame + FIRST_LINE_CHANGE_H40 + 3420 * (line - 1);
            run(&mut v, change - 1);
            assert_eq!(v.interrupt(), 0);
            run(&mut v, change);
            if v.interrupt() == 4 {
                lines.push(v.vcounter);
                v.acknowledge(4);
            }
        }
        // Every third line, the last at the step into line 224.
        assert_eq!(lines[..3], [2, 5, 8]);
        assert_eq!(lines.last(), Some(&224));
        assert_eq!(lines.len(), 75);
        assert_eq!(v.hint_counter, 2);
    }

    #[test]
    fn an_acknowledge_clears_the_vertical_interrupt_first_whatever_was_meant() {
        let mut v = chip(true, true, false);
        reg(&mut v, 0, 0x14);
        v.vint_pending = true;
        v.hint_pending = true;
        assert_eq!(v.interrupt(), 6);
        v.acknowledge(4);
        assert_eq!((v.vint_pending, v.hint_pending, v.interrupt()), (false, true, 4));
        v.acknowledge(4);
        assert_eq!(v.interrupt(), 0);
    }

    #[test]
    fn the_external_interrupt_is_level_2() {
        let mut v = chip(true, true, false);
        v.latch_hv();
        assert_eq!(v.interrupt(), 0);
        reg(&mut v, 11, 0x08);
        v.latch_hv();
        assert_eq!(v.interrupt(), 2);
        v.acknowledge(2);
        assert_eq!(v.interrupt(), 0);
    }

    #[test]
    fn next_event_is_never_late() {
        for h40 in [true, false] {
            let mut v = chip(h40, true, false);
            reg(&mut v, 0, 0x14);
            reg(&mut v, 10, 7);
            let lines = |v: &Vdp| (v.interrupt(), v.z80_interrupt());
            let mut now = 0;
            while now < 3420 * 262 * 2 {
                let before = lines(&v);
                let event = v.next_event();
                assert!(event > now);
                now = event;
                run(&mut v, event - 1);
                assert_eq!(lines(&v), before, "at {}", v.clock());
                run(&mut v, event);
                if v.interrupt() != 0 {
                    v.acknowledge(0);
                }
            }
        }
    }

    // ---- The picture ----

    fn poke(v: &mut Vdp, addr: usize, bytes: &[u8]) {
        for (i, &byte) in bytes.iter().enumerate() {
            v.update_sat_byte((addr + i) as u32, byte);
            v.vram[addr + i] = byte;
        }
    }

    fn set_color(v: &mut Vdp, index: usize, value: u16) {
        v.cram[index] = value;
        v.update_color(index);
    }

    const RED: [u8; 4] = [116, 0, 0, 255];
    const GREEN: [u8; 4] = [0, 116, 0, 255];
    const BLUE: [u8; 4] = [0, 0, 255, 255];

    /// A chip with the display on: plane A at 0xC000, the window at
    /// 0xB000, plane B at 0xE000, sprites at 0xF800, scroll at 0xFC00,
    /// planes 64 by 32. Tile n (1 to 4) is all of color 1, 2, 14, 15. The
    /// backdrop is blue, color 1 red, color 2 green.
    fn scene(h40: bool) -> Vdp {
        let mut v = chip(h40, true, false);
        for (r, value) in [(2, 0x30), (3, 0x2C), (4, 0x07), (5, 0x7C), (13, 0x3F), (16, 0x01)] {
            reg(&mut v, r, value);
        }
        for (tile, color) in [(1, 0x11), (2, 0x22), (3, 0xEE), (4, 0xFF)] {
            poke(&mut v, tile * 32, &[color; 32]);
        }
        set_color(&mut v, 0, 0x0E00);
        for palette in 0..4 {
            set_color(&mut v, palette * 16 + 1, 0x0006);
            set_color(&mut v, palette * 16 + 2, 0x0060);
        }
        v
    }

    /// Fill rows of a plane's map with one entry.
    fn rows(v: &mut Vdp, base: usize, rows: std::ops::Range<usize>, entry: u16) {
        for at in (base + rows.start * 128..base + rows.end * 128).step_by(2) {
            poke(v, at, &entry.to_be_bytes());
        }
    }

    fn sprite(v: &mut Vdp, index: usize, x: u16, y: u16, size: u8, link: u8, attr: u16) {
        let mut entry = [0; 8];
        entry[..2].copy_from_slice(&(y + 128).to_be_bytes());
        entry[2] = size;
        entry[3] = link;
        entry[4..6].copy_from_slice(&attr.to_be_bytes());
        entry[6..].copy_from_slice(&if x == 0xFFFF { 0 } else { x + 128 }.to_be_bytes());
        poke(v, 0xF800 + index * 8, &entry);
    }

    /// Run to the end of the next frame.
    fn frame(v: &mut Vdp) {
        while !v.take_frame() {
            let next = v.clock() + 3420;
            run(v, next);
        }
    }

    /// The second frame: the first starts without its line 0 prepared.
    fn draw(v: &mut Vdp) {
        frame(v);
        frame(v);
    }

    fn px(v: &Vdp, x: usize, y: usize) -> [u8; 4] {
        let fb = v.framebuffer();
        let at = (y * fb.width as usize + x) * 4;
        fb.pixels[at..at + 4].try_into().unwrap()
    }

    #[test]
    fn a_plane_shows_its_tiles_and_the_backdrop_where_it_has_none() {
        for h40 in [true, false] {
            let mut v = scene(h40);
            rows(&mut v, 0xC000, 1..2, 0x0001);
            rows(&mut v, 0xE000, 3..4, 0x0002);
            draw(&mut v);
            let width = if h40 { 320 } else { 256 };
            assert_eq!((v.framebuffer().width, v.framebuffer().height), (width, 224));
            assert_eq!(v.framebuffer().pixels.len(), width as usize * 224 * 4);
            for x in [0, 9, width as usize - 1] {
                assert_eq!(px(&v, x, 7), BLUE);
                assert_eq!(px(&v, x, 8), RED);
                assert_eq!(px(&v, x, 15), RED);
                assert_eq!(px(&v, x, 16), BLUE);
                assert_eq!(px(&v, x, 24), GREEN);
            }
        }
    }

    #[test]
    fn planes_scroll_by_the_table_and_by_the_column() {
        let mut v = scene(true);
        // One red cell at the top left of plane A, one green of plane B.
        poke(&mut v, 0xC000, &[0x00, 0x01]);
        poke(&mut v, 0xE000, &[0x00, 0x02]);
        // The whole plane's scroll: A right by 21, B right by 100.
        poke(&mut v, 0xFC00, &[0x00, 21, 0x00, 100]);
        // A down by 3 (so the plane's top shows from 3 lines up).
        v.vsram[0] = 0x7FD;
        draw(&mut v);
        assert_eq!(px(&v, 20, 3), BLUE);
        assert_eq!(px(&v, 21, 3), RED);
        assert_eq!(px(&v, 28, 10), RED);
        assert_eq!(px(&v, 29, 10), BLUE);
        assert_eq!(px(&v, 21, 2), BLUE);
        assert_eq!(px(&v, 21, 11), BLUE);
        assert_eq!(px(&v, 100, 0), GREEN);
        assert_eq!(px(&v, 107, 7), GREEN);
        assert_eq!(px(&v, 108, 7), BLUE);

        // By the line: line 5 alone moves A a further 40.
        reg(&mut v, 11, 0x03);
        for line in 0..224 {
            poke(&mut v, 0xFC00 + line * 4, &[0x00, if line == 5 { 61 } else { 21 }, 0x00, 100]);
        }
        // By the column pair: the pair from dot 96 moves B up by 4.
        reg(&mut v, 11, 0x07);
        v.vsram[0] = 0;
        v.vsram[13] = 4;
        draw(&mut v);
        assert_eq!(px(&v, 21, 4), RED);
        assert_eq!(px(&v, 21, 5), BLUE);
        assert_eq!(px(&v, 61, 5), RED);
        assert_eq!(px(&v, 100, 3), GREEN);
        assert_eq!(px(&v, 100, 4), BLUE);
    }

    #[test]
    fn the_window_takes_plane_as_place_and_does_not_scroll() {
        let mut v = scene(true);
        rows(&mut v, 0xC000, 0..32, 0x0001);
        rows(&mut v, 0xB000, 0..32, 0x0002);
        poke(&mut v, 0xFC00, &[0x00, 5, 0x00, 0]);
        // The window: the left 4 cell pairs, and the top 2 rows.
        reg(&mut v, 17, 0x04);
        reg(&mut v, 18, 0x02);
        draw(&mut v);
        assert_eq!(px(&v, 300, 15), GREEN);
        assert_eq!(px(&v, 300, 16), RED);
        assert_eq!(px(&v, 63, 100), GREEN);
        assert_eq!(px(&v, 64, 100), RED);
        // From the right: cell pair 10 on.
        reg(&mut v, 17, 0x8A);
        reg(&mut v, 18, 0x00);
        draw(&mut v);
        assert_eq!(px(&v, 159, 100), RED);
        assert_eq!(px(&v, 160, 100), GREEN);
        assert_eq!(px(&v, 319, 100), GREEN);
    }

    #[test]
    fn a_sprite_is_over_the_planes_unless_a_planes_tile_has_priority_and_it_has_not() {
        let mut v = scene(true);
        rows(&mut v, 0xC000, 0..32, 0x8001);
        sprite(&mut v, 0, 40, 16, 0, 1, 0x0002);
        sprite(&mut v, 1, 80, 16, 0, 0, 0x8002);
        draw(&mut v);
        assert_eq!(px(&v, 40, 16), RED);
        assert_eq!(px(&v, 80, 16), GREEN);
        assert_eq!(px(&v, 87, 23), GREEN);
        assert_eq!(px(&v, 88, 23), RED);
        assert_eq!(px(&v, 80, 24), RED);
        assert_eq!(px(&v, 80, 15), RED);

        rows(&mut v, 0xC000, 0..32, 0x0001);
        draw(&mut v);
        assert_eq!(px(&v, 40, 16), GREEN);
    }

    #[test]
    fn a_big_flipped_sprite_draws_its_cells_in_the_chips_order() {
        let mut v = scene(true);
        // Tiles 8 to 13: a 2 by 3 sprite's, columns first. Only tile 12,
        // the right column's top, is green.
        poke(&mut v, 11 * 32, &[0x22; 32]);
        sprite(&mut v, 0, 100, 50, 0b0110, 1, 0x8008);
        sprite(&mut v, 1, 200, 50, 0b0110, 0, 0x9808);
        draw(&mut v);
        assert_eq!(px(&v, 100, 50), BLUE);
        assert_eq!(px(&v, 108, 50), GREEN);
        assert_eq!(px(&v, 115, 57), GREEN);
        assert_eq!(px(&v, 108, 58), BLUE);
        // Flipped both ways: the left column's bottom.
        assert_eq!(px(&v, 200, 66), GREEN);
        assert_eq!(px(&v, 207, 73), GREEN);
        assert_eq!(px(&v, 208, 66), BLUE);
        assert_eq!(px(&v, 200, 65), BLUE);
    }

    #[test]
    fn a_line_shows_20_sprites_at_320_wide_and_16_at_256() {
        for (h40, limit) in [(true, 20), (false, 16)] {
            let mut v = scene(h40);
            for i in 0..=limit {
                sprite(&mut v, i, i as u16 * 8, 32, 0, if i == limit { 0 } else { i as u8 + 1 }, 0x8002);
            }
            draw(&mut v);
            v.read_control();
            frame(&mut v);
            assert_eq!(px(&v, (limit - 1) * 8, 32), GREEN);
            assert_eq!(px(&v, limit * 8, 32), BLUE);
            assert_eq!(v.read_control() & 0x40, 0x40);
            assert_eq!(v.read_control() & 0x40, 0);
        }
    }

    #[test]
    fn a_line_shows_320_dots_of_sprites_and_no_more() {
        let mut v = scene(true);
        // Ten sprites four cells wide take all 40 of the line's cell slots,
        // though their tile is empty. The eleventh gets none.
        for i in 0..10 {
            sprite(&mut v, i, i as u16 * 32, 32, 0b1100, i as u8 + 1, 0x8000);
        }
        sprite(&mut v, 10, 100, 32, 0, 0, 0x8002);
        draw(&mut v);
        assert_eq!(px(&v, 100, 32), BLUE);
        sprite(&mut v, 9, 288, 100, 0b1100, 10, 0x8000);
        draw(&mut v);
        assert_eq!(px(&v, 100, 32), GREEN);
    }

    #[test]
    fn a_sprite_at_x_0_hides_the_ones_after_it_but_not_when_it_comes_first() {
        let mut v = scene(true);
        sprite(&mut v, 0, 8, 48, 0, 1, 0x8002);
        sprite(&mut v, 1, 0xFFFF, 48, 0, 2, 0x8002);
        sprite(&mut v, 2, 32, 48, 0, 3, 0x8002);
        sprite(&mut v, 3, 0xFFFF, 64, 0, 4, 0x8002);
        sprite(&mut v, 4, 32, 64, 0, 0, 0x8002);
        draw(&mut v);
        assert_eq!(px(&v, 8, 48), GREEN);
        assert_eq!(px(&v, 32, 48), BLUE);
        assert_eq!(px(&v, 32, 64), GREEN);
    }

    #[test]
    fn two_sprites_dots_meeting_set_the_collision_bit() {
        let mut v = scene(true);
        sprite(&mut v, 0, 40, 16, 0, 1, 0x8002);
        sprite(&mut v, 1, 60, 16, 0, 0, 0x8002);
        draw(&mut v);
        assert_eq!(v.read_control() & 0x20, 0);
        sprite(&mut v, 1, 44, 16, 0, 0, 0x8002);
        draw(&mut v);
        assert_eq!(v.read_control() & 0x20, 0x20);
        assert_eq!(v.read_control() & 0x20, 0);
    }

    #[test]
    fn shadow_and_highlight_change_the_levels() {
        let mut v = scene(true);
        reg(&mut v, 12, 0x89);
        rows(&mut v, 0xC000, 0..32, 0x0001);
        rows(&mut v, 0xC000, 2..3, 0x8001);
        // Palette 3's color 14 lights what is under it, 15 shades it.
        sprite(&mut v, 0, 40, 16, 0, 1, 0xE003);
        sprite(&mut v, 1, 80, 16, 0, 2, 0xE004);
        sprite(&mut v, 2, 120, 4, 0, 0, 0x6003);
        draw(&mut v);
        assert_eq!(px(&v, 100, 4), [70, 0, 0, 255]);
        assert_eq!(px(&v, 100, 20), [116, 0, 0, 255]);
        assert_eq!(px(&v, 44, 20), [172, 130, 130, 255]);
        assert_eq!(px(&v, 84, 20), [70, 0, 0, 255]);
        assert_eq!(px(&v, 124, 8), [116, 0, 0, 255]);
    }

    #[test]
    fn the_left_column_blanks_and_a_blanked_display_is_the_backdrop() {
        let mut v = scene(true);
        rows(&mut v, 0xC000, 0..32, 0x0001);
        reg(&mut v, 0, 0x24);
        draw(&mut v);
        assert_eq!(px(&v, 7, 100), BLUE);
        assert_eq!(px(&v, 8, 100), RED);
        reg(&mut v, 1, 0x34);
        draw(&mut v);
        assert_eq!(px(&v, 100, 100), BLUE);
    }

    #[test]
    fn a_write_in_the_middle_of_a_line_shows_from_where_the_beam_is() {
        let mut v = scene(true);
        rows(&mut v, 0xC000, 0..32, 0x0001);
        frame(&mut v);
        // Line 100 of the second frame, as the beam comes to slot 86: dot
        // 147 goes out in it. The display goes off there.
        let line_100 = 3420 * 262 + 3420 * 100;
        run(&mut v, line_100 + 16 * 86);
        reg(&mut v, 1, 0x34);
        run(&mut v, line_100 + 3420);
        reg(&mut v, 1, 0x74);
        frame(&mut v);
        assert_eq!(px(&v, 100, 99), RED);
        assert_eq!(px(&v, 100, 100), RED);
        assert_eq!(px(&v, 300, 100), BLUE);
        assert_eq!(px(&v, 300, 99), RED);

        // A color written on a line shows from that dot on, not before.
        let line_50 = 3420 * 262 * 2 + 3420 * 50;
        run(&mut v, line_50 + 16 * 40);
        command(&mut v, 0x03, 0x0002);
        v.write_data(0x0060);
        frame(&mut v);
        assert_eq!(px(&v, 20, 50), RED);
        assert_eq!(px(&v, 200, 50), GREEN);
        assert_eq!(px(&v, 20, 51), GREEN);
    }

    #[test]
    fn a_line_of_the_other_width_is_scaled_to_the_frames() {
        let mut v = scene(true);
        rows(&mut v, 0xC000, 0..32, 0x0001);
        frame(&mut v);
        let frame_2 = 3420 * 262;
        run(&mut v, frame_2 + 3420 * 100 + 16 * 200);
        reg(&mut v, 12, 0x00);
        run(&mut v, frame_2 + 3420 * 120 + 20 * 160);
        reg(&mut v, 12, 0x81);
        frame(&mut v);
        assert_eq!(v.framebuffer().width, 320);
        assert_eq!(px(&v, 319, 110), RED);
        assert_eq!(px(&v, 319, 130), RED);
    }

    #[test]
    fn interlace_mode_2_doubles_the_lines_and_draws_a_field_each_frame() {
        let mut v = scene(true);
        reg(&mut v, 12, 0x87);
        // In this mode a tile is 16 lines high: tile 1 fills 64 bytes from
        // 0x40, its top half red and its bottom green.
        poke(&mut v, 0x40, &[0x11; 32]);
        poke(&mut v, 0x60, &[0x22; 32]);
        poke(&mut v, 0xC000, &[0x00, 0x01]);
        draw(&mut v);
        frame(&mut v);
        assert_eq!((v.framebuffer().width, v.framebuffer().height), (320, 448));
        for row in 0..8 {
            assert_eq!(px(&v, 3, row), RED, "row {row}");
            assert_eq!(px(&v, 3, 8 + row), GREEN, "row {row}");
        }
        assert_eq!(px(&v, 3, 16), BLUE);
        // The fields alternate, and the status word says which.
        let field = v.read_control() & 0x10;
        frame(&mut v);
        assert_ne!(v.read_control() & 0x10, field);
    }

    #[test]
    fn a_frame_is_262_lines_or_313_and_is_told_of_once() {
        for (pal, lines) in [(false, 262), (true, 313)] {
            for h40 in [true, false] {
                let mut v = chip(h40, true, pal);
                let mut ends = Vec::new();
                let mut clock = 0;
                while ends.len() < 3 {
                    clock += 1;
                    run(&mut v, clock);
                    if v.take_frame() {
                        assert!(!v.take_frame());
                        ends.push(v.clock());
                    }
                }
                assert_eq!(ends[1] - ends[0], 3420 * lines);
                assert_eq!(ends[2] - ends[1], 3420 * lines);
            }
        }
    }

    #[test]
    fn a_state_keeps_the_bits_a_command_leaves_past_its_six() {
        let mut v = chip(true, false, false);
        v.write_control(0x4000);
        v.write_control(0x0100);
        assert_ne!(v.cd & 0xC0, 0);
        let state = state_of(&v);
        let mut w = Vdp::new(false);
        w.load_state(&mut StateReader::new(&state)).unwrap();
        assert!(state_of(&w) == state);
    }

    #[test]
    fn a_state_loaded_in_the_middle_of_a_frame_goes_on_the_same() {
        let mut a = scene(true);
        rows(&mut a, 0xC000, 0..32, 0x0001);
        rows(&mut a, 0xE000, 4..9, 0x8002);
        poke(&mut a, 0xFC00, &[0x00, 5, 0x00, 9]);
        reg(&mut a, 17, 0x03);
        for i in 0..6 {
            sprite(&mut a, i, 30 + i as u16 * 20, 90 + i as u16 * 3, 0b0101, if i == 5 { 0 } else { i as u8 + 1 }, 0x8002);
        }
        frame(&mut a);
        // Stop in the middle of line 100 with a write queued and a DMA on.
        run(&mut a, 3420 * 262 + 3420 * 100 + 1234);
        command(&mut a, 0x01, 0x8000);
        a.write_data(0x1234);
        reg(&mut a, 19, 200);
        command(&mut a, 0x21, 0x9000);

        let mut w = StateWriter::new();
        a.save_state(&mut w);
        let state = w.into_bytes();
        let mut b = Vdp::new(false);
        b.load_state(&mut StateReader::new(&state)).unwrap();

        for v in [&mut a, &mut b] {
            let clock = v.cpu_clock;
            v.settle(clock, &mut Bus);
            frame(v);
            frame(v);
        }
        assert_eq!(a.clock(), b.clock());
        assert_eq!(a.framebuffer().pixels, b.framebuffer().pixels);
        assert_eq!((a.read_hv(), a.status()), (b.read_hv(), b.status()));
        let mut after = [StateWriter::new(), StateWriter::new()];
        a.save_state(&mut after[0]);
        b.save_state(&mut after[1]);
        let [a_bytes, b_bytes] = after.map(StateWriter::into_bytes);
        assert!(a_bytes == b_bytes);

        assert!(matches!(b.load_state(&mut StateReader::new(&state[..100])), Err(StateError::UnexpectedEof)));
    }

    // ---- The short cuts against the slots one by one ----

    /// A small random number generator (xorshift), so a failing seed can be
    /// run again.
    struct Rng(u64);

    impl Rng {
        fn next(&mut self) -> u32 {
            self.0 ^= self.0 << 13;
            self.0 ^= self.0 >> 7;
            self.0 ^= self.0 << 17;
            (self.0 >> 16) as u32
        }

        fn below(&mut self, n: u32) -> u32 {
            self.next() % n
        }

        fn one_in(&mut self, n: u32) -> bool {
            self.below(n) == 0
        }
    }

    /// A register write a game might make in the middle of a frame, and
    /// now and then one it wouldn't.
    fn random_reg(rng: &mut Rng, wild: bool) -> (u8, u8) {
        let any = rng.next() as u8;
        match rng.below(if wild { 20 } else { 14 }) {
            0 => (0, [0x04, 0x14, 0x24, 0x34][rng.below(4) as usize]),
            1 => (1, [0x74, 0x34, 0x64, 0x7C, 0x54][rng.below(5) as usize]),
            2 => (2, any),
            3 => (3, any),
            4 => (4, any),
            5 => (7, any),
            6 => (10, rng.below(12) as u8),
            7 => (11, any & 0x0F),
            8 => (13, any),
            9 => (15, [2, 2, 2, 1, 0, 0x80][rng.below(6) as usize]),
            10 => (16, any & 0x33),
            11 => (17, if rng.one_in(2) { 0 } else { any & 0x9F }),
            12 => (18, if rng.one_in(2) { 0 } else { any & 0x9F }),
            13 => (5, any),
            // The wild ones: the width, interlace, shadow and highlight, the
            // counters' latch, the 128 KB bit, and out of mode 5 and back.
            14 => (12, [0x81, 0x00, 0x89, 0x08, 0x83, 0x87, 0x06, 0x01, 0x80][rng.below(9) as usize]),
            15 => (0, any & 0x36),
            16 => (1, any | 0x04),
            17 => (1, any),
            18 => (12, any),
            _ => (rng.below(24) as u8, any),
        }
    }

    /// A chip with random memories and registers: one a game could have set
    /// up, with tiles, maps and sprites all over.
    fn random_chip(rng: &mut Rng) -> Vdp {
        let mut v = Vdp::new(rng.one_in(2));
        let h40 = rng.one_in(2);
        reg(&mut v, 1, if rng.one_in(5) { 0x34 } else { 0x74 } | if rng.one_in(4) { 0x08 } else { 0 });
        reg(&mut v, 0, 0x04 | if rng.one_in(2) { 0x10 } else { 0 } | if rng.one_in(3) { 0x20 } else { 0 });
        let interlace = [0, 0, 0, 0, 2, 6][rng.below(6) as usize];
        reg(&mut v, 12, if h40 { 0x81 } else { 0 } | interlace | if rng.one_in(3) { 0x08 } else { 0 });
        reg(&mut v, 2, 0x30);
        reg(&mut v, 3, 0x2C);
        reg(&mut v, 4, 0x07);
        reg(&mut v, 5, 0x7C);
        reg(&mut v, 13, 0x3F);
        reg(&mut v, 15, 2);
        reg(&mut v, 10, rng.below(10) as u8);
        reg(&mut v, 11, rng.next() as u8 & 0x07);
        reg(&mut v, 16, rng.next() as u8 & 0x33);
        reg(&mut v, 7, rng.next() as u8);
        if rng.one_in(2) {
            reg(&mut v, 17, rng.next() as u8 & 0x9F);
            reg(&mut v, 18, rng.next() as u8 & 0x9F);
        }
        for _ in 0..rng.below(4) {
            let (r, value) = random_reg(rng, false);
            reg(&mut v, r, value);
        }
        // Tiles: some empty, some sparse, some full.
        for tile in 0..2048 {
            let kind = rng.below(4);
            for byte in &mut v.vram[tile * 32..tile * 32 + 32] {
                let any = rng.next() as u8;
                *byte = match kind {
                    0 => 0,
                    1 => any & if any & 0x08 != 0 { 0xF0 } else { 0x0F } & (any << 3 | 0x0F),
                    _ => any,
                };
            }
        }
        // Scroll values that aren't too wild, a line apart.
        for at in (0xFC00..0x10000).step_by(2) {
            let value = if rng.one_in(8) { rng.next() as u16 } else { (at as u16 >> 2 & 3) * rng.below(40) as u16 };
            v.vram[at..at + 2].copy_from_slice(&value.to_be_bytes());
        }
        // Sprites: mostly chained in order and on the picture, some at
        // x = 0 to mask, a few anywhere.
        let last = rng.below(80) as usize;
        for index in 0..80 {
            let mut entry = [0u8; 8];
            let y = if rng.one_in(8) { rng.below(1024) } else { 100 + rng.below(280) } as u16;
            let x = if rng.one_in(12) { 0 } else if rng.one_in(8) { rng.below(512) } else { 110 + rng.below(350) } as u16;
            entry[..2].copy_from_slice(&y.to_be_bytes());
            entry[2] = rng.next() as u8 & 0x0F;
            entry[3] = if index == last { 0 } else if rng.one_in(20) { rng.below(128) as u8 } else { index as u8 + 1 };
            entry[4..6].copy_from_slice(&(rng.next() as u16).to_be_bytes());
            entry[6..].copy_from_slice(&x.to_be_bytes());
            let at = v.sat_address() as usize + index * 8;
            v.vram[at..at + 8].copy_from_slice(&entry);
            v.sat_cache[index * 4..index * 4 + 4].copy_from_slice(&entry[..4]);
        }
        for index in 0..64 {
            set_color(&mut v, index, rng.next() as u16 & CRAM_BITS);
        }
        for entry in &mut v.vsram {
            *entry = if rng.one_in(3) { rng.next() as u16 & VSRAM_BITS } else { rng.below(16) as u16 };
        }
        v
    }

    fn state_of(v: &Vdp) -> Vec<u8> {
        let mut w = StateWriter::new();
        v.save_state(&mut w);
        w.into_bytes()
    }

    /// Where two states first differ, for a failure's message.
    fn first_difference(a: &[u8], b: &[u8]) -> Option<usize> {
        a.iter().zip(b).position(|(a, b)| a != b).or((a.len() != b.len()).then_some(a.len().min(b.len())))
    }

    /// Run one random chip twice, slot by slot and with the short cuts,
    /// through the same random accesses at the same random clocks, as a bus
    /// would make them, and compare all that either shows: every port's
    /// answer, the interrupt lines and their next change after every step,
    /// and now and then the whole state and the picture.
    fn fast_matches_slow(seed: u64, steps: u32) {
        let mut rng = Rng(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1);
        let start = state_of(&random_chip(&mut rng));
        let mut chips = [Vdp::new(false), Vdp::new(false)];
        for chip in &mut chips {
            chip.load_state(&mut StateReader::new(&start)).unwrap();
        }
        let [mut slow, mut fast] = chips;
        slow.reference = true;
        // A third chip, to finish the fast one's waiting slots in, so the
        // fast one can be looked at whole and still be left waiting.
        let mut probe = Vdp::new(false);
        let mut slow_copy = Vdp::new(false);

        // How busy the 68000 is with the chip, and how wild: per seed.
        let access_every = [3, 20, 150, 1000][rng.below(4) as usize];
        let wild = rng.one_in(3);
        let stride = [28, 28, 56, 488, 3420][rng.below(5) as usize];
        let mut clock = 0u64;
        // Steps left of a stretch walked a few clocks at a time and looked
        // at whole after every step.
        let mut close = 0;
        macro_rules! both {
            ($what:literal, $step:expr, |$v:ident| $e:expr) => {{
                let a = {
                    let $v = &mut slow;
                    $e
                };
                let b = {
                    let $v = &mut fast;
                    $e
                };
                assert_eq!(a, b, "seed {seed} step {} clock {clock}: {} (slow, fast)", $step, $what);
                a
            }};
        }
        for step in 0..steps {
            if close == 0 && rng.one_in(600) {
                close = 200 + rng.below(1200);
                if rng.one_in(2) {
                    // Start it a line before one where much happens: the
                    // first blanked line, or the line before the first.
                    let line = [slow.inactive_start.wrapping_sub(1) & 0x1FF, slow.inactive_start, 0x1FE, 0x1FF][rng.below(4) as usize];
                    for _ in 0..400 {
                        if slow.vcounter == line {
                            break;
                        }
                        clock += 1 + rng.below(MCLKS_LINE as u32) as u64;
                        both!("run", step, |v| v.run_to(clock, &mut Bus));
                        both!("lines", step, |v| (v.interrupt(), v.z80_interrupt(), v.next_event(), v.read_hv()));
                    }
                }
            }
            clock += if close > 0 {
                close -= 1;
                1 + rng.below(40) as u64
            } else {
                match rng.below(8) {
                    0 => 7 * (1 + rng.below(40) as u64),
                    1 => 7 * rng.below(1500) as u64,
                    _ => stride,
                }
            };
            both!("run", step, |v| v.run_to(clock, &mut Bus));
            both!("lines", step, |v| (v.interrupt(), v.z80_interrupt(), v.next_event(), v.dma_holds()));
            if rng.one_in(access_every) {
                let value = rng.next() as u16;
                let mut wrote = false;
                match rng.below(16) {
                    0 | 1 => {
                        both!("status", step, |v| v.read_control());
                    }
                    2 => {
                        both!("counters", step, |v| v.read_hv());
                    }
                    3 => {
                        both!("data read", step, |v| v.read_data());
                        clock = clock.max(both!("settle", step, |v| v.settle(clock, &mut Bus)));
                    }
                    4..=6 => {
                        both!("data write", step, |v| v.write_data(value));
                        wrote = true;
                    }
                    7 | 8 => {
                        let (r, value) = random_reg(&mut rng, wild);
                        both!("register write", step, |v| reg(v, r, value));
                        wrote = true;
                    }
                    9 | 10 => {
                        // A command: a write or a read of one of the three
                        // memories, at a place that shows.
                        let cd = [VRAM_WRITE, VRAM_WRITE, CRAM_WRITE, VSRAM_WRITE, VRAM_READ, CRAM_READ, VSRAM_READ, VRAM_READ8][rng.below(8) as usize];
                        let addr = match cd {
                            VRAM_WRITE | VRAM_READ | VRAM_READ8 => [0xC000u16, 0xE000, 0xB000, 0xF800, 0xFC00, 0x0000][rng.below(6) as usize].wrapping_add(value & 0x7FE),
                            _ => value & 0x7E,
                        };
                        both!("command", step, |v| command(v, cd, addr));
                        wrote = true;
                    }
                    11 => {
                        // A DMA: from the 68000, a fill, or a copy.
                        let kind = [0x00, 0x00, 0x80, 0xC0][rng.below(4) as usize];
                        let most = if rng.one_in(4) { 600 } else { 40 };
                        let len = 1 + rng.below(most) as u16;
                        let cd = 0x20 | [VRAM_WRITE, VRAM_WRITE, CRAM_WRITE, VSRAM_WRITE][rng.below(4) as usize];
                        let addr = [0xC000, 0xF800, 0x0000, 0xFC00][rng.below(4) as usize] + (value & 0x3FE);
                        for (r, value) in [(19, len as u8), (20, (len >> 8) as u8), (21, value as u8), (22, (value >> 8) as u8), (23, kind | (value >> 3) as u8 & 0x3F)] {
                            both!("dma register", step, |v| reg(v, r, value));
                        }
                        both!("dma command", step, |v| command(v, cd, addr));
                        if kind == 0x80 {
                            let held = both!("settle", step, |v| v.settle(clock, &mut Bus));
                            clock += (held - clock).div_ceil(7) * 7;
                            both!("run", step, |v| v.run_to(clock, &mut Bus));
                            both!("fill's byte", step, |v| v.write_data(value));
                        }
                        wrote = true;
                    }
                    12 => {
                        let level = both!("interrupt", step, |v| v.interrupt());
                        if level != 0 {
                            both!("acknowledge", step, |v| v.acknowledge(level));
                        }
                    }
                    13 => {
                        both!("latch", step, |v| v.latch_hv());
                    }
                    14 => {
                        both!("frame", step, |v| v.take_frame());
                    }
                    _ => {
                        // Half of a command, left for a later access to
                        // finish or drop.
                        both!("half a command", step, |v| v.write_control(value & 0x7FFF));
                        wrote = true;
                    }
                }
                if wrote {
                    both!("dma holds", step, |v| v.dma_holds());
                    let free = both!("settle", step, |v| v.settle(clock, &mut Bus));
                    if free > clock {
                        clock += (free - clock).div_ceil(7) * 7;
                        both!("run", step, |v| v.run_to(clock, &mut Bus));
                    }
                }
                both!("lines after", step, |v| (v.interrupt(), v.z80_interrupt(), v.next_event(), v.read_hv()));
            } else if rng.one_in(4) {
                both!("counters", step, |v| v.read_hv());
            }
            if close > 0 || rng.one_in(16) {
                // Every field a state holds, which is every field but the
                // picture and what `run_to` keeps for itself. The slow one
                // goes through a state as well: loading drops the command
                // code's two bits that mean nothing.
                probe.load_state(&mut StateReader::new(&state_of(&fast))).unwrap();
                if fast.waiting {
                    probe.catch_up(&mut Bus);
                }
                slow_copy.load_state(&mut StateReader::new(&state_of(&slow))).unwrap();
                let (a, b) = (state_of(&slow_copy), state_of(&probe));
                assert_eq!(first_difference(&a, &b), None, "seed {seed} step {step} clock {clock}: the states differ at this byte");
            }
            if step == steps - 1 || rng.one_in(500) {
                // The whole of both: every field a state holds, which is
                // every field but the picture, and the picture.
                if fast.waiting {
                    fast.catch_up(&mut Bus);
                }
                let (a, b) = (state_of(&slow), state_of(&fast));
                assert_eq!(first_difference(&a, &b), None, "seed {seed} step {step} clock {clock}: the states differ at this byte");
                let (a, b) = (slow.framebuffer(), fast.framebuffer());
                assert_eq!((a.width, a.height), (b.width, b.height), "seed {seed} step {step}: the picture's size");
                let at = a.pixels.iter().zip(&b.pixels).position(|(a, b)| a != b).map(|at| (at / 4 % a.width as usize, at / 4 / a.width as usize));
                assert_eq!(at, None, "seed {seed} step {step} clock {clock}: the pictures differ at this dot");
            }
        }
    }

    #[test]
    fn the_short_cuts_leave_the_chip_as_the_slots_one_by_one_do() {
        for seed in 0..16 {
            fast_matches_slow(seed, 6_000);
        }
    }

    #[test]
    #[ignore = "the same over many more seeds: minutes"]
    fn the_short_cuts_leave_the_chip_as_the_slots_one_by_one_do_at_length() {
        let from: u64 = std::env::var("SEED").ok().and_then(|s| s.parse().ok()).unwrap_or(1_000);
        let count: u64 = std::env::var("SEEDS").ok().and_then(|s| s.parse().ok()).unwrap_or(400);
        for seed in from..from + count {
            fast_matches_slow(seed, 30_000);
        }
    }

    #[test]
    #[ignore = "a speed measurement, not a check"]
    fn speed() {
        let mut v = scene(true);
        rows(&mut v, 0xC000, 0..32, 0x0001);
        rows(&mut v, 0xE000, 0..32, 0x8002);
        for i in 0..40 {
            sprite(&mut v, i, 10 + i as u16 * 7, 20 + i as u16 * 4, 0b0101, if i == 39 { 0 } else { i as u8 + 1 }, 0x8002);
        }
        // A call every 68000 bus cycle, 28 master clocks, and one a line.
        // (The bus calls only when `next_event` is due and at each port
        // access, so by the line is the nearer to it.)
        let mut clock = 0;
        for (what, mode, step) in [("shown", 0x74, 28), ("blanked", 0x34, 28), ("shown by line", 0x74, 3420), ("blanked by line", 0x34, 3420)] {
            reg(&mut v, 1, mode);
            let start = std::time::Instant::now();
            let end = clock + 3420 * 262 * 600;
            while clock < end {
                clock += step;
                v.run_to(clock, &mut Bus);
            }
            println!("600 frames {what} in {:?}", start.elapsed());
        }
    }

    #[test]
    fn reset_clears_the_registers_and_keeps_the_memories() {
        let mut v = scene(true);
        rows(&mut v, 0xC000, 0..1, 0x0001);
        run(&mut v, 3420 * 300);
        let (clock, vcounter) = (v.clock(), v.vcounter);
        v.write_control(0x4000);
        v.reset();
        assert_eq!((v.regs[1], v.regs[10], v.cmd_pending), (0, 0xFF, false));
        assert_eq!((v.clock(), v.vcounter), (clock, vcounter));
        assert_eq!((v.vram[0xC001], v.cram[0]), (1, 0x0E00));
        // And it runs on, a frame a frame.
        frame(&mut v);
        frame(&mut v);
    }
}
