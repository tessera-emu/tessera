//! The CPU's view of the console. Every access is one CPU cycle, worth three
//! PPU dots (PAL: 3.2) and an APU cycle around it. The two are run late, many
//! at a time, but always before anything could notice.

use tessera_core::{Bus, StateError, StateReader, StateWriter};

use crate::Tv;
use crate::apu::Apu;
use crate::board::fds;
use crate::cartridge::{Cartridge, Controllers};
use crate::ppu::Ppu;
use crate::vs::Vs;
use tessera_cpu::mos6502::{Interrupts, Lines};

/// Of a cycle's three PPU dots, how many come before the CPU's access. The
/// console can start up in any of a few alignments; this is a common one.
const DOTS_BEFORE: u32 = 2;

/// How long a coin takes to fall past the switch.
const COIN_FRAMES: u8 = 4;

/// The paddle turned all the way left, and how much more it is on the right.
const PADDLE_LEFT: u8 = 0x54;
const PADDLE_TURN: u8 = 0xA0;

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
    /// Cycles the cartridge's sound stays as loud as it is for, at least:
    /// the APU can't be left behind over a change. Always the most on a
    /// cartridge that makes none.
    cart_steady: u32,
    apu_irq: bool,
    controllers: Controllers,
    /// Each player's buttons, in the order the controller's shift register
    /// sends them: A, B, Select, Start, Up, Down, Left, Right from bit 0.
    /// `None` with nothing plugged in.
    pub pads: [Option<u8>; 4],
    /// The pixel the light gun or the pen points at, if it's on the screen,
    /// and the trigger or the paddle's button.
    pointer: (Option<(u32, u32)>, bool),
    /// How far the paddle is turned.
    paddle: u8,
    /// Frames each coin slot still sees a coin for, and whether the button
    /// for it was down.
    coins: [(u8, bool); 2],
    /// How far the VS. System's copy protection has got.
    protection: u8,
    /// The mat's spots stepped on, a bit each by side B's numbers.
    pub mat: u16,
    /// The tablet's bits still to come, and the clock that moves them. A
    /// Famicom's mat keeps the rows it's asked for here.
    pen: (u32, bool),
    /// What each port has left to send: on its usual line, then on the
    /// other ones. The last bit stays.
    shift: [i32; 4],
    strobe: bool,
    /// The last value on the data bus; unmapped reads return it.
    open_bus: u8,
    /// The last value on the CPU's own side of it, which DMA doesn't reach.
    /// The bit 0x4015 has nothing for comes from here.
    inner_bus: u8,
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
    /// The sample channel was turned off with the CPU halted for it.
    dmc_abort: bool,
    /// The CPU was halted before the last read.
    halted: bool,
    /// What 0x4016 last had written to it, and the cycle the controllers see
    /// that at the end of: it changes only after get cycles.
    out: Option<(bool, u64)>,
    /// The cycle 0x2007 was last read in. Two in a row are always within one
    /// instruction, so states don't have it.
    vram_read: u64,
    /// The cycle a controller was last read in, which, and what it said. The
    /// controllers see reads in a row as one.
    pad_read: (u64, usize, u8),
}

impl NesBus {
    pub fn new(cart: Cartridge, tv: Tv) -> Self {
        let cart_steady = if cart.sounds() { 0 } else { u32::MAX };
        let mut ppu = Ppu::new(tv);
        ppu.set_vs(cart.header.vs);
        Self {
            tv,
            extra_dot: 5,
            ram: [0; 0x800],
            ppu,
            apu: Apu::new(tv),
            cart,
            behind: 0,
            quiet: 0,
            held: 0,
            apu_behind: 0,
            apu_quiet: 0,
            cart_steady,
            apu_irq: false,
            controllers: Controllers::Pads,
            pads: [Some(0), None, None, None],
            pointer: (None, false),
            paddle: PADDLE_LEFT + PADDLE_TURN / 2,
            coins: [(0, false); 2],
            protection: 0,
            mat: 0,
            pen: (0, false),
            shift: [0; 4],
            strobe: false,
            open_bus: 0,
            inner_bus: 0,
            cycles: 0,
            lines: Interrupts::default(),
            nmi_line: false,
            irq_line: false,
            oam_dma: None,
            dmc_dma: None,
            dmc_wait: 0,
            dmc_abort: false,
            halted: false,
            out: None,
            vram_read: 0,
            pad_read: (0, 0, 0),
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
        if self.cart_steady == 0 {
            // Its sound may change now: what's behind was at the old level.
            if self.apu_behind > 0 {
                self.run_apu();
            }
            self.cart.clock(owed);
            self.cart_steady = self.cart.sound_steady();
        } else {
            if self.cart_steady != u32::MAX {
                self.cart_steady -= 1;
            }
            self.cart.clock(owed);
        }
        self.apu_behind += 1;
        if self.apu_behind >= self.apu_quiet || self.cart_steady == 0 {
            self.run_apu();
        }
        self.dots(DOTS_BEFORE, DOTS_BEFORE);
    }

    /// Run the cycles the APU is behind, and see how long it can be left.
    fn run_apu(&mut self) {
        let extra = self.cart.sounds().then(|| self.cart.sound());
        let n = std::mem::take(&mut self.apu_behind);
        let wanted = self.apu.run(n, extra);
        if self.apu.dmc_stopped() && self.dmc_dma.is_some() {
            // Only a halt that has just begun can still be called off.
            match self.dmc_wait {
                2 => self.dmc_dma = None,
                1 => self.dmc_abort = true,
                _ => {}
            }
        }
        if let Some(addr) = wanted
            && self.dmc_dma.is_none()
        {
            self.dmc_dma = Some(addr);
            self.dmc_wait = 2;
        }
        self.apu_quiet = self.apu.quiet_until();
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
    /// read on one kind of cycle (get) and write on the other (put); a sample
    /// byte goes ahead of the sprites, after a cycle more of the CPU halted.
    /// What's odd about it is as in Mesen (GPL-3.0).
    fn run_dma(&mut self, addr: u16) {
        let mut halting = true;
        let mut copied = 0u16;
        let mut byte = 0;
        while self.oam_dma.is_some() || self.dmc_dma.is_some() {
            let get = self.cycles & 1 == 0;
            let ready = self.dmc_dma.filter(|_| self.dmc_wait == 0);
            self.dmc_wait = self.dmc_wait.saturating_sub(1);
            self.begin_cycle();
            match (ready, self.oam_dma) {
                (Some(from), _) if get => {
                    let v = self.dma_read(from, addr);
                    self.with_apu(|apu| apu.dmc_fill(v));
                    self.dmc_dma = None;
                    self.dmc_abort = false;
                }
                (_, Some(page)) if !halting && get => {
                    byte = self.dma_read((page as u16) << 8 | copied >> 1, addr);
                    copied += 1;
                }
                (_, Some(_)) if !halting && copied & 1 == 1 => {
                    self.catch_up();
                    self.open_bus = byte;
                    self.ppu.write_oam(byte);
                    copied += 1;
                    if copied == 512 {
                        self.oam_dma = None;
                    }
                }
                // The CPU keeps trying its read, which some registers notice.
                _ => {
                    self.access(addr);
                }
            }
            self.end_cycle();
            halting = false;
            if std::mem::take(&mut self.dmc_abort) {
                self.dmc_dma = None;
            }
        }
    }

    /// A read by DMA with the CPU halted at `cpu`. The 2A03's own registers
    /// answer to the CPU's address, wherever the DMA is reading: with it at
    /// 0x4000 to 0x401F they do, by the low five bits of the DMA's.
    fn dma_read(&mut self, addr: u16, cpu: u16) -> u8 {
        if cpu & 0xFFE0 != 0x4000 {
            return if addr & 0xFFE0 == 0x4000 {
                self.open_bus
            } else {
                self.access(addr)
            };
        }
        let own = 0x4000 | addr & 0x1F;
        match own {
            0x4015 => {
                let v = self.access(own);
                if own != addr {
                    self.access(addr);
                }
                v & !0x20 | self.open_bus & 0x20
            }
            0x4016 | 0x4017 => {
                let v = self.access(own);
                if own == addr {
                    return v;
                }
                // On the bus the controller drives the bits it has, but the
                // DMA gets the byte.
                let byte = self.access(addr);
                self.open_bus = byte & 0xE0 | v & 0x1F;
                byte
            }
            _ => self.access(addr),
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
                // Of two reads of video memory in a row, as an indexed one
                // that crosses a page makes, the PPU sees only the first.
                if addr & 7 == 7 {
                    if self.vram_read > 0 && self.vram_read + 1 == self.cycles {
                        return self.open_bus;
                    }
                    self.vram_read = self.cycles;
                }
                self.catch_up();
                self.ppu.read_register(&mut self.cart, addr)
            }
            0x4015 => self.with_apu(Apu::read_status) | (self.inner_bus & 0x20),
            0x4016 | 0x4017 => self.read_pad(addr as usize & 1),
            0x4000..=0x401F => self.open_bus,
            0x4020..=0x5FFF if self.cart.header.vs.is_some() => self.read_vs(addr),
            _ => {
                if self.cart.shows_ppu(addr) {
                    self.catch_up();
                }
                if addr == fds::CHECKS_DISK && self.cart.header.mapper == 20 {
                    self.disk_checked();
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

    /// The Disk System's BIOS is checking the disk's label: the drive is
    /// told what the game asked for, so it can have that side in.
    #[cold]
    fn disk_checked(&mut self) {
        let at = u16::from_le_bytes([self.ram[0], self.ram[1]]);
        let wanted = std::array::from_fn(|i| {
            let addr = at.wrapping_add(i as u16);
            // Not the routine itself: that would be this read again.
            if addr == fds::CHECKS_DISK { 0 } else { self.peek8(addr as u64) }
        });
        if let Some(drive) = self.cart.fds_mut() {
            drive.checks_disk(wanted);
        }
    }

    /// Nothing is behind, and nothing known about what's ahead.
    fn start_even(&mut self) {
        (self.behind, self.held, self.quiet) = (0, 0, 0);
        (self.apu_behind, self.apu_quiet) = (0, 0);
        self.cart_steady = if self.cart.sounds() { 0 } else { u32::MAX };
    }

    /// The Reset button, for what's under way on the bus.
    pub fn reset(&mut self) {
        self.lines = Interrupts::default();
        self.oam_dma = None;
        self.dmc_dma = None;
        // These say when, and the count of cycles may start again.
        self.out = None;
        self.vram_read = 0;
        self.pad_read = (0, 0, 0);
        self.start_even();
    }

    /// What's in the ports for the next frame. `at` is where the player
    /// points.
    pub fn plug(&mut self, controllers: Controllers, at: Option<(u32, u32)>, button: bool) {
        self.controllers = controllers;
        self.pointer = (at, button);
        if let (true, Some((x, _))) = (controllers.paddle(), at) {
            self.paddle = PADDLE_LEFT + (x * PADDLE_TURN as u32 / 255) as u8;
        }
        if let Some(vs) = self.cart.header.vs {
            self.plug_arcade(vs);
        }
    }

    /// The arcade's controls from a pad's: Start is the cabinet's button for
    /// that player, where a pad has Select, and Select puts a coin in.
    fn plug_arcade(&mut self, vs: Vs) {
        for ((left, was), pad) in self.coins.iter_mut().zip(&mut self.pads) {
            let v = pad.unwrap_or_default();
            let coin = v & 0x04 != 0;
            *left = if coin && !*was {
                COIN_FRAMES
            } else {
                left.saturating_sub(1)
            };
            *was = coin;
            // One game checks that a line nothing's on is high.
            let high = if vs.kind == 4 { 0x08 } else { 0 };
            *pad = Some(v & 0xF3 | (v & 0x08) >> 1 | high);
        }
        if self.controllers == Controllers::VsSwapped {
            let [a, b, ..] = self.pads.map(Option::unwrap_or_default);
            self.pads[0] = Some(b & 0xF3 | a & 0x0C);
            self.pads[1] = Some(a & 0xF3 | b & 0x0C);
        }
    }

    /// Where the arcade has copy protection and nothing else.
    fn read_vs(&mut self, addr: u16) -> u8 {
        let vs = self.cart.header.vs;
        let everywhere = vs.is_some_and(|vs| vs.kind == 3);
        if addr == 0x5E00 {
            self.protection = 0;
        } else if (addr == 0x5E01) != everywhere
            && let Some(answers) = vs.and_then(Vs::protection)
        {
            let v = answers[self.protection as usize & 0x1F];
            self.protection = self.protection.wrapping_add(1);
            return v;
        }
        self.cart
            .cpu_access(addr, self.open_bus)
            .unwrap_or(self.open_bus)
    }

    /// What's latched on one of `shift`'s lines, first bit lowest. An
    /// official controller sends 1s after its eight buttons.
    fn latched(&self, line: usize) -> i32 {
        let alone = |v: u8| !0xFF | v as i32;
        let pad = |n: usize| self.pads[n].unwrap_or_default() as i32;
        let mat = |spots: &[u8]| {
            let bit = |(i, n): (usize, &u8)| ((self.mat >> (n - 1) & 1) as i32) << i;
            spots.iter().enumerate().map(bit).sum::<i32>()
        };
        match (self.controllers, line) {
            // The spots in the order they're wired.
            (Controllers::Mat { famicom: false, .. }, 1) => {
                !0xFF | mat(&[2, 1, 5, 9, 6, 10, 11, 7])
            }
            (Controllers::Mat { famicom: false, .. }, 3) => !0x0F | mat(&[4, 3, 12, 8]),
            // Two controllers, then which port it is.
            (Controllers::FourScore, 0 | 1) => {
                pad(line) | pad(line + 2) << 8 | 0x08 >> line << 16 | 0xFF << 24
            }
            (Controllers::VsGun, 0) => {
                let (at, trigger) = self.pointer;
                let light = at.is_some_and(|(x, y)| self.ppu.lit(x, y));
                alone(0x10 | (light as u8) << 6 | (trigger as u8) << 7)
            }
            (Controllers::FourFamicom, _) | (_, 0 | 1) => self.pads[line].map_or(0, alone),
            (Controllers::Paddle | Controllers::PaddleFamicom, 3) => {
                alone((!self.paddle).reverse_bits())
            }
            _ => 0,
        }
    }

    /// The Famicom's mat gives the four columns, low where stepped on, of
    /// the rows whose lines are low.
    fn mat_columns(&self) -> u8 {
        let rows = (0..3).filter(|row| self.pen.0 >> (2 - row) & 1 == 0);
        let on = rows.fold(0, |on, row| on | self.mat >> (4 * row)) as u8 & 0x0F;
        (!on).reverse_bits() >> 3 & 0x1E
    }

    /// The tablet's own clock, on the lines of 0x4016, takes effect at once.
    fn clock_pen(&mut self, v: u8) {
        if let Controllers::Mat { famicom: true, .. } = self.controllers {
            self.pen.0 = v as u32 & 7;
            return;
        }
        let (bits, clock) = self.pen;
        if v & 1 == 0 {
            // The picture's edges are off the paper.
            let (at, press) = self.pointer;
            let (x, y) = at.unwrap_or_default();
            let across = (x + 8) * 240 / 256;
            let down = y.saturating_sub(14) * 256 / 240;
            let touch = at.is_some_and(|(_, y)| y >= 48);
            self.pen.0 = across << 10 | down << 2 | (touch as u32) << 1 | press as u32;
        } else {
            let next = v & 2 != 0;
            self.pen = (if next && !clock { bits << 1 } else { bits }, next);
        }
    }

    /// The controllers see what was written to 0x4016, if they should by now.
    fn see_strobe(&mut self) {
        if let Some((on, at)) = self.out
            && self.cycles > at
        {
            self.out = None;
            // The buttons are latched while the strobe is high and as it falls.
            if on || self.strobe {
                self.shift = std::array::from_fn(|line| self.latched(line));
            }
            self.strobe = on;
        }
    }

    fn read_pad(&mut self, port: usize) -> u8 {
        // The arcade drives every line: its switches, all off, and coins.
        let bus = match self.cart.header.vs {
            Some(_) if port == 1 => 0,
            Some(_) => [0x20, 0x40]
                .iter()
                .zip(&self.coins)
                .fold(0, |v, (bit, (left, _))| if *left > 0 { v | bit } else { v }),
            None => self.open_bus & 0xE0,
        };
        let (at, trigger) = self.pointer;
        if (port, self.controllers) == (1, Controllers::Zapper) {
            self.catch_up();
            let dark = !at.is_some_and(|(x, y)| self.ppu.lit(x, y));
            return bus | (dark as u8) << 3 | (trigger as u8) << 4;
        }
        if self.controllers == Controllers::VsGun {
            // It's latched like a pad, so what it sees is asked for then.
            self.catch_up();
        }
        self.see_strobe();
        if let (1, Controllers::Mat { famicom: true, .. }) = (port, self.controllers) {
            return bus | self.mat_columns();
        }
        // A button or a pen has lines of its own.
        let (other, bus) = match (self.controllers, port) {
            (Controllers::Paddle, 1) => (4, bus | (trigger as u8) << 3),
            (Controllers::PaddleFamicom, 0) => (1, bus | (trigger as u8) << 1),
            (Controllers::Tablet, 1) if self.strobe => match self.pen {
                (_, false) => (1, bus | 0x04),
                (bits, true) => (1, bus | (bits >> 15 & 0x08) as u8 ^ 0x08),
            },
            _ => (1, bus),
        };
        // The Power Pad's are the two above.
        let up = match (self.controllers, port) {
            (Controllers::Mat { .. }, 1) => 3,
            _ => 0,
        };
        let bits = |lines: [i32; 2]| ((lines[0] & 1) as u8 | ((lines[1] & 1) as u8) << other) << up;
        if self.strobe {
            return bits([port, port + 2].map(|line| self.latched(line))) | bus;
        }
        let (cycle, last, bit) = self.pad_read;
        if last == port && cycle + 1 >= self.cycles && cycle > 0 {
            self.pad_read.0 = self.cycles;
            return bit | bus;
        }
        let bit = bits([self.shift[port], self.shift[port + 2]]);
        self.pad_read = (self.cycles, port, bit);
        self.shift[port] >>= 1;
        self.shift[port + 2] >>= 1;
        bit | bus
    }

    pub fn save(&self, w: &mut StateWriter) {
        w.bytes(&self.ram);
        w.bytes(&[self.shift[0] as u8, self.shift[1] as u8]);
        w.bool(self.strobe);
        w.u8(self.open_bus);
        w.u8(self.inner_bus);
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
        let (on, at) = self.out.unwrap_or_default();
        w.bool(self.out.is_some());
        w.bool(on);
        w.u64(at);
        w.u64(self.pad_read.0);
        w.u8(self.pad_read.1 as u8);
        w.u8(self.pad_read.2);
        w.u8(self.extra_dot);
        self.ppu.save(w);
        self.apu.save(w);
        self.cart.save(w);
        for v in self.shift {
            w.u32(v as u32);
        }
        w.u8(self.paddle);
        w.u32(self.pen.0);
        w.bool(self.pen.1);
        if self.cart.header.vs.is_some() {
            w.bytes(&self.coins.map(|(left, _)| left));
            w.u8(self.protection);
        }
    }

    /// `version` is the whole state's.
    pub fn load(&mut self, r: &mut StateReader, version: u16) -> Result<(), StateError> {
        self.start_even();
        r.bytes_into(&mut self.ram)?;
        let shift = [r.u8()?, r.u8()?];
        self.strobe = r.bool()?;
        self.open_bus = r.u8()?;
        self.inner_bus = r.u8()?;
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
        let written = r.bool()?;
        let out = (r.bool()?, r.u64()?);
        self.out = written.then_some(out);
        self.vram_read = 0;
        self.pad_read = (r.u64()?, r.u8()? as usize, r.u8()?);
        self.extra_dot = r.u8()?.clamp(1, 5);
        self.ppu.load(r)?;
        self.apu.load(r, version)?;
        self.cart.load(r)?;
        self.shift = [shift[0], shift[1], 0, 0].map(|v| !0xFF | v as i32);
        if version == 4 {
            self.shift[2..].fill(0);
            return Ok(());
        }
        for v in &mut self.shift {
            *v = r.u32()? as i32;
        }
        self.paddle = r.u8()?;
        self.pen = (r.u32()?, r.bool()?);
        if self.cart.header.vs.is_some() {
            for (left, was) in &mut self.coins {
                (*left, *was) = (r.u8()?, true);
            }
            self.protection = r.u8()?;
        }
        Ok(())
    }
}

impl Bus for NesBus {
    fn read8(&mut self, addr: u64) -> u8 {
        let addr = addr as u16;
        self.halted = self.oam_dma.is_some() || self.dmc_dma.is_some();
        if self.halted {
            self.run_dma(addr);
        }
        self.begin_cycle();
        let v = self.access(addr);
        self.inner_bus = v;
        self.end_cycle();
        v
    }

    fn write8(&mut self, addr: u64, v: u8) {
        self.begin_cycle();
        let addr = addr as u16;
        self.open_bus = v;
        self.inner_bus = v;
        match addr {
            0x0000..=0x1FFF => self.ram[addr as usize & 0x7FF] = v,
            0x2000..=0x3FFF => {
                self.catch_up();
                self.ppu.write_register(&mut self.cart, addr, v);
            }
            0x4014 => self.oam_dma = Some(v),
            0x4016 => {
                self.see_strobe();
                self.clock_pen(v);
                let put = self.cycles & 1 == 0;
                self.out = Some((v & 1 != 0, self.cycles + put as u64));
                if self.cart.header.vs.is_some() {
                    self.catch_up();
                    let cycle = self.cycles;
                    self.cart.cpu_write(addr, v, cycle);
                }
            }
            0x4000..=0x4013 | 0x4015 | 0x4017 => self.with_apu(|apu| apu.write(addr, v)),
            0x4018..=0x401F => {}
            _ => {
                self.catch_up();
                if self.cart.sounds() {
                    // What it sounded like up to now is heard first.
                    if self.apu_behind > 0 {
                        self.run_apu();
                    }
                    self.cart_steady = 0;
                }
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

    fn halted(&self) -> bool {
        self.halted
    }

    fn take_nmi(&mut self) {
        self.lines.nmi = false;
        self.lines.nmi_before = false;
    }
}
