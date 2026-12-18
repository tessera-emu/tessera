//! The PlayStation's memory map, as the CPU sees it, and the hardware on
//! it: RAM, the BIOS, the scratchpad, the interrupt controller, DMA, the
//! timers and the GTE.
//!
//! First pass (docs/systems/psx/plan.md, step 2): enough for the BIOS to
//! start. DMA finishes at once, the timers count CPU cycles, and the GPU,
//! CD-ROM, sound and controller ports answer without doing anything yet.
//! Timing (access costs, the instruction cache) comes later in step 2.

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
}

/// CPU cycles in a frame: 33.8688 MHz over NTSC's 59.29 Hz is about this;
/// exact video timing comes with the GPU.
pub const CYCLES_PER_FRAME: u32 = 33_868_800 / 60;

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
    scratchpad: [u8; 1024],
    pub gte: Gte,
    /// I_STAT and I_MASK.
    pub i_stat: u32,
    pub i_mask: u32,
    dma: [DmaChannel; 7],
    dpcr: u32,
    dicr: u32,
    timers: [Timer; 3],
    /// Memory control (0x1F801000 to 0x1F801023), RAM_SIZE, cache control:
    /// kept, not acted on.
    mem_control: [u32; 9],
    ram_size: u32,
    cache_control: u32,
    /// The sound chip's registers, kept: the BIOS reads back what it wrote.
    spu: Box<[u16; 512]>,
    cdrom_index: u8,
    /// Cycles into the current frame, for VBlank.
    frame_cycles: u32,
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
            i_stat: 0,
            i_mask: 0,
            dma: [DmaChannel::default(); 7],
            dpcr: 0x0765_4321,
            dicr: 0,
            timers: [Timer::default(); 3],
            mem_control: [0; 9],
            ram_size: 0,
            cache_control: 0,
            spu: Box::new([0; 512]),
            cdrom_index: 0,
            frame_cycles: 0,
            post: 0,
            unmapped: Vec::new(),
        })
    }

    /// Let `cycles` CPU cycles pass: the timers count and VBlank comes.
    pub fn tick(&mut self, cycles: u32) {
        self.frame_cycles += cycles;
        if self.frame_cycles >= CYCLES_PER_FRAME {
            self.frame_cycles -= CYCLES_PER_FRAME;
            self.i_stat |= irq::VBLANK;
        }
        for (n, t) in self.timers.iter_mut().enumerate() {
            // Timer 2 can count at a slower rate; the system clock for now.
            let before = t.counter;
            t.counter += cycles;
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

    fn read(&mut self, addr: u32, size: u32) -> u32 {
        let phys = physical(addr);
        match phys {
            0x0000_0000..0x0080_0000 => le(&self.ram, phys as usize & (RAM_SIZE - 1), size),
            0x1F00_0000..0x1F80_0000 => 0xFFFF_FFFF >> (32 - 8 * size),
            0x1F80_0000..0x1F80_0400 => le(&self.scratchpad, phys as usize & 0x3FF, size),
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
        match phys {
            0x0000_0000..0x0080_0000 => set_le(&mut self.ram, phys as usize & (RAM_SIZE - 1), size, value),
            0x1F80_0000..0x1F80_0400 => set_le(&mut self.scratchpad, phys as usize & 0x3FF, size, value),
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
            // Controller and memory card port: ready to send, nothing back.
            0x1F80_1040 => 0xFFFF_FFFF,
            0x1F80_1044 => 0b101,
            0x1F80_1048..=0x1F80_105C => 0,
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
            0x1F80_1800 => self.cdrom_index as u32 | 0x18,
            0x1F80_1804..=0x1F80_180C => 0,
            // GPU: GPUREAD, then GPUSTAT ready for commands, VRAM and DMA.
            0x1F80_1810 => 0,
            0x1F80_1814 => 0x1C00_0000,
            0x1F80_1820..=0x1F80_1824 => 0,
            0x1F80_1C00..=0x1F80_1FFC => {
                let i = (reg as usize - 0x1F80_1C00) / 2;
                let lo = self.spu_read(i);
                let hi = self.spu_read(i + 1);
                lo as u32 | (hi as u32) << 16
            }
            _ => {
                self.missing(reg);
                0
            }
        }
    }

    fn spu_read(&self, i: usize) -> u16 {
        match i {
            // SPUSTAT mirrors SPUCNT's mode bits.
            0xD7 => self.spu[0xD5] & 0x3F,
            _ => self.spu[i],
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
            }
            0x1F80_1040..=0x1F80_105C => {}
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
                // Flags (24 to 30) clear where ones are written.
                let flags = self.dicr & 0x7F00_0000 & !(v & 0x7F00_0000);
                self.dicr = (v & 0x00FF_803F) | flags;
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
            0x1F80_1800 => {
                if mask & 0xFF != 0 {
                    self.cdrom_index = value as u8 & 3;
                }
            }
            0x1F80_1804..=0x1F80_180C => {}
            // GPU commands, ignored until there is a GPU.
            0x1F80_1810 | 0x1F80_1814 => {}
            0x1F80_1820..=0x1F80_1824 => {}
            0x1F80_1C00..=0x1F80_1FFC => {
                let i = (reg as usize - 0x1F80_1C00) / 2;
                if mask & 0xFFFF != 0 {
                    self.spu[i] = value as u16;
                }
                if mask & 0xFFFF_0000 != 0 {
                    self.spu[i + 1] = (value >> 16) as u16;
                }
            }
            _ => self.missing(reg),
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
            // GPU linked list: walked, the commands dropped for now.
            (2, 2) => {
                for _ in 0..0x10_0000 {
                    let header = le(&self.ram, addr as usize, 4);
                    if header & 0x80_0000 != 0 {
                        break;
                    }
                    addr = header & 0x1F_FFFC;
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

impl MipsBus for Bus {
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
    fn cop2_command(&mut self, command: u32) {
        self.gte.command(command)
    }
}
