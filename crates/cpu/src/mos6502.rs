//! MOS 6502, as in the NES's Ricoh 2A03 (no decimal mode).
//!
//! An instruction-level interpreter that makes every bus access the real
//! chip makes, dummy reads and writes included, one access per cycle. A
//! system that advances its other chips on each access (the NES's PPU, three
//! dots per CPU cycle) gets cycle-level timing without the CPU knowing.
//!
//! All 151 official opcodes, and the unofficial ones games and nestest use
//! (`LAX`, `SAX`, `DCP`, `ISB`, `SLO`, `RLA`, `SRE`, `RRA`, the extra `NOP`s
//! and `SBC`, `ANC`, `ALR`, `ARR`, `AXS`), plus the unstable ones in their
//! usual form. The twelve `KIL` opcodes lock the CPU up, as on hardware.
//!
//! Interrupts are polled between instructions, from what the lines were in
//! the cycle before the last (branches look earlier).
//!
//! Written from the documentation on the NESdev wiki (6502 instruction
//! timing, unofficial opcodes), not ported from another emulator.

use tessera_core::{Bus, StateError, StateReader, StateWriter};

pub const FLAG_C: u8 = 0x01;
pub const FLAG_Z: u8 = 0x02;
pub const FLAG_I: u8 = 0x04;
pub const FLAG_D: u8 = 0x08;
pub const FLAG_B: u8 = 0x10;
pub const FLAG_U: u8 = 0x20;
pub const FLAG_V: u8 = 0x40;
pub const FLAG_N: u8 = 0x80;

pub const NMI_VECTOR: u16 = 0xFFFA;
pub const RESET_VECTOR: u16 = 0xFFFC;
pub const IRQ_VECTOR: u16 = 0xFFFE;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StepError {
    /// A `KIL` opcode: the CPU stops until reset.
    Jammed { opcode: u8, pc: u16 },
}

/// What a bus knows of the interrupt lines. The 6502 samples them in every
/// cycle, and decides at the end of an instruction from what it saw in the
/// cycle before the last.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Interrupts {
    /// The NMI line fell and the NMI hasn't been taken.
    pub nmi: bool,
    /// `nmi`, as it was a cycle ago.
    pub nmi_before: bool,
    /// The IRQ line was held low a cycle ago.
    pub irq_before: bool,
}

/// A bus with the 6502's interrupt lines. One without any keeps the
/// defaults.
pub trait Lines: Bus {
    fn interrupts(&self) -> Interrupts {
        Interrupts::default()
    }

    /// The CPU was held off before its last read, by DMA.
    fn halted(&self) -> bool {
        false
    }

    /// The NMI is being taken.
    fn take_nmi(&mut self) {}
}

/// How the instruction that just ran looked at the interrupt lines.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
enum Poll {
    /// In its cycle before the last.
    #[default]
    Usual,
    /// Not at all: BRK, and an interrupt's own sequence.
    Never,
    /// Earlier, with these answers for NMI and IRQ: a taken branch, which
    /// doesn't look again unless it leaves its page.
    Early(bool, bool),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Cpu {
    pub a: u8,
    pub x: u8,
    pub y: u8,
    pub s: u8,
    pub p: u8,
    pub pc: u16,
    /// Bus accesses (cycles) since power-on.
    pub cycles: u64,
    /// An NMI is taken before the next instruction.
    pub nmi: bool,
    /// An IRQ is taken before the next instruction.
    pub irq: bool,
    /// The I flag in the last cycle, and in the one before.
    i_last: bool,
    i_before: bool,
    poll: Poll,
    pub jammed: Option<StepError>,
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
    Indx,
    Indy,
}

/// How an instruction uses its operand: indexed reads skip the extra cycle
/// when no page is crossed; writes and read-modify-writes always take it.
#[derive(Clone, Copy, PartialEq)]
enum Access {
    Read,
    Write,
}

impl Cpu {
    /// The registers at power-on, before the reset sequence (whose three
    /// skipped pushes leave S at 0xFD).
    pub fn new() -> Self {
        Self {
            a: 0,
            x: 0,
            y: 0,
            s: 0,
            p: FLAG_I | FLAG_U,
            pc: 0,
            cycles: 0,
            nmi: false,
            irq: false,
            i_last: true,
            i_before: true,
            poll: Poll::Usual,
            jammed: None,
        }
    }

    /// The reset sequence: three stack reads that don't write, then the
    /// vector. Seven cycles. Registers other than S, I and PC keep their
    /// values.
    pub fn reset(&mut self, bus: &mut impl Lines) {
        let pc = self.pc;
        self.read(bus, pc);
        self.read(bus, pc);
        for _ in 0..3 {
            let s = self.s;
            self.read(bus, 0x100 | s as u16);
            self.s = s.wrapping_sub(1);
        }
        self.p |= FLAG_I;
        self.pc = self.read_word(bus, RESET_VECTOR);
        self.jammed = None;
    }

    #[inline]
    fn read(&mut self, bus: &mut impl Lines, addr: u16) -> u8 {
        self.cycles += 1;
        self.note_i();
        bus.read8(addr as u64)
    }

    #[inline]
    fn note_i(&mut self) {
        self.i_before = self.i_last;
        self.i_last = self.flag(FLAG_I);
    }

    #[inline]
    fn write(&mut self, bus: &mut impl Lines, addr: u16, v: u8) {
        self.cycles += 1;
        self.note_i();
        bus.write8(addr as u64, v);
    }

    fn read_word(&mut self, bus: &mut impl Lines, addr: u16) -> u16 {
        let lo = self.read(bus, addr);
        let hi = self.read(bus, addr.wrapping_add(1));
        u16::from_le_bytes([lo, hi])
    }

    #[inline]
    fn fetch(&mut self, bus: &mut impl Lines) -> u8 {
        let pc = self.pc;
        self.pc = pc.wrapping_add(1);
        self.read(bus, pc)
    }

    fn push(&mut self, bus: &mut impl Lines, v: u8) {
        let s = self.s;
        self.write(bus, 0x100 | s as u16, v);
        self.s = s.wrapping_sub(1);
    }

    fn pull(&mut self, bus: &mut impl Lines) -> u8 {
        self.s = self.s.wrapping_add(1);
        let s = self.s;
        self.read(bus, 0x100 | s as u16)
    }

    /// The read of the stack before a pull, which doesn't move S.
    fn peek_stack(&mut self, bus: &mut impl Lines) {
        let s = self.s;
        self.read(bus, 0x100 | s as u16);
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

    fn set_zn(&mut self, v: u8) {
        self.p = (self.p & !(FLAG_Z | FLAG_N)) | if v == 0 { FLAG_Z } else { 0 } | (v & FLAG_N);
    }

    /// The operand's address, with the dummy reads the mode makes.
    fn address(&mut self, bus: &mut impl Lines, mode: Mode, access: Access) -> u16 {
        match mode {
            Mode::Imm => {
                let pc = self.pc;
                self.pc = pc.wrapping_add(1);
                pc
            }
            Mode::Zp => self.fetch(bus) as u16,
            Mode::Zpx | Mode::Zpy => {
                let base = self.fetch(bus);
                self.read(bus, base as u16);
                let index = if matches!(mode, Mode::Zpx) {
                    self.x
                } else {
                    self.y
                };
                base.wrapping_add(index) as u16
            }
            Mode::Abs => {
                let lo = self.fetch(bus);
                let hi = self.fetch(bus);
                u16::from_le_bytes([lo, hi])
            }
            Mode::Absx | Mode::Absy => {
                let lo = self.fetch(bus);
                let hi = self.fetch(bus);
                let index = if matches!(mode, Mode::Absx) {
                    self.x
                } else {
                    self.y
                };
                self.indexed(bus, u16::from_le_bytes([lo, hi]), index, access)
            }
            Mode::Indx => {
                let zp = self.fetch(bus);
                self.read(bus, zp as u16);
                let ptr = zp.wrapping_add(self.x);
                let lo = self.read(bus, ptr as u16);
                let hi = self.read(bus, ptr.wrapping_add(1) as u16);
                u16::from_le_bytes([lo, hi])
            }
            Mode::Indy => {
                let zp = self.fetch(bus);
                let lo = self.read(bus, zp as u16);
                let hi = self.read(bus, zp.wrapping_add(1) as u16);
                let y = self.y;
                self.indexed(bus, u16::from_le_bytes([lo, hi]), y, access)
            }
        }
    }

    /// Add an index: the chip first reads from the address with only the
    /// low byte carried, and reads again if the high byte had to change.
    fn indexed(&mut self, bus: &mut impl Lines, base: u16, index: u8, access: Access) -> u16 {
        let addr = base.wrapping_add(index as u16);
        let crossed = (base ^ addr) & 0xFF00 != 0;
        if crossed || access == Access::Write {
            self.read(bus, (base & 0xFF00) | (addr & 0x00FF));
        }
        addr
    }

    fn load(&mut self, bus: &mut impl Lines, mode: Mode) -> u8 {
        let addr = self.address(bus, mode, Access::Read);
        self.read(bus, addr)
    }

    fn store(&mut self, bus: &mut impl Lines, mode: Mode, v: u8) {
        let addr = self.address(bus, mode, Access::Write);
        self.write(bus, addr, v);
    }

    /// Read-modify-write: read, write the old value back, write the new.
    fn modify(
        &mut self,
        bus: &mut impl Lines,
        mode: Mode,
        op: impl FnOnce(&mut Self, u8) -> u8,
    ) -> u8 {
        let addr = self.address(bus, mode, Access::Write);
        let old = self.read(bus, addr);
        self.write(bus, addr, old);
        let new = op(self, old);
        self.write(bus, addr, new);
        new
    }

    /// The dummy read of the next byte that one-byte instructions make.
    fn implied(&mut self, bus: &mut impl Lines) {
        let pc = self.pc;
        self.read(bus, pc);
    }

    fn branch(&mut self, bus: &mut impl Lines, taken: bool) {
        let offset = self.fetch(bus) as i8;
        if !taken {
            return;
        }
        let seen = bus.interrupts();
        let (nmi, irq) = (seen.nmi_before, seen.irq_before && !self.i_before);
        self.implied(bus);
        let target = self.pc.wrapping_add(offset as u16);
        if (target ^ self.pc) & 0xFF00 != 0 {
            self.read(bus, (self.pc & 0xFF00) | (target & 0x00FF));
            let seen = bus.interrupts();
            self.poll = Poll::Early(
                nmi || seen.nmi_before,
                irq || seen.irq_before && !self.i_before,
            );
        } else {
            self.poll = Poll::Early(nmi, irq);
        }
        self.pc = target;
    }

    /// Push PC and the flags, and jump through a vector. Which one is only
    /// settled after PC is pushed: an NMI that came by then takes over a BRK
    /// or an IRQ.
    fn interrupt(&mut self, bus: &mut impl Lines, brk: bool) {
        let pc = self.pc;
        self.push(bus, (pc >> 8) as u8);
        self.push(bus, pc as u8);
        let vector = if bus.interrupts().nmi {
            bus.take_nmi();
            NMI_VECTOR
        } else {
            IRQ_VECTOR
        };
        let p = self.p | FLAG_U | if brk { FLAG_B } else { 0 };
        self.push(bus, p);
        self.p |= FLAG_I;
        self.pc = self.read_word(bus, vector);
        // The handler's first instruction always runs.
        self.poll = Poll::Never;
    }

    // ----- arithmetic --------------------------------------------------------

    fn adc(&mut self, v: u8) {
        let sum = self.a as u16 + v as u16 + (self.p & FLAG_C) as u16;
        let result = sum as u8;
        self.set_flag(FLAG_C, sum > 0xFF);
        self.set_flag(FLAG_V, (self.a ^ result) & (v ^ result) & 0x80 != 0);
        self.a = result;
        self.set_zn(result);
    }

    fn sbc(&mut self, v: u8) {
        self.adc(!v);
    }

    fn compare(&mut self, reg: u8, v: u8) {
        self.set_flag(FLAG_C, reg >= v);
        self.set_zn(reg.wrapping_sub(v));
    }

    fn asl(&mut self, v: u8) -> u8 {
        self.set_flag(FLAG_C, v & 0x80 != 0);
        let r = v << 1;
        self.set_zn(r);
        r
    }

    fn lsr(&mut self, v: u8) -> u8 {
        self.set_flag(FLAG_C, v & 1 != 0);
        let r = v >> 1;
        self.set_zn(r);
        r
    }

    fn rol(&mut self, v: u8) -> u8 {
        let r = (v << 1) | (self.p & FLAG_C);
        self.set_flag(FLAG_C, v & 0x80 != 0);
        self.set_zn(r);
        r
    }

    fn ror(&mut self, v: u8) -> u8 {
        let r = (v >> 1) | ((self.p & FLAG_C) << 7);
        self.set_flag(FLAG_C, v & 1 != 0);
        self.set_zn(r);
        r
    }

    fn inc(&mut self, v: u8) -> u8 {
        let r = v.wrapping_add(1);
        self.set_zn(r);
        r
    }

    fn dec(&mut self, v: u8) -> u8 {
        let r = v.wrapping_sub(1);
        self.set_zn(r);
        r
    }

    fn bit(&mut self, v: u8) {
        self.set_flag(FLAG_Z, self.a & v == 0);
        self.p = (self.p & !(FLAG_N | FLAG_V)) | (v & (FLAG_N | FLAG_V));
    }

    /// `SHX`, `SHY`, `SHA`, `TAS`: store a register ANDed with the target's
    /// high byte plus one; on a page cross the address's high byte becomes
    /// that value too.
    fn store_high(&mut self, bus: &mut impl Lines, base: u16, index: u8, value: u8) {
        let addr = base.wrapping_add(index as u16);
        self.read(bus, (base & 0xFF00) | (addr & 0x00FF));
        // Held off just then, the high byte is gone by the time of the write.
        let high = ((base >> 8) as u8).wrapping_add(1);
        let v = value & if bus.halted() { 0xFF } else { high };
        let addr = if (base ^ addr) & 0xFF00 != 0 {
            (addr & 0x00FF) | ((v as u16) << 8)
        } else {
            addr
        };
        self.write(bus, addr, v);
    }

    fn abs_operand(&mut self, bus: &mut impl Lines) -> u16 {
        let lo = self.fetch(bus);
        let hi = self.fetch(bus);
        u16::from_le_bytes([lo, hi])
    }

    /// Take a pending NMI or IRQ, then run one instruction. Returns the
    /// cycles used.
    pub fn step(&mut self, bus: &mut impl Lines) -> Result<u32, StepError> {
        if let Some(e) = self.jammed {
            // A jammed CPU keeps the bus busy reading.
            self.read(bus, 0xFFFF);
            return Err(e);
        }
        let start = self.cycles;
        self.poll = Poll::Usual;
        if self.nmi || self.irq {
            self.implied(bus);
            self.implied(bus);
            self.interrupt(bus, false);
        } else {
            self.execute(bus)?;
        }
        let seen = bus.interrupts();
        (self.nmi, self.irq) = match std::mem::take(&mut self.poll) {
            Poll::Usual => (seen.nmi_before, seen.irq_before && !self.i_before),
            Poll::Early(nmi, irq) => (nmi, irq),
            Poll::Never => (false, false),
        };
        Ok((self.cycles - start) as u32)
    }

    fn execute(&mut self, bus: &mut impl Lines) -> Result<(), StepError> {
        let pc = self.pc;
        let op = self.fetch(bus);
        use Mode::*;
        match op {
            // ----- loads and stores -------------------------------------------
            0xA9 | 0xA5 | 0xB5 | 0xAD | 0xBD | 0xB9 | 0xA1 | 0xB1 => {
                let v = self.load(bus, group_one_mode(op));
                self.a = v;
                self.set_zn(v);
            }
            0xA2 | 0xA6 | 0xB6 | 0xAE | 0xBE => {
                let mode = match op {
                    0xA2 => Imm,
                    0xA6 => Zp,
                    0xB6 => Zpy,
                    0xAE => Abs,
                    _ => Absy,
                };
                let v = self.load(bus, mode);
                self.x = v;
                self.set_zn(v);
            }
            0xA0 | 0xA4 | 0xB4 | 0xAC | 0xBC => {
                let v = self.load(bus, group_zero_mode(op));
                self.y = v;
                self.set_zn(v);
            }
            0x85 | 0x95 | 0x8D | 0x9D | 0x99 | 0x81 | 0x91 => {
                let a = self.a;
                self.store(bus, group_one_mode(op), a);
            }
            0x86 | 0x96 | 0x8E => {
                let mode = match op {
                    0x86 => Zp,
                    0x96 => Zpy,
                    _ => Abs,
                };
                let x = self.x;
                self.store(bus, mode, x);
            }
            0x84 | 0x94 | 0x8C => {
                let y = self.y;
                self.store(bus, group_zero_mode(op), y);
            }

            // ----- arithmetic and logic ------------------------------------------
            0x69 | 0x65 | 0x75 | 0x6D | 0x7D | 0x79 | 0x61 | 0x71 => {
                let v = self.load(bus, group_one_mode(op));
                self.adc(v);
            }
            0xE9 | 0xEB | 0xE5 | 0xF5 | 0xED | 0xFD | 0xF9 | 0xE1 | 0xF1 => {
                let v = self.load(bus, group_one_mode(op));
                self.sbc(v);
            }
            0x29 | 0x25 | 0x35 | 0x2D | 0x3D | 0x39 | 0x21 | 0x31 => {
                let v = self.load(bus, group_one_mode(op));
                self.a &= v;
                self.set_zn(self.a);
            }
            0x09 | 0x05 | 0x15 | 0x0D | 0x1D | 0x19 | 0x01 | 0x11 => {
                let v = self.load(bus, group_one_mode(op));
                self.a |= v;
                self.set_zn(self.a);
            }
            0x49 | 0x45 | 0x55 | 0x4D | 0x5D | 0x59 | 0x41 | 0x51 => {
                let v = self.load(bus, group_one_mode(op));
                self.a ^= v;
                self.set_zn(self.a);
            }
            0xC9 | 0xC5 | 0xD5 | 0xCD | 0xDD | 0xD9 | 0xC1 | 0xD1 => {
                let v = self.load(bus, group_one_mode(op));
                self.compare(self.a, v);
            }
            0xE0 | 0xE4 | 0xEC => {
                let v = self.load(bus, group_zero_mode(op));
                self.compare(self.x, v);
            }
            0xC0 | 0xC4 | 0xCC => {
                let v = self.load(bus, group_zero_mode(op));
                self.compare(self.y, v);
            }
            0x24 | 0x2C => {
                let v = self.load(bus, if op == 0x24 { Zp } else { Abs });
                self.bit(v);
            }

            // ----- shifts, increments ------------------------------------------
            0x0A => {
                self.implied(bus);
                self.a = self.asl(self.a);
            }
            0x4A => {
                self.implied(bus);
                self.a = self.lsr(self.a);
            }
            0x2A => {
                self.implied(bus);
                self.a = self.rol(self.a);
            }
            0x6A => {
                self.implied(bus);
                self.a = self.ror(self.a);
            }
            0x06 | 0x16 | 0x0E | 0x1E => {
                self.modify(bus, group_two_mode(op), Self::asl);
            }
            0x46 | 0x56 | 0x4E | 0x5E => {
                self.modify(bus, group_two_mode(op), Self::lsr);
            }
            0x26 | 0x36 | 0x2E | 0x3E => {
                self.modify(bus, group_two_mode(op), Self::rol);
            }
            0x66 | 0x76 | 0x6E | 0x7E => {
                self.modify(bus, group_two_mode(op), Self::ror);
            }
            0xE6 | 0xF6 | 0xEE | 0xFE => {
                self.modify(bus, group_two_mode(op), Self::inc);
            }
            0xC6 | 0xD6 | 0xCE | 0xDE => {
                self.modify(bus, group_two_mode(op), Self::dec);
            }
            0xE8 => {
                self.implied(bus);
                self.x = self.inc(self.x);
            }
            0xC8 => {
                self.implied(bus);
                self.y = self.inc(self.y);
            }
            0xCA => {
                self.implied(bus);
                self.x = self.dec(self.x);
            }
            0x88 => {
                self.implied(bus);
                self.y = self.dec(self.y);
            }

            // ----- transfers ---------------------------------------------------
            0xAA => {
                self.implied(bus);
                self.x = self.a;
                self.set_zn(self.x);
            }
            0xA8 => {
                self.implied(bus);
                self.y = self.a;
                self.set_zn(self.y);
            }
            0x8A => {
                self.implied(bus);
                self.a = self.x;
                self.set_zn(self.a);
            }
            0x98 => {
                self.implied(bus);
                self.a = self.y;
                self.set_zn(self.a);
            }
            0xBA => {
                self.implied(bus);
                self.x = self.s;
                self.set_zn(self.x);
            }
            0x9A => {
                self.implied(bus);
                self.s = self.x;
            }

            // ----- stack ---------------------------------------------------------
            0x48 => {
                self.implied(bus);
                let a = self.a;
                self.push(bus, a);
            }
            0x08 => {
                self.implied(bus);
                let p = self.p | FLAG_B | FLAG_U;
                self.push(bus, p);
            }
            0x68 => {
                self.implied(bus);
                self.peek_stack(bus);
                self.a = self.pull(bus);
                self.set_zn(self.a);
            }
            0x28 => {
                self.implied(bus);
                self.peek_stack(bus);
                self.p = (self.pull(bus) & !FLAG_B) | FLAG_U;
            }

            // ----- flags -----------------------------------------------------------
            0x18 | 0x38 | 0x58 | 0x78 | 0xB8 | 0xD8 | 0xF8 => {
                self.implied(bus);
                match op {
                    0x18 => self.set_flag(FLAG_C, false),
                    0x38 => self.set_flag(FLAG_C, true),
                    0x58 => self.set_flag(FLAG_I, false),
                    0x78 => self.set_flag(FLAG_I, true),
                    0xB8 => self.set_flag(FLAG_V, false),
                    0xD8 => self.set_flag(FLAG_D, false),
                    _ => self.set_flag(FLAG_D, true),
                }
            }

            // ----- jumps and branches --------------------------------------------
            0x4C => self.pc = self.abs_operand(bus),
            0x6C => {
                let ptr = self.abs_operand(bus);
                // The pointer's high byte comes from the same page.
                let lo = self.read(bus, ptr);
                let hi = self.read(bus, (ptr & 0xFF00) | (ptr.wrapping_add(1) & 0x00FF));
                self.pc = u16::from_le_bytes([lo, hi]);
            }
            0x20 => {
                let lo = self.fetch(bus);
                self.peek_stack(bus);
                let ret = self.pc;
                self.push(bus, (ret >> 8) as u8);
                self.push(bus, ret as u8);
                let hi = self.fetch(bus);
                self.pc = u16::from_le_bytes([lo, hi]);
            }
            0x60 => {
                self.implied(bus);
                self.peek_stack(bus);
                let lo = self.pull(bus);
                let hi = self.pull(bus);
                self.pc = u16::from_le_bytes([lo, hi]);
                self.fetch(bus);
            }
            0x40 => {
                self.implied(bus);
                self.peek_stack(bus);
                self.p = (self.pull(bus) & !FLAG_B) | FLAG_U;
                let lo = self.pull(bus);
                let hi = self.pull(bus);
                self.pc = u16::from_le_bytes([lo, hi]);
            }
            0x00 => {
                self.fetch(bus);
                self.interrupt(bus, true);
            }
            0x10 => self.branch(bus, !self.flag(FLAG_N)),
            0x30 => self.branch(bus, self.flag(FLAG_N)),
            0x50 => self.branch(bus, !self.flag(FLAG_V)),
            0x70 => self.branch(bus, self.flag(FLAG_V)),
            0x90 => self.branch(bus, !self.flag(FLAG_C)),
            0xB0 => self.branch(bus, self.flag(FLAG_C)),
            0xD0 => self.branch(bus, !self.flag(FLAG_Z)),
            0xF0 => self.branch(bus, self.flag(FLAG_Z)),

            // ----- NOPs, official and not -------------------------------------------
            0xEA | 0x1A | 0x3A | 0x5A | 0x7A | 0xDA | 0xFA => self.implied(bus),
            0x80 | 0x82 | 0x89 | 0xC2 | 0xE2 => {
                self.load(bus, Imm);
            }
            0x04 | 0x44 | 0x64 => {
                self.load(bus, Zp);
            }
            0x14 | 0x34 | 0x54 | 0x74 | 0xD4 | 0xF4 => {
                self.load(bus, Zpx);
            }
            0x0C => {
                self.load(bus, Abs);
            }
            0x1C | 0x3C | 0x5C | 0x7C | 0xDC | 0xFC => {
                self.load(bus, Absx);
            }

            // ----- unofficial combined operations ---------------------------------
            0xA7 | 0xB7 | 0xAF | 0xBF | 0xA3 | 0xB3 => {
                let mode = match op {
                    0xA7 => Zp,
                    0xB7 => Zpy,
                    0xAF => Abs,
                    0xBF => Absy,
                    0xA3 => Indx,
                    _ => Indy,
                };
                let v = self.load(bus, mode);
                self.a = v;
                self.x = v;
                self.set_zn(v);
            }
            0x87 | 0x97 | 0x8F | 0x83 => {
                let mode = match op {
                    0x87 => Zp,
                    0x97 => Zpy,
                    0x8F => Abs,
                    _ => Indx,
                };
                let v = self.a & self.x;
                self.store(bus, mode, v);
            }
            0xC7 | 0xD7 | 0xCF | 0xDF | 0xDB | 0xC3 | 0xD3 => {
                let v = self.modify(bus, rmw_mode(op), Self::dec_silent);
                self.compare(self.a, v);
            }
            0xE7 | 0xF7 | 0xEF | 0xFF | 0xFB | 0xE3 | 0xF3 => {
                let v = self.modify(bus, rmw_mode(op), Self::inc_silent);
                self.sbc(v);
            }
            0x07 | 0x17 | 0x0F | 0x1F | 0x1B | 0x03 | 0x13 => {
                let v = self.modify(bus, rmw_mode(op), Self::asl);
                self.a |= v;
                self.set_zn(self.a);
            }
            0x27 | 0x37 | 0x2F | 0x3F | 0x3B | 0x23 | 0x33 => {
                let v = self.modify(bus, rmw_mode(op), Self::rol);
                self.a &= v;
                self.set_zn(self.a);
            }
            0x47 | 0x57 | 0x4F | 0x5F | 0x5B | 0x43 | 0x53 => {
                let v = self.modify(bus, rmw_mode(op), Self::lsr);
                self.a ^= v;
                self.set_zn(self.a);
            }
            0x67 | 0x77 | 0x6F | 0x7F | 0x7B | 0x63 | 0x73 => {
                let v = self.modify(bus, rmw_mode(op), Self::ror);
                self.adc(v);
            }
            0x0B | 0x2B => {
                let v = self.load(bus, Imm);
                self.a &= v;
                self.set_zn(self.a);
                self.set_flag(FLAG_C, self.a & 0x80 != 0);
            }
            0x4B => {
                let v = self.load(bus, Imm);
                self.a = self.lsr(self.a & v);
            }
            0x6B => {
                let v = self.load(bus, Imm);
                let r = ((self.a & v) >> 1) | ((self.p & FLAG_C) << 7);
                self.a = r;
                self.set_zn(r);
                self.set_flag(FLAG_C, r & 0x40 != 0);
                self.set_flag(FLAG_V, ((r >> 6) ^ (r >> 5)) & 1 != 0);
            }
            0xCB => {
                let v = self.load(bus, Imm);
                let ax = self.a & self.x;
                self.set_flag(FLAG_C, ax >= v);
                self.x = ax.wrapping_sub(v);
                self.set_zn(self.x);
            }
            0xBB => {
                let v = self.load(bus, Absy) & self.s;
                self.a = v;
                self.x = v;
                self.s = v;
                self.set_zn(v);
            }
            0x8B => {
                // Unstable; the common "magic constant" is 0xEE.
                let v = self.load(bus, Imm);
                self.a = (self.a | 0xEE) & self.x & v;
                self.set_zn(self.a);
            }
            0xAB => {
                // Unstable too, but on the NES it acts as LDA + TAX, which
                // is what blargg's tests expect.
                let v = self.load(bus, Imm);
                self.a = v;
                self.x = self.a;
                self.set_zn(self.a);
            }
            0x9C => {
                let base = self.abs_operand(bus);
                let (x, y) = (self.x, self.y);
                self.store_high(bus, base, x, y);
            }
            0x9E => {
                let base = self.abs_operand(bus);
                let (x, y) = (self.x, self.y);
                self.store_high(bus, base, y, x);
            }
            0x9F => {
                let base = self.abs_operand(bus);
                let (y, ax) = (self.y, self.a & self.x);
                self.store_high(bus, base, y, ax);
            }
            0x93 => {
                let zp = self.fetch(bus);
                let lo = self.read(bus, zp as u16);
                let hi = self.read(bus, zp.wrapping_add(1) as u16);
                let (y, ax) = (self.y, self.a & self.x);
                self.store_high(bus, u16::from_le_bytes([lo, hi]), y, ax);
            }
            0x9B => {
                let base = self.abs_operand(bus);
                self.s = self.a & self.x;
                let (y, s) = (self.y, self.s);
                self.store_high(bus, base, y, s);
            }

            // ----- KIL ---------------------------------------------------------------
            0x02 | 0x12 | 0x22 | 0x32 | 0x42 | 0x52 | 0x62 | 0x72 | 0x92 | 0xB2 | 0xD2 | 0xF2 => {
                let e = StepError::Jammed { opcode: op, pc };
                self.jammed = Some(e);
                return Err(e);
            }
        }
        Ok(())
    }

    fn inc_silent(&mut self, v: u8) -> u8 {
        v.wrapping_add(1)
    }

    fn dec_silent(&mut self, v: u8) -> u8 {
        v.wrapping_sub(1)
    }

    pub fn save_state(&self, w: &mut StateWriter) {
        for v in [self.a, self.x, self.y, self.s, self.p] {
            w.u8(v);
        }
        w.u16(self.pc);
        w.u64(self.cycles);
        w.bool(self.nmi);
        w.bool(self.irq);
        w.bool(self.i_last);
        w.bool(self.i_before);
        match self.jammed {
            Some(StepError::Jammed { opcode, pc }) => {
                w.bool(true);
                w.u8(opcode);
                w.u16(pc);
            }
            None => w.bool(false),
        }
    }

    pub fn load_state(r: &mut StateReader) -> Result<Self, StateError> {
        let mut cpu = Self::new();
        for v in [&mut cpu.a, &mut cpu.x, &mut cpu.y, &mut cpu.s, &mut cpu.p] {
            *v = r.u8()?;
        }
        cpu.pc = r.u16()?;
        cpu.cycles = r.u64()?;
        cpu.nmi = r.bool()?;
        cpu.irq = r.bool()?;
        cpu.i_last = r.bool()?;
        cpu.i_before = r.bool()?;
        if r.bool()? {
            let opcode = r.u8()?;
            let pc = r.u16()?;
            cpu.jammed = Some(StepError::Jammed { opcode, pc });
        }
        Ok(cpu)
    }
}

/// Addressing modes of the `cc = 01` group (ORA, AND, EOR, ADC, STA, LDA,
/// CMP, SBC), by the opcode's `bbb` bits.
fn group_one_mode(op: u8) -> Mode {
    match (op >> 2) & 7 {
        0 => Mode::Indx,
        1 => Mode::Zp,
        2 => Mode::Imm,
        3 => Mode::Abs,
        4 => Mode::Indy,
        5 => Mode::Zpx,
        6 => Mode::Absy,
        _ => Mode::Absx,
    }
}

/// `cc = 00` and `10` (LDY, CPX, CPY, STY; ASL..INC): immediate, zero page,
/// absolute, zero page X, absolute X.
fn group_zero_mode(op: u8) -> Mode {
    match (op >> 2) & 7 {
        0 => Mode::Imm,
        1 => Mode::Zp,
        3 => Mode::Abs,
        5 => Mode::Zpx,
        _ => Mode::Absx,
    }
}

fn group_two_mode(op: u8) -> Mode {
    group_zero_mode(op)
}

/// The unofficial read-modify-writes (`cc = 11`) use group one's modes,
/// with absolute Y where immediate would be.
fn rmw_mode(op: u8) -> Mode {
    match (op >> 2) & 7 {
        2 => unreachable!("immediate RMW opcodes are handled separately"),
        6 => Mode::Absy,
        _ => group_one_mode(op),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Ram(Vec<u8>);

    impl Bus for Ram {
        fn read8(&mut self, addr: u64) -> u8 {
            self.0[addr as usize]
        }
        fn write8(&mut self, addr: u64, v: u8) {
            self.0[addr as usize] = v;
        }
    }

    impl Lines for Ram {}

    /// Memory with the interrupt lines held as `lines` says.
    struct Wired {
        ram: Ram,
        lines: Interrupts,
    }

    impl Bus for Wired {
        fn read8(&mut self, addr: u64) -> u8 {
            self.ram.read8(addr)
        }
        fn write8(&mut self, addr: u64, v: u8) {
            self.ram.write8(addr, v);
        }
    }

    impl Lines for Wired {
        fn interrupts(&self) -> Interrupts {
            self.lines
        }
        fn take_nmi(&mut self) {
            self.lines.nmi = false;
            self.lines.nmi_before = false;
        }
    }

    /// `program` at 0x8000, the NMI vector at 0x9000 and IRQ's at 0xA000.
    fn wired(program: &[u8], lines: Interrupts) -> (Cpu, Wired) {
        let mut ram = Ram(vec![0xEA; 0x10000]);
        ram.0[0x8000..0x8000 + program.len()].copy_from_slice(program);
        ram.0[0xFFFA..].copy_from_slice(&[0x00, 0x90, 0x00, 0x80, 0x00, 0xA0]);
        let mut bus = Wired { ram, lines };
        let mut cpu = Cpu::new();
        cpu.reset(&mut bus);
        (cpu, bus)
    }

    const IRQ: Interrupts = Interrupts {
        nmi: false,
        nmi_before: false,
        irq_before: true,
    };

    #[test]
    fn one_instruction_runs_after_cli() {
        // CLI; NOP; NOP
        let (mut cpu, mut bus) = wired(&[0x58, 0xEA, 0xEA], IRQ);
        cpu.step(&mut bus).unwrap();
        cpu.step(&mut bus).unwrap();
        assert_eq!(cpu.pc, 0x8002, "the NOP after CLI");
        assert_eq!(cpu.step(&mut bus), Ok(7));
        assert_eq!(cpu.pc, 0xA000);
        cpu.step(&mut bus).unwrap();
        assert_eq!(cpu.pc, 0xA001, "I is set now");
    }

    #[test]
    fn an_nmi_takes_over_a_brk() {
        let lines = Interrupts {
            nmi: true,
            ..Default::default()
        };
        let (mut cpu, mut bus) = wired(&[0x00], lines);
        cpu.step(&mut bus).unwrap();
        assert_eq!(cpu.pc, 0x9000);
        assert_ne!(bus.ram.0[0x01FB] & FLAG_B, 0, "it still says BRK");
    }

    fn run(program: &[u8], steps: usize) -> (Cpu, Ram) {
        let mut ram = Ram(vec![0; 0x10000]);
        ram.0[0x8000..0x8000 + program.len()].copy_from_slice(program);
        ram.0[0xFFFC] = 0x00;
        ram.0[0xFFFD] = 0x80;
        let mut cpu = Cpu::new();
        cpu.reset(&mut ram);
        for _ in 0..steps {
            cpu.step(&mut ram).unwrap();
        }
        (cpu, ram)
    }

    #[test]
    fn reset_takes_seven_cycles_and_reads_the_vector() {
        let (cpu, _) = run(&[], 0);
        assert_eq!(cpu.pc, 0x8000);
        assert_eq!(cpu.cycles, 7);
        assert_eq!(cpu.s, 0xFD);
    }

    #[test]
    fn adc_sets_carry_and_overflow() {
        // LDA #$7F; ADC #$01
        let (cpu, _) = run(&[0xA9, 0x7F, 0x69, 0x01], 2);
        assert_eq!(cpu.a, 0x80);
        assert!(cpu.flag(FLAG_V) && cpu.flag(FLAG_N) && !cpu.flag(FLAG_C));
        // SEC; LDA #$50; SBC #$F0
        let (cpu, _) = run(&[0x38, 0xA9, 0x50, 0xE9, 0xF0], 3);
        assert_eq!(cpu.a, 0x60);
        assert!(!cpu.flag(FLAG_C), "borrow");
    }

    #[test]
    fn indexed_reads_take_a_cycle_only_across_pages() {
        // LDX #$01; LDA $80FF,X (crosses); LDA $8000,X (doesn't)
        let (cpu, _) = run(&[0xA2, 0x01, 0xBD, 0xFF, 0x80, 0xBD, 0x00, 0x80], 3);
        assert_eq!(cpu.cycles, 7 + 2 + 5 + 4);
        // STA $8000,X always takes 5.
        let (cpu, _) = run(&[0x9D, 0x00, 0x02], 1);
        assert_eq!(cpu.cycles, 7 + 5);
    }

    #[test]
    fn jsr_and_rts_round_trip() {
        // JSR $8005; BRK-free pad; at $8005: LDA #$42; RTS
        let (cpu, _) = run(&[0x20, 0x05, 0x80, 0xEA, 0xEA, 0xA9, 0x42, 0x60], 3);
        assert_eq!(cpu.pc, 0x8003);
        assert_eq!(cpu.a, 0x42);
        assert_eq!(cpu.cycles, 7 + 6 + 2 + 6);
    }

    #[test]
    fn jmp_indirect_wraps_within_the_page() {
        let mut ram = Ram(vec![0; 0x10000]);
        ram.0[0x8000..0x8003].copy_from_slice(&[0x6C, 0xFF, 0x02]);
        ram.0[0x02FF] = 0x34;
        ram.0[0x0200] = 0x12;
        ram.0[0x0300] = 0x99;
        let mut cpu = Cpu::new();
        cpu.pc = 0x8000;
        cpu.step(&mut ram).unwrap();
        assert_eq!(cpu.pc, 0x1234);
    }

    #[test]
    fn nmi_pushes_state_and_jumps() {
        let lines = Interrupts {
            nmi: true,
            nmi_before: true,
            irq_before: false,
        };
        let (mut cpu, mut bus) = wired(&[], lines);
        cpu.step(&mut bus).unwrap();
        assert_eq!(cpu.step(&mut bus), Ok(7));
        assert_eq!(cpu.pc, 0x9000);
        assert!(cpu.flag(FLAG_I));
        assert_eq!(bus.ram.0[0x01FB] & FLAG_B, 0, "B clear on the pushed flags");
    }

    #[test]
    fn kil_jams() {
        let mut ram = Ram(vec![0; 0x10000]);
        ram.0[0] = 0x02;
        let mut cpu = Cpu::new();
        assert!(cpu.step(&mut ram).is_err());
        assert!(cpu.step(&mut ram).is_err(), "stays jammed");
    }

    #[test]
    fn state_round_trips() {
        let (cpu, _) = run(&[0xA9, 0x7F, 0x69, 0x01], 2);
        let mut w = StateWriter::new();
        cpu.save_state(&mut w);
        let bytes = w.into_bytes();
        assert_eq!(Cpu::load_state(&mut StateReader::new(&bytes)).unwrap(), cpu);
    }
}
