//! What the two processors are wired to: the cartridge, the 68000's 64 KB
//! and the Z80's 8 KB, the video chip, the controller ports, and the
//! lines by which the 68000 stops and resets the Z80.
//!
//! Time is the master clock, counted from power-on. The 68000 takes 7 of
//! its ticks for a cycle and the Z80 15. The 68000 leads: each of its bus
//! cycles moves the clock, and the video chip and the Z80 are run up to it
//! before the cycle is over, so nothing is ever more than one bus cycle
//! apart.
//!
//! The waits here are BlastEm's, by Michael Pavone, which were measured on
//! the console: the memory refresh that holds the 68000 two cycles in
//! every 128 (but never in a cycle that reaches outside the cartridge and
//! the memory), the cycle it waits for the Z80's side, and what the Z80's
//! reads through its window cost both processors.

use tessera_core::{StateError, StateReader, StateWriter};
use tessera_cpu::{m68k, z80};

use crate::cart::Cart;
use crate::io::{Device, Port};
use crate::sound::Sound;
use crate::vdp::{DmaSource, Vdp};

/// Master clocks in a cycle of the 68000.
pub const M68K: u64 = 7;
/// Master clocks in a cycle of the Z80.
pub const Z80: u64 = 15;

/// The 68000 is held for 2 of its cycles in every 128, while the console
/// refreshes its memory.
const REFRESH_EVERY: u64 = 128 * M68K;
const REFRESH_HOLD: u64 = 2 * M68K;

/// The 32X's registers, from 0xA10000.
const S32X: std::ops::Range<u32> = 0x5100..0x5400;

/// The cartridge and the 68000's memory: what a DMA reads from.
pub struct Memory {
    pub cart: Cart,
    /// The 68000's 64 KB.
    pub ram: Box<[u8; 0x1_0000]>,
}

impl Memory {
    #[inline]
    fn ram_word(&self, addr: u32) -> u16 {
        let at = addr as usize & 0xFFFE;
        u16::from_be_bytes([self.ram[at], self.ram[at + 1]])
    }
}

impl DmaSource for Memory {
    fn dma_read(&mut self, addr: u32) -> u16 {
        match addr >> 16 & 0xFF {
            // The SVP hands a DMA each word one late, and the game asks
            // from one further on. So does the Sega CD's shared memory.
            0x00..=0x3F if self.cart.hands_late(addr) => self.cart.word(addr.wrapping_sub(2) & 0x3F_FFFF),
            0x00..=0x3F => self.cart.word(addr),
            0xE0..=0xFF => self.ram_word(addr),
            0x40..=0x7F => self.cart.beside_for_dma(addr).unwrap_or(0xFFFF),
            0x80..=0x9F => self.cart.answer(addr).unwrap_or(0xFFFF),
            _ => 0xFFFF,
        }
    }
}

/// Everything but the Z80 itself, which runs against this.
pub struct Wires {
    /// The master clock the 68000 has reached.
    pub clock: u64,
    /// The master clock the Z80 has reached.
    pub z80_clock: u64,
    pub memory: Memory,
    pub vdp: Vdp,
    /// The Z80's 8 KB.
    pub z80_ram: Box<[u8; 0x2000]>,
    /// Which 32 KB of the 68000's side the Z80 sees in its upper half:
    /// nine bits, shifted in one at a time.
    bank: u32,
    /// The 68000 is asking for the Z80's bus.
    bus_request: bool,
    /// The Z80's reset line is held.
    z80_reset: bool,
    /// When the Z80 has let go of its bus, once asked.
    granted_at: u64,
    /// What the Z80 has still to do of the instruction it was stopped in.
    z80_owes: u64,
    pub ports: [Port; 3],
    /// A console sold outside Japan, as the version register says.
    pub overseas: bool,
    /// When a light gun sees the picture's beam, or never.
    pub gun_at: u64,
    /// The last word on the 68000's data lines, which is what an address
    /// nothing answers at reads as.
    open: u16,
    /// The level the video chip is asking the 68000 for.
    pub interrupt: u8,
    /// That level as the 68000 has it when an instruction ends: as it
    /// stood a bus cycle before the instruction's last one began. An
    /// interrupt that comes up later than that waits for one instruction
    /// more, and a game that switches an interrupt on in the video chip
    /// counts on the instruction after the write running first.
    pub seen: u8,
    /// The level as the last bus cycle began, which `seen` takes next.
    looked: u8,
    /// The Z80's interrupt line is low.
    z80_interrupt: bool,
    /// A frame's last line has been drawn since this was cleared.
    pub frame: bool,
    /// Master clocks since the memory was last refreshed.
    refresh: u64,
    /// Both sound chips.
    pub sound: Sound,
}

/// The 68000's bus: [`Wires`] and the Z80 that shares them.
pub struct Bus {
    pub wires: Wires,
    pub z80: z80::Cpu,
}

impl Wires {
    /// Run the video chip up to the 68000's clock and take what its lines
    /// say.
    fn run_vdp(&mut self) {
        self.vdp.run_to(self.clock, &mut self.memory);
        self.lines();
    }

    /// A bus cycle of the 68000 begins.
    #[inline]
    fn look(&mut self) {
        self.seen = self.looked;
        self.looked = self.interrupt;
    }

    fn lines(&mut self) {
        self.interrupt = self.vdp.interrupt();
        self.z80_interrupt = self.vdp.z80_interrupt();
        if self.vdp.take_frame() {
            self.frame = true;
            if self.memory.cart.has_32x() {
                let next = self.vdp.beam_at(0, 0.0);
                self.memory.cart.show_32x(self.vdp.framebuffer(), self.clock, next);
            }
        }
    }

    /// Whether the 68000 has the Z80's bus: it asked, and the Z80 has
    /// finished what it was doing. A Z80 held in reset doesn't answer a
    /// new request until it is let go, but one it had already answered
    /// stays answered through a reset, as in BlastEm.
    fn granted(&self) -> bool {
        self.bus_request && self.clock >= self.granted_at
    }

    fn vdp_read(&mut self, addr: u32) -> u16 {
        if addr & 0xE7_00E0 != 0xC0_0000 {
            return self.open;
        }
        self.run_vdp();
        let value = match addr & 0x1C {
            0x00 => {
                let value = self.vdp.read_data();
                // The chip may not have the word yet, and holds the
                // 68000 until it does.
                let free = self.vdp.settle(self.clock, &mut self.memory);
                self.refresh = (self.refresh + (free - self.clock)) % REFRESH_EVERY;
                self.clock = free;
                value
            }
            // The chip drives ten lines of its status; the rest stay as
            // they were.
            0x04 => self.vdp.read_control() | self.open & 0xFC00,
            0x08 | 0x0C => self.vdp.read_hv(),
            _ => self.open,
        };
        self.lines();
        value
    }

    /// `at` is the clock of the processor that is writing.
    fn vdp_write(&mut self, addr: u32, value: u16, at: u64) {
        if addr & 0xE7_00E0 != 0xC0_0000 {
            return;
        }
        match addr & 0x1C {
            0x00 | 0x04 => {
                self.run_vdp();
                if addr & 4 == 0 {
                    self.vdp.write_data(value);
                } else {
                    self.vdp.write_control(value);
                }
                // A full queue, or a DMA from the 68000's side, holds the
                // 68000 until the chip is done, to a whole cycle.
                let dma = self.vdp.dma_holds();
                let mut never = u64::MAX;
                let gun = if self.ports[1].aims() { &mut self.gun_at } else { &mut never };
                let free = self.vdp.settle_with_gun(self.clock, &mut self.memory, gun);
                if free > self.clock {
                    let held = (free - self.clock).div_ceil(M68K) * M68K;
                    self.clock += held;
                    // The refresh counter starts again after a DMA; a wait
                    // for the queue only runs it on, with no hold.
                    self.refresh = if dma { 0 } else { (self.refresh + held) % REFRESH_EVERY };
                    self.vdp.run_to(self.clock, &mut self.memory);
                }
                self.lines();
            }
            // The other sound chip, on the low byte. Either processor can
            // be the one writing. Run to the 68000's clock while the Z80
            // is behind it, the FM chip would take what the Z80 writes
            // next all at once.
            0x10 | 0x14 => {
                self.sound.run_to(at);
                self.sound.psg.write(value as u8);
            }
            _ => {}
        }
    }

    fn io_read(&mut self, addr: u32) -> u8 {
        match addr >> 1 & 0xF {
            // Bit 7 for a console sold outside Japan, bit 6 for 50 Hz, bit
            // 5 for nothing in the expansion port, and bit 0 for one with
            // a boot ROM.
            0 => u8::from(self.overseas) << 7 | u8::from(self.vdp.pal()) << 6 | u8::from(!self.memory.cart.has_cd()) << 5 | u8::from(self.memory.cart.has_boot()),
            n @ 1..=3 => self.ports[n as usize - 1].read(self.clock),
            n @ 4..=6 => self.ports[n as usize - 4].control(),
            n => self.ports[(n as usize - 7) / 3].serial((n as usize - 7) % 3),
        }
    }

    fn io_write(&mut self, addr: u32, value: u8) {
        let clock = self.clock;
        let fell = match addr >> 1 & 0xF {
            0 => false,
            n @ 1..=3 => self.ports[n as usize - 1].write(value, clock),
            n @ 4..=6 => self.ports[n as usize - 4].set_control(value, clock),
            n => {
                self.ports[(n as usize - 7) / 3].set_serial((n as usize - 7) % 3, value);
                false
            }
        };
        if fell {
            self.run_vdp();
            self.vdp.latch_hv();
            self.lines();
        }
        if let Some(pad) = self.ports[1].four_way() {
            self.ports[0].choose(pad);
        }
    }

    /// The registers beside the controller ports' that a cartridge or a
    /// boot ROM has, by a word.
    fn other_read(&mut self, addr: u32) -> u16 {
        if addr & 0xFFF0 == 0x5000 {
            self.memory.cart.run_to(self.clock);
            return self.memory.cart.read_svp(addr).unwrap_or(self.open);
        }
        self.memory.cart.read_32x(addr).or_else(|| self.memory.cart.read_register(addr)).unwrap_or(self.open)
    }

    fn other_write(&mut self, addr: u32, value: u16) {
        match addr & 0xFFF0 {
            0x30F0 => self.memory.cart.write_register(addr | 1, value as u8),
            0x4100 => self.memory.cart.show_cartridge(value & 1 != 0),
            0x5000 => {
                self.memory.cart.run_to(self.clock);
                self.memory.cart.write_svp(addr, value);
            }
            _ => {}
        }
    }

    /// The light gun sees the beam: its line falls, as a pad's select
    /// line does.
    fn gun_sees(&mut self) {
        let at = std::mem::replace(&mut self.gun_at, u64::MAX);
        if self.ports[1].aims() {
            self.vdp.run_to(at, &mut self.memory);
            self.vdp.latch_hv();
            self.lines();
        }
    }

    /// The Z80's side as either processor reads it, below the window.
    /// `at` is the clock of the processor that is asking, which the FM
    /// chip is run up to first.
    fn z80_side_read(&mut self, addr: u32, at: u64) -> u8 {
        match addr & 0x7FFF {
            a @ 0x0000..=0x3FFF => self.z80_ram[a as usize & 0x1FFF],
            a @ 0x4000..=0x5FFF => {
                self.sound.run_to(at);
                self.sound.fm.read(a as u8 & 3)
            }
            _ => 0xFF,
        }
    }

    fn z80_side_write(&mut self, addr: u32, value: u8, at: u64) {
        match addr & 0x7FFF {
            a @ 0x0000..=0x3FFF => self.z80_ram[a as usize & 0x1FFF] = value,
            a @ 0x4000..=0x5FFF => {
                self.sound.run_to(at);
                self.sound.fm.write(a as u8 & 3, value);
            }
            0x6000..=0x60FF => self.bank = (self.bank >> 1 | u32::from(value & 1) << 8) & 0x1FF,
            _ => {}
        }
    }

    /// A byte for the 68000. The registers of the controller ports, and
    /// the Z80's side, are a byte wide and answer on both halves.
    fn read_byte(&mut self, addr: u32) -> u8 {
        match addr >> 16 & 0xFF {
            0x00..=0x3F => self.memory.cart.byte(addr),
            0xA0 => {
                self.clock += M68K;
                self.refresh = (self.refresh + M68K) % REFRESH_EVERY;
                if self.granted() { self.z80_side_read(addr, self.clock) } else { (self.open >> 8) as u8 }
            }
            0xA1 => match addr & 0xFF00 {
                0x0000 if addr & 0xE0 == 0 => self.io_read(addr),
                0x1100 if addr & 1 == 0 => (self.open >> 8) as u8 & 0xFE | u8::from(!self.granted()),
                _ => {
                    let word = self.other_read(addr);
                    (if addr & 1 == 0 { word >> 8 } else { word }) as u8
                }
            },
            0xC0..=0xDF => {
                let word = self.vdp_read(addr);
                (if addr & 1 == 0 { word >> 8 } else { word }) as u8
            }
            0xE0..=0xFF => self.memory.ram[addr as usize & 0xFFFF],
            _ => {
                let word = self.memory.cart.answer(addr).unwrap_or(self.open);
                (if addr & 1 == 0 { word >> 8 } else { word }) as u8
            }
        }
    }

    fn read_word(&mut self, addr: u32) -> u16 {
        let value = match addr >> 16 & 0xFF {
            0x00..=0x3F => self.memory.cart.word(addr),
            0xA0 => {
                let byte = u16::from(self.read_byte(addr));
                byte << 8 | byte
            }
            0xA1 => match addr & 0xFF00 {
                0x0000 if addr & 0xE0 == 0 => {
                    let byte = u16::from(self.io_read(addr));
                    byte << 8 | byte
                }
                0x1100 => self.open & 0xFEFF | u16::from(!self.granted()) << 8,
                _ => self.other_read(addr),
            },
            0xC0..=0xDF => self.vdp_read(addr),
            0xE0..=0xFF => self.memory.ram_word(addr),
            _ => self.memory.cart.answer(addr).unwrap_or(self.open),
        };
        self.open = value;
        value
    }

    /// A byte from the 68000, apart from the two lines to the Z80, which
    /// [`Bus`] takes.
    fn write_byte(&mut self, addr: u32, value: u8) {
        match addr >> 16 & 0xFF {
            0x00..=0x3F => self.memory.cart.write_byte(addr, value),
            0xA0 => {
                self.clock += M68K;
                self.refresh = (self.refresh + M68K) % REFRESH_EVERY;
                if self.granted() {
                    self.z80_side_write(addr, value, self.clock);
                }
            }
            0xA1 if addr & 0xFFE0 == 0 => self.io_write(addr, value),
            // A byte is on both halves of the bus, and the Sega CD knows
            // which half was meant.
            0xA1 if addr & 0xFF00 == 0x2000 => self.memory.cart.write_cd(addr, u16::from_be_bytes([value; 2]), if addr & 1 == 0 { 0xFF00 } else { 0xFF }),
            0xA1 if S32X.contains(&(addr & 0xFFFF)) => self.memory.cart.write_32x(addr, u16::from_be_bytes([value; 2]), if addr & 1 == 0 { 0xFF00 } else { 0xFF }),
            0xA1 => self.other_write(addr, u16::from_be_bytes([value; 2])),
            0xC0..=0xDF => self.vdp_write(addr, u16::from(value) << 8 | u16::from(value), self.clock),
            0xE0..=0xFF => self.memory.ram[addr as usize & 0xFFFF] = value,
            _ => self.memory.cart.write_answer(addr, u16::from_be_bytes([value; 2]), addr & 1 != 0),
        }
    }

    fn write_word(&mut self, addr: u32, value: u16) {
        self.open = value;
        match addr >> 16 & 0xFF {
            0x00..=0x3F => self.memory.cart.write_word(addr, value),
            // The Z80's side is a byte wide, on the upper half.
            0xA0 => self.write_byte(addr, (value >> 8) as u8),
            0xA1 if addr & 0xFFE0 == 0 => self.io_write(addr, value as u8),
            0xA1 if addr & 0xFF00 == 0x2000 => self.memory.cart.write_cd(addr, value, 0xFFFF),
            0xA1 if S32X.contains(&(addr & 0xFFFF)) => self.memory.cart.write_32x(addr, value, 0xFFFF),
            0xA1 => self.other_write(addr, value),
            0xC0..=0xDF => self.vdp_write(addr, value, self.clock),
            0xE0..=0xFF => {
                let at = addr as usize & 0xFFFE;
                self.memory.ram[at..at + 2].copy_from_slice(&value.to_be_bytes());
            }
            _ => self.memory.cart.write_answer(addr, value, true),
        }
    }

    /// The 68000's side as the Z80 reaches it through its window. It
    /// costs the Z80 three cycles more and holds the 68000 for eight. The
    /// 68000's own memory doesn't answer a read this way.
    fn window(&mut self, addr: u16) -> u32 {
        self.z80_clock += 3 * Z80;
        self.clock += 8 * M68K;
        self.bank << 15 | u32::from(addr & 0x7FFF)
    }

    fn z80_read(&mut self, addr: u16) -> u8 {
        match addr {
            0x0000..=0x5FFF => self.z80_side_read(u32::from(addr), self.z80_clock),
            0x7F00..=0x7F1F => {
                let word = self.vdp_read(0xC0_0000 | u32::from(addr & 0x1F));
                (if addr & 1 == 0 { word >> 8 } else { word }) as u8
            }
            0x8000..=0xFFFF => {
                let at = self.window(addr);
                match at >> 16 {
                    0x00..=0x3F => self.memory.cart.byte(at),
                    // The 32X's: the cartridge, where it moves that to,
                    // and its registers.
                    0x80..=0x9F | 0xA1 if self.memory.cart.has_32x() => {
                        let cart = &mut self.memory.cart;
                        let word = if at >> 16 == 0xA1 { cart.read_32x(at) } else { cart.answer(at) };
                        word.map_or(0xFF, |w| w.to_be_bytes()[at as usize & 1])
                    }
                    0xC0..=0xDF => {
                        let word = self.vdp_read(at);
                        (if at & 1 == 0 { word >> 8 } else { word }) as u8
                    }
                    _ => 0xFF,
                }
            }
            _ => 0xFF,
        }
    }

    fn z80_write(&mut self, addr: u16, value: u8) {
        match addr {
            0x0000..=0x60FF => self.z80_side_write(u32::from(addr), value, self.z80_clock),
            0x7F00..=0x7F1F => self.vdp_write(0xC0_0000 | u32::from(addr & 0x1F), u16::from(value) << 8 | u16::from(value), self.z80_clock),
            0x8000..=0xFFFF => {
                let at = self.window(addr);
                match at >> 16 {
                    0x00..=0x3F => self.memory.cart.write_byte(at, value),
                    0x80..=0x9F if self.memory.cart.has_32x() => self.memory.cart.write_answer(at, u16::from_be_bytes([value; 2]), at & 1 != 0),
                    0xA1 if S32X.contains(&(at & 0xFFFF)) => self.memory.cart.write_32x(at, u16::from_be_bytes([value; 2]), if at & 1 == 0 { 0xFF00 } else { 0xFF }),
                    0xC0..=0xDF => self.vdp_write(at, u16::from(value) << 8 | u16::from(value), self.z80_clock),
                    0xE0..=0xFF => self.memory.ram[at as usize & 0xFFFF] = value,
                    _ => {}
                }
            }
            _ => {}
        }
    }
}

impl z80::Bus for Wires {
    fn fetch(&mut self, addr: u16, _refresh: u16) -> u8 {
        let value = self.z80_read(addr);
        self.z80_clock += 4 * Z80;
        value
    }

    fn read(&mut self, addr: u16) -> u8 {
        let value = self.z80_read(addr);
        self.z80_clock += 3 * Z80;
        value
    }

    fn write(&mut self, addr: u16, value: u8) {
        self.z80_write(addr, value);
        self.z80_clock += 3 * Z80;
    }

    // Nothing is wired to the Z80's ports.
    fn input(&mut self, _port: u16) -> u8 {
        self.z80_clock += 4 * Z80;
        0xFF
    }

    fn output(&mut self, _port: u16, _value: u8) {
        self.z80_clock += 4 * Z80;
    }

    fn idle(&mut self, t: u32) {
        self.z80_clock += u64::from(t) * Z80;
    }

    fn acknowledge(&mut self, _refresh: u16) -> u8 {
        self.z80_clock += 6 * Z80;
        0xFF
    }
}

impl Bus {
    pub fn new(mut cart: Cart, pal: bool, overseas: bool, pads: [Device; 2]) -> Bus {
        if let Some(s32x) = cart.s32x_mut() {
            s32x.set_pal(pal);
        }
        let mut vdp = Vdp::new(pal);
        vdp.beside = cart.has_32x();
        let wires = Wires {
            clock: 0,
            z80_clock: 0,
            memory: Memory { cart, ram: Box::new([0; 0x1_0000]) },
            vdp,
            z80_ram: Box::new([0; 0x2000]),
            bank: 0,
            bus_request: false,
            // The Z80 is held in reset from power-on until the game lets it go.
            z80_reset: true,
            granted_at: 0,
            z80_owes: 0,
            ports: [Port::new(pads[0]), Port::new(pads[1]), Port::new(Device::Nothing)],
            overseas,
            gun_at: u64::MAX,
            open: 0,
            interrupt: 0,
            seen: 0,
            looked: 0,
            z80_interrupt: false,
            frame: false,
            refresh: 0,
            sound: Sound::new(),
        };
        Bus { wires, z80: z80::Cpu::new() }
    }

    /// The reset button, which the Z80 and the video chip are wired to as
    /// well. Both memories keep what they held.
    pub fn reset(&mut self) {
        let w = &mut self.wires;
        w.vdp.reset();
        w.memory.cart.press_reset();
        w.bank = 0;
        w.sound.reset_fm(w.clock);
        w.bus_request = false;
        w.z80_reset = true;
        w.z80_clock = w.clock;
        for port in &mut w.ports {
            port.reset();
        }
        w.lines();
        self.z80.reset();
    }

    /// Move the clock on, and bring the video chip and the Z80 up to it.
    #[inline]
    fn pass(&mut self, clocks: u64) {
        self.pass_for(clocks, false);
    }

    /// A bus cycle at `addr`. One outside the cartridge and the memory
    /// (the Z80's side, the controller ports, the video chip) runs the
    /// refresh counter on but is never held by it: BlastEm's
    /// `gen_update_refresh_free_access`.
    #[inline]
    fn access(&mut self, addr: u32) {
        self.pass_for(4 * M68K, matches!(addr >> 16 & 0xFF, 0x80..=0xDF));
    }

    #[inline]
    fn pass_for(&mut self, clocks: u64, free: bool) {
        let w = &mut self.wires;
        w.clock += clocks;
        w.refresh += clocks;
        if w.refresh >= REFRESH_EVERY {
            if free {
                w.refresh -= REFRESH_EVERY;
            } else {
                w.refresh -= REFRESH_EVERY - REFRESH_HOLD;
                w.clock += REFRESH_HOLD;
            }
        }
        w.memory.cart.run_to(w.clock);
        if w.clock >= w.gun_at {
            w.gun_sees();
        }
        if w.clock >= w.vdp.next_event() {
            w.run_vdp();
        }
        self.run_z80();
    }

    /// Run the Z80 up to the 68000's clock, unless it is stopped. What it
    /// reads through its window moves that clock on as well.
    pub fn run_z80(&mut self) {
        let w = &mut self.wires;
        if w.z80_reset || w.bus_request {
            w.z80_clock = w.z80_clock.max(w.clock);
            return;
        }
        while w.z80_clock < w.clock {
            if w.z80_interrupt {
                self.z80.interrupt(w);
            }
            self.z80.step(w);
        }
    }

    /// The two lines from the 68000 to the Z80, at 0xA11100 and 0xA11200:
    /// bit 0 of the upper byte of each.
    fn z80_lines(&mut self, addr: u32, high: bool) {
        self.run_z80();
        let w = &mut self.wires;
        if addr & 0xFF00 == 0x1100 {
            if high && !w.bus_request {
                // The Z80 lets go within a machine cycle, six clocks at the
                // most, and does the rest of its instruction afterwards;
                // held in reset, not before the reset is over.
                let done = w.z80_clock.max(w.clock);
                w.granted_at = if w.z80_reset { u64::MAX } else { done.min(w.clock + 6 * Z80) };
                w.z80_owes = done.saturating_sub(w.granted_at);
            } else if !high && w.bus_request {
                w.z80_clock = w.clock + M68K + w.z80_owes;
            }
            w.bus_request = high;
        } else {
            if high && w.z80_reset {
                self.z80.reset();
                w.z80_owes = 0;
                w.z80_clock = w.clock;
                if w.bus_request {
                    w.granted_at = w.clock;
                }
            }
            if !high && !w.z80_reset {
                // The FM chip is on the same reset line.
                w.sound.reset_fm(w.clock);
            }
            w.z80_reset = !high;
        }
    }

    pub fn save_state(&self, w: &mut StateWriter) {
        let s = &self.wires;
        w.section(*b"MDBS", 3);
        w.u64(s.clock);
        w.u64(s.z80_clock);
        s.memory.cart.save_state(w);
        w.bytes(&s.memory.ram[..]);
        w.bytes(&s.z80_ram[..]);
        w.u32(s.bank);
        w.bool(s.bus_request);
        w.bool(s.z80_reset);
        w.u64(s.granted_at);
        w.u64(s.z80_owes);
        for port in &s.ports {
            port.save_state(w);
        }
        w.u16(s.open);
        w.u8(s.seen);
        w.u8(s.looked);
        w.u64(s.refresh);
        s.sound.save_state(w);
        s.vdp.save_state(w);
        self.z80.save_state(w);
    }

    pub fn load_state(&mut self, r: &mut StateReader) -> Result<(), StateError> {
        let s = &mut self.wires;
        r.section(*b"MDBS")?;
        s.clock = r.u64()?;
        s.z80_clock = r.u64()?;
        s.memory.cart.load_state(r)?;
        r.bytes_into(&mut s.memory.ram[..])?;
        r.bytes_into(&mut s.z80_ram[..])?;
        s.bank = r.u32()? & 0x1FF;
        s.bus_request = r.bool()?;
        s.z80_reset = r.bool()?;
        s.granted_at = r.u64()?;
        s.z80_owes = r.u64()?;
        for port in &mut s.ports {
            port.load_state(r)?;
        }
        s.open = r.u16()?;
        s.seen = r.u8()?.min(7);
        s.looked = r.u8()?.min(7);
        s.refresh = r.u64()?;
        s.sound.load_state(r)?;
        s.vdp.load_state(r)?;
        s.frame = false;
        s.gun_at = u64::MAX;
        s.lines();
        self.z80 = z80::Cpu::load_state(r)?;
        Ok(())
    }
}

impl m68k::Bus for Bus {
    fn read_word(&mut self, addr: u32, _fc: u8) -> u16 {
        self.wires.look();
        self.access(addr);
        self.wires.read_word(addr)
    }

    fn read_byte(&mut self, addr: u32, _fc: u8) -> u8 {
        self.wires.look();
        self.access(addr);
        self.wires.read_byte(addr)
    }

    fn write_word(&mut self, addr: u32, _fc: u8, value: u16) {
        self.wires.look();
        if addr & 0xFF_FF00 == 0xA1_1100 || addr & 0xFF_FF00 == 0xA1_1200 {
            self.z80_lines(addr, value & 0x100 != 0);
        }
        self.access(addr);
        self.wires.write_word(addr, value);
    }

    fn write_byte(&mut self, addr: u32, _fc: u8, value: u8) {
        self.wires.look();
        if (addr & 0xFF_FF01 == 0xA1_1100) || (addr & 0xFF_FF01 == 0xA1_1200) {
            self.z80_lines(addr, value & 1 != 0);
        }
        self.access(addr);
        self.wires.write_byte(addr, value);
    }

    fn test_and_set(&mut self, addr: u32, _fc: u8) -> u8 {
        self.wires.look();
        // The console doesn't let TAS's write through: the byte is read
        // and stays as it was, which a few games count on.
        let value = self.wires.read_byte(addr);
        self.pass(10 * M68K);
        value
    }

    fn idle(&mut self, cycles: u32) {
        self.wires.look();
        self.pass(u64::from(cycles) * M68K);
    }

    fn reset_devices(&mut self) {
        // RESET's line reaches the controller ports and the sound chip,
        // not the video chip or the Z80.
        for port in &mut self.wires.ports {
            port.reset();
        }
    }

    fn acknowledge(&mut self, level: u8) -> Option<u8> {
        let w = &mut self.wires;
        w.run_vdp();
        w.vdp.acknowledge(level);
        w.lines();
        self.pass(4 * M68K);
        None
    }
}
