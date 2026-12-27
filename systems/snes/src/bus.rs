//! Everything the main processor is wired to, and the console's clock.
//!
//! Each of the processor's cycles is 6, 8 or 12 ticks of the master clock
//! by the address it uses. The clock moves two ticks at a time, and at
//! each step the bus looks for what's due: the end of a line, the
//! interrupts, the memory's refresh, HDMA, and the controllers' automatic
//! read. A line is 1,364 ticks and a dot is four.
//!
//! The order of a cycle's parts, the interrupts' hold and delay, DMA's
//! alignment to eight ticks, the places of the refresh and of HDMA's
//! setup, the controllers' automatic read and the multiplier's steps
//! follow bsnes (GPL-3.0), which measured them on the console.

use tessera_core::{StateError, StateReader, StateWriter};
use tessera_cpu::wdc65816;

use crate::apu::Apu;
use crate::cart::Cart;
use crate::ports::Ports;
use crate::ppu::Ppu;

/// Ticks in a line, and in the one short line of every other frame.
const LINE: u16 = 1364;
const SHORT_LINE: u16 = 1360;

/// Where on a line HDMA runs. The memory's refresh (the processor waits
/// 40 ticks) and HDMA's setup have places that go by the clock's phase:
/// `Bus::refresh_at` and `Bus::setup_at`.
const HDMA_AT: u16 = 1104;
/// The automatic read of the controllers: a step every 128 ticks, 34 of
/// them, begun on the first line of vertical blank at the step that falls
/// between these places on a multiple of 256 ticks.
const JOYPAD_FROM: u16 = 130;
const JOYPAD_TO: u16 = 384;
const JOYPAD_IDLE: u8 = 33;

/// Which of the B bus's addresses each byte of a transfer goes to, by the
/// channel's mode.
const PATTERNS: [[u8; 4]; 8] = [[0, 0, 0, 0], [0, 1, 0, 1], [0, 0, 0, 0], [0, 0, 1, 1], [0, 1, 2, 3], [0, 1, 0, 1], [0, 0, 0, 0], [0, 0, 1, 1]];
/// How many bytes a line of HDMA sends, by mode.
const LENGTHS: [u8; 8] = [1, 2, 2, 4, 4, 4, 2, 4];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Channel {
    /// `$43x0`, as written.
    control: u8,
    target: u8,
    source: u16,
    source_bank: u8,
    /// Bytes left, or HDMA's indirect address.
    size: u16,
    indirect_bank: u8,
    table: u16,
    line_counter: u8,
    unknown: u8,
    completed: bool,
    do_transfer: bool,
}

impl Channel {
    fn to_a(self) -> bool {
        self.control & 0x80 != 0
    }

    fn indirect(self) -> bool {
        self.control & 0x40 != 0
    }
}

#[derive(Clone)]
pub struct Bus {
    pub cart: Cart,
    pub ppu: Ppu,
    pub apu: Apu,
    pub wram: Vec<u8>,
    pal: bool,

    /// Where the clock is: ticks along the line, the line, and all told.
    pub h: u16,
    pub v: u16,
    pub clock: u64,
    line_len: u16,
    prev_line_len: u16,
    prev_v: u16,
    /// Ticks the sound unit hasn't run yet.
    apu_behind: u64,
    /// Ticks the cartridge's chip has still to catch up on.
    chip_behind: u64,
    /// Pictures finished and not yet taken. There can be two: a long
    /// transfer goes on inside one step of the processor, through more
    /// than one field.
    /// A picture is finished whenever the line counter comes to the
    /// picture's end, as bsnes has it: a game that moves the end while
    /// the counter is between the two places gets two in a field, or none.
    pub frames_ready: u8,
    /// What was last on the data bus.
    mdr: u8,
    /// The address the bus last carried: an SA-1 is slower at memory the
    /// console is at too.
    mar: u32,
    /// The length of the processor's cycle under way.
    cycle: u16,

    nmi_enable: bool,
    nmi_valid: bool,
    nmi_line: bool,
    nmi_hold: bool,
    nmi_transition: bool,
    /// Up from a write to `$4200` until the next cycle: the processor's
    /// look at its interrupts, which comes before a cycle, finds nothing
    /// through it. So a 16-bit store there, whose last cycle is the write
    /// to `$4201`, is followed by one more instruction before an NMI it
    /// switched on (bsnes's `irqLock`). *Chou Aniki: Bakuretsu Rantou
    /// Hen* stores its own copy of the register in that instruction, and
    /// its NMI routine switches NMI off for good from a stale copy.
    /// Never up between two instructions' looks, so not in a save state.
    irq_lock: bool,
    irq_h: bool,
    irq_v: bool,
    irq_valid: bool,
    irq_line: bool,
    irq_hold: bool,
    irq_transition: bool,
    htime: u16,
    vtime: u16,

    wrmpya: u8,
    wrmpyb: u8,
    wrdiva: u16,
    wrdivb: u8,
    rddiv: u16,
    rdmpy: u16,
    mpy_steps: u8,
    div_steps: u8,
    shift: u32,

    rom_fast: bool,
    wrio: u8,
    wram_addr: u32,

    /// The controllers: what's held, what the automatic read kept, and
    /// the bits still to be read one at a time. A controller takes what's
    /// held when its latch falls; the latch is the program's (`strobe`)
    /// or the automatic read's (`auto_latch`). `ports` is whatever else
    /// is plugged in, which answers in a pad's place.
    pub pads: [u16; 2],
    pub ports: Ports,
    auto_joy: bool,
    joy: [u16; 4],
    strobe: bool,
    latched: bool,
    serial: [u16; 2],
    /// The automatic read: its step, its latch, and the bits it took at
    /// its last even step, to be shifted in at the odd one.
    auto_step: u8,
    auto_latch: bool,
    auto_bits: [u8; 2],

    dma: [Channel; 8],
    dma_enable: u8,
    hdma_enable: u8,
    dma_pending: bool,
    /// 1: HDMA's setup is due. 2: a line's transfer is.
    hdma_pending: u8,
    dma_active: bool,
    /// Among a transfer's bytes. Never so between instructions, so a
    /// saved state has no need of it.
    dma_transferring: bool,
    dma_clocks: u32,
    /// Until the clock reaches this, and from where on the line, it has
    /// to be stepped two ticks at a time: something is due, or just was.
    /// Between, nothing can happen and it moves in one go.
    slow_until: u64,
    next_h: u16,
    /// What's been done on this line, or of HDMA's setup on this frame.
    refreshed: bool,
    hdma_done: bool,
    setup_done: bool,
    /// Where this line's refresh is, and this frame's setup of HDMA.
    refresh_at: u16,
    setup_at: u16,
}

impl Bus {
    /// Whether it's a 50 Hz console.
    pub fn is_pal(&self) -> bool {
        self.pal
    }

    /// Make it a 50 Hz console or a 60 Hz one, whatever the cartridge.
    pub fn set_pal(&mut self, pal: bool) {
        self.pal = pal;
        self.ppu.pal = pal;
        self.apu.set_clock(Self::master_clock(pal));
        self.cart.set_region(pal);
    }

    /// The master clock, in hertz.
    pub(crate) fn master_clock(pal: bool) -> u64 {
        if pal { 21_281_370 } else { 21_477_273 }
    }

    /// The master clock as a cartridge's chip counts against it: in whole
    /// hertz, the fraction dropped, as bsnes has it. A chip with its own
    /// crystal drifts against the console by what the two are apart, and
    /// one hertz more would move it a tick every second.
    pub(crate) fn chip_clock(pal: bool) -> u32 {
        if pal { 21_281_370 } else { 21_477_272 }
    }

    pub fn new(cart: Cart) -> Self {
        let pal = cart.header.is_pal();
        Self {
            ppu: Ppu::new(pal),
            apu: Apu::new(Self::master_clock(pal)),
            cart,
            wram: vec![0; 0x2_0000],
            pal,
            h: 0,
            v: 0,
            clock: 0,
            line_len: LINE,
            prev_line_len: LINE,
            prev_v: 0,
            apu_behind: 0,
            chip_behind: 0,
            frames_ready: 0,
            mdr: 0,
            mar: 0,
            cycle: 8,
            nmi_enable: false,
            nmi_valid: false,
            nmi_line: false,
            nmi_hold: false,
            nmi_transition: false,
            irq_lock: false,
            irq_h: false,
            irq_v: false,
            irq_valid: false,
            irq_line: false,
            irq_hold: false,
            irq_transition: false,
            htime: 0x1FF,
            vtime: 0x1FF,
            wrmpya: 0xFF,
            wrmpyb: 0xFF,
            wrdiva: 0xFFFF,
            wrdivb: 0xFF,
            rddiv: 0,
            rdmpy: 0,
            mpy_steps: 0,
            div_steps: 0,
            shift: 0,
            rom_fast: false,
            wrio: 0xFF,
            wram_addr: 0,
            pads: [0; 2],
            ports: Ports::default(),
            auto_joy: false,
            joy: [0; 4],
            strobe: false,
            latched: false,
            serial: [0xFFFF; 2],
            auto_step: JOYPAD_IDLE,
            auto_latch: false,
            auto_bits: [0; 2],
            dma: [Channel { control: 0xFF, target: 0xFF, source: 0xFFFF, source_bank: 0xFF, size: 0xFFFF, indirect_bank: 0xFF, table: 0xFFFF, line_counter: 0xFF, unknown: 0xFF, completed: false, do_transfer: false }; 8],
            dma_enable: 0,
            hdma_enable: 0,
            dma_pending: false,
            hdma_pending: 0,
            dma_active: false,
            dma_transferring: false,
            dma_clocks: 0,
            slow_until: 0,
            next_h: 0,
            refreshed: false,
            hdma_done: false,
            setup_done: false,
            refresh_at: 538,
            setup_at: 12,
        }
    }

    /// The time between the power coming on, or the reset button, and the
    /// processor's own reset (as bsnes has it: the two together take 186
    /// ticks).
    pub fn reset_delay(&mut self) {
        self.step(134);
    }

    /// The reset button: the registers it clears.
    pub fn reset(&mut self) {
        self.nmi_enable = false;
        self.irq_h = false;
        self.irq_v = false;
        self.irq_line = false;
        self.irq_transition = false;
        self.nmi_transition = false;
        self.auto_joy = false;
        self.dma_enable = 0;
        self.hdma_enable = 0;
        self.dma_pending = false;
        self.hdma_pending = 0;
        self.dma_active = false;
        self.rom_fast = false;
        self.wrio = 0xFF;
        self.ppu.write(0x00, 0x80, u16::MAX);
        self.apu.reset();
    }

    /// Lines in the frame under way.
    fn lines(&self) -> u16 {
        (if self.pal { 312 } else { 262 }) + (self.ppu.interlace && !self.ppu.field) as u16
    }

    pub fn hdot(&self) -> u16 {
        self.h >> 2
    }

    /// The dot as the counters latch it: two of a line's dots are longer.
    fn latched_dot(&self) -> u16 {
        if self.line_len == SHORT_LINE {
            return self.h >> 2;
        }
        (self.h - ((self.h > 1292) as u16) * 2 - ((self.h > 1310) as u16) * 2) >> 2
    }

    /// Where the clock was `n` ticks ago.
    fn ago(&self, n: u16) -> (u16, u16) {
        if self.h >= n { (self.h - n, self.v) } else { (self.prev_line_len + self.h - n, self.prev_v) }
    }

    /// Let the sound unit catch up.
    pub fn sync_apu(&mut self) {
        self.apu.run(std::mem::take(&mut self.apu_behind));
    }

    /// Something a register did may bring an interrupt nearer: step the
    /// slow way until it's settled.
    fn disturb(&mut self) {
        self.slow_until = self.clock + 16;
        self.next_h = 0;
    }

    /// The next place on this line where something is due.
    fn next_event(&self) -> u16 {
        let after = |at: u16| if at > self.h { at } else { u16::MAX };
        let mut next = self.line_len;
        if !self.refreshed {
            next = next.min(self.refresh_at);
        }
        if !self.hdma_done {
            next = next.min(HDMA_AT);
        }
        if !self.setup_done {
            next = next.min(after(self.setup_at));
        }
        if self.auto_step < JOYPAD_IDLE || (self.v == self.ppu.vdisp() && self.h <= JOYPAD_TO) {
            // The automatic read's next step.
            next = next.min(self.h + 128 - (self.clock & 127) as u16);
        }
        if self.irq_h {
            // The timer is looked at ten ticks after its place.
            next = next.min(after(((self.htime + 1) << 2) + 10 - 2));
        }
        next
    }

    fn step(&mut self, clocks: u16) {
        if !self.cart.has_processor() {
            return self.step_console(clocks);
        }
        // A chip with a clock of its own runs beside the console. It
        // catches up where bsnes has it catch up: before the processor
        // reads or writes, with each byte DMA moves, and as a line starts,
        // but not in the last four ticks of a read nor in a cycle that
        // uses no memory. So an interrupt the chip raises in those is
        // seen one look later.
        let (before, line) = (self.clock, self.v);
        self.step_console(clocks);
        self.chip_behind += self.clock - before;
        if self.v != line {
            self.sync_chip();
        }
    }

    /// Let the cartridge's chip catch up with the console.
    fn sync_chip(&mut self) {
        if self.chip_behind > 0 {
            self.cart.run_chip(std::mem::take(&mut self.chip_behind), self.mar);
        }
    }

    fn step_console(&mut self, clocks: u16) {
        self.apu_behind += clocks as u64;
        let due = self.h + clocks >= self.next_h;
        if !due && self.clock >= self.slow_until {
            self.h += clocks;
            self.clock += clocks as u64;
            return;
        }
        self.step_slowly(clocks);
        // What was due may leave something for the next few looks at
        // the interrupt lines.
        if due {
            self.slow_until = self.clock + 16;
        }
        self.next_h = self.next_event();
    }

    fn step_slowly(&mut self, mut left: u16) {
        while left > 0 {
            left -= 2;
            self.h += 2;
            self.clock += 2;
            if self.h >= self.line_len {
                self.next_line();
            }
            if self.h & 2 != 0 {
                self.nmi_poll();
                self.irq_poll();
            }
            if self.clock & 127 == 0 {
                self.joypad_edge();
            }
            if !self.refreshed && self.h >= self.refresh_at {
                self.refreshed = true;
                left += 40;
                self.apu_behind += 40;
                // Five cycles of eight ticks, as the multiplier sees it.
                for _ in 0..5 {
                    self.alu();
                }
            }
            if !self.hdma_done {
                self.line_events();
            }
        }
    }

    fn next_line(&mut self) {
        self.ppu.end_line(self.v);
        self.h -= self.line_len;
        self.prev_line_len = self.line_len;
        self.prev_v = self.v;
        self.v += 1;
        if self.v >= self.lines() {
            self.v = 0;
            self.ppu.start_frame();
        }
        self.line_len = if !self.pal && !self.ppu.interlace && self.v == 240 && self.ppu.field { SHORT_LINE } else { LINE };
        // The refresh and HDMA's setup keep step with a clock of eight
        // ticks, which a line's length isn't a multiple of.
        let phase = (self.clock & 7) as u16;
        if self.v == 0 {
            self.setup_at = 12 + phase;
            self.setup_done = false;
            self.auto_step = JOYPAD_IDLE;
        }
        self.refresh_at = 538 - phase;
        self.refreshed = false;
        self.hdma_done = false;
        if self.v == self.ppu.vdisp() {
            // A light gun saw the beam pass where it points, and pulled
            // its pin down: that latches the counters, if the program
            // isn't holding the pin down itself. As bsnes has it, the
            // counters are given the place once the picture is done.
            if let Some((x, y)) = self.ports.sees(self.v).filter(|_| self.wrio & 0x80 != 0) {
                self.ppu.latch_counters(x, y);
            }
            self.ppu.end_frame();
            self.frames_ready = (self.frames_ready + 1).min(3);
        }
    }

    /// What a line has for the clock to reach, after its start.
    fn line_events(&mut self) {
        let vdisp = self.ppu.vdisp();
        if !self.setup_done && self.h >= self.setup_at {
            self.setup_done = true;
            for channel in &mut self.dma {
                channel.completed = false;
                channel.do_transfer = false;
            }
            if self.hdma_enable != 0 {
                self.hdma_pending = 1;
            }
        }
        if self.h >= HDMA_AT {
            self.hdma_done = true;
            if self.v < vdisp && self.dma.iter().enumerate().any(|(i, c)| self.hdma_enable & 1 << i != 0 && !c.completed) {
                self.hdma_pending = 2;
            }
        }
    }

    /// Look at the interrupt lines: every four ticks.
    fn nmi_poll(&mut self) {
        if std::mem::take(&mut self.nmi_hold) && self.nmi_enable {
            self.nmi_transition = true;
        }
        let vdisp = self.ppu.vdisp();
        let valid = self.ago(2).1 >= vdisp;
        if valid != self.nmi_valid {
            self.nmi_valid = valid;
            self.nmi_line = valid;
            self.nmi_hold = valid;
        }
    }

    fn irq_poll(&mut self) {
        self.irq_hold = false;
        let enabled = self.irq_h || self.irq_v;
        self.irq_transition = self.irq_line && enabled;
        // The timer has counters of its own, run by the picture's blanking
        // signals, which differ from the picture's at a line's start: at
        // tick 2 they still show the line before and its last dot, and
        // dot 0 lasts for two looks. On a field's first line the line is
        // cleared a look early, so the last line's last dot never matches.
        let mut v = self.ago(10).1;
        if self.v == 0 && self.h == 6 {
            v = 0;
        }
        let at = (self.htime + 1) << 2;
        let h = self.ago(if at == 4 { 6 } else { 10 }).0;
        let valid = enabled && (!self.irq_v || v == self.vtime) && (!self.irq_h || h == at);
        if valid && !self.irq_valid {
            self.irq_line = true;
            self.irq_hold = true;
        }
        self.irq_valid = valid;
    }

    /// Raise or drop the controllers' latch. As it falls they take what's
    /// held; while it's up they show the first button as it is.
    fn latch(&mut self) {
        let latched = self.auto_latch || self.strobe;
        if latched != self.latched {
            self.latched = latched;
            self.ports.latch(latched);
            if !latched {
                self.serial = self.pads;
            }
        }
    }

    /// The next bit of a port's two lines: a pad has only the first.
    fn pad_bit(&mut self, port: usize) -> u8 {
        let io = self.wrio & [0x40, 0x80][port] != 0;
        if let Some(bits) = self.ports.data(port, self.latched, io, self.ppu.vdisp()) {
            return bits;
        }
        if self.latched {
            return (self.pads[port] >> 15) as u8;
        }
        let bit = self.serial[port] >> 15;
        self.serial[port] = self.serial[port] << 1 | 1;
        bit as u8
    }

    /// A step of the automatic read, every 128 ticks: the latch goes up
    /// for a step, then sixteen bits come in, each taken at one step and
    /// kept at the next.
    fn joypad_edge(&mut self) {
        if self.v == self.ppu.vdisp() && self.clock & 255 == 0 && (JOYPAD_FROM..=JOYPAD_TO).contains(&self.h) {
            self.auto_step = 0;
        } else if self.auto_step >= JOYPAD_IDLE {
            return;
        } else {
            self.auto_step += 1;
        }
        if self.auto_step == 0 {
            self.auto_latch = self.auto_joy;
            self.latch();
            if self.auto_joy {
                self.joy = [0; 4];
            }
        }
        if self.auto_step == 1 {
            self.auto_latch = false;
            self.latch();
        }
        if self.auto_step != 1 && !self.auto_joy {
            // Turned off by now: the rest is skipped.
            self.auto_step = JOYPAD_IDLE;
            return;
        }
        if self.auto_step >= 2 {
            if self.auto_step & 1 == 0 {
                self.auto_bits = [self.pad_bit(0), self.pad_bit(1)];
            } else {
                let [one, two] = self.auto_bits;
                // A port's second line is a multitap's.
                for (joy, bit) in self.joy.iter_mut().zip([one & 1, two & 1, one >> 1, two >> 1]) {
                    *joy = *joy << 1 | bit as u16;
                }
            }
        }
    }

    /// The multiplier and divider work a step a cycle.
    fn alu(&mut self) {
        if self.mpy_steps > 0 {
            self.mpy_steps -= 1;
            if self.rddiv & 1 != 0 {
                self.rdmpy = self.rdmpy.wrapping_add(self.shift as u16);
            }
            self.rddiv >>= 1;
            self.shift <<= 1;
        }
        if self.div_steps > 0 {
            self.div_steps -= 1;
            self.rddiv <<= 1;
            self.shift >>= 1;
            if self.rdmpy as u32 >= self.shift {
                self.rdmpy -= self.shift as u16;
                self.rddiv |= 1;
            }
        }
    }

    /// How many ticks a cycle at `addr` takes.
    fn speed(&self, addr: u32) -> u16 {
        if addr & 0x40_8000 != 0 {
            return if addr & 0x80_0000 != 0 && self.rom_fast { 6 } else { 8 };
        }
        if addr.wrapping_add(0x6000) & 0x4000 != 0 {
            return 8;
        }
        if addr.wrapping_sub(0x4000) & 0x7E00 != 0 {
            return 6;
        }
        12
    }

    // ---- Memory ----

    fn load(&mut self, addr: u32) -> u8 {
        let (bank, a) = ((addr >> 16) as u8, addr as u16);
        if self.cart.sa1.is_some()
            && let Some(value) = self.cart.sa1_read(addr, self.mdr)
        {
            return value;
        }
        if self.cart.dsp.is_some()
            && let Some(port) = self.cart.dsp_port(addr)
        {
            // The chip is asked at this moment of its own time.
            self.sync_chip();
            return self.cart.dsp_read(port);
        }
        if self.cart.hooked {
            if self.cart.wants_sync(addr) {
                self.sync_chip();
            }
            if let Some(value) = self.cart.chip_read(addr, self.mdr) {
                return value;
            }
        }
        match bank {
            0x7E | 0x7F => self.wram[addr as usize & 0x1_FFFF],
            _ if bank & 0x40 == 0 => match a {
                0x0000..=0x1FFF => self.wram[a as usize],
                0x2100..=0x21FF => self.read_b(a as u8),
                0x4000..=0x43FF => self.read_io(a),
                0x3000..=0x34FF if self.cart.fx.is_some() => self.cart.fx.as_mut().map_or(0, |fx| fx.read_io(a)),
                0x2000..=0x5FFF => self.mdr,
                _ => self.cart.read(bank, a).unwrap_or(self.mdr),
            },
            _ => self.cart.read(bank, a).unwrap_or(self.mdr),
        }
    }

    fn store(&mut self, addr: u32, value: u8) {
        let (bank, a) = ((addr >> 16) as u8, addr as u16);
        if self.cart.sa1.is_some() && self.cart.sa1_write(addr, value) {
            return;
        }
        if self.cart.dsp.is_some()
            && let Some(port) = self.cart.dsp_port(addr)
        {
            self.sync_chip();
            return self.cart.dsp_write(port, value);
        }
        if self.cart.hooked {
            if self.cart.wants_sync(addr) {
                self.sync_chip();
            }
            if self.cart.chip_write(addr, value) {
                return;
            }
        }
        match bank {
            0x7E | 0x7F => self.wram[addr as usize & 0x1_FFFF] = value,
            _ if bank & 0x40 == 0 => match a {
                0x0000..=0x1FFF => self.wram[a as usize] = value,
                0x2100..=0x21FF => self.write_b(a as u8, value),
                0x4000..=0x43FF => self.write_io(a, value),
                0x3000..=0x34FF if self.cart.fx.is_some() => {
                    if let Some(fx) = &mut self.cart.fx {
                        fx.write_io(a, value);
                    }
                }
                0x2000..=0x5FFF => {}
                _ => self.cart.write(bank, a, value),
            },
            _ => self.cart.write(bank, a, value),
        }
    }

    /// The B bus: `$2100-$21FF`.
    fn read_b(&mut self, addr: u8) -> u8 {
        match addr {
            0x00..=0x3F => {
                let (dot, v) = (self.latched_dot(), self.v);
                // The counters latch only while the pin is high.
                if addr == 0x37 && self.wrio & 0x80 == 0 {
                    return self.mdr;
                }
                // The sprite memory and the sprites' flags go by how far
                // the line has got.
                if matches!(addr, 0x38 | 0x3E) {
                    self.ppu.run_to(self.v, self.h);
                }
                if addr == 0x3F && self.wrio & 0x80 == 0 {
                    return self.ppu.read_status_held();
                }
                self.ppu.read(addr, self.mdr, dot, v)
            }
            0x40..=0x7F => {
                self.sync_apu();
                self.apu.read(addr as usize & 3)
            }
            0x80 => {
                let value = self.wram[self.wram_addr as usize];
                self.wram_addr = (self.wram_addr + 1) & 0x1_FFFF;
                value
            }
            _ => self.mdr,
        }
    }

    fn write_b(&mut self, addr: u8, value: u8) {
        match addr {
            0x00..=0x3F => {
                self.ppu.run_to(self.v, self.h);
                self.ppu.write(addr, value, self.v);
            }
            0x40..=0x7F => {
                self.sync_apu();
                self.apu.write(addr as usize & 3, value);
            }
            0x80 => {
                self.wram[self.wram_addr as usize] = value;
                self.wram_addr = (self.wram_addr + 1) & 0x1_FFFF;
            }
            0x81 => self.wram_addr = self.wram_addr & 0x1_FF00 | value as u32,
            0x82 => self.wram_addr = self.wram_addr & 0x1_00FF | (value as u32) << 8,
            0x83 => self.wram_addr = self.wram_addr & 0x0_FFFF | (value as u32 & 1) << 16,
            _ => {}
        }
    }

    /// The processor's own registers: `$4000-$43FF`.
    fn read_io(&mut self, addr: u16) -> u8 {
        match addr {
            0x4016 | 0x4017 => {
                let port = (addr & 1) as usize;
                let bit = self.pad_bit(port);
                if port == 0 { self.mdr & 0xFC | bit } else { self.mdr & 0xE0 | 0x1C | bit }
            }
            0x4210 => {
                self.disturb();
                let line = self.nmi_line;
                if !self.nmi_hold {
                    self.nmi_line = false;
                }
                self.mdr & 0x70 | (line as u8) << 7 | 0x02
            }
            0x4211 => {
                self.disturb();
                let line = self.irq_line;
                if !self.irq_hold {
                    self.irq_line = false;
                    self.irq_transition = false;
                }
                self.mdr & 0x7F | (line as u8) << 7
            }
            0x4212 => {
                let hblank = self.h <= 2 || self.h >= 1096;
                let vblank = self.v >= self.ppu.vdisp();
                let busy = self.auto_joy && self.auto_step < JOYPAD_IDLE;
                self.mdr & 0x3E | busy as u8 | (hblank as u8) << 6 | (vblank as u8) << 7
            }
            0x4213 => self.wrio,
            0x4214 => self.rddiv as u8,
            0x4215 => (self.rddiv >> 8) as u8,
            0x4216 => self.rdmpy as u8,
            0x4217 => (self.rdmpy >> 8) as u8,
            0x4218..=0x421F => {
                let pad = self.joy[(addr as usize - 0x4218) / 2];
                if addr & 1 == 0 { pad as u8 } else { (pad >> 8) as u8 }
            }
            0x4300..=0x437F => {
                let c = &self.dma[(addr as usize >> 4) & 7];
                match addr & 0x0F {
                    0x0 => c.control,
                    0x1 => c.target,
                    0x2 => c.source as u8,
                    0x3 => (c.source >> 8) as u8,
                    0x4 => c.source_bank,
                    0x5 => c.size as u8,
                    0x6 => (c.size >> 8) as u8,
                    0x7 => c.indirect_bank,
                    0x8 => c.table as u8,
                    0x9 => (c.table >> 8) as u8,
                    0xA => c.line_counter,
                    0xB | 0xF => c.unknown,
                    _ => self.mdr,
                }
            }
            _ => self.mdr,
        }
    }

    fn write_io(&mut self, addr: u16, value: u8) {
        match addr {
            0x4016 => {
                self.strobe = value & 1 != 0;
                self.latch();
            }
            0x4200 => {
                self.disturb();
                self.irq_lock = true;
                self.auto_joy = value & 0x01 != 0;
                if self.auto_step == 0 {
                    // The automatic read's latch is up: it follows this.
                    self.auto_latch = self.auto_joy;
                    self.latch();
                } else if !self.auto_joy && self.auto_step >= 2 {
                    self.auto_step = JOYPAD_IDLE;
                }
                self.irq_h = value & 0x10 != 0;
                self.irq_v = value & 0x20 != 0;
                if self.irq_v && !self.irq_h && self.irq_line {
                    self.irq_transition = true;
                } else if !self.irq_h && !self.irq_v {
                    self.irq_line = false;
                    self.irq_transition = false;
                }
                let enable = value & 0x80 != 0;
                if enable && !self.nmi_enable && self.nmi_line {
                    self.nmi_transition = true;
                }
                self.nmi_enable = enable;
            }
            0x4201 => {
                if self.wrio & 0x80 != 0 && value & 0x80 == 0 {
                    let (dot, v) = (self.latched_dot(), self.v);
                    self.ppu.latch_counters(dot, v);
                }
                self.wrio = value;
            }
            0x4202 => self.wrmpya = value,
            0x4203 => {
                self.rdmpy = 0;
                if self.mpy_steps == 0 && self.div_steps == 0 {
                    self.wrmpyb = value;
                    self.rddiv = (value as u16) << 8 | self.wrmpya as u16;
                    self.mpy_steps = 8;
                    self.shift = value as u32;
                }
            }
            0x4204 => self.wrdiva = self.wrdiva & 0xFF00 | value as u16,
            0x4205 => self.wrdiva = self.wrdiva & 0x00FF | (value as u16) << 8,
            0x4206 => {
                self.rdmpy = self.wrdiva;
                if self.mpy_steps == 0 && self.div_steps == 0 {
                    self.wrdivb = value;
                    self.div_steps = 16;
                    self.shift = (value as u32) << 16;
                }
            }
            0x4207..=0x420A => {
                self.disturb();
                match addr {
                    0x4207 => self.htime = self.htime & 0x100 | value as u16,
                    0x4208 => self.htime = self.htime & 0x0FF | (value as u16 & 1) << 8,
                    0x4209 => self.vtime = self.vtime & 0x100 | value as u16,
                    _ => self.vtime = self.vtime & 0x0FF | (value as u16 & 1) << 8,
                }
                // The timer is looked at as it's set.
                self.irq_poll();
            }
            0x420B => {
                self.dma_enable = value;
                if value != 0 {
                    self.dma_pending = true;
                }
            }
            0x420C => self.hdma_enable = value,
            0x420D => self.rom_fast = value & 1 != 0,
            0x4300..=0x437F => {
                let c = &mut self.dma[(addr as usize >> 4) & 7];
                match addr & 0x0F {
                    0x0 => c.control = value,
                    0x1 => c.target = value,
                    0x2 => c.source = c.source & 0xFF00 | value as u16,
                    0x3 => c.source = c.source & 0x00FF | (value as u16) << 8,
                    0x4 => c.source_bank = value,
                    0x5 => c.size = c.size & 0xFF00 | value as u16,
                    0x6 => c.size = c.size & 0x00FF | (value as u16) << 8,
                    0x7 => c.indirect_bank = value,
                    0x8 => c.table = c.table & 0xFF00 | value as u16,
                    0x9 => c.table = c.table & 0x00FF | (value as u16) << 8,
                    0xA => c.line_counter = value,
                    0xB | 0xF => c.unknown = value,
                    _ => {}
                }
            }
            _ => {}
        }
    }

    // ---- DMA ----

    fn dma_step(&mut self, clocks: u16) {
        self.dma_clocks += clocks as u32;
        self.step(clocks);
        // Each half of a byte's eight ticks.
        if clocks == 4 {
            self.sync_chip();
        }
    }

    /// At the start of each of the processor's cycles: a transfer that was
    /// asked for during the cycle before last begins here.
    fn dma_edge(&mut self) {
        if self.dma_active {
            if self.hdma_requested() {
                let mode = std::mem::take(&mut self.hdma_pending);
                if self.hdma_enable != 0 {
                    // Wait for DMA's clock, also when a transfer under
                    // way is being held up.
                    if self.dma_enable == 0 {
                        self.dma_align();
                    } else {
                        self.step(8 - (self.clock & 7) as u16);
                    }
                    self.hdma(mode);
                    if self.dma_enable == 0 {
                        self.dma_rejoin();
                        self.dma_active = false;
                    }
                } else if self.dma_enable == 0 {
                    // Turned off since it was asked for: nothing runs.
                    self.dma_active = false;
                }
            }
            if std::mem::take(&mut self.dma_pending) && self.dma_enable != 0 {
                self.dma_align();
                self.dma_run();
                self.dma_rejoin();
                self.dma_active = false;
            }
        }
        if !self.dma_active && (self.dma_pending || self.hdma_requested()) {
            self.dma_active = true;
        }
    }

    /// Whether HDMA's request can be seen yet: not on the very tick it
    /// was raised, and by a transfer under way only two of its bytes
    /// later.
    fn hdma_requested(&self) -> bool {
        if self.hdma_pending == 0 {
            return false;
        }
        let age = self.h.wrapping_sub(if self.hdma_pending == 1 { self.setup_at } else { HDMA_AT });
        if self.dma_transferring { age >= 16 } else { age != 0 }
    }

    /// Wait for DMA's clock of eight ticks.
    fn dma_align(&mut self) {
        self.dma_clocks = 0;
        self.dma_step(8 - (self.clock & 7) as u16);
        self.sync_chip();
    }

    /// Wait for the processor's own cycle to come round again.
    fn dma_rejoin(&mut self) {
        self.step(self.cycle - (self.dma_clocks % self.cycle as u32) as u16);
        self.sync_chip();
    }

    /// Whether DMA can reach an address on the A bus: not the B bus, nor
    /// the processor's own registers.
    fn valid_a(addr: u32) -> bool {
        !(addr & 0x40_FF00 == 0x2100 || addr & 0x40_FE00 == 0x4000 || addr & 0x40_FFE0 == 0x4200 || addr & 0x40_FF80 == 0x4300)
    }

    /// Move one byte of channel `i`, between `addr` and the B bus.
    fn transfer(&mut self, i: usize, addr: u32, index: u8) {
        let c = self.dma[i];
        let b = c.target.wrapping_add(PATTERNS[c.control as usize & 7][index as usize & 3]);
        self.mar = addr;
        // The work memory can't be moved to itself through its own port.
        let valid_b = b != 0x80 || (addr & 0xFE_0000 != 0x7E_0000 && addr & 0x40_E000 != 0);
        // The byte is read half way through its eight ticks and written
        // at their end.
        self.dma_step(4);
        if c.to_a() {
            let value = if valid_b { self.read_b(b) } else { 0 };
            self.mdr = value;
            self.dma_step(4);
            if Self::valid_a(addr) {
                self.store(addr, value);
            }
        } else {
            let value = if Self::valid_a(addr) { self.load(addr) } else { 0 };
            self.mdr = value;
            self.dma_step(4);
            if valid_b {
                self.write_b(b, value);
            }
        }
    }

    /// Between a transfer's bytes HDMA comes first when its time arrives
    /// (`dma_edge`), and may stop the channels under way.
    fn dma_run(&mut self) {
        self.dma_step(8);
        self.dma_edge();
        self.dma_transferring = true;
        for i in 0..8 {
            if self.dma_enable & 1 << i == 0 {
                continue;
            }
            self.dma_step(8);
            self.dma_edge();
            let mut index = 0;
            loop {
                let c = self.dma[i];
                self.transfer(i, (c.source_bank as u32) << 16 | c.source as u32, index);
                index = index.wrapping_add(1);
                let c = &mut self.dma[i];
                if c.control & 0x08 == 0 {
                    c.source = if c.control & 0x10 != 0 { c.source.wrapping_sub(1) } else { c.source.wrapping_add(1) };
                }
                self.dma_edge();
                // A channel HDMA stopped keeps the count it had.
                if self.dma_enable & 1 << i == 0 {
                    break;
                }
                let c = &mut self.dma[i];
                c.size = c.size.wrapping_sub(1);
                if c.size == 0 {
                    break;
                }
            }
            self.dma_enable &= !(1 << i);
        }
        self.dma_transferring = false;
    }

    fn hdma(&mut self, mode: u8) {
        self.dma_step(8);
        if mode == 1 {
            for i in 0..8 {
                self.dma[i].do_transfer = true;
                if self.hdma_enable & 1 << i == 0 {
                    continue;
                }
                self.dma_enable &= !(1 << i);
                self.dma[i].table = self.dma[i].source;
                self.dma[i].line_counter = 0;
                self.hdma_reload(i);
            }
            return;
        }
        for i in 0..8 {
            let c = self.dma[i];
            if self.hdma_enable & 1 << i == 0 || c.completed {
                continue;
            }
            self.dma_enable &= !(1 << i);
            if !c.do_transfer {
                continue;
            }
            for index in 0..LENGTHS[c.control as usize & 7] {
                let c = &mut self.dma[i];
                let addr = if c.indirect() {
                    let at = (c.indirect_bank as u32) << 16 | c.size as u32;
                    c.size = c.size.wrapping_add(1);
                    at
                } else {
                    let at = (c.source_bank as u32) << 16 | c.table as u32;
                    c.table = c.table.wrapping_add(1);
                    at
                };
                self.transfer(i, addr, index);
            }
        }
        for i in 0..8 {
            if self.hdma_enable & 1 << i == 0 || self.dma[i].completed {
                continue;
            }
            let c = &mut self.dma[i];
            c.line_counter = c.line_counter.wrapping_sub(1);
            c.do_transfer = c.line_counter & 0x80 != 0;
            self.hdma_reload(i);
        }
    }

    /// Read the table's next entry when a channel's count has run out.
    fn hdma_reload(&mut self, i: usize) {
        let c = self.dma[i];
        let value = self.dma_read((c.source_bank as u32) << 16 | c.table as u32);
        if c.line_counter & 0x7F != 0 {
            return;
        }
        let next = |bus: &mut Self| {
            let c = &mut bus.dma[i];
            let at = (c.source_bank as u32) << 16 | c.table as u32;
            c.table = c.table.wrapping_add(1);
            at
        };
        next(self);
        let c = &mut self.dma[i];
        c.line_counter = value;
        c.completed = value == 0;
        c.do_transfer = !c.completed;
        if !c.indirect() {
            return;
        }
        let at = next(self);
        let high = self.dma_read(at);
        self.dma[i].size = (high as u16) << 8;
        // The last channel, at its table's end, reads only one byte.
        let last = !(i + 1..8).any(|n| self.hdma_enable & 1 << n != 0 && !self.dma[n].completed);
        if self.dma[i].completed && last {
            return;
        }
        let at = next(self);
        let high = self.dma_read(at);
        self.dma[i].size = (high as u16) << 8 | self.dma[i].size >> 8;
    }

    /// A byte of an HDMA table: eight ticks, read half way.
    fn dma_read(&mut self, addr: u32) -> u8 {
        self.mar = addr;
        self.dma_step(4);
        self.mdr = if Self::valid_a(addr) { self.load(addr) } else { 0 };
        self.dma_step(4);
        self.mdr
    }

    pub fn save_state(&self, w: &mut StateWriter) {
        w.bytes(&self.wram);
        w.blob(&self.cart.ram);
        for v in [self.h, self.v, self.line_len, self.prev_line_len, self.prev_v, self.cycle, self.htime, self.vtime, self.wrdiva, self.rddiv, self.rdmpy, self.pads[0], self.pads[1], self.joy[0], self.joy[1], self.joy[2], self.joy[3], self.serial[0], self.serial[1], self.refresh_at, self.setup_at] {
            w.u16(v);
        }
        for v in [self.clock, self.apu_behind] {
            w.u64(v);
        }
        for v in [self.wram_addr, self.shift, self.dma_clocks] {
            w.u32(v);
        }
        for v in [self.mdr, self.wrmpya, self.wrmpyb, self.wrdivb, self.mpy_steps, self.div_steps, self.wrio, self.dma_enable, self.hdma_enable, self.hdma_pending, self.auto_step, self.auto_bits[0], self.auto_bits[1], self.frames_ready] {
            w.u8(v);
        }
        for v in [self.nmi_enable, self.nmi_valid, self.nmi_line, self.nmi_hold, self.nmi_transition, self.irq_h, self.irq_v, self.irq_valid, self.irq_line, self.irq_hold, self.irq_transition, self.rom_fast, self.auto_joy, self.auto_latch, self.latched, self.strobe, self.dma_pending, self.dma_active, self.refreshed, self.hdma_done, self.setup_done] {
            w.bool(v);
        }
        for c in &self.dma {
            w.bytes(&[c.control, c.target, c.source_bank, c.indirect_bank, c.line_counter, c.unknown, c.completed as u8, c.do_transfer as u8]);
            for v in [c.source, c.size, c.table] {
                w.u16(v);
            }
        }
        self.ppu.save_state(w);
        self.apu.save_state(w);
        if self.cart.has_processor() {
            w.u64(self.chip_behind);
            w.u32(self.mar);
        }
        self.cart.save_state(w);
        self.ports.save_state(w);
    }

    /// `ports`: whether the state has the controller ports' part, which
    /// older ones lack.
    pub fn load_state(&mut self, r: &mut StateReader, ports: bool) -> Result<(), StateError> {
        r.bytes_into(&mut self.wram)?;
        let ram = r.blob()?;
        if ram.len() == self.cart.ram.len() {
            self.cart.ram.copy_from_slice(ram);
        }
        let [pad0, pad1] = &mut self.pads;
        let [joy0, joy1, joy2, joy3] = &mut self.joy;
        let [serial0, serial1] = &mut self.serial;
        let [bits0, bits1] = &mut self.auto_bits;
        for v in [&mut self.h, &mut self.v, &mut self.line_len, &mut self.prev_line_len, &mut self.prev_v, &mut self.cycle, &mut self.htime, &mut self.vtime, &mut self.wrdiva, &mut self.rddiv, &mut self.rdmpy, pad0, pad1, joy0, joy1, joy2, joy3, serial0, serial1, &mut self.refresh_at, &mut self.setup_at] {
            *v = r.u16()?;
        }
        for v in [&mut self.clock, &mut self.apu_behind] {
            *v = r.u64()?;
        }
        for v in [&mut self.wram_addr, &mut self.shift, &mut self.dma_clocks] {
            *v = r.u32()?;
        }
        for v in [&mut self.mdr, &mut self.wrmpya, &mut self.wrmpyb, &mut self.wrdivb, &mut self.mpy_steps, &mut self.div_steps, &mut self.wrio, &mut self.dma_enable, &mut self.hdma_enable, &mut self.hdma_pending, &mut self.auto_step, bits0, bits1, &mut self.frames_ready] {
            *v = r.u8()?;
        }
        for v in [&mut self.nmi_enable, &mut self.nmi_valid, &mut self.nmi_line, &mut self.nmi_hold, &mut self.nmi_transition, &mut self.irq_h, &mut self.irq_v, &mut self.irq_valid, &mut self.irq_line, &mut self.irq_hold, &mut self.irq_transition, &mut self.rom_fast, &mut self.auto_joy, &mut self.auto_latch, &mut self.latched, &mut self.strobe, &mut self.dma_pending, &mut self.dma_active, &mut self.refreshed, &mut self.hdma_done, &mut self.setup_done] {
            *v = r.bool()?;
        }
        for c in &mut self.dma {
            let mut bytes = [0; 8];
            r.bytes_into(&mut bytes)?;
            [c.control, c.target, c.source_bank, c.indirect_bank, c.line_counter, c.unknown] = [bytes[0], bytes[1], bytes[2], bytes[3], bytes[4], bytes[5]];
            c.completed = bytes[6] != 0;
            c.do_transfer = bytes[7] != 0;
            for v in [&mut c.source, &mut c.size, &mut c.table] {
                *v = r.u16()?;
            }
        }
        // Keep what's read within what the clock can be.
        self.line_len = if self.line_len == SHORT_LINE { SHORT_LINE } else { LINE };
        self.prev_line_len = if self.prev_line_len == SHORT_LINE { SHORT_LINE } else { LINE };
        self.h = self.h.min(self.line_len - 2) & !1;
        self.v = self.v.min(311);
        self.cycle = if matches!(self.cycle, 6 | 8 | 12) { self.cycle } else { 8 };
        self.wram_addr &= 0x1_FFFF;
        self.mpy_steps = self.mpy_steps.min(8);
        self.div_steps = self.div_steps.min(16);
        self.hdma_pending = self.hdma_pending.min(2);
        self.auto_step = self.auto_step.min(JOYPAD_IDLE);
        self.refresh_at = self.refresh_at.clamp(530, 538) & !1;
        self.setup_at = self.setup_at.clamp(12, 20) & !1;
        self.apu_behind = self.apu_behind.min(1 << 20);
        self.frames_ready = self.frames_ready.min(3);
        self.disturb();
        self.ppu.load_state(r)?;
        self.apu.load_state(r)?;
        if self.cart.has_processor() {
            // Never more than a few cycles' worth.
            self.chip_behind = r.u64()?.min(4096);
            self.mar = r.u32()? & 0xFF_FFFF;
        }
        self.cart.load_state(r)?;
        if ports {
            self.ports.load_state(r)?;
        }
        Ok(())
    }
}

impl wdc65816::Bus for Bus {
    fn read(&mut self, addr: u32) -> u8 {
        self.cycle = self.speed(addr);
        self.dma_edge();
        self.mar = addr;
        self.step(self.cycle - 4);
        self.sync_chip();
        self.irq_lock = false;
        let value = self.load(addr);
        // The processor's own registers don't drive the bus.
        if addr & 0x40_FC00 != 0x4000 {
            self.mdr = value;
        }
        self.step(4);
        self.alu();
        value
    }

    fn write(&mut self, addr: u32, value: u8) {
        self.alu();
        self.cycle = self.speed(addr);
        self.dma_edge();
        self.mar = addr;
        self.step(self.cycle);
        self.sync_chip();
        self.mdr = value;
        self.irq_lock = false;
        self.store(addr, value);
    }

    fn idle(&mut self) {
        self.cycle = 6;
        self.dma_edge();
        self.step(6);
        self.irq_lock = false;
        self.alu();
    }

    fn nmi(&mut self) -> bool {
        !self.irq_lock && std::mem::take(&mut self.nmi_transition)
    }

    fn irq(&mut self) -> bool {
        !self.irq_lock && (self.irq_transition || self.cart.irq())
    }
}

