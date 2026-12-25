//! Everything the CPU reaches, and the clock.
//!
//! Each access takes the cycles its part of memory takes, and the rest of
//! the machine runs for that long before it happens:
//!
//! - **Wait states.** The 256 KiB of work RAM takes 3 cycles an access, a
//!   cartridge what `WAITCNT` says for the first and the following
//!   accesses, and 32 bits take two accesses on a 16-bit bus.
//! - **The prefetch buffer** reads ahead in the cartridge while the bus is
//!   free, so code there often gets its instructions in one cycle. The
//!   rules are NanoBoyAdvance's (GPL-3.0-or-later).
//! - **Open bus.** Where nothing answers, the last instruction fetched is
//!   still on the bus. The BIOS can be read only by code inside it;
//!   anything else gets the last word the BIOS read of itself.
//!
//! Not here yet: saves other than plain RAM, sound, the serial port, and
//! the extra cycle an access to video memory takes while the picture reads
//! it.

use tessera_core::{StateError, StateReader, StateWriter};
use tessera_cpu::arm7tdmi::{Access, ArmBus};

use crate::apu::Apu;
use crate::hardware::{self, Hardware};

#[path = "serial.rs"]
pub mod serial;
use serial::Serial;
#[path = "wireless.rs"]
pub mod wireless;
use crate::ppu::{HEIGHT, Memory, Ppu};
use crate::save::{Kind, Save};

/// Cycles in a line, and where its visible part and the wait before
/// horizontal blank end.
const LINE: u64 = 1232;
const HBLANK_AT: u64 = 1007;
const LINES: u16 = 228;

pub const IRQ_VBLANK: u32 = 0;
pub const IRQ_HBLANK: u32 = 1;
pub const IRQ_VCOUNT: u32 = 2;
pub const IRQ_TIMER: u32 = 3;
pub const IRQ_DMA: u32 = 8;
pub const IRQ_KEYPAD: u32 = 12;

/// When a DMA channel starts: bits 12 and 13 of its control register.
const NOW: u16 = 0;
const AT_VBLANK: u16 = 1;
const AT_HBLANK: u16 = 2;
const SPECIAL: u16 = 3;

/// Things that happen at a set time. Most are a register or a flag
/// catching up with what caused it a cycle or a few before.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Event {
    LineStart,
    Hblank,
    HblankIrq,
    VblankIrq,
    VcountCheck,
    VcountIrq,
    /// `IE`, `IF` and `IME` take what was written or raised.
    IrqCommit,
    IrqAvailable(bool),
    IrqLine(bool),
    TimerControl(u8, u16),
    TimerReload(u8, u16),
    DmaStart(u8),
    /// A serial transfer ends.
    Serial,
    /// A Wireless Adapter's turn with the clock.
    Adapter,
}

impl Event {
    fn code(self) -> (u8, u8, u16) {
        match self {
            Event::LineStart => (0, 0, 0),
            Event::Hblank => (1, 0, 0),
            Event::HblankIrq => (2, 0, 0),
            Event::VblankIrq => (3, 0, 0),
            Event::VcountCheck => (4, 0, 0),
            Event::VcountIrq => (5, 0, 0),
            Event::IrqCommit => (6, 0, 0),
            Event::IrqAvailable(on) => (7, on as u8, 0),
            Event::IrqLine(on) => (8, on as u8, 0),
            Event::TimerControl(i, v) => (9, i, v),
            Event::TimerReload(i, v) => (10, i, v),
            Event::DmaStart(i) => (11, i, 0),
            Event::Serial => (12, 0, 0),
            Event::Adapter => (13, 0, 0),
        }
    }

    fn from_code(kind: u8, a: u8, b: u16) -> Self {
        match kind {
            0 => Event::LineStart,
            1 => Event::Hblank,
            2 => Event::HblankIrq,
            3 => Event::VblankIrq,
            4 => Event::VcountCheck,
            5 => Event::VcountIrq,
            6 => Event::IrqCommit,
            7 => Event::IrqAvailable(a != 0),
            8 => Event::IrqLine(a != 0),
            9 => Event::TimerControl(a & 3, b),
            10 => Event::TimerReload(a & 3, b),
            12 => Event::Serial,
            13 => Event::Adapter,
            _ => Event::DmaStart(a & 3),
        }
    }
}

#[derive(Clone, Copy, Default)]
struct Timer {
    reload: u16,
    control: u16,
    /// The count at `since`.
    counter: u16,
    since: u64,
}

impl Timer {
    fn running(&self) -> bool {
        self.control & 0x80 != 0
    }

    fn shift(&self) -> u32 {
        [0, 6, 8, 10][(self.control & 3) as usize]
    }
}

#[derive(Clone, Copy, Default)]
struct Dma {
    source: u32,
    dest: u32,
    count: u16,
    control: u16,
    /// Where the transfer has got to.
    from: u32,
    to: u32,
    left: u32,
    waiting: bool,
    /// The last value moved: what a source nothing answers at reads as.
    latch: u32,
}

/// The cartridge reader that runs ahead of the CPU.
#[derive(Clone, Copy, Default)]
struct Prefetch {
    active: bool,
    thumb: bool,
    /// The next address the CPU can take from the buffer, and the one
    /// being read.
    head: u32,
    last: u32,
    count: u32,
    capacity: u32,
    width: u32,
    countdown: i32,
    duty: i32,
}

pub struct Bus {
    pub ppu: Ppu,
    pub apu: Apu,
    pub bios: Box<[u8; 0x4000]>,
    pub ewram: Box<[u8; 0x40000]>,
    pub iwram: Box<[u8; 0x8000]>,
    pub rom: Vec<u8>,
    pub save: Save,
    pub hardware: Hardware,
    pub serial: Serial,
    /// A Wireless Adapter on the serial port, in place of a cable.
    pub adapter: Option<wireless::Adapter>,
    /// The registers as last written, a byte each.
    io: Box<[u8; 0x400]>,

    pub now: u64,
    next_event: u64,
    events: Vec<(u64, Event)>,
    in_hblank: bool,
    vcount_match: bool,
    pub frame_done: bool,

    /// `IE`, `IF` and `IME` as they read, and as last written or raised: a
    /// cycle ahead.
    pub ie: u16,
    pub irq_flags: u16,
    pub ime: bool,
    shadow_ie: u16,
    shadow_if: u16,
    shadow_ime: bool,
    /// An enabled interrupt waits, and the CPU's line, each with what it's
    /// about to become.
    available: bool,
    will_be_available: bool,
    cpu_line: bool,
    will_be_line: bool,
    pub halted: bool,
    /// A DMA has the bus, and whether it made the last access.
    in_dma: bool,
    last_dma: bool,
    /// The cartridge counts addresses itself: told one only when an access
    /// starts over, it goes on from there. A DMA can ask it to go on from
    /// somewhere else than the address it means, and gets what the
    /// cartridge had next. `rom_shift` is how far apart the two are.
    cart_addr: u32,
    rom_shift: u32,
    /// Where the last cartridge access ended.
    rom_next: u32,
    /// Cycles of its own the CPU still has for nothing, after a DMA.
    free_idles: u32,
    /// The video capture channel was on when the last picture ended: only
    /// then does it run in this one.
    capture: bool,
    waitcnt: u16,
    postflg: u8,
    /// Buttons held, a bit each as `KEYINPUT` has them.
    pub keys: u16,
    keycnt: u16,

    timers: [Timer; 4],
    dma: [Dma; 4],
    prefetch: Prefetch,
    /// The address and width of the last instruction fetch, and what it
    /// read, for open bus and the BIOS's lock.
    code_addr: u32,
    code_thumb: bool,
    open: u32,
    pub bios_latch: u32,
}

/// How long the first two fetches from the cartridge take.
const HANDOVER_FETCHES: u32 = 14;

impl Bus {
    pub fn new(rom: Vec<u8>) -> Self {
        let mut bus = Self {
            ppu: Ppu::new(),
            apu: Apu::new(),
            bios: Box::new([0; 0x4000]),
            ewram: Box::new([0; 0x40000]),
            iwram: Box::new([0; 0x8000]),
            hardware: Hardware::new(hardware::detect(&rom)),
            serial: Serial::new(),
            adapter: None,
            rom,
            save: Save::new(Kind::None),
            io: Box::new([0; 0x400]),
            now: 0,
            next_event: 0,
            events: vec![(1, Event::VcountCheck), (HBLANK_AT, Event::Hblank), (LINE, Event::LineStart)],
            in_hblank: false,
            vcount_match: false,
            frame_done: false,
            ie: 0,
            irq_flags: 0,
            ime: false,
            shadow_ie: 0,
            shadow_if: 0,
            shadow_ime: false,
            available: false,
            will_be_available: false,
            cpu_line: false,
            will_be_line: false,
            halted: false,
            in_dma: false,
            last_dma: false,
            cart_addr: 0,
            rom_shift: 0,
            rom_next: 0,
            free_idles: 0,
            capture: false,
            waitcnt: 0,
            postflg: 0,
            keys: 0,
            keycnt: 0,
            timers: [Timer::default(); 4],
            dma: [Dma::default(); 4],
            prefetch: Prefetch::default(),
            code_addr: 0,
            code_thumb: false,
            open: 0,
            bios_latch: 0,
        };
        bus.hardware.show(&mut bus.rom);
        bus.schedule();
        bus
    }

    /// The registers as the BIOS leaves them for a game.
    /// The machine as the handheld's BIOS leaves it for the game, measured
    /// by running that BIOS here: partway down a frame, which a game that
    /// turns interrupts on before it's ready for them can depend on.
    pub fn skip_bios(&mut self) {
        // Line 126, 841 cycles in, less the game's first two fetches.
        self.step(126 * 1232 + 841 - HANDOVER_FETCHES);
        self.postflg = 1;
        self.bios_latch = 0xE129_F000;
        // The sound's mixing as the startup tune left it, the sound bias,
        // and the serial port in general-purpose mode.
        self.apu.write(0x82, 0x0E);
        self.apu.write(0x83, 0x88);
        self.apu.write(0x89, 0x02);
        self.io[0x135] = 0x80;
    }

    pub fn raise(&mut self, irq: u32) {
        self.raise_at(self.now, irq);
    }

    /// An interrupt asked for at `at`: it shows in `IF` a cycle later.
    fn raise_at(&mut self, at: u64, irq: u32) {
        self.shadow_if |= 1 << irq;
        self.add(at + 1, Event::IrqCommit);
    }

    /// The CPU's IRQ line: three cycles behind what sets it.
    pub fn irq_line(&self) -> bool {
        self.cpu_line
    }

    /// An enabled interrupt is waiting: what ends `HALT`, whether or not
    /// interrupts are on.
    pub fn wake(&self) -> bool {
        self.available
    }

    // ---- The clock ----

    fn add(&mut self, at: u64, event: Event) {
        self.events.push((at, event));
        self.next_event = self.next_event.min(at);
    }

    fn schedule(&mut self) {
        let mut next = self.events.iter().map(|e| e.0).min().unwrap_or(u64::MAX);
        for i in 0..4 {
            if let Some(t) = self.timer_overflow_at(i) {
                next = next.min(t);
            }
        }
        self.next_event = next;
    }

    /// Run the machine for `cycles`. This is on the way of every access,
    /// so what's seldom needed is kept out of it.
    #[inline]
    fn step(&mut self, cycles: u32) {
        self.now += cycles as u64;
        if self.prefetch.active {
            self.prefetch.countdown -= cycles as i32;
            if self.prefetch.countdown <= 0 {
                self.prefetch_fills();
            }
        }
        if self.now >= self.next_event {
            self.run_events();
        }
    }

    /// The prefetch finished a read, or several.
    #[inline]
    fn prefetch_fills(&mut self) {
        while self.prefetch.countdown <= 0 {
            self.prefetch.count += 1;
            if self.waitcnt & 0x4000 != 0 && self.prefetch.count < self.prefetch.capacity {
                self.prefetch.last = self.prefetch.last.wrapping_add(self.prefetch.width);
                self.prefetch.countdown += self.prefetch.duty;
            } else {
                self.prefetch.active = false;
                break;
            }
        }
    }

    /// Time the CPU spends where it isn't followed: in a BIOS call that
    /// is answered at once.
    pub fn stall(&mut self, cycles: u32) {
        self.step(cycles);
    }

    /// The CPU starts again, a cycle after what woke it.
    pub fn leave_halt(&mut self) {
        self.halted = false;
        self.step(1);
    }

    /// With the CPU halted: on to whatever happens next.
    /// On to the next thing due, or to `at` if that's sooner.
    pub fn skip_toward(&mut self, at: u64) {
        let wait = self.next_event.min(at).saturating_sub(self.now).clamp(1, LINE);
        self.step(wait as u32);
    }

    pub fn skip_to_event(&mut self) {
        let wait = self.next_event.saturating_sub(self.now).clamp(1, LINE);
        self.step(wait as u32);
    }

    #[cold]
    #[inline(never)]
    fn run_events(&mut self) {
        loop {
            // The earliest thing due; of two at one time, the one asked
            // for first, and a timer's overflow before either.
            let mut due: Option<(u64, usize)> = None;
            for (n, e) in self.events.iter().enumerate() {
                if e.0 <= self.now && due.is_none_or(|(at, _)| e.0 < at) {
                    due = Some((e.0, n));
                }
            }
            let mut timer = None;
            for i in 0..4 {
                if let Some(t) = self.timer_overflow_at(i).filter(|&t| t <= self.now)
                    && due.is_none_or(|(at, _)| t <= at)
                    && timer.is_none_or(|(at, _)| t < at)
                {
                    timer = Some((t, i));
                }
            }
            if let Some((at, i)) = timer {
                self.timer_overflow(i, at);
            } else if let Some((at, n)) = due {
                let event = self.events.remove(n).1;
                self.event(at, event);
            } else {
                break;
            }
        }
        self.schedule();
    }

    fn event(&mut self, at: u64, event: Event) {
        match event {
            Event::LineStart => self.line_start(at),
            Event::Hblank => {
                self.in_hblank = true;
                if (self.ppu.vcount as usize) < HEIGHT {
                    self.ask_dma(at, AT_HBLANK);
                }
                self.add(at + 1, Event::HblankIrq);
            }
            Event::HblankIrq => {
                if self.ppu.dispstat & 0x10 != 0 {
                    self.raise_at(at, IRQ_HBLANK);
                }
            }
            Event::VblankIrq => {
                if self.ppu.dispstat & 0x08 != 0 {
                    self.raise_at(at, IRQ_VBLANK);
                }
            }
            Event::VcountCheck => {
                let matches = self.ppu.vcount == self.ppu.dispstat >> 8;
                if matches && !self.vcount_match && self.ppu.dispstat & 0x20 != 0 {
                    self.add(at + 1, Event::VcountIrq);
                }
                self.vcount_match = matches;
            }
            Event::VcountIrq => self.raise_at(at, IRQ_VCOUNT),
            Event::IrqCommit => {
                (self.ie, self.irq_flags, self.ime) = (self.shadow_ie, self.shadow_if, self.shadow_ime);
                let available = self.ie & self.irq_flags != 0;
                if available != self.will_be_available {
                    self.will_be_available = available;
                    self.add(at + 1, Event::IrqAvailable(available));
                }
                let line = self.ime && available;
                if line != self.will_be_line {
                    self.will_be_line = line;
                    self.add(at + 2, Event::IrqLine(line));
                }
            }
            Event::IrqAvailable(on) => self.available = on,
            Event::IrqLine(on) => self.cpu_line = on,
            Event::TimerControl(i, value) => self.timer_control(i as usize, value, at),
            Event::TimerReload(i, value) => self.timers[i as usize].reload = value,
            Event::Serial => self.serial_done(at),
            Event::Adapter => self.adapter_clock(),
            Event::DmaStart(i) => {
                let d = &mut self.dma[i as usize];
                d.waiting = d.control & 0x8000 != 0;
            }
        }
    }

    // ---- The picture's timing ----

    /// A line begins. Its flags and interrupts each have their own cycle.
    fn line_start(&mut self, at: u64) {
        let line = (self.ppu.vcount + 1) % LINES;
        self.ppu.begin_line(at, line);
        self.in_hblank = false;
        if line == 160 {
            self.frame_done = true;
            self.ask_dma(at, AT_VBLANK);
            self.add(at + 1, Event::VblankIrq);
        }
        // The video capture channel: a transfer a line from 2 to 161.
        let capturing = self.dma[3].control & 0xB000 == 0xB000;
        match line {
            2..=161 if capturing && self.capture => self.add(at + 3 + 2, Event::DmaStart(3)),
            162 if capturing && self.capture => self.dma[3].control &= !0x8000,
            163 => self.capture = capturing,
            _ => {}
        }
        self.add(at + 1, Event::VcountCheck);
        self.add(at + HBLANK_AT, Event::Hblank);
        self.add(at + LINE, Event::LineStart);
    }

    fn dispstat(&self) -> u16 {
        let vblank = (160..227).contains(&self.ppu.vcount) as u16;
        self.ppu.dispstat | vblank | (self.in_hblank as u16) << 1 | (self.vcount_match as u16) << 2
    }

    // ---- Timers ----

    fn cascades(&self, i: usize) -> bool {
        i > 0 && self.timers[i].control & 4 != 0
    }

    fn timer_at(&self, i: usize, now: u64) -> u16 {
        let t = &self.timers[i];
        if !t.running() || self.cascades(i) || now < t.since {
            return t.counter;
        }
        t.counter.wrapping_add(((now - t.since) >> t.shift()) as u16)
    }

    fn timer_overflow_at(&self, i: usize) -> Option<u64> {
        let t = &self.timers[i];
        (t.running() && !self.cascades(i)).then(|| t.since + ((0x1_0000 - t.counter as u64) << t.shift()))
    }

    fn timer_overflow(&mut self, i: usize, at: u64) {
        let t = &mut self.timers[i];
        t.counter = t.reload;
        t.since = at;
        if t.control & 0x40 != 0 {
            self.raise_at(at, IRQ_TIMER + i as u32);
        }
        // The first two play the sound FIFOs.
        if i < 2 {
            let asks = self.apu.timer_overflow(i, at);
            for n in 0..2 {
                if asks & (1 << n) != 0 {
                    self.ask_fifo_dma(at, n);
                }
            }
        }
        if i < 3 && self.timers[i + 1].running() && self.cascades(i + 1) {
            let next = &mut self.timers[i + 1];
            next.counter = next.counter.wrapping_add(1);
            if next.counter == 0 {
                self.timer_overflow(i + 1, at);
            }
        }
    }

    /// A write to a timer's control lands a cycle after it's made.
    fn timer_control(&mut self, i: usize, value: u16, at: u64) {
        let was = self.timers[i];
        let count = self.timer_at(i, at);
        let t = &mut self.timers[i];
        t.control = value & 0xC7;
        // Its divider is the machine's clock: it counts on that beat, from
        // a cycle on.
        let on_beat = at & ((1u64 << t.shift()) - 1) == 0;
        let beat = at + 1 - (at & ((1u64 << t.shift()) - 1));
        let cascades = i > 0 && t.control & 4 != 0;
        if t.running() && !was.running() && !cascades && count == 0xFFFF && on_beat {
            // A timer started takes a cycle to load what it counts from,
            // and can count in that cycle from where it was stopped: at
            // 0xFFFF it overflows, with all that an overflow does, and
            // loads then. (Found by Alyosha; as NanoBoyAdvance has it,
            // and its `tick-before-reload` test wants it.)
            t.counter = count;
            t.since = at;
        } else if t.running() && !was.running() {
            t.counter = t.reload;
            t.since = beat;
        } else if t.running() && t.shift() != was.shift() {
            t.counter = count;
            t.since = beat;
        } else {
            // Nothing about its counting changed: keep its beat.
            t.counter = count;
            t.since = if at < was.since { was.since } else { at - ((at - was.since) & ((1u64 << was.shift()) - 1)) };
        }
    }

    // ---- DMA ----

    fn write_dma_control(&mut self, i: usize, value: u16) {
        let was = self.dma[i].control;
        let d = &mut self.dma[i];
        d.control = value & if i == 3 { 0xFFE0 } else { 0xF7E0 };
        if d.control & 0x8000 == 0 {
            d.waiting = false;
            return;
        }
        if was & 0x8000 == 0 {
            let align = if d.control & 0x400 != 0 { !3 } else { !1 };
            d.from = d.source & align & if i == 0 { 0x07FF_FFFF } else { 0x0FFF_FFFF };
            d.to = d.dest & align & if i == 3 { 0x0FFF_FFFF } else { 0x07FF_FFFF };
            d.left = Self::dma_length(i, d.count);
            let (from, to, left, now) = (d.from, d.to, d.left, d.control >> 12 & 3 == NOW);
            // A transfer to or from the EEPROM: its length says which size
            // of chip the game was written for.
            if i == 3 && (self.eeprom_at(to) && to >> 24 == 0x0D || self.eeprom_at(from) && from >> 24 == 0x0D) {
                self.save.eeprom_transfer(left);
            }
            if now {
                self.add(self.now + 2, Event::DmaStart(i as u8));
            }
        }
    }

    fn dma_length(i: usize, count: u16) -> u32 {
        match (count, i) {
            (0, 3) => 0x1_0000,
            (n, 3) => n as u32,
            (n, _) if n & 0x3FFF == 0 => 0x4000,
            (n, _) => n as u32 & 0x3FFF,
        }
    }

    /// The picture reached the point channels of this kind wait for: they
    /// start two cycles on.
    fn ask_dma(&mut self, at: u64, timing: u16) {
        for i in 0..4 {
            let d = &self.dma[i];
            if d.control & 0x8000 != 0 && d.control >> 12 & 3 == timing {
                self.add(at + 2, Event::DmaStart(i as u8));
            }
        }
    }

    /// A sound FIFO runs low: the channel pointed at it sends four words.
    fn ask_fifo_dma(&mut self, at: u64, fifo: u32) {
        for i in 1..3 {
            let d = &mut self.dma[i];
            if d.control & 0x8000 != 0 && d.control >> 12 & 3 == SPECIAL && d.to & !3 == 0x0400_00A0 + fifo * 4 {
                d.left = 4;
                self.add(at + 2, Event::DmaStart(i as u8));
            }
        }
    }

    pub fn dma_waiting(&self) -> bool {
        self.dma.iter().any(|d| d.waiting)
    }

    /// Run the channels that wait, the first of them first. The CPU stands
    /// still, with a cycle before and a cycle after.
    /// Returns how long the DMA itself had the bus.
    pub fn run_dma(&mut self) -> u32 {
        let was_halted = self.halted;
        let before = self.now;
        self.in_dma = true;
        self.step(1);
        while let Some(i) = self.dma.iter().position(|d| d.waiting) {
            self.run_channel(i);
        }
        // A DMA that wrote the register that halts the CPU stops the
        // machine where it is: the DMA's last cycle, and the rest of the
        // instruction it came in the middle of, come after what wakes it.
        // (Not past the end of a frame, which whoever runs the machine
        // has to see.)
        let mut slept = 0;
        if self.halted && !was_halted {
            let from = self.now;
            while self.halted && !self.frame_done {
                if self.dma.iter().any(|d| d.waiting) {
                    let i = self.dma.iter().position(|d| d.waiting).unwrap();
                    self.run_channel(i);
                } else if self.wake() {
                    self.leave_halt();
                } else {
                    self.skip_to_event();
                }
            }
            slept = self.now - from;
        }
        self.step(1);
        self.in_dma = false;
        (self.now - before - slept) as u32
    }

    fn run_channel(&mut self, i: usize) {
        // To a sound FIFO: words, always to the same place.
        let fifo = (i == 1 || i == 2) && self.dma[i].control >> 12 & 3 == SPECIAL;
        let wide = self.dma[i].control & 0x400 != 0 || fifo;
        let size: u32 = if wide { 4 } else { 2 };
        let step = |mode: u16, dest: bool| match mode {
            1 => size.wrapping_neg(),
            2 => 0,
            3 if !dest => 0,
            _ => size,
        };
        let (to_step, from_step) = (step(self.dma[i].control >> 5 & 3, true), step(self.dma[i].control >> 7 & 3, false));
        let to_step = if fifo { 0 } else { to_step };
        // The first access that reaches the cartridge starts over there;
        // the rest follow on.
        let mut first = true;
        let mut access = |addr: u32| {
            let in_rom = (0x08..=0x0D).contains(&(addr >> 24));
            let seq = !(in_rom && first);
            first &= !in_rom;
            Access { seq, code: false }
        };
        while self.dma[i].left > 0 {
            // A channel before this one goes first, between two moves.
            if self.dma[..i].iter().any(|d| d.waiting) {
                return;
            }
            let (from, to) = (self.dma[i].from, self.dma[i].to);
            // Below work RAM nothing answers a DMA: it moves what it read
            // last, in a cycle.
            let valid = from >= 0x0200_0000;
            let value = if !valid {
                self.step(1);
                self.dma[i].latch
            } else if wide {
                let a = access(from);
                self.read(from, 4, a)
            } else {
                let a = access(from);
                // A halfword shows on both halves of the bus. (A save
                // chip's byte already fills all of what was read.)
                (self.read(from, 2, a) & 0xFFFF) * 0x1_0001
            };
            self.dma[i].latch = value;
            // And it's what the bus holds when the DMA is over: a read of
            // nothing by the instruction it came in the middle of gets
            // this, where it would have got the instruction fetched
            // after it. (*Hello Kitty Collection: Miracle Fashion Maker*
            // goes round a list through memory that isn't there until
            // one of sound's DMAs leaves it a zero: mGBA's "infinite loop
            // holy grail".)
            self.open = value;
            let a = access(to);
            if wide {
                self.write(to, 4, value, a);
            } else {
                self.write(to, 2, (value >> ((to & 2) * 8)) & 0xFFFF, a);
            }
            let d = &mut self.dma[i];
            d.from = from.wrapping_add(from_step);
            d.to = to.wrapping_add(to_step);
            d.left -= 1;
        }
        let d = &mut self.dma[i];
        d.waiting = false;
        let irq = d.control & 0x4000 != 0;
        if d.control & 0x200 != 0 && d.control >> 12 & 3 != NOW {
            d.left = Self::dma_length(i, d.count);
            if d.control >> 5 & 3 == 3 {
                let align = if wide { !3 } else { !1 };
                d.to = d.dest & align & if i == 3 { 0x0FFF_FFFF } else { 0x07FF_FFFF };
            }
        } else {
            d.control &= !0x8000;
        }
        if irq {
            self.raise(IRQ_DMA + i as u32);
        }
    }

    // ---- The cartridge's timing ----

    /// Cycles for one 16-bit access to the cartridge.
    fn rom_wait(&self, addr: u32, seq: bool) -> u32 {
        let w = self.waitcnt as usize;
        let first = [4, 3, 2, 8];
        1 + match (addr >> 25 & 3, seq) {
            (0, false) => first[w >> 2 & 3],
            (0, true) => [2, 1][w >> 4 & 1],
            (1, false) => first[w >> 5 & 3],
            (1, true) => [4, 1][w >> 7 & 1],
            (_, false) => first[w >> 8 & 3],
            (_, true) => [8, 1][w >> 10 & 1],
        }
    }

    fn stop_prefetch(&mut self) {
        if self.prefetch.active {
            // Stopped as it finishes a halfword, it costs a cycle.
            if (0x08..=0x0D).contains(&(self.code_addr >> 24)) {
                let p = self.prefetch;
                if p.countdown == 1 || (!p.thumb && p.countdown == (p.duty >> 1) + 1) {
                    self.step(1);
                }
            }
            self.prefetch.active = false;
        }
        // What it had read ahead is lost with it, full or not, and with
        // it the halfword that cycle finished.
        self.prefetch.count = 0;
    }

    fn rom_access(&mut self, addr: u32, size: u32, access: Access) {
        // The first access of each 128 KiB starts over, and so does the
        // CPU's first after a DMA.
        let unit = if size == 4 { 4 } else { 2 };
        let aligned = addr & !(unit - 1);
        // What follows on is decided from where the access before it
        // ended: for the CPU that's this address, for a DMA that counts
        // down or stays put it isn't.
        let counted = if self.in_dma { self.rom_next } else { aligned };
        let seq = access.seq && counted & 0x1_FFFF != 0 && !(self.last_dma && !self.in_dma);
        self.rom_next = aligned.wrapping_add(unit);
        if !seq || !self.in_dma {
            self.cart_addr = aligned;
        }
        self.rom_shift = self.cart_addr.wrapping_sub(aligned);
        self.cart_addr = self.cart_addr.wrapping_add(unit);
        let ahead = access.code && self.waitcnt & 0x4000 != 0;
        if ahead {
            let p = &mut self.prefetch;
            if p.count != 0 && addr == p.head {
                p.count -= 1;
                p.head = p.head.wrapping_add(p.width);
                self.step(1);
                return;
            }
            if p.active && addr == p.last {
                let wait = p.countdown;
                self.step(wait as u32);
                self.prefetch.head = self.prefetch.last;
                self.prefetch.count = 0;
                return;
            }
        }
        let again = self.rom_wait(addr, true);
        let cycles = self.rom_wait(addr, seq) + if size == 4 { again } else { 0 };
        self.stop_prefetch();
        self.step(cycles);
        if ahead {
            let width = if size == 4 { 4 } else { 2 };
            let duty = if size == 4 { again * 2 } else { again } as i32;
            self.prefetch = Prefetch {
                active: true,
                thumb: size != 4,
                head: addr.wrapping_add(width),
                last: addr.wrapping_add(width),
                count: 0,
                capacity: if size == 4 { 4 } else { 8 },
                width,
                countdown: duty,
                duty,
            };
        }
    }

    fn video_access(&mut self, memory: Memory) {
        loop {
            self.step(1);
            self.ppu.sync(self.now);
            if !self.ppu.busy(memory, self.now) {
                break;
            }
        }
    }

    /// A DMA channel's control register, for a report on the machine.
    pub fn dma_control(&self, channel: usize) -> u16 {
        self.dma[channel].control
    }

    /// Whether an address in the cartridge's last mirror is its EEPROM. A
    /// game too big to leave the mirror free keeps only its top for it.
    fn eeprom_at(&self, addr: u32) -> bool {
        self.save.kind == Kind::Eeprom && (self.rom.len() <= 0x100_0000 || addr & 0x01FF_FF00 == 0x01FF_FF00)
    }

    /// Let the time an access takes pass.
    fn time(&mut self, addr: u32, size: u32, access: Access) {
        let last_dma = std::mem::replace(&mut self.last_dma, self.in_dma);
        if matches!(addr >> 24, 0x08..=0x0D) {
            // The cartridge wants to know who was here before.
            self.last_dma = last_dma;
            self.rom_access(addr, size, access);
            self.last_dma = self.in_dma;
            return;
        }
        match addr >> 24 {
            0x02 => self.step(if size == 4 { 6 } else { 3 }),
            // Video memory: the picture is drawn up to now first, and
            // where it's reading the same memory the CPU waits its turn.
            // The palette and the tiles are a halfword wide.
            0x05 => {
                for _ in 0..size.div_ceil(2) {
                    self.video_access(Memory::Palette);
                }
            }
            0x06 => {
                let sprites = if self.ppu.dispcnt & 7 >= 3 { 0x1_4000 } else { 0x1_0000 };
                let memory = if addr & 0x1_FFFF >= sprites { Memory::Sprites } else { Memory::Backgrounds };
                for _ in 0..size.div_ceil(2) {
                    self.video_access(memory);
                }
            }
            0x07 => self.video_access(Memory::Oam),
            0x0E | 0x0F => {
                self.stop_prefetch();
                self.step(1 + [4, 3, 2, 8][(self.waitcnt & 3) as usize]);
            }
            _ => self.step(1),
        }
    }

    // ---- Memory ----

    /// Where in video RAM an address lands. Its last 32 KiB repeat the
    /// sprites' tiles; in the picture modes the half of that which the
    /// picture has taken over answers nothing.
    fn vram_index(&self, addr: u32) -> Option<usize> {
        let a = addr as usize & 0x1_FFFF;
        if a < 0x1_8000 {
            return Some(a);
        }
        let sprites = if self.ppu.dispcnt & 7 >= 3 { 0x1_4000 } else { 0x1_0000 };
        (a - 0x8000 >= sprites).then_some(a - 0x8000)
    }

    /// One byte, with no time passing.
    fn byte(&mut self, addr: u32) -> u8 {
        let a = addr as usize;
        match addr >> 24 {
            0x00 if a < 0x4000 => {
                if self.code_addr < 0x4000 {
                    let at = a & !3;
                    self.bios_latch = u32::from_le_bytes(self.bios[at..at + 4].try_into().unwrap());
                }
                (self.bios_latch >> ((addr & 3) * 8)) as u8
            }
            0x02 => self.ewram[a & 0x3_FFFF],
            0x03 => self.iwram[a & 0x7FFF],
            0x04 if a & 0xFF_FFFF < 0x400 => match self.io_read(addr & 0x3FE) {
                // Sound's registers, once it has caught up.
                Some(_) if (0x60..0xA0).contains(&(addr & 0x3FE)) => {
                    self.apu.run(self.now);
                    let reg = addr & 0x3FE;
                    let v = if reg < 0x90 { self.apu.read(reg) >> ((addr & 1) * 8) } else { self.apu.wave_read(a & 15) as u16 };
                    v as u8
                }
                Some(v) => (v >> ((addr & 1) * 8)) as u8,
                None => (self.open >> ((addr & 3) * 8)) as u8,
            },
            0x05 => self.ppu.palette[a & 0x3FF],
            0x06 => self.vram_index(addr).map_or(0, |at| self.ppu.vram[at]),
            0x07 => self.ppu.oam[a & 0x3FF],
            0x08..=0x0D => {
                let at = a.wrapping_add(self.rom_shift as usize) & 0x1FF_FFFF;
                match self.rom.get(at) {
                    Some(&b) => b,
                    // Past the end, the address lines show through.
                    None => ((at >> 1) as u16 >> ((at & 1) * 8)) as u8,
                }
            }
            0x0E | 0x0F if self.hardware.tilts() => self.hardware.tilt_read(addr),
            0x0E | 0x0F => self.save.read(addr),
            _ => (self.open >> ((addr & 3) * 8)) as u8,
        }
    }

    // Each caller knows the size, so each gets a copy made for it.
    #[inline(always)]
    fn read(&mut self, addr: u32, size: u32, access: Access) -> u32 {
        let aligned = addr & !(size - 1);
        self.time(aligned, size, access);
        if access.code {
            self.code_addr = aligned;
            self.code_thumb = size == 2;
        }
        let v = if matches!(addr >> 24, 0x0E | 0x0F) {
            // The save chip has 8 data lines: its byte shows on all of them.
            self.byte(addr) as u32 * 0x0101_0101
        } else if addr >> 24 == 0x0D && self.eeprom_at(addr) {
            self.save.eeprom_read(self.now) as u32
        } else {
            // Work RAM and the cartridge, whole; the rest a byte at a
            // time, each with its own rules.
            let a = aligned as usize;
            let whole = |memory: &[u8], at: usize| -> Option<u32> {
                Some(match size {
                    1 => *memory.get(at)? as u32,
                    2 => u16::from_le_bytes(*memory.get(at..at + 2)?.as_array()?) as u32,
                    _ => u32::from_le_bytes(*memory.get(at..at + 4)?.as_array()?),
                })
            };
            let v = match addr >> 24 {
                0x02 => whole(&self.ewram[..], a & 0x3_FFFF),
                0x03 => whole(&self.iwram[..], a & 0x7FFF),
                0x08..=0x0D => whole(&self.rom, a.wrapping_add(self.rom_shift as usize) & 0x1FF_FFFF),
                _ => None,
            };
            match v {
                Some(v) => v,
                None => (0..size).fold(0, |v, i| v | (self.byte(aligned + i) as u32) << (i * 8)),
            }
        };
        if access.code {
            self.open = if size == 2 { v * 0x1_0001 } else { v };
        }
        v
    }

    #[inline(always)]
    fn write(&mut self, addr: u32, size: u32, value: u32, access: Access) {
        let aligned = addr & !(size - 1);
        self.time(aligned, size, access);
        let a = aligned as usize;
        let bytes = value.to_le_bytes();
        let bytes = &bytes[..size as usize];
        match addr >> 24 {
            0x02 => {
                let at = a & 0x3_FFFF;
                self.ewram[at..at + bytes.len()].copy_from_slice(bytes);
            }
            0x03 => {
                let at = a & 0x7FFF;
                self.iwram[at..at + bytes.len()].copy_from_slice(bytes);
            }
            // The sound FIFOs take a write whole, whatever its size.
            0x04 if (0xA0..0xA8).contains(&(a & 0xFF_FFFF)) => {
                self.apu.run(self.now);
                let offset = aligned & 3;
                let value = if size == 4 { value } else { (value >> ((addr & (size - 1)) * 8)) & ((1 << (size * 8)) - 1) };
                self.apu.fifo_write((a >> 2) & 1, offset, size, value);
            }
            0x04 if a & 0xFF_FFFF < 0x400 => match size {
                1 => {
                    let shift = (addr & 1) * 8;
                    self.io_write(addr & 0x3FE, (value as u16 & 0xFF) << shift, 0xFF << shift);
                }
                2 => self.io_write(addr & 0x3FE, value as u16, 0xFFFF),
                _ => {
                    self.io_write(aligned & 0x3FE, value as u16, 0xFFFF);
                    self.io_write((aligned + 2) & 0x3FE, (value >> 16) as u16, 0xFFFF);
                }
            },
            0x05 => {
                let at = a & 0x3FF;
                if size == 1 {
                    // A byte lands on both halves of its color.
                    self.ppu.palette[at & !1..(at & !1) + 2].fill(value as u8);
                } else {
                    self.ppu.palette[at..at + bytes.len()].copy_from_slice(bytes);
                }
            }
            0x06 => {
                let Some(at) = self.vram_index(aligned) else { return };
                if size == 1 {
                    // And on both halves of a background's halfword;
                    // the sprites' part ignores bytes.
                    let sprites = if self.ppu.dispcnt & 7 >= 3 { 0x1_4000 } else { 0x1_0000 };
                    if at < sprites {
                        self.ppu.vram[at & !1..(at & !1) + 2].fill(value as u8);
                    }
                } else {
                    self.ppu.vram[at..at + bytes.len()].copy_from_slice(bytes);
                }
            }
            0x07 if size != 1 => {
                let at = a & 0x3FF;
                self.ppu.oam[at..at + bytes.len()].copy_from_slice(bytes);
            }
            0x0E | 0x0F if self.hardware.tilts() => self.hardware.tilt_write(addr, (value >> ((addr & (size - 1)) * 8)) as u8),
            0x0E | 0x0F => self.save.write(addr, (value >> ((addr & (size - 1)) * 8)) as u8),
            0x08 if self.hardware.port() && hardware::PORT.contains(&(a & 0x1FF_FFFF)) => {
                // The port's registers are a halfword each; a word holds two.
                for (i, half) in bytes.chunks(2).enumerate() {
                    self.hardware.write((a & 0xFE) + i * 2, half[0] as u16, self.now);
                }
                self.hardware.show(&mut self.rom);
            }
            0x0D if self.eeprom_at(addr) => self.save.eeprom_write(value & 1 != 0, self.now),
            _ => {}
        }
    }

    // ---- Registers ----

    fn stored(&self, reg: u32) -> u16 {
        u16::from_le_bytes([self.io[reg as usize], self.io[reg as usize + 1]])
    }

    /// A register by its even address; none where nothing reads back.
    fn io_read(&self, reg: u32) -> Option<u16> {
        Some(match reg {
            0x000 => self.ppu.dispcnt,
            0x002 => self.ppu.greenswap,
            0x004 => self.dispstat(),
            0x006 => self.ppu.vcount,
            0x008..=0x00E => self.ppu.bgcnt[(reg as usize - 8) / 2],
            0x048 => self.ppu.winin,
            0x04A => self.ppu.winout,
            0x050 => self.ppu.bldcnt,
            0x052 => self.ppu.bldalpha,
            // Sound: `byte` asks it. Above its last register nothing answers.
            0x060..=0x08A | 0x090..=0x09E => 0,
            // The serial port: its two control registers, and the rest
            // as written or received.
            0x128 | 0x134 => self.serial_read(reg),
            // Among serial's registers, three places that keep nothing.
            0x136 | 0x142 | 0x15A => 0,
            0x120..=0x12E | 0x134..=0x15A => self.stored(reg),
            0x0B8 | 0x0C4 | 0x0D0 | 0x0DC => 0,
            0x0BA | 0x0C6 | 0x0D2 | 0x0DE => self.dma[(reg as usize - 0xBA) / 12].control,
            0x100 | 0x104 | 0x108 | 0x10C => self.timer_at((reg as usize - 0x100) / 4, self.now),
            0x102 | 0x106 | 0x10A | 0x10E => self.timers[(reg as usize - 0x100) / 4].control,
            0x130 => !self.keys & 0x3FF,
            0x132 => self.keycnt,
            0x200 => self.ie,
            0x202 => self.irq_flags,
            0x204 => self.waitcnt,
            0x208 => self.ime as u16,
            0x206 | 0x20A | 0x302 => 0,
            0x300 => self.postflg as u16,
            _ => return None,
        })
    }

    /// A write to a register: `value` holds the bytes `mask` covers.
    fn io_write(&mut self, reg: u32, value: u16, mask: u16) {
        let whole = self.stored(reg) & !mask | value & mask;
        if matches!(reg, 0x128 | 0x134) {
            return self.serial_write(reg, whole);
        }
        let whole = if (0x120..0x158).contains(&reg) {
            match self.serial_keeps(reg, whole) {
                Some(kept) => kept,
                None => return,
            }
        } else {
            whole
        };
        self.io[reg as usize..reg as usize + 2].copy_from_slice(&whole.to_le_bytes());
        // What's drawn so far was drawn with the old value.
        if reg < 0x56 {
            self.ppu.sync(self.now);
        }
        let p = &mut self.ppu;
        match reg {
            // Bit 3 says a Game Boy Color game is running: the BIOS's to set.
            0x000 => p.dispcnt = whole & !8 | p.dispcnt & 8,
            0x002 => p.greenswap = whole & 1,
            0x004 => {
                p.dispstat = whole & 0xFF38;
                self.vcount_match = p.vcount == whole >> 8;
            }
            0x008 | 0x00A => p.bgcnt[(reg as usize - 8) / 2] = whole & 0xDFFF,
            0x00C | 0x00E => p.bgcnt[(reg as usize - 8) / 2] = whole,
            0x010..=0x01E => {
                let i = (reg as usize - 0x10) / 4;
                if reg & 2 == 0 {
                    p.bghofs[i] = whole & 0x1FF;
                } else {
                    p.bgvofs[i] = whole & 0x1FF;
                }
            }
            0x020..=0x026 | 0x030..=0x036 => p.affine[(reg as usize >> 4) - 2][(reg as usize & 6) / 2] = whole as i16,
            0x028..=0x02E | 0x038..=0x03E => {
                let (bg, axis) = ((reg as usize >> 4) - 2, (reg as usize >> 2) & 1);
                let low = reg & !2;
                let point = self.stored(low) as u32 | (self.stored(low + 2) as u32) << 16;
                self.ppu.set_reference(bg, axis, point);
            }
            0x040 | 0x042 => p.winh[(reg as usize - 0x40) / 2] = whole,
            0x044 | 0x046 => p.winv[(reg as usize - 0x44) / 2] = whole,
            0x048 => p.winin = whole & 0x3F3F,
            0x04A => p.winout = whole & 0x3F3F,
            0x04C => p.mosaic = whole,
            0x050 => p.bldcnt = whole & 0x3FFF,
            0x052 => p.bldalpha = whole & 0x1F1F,
            0x054 => p.bldy = whole & 0x1F,
            0x060..=0x09E => {
                self.apu.run(self.now);
                for k in 0..2 {
                    if mask & (0xFF << (k * 8)) != 0 {
                        self.apu.write(reg + k, (whole >> (k * 8)) as u8);
                    }
                }
            }
            0x0B0..=0x0DE => {
                let (i, part) = ((reg as usize - 0xB0) / 12, (reg - 0xB0) % 12);
                let base = 0xB0 + i as u32 * 12;
                match part {
                    0 | 2 => self.dma[i].source = self.stored(base) as u32 | (self.stored(base + 2) as u32) << 16,
                    4 | 6 => self.dma[i].dest = self.stored(base + 4) as u32 | (self.stored(base + 6) as u32) << 16,
                    8 => self.dma[i].count = whole,
                    _ => self.write_dma_control(i, whole),
                }
            }
            // Timers take what's written a cycle on.
            0x100 | 0x104 | 0x108 | 0x10C => self.add(self.now + 1, Event::TimerReload(((reg - 0x100) / 4) as u8, whole)),
            0x102 | 0x106 | 0x10A | 0x10E => self.add(self.now + 1, Event::TimerControl(((reg - 0x100) / 4) as u8, whole)),
            0x132 => self.keycnt = whole & 0xC3FF,
            0x200 => {
                self.shadow_ie = whole & 0x3FFF;
                self.add(self.now + 1, Event::IrqCommit);
            }
            // Writing a 1 takes the interrupt back.
            0x202 => {
                self.shadow_if &= !(value & mask);
                self.add(self.now + 1, Event::IrqCommit);
            }
            0x204 => self.waitcnt = whole & 0x5FFF | self.waitcnt & 0x8000,
            0x208 => {
                self.shadow_ime = whole & 1 != 0;
                self.add(self.now + 1, Event::IrqCommit);
            }
            0x300 => {
                if mask & 0x00FF != 0 {
                    self.postflg |= value as u8 & 1;
                }
                // The other byte stops the CPU until an interrupt. Only
                // the BIOS may write it, and the deeper sleep it can ask
                // for isn't here.
                if mask & 0xFF00 != 0 && self.code_addr < 0x4000 && value & 0x8000 == 0 {
                    self.halted = true;
                    self.step(1);
                }
            }
            _ => {}
        }
    }

    fn let_dma_in(&mut self) {
        self.free_idles = 0;
        if !self.in_dma && self.dma_waiting() {
            self.run_dma();
        }
    }

    /// The buttons changed: the keypad interrupt looks at them.
    pub fn set_keys(&mut self, keys: u16) {
        self.keys = keys & 0x3FF;
        if self.keycnt & 0x4000 != 0 {
            let chosen = self.keycnt & 0x3FF;
            let hit = if self.keycnt & 0x8000 != 0 { chosen != 0 && self.keys & chosen == chosen } else { self.keys & chosen != 0 };
            if hit {
                self.raise(IRQ_KEYPAD);
            }
        }
    }

    pub fn save(&self, w: &mut StateWriter) {
        self.ppu.save(w);
        w.bytes(&self.ewram[..]);
        w.bytes(&self.iwram[..]);
        self.save.save(w);
        self.apu.save(w);
        w.bytes(&self.io[..]);
        for v in [self.now, self.next_event] {
            w.u64(v);
        }
        w.u32(self.events.len() as u32);
        for (at, event) in &self.events {
            let (kind, a, b) = event.code();
            w.u64(*at);
            w.u8(kind);
            w.u8(a);
            w.u16(b);
        }
        for v in [
            self.in_hblank,
            self.vcount_match,
            self.frame_done,
            self.ime,
            self.shadow_ime,
            self.available,
            self.will_be_available,
            self.cpu_line,
            self.will_be_line,
            self.halted,
            self.in_dma,
            self.last_dma,
            self.capture,
            self.code_thumb,
        ] {
            w.bool(v);
        }
        w.u32(self.cart_addr);
        w.u32(self.rom_shift);
        w.u32(self.rom_next);
        w.u32(self.free_idles);
        for v in [self.ie, self.irq_flags, self.shadow_ie, self.shadow_if, self.waitcnt, self.keys, self.keycnt] {
            w.u16(v);
        }
        w.u8(self.postflg);
        for t in &self.timers {
            w.u16(t.reload);
            w.u16(t.control);
            w.u16(t.counter);
            w.u64(t.since);
        }
        for d in &self.dma {
            w.u16(d.count);
            w.u16(d.control);
            for v in [d.source, d.dest, d.from, d.to, d.left, d.latch] {
                w.u32(v);
            }
            w.bool(d.waiting);
        }
        let p = &self.prefetch;
        w.bool(p.active);
        w.bool(p.thumb);
        for v in [p.head, p.last, p.count, p.capacity, p.width, p.countdown as u32, p.duty as u32] {
            w.u32(v);
        }
        for v in [self.code_addr, self.open, self.bios_latch] {
            w.u32(v);
        }
        self.hardware.save(w);
        self.save_serial(w);
        w.bool(self.adapter.is_some());
        if let Some(a) = &self.adapter {
            a.save(w);
        }
    }

    pub fn load(&mut self, r: &mut StateReader) -> Result<(), StateError> {
        self.ppu.load(r)?;
        r.bytes_into(&mut self.ewram[..])?;
        r.bytes_into(&mut self.iwram[..])?;
        self.save.load(r)?;
        self.apu.load(r)?;
        r.bytes_into(&mut self.io[..])?;
        for v in [&mut self.now, &mut self.next_event] {
            *v = r.u64()?;
        }
        // Never more than a handful wait at once.
        let count = r.u32()?.min(64);
        self.events.clear();
        for _ in 0..count {
            let at = r.u64()?;
            let (kind, a, b) = (r.u8()?, r.u8()?, r.u16()?);
            self.events.push((at, Event::from_code(kind, a, b)));
        }
        for v in [
            &mut self.in_hblank,
            &mut self.vcount_match,
            &mut self.frame_done,
            &mut self.ime,
            &mut self.shadow_ime,
            &mut self.available,
            &mut self.will_be_available,
            &mut self.cpu_line,
            &mut self.will_be_line,
            &mut self.halted,
            &mut self.in_dma,
            &mut self.last_dma,
            &mut self.capture,
            &mut self.code_thumb,
        ] {
            *v = r.bool()?;
        }
        self.cart_addr = r.u32()?;
        self.rom_shift = r.u32()?;
        self.rom_next = r.u32()?;
        self.free_idles = r.u32()?;
        for v in [&mut self.ie, &mut self.irq_flags, &mut self.shadow_ie, &mut self.shadow_if, &mut self.waitcnt, &mut self.keys, &mut self.keycnt] {
            *v = r.u16()?;
        }
        self.postflg = r.u8()?;
        for t in &mut self.timers {
            *t = Timer { reload: r.u16()?, control: r.u16()?, counter: r.u16()?, since: r.u64()? };
        }
        for d in &mut self.dma {
            d.count = r.u16()?;
            d.control = r.u16()?;
            for v in [&mut d.source, &mut d.dest, &mut d.from, &mut d.to, &mut d.left, &mut d.latch] {
                *v = r.u32()?;
            }
            d.waiting = r.bool()?;
        }
        let p = &mut self.prefetch;
        p.active = r.bool()?;
        p.thumb = r.bool()?;
        for v in [&mut p.head, &mut p.last, &mut p.count, &mut p.capacity, &mut p.width] {
            *v = r.u32()?;
        }
        p.countdown = r.u32()? as i32;
        p.duty = r.u32()? as i32;
        for v in [&mut self.code_addr, &mut self.open, &mut self.bios_latch] {
            *v = r.u32()?;
        }
        self.hardware.load(r, self.now)?;
        self.hardware.show(&mut self.rom);
        self.load_serial(r)?;
        self.adapter = if r.bool()? { Some(wireless::Adapter::load(r)?) } else { None };
        Ok(())
    }
}

impl ArmBus for Bus {
    // A DMA that's due takes the bus before the CPU's next cycle.
    fn read8(&mut self, addr: u32, access: Access) -> u8 {
        self.let_dma_in();
        self.read(addr, 1, access) as u8
    }
    fn read16(&mut self, addr: u32, access: Access) -> u16 {
        self.let_dma_in();
        self.read(addr, 2, access) as u16
    }
    fn read32(&mut self, addr: u32, access: Access) -> u32 {
        self.let_dma_in();
        self.read(addr, 4, access)
    }
    fn write8(&mut self, addr: u32, value: u8, access: Access) {
        self.let_dma_in();
        self.write(addr, 1, value as u32, access);
    }
    fn write16(&mut self, addr: u32, value: u16, access: Access) {
        self.let_dma_in();
        self.write(addr, 2, value as u32, access);
    }
    fn write32(&mut self, addr: u32, value: u32, access: Access) {
        self.let_dma_in();
        self.write(addr, 4, value, access);
    }
    /// A cycle the CPU spends on its own. A DMA that takes the bus then
    /// doesn't hold it up: that cycle and the ones right after pass while
    /// the DMA runs.
    fn idle(&mut self) {
        if !self.in_dma && self.dma_waiting() {
            self.free_idles = self.run_dma();
        }
        match self.free_idles {
            0 => self.step(1),
            n => self.free_idles = n - 1,
        }
    }
}
