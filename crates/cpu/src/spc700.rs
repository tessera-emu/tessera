//! Sony SPC700, the processor of the Super Nintendo's sound unit.
//!
//! An instruction-level interpreter that makes every cycle the chip makes,
//! one call a cycle: a read (many of them of a byte it throws away), a
//! write, or a cycle with no access ([`Bus::idle`]). The sound unit's
//! timers and its ports to the main processor are the bus's business.
//!
//! Written from the SNESdev wiki's pages on the SPC700 and fullsnes, with
//! the order of each instruction's cycles as ares has them (ISC), and held
//! to the single-step tests (`crates/cpu/tests/spc700.rs`), which were
//! made from the same order.

use tessera_core::{StateError, StateReader, StateWriter};

pub const FLAG_C: u8 = 0x01;
pub const FLAG_Z: u8 = 0x02;
pub const FLAG_I: u8 = 0x04;
/// Half carry, for decimal adjustment.
pub const FLAG_H: u8 = 0x08;
pub const FLAG_B: u8 = 0x10;
/// The direct page is page one, not page zero.
pub const FLAG_P: u8 = 0x20;
pub const FLAG_V: u8 = 0x40;
pub const FLAG_N: u8 = 0x80;

/// Where the program starts, and where `BRK` goes.
pub const VECTOR_RESET: u16 = 0xFFFE;
const VECTOR_BRK: u16 = 0xFFDE;

/// What the processor is wired to: 16 bits of address.
pub trait Bus {
    fn read(&mut self, addr: u16) -> u8;
    fn write(&mut self, addr: u16, value: u8);

    /// A cycle with no access.
    fn idle(&mut self) {}
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Alu {
    Or,
    And,
    Eor,
    Cmp,
    Adc,
    Sbc,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Shift {
    Asl,
    Rol,
    Lsr,
    Ror,
    Dec,
    Inc,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Cpu {
    pub a: u8,
    pub x: u8,
    pub y: u8,
    pub sp: u8,
    pub pc: u16,
    pub psw: u8,
    /// `SLEEP` or `STOP` has run: only a reset starts it again.
    pub stopped: bool,
}

impl Default for Cpu {
    fn default() -> Self {
        Self::new()
    }
}

impl Cpu {
    pub fn new() -> Self {
        Self { a: 0, x: 0, y: 0, sp: 0xEF, pc: 0, psw: FLAG_Z, stopped: false }
    }

    /// The reset line: the program starts where the vector says.
    pub fn reset(&mut self, bus: &mut impl Bus) {
        self.stopped = false;
        let lo = bus.read(VECTOR_RESET);
        self.pc = u16::from_le_bytes([lo, bus.read(VECTOR_RESET + 1)]);
    }

    fn flag(&self, f: u8) -> bool {
        self.psw & f != 0
    }

    fn set_flag(&mut self, f: u8, on: bool) {
        if on {
            self.psw |= f;
        } else {
            self.psw &= !f;
        }
    }

    fn set_zn(&mut self, v: u8) -> u8 {
        self.set_flag(FLAG_Z, v == 0);
        self.set_flag(FLAG_N, v & 0x80 != 0);
        v
    }

    fn ya(&self) -> u16 {
        u16::from_le_bytes([self.a, self.y])
    }

    fn fetch(&mut self, bus: &mut impl Bus) -> u8 {
        let v = bus.read(self.pc);
        self.pc = self.pc.wrapping_add(1);
        v
    }

    fn fetch16(&mut self, bus: &mut impl Bus) -> u16 {
        let lo = self.fetch(bus);
        u16::from_le_bytes([lo, self.fetch(bus)])
    }

    /// A read of the byte after the instruction, which isn't used.
    fn peek(&mut self, bus: &mut impl Bus) {
        bus.read(self.pc);
    }

    /// An address in the direct page.
    fn direct(&self, offset: u8) -> u16 {
        (self.flag(FLAG_P) as u16) << 8 | offset as u16
    }

    fn load(&mut self, bus: &mut impl Bus, offset: u8) -> u8 {
        bus.read(self.direct(offset))
    }

    fn store(&mut self, bus: &mut impl Bus, offset: u8, v: u8) {
        bus.write(self.direct(offset), v);
    }

    fn load16(&mut self, bus: &mut impl Bus, offset: u8) -> u16 {
        let lo = self.load(bus, offset);
        u16::from_le_bytes([lo, self.load(bus, offset.wrapping_add(1))])
    }

    fn push(&mut self, bus: &mut impl Bus, v: u8) {
        bus.write(0x0100 | self.sp as u16, v);
        self.sp = self.sp.wrapping_sub(1);
    }

    fn pull(&mut self, bus: &mut impl Bus) -> u8 {
        self.sp = self.sp.wrapping_add(1);
        bus.read(0x0100 | self.sp as u16)
    }

    fn add(&mut self, x: u8, y: u8) -> u8 {
        let r = x as u16 + y as u16 + self.flag(FLAG_C) as u16;
        self.set_flag(FLAG_C, r > 0xFF);
        self.set_flag(FLAG_H, (x ^ y ^ r as u8) & 0x10 != 0);
        self.set_flag(FLAG_V, !(x ^ y) & (x ^ r as u8) & 0x80 != 0);
        self.set_zn(r as u8)
    }

    /// `x op y`, with the flags; a compare gives `x` back.
    fn alu(&mut self, op: Alu, x: u8, y: u8) -> u8 {
        match op {
            Alu::Or => self.set_zn(x | y),
            Alu::And => self.set_zn(x & y),
            Alu::Eor => self.set_zn(x ^ y),
            Alu::Cmp => {
                self.set_flag(FLAG_C, x >= y);
                self.set_zn(x.wrapping_sub(y));
                x
            }
            Alu::Adc => self.add(x, y),
            Alu::Sbc => self.add(x, !y),
        }
    }

    fn shift(&mut self, op: Shift, v: u8) -> u8 {
        let carry = self.flag(FLAG_C) as u8;
        let r = match op {
            Shift::Asl => {
                self.set_flag(FLAG_C, v & 0x80 != 0);
                v << 1
            }
            Shift::Rol => {
                self.set_flag(FLAG_C, v & 0x80 != 0);
                v << 1 | carry
            }
            Shift::Lsr => {
                self.set_flag(FLAG_C, v & 1 != 0);
                v >> 1
            }
            Shift::Ror => {
                self.set_flag(FLAG_C, v & 1 != 0);
                v >> 1 | carry << 7
            }
            Shift::Dec => v.wrapping_sub(1),
            Shift::Inc => v.wrapping_add(1),
        };
        self.set_zn(r)
    }

    /// A branch's last cycles: the offset, and two more if it's taken.
    fn branch(&mut self, bus: &mut impl Bus, taken: bool) {
        let offset = self.fetch(bus) as i8;
        if taken {
            bus.idle();
            bus.idle();
            self.pc = self.pc.wrapping_add(offset as u16);
        }
    }

    /// Run one instruction.
    pub fn step(&mut self, bus: &mut impl Bus) {
        if self.stopped {
            self.peek(bus);
            bus.idle();
            return;
        }
        let opcode = self.fetch(bus);
        let (high, low) = (opcode >> 4, opcode & 0x0F);
        match low {
            // TCALL: through a table at the top of memory.
            0x1 => {
                self.peek(bus);
                bus.idle();
                self.push(bus, (self.pc >> 8) as u8);
                self.push(bus, self.pc as u8);
                bus.idle();
                let at = VECTOR_BRK - ((high as u16) << 1);
                let lo = bus.read(at);
                self.pc = u16::from_le_bytes([lo, bus.read(at + 1)]);
            }
            // SET1, CLR1: a bit of a byte in the direct page.
            0x2 => {
                let at = self.fetch(bus);
                let bit = 1 << (high >> 1);
                let v = self.load(bus, at);
                self.store(bus, at, if high & 1 == 0 { v | bit } else { v & !bit });
            }
            // BBS, BBC: branch on such a bit.
            0x3 => {
                let at = self.fetch(bus);
                let v = self.load(bus, at);
                bus.idle();
                self.branch(bus, (v >> (high >> 1) & 1 != 0) == (high & 1 == 0));
            }
            0x4..=0x9 if high < 0xC => self.arithmetic(bus, opcode),
            _ => self.other(bus, opcode),
        }
    }

    /// OR, AND, EOR, CMP, ADC and SBC in their twelve forms.
    fn arithmetic(&mut self, bus: &mut impl Bus, opcode: u8) {
        let op = [Alu::Or, Alu::And, Alu::Eor, Alu::Cmp, Alu::Adc, Alu::Sbc][(opcode >> 5) as usize];
        match opcode & 0x1F {
            // dp,dp and dp,#: into memory.
            0x09 | 0x18 => {
                let (at, y) = if opcode & 0x10 == 0 {
                    let from = self.fetch(bus);
                    let y = self.load(bus, from);
                    (self.fetch(bus), y)
                } else {
                    let y = self.fetch(bus);
                    (self.fetch(bus), y)
                };
                let x = self.load(bus, at);
                let r = self.alu(op, x, y);
                // A compare writes nothing, and spends the cycle.
                if op == Alu::Cmp {
                    bus.idle();
                } else {
                    self.store(bus, at, r);
                }
            }
            // (X),(Y)
            0x19 => {
                self.peek(bus);
                let y = self.load(bus, self.y);
                let x = self.load(bus, self.x);
                let r = self.alu(op, x, y);
                if op == Alu::Cmp {
                    bus.idle();
                } else {
                    self.store(bus, self.x, r);
                }
            }
            form => {
                let v = self.operand(bus, form);
                self.a = self.alu(op, self.a, v);
            }
        }
    }

    /// Read the operand of an instruction on A, by the low five bits of
    /// its opcode: the forms OR to SBC and `MOV A` share.
    fn operand(&mut self, bus: &mut impl Bus, form: u8) -> u8 {
        match form {
            0x04 => {
                let at = self.fetch(bus);
                self.load(bus, at)
            }
            0x05 => {
                let at = self.fetch16(bus);
                bus.read(at)
            }
            0x06 => {
                self.peek(bus);
                self.load(bus, self.x)
            }
            0x07 => {
                let at = self.fetch(bus).wrapping_add(self.x);
                bus.idle();
                let at = self.load16(bus, at);
                bus.read(at)
            }
            0x08 => self.fetch(bus),
            0x14 => {
                let at = self.fetch(bus).wrapping_add(self.x);
                bus.idle();
                self.load(bus, at)
            }
            0x15 | 0x16 => {
                let at = self.fetch16(bus);
                bus.idle();
                bus.read(at.wrapping_add(if form == 0x15 { self.x } else { self.y } as u16))
            }
            0x17 => {
                let at = self.fetch(bus);
                bus.idle();
                let at = self.load16(bus, at);
                bus.read(at.wrapping_add(self.y as u16))
            }
            _ => unreachable!("not a form of operand"),
        }
    }

    /// Read a byte for X or Y, or change one in memory: in the direct
    /// page, indexed there, or anywhere.
    fn address(&mut self, bus: &mut impl Bus, form: Form) -> u16 {
        match form {
            Form::Direct => {
                let at = self.fetch(bus);
                self.direct(at)
            }
            Form::DirectX | Form::DirectY => {
                let at = self.fetch(bus).wrapping_add(if form == Form::DirectX { self.x } else { self.y });
                bus.idle();
                self.direct(at)
            }
            Form::Absolute => self.fetch16(bus),
        }
    }

    fn other(&mut self, bus: &mut impl Bus, opcode: u8) {
        match opcode {
            0x00 => self.peek(bus),
            // BRK
            0x0F => {
                self.peek(bus);
                self.push(bus, (self.pc >> 8) as u8);
                self.push(bus, self.pc as u8);
                self.push(bus, self.psw);
                bus.idle();
                let lo = bus.read(VECTOR_BRK);
                self.pc = u16::from_le_bytes([lo, bus.read(VECTOR_BRK + 1)]);
                self.set_flag(FLAG_I, false);
                self.set_flag(FLAG_B, true);
            }
            0x10 => self.branch(bus, !self.flag(FLAG_N)),
            0x30 => self.branch(bus, self.flag(FLAG_N)),
            0x50 => self.branch(bus, !self.flag(FLAG_V)),
            0x70 => self.branch(bus, self.flag(FLAG_V)),
            0x90 => self.branch(bus, !self.flag(FLAG_C)),
            0xB0 => self.branch(bus, self.flag(FLAG_C)),
            0xD0 => self.branch(bus, !self.flag(FLAG_Z)),
            0xF0 => self.branch(bus, self.flag(FLAG_Z)),
            0x2F => self.branch(bus, true),
            // CLRP, SETP, CLRC, SETC, EI, DI, CLRV, NOTC
            0x20 | 0x40 | 0x60 | 0x80 | 0xA0 | 0xC0 | 0xE0 | 0xED => {
                self.peek(bus);
                match opcode {
                    0x20 => self.set_flag(FLAG_P, false),
                    0x40 => self.set_flag(FLAG_P, true),
                    0x60 => self.set_flag(FLAG_C, false),
                    0x80 => self.set_flag(FLAG_C, true),
                    0xA0 | 0xC0 => {
                        bus.idle();
                        self.set_flag(FLAG_I, opcode == 0xA0);
                    }
                    0xE0 => self.psw &= !(FLAG_V | FLAG_H),
                    _ => {
                        bus.idle();
                        self.psw ^= FLAG_C;
                    }
                }
            }

            // The bit instructions on carry: a bit anywhere in the first
            // 8 KiB, its number in the address's top three bits.
            0x0A | 0x2A | 0x4A | 0x6A | 0x8A | 0xAA | 0xCA | 0xEA => {
                let word = self.fetch16(bus);
                let (at, bit) = (word & 0x1FFF, word >> 13);
                let mut v = bus.read(at);
                let set = v >> bit & 1 != 0;
                let carry = self.flag(FLAG_C);
                match opcode {
                    0x0A | 0x2A => {
                        bus.idle();
                        self.set_flag(FLAG_C, carry | (set ^ (opcode == 0x2A)));
                    }
                    0x4A | 0x6A => self.set_flag(FLAG_C, carry & (set ^ (opcode == 0x6A))),
                    0x8A => {
                        bus.idle();
                        self.set_flag(FLAG_C, carry ^ set);
                    }
                    0xAA => self.set_flag(FLAG_C, set),
                    0xCA => {
                        bus.idle();
                        v = v & !(1 << bit) | (carry as u8) << bit;
                        bus.write(at, v);
                    }
                    _ => bus.write(at, v ^ 1 << bit),
                }
            }
            // TSET1, TCLR1
            0x0E | 0x4E => {
                let at = self.fetch16(bus);
                let v = bus.read(at);
                self.set_zn(self.a.wrapping_sub(v));
                bus.read(at);
                bus.write(at, if opcode == 0x0E { v | self.a } else { v & !self.a });
            }

            // Shifts and steps of a byte in memory.
            0x0B | 0x0C | 0x1B | 0x2B | 0x2C | 0x3B | 0x4B | 0x4C | 0x5B | 0x6B | 0x6C | 0x7B | 0x8B | 0x8C | 0x9B | 0xAB | 0xAC | 0xBB => {
                let op = [Shift::Asl, Shift::Rol, Shift::Lsr, Shift::Ror, Shift::Dec, Shift::Inc][(opcode >> 5) as usize];
                let form = match opcode & 0x1F {
                    0x0B => Form::Direct,
                    0x0C => Form::Absolute,
                    _ => Form::DirectX,
                };
                let at = self.address(bus, form);
                let v = bus.read(at);
                let r = self.shift(op, v);
                bus.write(at, r);
            }
            // The same of a register.
            0x1C | 0x3C | 0x5C | 0x7C | 0x9C | 0xBC | 0x1D | 0x3D | 0xDC | 0xFC => {
                self.peek(bus);
                match opcode {
                    0x1D => self.x = self.shift(Shift::Dec, self.x),
                    0x3D => self.x = self.shift(Shift::Inc, self.x),
                    0xDC => self.y = self.shift(Shift::Dec, self.y),
                    0xFC => self.y = self.shift(Shift::Inc, self.y),
                    _ => {
                        let op = [Shift::Asl, Shift::Rol, Shift::Lsr, Shift::Ror, Shift::Dec, Shift::Inc][(opcode >> 5) as usize];
                        self.a = self.shift(op, self.a);
                    }
                }
            }

            // CMP X and CMP Y; MOV X and MOV Y from memory.
            0x1E | 0x3E | 0xC8 | 0x5E | 0x7E | 0xAD | 0xE9 | 0xF8 | 0xF9 | 0xCD | 0xEB | 0xEC | 0xFB | 0x8D => {
                let form = match opcode {
                    0xC8 | 0xAD | 0xCD | 0x8D => None,
                    0x3E | 0x7E | 0xF8 | 0xEB => Some(Form::Direct),
                    0xF9 => Some(Form::DirectY),
                    0xFB => Some(Form::DirectX),
                    _ => Some(Form::Absolute),
                };
                let v = match form {
                    Some(form) => {
                        let at = self.address(bus, form);
                        bus.read(at)
                    }
                    None => self.fetch(bus),
                };
                match opcode {
                    0x1E | 0x3E | 0xC8 => {
                        self.alu(Alu::Cmp, self.x, v);
                    }
                    0x5E | 0x7E | 0xAD => {
                        self.alu(Alu::Cmp, self.y, v);
                    }
                    0xE9 | 0xF8 | 0xF9 | 0xCD => self.x = self.set_zn(v),
                    _ => self.y = self.set_zn(v),
                }
            }
            // MOV A from memory, in the forms the arithmetic has.
            0xE4..=0xE8 | 0xF4..=0xF7 => {
                let v = self.operand(bus, opcode & 0x1F);
                self.a = self.set_zn(v);
            }
            // MOV A,(X)+
            0xBF => {
                self.peek(bus);
                let v = self.load(bus, self.x);
                self.x = self.x.wrapping_add(1);
                bus.idle();
                self.a = self.set_zn(v);
            }
            // MOV (X)+,A
            0xAF => {
                self.peek(bus);
                bus.idle();
                self.store(bus, self.x, self.a);
                self.x = self.x.wrapping_add(1);
            }

            // MOV to memory from A, X or Y: the place is read first.
            0xC4 | 0xC5 | 0xC9 | 0xCB | 0xCC | 0xD4 | 0xD8 | 0xD9 | 0xDB => {
                let (form, v) = match opcode {
                    0xC4 => (Form::Direct, self.a),
                    0xC5 => (Form::Absolute, self.a),
                    0xC9 => (Form::Absolute, self.x),
                    0xCB => (Form::Direct, self.y),
                    0xCC => (Form::Absolute, self.y),
                    0xD4 => (Form::DirectX, self.a),
                    0xD8 => (Form::Direct, self.x),
                    0xD9 => (Form::DirectY, self.x),
                    _ => (Form::DirectX, self.y),
                };
                let at = self.address(bus, form);
                bus.read(at);
                bus.write(at, v);
            }
            // MOV !a+X,A and MOV !a+Y,A
            0xD5 | 0xD6 => {
                let at = self.fetch16(bus).wrapping_add(if opcode == 0xD5 { self.x } else { self.y } as u16);
                bus.idle();
                bus.read(at);
                bus.write(at, self.a);
            }
            // MOV (X),A
            0xC6 => {
                self.peek(bus);
                self.load(bus, self.x);
                self.store(bus, self.x, self.a);
            }
            // MOV [d+X],A
            0xC7 => {
                let at = self.fetch(bus).wrapping_add(self.x);
                bus.idle();
                let at = self.load16(bus, at);
                bus.read(at);
                bus.write(at, self.a);
            }
            // MOV [d]+Y,A
            0xD7 => {
                let at = self.fetch(bus);
                let at = self.load16(bus, at).wrapping_add(self.y as u16);
                bus.idle();
                bus.read(at);
                bus.write(at, self.a);
            }
            // MOV d,#
            0x8F => {
                let v = self.fetch(bus);
                let at = self.fetch(bus);
                self.load(bus, at);
                self.store(bus, at, v);
            }
            // MOV dd,ds: the one store that doesn't read first.
            0xFA => {
                let from = self.fetch(bus);
                let v = self.load(bus, from);
                let at = self.fetch(bus);
                self.store(bus, at, v);
            }
            // Between registers. Only the stack pointer takes no flags.
            0x5D | 0x7D | 0x9D | 0xBD | 0xDD | 0xFD => {
                self.peek(bus);
                match opcode {
                    0x5D => self.x = self.set_zn(self.a),
                    0x7D => self.a = self.set_zn(self.x),
                    0x9D => self.x = self.set_zn(self.sp),
                    0xBD => self.sp = self.x,
                    0xDD => self.a = self.set_zn(self.y),
                    _ => self.y = self.set_zn(self.a),
                }
            }

            // The 16-bit instructions on YA.
            0x5A => {
                let at = self.fetch(bus);
                let v = self.load16(bus, at);
                let ya = self.ya();
                self.set_flag(FLAG_C, ya >= v);
                let r = ya.wrapping_sub(v);
                self.set_flag(FLAG_Z, r == 0);
                self.set_flag(FLAG_N, r & 0x8000 != 0);
            }
            0x7A | 0x9A | 0xBA => {
                let at = self.fetch(bus);
                let lo = self.load(bus, at);
                bus.idle();
                let hi = self.load(bus, at.wrapping_add(1));
                let r = match opcode {
                    0xBA => u16::from_le_bytes([lo, hi]),
                    // A byte at a time, the carry going from one to the other.
                    _ => {
                        let subtract = opcode == 0x9A;
                        self.set_flag(FLAG_C, subtract);
                        let (lo, hi) = if subtract { (!lo, !hi) } else { (lo, hi) };
                        let low = self.add(self.a, lo);
                        u16::from_le_bytes([low, self.add(self.y, hi)])
                    }
                };
                [self.a, self.y] = r.to_le_bytes();
                self.set_flag(FLAG_Z, r == 0);
                self.set_flag(FLAG_N, r & 0x8000 != 0);
            }
            0xDA => {
                let at = self.fetch(bus);
                self.load(bus, at);
                self.store(bus, at, self.a);
                self.store(bus, at.wrapping_add(1), self.y);
            }
            // DECW, INCW
            0x1A | 0x3A => {
                let at = self.fetch(bus);
                let step: u16 = if opcode == 0x1A { 0xFFFF } else { 1 };
                let mut r = (self.load(bus, at) as u16).wrapping_add(step);
                self.store(bus, at, r as u8);
                r = r.wrapping_add((self.load(bus, at.wrapping_add(1)) as u16) << 8);
                self.store(bus, at.wrapping_add(1), (r >> 8) as u8);
                self.set_flag(FLAG_Z, r == 0);
                self.set_flag(FLAG_N, r & 0x8000 != 0);
            }
            // MUL YA
            0xCF => {
                self.peek(bus);
                for _ in 0..7 {
                    bus.idle();
                }
                [self.a, self.y] = (self.y as u16 * self.a as u16).to_le_bytes();
                // From the top half alone.
                self.set_zn(self.y);
            }
            // DIV YA,X: right when the quotient fits in a byte, and the
            // chip's own arithmetic when it doesn't.
            0x9E => {
                self.peek(bus);
                for _ in 0..10 {
                    bus.idle();
                }
                let (ya, x) = (self.ya() as u32, self.x as u32);
                self.set_flag(FLAG_H, self.y & 0x0F >= self.x & 0x0F);
                self.set_flag(FLAG_V, self.y >= self.x);
                if (self.y as u32) < x << 1 {
                    self.a = (ya / x) as u8;
                    self.y = (ya % x) as u8;
                } else {
                    let over = ya.wrapping_sub(x << 9);
                    self.a = (255u32.wrapping_sub(over / (256 - x))) as u8;
                    self.y = (x + over % (256 - x)) as u8;
                }
                self.set_zn(self.a);
            }
            // XCN: A's halves change places.
            0x9F => {
                self.peek(bus);
                for _ in 0..3 {
                    bus.idle();
                }
                self.a = self.set_zn(self.a.rotate_left(4));
            }
            // DAA, DAS
            0xDF | 0xBE => {
                self.peek(bus);
                bus.idle();
                if opcode == 0xDF {
                    if self.flag(FLAG_C) || self.a > 0x99 {
                        self.a = self.a.wrapping_add(0x60);
                        self.set_flag(FLAG_C, true);
                    }
                    if self.flag(FLAG_H) || self.a & 0x0F > 0x09 {
                        self.a = self.a.wrapping_add(0x06);
                    }
                } else {
                    if !self.flag(FLAG_C) || self.a > 0x99 {
                        self.a = self.a.wrapping_sub(0x60);
                        self.set_flag(FLAG_C, false);
                    }
                    if !self.flag(FLAG_H) || self.a & 0x0F > 0x09 {
                        self.a = self.a.wrapping_sub(0x06);
                    }
                }
                self.set_zn(self.a);
            }

            // CBNE d,r and CBNE d+X,r
            0x2E | 0xDE => {
                let mut at = self.fetch(bus);
                if opcode == 0xDE {
                    bus.idle();
                    at = at.wrapping_add(self.x);
                }
                let v = self.load(bus, at);
                bus.idle();
                self.branch(bus, self.a != v);
            }
            // DBNZ d,r
            0x6E => {
                let at = self.fetch(bus);
                let v = self.load(bus, at).wrapping_sub(1);
                self.store(bus, at, v);
                self.branch(bus, v != 0);
            }
            // DBNZ Y,r
            0xFE => {
                self.peek(bus);
                bus.idle();
                self.y = self.y.wrapping_sub(1);
                self.branch(bus, self.y != 0);
            }
            // JMP !a
            0x5F => self.pc = self.fetch16(bus),
            // JMP [!a+X]
            0x1F => {
                let at = self.fetch16(bus).wrapping_add(self.x as u16);
                bus.idle();
                let lo = bus.read(at);
                self.pc = u16::from_le_bytes([lo, bus.read(at.wrapping_add(1))]);
            }
            // CALL !a
            0x3F => {
                let to = self.fetch16(bus);
                bus.idle();
                self.push(bus, (self.pc >> 8) as u8);
                self.push(bus, self.pc as u8);
                bus.idle();
                bus.idle();
                self.pc = to;
            }
            // PCALL: into the top page.
            0x4F => {
                let to = self.fetch(bus);
                bus.idle();
                self.push(bus, (self.pc >> 8) as u8);
                self.push(bus, self.pc as u8);
                bus.idle();
                self.pc = 0xFF00 | to as u16;
            }
            // RET, RETI
            0x6F | 0x7F => {
                self.peek(bus);
                bus.idle();
                if opcode == 0x7F {
                    self.psw = self.pull(bus);
                }
                let lo = self.pull(bus);
                self.pc = u16::from_le_bytes([lo, self.pull(bus)]);
            }
            // PUSH
            0x0D | 0x2D | 0x4D | 0x6D => {
                self.peek(bus);
                let v = match opcode {
                    0x0D => self.psw,
                    0x2D => self.a,
                    0x4D => self.x,
                    _ => self.y,
                };
                self.push(bus, v);
                bus.idle();
            }
            // POP: no flags, but for the flags themselves.
            0x8E | 0xAE | 0xCE | 0xEE => {
                self.peek(bus);
                bus.idle();
                let v = self.pull(bus);
                match opcode {
                    0x8E => self.psw = v,
                    0xAE => self.a = v,
                    0xCE => self.x = v,
                    _ => self.y = v,
                }
            }
            // SLEEP, STOP
            0xEF | 0xFF => {
                self.peek(bus);
                bus.idle();
                self.stopped = true;
            }
            _ => unreachable!("every opcode of the SPC700 is an instruction"),
        }
    }

    pub fn save_state(&self, w: &mut StateWriter) {
        for v in [self.a, self.x, self.y, self.sp, self.psw] {
            w.u8(v);
        }
        w.u16(self.pc);
        w.bool(self.stopped);
    }

    pub fn load_state(r: &mut StateReader) -> Result<Self, StateError> {
        Ok(Self { a: r.u8()?, x: r.u8()?, y: r.u8()?, sp: r.u8()?, psw: r.u8()?, pc: r.u16()?, stopped: r.bool()? })
    }
}

/// Where a byte in memory is, for the instructions that aren't on A.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Form {
    Direct,
    DirectX,
    DirectY,
    Absolute,
}
