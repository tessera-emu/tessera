//! Hudson's HuC6280, the PC Engine's processor: a 65C02 with more
//! instructions, eight page registers and two speeds.
//!
//! An interpreter that makes every access the chip makes, and spends a
//! cycle at a time, so the picture chip and the rest see each access at the
//! right moment. An address is turned by the page registers into one of the
//! 2 MB on the bus. [`OnChip`] is what else is on the chip and has to do
//! with the processor: the timer and the interrupts. Its sound and its
//! controller port are the system's.
//!
//! Its undefined opcodes do nothing, for two cycles.
//!
//! What each instruction does in each cycle follows
//! [Mesen](https://github.com/SourMesen/Mesen2) (GPL-3.0), which the
//! single-step tests come from too (`crates/cpu/tests/huc6280.rs`). When the
//! timer steps and when an interrupt is noticed follow what the author of
//! Geargrafx measured on consoles
//! ([Turbo Tests](https://github.com/drhelius/turbo-tests/wiki)).

use tessera_core::{StateError, StateReader, StateWriter};

pub const FLAG_C: u8 = 0x01;
pub const FLAG_Z: u8 = 0x02;
pub const FLAG_I: u8 = 0x04;
pub const FLAG_D: u8 = 0x08;
pub const FLAG_B: u8 = 0x10;
/// Memory operation: the next instruction's sum goes to the zero page at X
/// and not to A.
pub const FLAG_T: u8 = 0x20;
pub const FLAG_V: u8 = 0x40;
pub const FLAG_N: u8 = 0x80;

/// The CD add-on's interrupt, whose vector BRK uses too.
pub const IRQ2: u8 = 1;
/// The picture chip's interrupt.
pub const IRQ1: u8 = 2;
/// The timer's interrupt.
pub const TIMER: u8 = 4;

const IRQ2_VECTOR: u16 = 0xFFF6;
const IRQ1_VECTOR: u16 = 0xFFF8;
const TIMER_VECTOR: u16 = 0xFFFA;
const RESET_VECTOR: u16 = 0xFFFE;

const ZERO_PAGE: u16 = 0x2000;
const STACK: u16 = 0x2100;

/// The picture chip's ports, on the bus. ST0, ST1 and ST2 write to them
/// whatever the page registers say.
const VDC: u32 = 0x1F_E000;
/// Where the color chip's end.
const VIDEO_END: u32 = 0x1F_E800;
/// The sound, the timer, the controller port and the interrupts, which a
/// block move reads as 0.
const IO: std::ops::Range<u32> = VIDEO_END..0x1F_F800;
/// The interrupts' registers.
const INTERRUPTS: std::ops::Range<u32> = 0x1F_F400..0x1F_F800;

/// The console around the processor. Addresses have 21 bits.
pub trait Bus {
    /// The console's registers are in the bus's last 8 KB, and the processor
    /// treats some of them its own way.
    const REGISTERS: bool = true;

    /// A cycle goes by. What's read or written in it comes after, and then,
    /// at the picture and color chips, one cycle more.
    fn cycle(&mut self);
    fn read(&mut self, addr: u32) -> u8;
    fn write(&mut self, addr: u32, value: u8);
    /// ST0, ST1 or ST2 writes to the picture chip's port at `addr`. With two
    /// such chips, which one is up to the console.
    fn send(&mut self, addr: u32, value: u8) {
        self.write(addr, value);
    }
    /// The interrupts asked for and not turned off: [`IRQ1`], [`IRQ2`] and
    /// [`TIMER`].
    fn interrupts(&self) -> u8;
    /// Cycles are fast from now on (7.16 MHz), or slow (1.79 MHz).
    fn set_speed(&mut self, fast: bool);
    /// A block move starts moving, or has moved its last. Its accesses hold
    /// the color chip longer than others.
    fn block_move(&mut self, _on: bool) {}
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Cpu {
    pub a: u8,
    pub x: u8,
    pub y: u8,
    pub s: u8,
    pub p: u8,
    pub pc: u16,
    /// Which 8 KB of the bus each eighth of the 64 KB is.
    pub mpr: [u8; 8],
    /// What TMA gives when it's asked for no register: the last value TAM or
    /// TMA moved.
    mpr_last: u8,
    /// The interrupts seen in the last cycle.
    seen: u8,
    fast: bool,
    /// T was set as this instruction began.
    to_memory: bool,
}

impl Default for Cpu {
    fn default() -> Self {
        Self::new()
    }
}

#[derive(Clone, Copy)]
enum Mode {
    Imm,
    Zp,
    Zpx,
    Zpy,
    Abs,
    Absx,
    Absy,
    Ind,
    Indx,
    Indy,
}

use Mode::*;

impl Cpu {
    pub fn new() -> Self {
        Self {
            a: 0,
            x: 0,
            y: 0,
            s: 0,
            p: FLAG_I,
            pc: 0,
            mpr: [0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0],
            mpr_last: 0,
            seen: 0,
            fast: false,
            to_memory: false,
        }
    }

    /// Start at the reset vector, which is in the bus's first 8 KB, at the
    /// slow speed.
    pub fn reset(&mut self, bus: &mut impl Bus) {
        self.set_speed(bus, false);
        self.mpr[7] = 0;
        self.p = (self.p | FLAG_I) & !(FLAG_D | FLAG_T);
        self.seen = 0;
        self.pc = self.read_word(bus, RESET_VECTOR);
    }

    /// Run one instruction, and the start of an interrupt that came by then.
    pub fn step(&mut self, bus: &mut impl Bus) {
        self.to_memory = self.flag(FLAG_T);
        self.p &= !FLAG_T;
        let op = self.fetch(bus);
        self.execute(bus, op);
        if self.seen != 0 {
            self.interrupt(bus);
        }
    }

    // ----- cycles --------------------------------------------------------------

    #[inline]
    fn idle(&mut self, bus: &mut impl Bus) {
        bus.cycle();
        self.seen = if self.flag(FLAG_I) {
            0
        } else {
            bus.interrupts()
        };
    }

    #[inline]
    fn on_bus(&self, addr: u16) -> u32 {
        u32::from(self.mpr[usize::from(addr >> 13)]) << 13 | u32::from(addr & 0x1FFF)
    }

    #[inline]
    fn read<B: Bus>(&mut self, bus: &mut B, addr: u16) -> u8 {
        self.idle(bus);
        let addr = self.on_bus(addr);
        let v = bus.read(addr);
        if B::REGISTERS && (VDC..VIDEO_END).contains(&addr) {
            // A slow read of the picture chip's status takes its interrupt
            // back in time. A fast one is too late.
            if !self.fast {
                self.seen &= bus.interrupts();
            }
            bus.cycle();
        }
        v
    }

    #[inline]
    fn write<B: Bus>(&mut self, bus: &mut B, addr: u16, v: u8) {
        self.write_bus(bus, self.on_bus(addr), v);
    }

    #[inline]
    fn write_bus<B: Bus>(&mut self, bus: &mut B, addr: u32, v: u8) {
        self.idle(bus);
        bus.write(addr, v);
        if B::REGISTERS && (VDC..VIDEO_END).contains(&addr) {
            // An interrupt in this cycle waits for the next instruction.
            bus.cycle();
        } else if B::REGISTERS && INTERRUPTS.contains(&addr) && addr & 3 == 3 {
            // The timer's, taken back in time. One only turned off isn't.
            self.seen &= bus.interrupts() | !TIMER;
        }
    }

    fn send<B: Bus>(&mut self, bus: &mut B, addr: u32, v: u8) {
        self.idle(bus);
        bus.send(addr, v);
        if B::REGISTERS {
            bus.cycle();
        }
    }

    fn set_speed(&mut self, bus: &mut impl Bus, fast: bool) {
        self.fast = fast;
        bus.set_speed(fast);
    }

    fn read_word(&mut self, bus: &mut impl Bus, addr: u16) -> u16 {
        let lo = self.read(bus, addr);
        let hi = self.read(bus, addr.wrapping_add(1));
        u16::from_le_bytes([lo, hi])
    }

    #[inline]
    fn fetch(&mut self, bus: &mut impl Bus) -> u8 {
        let pc = self.pc;
        self.pc = pc.wrapping_add(1);
        self.read(bus, pc)
    }

    fn fetch_word(&mut self, bus: &mut impl Bus) -> u16 {
        let lo = self.fetch(bus);
        let hi = self.fetch(bus);
        u16::from_le_bytes([lo, hi])
    }

    /// The read of the next byte that instructions without an operand make.
    fn implied(&mut self, bus: &mut impl Bus) {
        self.read(bus, self.pc);
    }

    fn push(&mut self, bus: &mut impl Bus, v: u8) {
        self.write(bus, STACK | u16::from(self.s), v);
        self.s = self.s.wrapping_sub(1);
    }

    fn push_pc(&mut self, bus: &mut impl Bus, pc: u16) {
        let [lo, hi] = pc.to_le_bytes();
        self.push(bus, hi);
        self.push(bus, lo);
    }

    fn pop(&mut self, bus: &mut impl Bus) -> u8 {
        self.s = self.s.wrapping_add(1);
        self.read(bus, STACK | u16::from(self.s))
    }

    fn pop_pc(&mut self, bus: &mut impl Bus) -> u16 {
        let lo = self.pop(bus);
        let hi = self.pop(bus);
        u16::from_le_bytes([lo, hi])
    }

    // ----- operands ------------------------------------------------------------

    /// A pointer in the zero page, which wraps within it.
    fn pointer(&mut self, bus: &mut impl Bus, index: u8) -> u16 {
        let zp = self.fetch(bus);
        self.idle(bus);
        let zp = zp.wrapping_add(index);
        let lo = self.read(bus, ZERO_PAGE | u16::from(zp));
        let hi = self.read(bus, ZERO_PAGE | u16::from(zp.wrapping_add(1)));
        self.idle(bus);
        u16::from_le_bytes([lo, hi])
    }

    fn zero_page(&mut self, bus: &mut impl Bus, index: u8) -> u16 {
        let zp = self.fetch(bus).wrapping_add(index);
        self.idle(bus);
        ZERO_PAGE | u16::from(zp)
    }

    fn absolute(&mut self, bus: &mut impl Bus, index: u8) -> u16 {
        let addr = self.fetch_word(bus);
        self.idle(bus);
        addr.wrapping_add(index.into())
    }

    /// The operand's address. Indexing costs nothing here, whatever page it
    /// ends in.
    #[inline]
    fn address(&mut self, bus: &mut impl Bus, mode: Mode) -> u16 {
        match mode {
            Imm => {
                let pc = self.pc;
                self.pc = pc.wrapping_add(1);
                pc
            }
            Zp => self.zero_page(bus, 0),
            Zpx => self.zero_page(bus, self.x),
            Zpy => self.zero_page(bus, self.y),
            Abs => self.absolute(bus, 0),
            Absx => self.absolute(bus, self.x),
            Absy => self.absolute(bus, self.y),
            Ind => self.pointer(bus, 0),
            Indx => self.pointer(bus, self.x),
            Indy => self.pointer(bus, 0).wrapping_add(self.y.into()),
        }
    }

    #[inline]
    fn load(&mut self, bus: &mut impl Bus, mode: Mode) -> u8 {
        let addr = self.address(bus, mode);
        self.read(bus, addr)
    }

    #[inline]
    fn store(&mut self, bus: &mut impl Bus, mode: Mode, v: u8) {
        let addr = self.address(bus, mode);
        self.write(bus, addr, v);
    }

    #[inline]
    fn modify(&mut self, bus: &mut impl Bus, mode: Mode, op: impl FnOnce(&mut Self, u8) -> u8) {
        let addr = self.address(bus, mode);
        let old = self.read(bus, addr);
        self.idle(bus);
        let new = op(self, old);
        self.write(bus, addr, new);
    }

    // ----- flags and sums ------------------------------------------------------

    #[inline]
    fn flag(&self, f: u8) -> bool {
        self.p & f != 0
    }

    #[inline]
    fn set_flag(&mut self, f: u8, on: bool) {
        self.p = self.p & !f | if on { f } else { 0 };
    }

    /// Z and N by a value, which comes back.
    #[inline]
    fn zn(&mut self, v: u8) -> u8 {
        self.p = self.p & !(FLAG_Z | FLAG_N) | if v == 0 { FLAG_Z } else { 0 } | v & FLAG_N;
        v
    }

    /// Put `op` of A and the operand in A; or, after SET, of the zero page
    /// at X and the operand back there.
    fn sum(
        &mut self,
        bus: &mut impl Bus,
        mode: Mode,
        op: impl FnOnce(&mut Self, &mut dyn FnMut(&mut Self), u8, u8) -> u8,
    ) {
        let v = self.load(bus, mode);
        if self.to_memory {
            let at = ZERO_PAGE | u16::from(self.x);
            let old = self.read(bus, at);
            self.idle(bus);
            let new = op(self, &mut |cpu| cpu.idle(bus), old, v);
            self.zn(new);
            self.write(bus, at, new);
        } else {
            let a = self.a;
            let new = op(self, &mut |cpu| cpu.implied(bus), a, v);
            self.a = self.zn(new);
        }
    }

    fn add(&mut self, a: u8, v: u8) -> u8 {
        let sum = u16::from(a) + u16::from(v) + u16::from(self.p & FLAG_C);
        let r = sum as u8;
        self.set_flag(FLAG_C, sum > 0xFF);
        self.set_flag(FLAG_V, !(a ^ v) & (a ^ r) & 0x80 != 0);
        r
    }

    /// Decimal sums leave V as it was, and take a cycle more.
    fn add_decimal(&mut self, a: u8, v: u8) -> u8 {
        let (a, v) = (u16::from(a), u16::from(v));
        let mut lo = (a & 0x0F) + (v & 0x0F) + u16::from(self.p & FLAG_C);
        if lo > 0x09 {
            lo += 0x06;
        }
        let mut sum = (a & 0xF0) + (v & 0xF0) + if lo > 0x0F { 0x10 } else { 0 } + (lo & 0x0F);
        if sum > 0x9F {
            sum += 0x60;
        }
        self.set_flag(FLAG_C, sum > 0xFF);
        sum as u8
    }

    /// Take away, with `v` already turned over.
    fn sub_decimal(&mut self, a: u8, v: u8) -> u8 {
        let (a, v) = (i32::from(a), i32::from(v));
        let mut lo = (a & 0x0F) + (v & 0x0F) + i32::from(self.p & FLAG_C);
        if lo <= 0x0F {
            lo -= 0x06;
        }
        let mut sum = (a & 0xF0) + (v & 0xF0) + if lo > 0x0F { 0x10 } else { 0 } + (lo & 0x0F);
        if sum <= 0xFF {
            sum -= 0x60;
        }
        self.set_flag(FLAG_C, sum > 0xFF);
        sum as u8
    }

    /// SBC takes no notice of SET.
    fn sbc(&mut self, bus: &mut impl Bus, mode: Mode) {
        let v = !self.load(bus, mode);
        let r = if self.flag(FLAG_D) {
            if self.to_memory {
                self.idle(bus);
            } else {
                self.implied(bus);
            }
            self.sub_decimal(self.a, v)
        } else {
            self.add(self.a, v)
        };
        self.a = self.zn(r);
    }

    #[inline]
    fn compare(&mut self, bus: &mut impl Bus, mode: Mode, reg: u8) {
        let v = self.load(bus, mode);
        self.set_flag(FLAG_C, reg >= v);
        self.zn(reg.wrapping_sub(v));
    }

    fn asl(&mut self, v: u8) -> u8 {
        self.set_flag(FLAG_C, v & 0x80 != 0);
        self.zn(v << 1)
    }

    fn lsr(&mut self, v: u8) -> u8 {
        self.set_flag(FLAG_C, v & 1 != 0);
        self.zn(v >> 1)
    }

    fn rol(&mut self, v: u8) -> u8 {
        let r = v << 1 | self.p & FLAG_C;
        self.set_flag(FLAG_C, v & 0x80 != 0);
        self.zn(r)
    }

    fn ror(&mut self, v: u8) -> u8 {
        let r = v >> 1 | (self.p & FLAG_C) << 7;
        self.set_flag(FLAG_C, v & 1 != 0);
        self.zn(r)
    }

    /// N and V from a byte in memory, Z from what a test left of it.
    fn test_flags(&mut self, v: u8, left: u8) {
        self.p = self.p & !(FLAG_N | FLAG_V | FLAG_Z) | v & (FLAG_N | FLAG_V);
        self.set_flag(FLAG_Z, left == 0);
    }

    fn bit(&mut self, bus: &mut impl Bus, mode: Mode) {
        let v = self.load(bus, mode);
        self.test_flags(v, v & self.a);
    }

    /// TSB and TRB set Z by what they write, in Mesen, Mednafen and
    /// Geargrafx, and not by A and the byte as a 65C02 does.
    fn tsb(&mut self, v: u8) -> u8 {
        let r = v | self.a;
        self.test_flags(v, r);
        r
    }

    fn trb(&mut self, v: u8) -> u8 {
        let r = v & !self.a;
        self.test_flags(v, r);
        r
    }

    fn tst(&mut self, bus: &mut impl Bus, mode: Mode) {
        let mask = self.fetch(bus);
        let addr = self.address(bus, mode);
        self.idle(bus);
        let v = self.read(bus, addr);
        self.idle(bus);
        self.test_flags(v, v & mask);
    }

    // ----- jumps ---------------------------------------------------------------

    fn jump_by(&mut self, offset: u8) {
        self.pc = self.pc.wrapping_add(offset as i8 as u16);
    }

    fn branch(&mut self, bus: &mut impl Bus, taken: bool) {
        let offset = self.fetch(bus);
        if taken {
            self.implied(bus);
            self.idle(bus);
            self.jump_by(offset);
        }
    }

    /// BBR and BBS: jump by a bit of the zero page.
    fn branch_on_bit(&mut self, bus: &mut impl Bus, bit: u8, set: bool) {
        let addr = self.zero_page(bus, 0);
        let offset = self.fetch(bus);
        self.idle(bus);
        if (self.read(bus, addr) >> bit & 1 != 0) == set {
            self.idle(bus);
            self.idle(bus);
            self.jump_by(offset);
        }
    }

    /// Take the interrupt seen in the last cycle, whether or not it's still
    /// asked for.
    fn interrupt(&mut self, bus: &mut impl Bus) {
        let vector = if self.seen & TIMER != 0 {
            TIMER_VECTOR
        } else if self.seen & IRQ1 != 0 {
            IRQ1_VECTOR
        } else {
            IRQ2_VECTOR
        };
        self.implied(bus);
        self.implied(bus);
        self.call(bus, vector, 0);
    }

    fn call(&mut self, bus: &mut impl Bus, vector: u16, brk: u8) {
        self.push_pc(bus, self.pc);
        self.push(bus, self.p | brk);
        self.p = self.p & !(FLAG_D | FLAG_T) | FLAG_I;
        self.pc = self.read_word(bus, vector);
        self.idle(bus);
    }

    /// The five block moves, which nothing interrupts. `src` and `dst` are
    /// what each address moves by, after an even byte and after an odd one.
    fn block<B: Bus>(&mut self, bus: &mut B, src_by: [i8; 2], dst_by: [i8; 2]) {
        self.implied(bus);
        self.idle(bus);
        for v in [self.y, self.a, self.x] {
            self.push(bus, v);
        }
        let mut src = self.fetch_word(bus);
        let mut dst = self.fetch_word(bus);
        let mut length = self.fetch_word(bus);
        self.idle(bus);
        let mut odd = 0;
        bus.block_move(true);
        loop {
            self.idle(bus);
            let io = B::REGISTERS && IO.contains(&self.on_bus(src));
            let v = self.read(bus, src) & if io { 0 } else { 0xFF };
            self.idle(bus);
            self.write(bus, dst, v);
            self.idle(bus);
            self.idle(bus);
            src = src.wrapping_add(src_by[odd] as u16);
            dst = dst.wrapping_add(dst_by[odd] as u16);
            odd ^= 1;
            // A length of 0 is 65,536.
            length = length.wrapping_sub(1);
            if length == 0 {
                break;
            }
        }
        bus.block_move(false);
        self.idle(bus);
        self.x = self.pop(bus);
        self.a = self.pop(bus);
        self.y = self.pop(bus);
    }

    // ----- instructions --------------------------------------------------------

    /// The modes of ORA, AND, EOR, ADC, STA, LDA, CMP and SBC, which are the
    /// opcode's last five bits.
    #[inline]
    fn sum_mode(op: u8) -> Mode {
        match op & 0x1F {
            0x01 => Indx,
            0x05 => Zp,
            0x09 => Imm,
            0x0D => Abs,
            0x11 => Indy,
            0x12 => Ind,
            0x15 => Zpx,
            0x19 => Absy,
            _ => Absx,
        }
    }

    #[rustfmt::skip]
    fn execute(&mut self, bus: &mut impl Bus, op: u8) {
        match op {
            0x01 | 0x05 | 0x09 | 0x0D | 0x11 | 0x12 | 0x15 | 0x19 | 0x1D => self.sum(bus, Self::sum_mode(op), |_, _, a, v| a | v),
            0x21 | 0x25 | 0x29 | 0x2D | 0x31 | 0x32 | 0x35 | 0x39 | 0x3D => self.sum(bus, Self::sum_mode(op), |_, _, a, v| a & v),
            0x41 | 0x45 | 0x49 | 0x4D | 0x51 | 0x52 | 0x55 | 0x59 | 0x5D => self.sum(bus, Self::sum_mode(op), |_, _, a, v| a ^ v),
            0x61 | 0x65 | 0x69 | 0x6D | 0x71 | 0x72 | 0x75 | 0x79 | 0x7D => self.sum(bus, Self::sum_mode(op), |cpu, one_more, a, v| {
                if cpu.flag(FLAG_D) {
                    one_more(cpu);
                    cpu.add_decimal(a, v)
                } else {
                    cpu.add(a, v)
                }
            }),
            0x81 | 0x85 | 0x8D | 0x91 | 0x92 | 0x95 | 0x99 | 0x9D => self.store(bus, Self::sum_mode(op), self.a),
            0xA1 | 0xA5 | 0xA9 | 0xAD | 0xB1 | 0xB2 | 0xB5 | 0xB9 | 0xBD => {
                let v = self.load(bus, Self::sum_mode(op));
                self.a = self.zn(v);
            }
            0xC1 | 0xC5 | 0xC9 | 0xCD | 0xD1 | 0xD2 | 0xD5 | 0xD9 | 0xDD => self.compare(bus, Self::sum_mode(op), self.a),
            0xE1 | 0xE5 | 0xE9 | 0xED | 0xF1 | 0xF2 | 0xF5 | 0xF9 | 0xFD => self.sbc(bus, Self::sum_mode(op)),

            // LDX, LDY, STX, STY, STZ, CPX, CPY
            0xA2 => { let v = self.load(bus, Imm); self.x = self.zn(v); }
            0xA6 => { let v = self.load(bus, Zp); self.x = self.zn(v); }
            0xAE => { let v = self.load(bus, Abs); self.x = self.zn(v); }
            0xB6 => { let v = self.load(bus, Zpy); self.x = self.zn(v); }
            0xBE => { let v = self.load(bus, Absy); self.x = self.zn(v); }
            0xA0 => { let v = self.load(bus, Imm); self.y = self.zn(v); }
            0xA4 => { let v = self.load(bus, Zp); self.y = self.zn(v); }
            0xAC => { let v = self.load(bus, Abs); self.y = self.zn(v); }
            0xB4 => { let v = self.load(bus, Zpx); self.y = self.zn(v); }
            0xBC => { let v = self.load(bus, Absx); self.y = self.zn(v); }
            0x86 => self.store(bus, Zp, self.x),
            0x8E => self.store(bus, Abs, self.x),
            0x96 => self.store(bus, Zpy, self.x),
            0x84 => self.store(bus, Zp, self.y),
            0x8C => self.store(bus, Abs, self.y),
            0x94 => self.store(bus, Zpx, self.y),
            0x64 => self.store(bus, Zp, 0),
            0x74 => self.store(bus, Zpx, 0),
            0x9C => self.store(bus, Abs, 0),
            0x9E => self.store(bus, Absx, 0),
            0xE0 => self.compare(bus, Imm, self.x),
            0xE4 => self.compare(bus, Zp, self.x),
            0xEC => self.compare(bus, Abs, self.x),
            0xC0 => self.compare(bus, Imm, self.y),
            0xC4 => self.compare(bus, Zp, self.y),
            0xCC => self.compare(bus, Abs, self.y),

            // ASL, ROL, LSR, ROR, DEC, INC
            0x06 => self.modify(bus, Zp, Self::asl),
            0x0E => self.modify(bus, Abs, Self::asl),
            0x16 => self.modify(bus, Zpx, Self::asl),
            0x1E => self.modify(bus, Absx, Self::asl),
            0x26 => self.modify(bus, Zp, Self::rol),
            0x2E => self.modify(bus, Abs, Self::rol),
            0x36 => self.modify(bus, Zpx, Self::rol),
            0x3E => self.modify(bus, Absx, Self::rol),
            0x46 => self.modify(bus, Zp, Self::lsr),
            0x4E => self.modify(bus, Abs, Self::lsr),
            0x56 => self.modify(bus, Zpx, Self::lsr),
            0x5E => self.modify(bus, Absx, Self::lsr),
            0x66 => self.modify(bus, Zp, Self::ror),
            0x6E => self.modify(bus, Abs, Self::ror),
            0x76 => self.modify(bus, Zpx, Self::ror),
            0x7E => self.modify(bus, Absx, Self::ror),
            0xC6 => self.modify(bus, Zp, |cpu, v| cpu.zn(v.wrapping_sub(1))),
            0xCE => self.modify(bus, Abs, |cpu, v| cpu.zn(v.wrapping_sub(1))),
            0xD6 => self.modify(bus, Zpx, |cpu, v| cpu.zn(v.wrapping_sub(1))),
            0xDE => self.modify(bus, Absx, |cpu, v| cpu.zn(v.wrapping_sub(1))),
            0xE6 => self.modify(bus, Zp, |cpu, v| cpu.zn(v.wrapping_add(1))),
            0xEE => self.modify(bus, Abs, |cpu, v| cpu.zn(v.wrapping_add(1))),
            0xF6 => self.modify(bus, Zpx, |cpu, v| cpu.zn(v.wrapping_add(1))),
            0xFE => self.modify(bus, Absx, |cpu, v| cpu.zn(v.wrapping_add(1))),
            0x0A => { self.implied(bus); self.a = self.asl(self.a); }
            0x2A => { self.implied(bus); self.a = self.rol(self.a); }
            0x4A => { self.implied(bus); self.a = self.lsr(self.a); }
            0x6A => { self.implied(bus); self.a = self.ror(self.a); }
            0x3A => { self.implied(bus); self.a = self.zn(self.a.wrapping_sub(1)); }
            0x1A => { self.implied(bus); self.a = self.zn(self.a.wrapping_add(1)); }
            0xCA => { self.implied(bus); self.x = self.zn(self.x.wrapping_sub(1)); }
            0xE8 => { self.implied(bus); self.x = self.zn(self.x.wrapping_add(1)); }
            0x88 => { self.implied(bus); self.y = self.zn(self.y.wrapping_sub(1)); }
            0xC8 => { self.implied(bus); self.y = self.zn(self.y.wrapping_add(1)); }

            // BIT, TSB, TRB, TST
            0x24 => self.bit(bus, Zp),
            0x2C => self.bit(bus, Abs),
            0x34 => self.bit(bus, Zpx),
            0x3C => self.bit(bus, Absx),
            0x89 => self.bit(bus, Imm),
            0x04 => self.modify(bus, Zp, Self::tsb),
            0x0C => self.modify(bus, Abs, Self::tsb),
            0x14 => self.modify(bus, Zp, Self::trb),
            0x1C => self.modify(bus, Abs, Self::trb),
            0x83 => self.tst(bus, Zp),
            0x93 => self.tst(bus, Abs),
            0xA3 => self.tst(bus, Zpx),
            0xB3 => self.tst(bus, Absx),

            // Between the registers
            0xAA => { self.implied(bus); self.x = self.zn(self.a); }
            0x8A => { self.implied(bus); self.a = self.zn(self.x); }
            0xA8 => { self.implied(bus); self.y = self.zn(self.a); }
            0x98 => { self.implied(bus); self.a = self.zn(self.y); }
            0xBA => { self.implied(bus); self.x = self.zn(self.s); }
            0x9A => { self.implied(bus); self.s = self.x; }
            0x02 => { self.implied(bus); self.idle(bus); std::mem::swap(&mut self.x, &mut self.y); }
            0x22 => { self.implied(bus); self.idle(bus); std::mem::swap(&mut self.a, &mut self.x); }
            0x42 => { self.implied(bus); self.idle(bus); std::mem::swap(&mut self.a, &mut self.y); }
            0x62 => { self.implied(bus); self.a = 0; }
            0x82 => { self.implied(bus); self.x = 0; }
            0xC2 => { self.implied(bus); self.y = 0; }

            // The stack
            0x48 => { self.implied(bus); self.push(bus, self.a); }
            0xDA => { self.implied(bus); self.push(bus, self.x); }
            0x5A => { self.implied(bus); self.push(bus, self.y); }
            0x08 => { self.implied(bus); self.push(bus, self.p | FLAG_B); }
            0x68 => { self.implied(bus); self.idle(bus); let v = self.pop(bus); self.a = self.zn(v); }
            0xFA => { self.implied(bus); self.idle(bus); let v = self.pop(bus); self.x = self.zn(v); }
            0x7A => { self.implied(bus); self.idle(bus); let v = self.pop(bus); self.y = self.zn(v); }
            0x28 => { self.implied(bus); self.idle(bus); self.p = self.pop(bus) & !FLAG_B; }

            // The flags
            0x18 => { self.implied(bus); self.p &= !FLAG_C; }
            0x38 => { self.implied(bus); self.p |= FLAG_C; }
            0x58 => { self.implied(bus); self.p &= !FLAG_I; }
            0x78 => { self.implied(bus); self.p |= FLAG_I; }
            0xB8 => { self.implied(bus); self.p &= !FLAG_V; }
            0xD8 => { self.implied(bus); self.p &= !FLAG_D; }
            0xF8 => { self.implied(bus); self.p |= FLAG_D; }
            0xF4 => { self.implied(bus); self.p |= FLAG_T; }

            // Jumps
            0x10 => self.branch(bus, !self.flag(FLAG_N)),
            0x30 => self.branch(bus, self.flag(FLAG_N)),
            0x50 => self.branch(bus, !self.flag(FLAG_V)),
            0x70 => self.branch(bus, self.flag(FLAG_V)),
            0x90 => self.branch(bus, !self.flag(FLAG_C)),
            0xB0 => self.branch(bus, self.flag(FLAG_C)),
            0xD0 => self.branch(bus, !self.flag(FLAG_Z)),
            0xF0 => self.branch(bus, self.flag(FLAG_Z)),
            0x80 => {
                let offset = self.fetch(bus);
                self.idle(bus);
                self.idle(bus);
                self.jump_by(offset);
            }
            0x44 => {
                let offset = self.fetch(bus);
                self.idle(bus);
                self.push_pc(bus, self.pc.wrapping_sub(1));
                for _ in 0..3 {
                    self.idle(bus);
                }
                self.jump_by(offset);
            }
            0x4C => self.pc = self.address(bus, Abs),
            0x6C | 0x7C => {
                let at = self.address(bus, if op == 0x6C { Abs } else { Absx });
                self.pc = self.read_word(bus, at);
                self.idle(bus);
            }
            0x20 => {
                let lo = self.fetch(bus);
                self.idle(bus);
                self.push_pc(bus, self.pc);
                let hi = self.fetch(bus);
                self.idle(bus);
                self.pc = u16::from_le_bytes([lo, hi]);
            }
            0x60 => {
                self.implied(bus);
                self.idle(bus);
                let pc = self.pop_pc(bus);
                self.idle(bus);
                self.idle(bus);
                self.pc = pc.wrapping_add(1);
            }
            0x40 => {
                self.implied(bus);
                self.idle(bus);
                self.p = self.pop(bus) & !FLAG_B;
                self.pc = self.pop_pc(bus);
                self.idle(bus);
            }
            0x00 => {
                self.fetch(bus);
                self.call(bus, IRQ2_VECTOR, FLAG_B);
            }

            // One bit of the zero page: RMB, SMB, BBR, BBS
            0x07 | 0x17 | 0x27 | 0x37 | 0x47 | 0x57 | 0x67 | 0x77 | 0x87 | 0x97 | 0xA7 | 0xB7 | 0xC7 | 0xD7 | 0xE7 | 0xF7 => {
                let bit = 1 << (op >> 4 & 7);
                let addr = self.address(bus, Zp);
                let v = self.read(bus, addr);
                self.idle(bus);
                self.idle(bus);
                self.write(bus, addr, if op & 0x80 != 0 { v | bit } else { v & !bit });
            }
            0x0F | 0x1F | 0x2F | 0x3F | 0x4F | 0x5F | 0x6F | 0x7F | 0x8F | 0x9F | 0xAF | 0xBF | 0xCF | 0xDF | 0xEF | 0xFF => {
                self.branch_on_bit(bus, op >> 4 & 7, op & 0x80 != 0);
            }

            // Block moves: TII, TDD, TIN, TIA, TAI
            0x73 => self.block(bus, [1, 1], [1, 1]),
            0xC3 => self.block(bus, [-1, -1], [-1, -1]),
            0xD3 => self.block(bus, [1, 1], [0, 0]),
            0xE3 => self.block(bus, [1, 1], [1, -1]),
            0xF3 => self.block(bus, [1, -1], [1, 1]),

            // ST0, ST1, ST2
            0x03 | 0x13 | 0x23 => {
                let v = self.fetch(bus);
                self.idle(bus);
                let port = match op {
                    0x03 => 0,
                    0x13 => 2,
                    _ => 3,
                };
                self.send(bus, VDC + port, v);
            }

            // TMA, TAM
            0x43 => {
                let which = self.fetch(bus);
                self.idle(bus);
                self.idle(bus);
                if which != 0 {
                    self.mpr_last = (0..8).filter(|i| which >> i & 1 != 0).fold(0, |v, i| v | self.mpr[i]);
                }
                self.a = self.mpr_last;
            }
            0x53 => {
                let which = self.fetch(bus);
                for _ in 0..3 {
                    self.idle(bus);
                }
                if which != 0 {
                    self.mpr_last = self.a;
                    for i in (0..8).filter(|i| which >> i & 1 != 0) {
                        self.mpr[i] = self.a;
                    }
                }
            }

            // CSL, CSH: the third cycle is at the new speed.
            0x54 | 0xD4 => {
                self.implied(bus);
                self.set_speed(bus, op == 0xD4);
                self.idle(bus);
            }

            // NOP, and what isn't an instruction.
            _ => self.implied(bus),
        }
    }

    pub fn save_state(&self, w: &mut StateWriter) {
        for v in [self.a, self.x, self.y, self.s, self.p] {
            w.u8(v);
        }
        w.u16(self.pc);
        for v in self.mpr {
            w.u8(v);
        }
        w.u8(self.mpr_last);
        w.bool(self.fast);
    }

    /// Between instructions, `seen` and `to_memory` aren't needed: both are
    /// found again before they're used.
    pub fn load_state(r: &mut StateReader) -> Result<Self, StateError> {
        let mut cpu = Self::new();
        for v in [&mut cpu.a, &mut cpu.x, &mut cpu.y, &mut cpu.s, &mut cpu.p] {
            *v = r.u8()?;
        }
        cpu.pc = r.u16()?;
        for v in &mut cpu.mpr {
            *v = r.u8()?;
        }
        cpu.mpr_last = r.u8()?;
        cpu.fast = r.bool()?;
        Ok(cpu)
    }
}

/// How many fast cycles the timer takes to count one down, at either speed.
const UNIT: u16 = 1024;

/// The timer and the interrupt controller, which are on the chip. The bus
/// has it, calls [`OnChip::cycle`] as each cycle goes by and passes on
/// what's read and written at their registers.
///
/// The timer has a clock of its own, as fast as a fast cycle, which on a
/// real console starts in one of three places beside the processor's. Here
/// it's always the one that ticks just before a cycle ends: after a write
/// takes hold, and before a read does.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct OnChip {
    /// Cycles take 3 of the console's clocks, not 12.
    pub fast: bool,
    /// The interrupts asked for: the system sets [`IRQ1`] and [`IRQ2`], and
    /// takes them back.
    pub asked: u8,
    /// Those turned off.
    off: u8,
    /// The last byte moved between the chip and its registers. Bits that
    /// aren't there read as they were in it.
    pub last: u8,
    running: bool,
    reload: u8,
    counter: u8,
    /// Ticks since the timer last counted.
    ticks: u16,
    /// Ticks until a count that's due is made and, if it was the last, the
    /// timer starts over. 0 when none is.
    due: u8,
    /// The timer started over in the last tick.
    just_now: bool,
}

impl OnChip {
    /// A cycle goes by, of so many of the console's clocks.
    #[inline]
    pub fn cycle(&mut self) -> u32 {
        if self.fast {
            self.tick();
            3
        } else {
            for _ in 0..4 {
                self.tick();
            }
            12
        }
    }

    #[inline]
    fn tick(&mut self) {
        self.just_now = false;
        if self.due != 0 {
            self.count();
        }
        if self.running {
            self.ticks += 1;
            if self.ticks == UNIT {
                self.ticks = 0;
                self.due = 3;
            }
        }
    }

    /// Two ticks after a unit ends the counter steps, and if it was at 0
    /// it's 0x7F for a tick, and only then starts over and asks for its
    /// interrupt.
    fn count(&mut self) {
        self.due -= 1;
        match self.due {
            1 if self.counter == 0 => self.counter = 0x7F,
            1 => {
                self.counter -= 1;
                self.due = 0;
            }
            0 => {
                self.counter = self.reload;
                self.asked |= TIMER;
                self.just_now = true;
            }
            _ => {}
        }
    }

    /// For [`Bus::interrupts`].
    #[inline]
    pub fn interrupts(&self) -> u8 {
        self.asked & !self.off
    }

    /// Read the timer: 0x0C00 to 0x0FFF of page 0xFF.
    pub fn read_timer(&mut self) -> u8 {
        self.last = self.last & 0x80 | self.counter;
        self.last
    }

    pub fn write_timer(&mut self, addr: u32, v: u8) {
        self.last = v;
        if addr & 1 == 0 {
            self.reload = v & 0x7F;
            if self.just_now {
                self.counter = self.reload;
            }
        } else if v & 1 != 0 && !self.running {
            self.running = true;
            self.counter = self.reload;
            self.ticks = 0;
        } else if v & 1 == 0 && self.running {
            // Stopped in the second half of a unit, it counts that one too.
            self.running = false;
            if self.ticks > UNIT / 2 || self.ticks == 0 && self.due == 3 {
                self.due = 3;
            }
        }
    }

    /// Read the interrupts' registers: 0x1400 to 0x17FF of page 0xFF.
    pub fn read_interrupts(&mut self, addr: u32) -> u8 {
        match addr & 3 {
            2 => self.last = self.last & 0xF8 | self.off,
            3 => self.last = self.last & 0xF8 | self.asked,
            _ => {}
        }
        self.last
    }

    pub fn write_interrupts(&mut self, addr: u32, v: u8) {
        self.last = v;
        match addr & 3 {
            2 => self.off = v & 7,
            3 if !self.just_now => self.asked &= !TIMER,
            _ => {}
        }
    }

    pub fn save_state(&self, w: &mut StateWriter) {
        w.bool(self.fast);
        for v in [self.asked, self.off, self.last] {
            w.u8(v);
        }
        w.bool(self.running);
        w.u8(self.reload);
        w.u8(self.counter);
        w.u16(self.ticks);
        w.u8(self.due);
        w.bool(self.just_now);
    }

    pub fn load_state(r: &mut StateReader) -> Result<Self, StateError> {
        Ok(Self {
            fast: r.bool()?,
            asked: r.u8()? & 7,
            off: r.u8()? & 7,
            last: r.u8()?,
            running: r.bool()?,
            reload: r.u8()? & 0x7F,
            counter: r.u8()? & 0x7F,
            ticks: r.u16()?.min(UNIT - 1),
            due: r.u8()?.min(3),
            just_now: r.bool()?,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 64 KB from the bus's start, with the chip's own registers and a
    /// picture chip that only asks for its interrupt until it's read.
    struct Machine {
        ram: Vec<u8>,
        chip: OnChip,
        /// Fast cycles gone by.
        time: u32,
    }

    impl Bus for Machine {
        fn cycle(&mut self) {
            self.time += self.chip.cycle() / 3;
        }
        fn read(&mut self, addr: u32) -> u8 {
            match addr {
                0x1F_E000..=0x1F_E3FF => {
                    self.chip.asked &= !IRQ1;
                    0
                }
                0x1F_EC00..=0x1F_EFFF => self.chip.read_timer(),
                0x1F_F400..=0x1F_F7FF => self.chip.read_interrupts(addr),
                _ => self.ram.get(addr as usize).copied().unwrap_or(0xFF),
            }
        }
        fn write(&mut self, addr: u32, v: u8) {
            match addr {
                0x1F_EC00..=0x1F_EFFF => self.chip.write_timer(addr, v),
                0x1F_F400..=0x1F_F7FF => self.chip.write_interrupts(addr, v),
                _ => {
                    if let Some(b) = self.ram.get_mut(addr as usize) {
                        *b = v;
                    }
                }
            }
        }
        fn interrupts(&self) -> u8 {
            self.chip.interrupts()
        }
        fn set_speed(&mut self, fast: bool) {
            self.chip.fast = fast;
        }
    }

    /// A program at 0xE000, at the fast speed, with the registers at 0x0000,
    /// RAM at 0x2000 and NOPs after it. The vectors point at 0xF200 (IRQ2),
    /// 0xF100 (IRQ1) and 0xF000 (the timer), each with an RTI.
    fn machine(program: &[u8]) -> (Cpu, Machine) {
        let mut m = Machine {
            ram: vec![0xEA; 0x1_0000],
            chip: OnChip::default(),
            time: 0,
        };
        m.ram[..program.len()].copy_from_slice(program);
        for at in [0x1000, 0x1100, 0x1200] {
            m.ram[at] = 0x40;
        }
        m.ram[0x1FF6..0x2000].copy_from_slice(&[0, 0xF2, 0, 0xF1, 0, 0xF0, 0, 0, 0, 0xE0]);
        let mut cpu = Cpu::new();
        cpu.reset(&mut m);
        cpu.set_speed(&mut m, true);
        cpu.mpr[1] = 1;
        cpu.s = 0xFF;
        m.time = 0;
        (cpu, m)
    }

    /// How many fast cycles each instruction of a program takes.
    fn times<const N: usize>(program: &[u8]) -> [u32; N] {
        let (mut cpu, mut m) = machine(program);
        [(); N].map(|()| {
            let before = m.time;
            cpu.step(&mut m);
            m.time - before
        })
    }

    // The numbers from here on are those Turbo Tests has from consoles, by
    // its test's name.

    /// SPEED CHANGE.
    #[test]
    fn the_speed_changes_before_the_last_cycle() {
        // CSL; NOP; LDA $0000; CSH
        let program = [0x54, 0xEA, 0xAD, 0, 0, 0xD4];
        assert_eq!(times(&program), [6, 8, 24, 9]);
    }

    /// VIDEO CYCLES and VIDEO BLOCKS.
    #[test]
    fn the_picture_chips_take_a_cycle_more() {
        // LDA $0000; STA $0406; ST0 #0; INC $0406; TST #1,$0000; LDA $0800
        let program = [
            0xAD, 0, 0, 0x8D, 6, 4, 0x03, 0, 0xEE, 6, 4, 0x93, 1, 0, 0, 0xAD, 0, 8,
        ];
        assert_eq!(times(&program), [6, 6, 5, 9, 9, 5]);
        // TIN of 32 bytes: RAM to the color chip, and it to itself.
        let program = [0xD3, 0, 0x20, 6, 4, 32, 0, 0xD3, 6, 4, 6, 4, 32, 0];
        assert_eq!(times(&program), [241, 273]);
    }

    /// BLOCK READ I/O.
    #[test]
    fn a_block_move_reads_the_ports_as_0() {
        // TII $1402,$2000,1
        let (mut cpu, mut m) = machine(&[0x73, 0x02, 0x14, 0, 0x20, 1, 0]);
        m.chip.write_interrupts(2, 6);
        m.chip.write_interrupts(0, 0xA0);
        cpu.step(&mut m);
        assert_eq!((m.ram[0x2000], m.chip.last), (0, 0xA6));
    }

    /// A timer started with `reload`, and so many fast cycles later.
    fn started(reload: u8, cycles: u32) -> OnChip {
        let mut chip = OnChip {
            fast: true,
            ..OnChip::default()
        };
        chip.write_timer(0, reload);
        chip.write_timer(1, 1);
        run(&mut chip, cycles);
        chip
    }

    fn run(chip: &mut OnChip, cycles: u32) {
        for _ in 0..cycles {
            chip.cycle();
        }
    }

    /// COUNTER, PERIOD, SECOND PERIOD, LONG PERIOD and UNDERFLOW READ.
    #[test]
    fn the_timer_counts_1024_fast_cycles_at_a_time() {
        for (at, v) in [
            (100, 5),
            (1020, 5),
            (1030, 4),
            (2045, 4),
            (2055, 3),
            (5116, 1),
            (5126, 0),
        ] {
            assert_eq!(started(5, at).read_timer(), v, "at {at}");
        }
        for (reload, period) in [(0, 1024), (1, 2048), (2, 3072), (7, 8192), (127, 131_072)] {
            let mut chip = started(reload, period + 1);
            assert_eq!(chip.read_interrupts(3), 0);
            run(&mut chip, 3);
            assert_eq!(chip.read_interrupts(3), TIMER);
            chip.write_interrupts(3, 0);
            run(&mut chip, period - 3);
            assert_eq!(chip.read_interrupts(3), 0);
            run(&mut chip, 3);
            assert_eq!(chip.read_interrupts(3), TIMER);
        }
        let near = [3071, 3072, 3073, 3074, 3075, 3076, 3077, 3078];
        let seen = near.map(|at| started(2, at).read_timer());
        assert_eq!(seen, [0, 0, 0, 0x7F, 2, 2, 2, 2]);
    }

    /// LOW SPEED: the timer doesn't slow with the processor.
    #[test]
    fn four_slow_cycles_worth_is_the_timers_too() {
        let mut slow = started(4, 6);
        slow.fast = false;
        let mut fast = started(4, 6);
        run(&mut slow, 600);
        run(&mut fast, 2400);
        slow.fast = true;
        assert_eq!(slow, fast);
    }

    /// RELOAD DEADLINE, ACK DEADLINE and START AGAIN.
    #[test]
    fn a_write_takes_hold_just_before_its_cycle_ends() {
        for (at, v) in [(1000, 20), (1026, 20), (1027, 20), (1028, 0)] {
            let mut chip = started(0, at);
            chip.write_timer(0, 20);
            run(&mut chip, 45);
            assert_eq!(chip.read_timer(), v, "at {at}");
        }
        for (at, v) in [
            (1000, TIMER),
            (1025, TIMER),
            (1027, TIMER),
            (1028, 0),
            (1030, 0),
        ] {
            let mut chip = started(0, at);
            chip.write_interrupts(3, 0);
            run(&mut chip, 45);
            assert_eq!(chip.read_interrupts(3) & 7, v, "at {at}");
        }
        let mut chip = started(1, 1500);
        chip.write_timer(1, 1);
        assert_eq!(chip, {
            let mut same = started(1, 1500);
            same.last = 1;
            same
        });
    }

    /// STOP 1ST HALF, STOP 2ND HALF and STOP REQUEST.
    #[test]
    fn stopped_past_the_middle_it_counts_once_more() {
        for (reload, at, v, asked) in [
            (5, 300, 5, 0),
            (5, 512, 5, 0),
            (5, 513, 4, 0),
            (5, 900, 4, 0),
            (5, 1024, 4, 0),
            (5, 1100, 4, 0),
            (5, 1536, 4, 0),
            (5, 1537, 3, 0),
            (0, 512, 0, 0),
            (0, 513, 0, TIMER),
            (1, 900, 0, 0),
            (1, 1537, 1, TIMER),
        ] {
            let mut chip = started(reload, at);
            chip.write_timer(1, 0);
            run(&mut chip, 2000);
            let got = (chip.read_timer(), chip.asked);
            assert_eq!(got, (v, asked), "{reload}, stopped at {at}");
        }
    }

    /// PRIORITY, MASK and ENTRY CYCLES.
    #[test]
    fn the_timer_goes_first_and_each_can_be_turned_off() {
        for (off, pc, time) in [
            (0, 0xF000, 10),
            (TIMER, 0xF100, 10),
            (TIMER | IRQ1, 0xF200, 10),
            (7, 0xE001, 2),
        ] {
            let (mut cpu, mut m) = machine(&[]);
            cpu.p &= !FLAG_I;
            m.chip.asked = 7;
            m.chip.write_interrupts(2, off);
            cpu.step(&mut m);
            assert_eq!((cpu.pc, m.time), (pc, time));
        }
    }

    /// AFTER CLI and AFTER RTI.
    #[test]
    fn an_interrupt_waits_for_the_instruction_after_cli_but_not_after_rti() {
        // CLI; SEI
        let (mut cpu, mut m) = machine(&[0x58, 0x78]);
        m.chip.asked = IRQ1;
        cpu.step(&mut m);
        assert_eq!(cpu.pc, 0xE001);
        cpu.step(&mut m);
        assert_eq!(
            (cpu.pc, m.ram[0x2100 + usize::from(cpu.s) + 1] & FLAG_I),
            (0xF100, FLAG_I)
        );
        m.ram[0x2100 + usize::from(cpu.s) + 1] = 0;
        cpu.step(&mut m);
        assert_eq!(cpu.pc, 0xF100, "straight back in");
    }

    /// How many of 64 starts of a program, a cycle apart, have the timer's
    /// interrupt come right after its first `len` bytes, as the console's
    /// tests count them.
    fn starts(slow: bool, len: u16, program: &[u8]) -> usize {
        let hits = (972..1036).filter(|&at| {
            let (mut cpu, mut m) = machine(program);
            cpu.p &= !FLAG_I;
            m.chip = started(0, at);
            if slow {
                cpu.set_speed(&mut m, false);
            }
            while cpu.pc != 0xF000 {
                cpu.step(&mut m);
            }
            // Above the flags.
            let at = 0x2103 + usize::from(cpu.s);
            u16::from_le_bytes([m.ram[at - 1], m.ram[at]]) == 0xE000 + len
        });
        hits.count()
    }

    /// DECISION, VIDEO DECISION, BLOCK DECISION, SLOW DECISION, MASK RACE,
    /// ACK RACE and TWO ACCESSES. Each program is NOPs, an instruction and
    /// more NOPs.
    #[test]
    fn interrupts_are_noticed_in_the_cycle_the_console_does() {
        let cases: [(&[u8], usize, usize); 13] = [
            (&[0xEA], 2, 2),
            (&[0x22], 3, 2),
            (&[0xAD, 0, 0x20], 5, 2),
            (&[0x8D, 0, 0x20], 5, 2),
            (&[0xEE, 0, 0x20], 7, 2),
            (&[0x93, 1, 0, 0x20], 8, 2),
            (&[0xAD, 0, 0], 5, 3),
            (&[0x8D, 2, 4], 5, 3),
            (&[0x13, 0], 4, 3),
            (&[0x73, 0, 0x20, 0, 0x21, 1, 0], 23, 2),
            (&[0x73, 0, 0x20, 6, 4, 1, 0], 24, 2),
            (&[0xEE, 6, 4], 8, 3),
            (&[0x93, 1, 6, 4], 9, 2),
        ];
        for (code, after, then) in cases {
            let program = [&[0xEA; 4], code].concat();
            let len = program.len() as u16;
            assert_eq!(starts(false, len, &program), after, "{code:X?}");
            assert_eq!(starts(false, len + 1, &program), then, "{code:X?}, NOP");
        }
        assert_eq!(starts(true, 2, &[]), 8);
        assert_eq!(starts(true, 4, &[0xEA, 0xAD, 0, 0x20]), 20);
        // STZ $1403
        assert_eq!(
            starts(false, 7, &[0xEA, 0xEA, 0xEA, 0xEA, 0x9C, 3, 0x14]),
            1
        );
    }

    /// STATUS RACE: a fast read of the picture chip's status doesn't stop
    /// its interrupt, and a slow one does.
    #[test]
    fn a_slow_status_read_takes_the_interrupt_back() {
        for (fast, pc) in [(true, 0xF100), (false, 0xE004)] {
            // CLI; LDA $0000
            let (mut cpu, mut m) = machine(&[0x58, 0xAD, 0, 0]);
            cpu.set_speed(&mut m, fast);
            m.chip.asked = IRQ1;
            cpu.step(&mut m);
            cpu.step(&mut m);
            assert_eq!(cpu.pc, pc);
        }
    }

    #[test]
    fn set_comes_through_an_interrupt() {
        // SET; ORA #$0F, with the interrupt between them.
        let (mut cpu, mut m) = machine(&[0xF4, 0x09, 0x0F]);
        cpu.p &= !FLAG_I;
        cpu.x = 5;
        m.ram[0x2005] = 0xA0;
        m.chip.asked = IRQ1;
        cpu.step(&mut m);
        assert_eq!((cpu.pc, cpu.p & FLAG_T), (0xF100, 0));
        m.chip.asked = 0;
        cpu.step(&mut m);
        assert_eq!((cpu.pc, cpu.p & FLAG_T), (0xE001, FLAG_T));
        cpu.step(&mut m);
        assert_eq!((m.ram[0x2005], cpu.a), (0xAF, 0));
    }

    #[test]
    fn a_state_comes_back_as_it_was() {
        let (mut cpu, mut m) = machine(&[0xA9, 0x12, 0x53, 0x04, 0xD4]);
        m.chip.write_timer(0, 9);
        m.chip.write_timer(1, 1);
        for _ in 0..3 {
            cpu.step(&mut m);
        }
        let mut w = StateWriter::new();
        cpu.save_state(&mut w);
        m.chip.save_state(&mut w);
        let bytes = w.into_bytes();
        let mut r = StateReader::new(&bytes);
        assert_eq!(Cpu::load_state(&mut r).unwrap(), cpu);
        assert_eq!(OnChip::load_state(&mut r).unwrap(), m.chip);
    }
}
