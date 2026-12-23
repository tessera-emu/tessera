//! The CPU's view of the console. Every access is one CPU cycle, worth three
//! PPU dots (PAL: 3.2) and an APU cycle around it. The two are run late, many
//! at a time, but always before anything could notice.

use tessera_core::{Bus, StateError, StateReader, StateWriter};

use crate::Tv;
use crate::apu::Apu;
use crate::cartridge::Cartridge;
use crate::ppu::Ppu;
use tessera_cpu::mos6502::{Interrupts, Lines};

/// Of a cycle's three PPU dots, how many come before the CPU's access. The
/// console can start up in any of a few alignments; this is a common one.
const DOTS_BEFORE: u32 = 2;

pub struct NesBus {
    tv: Tv,
    /// PAL cycles until the one with a fourth dot.
    extra_dot: u8,
    pub ram: [u8; 0x800],
    pub ppu: Ppu,
    pub apu: Apu,
    pub cart: Cartridge,
    /// Dots the PPU is behind, and how far behind it can fall before that
    /// could be noticed. See [`Self::catch_up`].
    behind: u32,
    quiet: u32,
    /// Board clocks since the PPU was last up to date.
    held: u32,
    /// CPU cycles the APU is behind, how many it can be, and its interrupt.
    apu_behind: u32,
    apu_quiet: u32,
    apu_irq: bool,
    /// Each port's buttons, in the order the controller's shift register
    /// sends them: A, B, Select, Start, Up, Down, Left, Right from bit 0.
    /// `None` with nothing plugged in.
    pub pads: [Option<u8>; 2],
    shift: [u8; 2],
    strobe: bool,
    /// The last value on the data bus; unmapped reads return it.
    open_bus: u8,
    /// CPU cycles since power-on.
    pub cycles: u64,
    lines: Interrupts,
    /// The NMI line and the IRQ line in the last cycle.
    nmi_line: bool,
    irq_line: bool,
    /// The page 0x4014 asked to have copied to OAM.
    oam_dma: Option<u8>,
    /// The sample byte the APU asked for, and the cycles the CPU has to be
    /// halted before it's read.
    dmc_dma: Option<u16>,
    dmc_wait: u8,
}

impl NesBus {
    pub fn new(cart: Cartridge, tv: Tv) -> Self {
        Self {
            tv,
            extra_dot: 5,
            ram: [0; 0x800],
            ppu: Ppu::new(tv),
            apu: Apu::new(tv),
            cart,
            behind: 0,
            quiet: 0,
            held: 0,
            apu_behind: 0,
            apu_quiet: 0,
            apu_irq: false,
            pads: [Some(0), None],
            shift: [0; 2],
            strobe: false,
            open_bus: 0,
            cycles: 0,
            lines: Interrupts::default(),
            nmi_line: false,
            irq_line: false,
            oam_dma: None,
            dmc_dma: None,
            dmc_wait: 0,
        }
    }

    pub fn set_tv(&mut self, tv: Tv) {
        // What has gone by went by at the old speed.
        self.settle();
        self.tv = tv;
        self.ppu.set_tv(tv);
        self.quiet = 0;
        self.apu.set_tv(tv);
        self.apu_quiet = 0;
    }

    /// The part of a CPU cycle before its access.
    #[inline]
    fn begin_cycle(&mut self) {
        self.cycles += 1;
        let owed = self.behind > 0;
        self.held += owed as u32;
        self.cart.clock(owed);
        self.apu_behind += 1;
        if self.apu_behind >= self.apu_quiet {
            self.run_apu();
        }
        self.dots(DOTS_BEFORE, DOTS_BEFORE);
    }

    /// Run the cycles the APU is behind, and see how long it can be left.
    fn run_apu(&mut self) {
        let extra = self.cart.sounds().then(|| self.cart.sound());
        let n = std::mem::take(&mut self.apu_behind);
        if let Some(addr) = self.apu.run(n, extra)
            && self.dmc_dma.is_none()
        {
            self.dmc_dma = Some(addr);
            self.dmc_wait = 2;
        }
        // The cartridge's sound has to be heard every cycle.
        self.apu_quiet = if extra.is_some() {
            1
        } else {
            self.apu.quiet_until()
        };
        self.apu_irq = self.apu.irq();
    }

    /// Something is done to the APU, with it up to date.
    fn with_apu<T>(&mut self, f: impl FnOnce(&mut Apu) -> T) -> T {
        if self.apu_behind > 0 {
            self.run_apu();
        }
        let v = f(&mut self.apu);
        self.apu_quiet = 0;
        self.apu_irq = self.apu.irq();
        v
    }

    /// `n` dots go by. The PPU runs them later, many at a time, unless
    /// something would notice.
    /// `into` is how many of this cycle's dots that makes, at most three.
    #[inline]
    fn dots(&mut self, n: u32, into: u32) {
        self.behind += n;
        if self.behind >= self.quiet {
            self.run_ppu(into);
            self.quiet = self.ppu.quiet_dots(&self.cart);
        }
    }

    /// Run the dots the PPU is behind: before anything the game does to it,
    /// or to the cartridge's banks, and before looking at it.
    fn catch_up(&mut self) {
        self.run_ppu(DOTS_BEFORE);
        self.quiet = 0;
    }

    /// Bring everything up to now, between instructions.
    pub fn settle(&mut self) {
        self.run_ppu(3);
        self.quiet = 0;
        self.with_apu(Apu::settle);
    }

    fn run_ppu(&mut self, into: u32) {
        let dots = std::mem::take(&mut self.behind);
        let held = std::mem::take(&mut self.held);
        self.ppu.run(&mut self.cart, dots);
        if held > 0 {
            let ago = self.ppu.dots_since_read();
            let clocks = (ago < dots as u64).then(|| (ago as u32 + 3 - into) / 3);
            self.cart.settle(clocks, held);
        }
    }

    /// The part after it, with the interrupt lines sampled at the end.
    #[inline]
    fn end_cycle(&mut self) {
        let mut dots = 3 - DOTS_BEFORE;
        if self.tv == Tv::Pal {
            self.extra_dot -= 1;
            if self.extra_dot == 0 {
                self.extra_dot = 5;
                dots += 1;
            }
        }
        self.dots(dots, 3);
        self.lines.nmi_before = self.lines.nmi;
        let line = self.ppu.nmi_line();
        self.lines.nmi |= line && !self.nmi_line;
        self.nmi_line = line;
        self.lines.irq_before = self.irq_line;
        self.irq_line = self.apu_irq || self.cart.irq();
    }

    /// Both kinds of DMA halt the CPU when it next reads, at `addr`. They
    /// read on one kind of cycle and write on the other; a sample byte goes
    /// ahead of the sprites, and needs a cycle more of the CPU halted.
    fn run_dma(&mut self, addr: u16) {
        let mut halting = true;
        let mut copied = 0u16;
        let mut byte = 0;
        while self.oam_dma.is_some() || self.dmc_dma.is_some() {
            let get = self.cycles & 1 == 0;
            let waited = self.dmc_dma.is_some();
            self.begin_cycle();
            match (self.dmc_dma, self.oam_dma) {
                (Some(from), _) if waited && self.dmc_wait == 0 && get => {
                    let v = self.cart.cpu_read(from).unwrap_or(self.open_bus);
                    self.with_apu(|apu| apu.dmc_fill(v));
                    self.dmc_dma = None;
                }
                (_, Some(page)) if !halting && get && copied & 1 == 0 => {
                    byte = self.access((page as u16) << 8 | copied >> 1);
                    copied += 1;
                }
                (_, Some(_)) if !halting && !get && copied & 1 == 1 => {
                    self.catch_up();
                    self.ppu.write_oam(byte);
                    copied += 1;
                    if copied == 512 {
                        self.oam_dma = None;
                    }
                }
                // The CPU keeps trying its read, which some registers
                // notice. The controllers see reads in a row as one.
                _ => {
                    if halting || (0x2000..0x4000).contains(&addr) {
                        self.access(addr);
                    }
                }
            }
            self.end_cycle();
            halting = false;
            if waited {
                self.dmc_wait = self.dmc_wait.saturating_sub(1);
            }
        }
    }

    /// A read, without the time it takes.
    #[inline]
    fn access(&mut self, addr: u16) -> u8 {
        if let Some(v) = self.cart.rom(addr) {
            self.open_bus = v;
            return v;
        }
        let v = match addr {
            0x0000..=0x1FFF => self.ram[addr as usize & 0x7FF],
            0x2000..=0x3FFF => {
                self.catch_up();
                self.ppu.read_register(&mut self.cart, addr)
            }
            0x4015 => self.with_apu(Apu::read_status) | (self.open_bus & 0x20),
            0x4016 | 0x4017 => self.read_pad(addr as usize & 1),
            0x4000..=0x401F => self.open_bus,
            _ => {
                if self.cart.shows_ppu(addr) {
                    self.catch_up();
                }
                self.cart
                    .cpu_access(addr, self.open_bus)
                    .unwrap_or(self.open_bus)
            }
        };
        // 0x4015 doesn't drive the data bus.
        if addr != 0x4015 {
            self.open_bus = v;
        }
        v
    }

    /// Nothing is behind, and nothing known about what's ahead.
    fn start_even(&mut self) {
        (self.behind, self.held, self.quiet) = (0, 0, 0);
        (self.apu_behind, self.apu_quiet) = (0, 0);
    }

    /// The Reset button, for what's under way on the bus.
    pub fn reset(&mut self) {
        self.lines = Interrupts::default();
        self.oam_dma = None;
        self.dmc_dma = None;
        self.start_even();
    }

    fn read_pad(&mut self, port: usize) -> u8 {
        let bus = self.open_bus & 0xE0;
        let Some(pad) = self.pads[port] else {
            return bus;
        };
        if self.strobe {
            return (pad & 1) | bus;
        }
        let bit = self.shift[port] & 1;
        // After eight reads an official controller returns 1s.
        self.shift[port] = (self.shift[port] >> 1) | 0x80;
        bit | bus
    }

    pub fn save(&self, w: &mut StateWriter) {
        w.bytes(&self.ram);
        w.bytes(&self.shift);
        w.bool(self.strobe);
        w.u8(self.open_bus);
        w.u64(self.cycles);
        for v in [
            self.lines.nmi,
            self.lines.nmi_before,
            self.lines.irq_before,
            self.nmi_line,
            self.irq_line,
            self.oam_dma.is_some(),
            self.dmc_dma.is_some(),
        ] {
            w.bool(v);
        }
        w.u8(self.oam_dma.unwrap_or(0));
        w.u16(self.dmc_dma.unwrap_or(0));
        w.u8(self.dmc_wait);
        w.u8(self.extra_dot);
        self.ppu.save(w);
        self.apu.save(w);
        self.cart.save(w);
    }

    pub fn load(&mut self, r: &mut StateReader) -> Result<(), StateError> {
        self.start_even();
        r.bytes_into(&mut self.ram)?;
        r.bytes_into(&mut self.shift)?;
        self.strobe = r.bool()?;
        self.open_bus = r.u8()?;
        self.cycles = r.u64()?;
        self.lines.nmi = r.bool()?;
        self.lines.nmi_before = r.bool()?;
        self.lines.irq_before = r.bool()?;
        self.nmi_line = r.bool()?;
        self.irq_line = r.bool()?;
        let (oam, dmc) = (r.bool()?, r.bool()?);
        let (page, sample) = (r.u8()?, r.u16()?);
        self.oam_dma = oam.then_some(page);
        self.dmc_dma = dmc.then_some(sample);
        self.dmc_wait = r.u8()?;
        self.extra_dot = r.u8()?.clamp(1, 5);
        self.ppu.load(r)?;
        self.apu.load(r)?;
        self.cart.load(r)
    }
}

impl Bus for NesBus {
    fn read8(&mut self, addr: u64) -> u8 {
        let addr = addr as u16;
        if self.oam_dma.is_some() || self.dmc_dma.is_some() {
            self.run_dma(addr);
        }
        self.begin_cycle();
        let v = self.access(addr);
        self.end_cycle();
        v
    }

    fn write8(&mut self, addr: u64, v: u8) {
        self.begin_cycle();
        let addr = addr as u16;
        self.open_bus = v;
        match addr {
            0x0000..=0x1FFF => self.ram[addr as usize & 0x7FF] = v,
            0x2000..=0x3FFF => {
                self.catch_up();
                self.ppu.write_register(&mut self.cart, addr, v);
            }
            0x4014 => self.oam_dma = Some(v),
            0x4016 => {
                // The buttons are latched while the strobe is high and as it falls.
                let was = self.strobe;
                self.strobe = v & 1 != 0;
                if was || self.strobe {
                    self.shift = self.pads.map(Option::unwrap_or_default);
                }
            }
            0x4000..=0x4013 | 0x4015 | 0x4017 => self.with_apu(|apu| apu.write(addr, v)),
            0x4018..=0x401F => {}
            _ => {
                self.catch_up();
                let cycle = self.cycles;
                self.cart.cpu_write(addr, v, cycle);
            }
        }
        self.end_cycle();
    }

    fn peek8(&self, addr: u64) -> u8 {
        let addr = addr as u16;
        match addr {
            0x0000..=0x1FFF => self.ram[addr as usize & 0x7FF],
            0x4015 => self.apu.peek_status(),
            0x2000..=0x401F => self.open_bus,
            _ => self.cart.cpu_read(addr).unwrap_or(self.open_bus),
        }
    }
}

impl Lines for NesBus {
    fn interrupts(&self) -> Interrupts {
        self.lines
    }

    fn take_nmi(&mut self) {
        self.lines.nmi = false;
        self.lines.nmi_before = false;
    }
}
