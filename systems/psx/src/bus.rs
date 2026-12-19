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
use crate::gte::Gte;
use tessera_cpu::mips::MipsBus;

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

/// CPU cycles in an NTSC frame: 263 lines of 3,413 GPU cycles, the GPU
/// clock being the CPU's times 11/7 (53.2224 MHz; ps1-tests' `timers`
/// measures a frame at about 571,270 CPU cycles on hardware). A PAL frame
/// is 314 lines of 3,406: see [`Bus::frame_length`].
/// The most cycles the devices are owed before they're ticked: about two
/// microseconds, an instruction or a few dozen.
const TICK_BATCH: u32 = 64;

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
/// address above the 4 KB the cache covers) and a valid bit per word.
#[derive(Debug, Clone, Copy, Default)]
struct CacheLine {
    tag: u32,
    valid: u8,
    data: [u32; 4],
}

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
    pub cdrom: Cdrom,
    pub sio: Sio,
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
    /// Cycles the devices haven't been ticked for yet ([`Bus::tick`]).
    owed: u32,
    pub spu: Spu,
    pub mdec: Mdec,
    /// DMA channel 1 started before the MDEC had its pixels: it goes on
    /// when they come.
    mdec_out_waiting: bool,
    /// Cycles into the current frame, for VBlank.
    frame_cycles: u32,
    /// The interlaced field being shown, which flips at each vblank.
    odd_field: bool,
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
            cdrom: Cdrom::new(),
            sio: Sio::new(),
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
            owed: 0,
            spu: Spu::new(),
            mdec: Mdec::new(),
            mdec_out_waiting: false,
            frame_cycles: 0,
            odd_field: false,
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

    /// Let `cycles` pass for the rest of the machine. They're owed and paid
    /// in batches of [`TICK_BATCH`], or at once when the CPU reaches a
    /// device's registers ([`Bus::catch_up`]): ticking every device after
    /// every instruction took half the time. A device's interrupt can come
    /// up to a batch late.
    pub fn tick(&mut self, cycles: u32) {
        self.owed += cycles;
        if self.owed >= TICK_BATCH {
            self.catch_up();
        }
    }

    /// Pay the devices the cycles they're owed.
    pub fn catch_up(&mut self) {
        let cycles = std::mem::take(&mut self.owed);
        if cycles > 0 {
            self.advance(cycles);
        }
    }

    fn advance(&mut self, cycles: u32) {
        for n in 0..7 {
            if self.dma_busy[n] > 0 {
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
        let (lines, width) = self.standard();
        let line = |c: u32| c * 11 / 7 / width;
        let before = line(self.frame_cycles);
        self.frame_cycles += cycles;
        let mut hblanks = line(self.frame_cycles).saturating_sub(before);
        let length = self.frame_length();
        if self.frame_cycles >= length {
            self.frame_cycles -= length;
            self.odd_field = !self.odd_field;
            self.i_stat |= irq::VBLANK;
            hblanks = (line(self.frame_cycles) + lines).saturating_sub(before);
        }
        // The dot clock: the GPU's (11/7 the CPU's) over the dot's width.
        let m = self.gpu.display_mode;
        let divider = if m & 1 << 6 != 0 { 7 } else { [10, 8, 5, 4][m as usize & 3] };
        self.dot_ticks += cycles * 11;
        let dots = self.dot_ticks / (7 * divider);
        self.dot_ticks %= 7 * divider;
        for (n, t) in self.timers.iter_mut().enumerate() {
            // Each timer's other source: the dot clock, HBlank, or the
            // system clock / 8. Sync modes aren't modeled yet.
            let counts = match n {
                0 if t.mode & 1 << 8 != 0 => dots,
                1 if t.mode & 1 << 8 != 0 => hblanks,
                2 if t.mode & 2 << 8 != 0 => {
                    self.timer2_eighths += cycles;
                    let c = self.timer2_eighths / 8;
                    self.timer2_eighths %= 8;
                    c
                }
                _ => cycles,
            };
            let before = t.counter;
            t.counter += counts;
            let target = t.target.max(1);
            let mut fire = false;
            if before < target && t.counter >= target {
                t.mode |= 1 << 11;
                fire |= t.mode & 1 << 4 != 0;
                if t.mode & 1 << 3 != 0 {
                    t.counter -= target;
                }
            }
            if t.counter > 0xFFFF {
                t.counter &= 0xFFFF;
                t.mode |= 1 << 12;
                fire |= t.mode & 1 << 5 != 0;
            }
            if fire {
                self.i_stat |= irq::TIMER0 << n;
            }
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
        self.pending += self.read_cycles(phys, size);
        self.read_value(phys, size)
    }

    fn read_value(&mut self, phys: u32, size: u32) -> u32 {
        if (0x1F80_1000..0x1F80_2000).contains(&phys) {
            self.catch_up();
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
        if (0x1F80_1000..0x1F80_2000).contains(&phys) {
            self.catch_up();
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
    }

    fn io_read(&mut self, reg: u32) -> u32 {
        match reg {
            0x1F80_1000..=0x1F80_1020 => self.mem_control[(reg as usize - 0x1F80_1000) / 4],
            0x1F80_1040..=0x1F80_104C => {
                let at = reg - 0x1F80_1040;
                self.sio.read(at) as u32 | (self.sio.read(at + 2) as u32) << 16
            }
            0x1F80_1050..=0x1F80_105C => 0,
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
            0x1F80_1814 => {
                // Bit 31: interlaced, 1 in the odd field from line 23
                // (the frame here starts at the vblank) to the next
                // vblank; else the line's parity. OpenBIOS's shell counts
                // fields by it.
                let line = self.frame_cycles * 11 / 7 / self.standard().1;
                let interlaced = self.gpu.display_mode & 1 << 5 != 0;
                let bit31 = if interlaced { self.odd_field && line >= 23 } else { line & 1 != 0 };
                self.gpu.status(bit31, self.odd_field)
            }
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
            0x1F80_1050..=0x1F80_105C => {}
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
                        ch.chcr = merge(ch.chcr);
                        self.dma_maybe_start(n);
                    }
                    _ => {}
                }
            }
            0x1F80_10F0 => self.dpcr = merge(self.dpcr),
            0x1F80_10F4 => {
                let v = merge(self.dicr);
                // Flags (24 to 30) clear where ones are written, in the
                // bytes written: a byte written to the enables leaves them
                // be (Blade's movie player writes so mid-movie).
                let flags = self.dicr & 0x7F00_0000 & !(value & mask & 0x7F00_0000);
                let before = self.dicr_value() >> 31;
                self.dicr = (v & 0x00FF_803F) | flags;
                // Enabling a channel whose flag is up raises the interrupt
                // then (Quake II's loader waits on that).
                if before == 0 && self.dicr_value() >> 31 != 0 {
                    self.i_stat |= irq::DMA;
                }
            }
            0x1F80_1100..=0x1F80_112F => {
                let t = &mut self.timers[(reg as usize - 0x1F80_1100) / 16];
                match reg & 0xF {
                    0 => t.counter = merge(t.counter) & 0xFFFF,
                    4 => {
                        // Writing the mode resets the counter.
                        t.mode = (merge(t.mode) & 0x3FF) | 1 << 10;
                        t.counter = 0;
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

    fn gp0(&mut self, word: u32) {
        let before = self.gpu.irq;
        self.gpu.gp0(word);
        if self.gpu.irq && !before {
            self.i_stat |= irq::GPU;
        }
    }

    // --- DMA ---------------------------------------------------------------

    fn dicr_value(&self) -> u32 {
        let master = self.dicr & 1 << 15 != 0
            || (self.dicr & 1 << 23 != 0 && (self.dicr >> 16) & (self.dicr >> 24) & 0x7F != 0);
        self.dicr | (master as u32) << 31
    }

    /// Run a channel that's been started, all at once.
    fn dma_maybe_start(&mut self, n: usize) {
        let ch = self.dma[n];
        let sync = ch.chcr >> 9 & 3;
        let enabled = ch.chcr & 1 << 24 != 0;
        let triggered = sync != 0 || ch.chcr & 1 << 28 != 0;
        if !enabled || !triggered {
            if !enabled {
                // Stopped by hand: no end, no interrupt.
                self.dma_busy[n] = 0;
                self.mdec_out_waiting &= n != 1;
            }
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
        let mut cost = words;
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
            // GPU linked list: each node's words go to GP0.
            (2, 2) => {
                cost = 0;
                for _ in 0..0x10_0000 {
                    let header = le(&self.ram, addr as usize, 4);
                    cost += 1 + (header >> 24);
                    for i in 1..=(header >> 24) {
                        let word = le(&self.ram, (addr + 4 * i) as usize & (RAM_SIZE - 4), 4);
                        self.gp0(word);
                    }
                    if header & 0x80_0000 != 0 {
                        break;
                    }
                    addr = header & 0x1F_FFFC;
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
                        self.gp0(word);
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
        // In bursts and linked lists the CPU waits for the transfer, as on
        // hardware; block by block (on the device's requests) it runs
        // between them.
        if sync == 1 {
            self.dma_busy[n] = cost.max(1);
        } else {
            self.pending += cost;
            self.dma_finish(n);
        }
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
        std::mem::take(&mut self.pending)
    }
    fn load8(&mut self, addr: u32) -> u8 {
        self.read(addr, 1) as u8
    }
    fn load16(&mut self, addr: u32) -> u16 {
        self.read(addr, 2) as u16
    }
    fn load32(&mut self, addr: u32) -> u32 {
        self.read(addr, 4)
    }
    fn store8(&mut self, addr: u32, value: u8) {
        self.write(addr, 1, value as u32)
    }
    fn store16(&mut self, addr: u32, value: u16) {
        self.write(addr, 2, value as u32)
    }
    fn store32(&mut self, addr: u32, value: u32) {
        self.write(addr, 4, value)
    }
    fn interrupts(&mut self) -> u8 {
        (self.i_stat & self.i_mask != 0) as u8
    }
    fn cop2_data(&mut self, reg: u32) -> u32 {
        self.gte.read_data(reg)
    }
    fn set_cop2_data(&mut self, reg: u32, value: u32) {
        self.gte.write_data(reg, value)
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

crate::state::fields!(CacheLine { tag, valid, data });
crate::state::fields!(Timer { counter, mode, target });
crate::state::fields!(DmaChannel { madr, bcr, chcr });
// Not the BIOS (the player's), nor what's only for debugging.
crate::state::fields!(Bus {
    scratchpad, gte, gpu, cdrom, sio, cdrom_line, i_stat, i_mask, dma, dma_busy, dpcr, dicr, timers,
    timer2_eighths, dot_ticks, mem_control, bios_read, exp1_read, ram_size, cache_control, icache, pending, spu, mdec,
    mdec_out_waiting, frame_cycles, odd_field, owed,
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
    fn the_bios_reads_as_hardware_measures() {
        // 7, 13 and 25 cycles for 8, 16 and 32 bits (ps1-tests), the
        // instruction's own cycle included.
        assert_eq!(access_cycles(MEM_CONTROL_RESET[4], MEM_CONTROL_RESET[8]), [6, 12, 24]);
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
