//! WDC 65C816, as in the Super Nintendo's Ricoh 5A22 and the SA-1.
//!
//! An instruction-level interpreter that makes every bus cycle the chip
//! makes, one call a cycle: a read, a write, or a cycle in which it does
//! something inside itself ([`Bus::idle`]). A system that advances its
//! clock on each gets cycle-level timing without the CPU knowing how long
//! each one is.
//!
//! Both modes, with what emulation mode does differently: the stack kept
//! in page one (except by the instructions the 6502 didn't have, which
//! step outside it until they end), and the direct page wrapping within
//! itself when it starts on a page.
//!
//! Interrupts are looked for before the last cycle of each instruction,
//! and taken before the next.
//!
//! Written from WDC's data sheet and the SNESdev wiki's pages on the
//! processor, and held to the single-step tests
//! (`crates/cpu/tests/wdc65816.rs`).

use tessera_core::{StateError, StateReader, StateWriter};

pub const FLAG_C: u8 = 0x01;
pub const FLAG_Z: u8 = 0x02;
pub const FLAG_I: u8 = 0x04;
pub const FLAG_D: u8 = 0x08;
/// Index registers are eight bits wide. In emulation mode, the break flag.
pub const FLAG_X: u8 = 0x10;
/// The accumulator and memory are eight bits wide.
pub const FLAG_M: u8 = 0x20;
pub const FLAG_V: u8 = 0x40;
pub const FLAG_N: u8 = 0x80;

/// Where the processor goes for each interrupt, in bank 0: native mode's,
/// then emulation mode's.
const VECTOR_COP: [u16; 2] = [0xFFE4, 0xFFF4];
const VECTOR_BRK: [u16; 2] = [0xFFE6, 0xFFFE];
const VECTOR_NMI: [u16; 2] = [0xFFEA, 0xFFFA];
const VECTOR_IRQ: [u16; 2] = [0xFFEE, 0xFFFE];
pub const VECTOR_RESET: u16 = 0xFFFC;

/// What the processor is wired to: 24 bits of address.
pub trait Bus {
    fn read(&mut self, addr: u32) -> u8;
    fn write(&mut self, addr: u32, value: u8);

    /// A cycle with no access: the processor is working inside itself.
    fn idle(&mut self) {}

    /// Whether NMI has fallen since this was last asked. Asked once an
    /// instruction, before its last cycle.
    fn nmi(&mut self) -> bool {
        false
    }

    /// Whether the IRQ line is held low. Asked with [`Bus::nmi`].
    fn irq(&mut self) -> bool {
        false
    }

    /// Where an NMI (or an IRQ) goes, when the wiring says and not the
    /// ROM: the SA-1 keeps its vectors in registers, and spends no cycles
    /// reading them.
    fn vector(&mut self, _nmi: bool) -> Option<u16> {
        None
    }

    /// Whether a halted processor looks at its interrupts before each idle
    /// cycle, and `WAI` ends only on one it will take: the SA-1's, as
    /// bsnes has it. The console's own is woken by the line itself.
    fn halts_polled(&self) -> bool {
        false
    }
}

/// Where an operand is, and so where its second and third bytes are.
#[derive(Debug, Clone, Copy)]
enum Place {
    /// Anywhere: the next byte may be in the next bank.
    Long(u32),
    /// In bank 0, going round within it.
    Zero(u16),
    /// In a direct page that starts on a page, in emulation mode: going
    /// round within the page.
    Page(u16),
}

impl Place {
    fn at(self, i: u16) -> u32 {
        match self {
            Place::Long(a) => (a + i as u32) & 0xFF_FFFF,
            Place::Zero(a) => a.wrapping_add(i) as u32,
            Place::Page(a) => (a & 0xFF00 | a.wrapping_add(i) & 0x00FF) as u32,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Mode {
    Abs,
    AbsX,
    AbsY,
    Long,
    LongX,
    Dp,
    DpX,
    DpY,
    /// `(dp)`
    Ind,
    /// `(dp,X)`
    IndX,
    /// `(dp),Y`
    IndY,
    /// `[dp]`
    IndLong,
    /// `[dp],Y`
    IndLongY,
    /// `sr,S`
    Sr,
    /// `(sr,S),Y`
    SrY,
}

/// What an instruction does with its operand, which decides whether an
/// index costs a cycle only when it crosses a page.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Use {
    Read,
    Write,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Alu {
    Ora,
    And,
    Eor,
    Adc,
    Lda,
    Cmp,
    Sbc,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Rmw {
    Asl,
    Rol,
    Lsr,
    Ror,
    Inc,
    Dec,
    Tsb,
    Trb,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Cpu {
    /// The accumulator: `B` above `A` when it's eight bits wide.
    pub a: u16,
    pub x: u16,
    pub y: u16,
    pub s: u16,
    /// The direct page's start.
    pub d: u16,
    pub pc: u16,
    /// The bank the program is in, and the bank data is in.
    pub pbr: u8,
    pub dbr: u8,
    pub p: u8,
    /// Emulation mode: the 6502's stack and registers.
    pub e: bool,
    /// `STP` has run: nothing but a reset starts it again.
    pub stopped: bool,
    /// `WAI` has run: it waits for an interrupt.
    pub waiting: bool,
    /// What was seen of the interrupt lines before the last cycle of the
    /// instruction that just ran.
    nmi_seen: bool,
    irq_seen: bool,
}

impl Default for Cpu {
    fn default() -> Self {
        Self::new()
    }
}

impl Cpu {
    pub fn new() -> Self {
        Self {
            a: 0,
            x: 0,
            y: 0,
            s: 0x01FF,
            d: 0,
            pc: 0,
            pbr: 0,
            dbr: 0,
            p: FLAG_M | FLAG_X | FLAG_I,
            e: true,
            stopped: false,
            waiting: false,
            nmi_seen: false,
            irq_seen: false,
        }
    }

    /// The reset line: emulation mode, interrupts off, and the program at
    /// the reset vector. Seven cycles, the stack's three writes made as
    /// reads.
    pub fn reset(&mut self, bus: &mut impl Bus) {
        self.e = true;
        self.stopped = false;
        self.waiting = false;
        self.nmi_seen = false;
        self.irq_seen = false;
        self.d = 0;
        self.dbr = 0;
        self.pbr = 0;
        self.set_p(self.p & !FLAG_D | FLAG_I | FLAG_M | FLAG_X);
        bus.idle();
        bus.idle();
        for _ in 0..3 {
            bus.read(self.s as u32);
            self.s = 0x0100 | self.s.wrapping_sub(1) & 0xFF;
        }
        let lo = bus.read(VECTOR_RESET as u32);
        let hi = bus.read(VECTOR_RESET as u32 + 1);
        self.pc = u16::from_le_bytes([lo, hi]);
    }

    fn flag(&self, f: u8) -> bool {
        self.p & f != 0
    }

    fn set_flag(&mut self, f: u8, on: bool) {
        if on {
            self.p |= f;
        } else {
            self.p &= !f;
        }
    }

    /// The flags, with what follows from them: emulation mode keeps both
    /// widths at eight bits, and eight-bit index registers have no top.
    pub fn set_p(&mut self, value: u8) {
        self.p = value;
        if self.e {
            self.p |= FLAG_M | FLAG_X;
        }
        if self.p & FLAG_X != 0 {
            self.x &= 0xFF;
            self.y &= 0xFF;
        }
    }

    /// Whether the accumulator and memory are 16 bits wide, and whether
    /// the index registers are.
    fn wide_a(&self) -> bool {
        self.p & FLAG_M == 0
    }

    fn wide_x(&self) -> bool {
        self.p & FLAG_X == 0
    }

    fn set_zn(&mut self, v: u16, wide: bool) {
        let (zero, negative) = if wide { (v == 0, v & 0x8000 != 0) } else { (v & 0xFF == 0, v & 0x80 != 0) };
        self.set_flag(FLAG_Z, zero);
        self.set_flag(FLAG_N, negative);
    }

    /// Look at the interrupt lines: before an instruction's last cycle.
    fn poll(&mut self, bus: &mut impl Bus) {
        self.nmi_seen |= bus.nmi();
        self.irq_seen = !self.flag(FLAG_I) && bus.irq();
    }

    fn fetch(&mut self, bus: &mut impl Bus) -> u8 {
        let v = bus.read((self.pbr as u32) << 16 | self.pc as u32);
        self.pc = self.pc.wrapping_add(1);
        v
    }

    fn fetch16(&mut self, bus: &mut impl Bus) -> u16 {
        let lo = self.fetch(bus);
        u16::from_le_bytes([lo, self.fetch(bus)])
    }

    /// Push, as the 6502 does: in emulation mode the stack stays in its
    /// page.
    fn push(&mut self, bus: &mut impl Bus, v: u8) {
        bus.write(self.s as u32, v);
        self.s = self.s.wrapping_sub(1);
        self.keep_stack();
    }

    fn pull(&mut self, bus: &mut impl Bus) -> u8 {
        self.s = self.s.wrapping_add(1);
        self.keep_stack();
        bus.read(self.s as u32)
    }

    /// Push, as the instructions the 6502 didn't have do: out of the
    /// stack's page if need be, until the instruction ends
    /// ([`Cpu::keep_stack`]).
    fn push_new(&mut self, bus: &mut impl Bus, v: u8) {
        bus.write(self.s as u32, v);
        self.s = self.s.wrapping_sub(1);
    }

    fn pull_new(&mut self, bus: &mut impl Bus) -> u8 {
        self.s = self.s.wrapping_add(1);
        bus.read(self.s as u32)
    }

    fn keep_stack(&mut self) {
        if self.e {
            self.s = 0x0100 | self.s & 0xFF;
        }
    }

    /// A place in the direct page.
    fn direct(&self, offset: u16) -> Place {
        if self.e && self.d & 0xFF == 0 { Place::Page(self.d | offset & 0xFF) } else { Place::Zero(self.d.wrapping_add(offset)) }
    }

    /// The cycle the direct page costs when it doesn't start on a page.
    fn idle_direct(&mut self, bus: &mut impl Bus) {
        if self.d & 0xFF != 0 {
            bus.idle();
        }
    }

    fn data(&self, addr: u16) -> u32 {
        (self.dbr as u32) << 16 | addr as u32
    }

    /// Work out where an instruction's operand is, making the cycles that
    /// takes.
    fn place(&mut self, bus: &mut impl Bus, mode: Mode, what: Use) -> Place {
        // An index costs a cycle if it carries into the next page, if the
        // index registers are 16 bits wide, or if the operand is written.
        let carry = |cpu: &Self, base: u16, index: u16| what == Use::Write || cpu.wide_x() || base >> 8 != base.wrapping_add(index) >> 8;
        match mode {
            Mode::Abs => {
                let addr = self.fetch16(bus);
                Place::Long(self.data(addr))
            }
            Mode::AbsX | Mode::AbsY => {
                let base = self.fetch16(bus);
                let index = if mode == Mode::AbsX { self.x } else { self.y };
                if carry(self, base, index) {
                    bus.idle();
                }
                Place::Long((self.data(base) + index as u32) & 0xFF_FFFF)
            }
            Mode::Long | Mode::LongX => {
                let lo = self.fetch16(bus) as u32;
                let addr = (self.fetch(bus) as u32) << 16 | lo;
                Place::Long((addr + if mode == Mode::LongX { self.x as u32 } else { 0 }) & 0xFF_FFFF)
            }
            Mode::Dp => {
                let offset = self.fetch(bus) as u16;
                self.idle_direct(bus);
                self.direct(offset)
            }
            Mode::DpX | Mode::DpY => {
                let offset = self.fetch(bus) as u16;
                self.idle_direct(bus);
                bus.idle();
                self.direct(offset.wrapping_add(if mode == Mode::DpX { self.x } else { self.y }))
            }
            Mode::Ind | Mode::IndY => {
                let offset = self.fetch(bus) as u16;
                self.idle_direct(bus);
                let at = self.direct(offset);
                let lo = bus.read(at.at(0));
                let base = u16::from_le_bytes([lo, bus.read(at.at(1))]);
                if mode == Mode::Ind {
                    return Place::Long(self.data(base));
                }
                if carry(self, base, self.y) {
                    bus.idle();
                }
                Place::Long((self.data(base) + self.y as u32) & 0xFF_FFFF)
            }
            Mode::IndX => {
                let offset = self.fetch(bus) as u16;
                self.idle_direct(bus);
                bus.idle();
                let at = self.direct(offset.wrapping_add(self.x));
                let lo = bus.read(at.at(0));
                // In emulation mode the pointer's second byte comes from
                // the same page as its first, wherever the direct page
                // starts: only this mode does it. The console does this
                // (gilyon's test ROM checks it); the single-step tests,
                // which weren't made on one, don't.
                let second = if self.e { at.at(0) & 0xFF00 | at.at(0).wrapping_add(1) & 0xFF } else { at.at(1) };
                Place::Long(self.data(u16::from_le_bytes([lo, bus.read(second)])))
            }
            Mode::IndLong | Mode::IndLongY => {
                let offset = self.fetch(bus) as u16;
                self.idle_direct(bus);
                // Never within the page: the 6502 had no such mode.
                let at = Place::Zero(self.d.wrapping_add(offset));
                let lo = bus.read(at.at(0)) as u32;
                let mid = bus.read(at.at(1)) as u32;
                let addr = (bus.read(at.at(2)) as u32) << 16 | mid << 8 | lo;
                Place::Long((addr + if mode == Mode::IndLongY { self.y as u32 } else { 0 }) & 0xFF_FFFF)
            }
            Mode::Sr => {
                let offset = self.fetch(bus) as u16;
                bus.idle();
                Place::Zero(self.s.wrapping_add(offset))
            }
            Mode::SrY => {
                let offset = self.fetch(bus) as u16;
                bus.idle();
                let at = Place::Zero(self.s.wrapping_add(offset));
                let lo = bus.read(at.at(0));
                let base = u16::from_le_bytes([lo, bus.read(at.at(1))]);
                bus.idle();
                Place::Long((self.data(base) + self.y as u32) & 0xFF_FFFF)
            }
        }
    }

    /// Read an operand, of one byte or two: an instruction's last cycles.
    fn load(&mut self, bus: &mut impl Bus, at: Place, wide: bool) -> u16 {
        if !wide {
            self.poll(bus);
            return bus.read(at.at(0)) as u16;
        }
        let lo = bus.read(at.at(0));
        self.poll(bus);
        u16::from_le_bytes([lo, bus.read(at.at(1))])
    }

    fn store(&mut self, bus: &mut impl Bus, at: Place, v: u16, wide: bool) {
        if !wide {
            self.poll(bus);
            return bus.write(at.at(0), v as u8);
        }
        bus.write(at.at(0), v as u8);
        self.poll(bus);
        bus.write(at.at(1), (v >> 8) as u8);
    }

    /// An operand that follows its instruction.
    fn immediate(&mut self, bus: &mut impl Bus, wide: bool) -> u16 {
        if !wide {
            self.poll(bus);
            return self.fetch(bus) as u16;
        }
        let lo = self.fetch(bus);
        self.poll(bus);
        u16::from_le_bytes([lo, self.fetch(bus)])
    }

    /// An instruction with nothing to fetch: one cycle inside.
    fn implied(&mut self, bus: &mut impl Bus) {
        self.poll(bus);
        // With an interrupt about to be taken, the cycle that would be
        // idle reads the next instruction's place (as bsnes has it).
        if self.nmi_seen || self.irq_seen {
            bus.read((self.pbr as u32) << 16 | self.pc as u32);
        } else {
            bus.idle();
        }
    }

    fn alu(&mut self, op: Alu, v: u16) {
        let wide = self.wide_a();
        let mask: u16 = if wide { 0xFFFF } else { 0x00FF };
        let a = self.a & mask;
        let result = match op {
            Alu::Ora => a | v,
            Alu::And => a & v,
            Alu::Eor => a ^ v,
            Alu::Lda => v,
            Alu::Cmp => {
                self.set_flag(FLAG_C, a >= v);
                let r = a.wrapping_sub(v) & mask;
                self.set_zn(r, wide);
                return;
            }
            Alu::Adc => self.add(a, v, wide, false),
            Alu::Sbc => self.add(a, !v & mask, wide, true),
        };
        // An eight-bit accumulator keeps its other half.
        self.a = self.a & !mask | result & mask;
        if !matches!(op, Alu::Adc | Alu::Sbc) {
            self.set_zn(result, wide);
        }
    }

    /// `a + v + carry`, in binary or in decimal by the flag, setting the
    /// flags. Subtracting is adding the complement, and in decimal each
    /// digit is then put right downward where adding puts it right upward.
    fn add(&mut self, a: u16, v: u16, wide: bool, subtract: bool) -> u16 {
        let bits = if wide { 16 } else { 8 };
        let top = 1u32 << (bits - 1);
        let mut carry = self.flag(FLAG_C) as u32;
        let (a, v) = (a as u32, v as u32);
        let result = if !self.flag(FLAG_D) {
            let r = a + v + carry;
            self.set_flag(FLAG_V, !(a ^ v) & (a ^ r) & top != 0);
            carry = r >> bits;
            r
        } else {
            let mut r = 0;
            for digit in (0..bits).step_by(4) {
                let mut d = (a >> digit & 0xF) + (v >> digit & 0xF) + carry;
                // Overflow is taken before the top digit is put right.
                if digit == bits - 4 {
                    let partial = r | d << digit;
                    self.set_flag(FLAG_V, !(a ^ v) & (a ^ partial) & top != 0);
                }
                if subtract {
                    // No carry out of the digit is a borrow.
                    carry = (d > 0xF) as u32;
                    if carry == 0 {
                        d = d.wrapping_sub(6);
                    }
                } else {
                    if d > 9 {
                        d += 6;
                    }
                    carry = (d > 0xF) as u32;
                }
                r |= (d & 0xF) << digit;
            }
            r
        };
        self.set_flag(FLAG_C, carry != 0);
        let result = result as u16 & if wide { 0xFFFF } else { 0xFF };
        self.set_zn(result, wide);
        result
    }

    fn rmw(&mut self, op: Rmw, v: u16, wide: bool) -> u16 {
        let top: u16 = if wide { 0x8000 } else { 0x80 };
        let mask: u16 = if wide { 0xFFFF } else { 0xFF };
        let carry = self.flag(FLAG_C) as u16;
        let result = match op {
            Rmw::Asl => {
                self.set_flag(FLAG_C, v & top != 0);
                v << 1
            }
            Rmw::Rol => {
                self.set_flag(FLAG_C, v & top != 0);
                v << 1 | carry
            }
            Rmw::Lsr => {
                self.set_flag(FLAG_C, v & 1 != 0);
                v >> 1
            }
            Rmw::Ror => {
                self.set_flag(FLAG_C, v & 1 != 0);
                v >> 1 | (carry * top)
            }
            Rmw::Inc => v.wrapping_add(1),
            Rmw::Dec => v.wrapping_sub(1),
            // Only the zero flag, from what the accumulator shares with it.
            Rmw::Tsb | Rmw::Trb => {
                let a = self.a & mask;
                self.set_flag(FLAG_Z, v & a == 0);
                return if op == Rmw::Tsb { v | a } else { v & !a };
            }
        } & mask;
        self.set_zn(result, wide);
        result
    }

    /// Read, change and write back an operand in memory.
    fn modify(&mut self, bus: &mut impl Bus, mode: Mode, op: Rmw) {
        let at = self.place(bus, mode, Use::Write);
        let wide = self.wide_a();
        let lo = bus.read(at.at(0));
        let v = if wide { u16::from_le_bytes([lo, bus.read(at.at(1))]) } else { lo as u16 };
        // Emulation mode signals a write here, as the 6502 wrote the old
        // value back, but with no address valid: nothing is written.
        bus.idle();
        let result = self.rmw(op, v, wide);
        if wide {
            bus.write(at.at(1), (result >> 8) as u8);
        }
        self.poll(bus);
        bus.write(at.at(0), result as u8);
    }

    fn modify_a(&mut self, bus: &mut impl Bus, op: Rmw) {
        self.implied(bus);
        let wide = self.wide_a();
        let mask: u16 = if wide { 0xFFFF } else { 0xFF };
        let result = self.rmw(op, self.a & mask, wide);
        self.a = self.a & !mask | result;
    }

    fn branch(&mut self, bus: &mut impl Bus, taken: bool) {
        if !taken {
            self.poll(bus);
            self.fetch(bus);
            return;
        }
        let offset = self.fetch(bus) as i8;
        let target = self.pc.wrapping_add(offset as u16);
        // In emulation mode, leaving the page costs a cycle, as on a 6502.
        if self.e && target >> 8 != self.pc >> 8 {
            bus.idle();
        }
        self.poll(bus);
        bus.idle();
        self.pc = target;
    }

    /// Take an interrupt, or `BRK` or `COP`: the return address and flags
    /// pushed, and the program at the vector.
    fn interrupt(&mut self, bus: &mut impl Bus, vector: [u16; 2], flags: u8) {
        self.enter(bus, flags);
        let at = vector[self.e as usize] as u32;
        let lo = bus.read(at);
        self.poll(bus);
        self.pc = u16::from_le_bytes([lo, bus.read(at + 1)]);
    }

    /// What every interrupt pushes and sets, before it goes to its vector.
    fn enter(&mut self, bus: &mut impl Bus, flags: u8) {
        if !self.e {
            self.push(bus, self.pbr);
        }
        self.push(bus, (self.pc >> 8) as u8);
        self.push(bus, self.pc as u8);
        self.push(bus, flags);
        self.set_flag(FLAG_I, true);
        self.set_flag(FLAG_D, false);
        self.pbr = 0;
    }

    /// Whether the next step takes an interrupt and runs no instruction.
    /// Whether an interrupt has been seen and not yet taken, halted or
    /// not.
    pub fn interrupt_seen(&self) -> bool {
        self.nmi_seen || self.irq_seen
    }

    pub fn interrupt_due(&self) -> bool {
        !self.stopped && !self.waiting && (self.nmi_seen || self.irq_seen)
    }

    /// A cycle of `STP` or `WAI`, for [`Bus::halts_polled`].
    fn halted(&mut self, bus: &mut impl Bus) {
        self.poll(bus);
        bus.idle();
        if self.waiting && (self.nmi_seen || self.irq_seen) {
            self.waiting = false;
            bus.idle();
        }
    }

    /// Run one instruction, or take an interrupt in place of it.
    pub fn step(&mut self, bus: &mut impl Bus) {
        if (self.stopped || self.waiting) && bus.halts_polled() {
            return self.halted(bus);
        }
        if self.stopped {
            bus.idle();
            return;
        }
        if self.waiting {
            // Any interrupt ends the wait, whether or not it's taken; one
            // that is taken is the one that ended it, with no instruction
            // between (games count on that: Final Fantasy Mystic Quest
            // waits with the accumulator's width still the handler's).
            self.poll(bus);
            let over = self.nmi_seen || bus.irq();
            bus.idle();
            if !over {
                return;
            }
            self.waiting = false;
            bus.idle();
        }
        if self.nmi_seen || self.irq_seen {
            let nmi = self.nmi_seen;
            let vector = if nmi { VECTOR_NMI } else { VECTOR_IRQ };
            self.nmi_seen = false;
            self.irq_seen = false;
            // Two cycles looking at the instruction it won't run.
            bus.read((self.pbr as u32) << 16 | self.pc as u32);
            bus.idle();
            // In emulation mode the break flag is pushed clear.
            let flags = if self.e { self.p & !FLAG_X } else { self.p };
            match bus.vector(nmi) {
                Some(to) => {
                    self.enter(bus, flags);
                    self.pc = to;
                }
                None => self.interrupt(bus, vector, flags),
            }
            return;
        }
        self.execute(bus);
    }

    fn execute(&mut self, bus: &mut impl Bus) {
        let opcode = self.fetch(bus);
        // The eight that take every addressing mode.
        if opcode & 0x01 != 0 || opcode & 0x1F == 0x12 {
            let mode = match opcode & 0x1F {
                0x01 => Some(Mode::IndX),
                0x03 => Some(Mode::Sr),
                0x05 => Some(Mode::Dp),
                0x07 => Some(Mode::IndLong),
                0x09 => None,
                0x0D => Some(Mode::Abs),
                0x0F => Some(Mode::Long),
                0x11 => Some(Mode::IndY),
                0x12 => Some(Mode::Ind),
                0x13 => Some(Mode::SrY),
                0x15 => Some(Mode::DpX),
                0x17 => Some(Mode::IndLongY),
                0x19 => Some(Mode::AbsY),
                0x1D => Some(Mode::AbsX),
                0x1F => Some(Mode::LongX),
                _ => return self.other(bus, opcode),
            };
            let wide = self.wide_a();
            let op = match opcode >> 5 {
                0 => Alu::Ora,
                1 => Alu::And,
                2 => Alu::Eor,
                3 => Alu::Adc,
                4 => {
                    // STA, and where its immediate would be, BIT's.
                    let Some(mode) = mode else {
                        let v = self.immediate(bus, wide);
                        let a = self.a & if wide { 0xFFFF } else { 0xFF };
                        return self.set_flag(FLAG_Z, a & v == 0);
                    };
                    let at = self.place(bus, mode, Use::Write);
                    return self.store(bus, at, self.a, wide);
                }
                5 => Alu::Lda,
                6 => Alu::Cmp,
                _ => Alu::Sbc,
            };
            let v = match mode {
                Some(mode) => {
                    let at = self.place(bus, mode, Use::Read);
                    self.load(bus, at, wide)
                }
                None => self.immediate(bus, wide),
            };
            return self.alu(op, v);
        }
        self.other(bus, opcode);
    }

    fn other(&mut self, bus: &mut impl Bus, opcode: u8) {
        let wide_a = self.wide_a();
        let wide_x = self.wide_x();
        match opcode {
            0x00 | 0x02 => {
                // The byte after is skipped, and is the instruction's own.
                self.fetch(bus);
                let vector = if opcode == 0 { VECTOR_BRK } else { VECTOR_COP };
                self.interrupt(bus, vector, self.p);
            }
            0x06 => self.modify(bus, Mode::Dp, Rmw::Asl),
            0x0E => self.modify(bus, Mode::Abs, Rmw::Asl),
            0x16 => self.modify(bus, Mode::DpX, Rmw::Asl),
            0x1E => self.modify(bus, Mode::AbsX, Rmw::Asl),
            0x0A => self.modify_a(bus, Rmw::Asl),
            0x26 => self.modify(bus, Mode::Dp, Rmw::Rol),
            0x2E => self.modify(bus, Mode::Abs, Rmw::Rol),
            0x36 => self.modify(bus, Mode::DpX, Rmw::Rol),
            0x3E => self.modify(bus, Mode::AbsX, Rmw::Rol),
            0x2A => self.modify_a(bus, Rmw::Rol),
            0x46 => self.modify(bus, Mode::Dp, Rmw::Lsr),
            0x4E => self.modify(bus, Mode::Abs, Rmw::Lsr),
            0x56 => self.modify(bus, Mode::DpX, Rmw::Lsr),
            0x5E => self.modify(bus, Mode::AbsX, Rmw::Lsr),
            0x4A => self.modify_a(bus, Rmw::Lsr),
            0x66 => self.modify(bus, Mode::Dp, Rmw::Ror),
            0x6E => self.modify(bus, Mode::Abs, Rmw::Ror),
            0x76 => self.modify(bus, Mode::DpX, Rmw::Ror),
            0x7E => self.modify(bus, Mode::AbsX, Rmw::Ror),
            0x6A => self.modify_a(bus, Rmw::Ror),
            0xE6 => self.modify(bus, Mode::Dp, Rmw::Inc),
            0xEE => self.modify(bus, Mode::Abs, Rmw::Inc),
            0xF6 => self.modify(bus, Mode::DpX, Rmw::Inc),
            0xFE => self.modify(bus, Mode::AbsX, Rmw::Inc),
            0x1A => self.modify_a(bus, Rmw::Inc),
            0xC6 => self.modify(bus, Mode::Dp, Rmw::Dec),
            0xCE => self.modify(bus, Mode::Abs, Rmw::Dec),
            0xD6 => self.modify(bus, Mode::DpX, Rmw::Dec),
            0xDE => self.modify(bus, Mode::AbsX, Rmw::Dec),
            0x3A => self.modify_a(bus, Rmw::Dec),
            0x04 => self.modify(bus, Mode::Dp, Rmw::Tsb),
            0x0C => self.modify(bus, Mode::Abs, Rmw::Tsb),
            0x14 => self.modify(bus, Mode::Dp, Rmw::Trb),
            0x1C => self.modify(bus, Mode::Abs, Rmw::Trb),

            // BIT
            0x24 | 0x2C | 0x34 | 0x3C => {
                let mode = [Mode::Dp, Mode::Abs, Mode::DpX, Mode::AbsX][(opcode >> 3 & 1 | opcode >> 3 & 2) as usize];
                let at = self.place(bus, mode, Use::Read);
                let v = self.load(bus, at, wide_a);
                let (a, top) = if wide_a { (self.a, 0x8000) } else { (self.a & 0xFF, 0x80) };
                self.set_flag(FLAG_Z, a & v == 0);
                self.set_flag(FLAG_N, v & top != 0);
                self.set_flag(FLAG_V, v & top >> 1 != 0);
            }
            // STZ
            0x64 | 0x74 | 0x9C | 0x9E => {
                let mode = match opcode {
                    0x64 => Mode::Dp,
                    0x74 => Mode::DpX,
                    0x9C => Mode::Abs,
                    _ => Mode::AbsX,
                };
                let at = self.place(bus, mode, Use::Write);
                self.store(bus, at, 0, wide_a);
            }
            // STX, STY
            0x86 | 0x8E | 0x96 | 0x84 | 0x8C | 0x94 => {
                let mode = match opcode {
                    0x86 | 0x84 => Mode::Dp,
                    0x8E | 0x8C => Mode::Abs,
                    0x96 => Mode::DpY,
                    _ => Mode::DpX,
                };
                let v = if opcode & 0x02 != 0 { self.x } else { self.y };
                let at = self.place(bus, mode, Use::Write);
                self.store(bus, at, v, wide_x);
            }
            // LDX, LDY, CPX, CPY
            0xA2 | 0xA6 | 0xAE | 0xB6 | 0xBE | 0xA0 | 0xA4 | 0xAC | 0xB4 | 0xBC | 0xE0 | 0xE4 | 0xEC | 0xC0 | 0xC4 | 0xCC => {
                let mode = match opcode {
                    0xA2 | 0xA0 | 0xE0 | 0xC0 => None,
                    0xA6 | 0xA4 | 0xE4 | 0xC4 => Some(Mode::Dp),
                    0xAE | 0xAC | 0xEC | 0xCC => Some(Mode::Abs),
                    0xB6 => Some(Mode::DpY),
                    0xBE => Some(Mode::AbsY),
                    0xB4 => Some(Mode::DpX),
                    _ => Some(Mode::AbsX),
                };
                let v = match mode {
                    Some(mode) => {
                        let at = self.place(bus, mode, Use::Read);
                        self.load(bus, at, wide_x)
                    }
                    None => self.immediate(bus, wide_x),
                };
                match opcode {
                    0xA2 | 0xA6 | 0xAE | 0xB6 | 0xBE => {
                        self.x = v;
                        self.set_zn(v, wide_x);
                    }
                    0xA0 | 0xA4 | 0xAC | 0xB4 | 0xBC => {
                        self.y = v;
                        self.set_zn(v, wide_x);
                    }
                    _ => {
                        let reg = if opcode & 0x20 != 0 { self.x } else { self.y };
                        self.set_flag(FLAG_C, reg >= v);
                        self.set_zn(reg.wrapping_sub(v), wide_x);
                    }
                }
            }

            0x10 => self.branch(bus, !self.flag(FLAG_N)),
            0x30 => self.branch(bus, self.flag(FLAG_N)),
            0x50 => self.branch(bus, !self.flag(FLAG_V)),
            0x70 => self.branch(bus, self.flag(FLAG_V)),
            0x90 => self.branch(bus, !self.flag(FLAG_C)),
            0xB0 => self.branch(bus, self.flag(FLAG_C)),
            0xD0 => self.branch(bus, !self.flag(FLAG_Z)),
            0xF0 => self.branch(bus, self.flag(FLAG_Z)),
            0x80 => self.branch(bus, true),
            // BRL
            0x82 => {
                let offset = self.fetch16(bus);
                self.poll(bus);
                bus.idle();
                self.pc = self.pc.wrapping_add(offset);
            }

            // JMP abs
            0x4C => {
                let lo = self.fetch(bus);
                self.poll(bus);
                self.pc = u16::from_le_bytes([lo, self.fetch(bus)]);
            }
            // JML long
            0x5C => {
                let addr = self.fetch16(bus);
                self.poll(bus);
                self.pbr = self.fetch(bus);
                self.pc = addr;
            }
            // JMP (abs), JML [abs]: the pointer is in bank 0.
            0x6C | 0xDC => {
                let at = Place::Zero(self.fetch16(bus));
                let lo = bus.read(at.at(0));
                if opcode == 0x6C {
                    self.poll(bus);
                }
                let addr = u16::from_le_bytes([lo, bus.read(at.at(1))]);
                if opcode == 0xDC {
                    self.poll(bus);
                    self.pbr = bus.read(at.at(2));
                }
                self.pc = addr;
            }
            // JMP (abs,X), JSR (abs,X): the pointer is in the program's bank.
            0x7C | 0xFC => {
                let lo = self.fetch(bus);
                if opcode == 0xFC {
                    self.push_new(bus, (self.pc >> 8) as u8);
                    self.push_new(bus, self.pc as u8);
                }
                let base = u16::from_le_bytes([lo, self.fetch(bus)]);
                bus.idle();
                let at = base.wrapping_add(self.x);
                let bank = (self.pbr as u32) << 16;
                let lo = bus.read(bank | at as u32);
                self.poll(bus);
                self.pc = u16::from_le_bytes([lo, bus.read(bank | at.wrapping_add(1) as u32)]);
                self.keep_stack();
            }
            // JSR abs
            0x20 => {
                let addr = self.fetch16(bus);
                bus.idle();
                let back = self.pc.wrapping_sub(1);
                self.push(bus, (back >> 8) as u8);
                self.poll(bus);
                self.push(bus, back as u8);
                self.pc = addr;
            }
            // JSL long
            0x22 => {
                let addr = self.fetch16(bus);
                self.push_new(bus, self.pbr);
                bus.idle();
                let bank = self.fetch(bus);
                let back = self.pc.wrapping_sub(1);
                self.push_new(bus, (back >> 8) as u8);
                self.poll(bus);
                self.push_new(bus, back as u8);
                self.pbr = bank;
                self.pc = addr;
                self.keep_stack();
            }
            // RTI
            0x40 => {
                bus.idle();
                bus.idle();
                let p = self.pull(bus);
                self.set_p(p);
                let lo = self.pull(bus);
                if self.e {
                    self.poll(bus);
                }
                self.pc = u16::from_le_bytes([lo, self.pull(bus)]);
                if !self.e {
                    self.poll(bus);
                    self.pbr = self.pull(bus);
                }
            }
            // RTS
            0x60 => {
                bus.idle();
                bus.idle();
                let lo = self.pull(bus);
                let addr = u16::from_le_bytes([lo, self.pull(bus)]);
                self.poll(bus);
                bus.idle();
                self.pc = addr.wrapping_add(1);
            }
            // RTL
            0x6B => {
                bus.idle();
                bus.idle();
                let lo = self.pull_new(bus);
                let addr = u16::from_le_bytes([lo, self.pull_new(bus)]);
                self.poll(bus);
                self.pbr = self.pull_new(bus);
                self.pc = addr.wrapping_add(1);
                self.keep_stack();
            }

            0x18 | 0x38 | 0x58 | 0x78 | 0xB8 | 0xD8 | 0xF8 => {
                self.implied(bus);
                let (flag, on) = match opcode {
                    0x18 => (FLAG_C, false),
                    0x38 => (FLAG_C, true),
                    0x58 => (FLAG_I, false),
                    0x78 => (FLAG_I, true),
                    0xB8 => (FLAG_V, false),
                    0xD8 => (FLAG_D, false),
                    _ => (FLAG_D, true),
                };
                self.set_flag(flag, on);
            }
            // REP, SEP
            0xC2 | 0xE2 => {
                let bits = self.fetch(bus);
                self.poll(bus);
                bus.idle();
                self.set_p(if opcode == 0xC2 { self.p & !bits } else { self.p | bits });
            }
            // XCE: carry and the mode change places.
            0xFB => {
                self.implied(bus);
                let carry = self.flag(FLAG_C);
                self.set_flag(FLAG_C, self.e);
                self.e = carry;
                self.set_p(self.p);
                self.keep_stack();
            }

            // PHP, PHA, PHX, PHY, PHB, PHK
            0x08 | 0x8B | 0x4B => {
                bus.idle();
                let v = match opcode {
                    0x08 => self.p,
                    0x8B => self.dbr,
                    _ => self.pbr,
                };
                self.poll(bus);
                self.push(bus, v);
            }
            0x48 | 0xDA | 0x5A => {
                bus.idle();
                let (v, wide) = match opcode {
                    0x48 => (self.a, wide_a),
                    0xDA => (self.x, wide_x),
                    _ => (self.y, wide_x),
                };
                if wide {
                    self.push(bus, (v >> 8) as u8);
                }
                self.poll(bus);
                self.push(bus, v as u8);
            }
            // PLP
            0x28 => {
                bus.idle();
                bus.idle();
                self.poll(bus);
                let p = self.pull(bus);
                self.set_p(p);
            }
            // PLB: one of the new ones.
            0xAB => {
                bus.idle();
                bus.idle();
                self.poll(bus);
                self.dbr = self.pull_new(bus);
                self.set_zn(self.dbr as u16, false);
                self.keep_stack();
            }
            // PLA, PLX, PLY
            0x68 | 0xFA | 0x7A => {
                bus.idle();
                bus.idle();
                let wide = if opcode == 0x68 { wide_a } else { wide_x };
                let v = if wide {
                    let lo = self.pull(bus);
                    self.poll(bus);
                    u16::from_le_bytes([lo, self.pull(bus)])
                } else {
                    self.poll(bus);
                    self.pull(bus) as u16
                };
                self.set_zn(v, wide);
                match opcode {
                    0x68 if wide => self.a = v,
                    0x68 => self.a = self.a & 0xFF00 | v,
                    0xFA => self.x = v,
                    _ => self.y = v,
                }
            }
            // PHD
            0x0B => {
                bus.idle();
                self.push_new(bus, (self.d >> 8) as u8);
                self.poll(bus);
                self.push_new(bus, self.d as u8);
                self.keep_stack();
            }
            // PLD
            0x2B => {
                bus.idle();
                bus.idle();
                let lo = self.pull_new(bus);
                self.poll(bus);
                self.d = u16::from_le_bytes([lo, self.pull_new(bus)]);
                self.set_zn(self.d, true);
                self.keep_stack();
            }
            // PEA, PER
            0xF4 | 0x62 => {
                let mut v = self.fetch16(bus);
                if opcode == 0x62 {
                    bus.idle();
                    v = self.pc.wrapping_add(v);
                }
                self.push_new(bus, (v >> 8) as u8);
                self.poll(bus);
                self.push_new(bus, v as u8);
                self.keep_stack();
            }
            // PEI
            0xD4 => {
                let offset = self.fetch(bus) as u16;
                self.idle_direct(bus);
                let at = Place::Zero(self.d.wrapping_add(offset));
                let lo = bus.read(at.at(0));
                let hi = bus.read(at.at(1));
                self.push_new(bus, hi);
                self.poll(bus);
                self.push_new(bus, lo);
                self.keep_stack();
            }

            // Transfers between registers.
            0xAA | 0xA8 | 0xBA | 0x9B | 0xBB => {
                self.implied(bus);
                let v = match opcode {
                    0xAA | 0xA8 => self.a,
                    0xBA => self.s,
                    0x9B => self.x,
                    _ => self.y,
                } & if wide_x { 0xFFFF } else { 0xFF };
                if matches!(opcode, 0xAA | 0xBA | 0xBB) {
                    self.x = v;
                } else {
                    self.y = v;
                }
                self.set_zn(v, wide_x);
            }
            // TXA, TYA
            0x8A | 0x98 => {
                self.implied(bus);
                let v = if opcode == 0x8A { self.x } else { self.y };
                self.a = if wide_a { v } else { self.a & 0xFF00 | v & 0xFF };
                self.set_zn(v, wide_a);
            }
            // TXS: no flags.
            0x9A => {
                self.implied(bus);
                self.s = self.x;
                self.keep_stack();
            }
            // TCS: no flags.
            0x1B => {
                self.implied(bus);
                self.s = self.a;
                self.keep_stack();
            }
            // TCD, TDC, TSC: always 16 bits.
            0x5B | 0x7B | 0x3B => {
                self.implied(bus);
                let v = match opcode {
                    0x5B => self.a,
                    0x7B => self.d,
                    _ => self.s,
                };
                if opcode == 0x5B {
                    self.d = v;
                } else {
                    self.a = v;
                }
                self.set_zn(v, true);
            }
            // XBA: the accumulator's halves change places. Both cycles
            // are idle ones, also with an interrupt about to be taken.
            0xEB => {
                bus.idle();
                self.poll(bus);
                bus.idle();
                self.a = self.a.swap_bytes();
                self.set_zn(self.a, false);
            }
            // INX, INY, DEX, DEY
            0xE8 | 0xC8 | 0xCA | 0x88 => {
                self.implied(bus);
                let reg = if matches!(opcode, 0xE8 | 0xCA) { self.x } else { self.y };
                let v = if matches!(opcode, 0xE8 | 0xC8) { reg.wrapping_add(1) } else { reg.wrapping_sub(1) } & if wide_x { 0xFFFF } else { 0xFF };
                if matches!(opcode, 0xE8 | 0xCA) {
                    self.x = v;
                } else {
                    self.y = v;
                }
                self.set_zn(v, wide_x);
            }
            0xEA => self.implied(bus),
            // WDM: two bytes that do nothing. The second isn't fetched:
            // the cycle has no address valid.
            0x42 => {
                self.implied(bus);
                self.pc = self.pc.wrapping_add(1);
            }
            // STP, WAI
            0xDB | 0xCB if bus.halts_polled() => {
                if opcode == 0xDB {
                    self.stopped = true;
                } else {
                    self.waiting = true;
                }
                self.halted(bus);
            }
            0xDB | 0xCB => {
                bus.idle();
                self.poll(bus);
                bus.idle();
                if opcode == 0xDB {
                    self.stopped = true;
                } else {
                    self.waiting = true;
                }
            }
            // MVP, MVN: a byte a turn, and the instruction again until A
            // has counted through zero.
            0x44 | 0x54 => {
                let to = self.fetch(bus);
                let from = self.fetch(bus);
                self.dbr = to;
                let v = bus.read((from as u32) << 16 | self.x as u32);
                bus.write((to as u32) << 16 | self.y as u32, v);
                bus.idle();
                let step = if opcode == 0x54 { 1 } else { 0xFFFF };
                let mask = if wide_x { 0xFFFF } else { 0xFF };
                self.x = self.x.wrapping_add(step) & mask;
                self.y = self.y.wrapping_add(step) & mask;
                self.poll(bus);
                bus.idle();
                self.a = self.a.wrapping_sub(1);
                if self.a != 0xFFFF {
                    self.pc = self.pc.wrapping_sub(3);
                }
            }
            _ => unreachable!("every opcode of the 65C816 is an instruction"),
        }
    }

    pub fn save_state(&self, w: &mut StateWriter) {
        for v in [self.a, self.x, self.y, self.s, self.d, self.pc] {
            w.u16(v);
        }
        for v in [self.pbr, self.dbr, self.p] {
            w.u8(v);
        }
        for v in [self.e, self.stopped, self.waiting, self.nmi_seen, self.irq_seen] {
            w.bool(v);
        }
    }

    pub fn load_state(r: &mut StateReader) -> Result<Self, StateError> {
        Ok(Self {
            a: r.u16()?,
            x: r.u16()?,
            y: r.u16()?,
            s: r.u16()?,
            d: r.u16()?,
            pc: r.u16()?,
            pbr: r.u8()?,
            dbr: r.u8()?,
            p: r.u8()?,
            e: r.bool()?,
            stopped: r.bool()?,
            waiting: r.bool()?,
            nmi_seen: r.bool()?,
            irq_seen: r.bool()?,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 64 KiB mirrored through every bank, with the interrupt lines.
    struct Ram {
        bytes: Vec<u8>,
        cycles: u32,
        idles: u32,
        nmi: bool,
        irq: bool,
    }

    impl Bus for Ram {
        fn read(&mut self, addr: u32) -> u8 {
            self.cycles += 1;
            self.bytes[addr as usize & 0xFFFF]
        }

        fn write(&mut self, addr: u32, value: u8) {
            self.cycles += 1;
            self.bytes[addr as usize & 0xFFFF] = value;
        }

        fn idle(&mut self) {
            self.cycles += 1;
            self.idles += 1;
        }

        fn nmi(&mut self) -> bool {
            std::mem::take(&mut self.nmi)
        }

        fn irq(&mut self) -> bool {
            self.irq
        }
    }

    /// A machine reset onto `program` at 0x8000, with an NMI handler at
    /// 0x9000 and an IRQ handler at 0xA000 in both modes.
    fn machine(program: &[u8]) -> (Cpu, Ram) {
        let mut ram = Ram { bytes: vec![0xEA; 0x1_0000], cycles: 0, idles: 0, nmi: false, irq: false };
        ram.bytes[0x8000..0x8000 + program.len()].copy_from_slice(program);
        for (vector, to) in [(VECTOR_RESET, 0x8000u16), (VECTOR_NMI[0], 0x9000), (VECTOR_NMI[1], 0x9000), (VECTOR_IRQ[0], 0xA000), (VECTOR_IRQ[1], 0xA000)] {
            ram.bytes[vector as usize..vector as usize + 2].copy_from_slice(&to.to_le_bytes());
        }
        let mut cpu = Cpu::new();
        cpu.reset(&mut ram);
        (cpu, ram)
    }

    #[test]
    fn reset_takes_seven_cycles_and_starts_in_emulation_mode() {
        let (cpu, ram) = machine(&[]);
        assert_eq!((cpu.pc, cpu.e, ram.cycles, cpu.s), (0x8000, true, 7, 0x01FC));
        assert_eq!(cpu.p & (FLAG_I | FLAG_M | FLAG_X | FLAG_D), FLAG_I | FLAG_M | FLAG_X);
    }

    #[test]
    fn an_nmi_is_taken_after_the_instruction_that_saw_it() {
        // CLC, XCE: native mode.
        let (mut cpu, mut ram) = machine(&[0x18, 0xFB, 0xEA, 0xEA]);
        cpu.step(&mut ram);
        cpu.step(&mut ram);
        assert!(!cpu.e);
        ram.nmi = true;
        cpu.step(&mut ram);
        assert_eq!(cpu.pc, 0x8003, "the instruction under way finishes");
        let (before, s) = (ram.cycles, cpu.s);
        cpu.step(&mut ram);
        // Native mode pushes the bank too: four bytes, eight cycles.
        assert_eq!((cpu.pc, cpu.pbr, ram.cycles - before, s - cpu.s), (0x9000, 0, 8, 4));
        assert!(cpu.flag(FLAG_I));
    }

    #[test]
    fn an_irq_waits_for_the_flag() {
        // The flag is set after reset: CLI, then two NOPs.
        let (mut cpu, mut ram) = machine(&[0xEA, 0x58, 0xEA, 0xEA]);
        ram.irq = true;
        cpu.step(&mut ram);
        cpu.step(&mut ram);
        assert_eq!(cpu.pc, 0x8002, "not while the flag is set, nor by the CLI that clears it");
        // CLI looked before it cleared the flag: one more instruction runs.
        cpu.step(&mut ram);
        assert_eq!(cpu.pc, 0x8003);
        let before = ram.cycles;
        cpu.step(&mut ram);
        // Emulation mode: three bytes, seven cycles, the break flag clear.
        assert_eq!((cpu.pc, ram.cycles - before), (0xA000, 7));
        assert_eq!(ram.bytes[0x0100 | (cpu.s as usize + 1) & 0xFF] & FLAG_X, 0);
    }

    #[test]
    fn a_wait_ends_with_an_interrupt_even_one_not_taken() {
        // WAI, NOP, with interrupts off.
        let (mut cpu, mut ram) = machine(&[0xCB, 0xEA]);
        cpu.step(&mut ram);
        cpu.step(&mut ram);
        cpu.step(&mut ram);
        assert!(cpu.waiting && cpu.pc == 0x8001);
        ram.irq = true;
        cpu.step(&mut ram);
        assert!(!cpu.waiting);
        assert_eq!(cpu.pc, 0x8002, "the flag is set: it goes on, and doesn't take it");
    }

    #[test]
    fn an_interrupt_coming_makes_a_read_of_one_idle_cycle_but_not_of_xba() {
        // CLI, then NOP or XBA with the interrupt line low.
        let idles = |opcode: u8| {
            let (mut cpu, mut ram) = machine(&[0x58, opcode]);
            cpu.step(&mut ram);
            ram.irq = true;
            let before = ram.idles;
            cpu.step(&mut ram);
            cpu.step(&mut ram);
            assert_eq!(cpu.pc, 0xA000, "and the interrupt is taken after it");
            ram.idles - before
        };
        // The interrupt's own sequence has one idle cycle.
        assert_eq!(idles(0xEA), 1, "the NOP's idle cycle reads the next place");
        assert_eq!(idles(0xEB), 3, "both of XBA's stay idle, as bsnes has them");
    }

    #[test]
    fn the_interrupt_that_ends_a_wait_is_taken_before_anything_else() {
        // CLI, WAI, NOP: the handler is at 0xA000.
        let (mut cpu, mut ram) = machine(&[0x58, 0xCB, 0xEA]);
        for _ in 0..4 {
            cpu.step(&mut ram);
        }
        assert!(cpu.waiting && cpu.pc == 0x8002);
        ram.irq = true;
        cpu.step(&mut ram);
        assert!(!cpu.waiting);
        assert_eq!(cpu.pc, 0xA000, "not the NOP first");
    }

    #[test]
    fn a_state_comes_back_as_it_was() {
        let (mut cpu, mut ram) = machine(&[0x18, 0xFB, 0xC2, 0x30, 0xA9, 0x34, 0x12]);
        for _ in 0..4 {
            cpu.step(&mut ram);
        }
        assert_eq!(cpu.a, 0x1234);
        let mut w = StateWriter::new();
        cpu.save_state(&mut w);
        let bytes = w.into_bytes();
        assert_eq!(Cpu::load_state(&mut StateReader::new(&bytes)).unwrap(), cpu);
    }
}
