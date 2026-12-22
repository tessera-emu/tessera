//! The PlayStation's memory map, as the CPU sees it, and the hardware on
//! it: RAM, the BIOS, the scratchpad, the interrupt controller, DMA, the
//! timers and the GTE.
//!
//! So far (docs/systems/psx/plan.md, steps 2 and 3): the BIOS starts and
//! boots discs, the GPU draws, the CD-ROM reads and the controller port
//! talks to a pad and memory cards. DMA finishes at once, and the sound
//! chip and MDEC answer without doing anything yet.
//!
//! **Timing.** Every read costs what ps1-tests' `cpu/access-time` measured
//! on hardware ([`Bus::read_cycles`]); the BIOS and expansion 1 follow the
//! memory control registers, by psx-spx's formula, which matches those
//! measurements. Writes cost nothing extra: the write queue isn't modeled.
//! Instruction fetches go through the 4 KB instruction cache.

use crate::cdrom::Cdrom;
use crate::gpu::Gpu;
use crate::mdec::Mdec;
use crate::sio::Sio;
use crate::spu::Spu;
use crate::gte::{Fine, Gte};
use tessera_cpu::mips::MipsBus;
use tessera_jit::mips::JitBus;

pub const RAM_SIZE: usize = 2 << 20;
pub const BIOS_SIZE: usize = 512 << 10;

/// Interrupt controller bits (I_STAT, I_MASK).
pub mod irq {
    pub const VBLANK: u32 = 1 << 0;
    pub const GPU: u32 = 1 << 1;
    pub const CDROM: u32 = 1 << 2;
    pub const DMA: u32 = 1 << 3;
    pub const TIMER0: u32 = 1 << 4;
    pub const CONTROLLER: u32 = 1 << 7;
    pub const SPU: u32 = 1 << 9;
}

/// The most bits a game may pack below a corner's word for it to be found
/// again (PGXP): Spyro packs 5.
const PACKED: u32 = 8;

/// The most pixels either way a game may slide a projected corner for it
/// to count as the same one (PGXP): Spyro's go about 5 in the middle
/// distance and 40 right by the camera.
const NUDGE: i32 = 64;

/// [`Bus::held`]'s slots, by word. Spyro takes in a few hundred corners
/// before storing them: with only the last 32 a quarter of its corners
/// were lost on the way; with 4,096 slots two still shared one often
/// enough that 7% of a scene's textured triangles lost a corner, and
/// showed as seams. 1.5 MB, kept only with PGXP on.
const HELD: usize = 1 << 16;
/// How many corners taken in since one was, at most, for its word to
/// still be marked as it: a few batches of a game's corners.
const HELD_SPAN: u32 = 4096;

fn held_slot(word: u32) -> usize {
    (word ^ word >> 15).wrapping_mul(0x9E37_79B1) as usize >> 16 & (HELD - 1)
}

/// CPU cycles in an NTSC frame: 263 lines of 3,413 GPU cycles, the GPU
/// clock being the CPU's times 11/7 (53.2224 MHz; ps1-tests' `timers`
/// measures a frame at about 571,270 CPU cycles on hardware). A PAL frame
/// is 314 lines of 3,406: see [`Bus::frame_length`].
pub const CYCLES_PER_FRAME: u32 = 263 * 3413 * 7 / 11;

/// Memory control registers at reset: expansion 1 and 2's bases, then the
/// delay/size registers for expansion 1, 3, the BIOS, the SPU, the CD-ROM
/// and expansion 2, then COM_DELAY.
const MEM_CONTROL_RESET: [u32; 9] = [
    0x1F00_0000,
    0x1F80_2000,
    0x0013_243F,
    0x0000_3022,
    0x0013_243F,
    0x2009_31E1,
    0x0002_0843,
    0x0007_0777,
    0x0003_1125,
];

/// One line of the instruction cache: four words, a tag (the physical
/// address above the 4 KB the cache covers) and a valid bit per word. Laid
/// out as the recompiler's blocks read it.
#[derive(Debug, Clone, Copy, Default)]
#[repr(C)]
struct CacheLine {
    tag: u32,
    valid: u8,
    data: [u32; 4],
}

const _: () = {
    let l = tessera_jit::mips::CACHE_LINE;
    assert!(size_of::<CacheLine>() == l.size as usize);
    assert!(std::mem::offset_of!(CacheLine, tag) == l.tag as usize);
    assert!(std::mem::offset_of!(CacheLine, valid) == l.valid as usize);
    assert!(std::mem::offset_of!(CacheLine, data) == l.data as usize);
};

/// Cache control (0xFFFE0130) bits.
mod cache {
    /// Stores while isolated reach the tags, not the data.
    pub const TAG_TEST: u32 = 1 << 2;
    /// Refill size: 0 for two words, else four.
    pub const REFILL: u32 = 3 << 8;
    /// The instruction cache is on.
    pub const ENABLE: u32 = 1 << 11;
}

/// What a read costs beyond the instruction's own cycle, for 8, 16 and
/// 32 bits, from a delay/size register and COM_DELAY (psx-spx's
/// "Memory Control"; DuckStation's `CalculateMemoryTiming`).
fn access_cycles(delay: u32, com: u32) -> [u32; 3] {
    let (com0, com2, com3) = ((com & 0xF) as i32, (com >> 8 & 0xF) as i32, (com >> 12 & 0xF) as i32);
    let (mut first, mut seq, mut min) = (0i32, 0i32, 0i32);
    if delay & 1 << 8 != 0 {
        first += com0 - 1;
        seq += com0 - 1;
    }
    if delay & 1 << 10 != 0 {
        first += com2;
        seq += com2;
    }
    if delay & 1 << 11 != 0 {
        min = com3;
    }
    if first < 6 {
        first += 1;
    }
    let read = (delay >> 4 & 0xF) as i32;
    first = (first + read + 2).max(min + 6);
    seq = (seq + read + 2).max(min + 2);
    let wide = delay & 1 << 12 != 0;
    let times = if wide { [first, first, first + seq] } else { [first, first + seq, first + 3 * seq] };
    times.map(|t| (t - 1) as u32)
}

/// The cost of a read from somewhere fixed, beyond the instruction's own
/// cycle: ps1-tests' measurements on hardware, rounded.
const RAM_READ: u32 = 4;
/// A store's time to reach RAM from the write queue, from the store's
/// cycle: a loop storing a variable and reading it back takes 5 cycles
/// more a turn on hardware than without the wait (ps1-tests'
/// `dma/chain-looping`, 16 against 11).
const RAM_WRITE: u32 = 8;
const IO_READ: u32 = 2;
const CDROM_READ: [u32; 3] = [7, 13, 25];
const SPU_READ: [u32; 3] = [17, 17, 38];
const EXP2_READ: [u32; 3] = [10, 25, 55];
const EXP3_READ: [u32; 3] = [5, 5, 9];

#[derive(Debug, Clone, Copy, Default)]
struct Timer {
    counter: u32,
    mode: u32,
    target: u32,
    /// System clock counts still to pass without counting, after a write
    /// or a reset at the target (see [`Bus::count`]).
    hold: u32,
}

#[derive(Debug, Clone, Copy, Default)]
struct DmaChannel {
    madr: u32,
    bcr: u32,
    chcr: u32,
}

pub struct Bus {
    pub ram: Box<[u8]>,
    bios: Box<[u8]>,
    pub scratchpad: [u8; 1024],
    pub gte: Gte,
    pub gpu: Gpu,
    /// With PGXP: for each word of RAM, the finer corner `SWC2` last stored
    /// there, with the word it stored. DMA hands it to the GPU with a word
    /// read from there that's still the same. Not the machine's: save
    /// states leave it out.
    pgxp: Option<Box<[Fine]>>,
    /// With PGXP: the finer corners lately taken into the CPU's registers,
    /// by `MFC2` or a load of a word the shadow knows, by their word, each
    /// with when it was taken (a count of them). A store of one of their
    /// words to RAM or the scratchpad marks it there, so a corner a game
    /// moves through the CPU into its draw list is still known (Spyro's);
    /// a store of any other word leaves the shadow as it was, which the
    /// word itself then no longer matches.
    held: Box<[(Fine, u32)]>,
    held_count: u32,
    /// Which of [`Bus::held`]'s slots were filled among the last
    /// [`HELD_SPAN`] corners, and the span before: every word stored is
    /// looked for, and nearly none is a corner, so this answers from the
    /// host's fastest cache.
    held_slots: Box<[[u64; HELD / 64]; 2]>,
    /// With PGXP, the finer corner each CPU register was last given by
    /// `LW` or `MFC2`, good while the register still holds its word. A
    /// store from the register marks RAM with it; `held` is for a word
    /// that got to another register first. By register, two corners on
    /// the same whole pixel aren't mixed up, as by their word they were
    /// (gaps between the far triangles of Spyro's sky).
    reg_fine: [Fine; 32],
    /// The corner last read out of the GTE (see [`Bus::packed`]).
    last_out: Fine,
    /// Where in the scratchpad the CPU has loaded corners from since it
    /// last stored a word, the last four, and how many (see
    /// [`Bus::nudged`]).
    corners_from: ([u32; 4], usize),
    /// PGXP's textures are drawn in perspective, so corners a game slides
    /// for flat ones stay where they were (see [`Bus::nudged`]).
    pub perspective: bool,
    /// With PGXP, the scratchpad's shadow, as RAM's: games build corners
    /// there and copy them on (Spyro).
    scratch_shadow: [Fine; 256],
    pub cdrom: Cdrom,
    pub sio: Sio,
    /// The serial port (SIO1, the link cable) with nothing plugged in:
    /// its mode, control, misc and baud registers as written (a word
    /// each pair, from 0x1F801058). WipEout reads the baud back and
    /// divides by it.
    link: [u32; 2],
    cdrom_line: bool,
    /// I_STAT and I_MASK.
    pub i_stat: u32,
    pub i_mask: u32,
    dma: [DmaChannel; 7],
    /// Cycles left of each channel's transfer, 0 when idle.
    dma_busy: [u32; 7],
    dpcr: u32,
    dicr: u32,
    timers: [Timer; 3],
    /// Timer 2's system clock / 8: cycles toward its next count.
    timer2_eighths: u32,
    /// GPU cycles (times 7, in CPU cycles times 11) toward timer 0's next
    /// dot.
    dot_ticks: u32,
    /// Memory control (0x1F801000 to 0x1F801023): the delays are used,
    /// the rest kept.
    mem_control: [u32; 9],
    /// Read costs for the BIOS and expansion 1, from `mem_control`.
    bios_read: [u32; 3],
    exp1_read: [u32; 3],
    ram_size: u32,
    cache_control: u32,
    icache: Box<[CacheLine; 256]>,
    /// Cycles the accesses since the CPU last asked have cost.
    pending: u32,
    /// Cycles the CPU has taken in this instruction so far.
    taken: u32,
    /// Cycles from this instruction's start until the write queue is
    /// empty (see [`Bus::queue_write`]).
    queue_left: u32,
    /// Cycles of this instruction the rest of the machine has already run
    /// (see [`Bus::stall`]).
    prepaid: u32,
    /// Which of the CPU's three turns between a GPU list's nodes is next
    /// (see [`Bus::run_list`]).
    list_turn: u32,
    /// The end of a GPU block transfer that's spent waiting for the GPU to
    /// take the words, when the CPU runs freely.
    gpu_slack: u32,

    /// Cycles the devices haven't been ticked for yet ([`Bus::tick`]).
    owed: u32,
    /// How many may pass before one of them could next do something the
    /// CPU would see ([`Bus::next_event`]).
    until_event: u32,
    /// Of this instruction's cycles, waits the devices haven't run yet
    /// ([`Bus::stall`]).
    stalled: u32,
    pub spu: Spu,
    pub mdec: Mdec,
    /// DMA channel 1 started before the MDEC had its pixels: it goes on
    /// when they come.
    mdec_out_waiting: bool,
    /// Cycles into the current frame, for VBlank.
    frame_cycles: u32,
    /// VBlanks so far, for [`crate::machine::Psx::run_frame`] to stop at.
    /// Not in save states: only ever compared with itself.
    pub vblanks: u64,
    /// The interlaced field being shown, which flips at each vblank.
    odd_field: bool,
    /// Whether it's HBlank and VBlank, the gates of timers 0 and 1.
    hblank: bool,
    vblank: bool,
    /// The BIOS's last POST code (expansion 2, 0x1F802041).
    pub post: u8,
    /// The first addresses nothing answers at, for finding what's missing.
    pub unmapped: Vec<u32>,
}

impl Bus {
    pub fn new(bios: &[u8]) -> Result<Self, String> {
        if bios.len() != BIOS_SIZE {
            return Err(format!("a PlayStation BIOS is 512 KB; this is {} bytes", bios.len()));
        }
        Ok(Self {
            ram: vec![0; RAM_SIZE].into_boxed_slice(),
            bios: bios.into(),
            scratchpad: [0; 1024],
            gte: Gte::new(),
            gpu: Gpu::new(),
            pgxp: None,
            held: Box::default(),
            held_count: 0,
            held_slots: Box::new([[0; HELD / 64]; 2]),
            reg_fine: [Fine::default(); 32],
            last_out: Fine::default(),
            corners_from: ([0; 4], 0),
            perspective: true,
            scratch_shadow: [Fine::default(); 256],
            cdrom: Cdrom::new(),
            sio: Sio::new(),
            link: [0, 0],
            cdrom_line: false,
            i_stat: 0,
            i_mask: 0,
            dma: [DmaChannel::default(); 7],
            dma_busy: [0; 7],
            dpcr: 0x0765_4321,
            dicr: 0,
            timers: [Timer::default(); 3],
            timer2_eighths: 0,
            dot_ticks: 0,
            mem_control: MEM_CONTROL_RESET,
            bios_read: access_cycles(MEM_CONTROL_RESET[4], MEM_CONTROL_RESET[8]),
            exp1_read: access_cycles(MEM_CONTROL_RESET[2], MEM_CONTROL_RESET[8]),
            ram_size: 0,
            cache_control: 0,
            icache: Box::new([CacheLine::default(); 256]),
            pending: 0,
            taken: 0,
            queue_left: 0,
            prepaid: 0,
            list_turn: 0,
            gpu_slack: 0,

            owed: 0,
            until_event: 1,
            stalled: 0,
            spu: Spu::new(),
            mdec: Mdec::new(),
            mdec_out_waiting: false,
            frame_cycles: 0,
            vblanks: 0,
            odd_field: false,
            hblank: true,
            vblank: true,
            post: 0,
            unmapped: Vec::new(),
        })
    }

    /// The video standard the GPU is set to (GP1(08h) bit 3): lines in a
    /// frame and GPU cycles in a line, 263 of 3,413 in NTSC, 314 of 3,406
    /// in PAL (psx-spx). Both on the same clock, so PAL runs at 49.76 Hz.
    fn standard(&self) -> (u32, u32) {
        if self.gpu.display_mode & 1 << 3 != 0 { (314, 3406) } else { (263, 3413) }
    }

    /// CPU cycles in a frame of the standard the GPU is set to.
    pub fn frame_length(&self) -> u32 {
        let (lines, width) = self.standard();
        lines * width * 7 / 11
    }

    /// The CPU's cycles to the next vblank, as far as the devices know:
    /// what's left of the frame, less what they're owed.
    pub fn to_vblank(&self) -> u32 {
        self.frame_length().saturating_sub(self.frame_cycles + self.owed)
    }

    /// Let `cycles` pass for the rest of the machine. They're owed, and
    /// paid when one of the devices could next do something the CPU would
    /// see ([`Bus::next_event`]: an interrupt, a transfer's end, an edge
    /// of a blank the timers follow) or when the CPU reaches a device's
    /// registers ([`Bus::catch_up`]). So an interrupt comes up at the end
    /// of the instruction it happens in, as the CPU sees it on hardware.
    /// (Ticking every device after every instruction took half the time;
    /// every 64 cycles, a quarter, with interrupts up to that late.)
    pub fn tick(&mut self, cycles: u32) {
        self.queue_left = self.queue_left.saturating_sub(cycles);
        self.taken = 0;
        self.stalled = 0;
        self.owed += cycles - std::mem::take(&mut self.prepaid).min(cycles);
        if self.owed >= self.until_event {
            self.catch_up();
        }
    }

    /// Pay the devices the cycles they're owed.
    pub fn catch_up(&mut self) {
        let cycles = std::mem::take(&mut self.owed);
        self.run_devices(cycles);
    }

    /// Run the devices `cycles`, stopping at each event to work out the
    /// next: so each happens on its own cycle, however the CPU's time
    /// comes in.
    fn run_devices(&mut self, mut cycles: u32) {
        while cycles >= self.until_event {
            let step = self.until_event;
            self.advance(step);
            cycles -= step;
            self.until_event = self.next_event();
        }
        if cycles > 0 {
            self.advance(cycles);
            self.until_event -= cycles;
        }
    }

    /// Cycles until one of the devices could next do something the CPU
    /// would see without asking it (an asked device is caught up first):
    /// raise an interrupt, end a transfer (which moves memory, or a GPU
    /// list's next node), or reach an edge of a blank, which the timers
    /// may count or wait for. Never later than that; earlier is only
    /// slower. What the CPU writes to the devices changes it, so it's
    /// worked out again after each write; reading changes nothing that
    /// decides when they act.
    fn next_event(&self) -> u32 {
        let mut next = self.to_next_edge();
        for &busy in &self.dma_busy {
            if busy > 0 {
                next = next.min(busy);
            }
        }
        next = next.min(self.cdrom.next_event()).min(self.sio.next_event()).min(self.spu.next_event());
        for n in 0..3 {
            next = next.min(self.timer_event(n));
        }
        next.max(1)
    }

    /// Cycles until timer `n` could raise its interrupt, counting as it
    /// counts now: it changes how only at a blank's edge, or when written.
    fn timer_event(&self, n: usize) -> u32 {
        let t = &self.timers[n];
        if t.mode & 3 << 4 == 0 || !self.counting(n) {
            return u32::MAX;
        }
        let Some(counts) = counts_to_irq(t.counter, t.target, t.mode) else { return u32::MAX };
        let source = t.mode >> 8 & 3;
        match n {
            0 if source & 1 != 0 => (7 * self.dot_divider() * counts).saturating_sub(self.dot_ticks).div_ceil(11),
            // HBlanks, at the edges.
            1 if source & 1 != 0 => u32::MAX,
            2 if source & 2 != 0 => (8 * counts).saturating_sub(self.timer2_eighths),
            _ => t.hold + counts,
        }
    }

    /// The GPU's dots are this many of its cycles wide, by the display
    /// mode.
    fn dot_divider(&self) -> u32 {
        let m = self.gpu.display_mode;
        if m & 1 << 6 != 0 { 7 } else { [10, 8, 5, 4][m as usize & 3] }
    }

    fn advance(&mut self, cycles: u32) {
        // The GPU's drawing time passes, with a linked list's nodes.
        if self.dma_busy[2] > 0 && self.dma[2].chcr >> 9 & 3 == 2 {
            self.run_list(cycles);
        } else {
            self.gpu.advance(cycles);
        }
        for n in 0..7 {
            if self.dma_busy[n] > 0 && !(n == 2 && self.dma[2].chcr >> 9 & 3 == 2) {
                self.dma_busy[n] = self.dma_busy[n].saturating_sub(cycles);
                if self.dma_busy[n] == 0 {
                    self.dma_finish(n);
                }
            }
        }
        self.cdrom.tick(cycles);
        self.cdrom_irq();
        if !self.cdrom.audio.is_empty() {
            self.spu.cd.extend(self.cdrom.audio.drain(..));
        }
        if self.sio.tick(cycles) {
            self.i_stat |= irq::CONTROLLER;
        }
        if self.spu.tick(cycles) {
            self.i_stat |= irq::SPU;
        }
        // The frame, its blanks and the timers, in pieces that end at the
        // blanks' edges, so the timers' sync modes see them where they are.
        let mut left = cycles;
        while left > 0 {
            let step = left.min(self.to_next_edge());
            left -= step;
            // Each timer's other source: the dot clock (the GPU's, 11/7
            // the CPU's, over the dot's width), HBlank (counted at its
            // start, below), or the system clock / 8.
            let divider = self.dot_divider();
            self.dot_ticks += step * 11;
            let dots = self.dot_ticks / (7 * divider);
            self.dot_ticks %= 7 * divider;
            self.timer2_eighths += step;
            let eighths = self.timer2_eighths / 8;
            self.timer2_eighths %= 8;
            for n in 0..3 {
                if self.counting(n) {
                    let source = self.timers[n].mode >> 8 & 3;
                    let counts = match n {
                        0 if source & 1 != 0 => dots,
                        1 if source & 1 != 0 => 0,
                        2 if source & 2 != 0 => eighths,
                        _ => step,
                    };
                    self.count(n, counts);
                }
            }
            self.frame_cycles += step;
            let length = self.frame_length();
            if self.frame_cycles >= length {
                self.frame_cycles -= length;
                self.odd_field = !self.odd_field;
                self.gpu.field = self.odd_field;
                self.vblanks += 1;
                self.gte.frame = self.vblanks as u32;
                self.i_stat |= irq::VBLANK;
            }
            let (hblank, vblank) = self.blanks();
            if hblank != self.hblank {
                self.hblank = hblank;
                self.gate(0, hblank);
                if hblank && self.timers[1].mode & 1 << 8 != 0 && self.counting(1) {
                    self.count(1, 1);
                }
            }
            if vblank != self.vblank {
                self.vblank = vblank;
                self.gate(1, vblank);
            }
        }
    }

    /// HBlank in a line, in GPU cycles: outside the display's horizontal
    /// range (GP1(06h)), from its end to its start in the next line. The
    /// reset range if it's empty.
    fn hblank_range(&self, width: u32) -> (u32, u32) {
        let h = self.gpu.ranges().0;
        let (x1, x2) = (h & 0xFFF, (h >> 12 & 0xFFF).min(width));
        if x1 < x2 { (x1, x2) } else { (0x200, 0xC00) }
    }

    /// Lines of VBlank at a frame's start (a frame here starts with it):
    /// those outside the vertical range (GP1(07h)).
    fn vblank_lines(&self, lines: u32) -> u32 {
        let v = self.gpu.ranges().1;
        let shown = (v >> 10 & 0x3FF).saturating_sub(v & 0x3FF);
        if shown == 0 || shown >= lines { lines - 240 } else { lines - shown }
    }

    /// Whether it's HBlank, and VBlank, now.
    fn blanks(&self) -> (bool, bool) {
        let (lines, width) = self.standard();
        let tick = self.frame_cycles * 11 / 7;
        let (x1, x2) = self.hblank_range(width);
        let at = tick % width;
        (at < x1 || at >= x2, tick / width < self.vblank_lines(lines))
    }

    /// CPU cycles to the next edge of HBlank (VBlank's are at a line's
    /// start), or to the frame's end.
    fn to_next_edge(&self) -> u32 {
        let width = self.standard().1;
        let (x1, x2) = self.hblank_range(width);
        let tick = self.frame_cycles * 11 / 7;
        let at = tick % width;
        let edge = [x1, x2, width].into_iter().filter(|&e| e > at).min().unwrap_or(width);
        let cycle = ((tick - at + edge) * 7).div_ceil(11);
        cycle.saturating_sub(self.frame_cycles).min(self.frame_length() - self.frame_cycles).max(1)
    }

    /// Whether timer `n` counts now, by its sync mode (bits 0-2) and its
    /// gate, HBlank for timer 0 and VBlank for 1 (psx-spx): mode 0 pauses
    /// in the gate, 1 runs (reset at the gate), 2 runs only in it, 3 waits
    /// for it once. Timer 2 stops in modes 0 and 3.
    fn counting(&self, n: usize) -> bool {
        let mode = self.timers[n].mode;
        if mode & 1 == 0 {
            return true;
        }
        let gate = [self.hblank, self.vblank, false][n];
        match (n, mode >> 1 & 3) {
            (2, sync) => sync == 1 || sync == 2,
            (_, 0) => !gate,
            (_, 1) => true,
            (_, 2) => gate,
            _ => false,
        }
    }

    /// Timer `n`'s gate coming on or going off: modes 1 and 2 reset the
    /// counter as it comes on, mode 2 as it goes too (hardware reads 0
    /// outside it, in ps1-tests' `timers`), and mode 3 runs free from then.
    fn gate(&mut self, n: usize, on: bool) {
        let t = &mut self.timers[n];
        if t.mode & 1 == 0 {
            return;
        }
        match (t.mode >> 1 & 3, on) {
            (1, true) | (2, _) => t.counter = 0,
            (3, true) => t.mode &= !1,
            _ => {}
        }
    }

    /// Timer `n` on by `counts`, as psx-spx's "Reset and Wrap" has it: up
    /// to the target and then 0 (bit 3), or to FFFFh and then 0, setting
    /// the flags (and maybe the interrupt) as it reaches either. After the
    /// target, 0 lasts two cycles (ps1-tests' `timers` reads it twice as
    /// often as the others, counting the system clock); after FFFFh, one.
    /// A counter set above the target goes on to FFFFh first.
    fn count(&mut self, n: usize, counts: u32) {
        let t = &mut self.timers[n];
        let (mut left, target) = (counts, t.target);
        let mut fire = false;
        while left > 0 {
            if t.hold > 0 {
                let held = left.min(t.hold);
                t.hold -= held;
                left -= held;
                continue;
            }
            let at_target = t.mode & 1 << 3 != 0 && t.counter <= target;
            let end = if at_target { target } else { 0xFFFF };
            let before = t.counter;
            let wraps = left > end - before;
            if wraps {
                t.counter = end;
                left -= end - before + 1;
            } else {
                t.counter += left;
                left = 0;
            }
            if before < target && t.counter >= target {
                t.mode |= 1 << 11;
                fire |= t.mode & 1 << 4 != 0;
            }
            if t.counter == 0xFFFF && before < 0xFFFF {
                t.mode |= 1 << 12;
                fire |= t.mode & 1 << 5 != 0;
            }
            if wraps {
                t.counter = 0;
                t.hold = u32::from(at_target && counts_cycles(n, t.mode));
            }
        }
        if fire {
            self.i_stat |= irq::TIMER0 << n;
        }
    }

    fn missing(&mut self, addr: u32) {
        if self.unmapped.len() < 64 && !self.unmapped.contains(&addr) {
            self.unmapped.push(addr);
        }
    }

    // --- Reads and writes, by physical address ---------------------------

    /// What a read of `size` bytes at `phys` costs beyond the instruction's
    /// own cycle.
    pub fn read_cycles(&self, phys: u32, size: u32) -> u32 {
        let width = (size / 2).min(2) as usize;
        match phys {
            0x0000_0000..0x0080_0000 => RAM_READ,
            0x1F00_0000..0x1F80_0000 => self.exp1_read[width],
            0x1F80_0000..0x1F80_0400 => 0,
            0x1F80_1800..0x1F80_1810 => CDROM_READ[width],
            0x1F80_1C00..0x1F80_2000 => SPU_READ[width],
            0x1F80_1000..0x1F80_2000 => IO_READ,
            0x1F80_2000..0x1F80_4000 => EXP2_READ[width],
            0x1FA0_0000..0x1FC0_0000 => EXP3_READ[width],
            0x1FC0_0000..0x1FC8_0000 => self.bios_read[width],
            _ => 0,
        }
    }

    fn read(&mut self, addr: u32, size: u32) -> u32 {
        let phys = physical(addr);
        if !(0x1F80_0000..0x1F80_0400).contains(&phys) && phys != 0xFFFE_0130 {
            self.drain_queue();
        }
        self.pending += self.read_cycles(phys, size);
        self.read_value(phys, size)
    }

    /// Cycles into this instruction: its own first one, and what it has
    /// cost since.
    fn now(&self) -> u32 {
        1 + self.taken + self.pending
    }

    /// A read waits for the stores in the write queue to reach memory
    /// (psx-spx: a read of a location just written flushes the queue, as
    /// does any access through KSEG1; here every read does, which is the
    /// same with one store in it, the usual case).
    fn drain_queue(&mut self) {
        let wait = self.queue_left.saturating_sub(self.now());
        self.queue_left = 0;
        self.stall(wait);
        self.wait_for_dma();
    }

    /// The CPU waits `cycles` in the middle of an instruction. If the
    /// wait reaches the devices' next event, the rest of the machine runs
    /// them now, so what it reads next is as it is after the wait (a
    /// timer, a DMA channel finishing), and not again when the
    /// instruction's cycles are paid ([`Bus::tick`]). Short of it, nothing
    /// the CPU could see happens meanwhile, unless it asks a device, which
    /// runs them first ([`Bus::run_stalls`]); else they're paid with the
    /// instruction's. Most waits, for the write queue, are a few cycles.
    fn stall(&mut self, cycles: u32) {
        if cycles == 0 {
            return;
        }
        let at = self.owed + (self.taken + self.pending).saturating_sub(self.prepaid);
        self.pending += cycles;
        self.stalled += cycles;
        if at + cycles < self.until_event {
            return;
        }
        self.catch_up();
        self.run_stalls();
    }

    /// Run the devices through this instruction's waits so far, as they
    /// were run when each came.
    fn run_stalls(&mut self) {
        let cycles = std::mem::take(&mut self.stalled);
        self.run_devices(cycles);
        self.prepaid += cycles;
    }

    /// While a DMA transfer runs block by block, the CPU waits for it at
    /// a read of RAM or a register (psx-spx's "CPU Operation during DMA";
    /// it runs from the cache and the scratchpad). The GPU, CD-ROM and SPU
    /// take blocks as fast as they come, so here it waits for the whole
    /// transfer; the MDEC's come as it decodes, and a chopped transfer
    /// leaves the CPU its windows, so those don't wait.
    fn wait_for_dma(&mut self) {
        if self.dma_busy.iter().all(|&b| b == 0) {
            return;
        }
        // As the devices are once paid what they're owed and the waits so
        // far: a transfer's end is an event, so none ends in those.
        let wait = (2..7)
            .filter(|&n| self.dma_busy[n] > 0 && self.dma[n].chcr >> 9 & 3 == 1)
            .map(|n| {
                let left = self.dma_busy[n].saturating_sub(self.owed + self.stalled);
                if n == 2 { left.saturating_sub(self.gpu_slack) } else { left }
            })
            .max();
        self.stall(wait.unwrap_or(0));
    }

    /// The CPU waits `cycles` while a DMA transfer has the bus. The write
    /// queue can't reach RAM meanwhile either: what it holds waits too.
    /// (`dma/chain-looping`'s CPU work, beside a list that loops, takes
    /// 25,664 timer ticks so, as on hardware's 25,632; without, the queue
    /// emptied in the waits and it took 24,048.)
    fn hold_bus(&mut self, cycles: u32) {
        if self.queue_left > self.now() {
            self.queue_left += cycles;
        }
        self.pending += cycles;
    }

    /// A store to RAM goes into the write queue, four deep, and the CPU
    /// goes on unless it's full. Each takes [`RAM_WRITE`] cycles to reach
    /// RAM, one after another.
    fn queue_write(&mut self) {
        let left = self.queue_left.saturating_sub(self.now());
        self.stall(left.saturating_sub(3 * RAM_WRITE));
        let now = self.now();
        self.queue_left = self.queue_left.max(now) + RAM_WRITE;
    }

    fn read_value(&mut self, phys: u32, size: u32) -> u32 {
        if (0x1F80_1000..0x1F80_2000).contains(&phys) {
            self.catch_up();
            self.run_stalls();
        }
        match phys {
            0x0000_0000..0x0080_0000 => le(&self.ram, phys as usize & (RAM_SIZE - 1), size),
            0x1F00_0000..0x1F80_0000 | 0x1FA0_0000..0x1FC0_0000 => 0xFFFF_FFFF >> (32 - 8 * size),
            0x1F80_0000..0x1F80_0400 => le(&self.scratchpad, phys as usize & 0x3FF, size),
            0x1F80_1800..0x1F80_1804 => (0..size).fold(0, |v, i| v | (self.cdrom.read(phys + i) as u32) << (8 * i)),
            0x1F80_1000..0x1F80_2000 => {
                let word = self.io_read(phys & !3);
                word >> (8 * (phys & 3)) & (0xFFFF_FFFF >> (32 - 8 * size))
            }
            0x1F80_2000..0x1F80_4000 => 0,
            0x1FC0_0000..0x1FC8_0000 => le(&self.bios, phys as usize & (BIOS_SIZE - 1), size),
            0xFFFE_0130 => self.cache_control,
            _ => {
                self.missing(phys);
                0
            }
        }
    }

    fn write(&mut self, addr: u32, size: u32, value: u32) {
        let phys = physical(addr);
        if (0xA000_0000..0xC000_0000).contains(&addr) {
            self.drain_queue();
        }
        if phys < 0x0080_0000 {
            self.queue_write();
        }
        if (0x1F80_1000..0x1F80_2000).contains(&phys) {
            self.catch_up();
            self.run_stalls();
        }
        match phys {
            0x0000_0000..0x0080_0000 => set_le(&mut self.ram, phys as usize & (RAM_SIZE - 1), size, value),
            0x1F80_0000..0x1F80_0400 => set_le(&mut self.scratchpad, phys as usize & 0x3FF, size, value),
            0x1F80_1800..0x1F80_1804 => {
                for i in 0..size {
                    self.cdrom.write(phys + i, (value >> (8 * i)) as u8);
                }
                self.cdrom_irq();
            }
            0x1F80_1000..0x1F80_2000 => {
                let shift = 8 * (phys & 3);
                self.io_write(phys & !3, size, value << shift, shift);
            }
            0x1F80_2041 => self.post = value as u8,
            0x1F00_0000..0x1F80_0000 | 0x1F80_2000..0x1F80_4000 | 0x1FC0_0000..0x1FC8_0000 => {}
            0xFFFE_0130 => self.cache_control = value,
            _ => self.missing(phys),
        }
        if (0x1F80_1000..0x1F80_2000).contains(&phys) {
            self.until_event = self.next_event();
        }
    }

    fn io_read(&mut self, reg: u32) -> u32 {
        match reg {
            0x1F80_1000..=0x1F80_1020 => self.mem_control[(reg as usize - 0x1F80_1000) / 4],
            0x1F80_1040..=0x1F80_104C => {
                let at = reg - 0x1F80_1040;
                self.sio.read(at) as u32 | (self.sio.read(at + 2) as u32) << 16
            }
            // Nothing received; status: ready to send, all sent.
            0x1F80_1050 => 0,
            0x1F80_1054 => 0x5,
            0x1F80_1058 | 0x1F80_105C => self.link[(reg as usize - 0x1F80_1058) / 4],
            0x1F80_1060 => self.ram_size,
            0x1F80_1070 => self.i_stat,
            0x1F80_1074 => self.i_mask,
            0x1F80_1080..=0x1F80_10EF => {
                let ch = &self.dma[(reg as usize - 0x1F80_1080) / 16];
                match reg & 0xF {
                    0 => ch.madr,
                    4 => ch.bcr,
                    8 => ch.chcr,
                    _ => 0,
                }
            }
            0x1F80_10F0 => self.dpcr,
            0x1F80_10F4 => self.dicr_value(),
            0x1F80_1100..=0x1F80_112F => {
                let t = &mut self.timers[(reg as usize - 0x1F80_1100) / 16];
                match reg & 0xF {
                    0 => t.counter,
                    4 => {
                        // Reading the mode clears the reached flags.
                        let m = t.mode;
                        t.mode &= !(3 << 11);
                        m
                    }
                    8 => t.target,
                    _ => 0,
                }
            }
            // CD-ROM: the index, the parameter FIFO empty and not full.
            0x1F80_1804..=0x1F80_180C => 0,
            0x1F80_1810 => self.gpu.read(),
            0x1F80_1814 => self.gpu.status(self.gpustat_bit31(), self.odd_field),
            0x1F80_1820 => self.mdec.read(),
            0x1F80_1824 => self.mdec.status(),
            0x1F80_1C00..=0x1F80_1FFC => {
                let i = (reg as usize - 0x1F80_1C00) / 2;
                let lo = self.spu.read(i);
                let hi = self.spu.read(i + 1);
                lo as u32 | (hi as u32) << 16
            }
            _ => {
                self.missing(reg);
                0
            }
        }
    }

    /// `value` is already shifted to its place in the word; `shift` says
    /// where, for 8- and 16-bit writes.
    fn io_write(&mut self, reg: u32, size: u32, value: u32, shift: u32) {
        let mask = (0xFFFF_FFFFu32 >> (32 - 8 * size)) << shift;
        let merge = |old: u32| (old & !mask) | (value & mask);
        match reg {
            0x1F80_1000..=0x1F80_1020 => {
                let r = &mut self.mem_control[(reg as usize - 0x1F80_1000) / 4];
                *r = merge(*r);
                self.bios_read = access_cycles(self.mem_control[4], self.mem_control[8]);
                self.exp1_read = access_cycles(self.mem_control[2], self.mem_control[8]);
            }
            0x1F80_1040..=0x1F80_104C => {
                let at = reg - 0x1F80_1040;
                if mask & 0xFFFF != 0 {
                    self.sio.write(at, value as u16);
                }
                if mask & 0xFFFF_0000 != 0 {
                    self.sio.write(at + 2, (value >> 16) as u16);
                }
            }
            // Control's acknowledge and reset bits (4 and 6) don't stay.
            0x1F80_1058 => self.link[0] = merge(self.link[0]) & !(0x50 << 16),
            0x1F80_105C => self.link[1] = merge(self.link[1]),
            0x1F80_1050 | 0x1F80_1054 => {}
            0x1F80_1060 => self.ram_size = merge(self.ram_size),
            // Writing I_STAT acknowledges: zeros clear.
            0x1F80_1070 => self.i_stat &= value | !mask,
            0x1F80_1074 => self.i_mask = merge(self.i_mask) & 0x7FF,
            0x1F80_1080..=0x1F80_10EF => {
                let n = (reg as usize - 0x1F80_1080) / 16;
                let ch = &mut self.dma[n];
                match reg & 0xF {
                    0 => ch.madr = merge(ch.madr) & 0xFF_FFFF,
                    4 => ch.bcr = merge(ch.bcr),
                    8 => {
                        // The OTC's control has only its start bits; it
                        // always counts back (psx-spx, ps1-tests'
                        // `dma/otc-test`).
                        ch.chcr = if n == 6 { merge(ch.chcr) & 0x5100_0000 | 2 } else { merge(ch.chcr) & 0x7177_0703 };
                        self.dma_maybe_start(n);
                    }
                    _ => {}
                }
            }
            0x1F80_10F0 => {
                // A channel waiting for its enable here starts as it comes.
                let before = self.dpcr;
                self.dpcr = merge(self.dpcr);
                for n in 0..7 {
                    if self.dpcr & !before & 8 << (4 * n) != 0 {
                        self.dma_maybe_start(n);
                    }
                }
            }
            0x1F80_10F4 => {
                let v = merge(self.dicr);
                // Flags (24 to 30) clear where ones are written, in the
                // bytes written: a byte written to the enables leaves them
                // be (Blade's movie player writes so mid-movie).
                let flags = self.dicr & 0x7F00_0000 & !(value & mask & 0x7F00_0000);
                let before = self.dicr_value() >> 31;
                self.dicr = (v & 0x00FF_803F) | flags;
                // Turning on the master enable with a flag up raises the
                // interrupt then (Quake II's loader waits on that).
                if before == 0 && self.dicr_value() >> 31 != 0 {
                    self.i_stat |= irq::DMA;
                }
            }
            0x1F80_1100..=0x1F80_112F => {
                let n = (reg as usize - 0x1F80_1100) / 16;
                let t = &mut self.timers[n];
                match reg & 0xF {
                    // Either write holds the counter for two cycles (psx-
                    // spx), at the value written or at 0: a count of the
                    // system clock.
                    0 => {
                        t.counter = merge(t.counter) & 0xFFFF;
                        t.hold = u32::from(counts_cycles(n, t.mode));
                    }
                    4 => {
                        // Writing the mode resets the counter.
                        t.mode = (merge(t.mode) & 0x3FF) | 1 << 10;
                        t.counter = 0;
                        t.hold = u32::from(counts_cycles(n, t.mode));
                    }
                    8 => t.target = merge(t.target) & 0xFFFF,
                    _ => {}
                }
            }
            0x1F80_1804..=0x1F80_180C => {}
            0x1F80_1810 => self.gp0(value),
            0x1F80_1814 => self.gpu.gp1(value),
            0x1F80_1820 => {
                self.mdec.write(value);
                self.mdec_out_retry();
            }
            0x1F80_1824 => self.mdec.set_control(value),
            0x1F80_1C00..=0x1F80_1FFC => {
                let i = (reg as usize - 0x1F80_1C00) / 2;
                if mask & 0xFFFF != 0 {
                    self.spu.write(i, value as u16);
                }
                if mask & 0xFFFF_0000 != 0 {
                    self.spu.write(i + 1, (value >> 16) as u16);
                }
            }
            _ => self.missing(reg),
        }
    }

    /// The CD-ROM's interrupt, on its rising edge.
    fn cdrom_irq(&mut self) {
        let up = self.cdrom.irq();
        if up && !self.cdrom_line {
            self.i_stat |= irq::CDROM;
        }
        self.cdrom_line = up;
    }

    /// A word for GP0 from the CPU, with the finer corner it holds as that
    /// word, else one the GTE just projected as it (PGXP).
    fn gp0(&mut self, word: u32) {
        let fine = self.held_as(word).or_else(|| self.gte.recent(word));
        self.gp0_fine(word, fine);
    }

    /// With PGXP, the finer corner RAM's or the scratchpad's shadow keeps
    /// for the word at `addr`.
    fn shadow_at(&self, addr: u32) -> Option<Fine> {
        let shadow = self.pgxp.as_ref()?;
        match physical(addr) {
            p @ 0..0x80_0000 => Some(shadow[(p as usize & (RAM_SIZE - 1)) / 4]),
            p @ 0x1F80_0000..0x1F80_0400 => Some(self.scratch_shadow[(p as usize & 0x3FF) / 4]),
            _ => None,
        }
    }

    fn set_shadow(&mut self, addr: u32, f: Fine) {
        let Some(shadow) = &mut self.pgxp else { return };
        match physical(addr) {
            p @ 0..0x80_0000 => shadow[(p as usize & (RAM_SIZE - 1)) / 4] = f,
            p @ 0x1F80_0000..0x1F80_0400 => self.scratch_shadow[(p as usize & 0x3FF) / 4] = f,
            _ => {}
        }
    }

    /// With PGXP, the finer corner the CPU's register `reg` holds as
    /// `value`: loaded so, or loaded packed (see [`Bus::packed`]) and
    /// shifted back.
    fn own(&self, reg: usize, value: u32) -> Option<Fine> {
        let own = self.reg_fine[reg];
        if own.z == 0 || reg == 0 {
            return None;
        }
        let holds = own.word == value || (1..=PACKED).any(|n| (own.word as i32 >> n) as u32 == value);
        holds.then_some(Fine { word: value, ..own })
    }

    /// With PGXP, the corner last read out of the GTE, if `value` is its
    /// word shifted up to make room for flags. Spyro the Dragon keeps its
    /// distant ground so, with which edges of the screen each corner is
    /// past. Lost there, a corner was found again by its word alone, and
    /// where two shared a whole pixel a triangle got the wrong one's
    /// place: a wedge opened in the ground.
    fn packed(&self, value: u32) -> Option<Fine> {
        let f = self.last_out;
        (f.z != 0 && (1..=PACKED).any(|n| f.word << n == value >> n << n)).then_some(Fine { word: value, ..f })
    }

    /// With PGXP, the finer corner at `addr` if the CPU is about to store
    /// it back moved by a few pixels: it stays where it was projected. A
    /// game may slide a corner to hide what flat textures do (Spyro the
    /// Dragon moves the middle of each patch of wall and ground toward
    /// where a flat texture has it, as the patch nears the distance it's
    /// swapped for a coarser one). In perspective there's nothing to hide,
    /// and the slide itself swelled the texture; with flat textures it's
    /// right, and left alone.
    ///
    /// Only in the scratchpad, where a game works things out: RAM's
    /// polygon lists are written over every frame, and a 2D corner there
    /// could land near the 3D one before it. And only a corner loaded from
    /// there with no word stored since, as a slide is worked out: Ape
    /// Escape and Crash Bandicoot 2 write their next corner over the last,
    /// which taken for a slide tore their walls.
    fn nudged(&self, addr: u32, value: u32) -> Option<Fine> {
        let p @ 0x1F80_0000..0x1F80_0400 = physical(addr) else { return None };
        let (from, n) = &self.corners_from;
        if !self.perspective || !from[..(*n).min(4)].contains(&p) {
            return None;
        }
        let f = self.shadow_at(addr)?;
        let was = le(&self.scratchpad, p as usize & 0x3FF, 4);
        let near = |shift: u32| ((value >> shift) as i16 as i32 - (was >> shift) as i16 as i32).abs() <= NUDGE;
        (f.z != 0 && f.word == was && value != was && near(0) && near(16)).then_some(Fine { word: value, ..f })
    }

    /// With PGXP, a finer corner the CPU now holds in a register.
    fn hold(&mut self, f: Fine) {
        self.held_count = self.held_count.wrapping_add(1);
        if self.held_count.is_multiple_of(HELD_SPAN) {
            self.held_slots[1] = std::mem::replace(&mut self.held_slots[0], [0; HELD / 64]);
        }
        let slot = held_slot(f.word);
        self.held_slots[0][slot / 64] |= 1 << (slot % 64);
        self.held[slot] = (f, self.held_count);
    }

    /// The finer corner the CPU most recently took in as `word`, if it was
    /// among the last [`HELD_SPAN`].
    fn held_as(&self, word: u32) -> Option<Fine> {
        self.pgxp.as_ref()?;
        let slot = held_slot(word);
        if (self.held_slots[0][slot / 64] | self.held_slots[1][slot / 64]) & 1 << (slot % 64) == 0 {
            return None;
        }
        let (f, at) = self.held[slot];
        (f.word == word && f.z != 0 && self.held_count.wrapping_sub(at) < HELD_SPAN).then_some(f)
    }

    /// A word DMA read from RAM at `addr` for GP0, with the finer corner
    /// `SWC2` left there if the word is still the one it stored, else one
    /// the GTE just projected as it (PGXP). A shadow entry never written
    /// has no depth.
    fn gp0_from(&mut self, addr: u32, word: u32) {
        let Some(shadow) = &self.pgxp else {
            return self.gp0_fine(word, None);
        };
        let f = shadow[(addr as usize & (RAM_SIZE - 1)) / 4];
        let fine = (f.word == word && f.z != 0).then_some(f);
        self.gp0_fine(word, fine);
    }

    fn gp0_fine(&mut self, word: u32, fine: Option<Fine>) {
        let before = self.gpu.irq;
        self.gpu.gp0_fine(word, fine);
        if self.gpu.irq && !before {
            self.i_stat |= irq::GPU;
        }
    }

    /// PGXP on or off: the GTE keeps where it projects corners, finer than
    /// whole pixels, and RAM's shadow keeps where `SWC2` stores them, for
    /// the GPU to hand the hardware renderer. The machine runs the same.
    pub fn set_pgxp(&mut self, on: bool) {
        self.gte.set_pgxp(on);
        self.gpu.pgxp = on;
        if on != self.pgxp.is_some() {
            self.pgxp = on.then(|| vec![Fine::default(); RAM_SIZE / 4].into_boxed_slice());
            self.held = if on { vec![(Fine::default(), 0); HELD].into_boxed_slice() } else { Box::default() };
        }
    }

    // --- DMA ---------------------------------------------------------------

    /// GPUSTAT's bit 31: interlaced, 1 in the odd field from line 23 (the
    /// frame here starts at the vblank) to the next vblank; else the
    /// line's parity. OpenBIOS's shell counts fields by it. It changes
    /// only at a line's start, an event.
    fn gpustat_bit31(&self) -> bool {
        let line = self.frame_cycles * 11 / 7 / self.standard().1;
        let interlaced = self.gpu.display_mode & 1 << 5 != 0;
        if interlaced { self.odd_field && line >= 23 } else { line & 1 != 0 }
    }

    /// DICR as read: bit 31 is up with a bus error (bit 15), or with the
    /// master enable (bit 23) and any channel's flag up, whatever the
    /// channels' enables now are (Mednafen and DuckStation agree; psx-spx's
    /// "flags AND enables" isn't what games see). The enables only decide
    /// whether a transfer's end raises its flag. Tenchu's startup turns
    /// the enables off with old flags still up, and re-enabling the CD-ROM
    /// channel must not then call its handler for a sector never sent.
    fn dicr_value(&self) -> u32 {
        let master = self.dicr & 1 << 15 != 0
            || (self.dicr & 1 << 23 != 0 && self.dicr & 0x7F00_0000 != 0);
        self.dicr | (master as u32) << 31
    }

    /// Run a channel that's been started: its data moves at once (a GPU
    /// linked list's node by node, in [`Bus::run_list`]) and it ends when
    /// the time it takes has passed.
    fn dma_maybe_start(&mut self, n: usize) {
        let ch = self.dma[n];
        let sync = ch.chcr >> 9 & 3;
        let enabled = ch.chcr & 1 << 24 != 0;
        // Only the OTC waits for the start bit when the device's request
        // doesn't start it: a GPU transfer in sync mode 0 runs without it
        // on hardware (ps1-tests' `dma/chopping`), the OTC doesn't
        // (`dma/otc-test`). And nothing starts while DPCR has the channel
        // off (`dma/dpcr`).
        let triggered = sync != 0 || ch.chcr & 1 << 28 != 0 || n != 6;
        let allowed = self.dpcr & 8 << (4 * n) != 0;
        if !enabled || !triggered || !allowed || self.dma_busy[n] > 0 {
            if !enabled {
                // Stopped by hand: no end, no interrupt.
                self.dma_busy[n] = 0;
                self.mdec_out_waiting &= n != 1;
            }
            return;
        }
        self.dma[n].chcr &= !(1 << 28);
        if (n, sync) == (2, 2) {
            self.start_list();
            return;
        }
        let step: u32 = if ch.chcr & 2 != 0 { 4u32.wrapping_neg() } else { 4 };
        let words = match sync {
            0 => match ch.bcr & 0xFFFF {
                0 => 0x1_0000,
                w => w,
            },
            1 => (ch.bcr & 0xFFFF) * (ch.bcr >> 16),
            _ => 0,
        };
        let mut addr = ch.madr & 0x1F_FFFC;
        // What the transfer takes, a word a cycle: it ends, and raises its
        // interrupt, that much later (in `tick`), though the data moves
        // now. Ending at once confused games' interrupt handlers (Army Men
        // left a flag up that blocked every DMA interrupt after it).
        let cost = words;
        match (n, sync) {
            // OTC: an empty ordering table, each entry pointing at the one
            // before, the last marking the end.
            (6, _) => {
                for i in 0..words {
                    let value = if i + 1 == words { 0x00FF_FFFF } else { addr.wrapping_sub(4) & 0x1F_FFFF };
                    set_le(&mut self.ram, addr as usize, 4, value);
                    addr = addr.wrapping_sub(4) & 0x1F_FFFC;
                }
            }

            (0, _) => {
                for _ in 0..words {
                    let word = le(&self.ram, addr as usize, 4);
                    self.mdec.write(word);
                    addr = addr.wrapping_add(step) & 0x1F_FFFC;
                }
                self.mdec_out_retry();
            }
            // Out of the MDEC: waits until it has all the words asked for.
            (1, _) => {
                if self.mdec.output.len() < words as usize {
                    self.mdec_out_waiting = true;
                    return;
                }
                self.mdec_out_waiting = false;
                for _ in 0..words {
                    let word = self.mdec.read();
                    set_le(&mut self.ram, addr as usize, 4, word);
                    addr = addr.wrapping_add(step) & 0x1F_FFFC;
                }
            }
            (4, _) => {
                for _ in 0..words {
                    if ch.chcr & 1 != 0 {
                        let word = le(&self.ram, addr as usize, 4);
                        self.spu.dma_write(word);
                    } else {
                        let word = self.spu.dma_read();
                        set_le(&mut self.ram, addr as usize, 4, word);
                    }
                    addr = addr.wrapping_add(step) & 0x1F_FFFC;
                }
            }
            (3, _) => {
                for _ in 0..words {
                    let word = self.cdrom.dma_word();
                    set_le(&mut self.ram, addr as usize, 4, word);
                    addr = addr.wrapping_add(step) & 0x1F_FFFC;
                }
            }
            (2, _) => {
                for _ in 0..words {
                    if ch.chcr & 1 != 0 {
                        let word = le(&self.ram, addr as usize, 4);
                        self.gp0_from(addr, word);
                    } else {
                        let word = self.gpu.read();
                        set_le(&mut self.ram, addr as usize, 4, word);
                    }
                    addr = addr.wrapping_add(step) & 0x1F_FFFC;
                }
            }
            // Other transfers: to RAM gives zeros, from RAM is dropped.
            _ => {
                if ch.chcr & 1 == 0 {
                    for _ in 0..words {
                        set_le(&mut self.ram, addr as usize, 4, 0);
                        addr = addr.wrapping_add(step) & 0x1F_FFFC;
                    }
                }
            }
        }
        // What it takes, by channel (psx-spx's "DMA Transfer Rates"): a
        // word a cycle and one more every 16 (DRAM's row loads), the SPU
        // 4 1/8, the CD-ROM as its memory timing says (24 with the BIOS's,
        // 40 with most games'); and 10 more a block, which fits ps1-tests'
        // `dma/chopping` to 1% where the GPU keeps up.
        let blocks = if sync == 1 { ch.bcr >> 16 } else { 0 };
        let mut cost = match n {
            3 => words * access_cycles(self.mem_control[6], self.mem_control[8])[2],
            4 => words * 33 / 8,
            _ => cost * 17 / 16,
        } + blocks * 10;
        // Chopping: the CPU runs a window of cycles after each window of
        // words; each costs 6 more, and a window of 1 cycle is 7
        // (`dma/chopping`, to 2%).
        let chopped = sync == 0 && ch.chcr & 1 << 8 != 0;
        if chopped {
            let (dma_window, cpu_window) = (1 << (ch.chcr >> 16 & 7), 1 << (ch.chcr >> 20 & 7));
            cost += words.div_ceil(dma_window) * (cpu_window + 6);
        }
        // To the GPU, the transfer ends no sooner than it takes the last
        // command (one waits in its FIFO); from it, once it's read the
        // pixels out. In blocks, the CPU runs while the DMA waits for it.
        if n == 2 {
            let gpu = if ch.chcr & 1 != 0 { self.gpu.queued() } else { self.gpu.busy() };
            self.gpu_slack = if sync == 1 { gpu.saturating_sub(cost) } else { 0 };
            cost = cost.max(gpu);
        }
        // In bursts the CPU waits for the transfer, as on hardware; block
        // by block (on the device's requests), or chopped, it runs between
        // them.
        if sync == 1 || chopped {
            self.dma_busy[n] = cost.max(1);
        } else {
            self.hold_bus(cost);
            self.dma_finish(n);
        }
    }

    /// A GPU linked list starting: its nodes go to GP0 now, up to
    /// [`LIST_AT_ONCE`] of them, and it ends when the time they take has
    /// passed. A node's header and words take a cycle each (and one more
    /// every 16 words), the CPU waiting; then the CPU runs for 2, 2 and 1
    /// cycles by turns before the next (psx-spx: the CPU runs between
    /// nodes). That's 37.5% of the time for empty nodes, as
    /// `dma/chain-looping` measures on hardware (37.4%).
    ///
    /// Sending the nodes as the list starts is early for the later ones,
    /// but walking them as time passes let the BIOS's shell rewrite the
    /// primitives at the end of its last list before the walk got there,
    /// and the list ran off into memory (the game never started): the walk
    /// on hardware is faster than this, or the CPU slower beside it, by
    /// more than is known.
    ///
    /// A node waits until the GPU has started on everything before it (its
    /// FIFO holds one command), the CPU running meanwhile.
    fn start_list(&mut self) {
        let (mut waited, mut time) = (0, 0);
        self.gpu_slack = 0;
        for _ in 0..LIST_AT_ONCE {
            time = time.max(self.gpu.queued());
            self.gpu.idle_until(time);
            let cost = self.list_node();
            waited += cost;
            time += cost + self.list_gap();
            if self.dma[2].madr & 0x80_0000 != 0 {
                self.hold_bus(waited);
                self.dma_busy[2] = time;
                return;
            }
        }
        // Longer than that, it may loop: node by node from here.
        self.hold_bus(waited);
        self.dma_busy[2] = 1;
    }

    /// A GPU linked list as `cycles` pass: it ends when its last node's
    /// time is over, or (one longer than [`LIST_AT_ONCE`] nodes) goes on a
    /// node at a time, as [`Bus::start_list`] times them. A list that
    /// loops runs until it's stopped.
    fn run_list(&mut self, cycles: u32) {
        let mut left = cycles;
        while left >= self.dma_busy[2] {
            left -= self.dma_busy[2];
            self.gpu.advance(self.dma_busy[2]);
            if self.dma[2].madr & 0x80_0000 != 0 {
                self.dma_busy[2] = 0;
                self.dma_finish(2);
                self.gpu.advance(left);
                return;
            }
            let wait = self.gpu.queued();
            if wait > 0 {
                self.dma_busy[2] = wait;
                continue;
            }
            let cost = self.list_node();
            self.hold_bus(cost);
            self.dma_busy[2] = cost + self.list_gap();
        }
        self.dma_busy[2] -= left;
        self.gpu.advance(left);
    }

    /// The node at MADR: its words to GP0, and MADR to the next, as on
    /// hardware. What it takes, the CPU waiting.
    fn list_node(&mut self) -> u32 {
        let addr = self.dma[2].madr & 0x1F_FFFC;
        let header = le(&self.ram, addr as usize, 4);
        let words = header >> 24;
        for i in 1..=words {
            let at = (addr + 4 * i) & (RAM_SIZE as u32 - 4);
            let word = le(&self.ram, at as usize, 4);
            self.gp0_from(at, word);
        }
        self.dma[2].madr = header & 0xFF_FFFF;
        1 + words + words / 16
    }

    /// The CPU's turn after a list's node: 2, 2 and 1 cycles by turns.
    fn list_gap(&mut self) -> u32 {
        self.list_turn = (self.list_turn + 1) % 3;
        if self.list_turn == 2 { 1 } else { 2 }
    }

    fn mdec_out_retry(&mut self) {
        if self.mdec_out_waiting {
            self.dma_maybe_start(1);
        }
    }

    /// A transfer's end: the channel stops and may raise its interrupt.
    fn dma_finish(&mut self, n: usize) {
        self.dma[n].chcr &= !(1 << 24 | 1 << 28);
        if self.dicr & 1 << (16 + n) != 0 {
            let before = self.dicr_value() >> 31;
            self.dicr |= 1 << (24 + n);
            if before == 0 && self.dicr_value() >> 31 != 0 {
                self.i_stat |= irq::DMA;
            }
        }
    }
}

/// The most nodes of a GPU linked list sent as it starts (see
/// [`Bus::start_list`]): more than an ordering table has.
const LIST_AT_ONCE: u32 = 4096;

/// How many counts until a timer at `counter` raises its interrupt, as
/// [`Bus::count`] counts: reaching the target from below (mode bit 4) or
/// FFFFh (bit 5), going on to 0 after the target (bit 3) or after FFFFh.
/// `None` if it never will.
fn counts_to_irq(counter: u32, target: u32, mode: u32) -> Option<u32> {
    let (mut at, mut counts) = (counter, 0);
    // This lap, and the next from 0.
    for _ in 0..2 {
        let end = if mode & 1 << 3 != 0 && at <= target { target } else { 0xFFFF };
        let mut first = None;
        if mode & 1 << 4 != 0 && at < target {
            first = Some(target - at);
        }
        if mode & 1 << 5 != 0 && end == 0xFFFF && at < 0xFFFF {
            first = Some(first.map_or(0xFFFF - at, |f: u32| f.min(0xFFFF - at)));
        }
        if let Some(f) = first {
            return Some(counts + f);
        }
        counts += end - at + 1;
        at = 0;
    }
    None
}

/// Whether timer `n`, in this mode, counts the system clock (rather than
/// the dot clock, HBlank or the system clock / 8).
fn counts_cycles(n: usize, mode: u32) -> bool {
    match n {
        2 => mode & 2 << 8 == 0,
        _ => mode & 1 << 8 == 0,
    }
}

/// KUSEG, KSEG0 and KSEG1 all reach the same 512 MB; KSEG2 is itself.
fn physical(addr: u32) -> u32 {
    if addr >= 0xC000_0000 { addr } else { addr & 0x1FFF_FFFF }
}

fn le(mem: &[u8], at: usize, size: u32) -> u32 {
    let mut v = 0;
    for i in 0..size as usize {
        v |= (mem[at + i] as u32) << (8 * i);
    }
    v
}

fn set_le(mem: &mut [u8], at: usize, size: u32, value: u32) {
    for i in 0..size as usize {
        mem[at + i] = (value >> (8 * i)) as u8;
    }
}

impl Bus {
    /// An instruction fetch through the cache: KUSEG and KSEG0 are cached
    /// while it's on, KSEG1 never. A miss fills the line from the missed
    /// word to its end (or to the end of a two-word half, as cache control
    /// asks). A fill from RAM costs 3 cycles plus one a word (Mednafen;
    /// a single word costs RAM's read time, as uncached); from the BIOS,
    /// a word's read time for each.
    fn fetch_word(&mut self, addr: u32) -> u32 {
        if addr >= 0xA000_0000 || self.cache_control & cache::ENABLE == 0 {
            return self.read(addr, 4);
        }
        let phys = physical(addr);
        let (index, word) = ((addr >> 4 & 0xFF) as usize, (addr >> 2 & 3) as usize);
        let tag = phys >> 12;
        let line = self.icache[index];
        if line.tag == tag && line.valid & 1 << word != 0 {
            return line.data[word];
        }
        self.drain_queue();
        let end = if self.cache_control & cache::REFILL == 0 { (word / 2 + 1) * 2 } else { 4 };
        let base = phys & !0xF;
        let mut line = if line.tag == tag { line } else { CacheLine { tag, ..CacheLine::default() } };
        for w in word..end {
            line.data[w] = self.read_value(base + 4 * w as u32, 4);
            line.valid |= 1 << w;
        }
        let words = (end - word) as u32;
        self.pending += if phys < 0x0080_0000 { 3 + words } else { self.read_cycles(phys, 4) * words };
        self.icache[index] = line;
        line.data[word]
    }
}

impl MipsBus for Bus {
    fn fetch(&mut self, addr: u32) -> u32 {
        self.fetch_word(addr)
    }
    fn cache_store(&mut self, addr: u32, value: u32) {
        if self.cache_control & cache::ENABLE == 0 {
            return;
        }
        let line = &mut self.icache[(addr >> 4 & 0xFF) as usize];
        if self.cache_control & cache::TAG_TEST != 0 {
            line.tag = physical(addr) >> 12;
            line.valid = value as u8 & 0xF;
        } else {
            line.data[(addr >> 2 & 3) as usize] = value;
        }
    }
    fn take_cycles(&mut self) -> u32 {
        self.taken += self.pending;
        std::mem::take(&mut self.pending)
    }

    fn load8(&mut self, addr: u32) -> u8 {
        self.read(addr, 1) as u8
    }
    fn load16(&mut self, addr: u32) -> u16 {
        self.read(addr, 2) as u16
    }
    fn load32(&mut self, addr: u32) -> u32 {
        self.load32_to(addr, 0)
    }
    fn load32_to(&mut self, addr: u32, reg: usize) -> u32 {
        let value = self.read(addr, 4);
        if self.pgxp.is_some() {
            JitBus::word_loaded(self, addr, value, reg);
        }
        value
    }
    fn store8(&mut self, addr: u32, value: u8) {
        self.write(addr, 1, value as u32)
    }
    fn store16(&mut self, addr: u32, value: u16) {
        self.write(addr, 2, value as u32)
    }
    fn store32(&mut self, addr: u32, value: u32) {
        self.store32_from(addr, value, 0)
    }
    fn store32_from(&mut self, addr: u32, value: u32, reg: usize) {
        if self.pgxp.is_some() {
            JitBus::word_stored(self, addr, value, reg);
        }
        self.write(addr, 4, value);
    }
    fn interrupts(&mut self) -> u8 {
        (self.i_stat & self.i_mask != 0) as u8
    }
    fn cop2_data(&mut self, reg: u32) -> u32 {
        self.cop2_data_to(reg, 0)
    }
    fn cop2_data_to(&mut self, cop_reg: u32, reg: usize) -> u32 {
        if self.pgxp.is_some() {
            self.reg_fine[reg] = Fine::default();
            if let Some(f) = self.gte.fine(cop_reg) {
                self.last_out = f;
                self.hold(f);
                self.reg_fine[reg] = f;
            }
        }
        self.gte.read_data(cop_reg)
    }
    fn set_cop2_data(&mut self, reg: u32, value: u32) {
        self.gte.write_data(reg, value)
    }
    fn set_cop2_data_from(&mut self, cop_reg: u32, value: u32, reg: usize) {
        self.gte.write_data(cop_reg, value);
        if self.pgxp.is_some() {
            self.gte.set_fine(cop_reg, self.own(reg, value));
        }
    }
    fn load_cop2(&mut self, cop_reg: u32, addr: u32) {
        let value = self.read(addr, 4);
        self.gte.write_data(cop_reg, value);
        if let Some(f) = self.shadow_at(addr) {
            self.gte.set_fine(cop_reg, (f.word == value && f.z != 0).then_some(f));
        }
    }
    fn store_cop2(&mut self, reg: u32, addr: u32, value: u32) {
        self.write(addr, 4, value);
        self.corners_from.1 = 0;
        if let Some(fine) = self.gte.fine(reg) {
            self.set_shadow(addr, fine);
        }
    }
    fn cop2_control(&mut self, reg: u32) -> u32 {
        self.gte.read_control(reg)
    }
    fn set_cop2_control(&mut self, reg: u32, value: u32) {
        self.gte.write_control(reg, value)
    }
    fn cop2_command(&mut self, command: u32) -> u32 {
        self.gte.command(command);
        Gte::command_cycles(command)
    }
}

/// What the recompiler asks of the bus (`tessera_jit::mips`).
impl JitBus for Bus {
    /// With PGXP, blocks say which words they load and store, to
    /// follow corners through it.
    fn follows_words(&self) -> bool {
        self.pgxp.is_some()
    }
    fn word_loaded(&mut self, addr: u32, value: u32, reg: usize) {
        self.reg_fine[reg] = Fine::default();
        if let Some(f) = self.shadow_at(addr)
            && f.word == value
            && f.z != 0
        {
            self.hold(f);
            self.reg_fine[reg] = f;
            if let p @ 0x1F80_0000..0x1F80_0400 = physical(addr) {
                self.corners_from.0[self.corners_from.1 % 4] = p;
                self.corners_from.1 += 1;
            }
        }
    }
    fn word_stored(&mut self, addr: u32, value: u32, reg: usize) {
        // The word there now matters, for a corner a game slides.
        let fine = self
            .own(reg, value)
            .or_else(|| self.packed(value))
            .or_else(|| self.held_as(value))
            .or_else(|| self.nudged(addr, value));
        self.corners_from.1 = 0;
        if let Some(f) = fine {
            self.set_shadow(addr, f);
        }
    }

    fn cycles_to_catch_up(&self) -> u32 {
        self.until_event.saturating_sub(self.owed) + self.prepaid
    }
    fn tick(&mut self, cycles: u32) {
        Bus::tick(self, cycles)
    }
    fn code_word(&self, addr: u32) -> Option<u32> {
        if addr >= 0xA000_0000 || self.cache_control & cache::ENABLE == 0 {
            return None;
        }
        let phys = physical(addr);
        let line = &self.icache[(addr >> 4 & 0xFF) as usize];
        let word = (addr >> 2 & 3) as usize;
        if line.tag == phys >> 12 && line.valid & 1 << word != 0 {
            return Some(line.data[word]);
        }
        match phys {
            0x0000_0000..0x0080_0000 => Some(le(&self.ram, phys as usize & (RAM_SIZE - 1), 4)),
            0x1FC0_0000..0x1FC8_0000 => Some(le(&self.bios, phys as usize & (BIOS_SIZE - 1), 4)),
            _ => None,
        }
    }
    fn rom_word(&self, addr: u32) -> Option<u32> {
        (0xBFC0_0000..0xBFC8_0000).contains(&addr).then(|| le(&self.bios, addr as usize & (BIOS_SIZE - 1), 4))
    }
    fn rom_fetch_cycles(&self) -> u32 {
        self.bios_read[2]
    }
    fn cache_on(&self) -> bool {
        self.cache_control & cache::ENABLE != 0
    }
    fn icache(&mut self) -> *mut u8 {
        self.icache.as_mut_ptr() as *mut u8
    }

    const RAM_READ: u32 = RAM_READ;
    const RAM_WRITE: u32 = RAM_WRITE;
    const RAM_MASK: u32 = RAM_SIZE as u32 - 1;

    fn memory(&mut self) -> (*mut u8, *mut u8) {
        (self.ram.as_mut_ptr(), self.scratchpad.as_mut_ptr())
    }
    fn write_queue(&mut self) -> &mut u32 {
        &mut self.queue_left
    }
    fn dma_idle(&self) -> bool {
        self.dma_busy.iter().all(|&b| b == 0)
    }
    fn give_back_cycles(&mut self, cycles: u32) {
        self.pending += cycles;
    }
    fn steady(&self, addr: u32, size: u32) -> Option<(u32, u32)> {
        let phys = physical(addr);
        // A register's bytes, as `read_value` takes them from its word.
        let part = |word: u32| word >> (8 * (phys & 3)) & (u32::MAX >> (32 - 8 * size));
        let reg = phys & !3;
        // The devices are `owed` cycles behind the bus: nothing happens
        // to them before the next event but the GPU's drawing.
        let value = match reg {
            0x0000_0000..0x0080_0000 => le(&self.ram, phys as usize & (RAM_SIZE - 1), size),
            0x1F80_0000..0x1F80_0400 => le(&self.scratchpad, phys as usize & 0x3FF, size),
            // Interrupts are raised at events.
            0x1F80_1070 => part(self.i_stat),
            0x1F80_1074 => part(self.i_mask),
            // Only a transfer, or a write, changes them.
            0x1F80_1080..=0x1F80_10EF => {
                let ch = &self.dma[(reg as usize - 0x1F80_1080) / 16];
                part([ch.madr, ch.bcr, ch.chcr, 0][(reg as usize & 0xF) / 4])
            }
            0x1F80_10F0 => part(self.dpcr),
            0x1F80_10F4 => part(self.dicr_value()),
            0x1F80_1044 => part(self.sio.status() as u32),
            0x1F80_1814 => {
                let (status, stays) = self.gpu.status_after(self.owed, self.gpustat_bit31(), self.odd_field);
                return Some((part(status), stays));
            }
            _ => return None,
        };
        Some((value, u32::MAX))
    }
}

crate::state::fields!(CacheLine { tag, valid, data });
crate::state::fields!(Timer { counter, mode, target, hold });
crate::state::fields!(DmaChannel { madr, bcr, chcr });
// Not the BIOS (the player's), nor what's only for debugging.
crate::state::fields!(Bus {
    scratchpad, gte, gpu, cdrom, sio, link, cdrom_line, i_stat, i_mask, dma, dma_busy, dpcr, dicr, timers,
    timer2_eighths, dot_ticks, mem_control, bios_read, exp1_read, ram_size, cache_control, icache, pending, spu, mdec,
    mdec_out_waiting, frame_cycles, odd_field, owed, hblank, vblank, taken, queue_left, list_turn,
    gpu_slack, until_event,
});

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_pal_frame_is_314_lines_at_49_76_hz() {
        let mut bus = Bus::new(&vec![0; BIOS_SIZE]).unwrap();
        assert_eq!(bus.frame_length(), CYCLES_PER_FRAME);
        bus.gpu.gp1(0x0800_0008); // PAL
        let hz = 33_868_800.0 / bus.frame_length() as f64;
        assert!((49.75..49.78).contains(&hz), "{hz}");
        let vblank = |bus: &mut Bus| bus.read_value(0x1F80_1070, 4) & irq::VBLANK != 0;
        bus.tick(CYCLES_PER_FRAME + 1000);
        assert!(!vblank(&mut bus), "an NTSC frame's time isn't enough");
        bus.tick(bus.frame_length() - CYCLES_PER_FRAME);
        assert!(vblank(&mut bus));
    }

    #[test]
    fn the_link_port_keeps_its_settings_with_nothing_plugged_in() {
        let mut bus = Bus::new(&vec![0; BIOS_SIZE]).unwrap();
        // WipEout's serial library divides by the baud it reads back.
        bus.write(0x1F80_105E, 2, 0x00DC);
        bus.write(0x1F80_1058, 2, 0x004E);
        bus.write(0x1F80_105A, 2, 0x0050); // acknowledge, reset: not kept
        assert_eq!(bus.read_value(0x1F80_105E, 2), 0x00DC);
        assert_eq!(bus.read_value(0x1F80_1058, 4), 0x004E);
        assert_eq!(bus.read_value(0x1F80_1054, 4) & 5, 5, "ready to send, all sent");
    }

    #[test]
    fn timer1_counts_every_line_s_hblank() {
        let mut bus = Bus::new(&vec![0; BIOS_SIZE]).unwrap();
        bus.write(0x1F80_1114, 4, 1 << 8); // HBlank source, no sync
        for step in [1, 7, 64, 1000] {
            bus.write(0x1F80_1110, 4, 0);
            let mut left = CYCLES_PER_FRAME;
            while left > 0 {
                let n = left.min(step);
                bus.tick(n);
                left -= n;
            }
            assert_eq!(bus.read_value(0x1F80_1110, 4), 263, "in steps of {step}");
        }
    }

    #[test]
    fn dicr_bit_31_follows_any_flag_under_the_master_enable() {
        let mut bus = Bus::new(&vec![0; BIOS_SIZE]).unwrap();
        let dicr = |bus: &mut Bus| bus.read_value(0x1F80_10F4, 4);
        let dma_irq = |bus: &mut Bus| bus.read_value(0x1F80_1070, 4) & irq::DMA != 0;
        let ack = |bus: &mut Bus| bus.write(0x1F80_1070, 4, !irq::DMA);
        // A channel's end raises its flag only while its enable is on.
        bus.write(0x1F80_10F4, 4, 1 << 23 | 1 << 19);
        bus.dma_finish(2);
        assert_eq!(dicr(&mut bus), 1 << 23 | 1 << 19);
        bus.dma_finish(3);
        assert_eq!(dicr(&mut bus), 1 << 31 | 1 << 27 | 1 << 23 | 1 << 19);
        assert!(dma_irq(&mut bus));
        ack(&mut bus);
        // Enables off (Tenchu's startup): the flag stays, bit 31 drops.
        bus.write(0x1F80_10F4, 4, 0);
        assert_eq!(dicr(&mut bus), 1 << 27);
        // The master enable back on, with another channel's enable: the
        // flag up raises the interrupt again, though channel 3's is off.
        bus.write(0x1F80_10F4, 4, 1 << 23 | 1 << 20);
        assert_eq!(dicr(&mut bus) >> 31, 1);
        assert!(dma_irq(&mut bus));
        ack(&mut bus);
        // Its handler clears the flag; channel 3's enable then raises
        // nothing.
        bus.write(0x1F80_10F4, 4, 1 << 27 | 1 << 23 | 1 << 20);
        bus.write(0x1F80_10F4, 4, 1 << 23 | 1 << 20 | 1 << 19);
        assert_eq!(dicr(&mut bus), 1 << 23 | 1 << 20 | 1 << 19);
        assert!(!dma_irq(&mut bus));
    }

    #[test]
    fn the_bios_reads_as_hardware_measures() {
        // 7, 13 and 25 cycles for 8, 16 and 32 bits (ps1-tests), the
        // instruction's own cycle included.
        assert_eq!(access_cycles(MEM_CONTROL_RESET[4], MEM_CONTROL_RESET[8]), [6, 12, 24]);
    }

    #[test]
    fn pgxp_follows_a_corner_through_the_cpu_into_ram() {
        let mut bus = Bus::new(&vec![0; BIOS_SIZE]).unwrap();
        bus.set_pgxp(true);
        let f = Fine { word: 0x0040_0020, x: 32 << 16 | 0x8000, y: 64 << 16, z: 4096 };
        bus.gte.data[14] = f.word;
        bus.gte.fine[2] = Some(f);
        // MFC2 out of SXY2, through the scratchpad, then into RAM.
        assert_eq!(bus.cop2_data(14), f.word);
        bus.store32(0x1F80_0010, f.word);
        assert_eq!(bus.load32(0x1F80_0010), f.word);
        bus.store32(0x8001_0000, f.word);
        assert_eq!(bus.shadow_at(0x8001_0000), Some(f));
        // Another word stored there isn't the corner.
        bus.store32(0x8001_0004, 0x1234_5678);
        assert_ne!(bus.shadow_at(0x8001_0004).map(|s| s.word), Some(0x1234_5678));
    }

    #[test]
    fn pgxp_follows_a_corner_back_into_the_gte() {
        let mut bus = Bus::new(&vec![0; BIOS_SIZE]).unwrap();
        bus.set_pgxp(true);
        // Two corners on one pixel, told apart by where they're kept.
        let far = Fine { word: 0x0040_0020, x: 32 << 16 | 0x8000, y: 64 << 16, z: 9000 };
        let near = Fine { x: 32 << 16, z: 5000, ..far };
        for (addr, f) in [(0x8001_0000, far), (0x1F80_0010, near)] {
            bus.write(addr, 4, f.word);
            bus.set_shadow(addr, f);
        }
        bus.load_cop2(12, 0x8001_0000);
        bus.load_cop2(13, 0x1F80_0010);
        for (reg, f) in [(12, far), (13, near)] {
            let at = 0x8002_0000 + 4 * reg;
            bus.store_cop2(reg, at, f.word);
            assert_eq!(bus.shadow_at(at), Some(f));
        }
        // Through a CPU register, and pushed onto the FIFO.
        bus.load32_to(0x8001_0000, 4);
        bus.set_cop2_data_from(15, far.word, 4);
        assert_eq!([12, 13, 14].map(|r| bus.gte.fine(r)), [Some(near), None, Some(far)]);
        // A word that's no corner leaves none, even of the same value.
        bus.set_cop2_data_from(14, far.word, 9);
        assert_eq!(bus.gte.fine(14), None);
    }

    #[test]
    fn pgxp_tells_apart_two_corners_on_a_pixel_that_were_packed() {
        let mut bus = Bus::new(&vec![0; BIOS_SIZE]).unwrap();
        bus.set_pgxp(true);
        let far = Fine { word: 0x0054_015B, x: 347 << 16, y: 84 << 16, z: 9000 };
        let near = Fine { x: far.x + 0xC000, z: 5000, ..far };
        // Each out of the GTE, and into the scratchpad shifted up five
        // bits with flags below.
        for (n, f) in [near, far].into_iter().enumerate() {
            bus.gte.data[14] = f.word;
            bus.gte.fine[2] = Some(f);
            bus.cop2_data_to(14, 4);
            bus.store32_from(0x1F80_0000 + 4 * n as u32, f.word << 5 | 9, 2);
        }
        // Loaded, shifted back in the register, and into a polygon.
        for (n, f) in [near, far].into_iter().enumerate() {
            let packed = bus.load32_to(0x1F80_0000 + 4 * n as u32, 5);
            let at = 0x8001_0000 + 4 * n as u32;
            bus.store32_from(at, (packed as i32 >> 5) as u32, 5);
            assert_eq!(bus.shadow_at(at), Some(f));
        }
    }

    #[test]
    fn pgxp_keeps_a_corner_the_game_slides_where_it_was_projected() {
        let mut bus = Bus::new(&vec![0; BIOS_SIZE]).unwrap();
        bus.set_pgxp(true);
        let f = Fine { word: 0x0040_0020, x: 32 << 16 | 0x8000, y: 64 << 16, z: 4096 };
        for addr in [0x1F80_0040, 0x1F80_0050, 0x8001_0000] {
            bus.write(addr, 4, f.word);
            bus.set_shadow(addr, f);
        }
        // Another corner written over it, that wasn't loaded first, or not
        // since another store.
        for loaded in [false, true] {
            if loaded {
                bus.load32(0x1F80_0040);
                bus.store32(0x1F80_0060, 1);
            }
            bus.store32(0x1F80_0040, 0x003C_001C);
            assert_eq!(bus.shadow_at(0x1F80_0040), Some(f));
            bus.write(0x1F80_0040, 4, f.word);
        }
        // Loaded, with its neighbors, and up and left a few pixels.
        bus.load32(0x1F80_0040);
        bus.load32(0x1F80_0050);
        bus.store32(0x1F80_0040, 0x003C_001C);
        assert_eq!(bus.shadow_at(0x1F80_0040), Some(Fine { word: 0x003C_001C, ..f }));
        // Too far to be the same corner; and RAM's lists are written over
        // with others.
        bus.load32(0x1F80_0050);
        bus.store32(0x1F80_0050, 0x0040_0100);
        assert_eq!(bus.shadow_at(0x1F80_0050), Some(f));
        bus.load32(0x8001_0000);
        bus.store32(0x8001_0000, 0x003C_001C);
        assert_eq!(bus.shadow_at(0x8001_0000), Some(f));
        // With flat textures the slide is right.
        bus.perspective = false;
        bus.write(0x1F80_0040, 4, f.word);
        bus.set_shadow(0x1F80_0040, f);
        bus.load32(0x1F80_0040);
        bus.held.fill((Fine::default(), 0));
        bus.store32(0x1F80_0040, 0x003C_001C);
        assert_eq!(bus.shadow_at(0x1F80_0040), Some(f));
    }

    #[test]
    fn interlaced_gpustat_tells_the_fields_apart() {
        let mut bus = Bus::new(&vec![0; BIOS_SIZE]).unwrap();
        let stat = |bus: &mut Bus| bus.read_value(0x1F80_1814, 4) >> 13;
        assert_eq!(stat(&mut bus) & 1, 1, "bit 13 is 1 while not interlaced");
        bus.gpu.gp1(0x0800_0027); // 640x480, interlaced
        // In the middle of each field bits 31 and 13 differ, and the
        // fields alternate (OpenBIOS's shell waits for both).
        let mut seen = Vec::new();
        for _ in 0..2 {
            bus.tick(CYCLES_PER_FRAME / 2);
            let s = stat(&mut bus);
            assert_ne!(s >> 18 & 1, s & 1);
            seen.push(s & 1);
            bus.tick(CYCLES_PER_FRAME / 2);
        }
        assert_ne!(seen[0], seen[1]);
    }

    #[test]
    fn cached_code_costs_nothing_after_its_first_fetch() {
        let mut bus = Bus::new(&vec![0; BIOS_SIZE]).unwrap();
        bus.cache_control = cache::ENABLE | 1 << 8;
        set_le(&mut bus.ram, 0x104, 4, 0x1234_5678);
        // A miss at word 1 fills words 1 to 3: 3 cycles and one a word.
        assert_eq!(bus.fetch(0x8000_0104), 0x1234_5678);
        assert_eq!(bus.take_cycles(), 3 + 3);
        assert_eq!(bus.fetch(0x8000_0104), 0x1234_5678);
        assert_eq!(bus.fetch(0x8000_010C), 0);
        assert_eq!(bus.take_cycles(), 0);
        // Word 0 wasn't filled: a miss there refills the whole line. KSEG1
        // never caches.
        bus.fetch(0x8000_0100);
        assert_eq!(bus.take_cycles(), 3 + 4);
        bus.fetch(0xA000_0104);
        assert_eq!(bus.take_cycles(), RAM_READ);
        // Isolated stores in tag mode clear the line, as the BIOS does.
        bus.cache_control |= cache::TAG_TEST;
        bus.cache_store(0x100, 0);
        bus.cache_control &= !cache::TAG_TEST;
        bus.fetch(0x8000_0104);
        assert_eq!(bus.take_cycles(), 3 + 3);
    }
}
