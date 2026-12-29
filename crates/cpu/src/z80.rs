//! The Zilog Z80: the Genesis's second processor, which runs its sound,
//! and the Master System's and Game Gear's only one.
//!
//! Every instruction is here, those Zilog never documented included, with
//! the two registers nobody outside the chip can read but whose traces
//! show in the flags (`wz`, and `q`). Each machine cycle goes through
//! [`Bus`] in the order and the length the chip makes it, so a system can
//! keep the rest of the machine in step by the T-state.
//!
//! Checked against SingleStepTests' Z80 set, every register and every
//! T-state of every case (`crates/cpu/tests/z80.rs`).

use tessera_core::{StateError, StateReader, StateWriter};

/// What the processor is wired to. Each call is one machine cycle, of the
/// length given, and the system counts those T-states.
pub trait Bus {
    /// Fetch an instruction's byte: 4 T-states. In the second half the
    /// chip puts `refresh` on its address pins, for memory that forgets.
    fn fetch(&mut self, addr: u16, refresh: u16) -> u8;
    /// Read memory: 3 T-states.
    fn read(&mut self, addr: u16) -> u8;
    /// Write memory: 3 T-states.
    fn write(&mut self, addr: u16, value: u8);
    /// Read a port: 4 T-states.
    fn input(&mut self, port: u16) -> u8;
    /// Write a port: 4 T-states.
    fn output(&mut self, port: u16, value: u8);
    /// So many T-states with nothing on the bus.
    fn idle(&mut self, t: u32);
    /// Take an interrupt's byte from whatever asked: 6 T-states, the
    /// fetch's four and the two the chip waits.
    fn acknowledge(&mut self, _refresh: u16) -> u8 {
        0xFF
    }
}

pub const S: u8 = 0x80;
pub const Z: u8 = 0x40;
pub const Y: u8 = 0x20;
pub const H: u8 = 0x10;
pub const X: u8 = 0x08;
pub const PV: u8 = 0x04;
pub const N: u8 = 0x02;
pub const C: u8 = 0x01;

/// Which register an instruction means by HL: a `DD` or `FD` before it
/// makes it IX or IY.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Idx {
    Hl,
    Ix,
    Iy,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Cpu {
    pub a: u8,
    pub f: u8,
    pub b: u8,
    pub c: u8,
    pub d: u8,
    pub e: u8,
    pub h: u8,
    pub l: u8,
    /// The second set, which `EX AF,AF'` and `EXX` swap in.
    pub af_: u16,
    pub bc_: u16,
    pub de_: u16,
    pub hl_: u16,
    pub ix: u16,
    pub iy: u16,
    pub sp: u16,
    pub pc: u16,
    /// The chip's own scratch register (MEMPTR), seen in `BIT n,(HL)`'s
    /// flags.
    pub wz: u16,
    pub i: u8,
    pub r: u8,
    pub iff1: bool,
    pub iff2: bool,
    /// The interrupt mode: 0, 1 or 2.
    pub im: u8,
    /// Stopped by `HALT` until an interrupt.
    pub halted: bool,
    /// The last instruction was `EI`: no interrupt is taken until after
    /// the next one.
    pub ei: bool,
    /// The last instruction was `LD A,I` or `LD A,R`, whose parity flag
    /// an interrupt arriving just then spoils.
    pub p: bool,
    /// The flags, if the last instruction changed them, and 0 if not:
    /// `SCF` and `CCF` show it in two of theirs.
    pub q: u8,
}

fn parity(v: u8) -> u8 {
    if v.count_ones().is_multiple_of(2) { PV } else { 0 }
}

/// Sign, zero and the two undocumented flags, copies of bits 5 and 3.
fn szxy(v: u8) -> u8 {
    (v & (S | Y | X)) | if v == 0 { Z } else { 0 }
}

impl Cpu {
    /// As the chip is after its reset line: everything it clears, and the
    /// rest as it's usually found.
    pub fn new() -> Cpu {
        Cpu { a: 0xFF, f: 0xFF, sp: 0xFFFF, af_: 0xFFFF, bc_: 0xFFFF, de_: 0xFFFF, hl_: 0xFFFF, ix: 0xFFFF, iy: 0xFFFF, b: 0xFF, c: 0xFF, d: 0xFF, e: 0xFF, h: 0xFF, l: 0xFF, ..Cpu::default() }
    }

    /// The reset line: the program counter, the interrupt registers and
    /// the interrupt switches cleared. The other registers keep what they
    /// had.
    pub fn reset(&mut self) {
        self.pc = 0;
        self.i = 0;
        self.r = 0;
        self.iff1 = false;
        self.iff2 = false;
        self.im = 0;
        self.halted = false;
        self.ei = false;
        self.sp = 0xFFFF;
        self.a = 0xFF;
        self.f = 0xFF;
    }

    pub fn bc(&self) -> u16 {
        u16::from_be_bytes([self.b, self.c])
    }
    pub fn de(&self) -> u16 {
        u16::from_be_bytes([self.d, self.e])
    }
    pub fn hl(&self) -> u16 {
        u16::from_be_bytes([self.h, self.l])
    }
    pub fn af(&self) -> u16 {
        u16::from_be_bytes([self.a, self.f])
    }
    pub fn set_bc(&mut self, v: u16) {
        [self.b, self.c] = v.to_be_bytes();
    }
    pub fn set_de(&mut self, v: u16) {
        [self.d, self.e] = v.to_be_bytes();
    }
    pub fn set_hl(&mut self, v: u16) {
        [self.h, self.l] = v.to_be_bytes();
    }

    /// Set the flags as an instruction that works them out does.
    fn flags(&mut self, f: u8) {
        self.f = f;
        self.q = f;
    }

    fn ir(&self) -> u16 {
        u16::from_be_bytes([self.i, self.r])
    }

    fn bump_r(&mut self) {
        self.r = (self.r & 0x80) | (self.r.wrapping_add(1) & 0x7F);
    }

    fn fetch<B: Bus>(&mut self, bus: &mut B) -> u8 {
        let v = bus.fetch(self.pc, self.ir());
        self.pc = self.pc.wrapping_add(1);
        self.bump_r();
        v
    }

    fn next<B: Bus>(&mut self, bus: &mut B) -> u8 {
        let v = bus.read(self.pc);
        self.pc = self.pc.wrapping_add(1);
        v
    }

    fn next16<B: Bus>(&mut self, bus: &mut B) -> u16 {
        let lo = self.next(bus);
        let hi = self.next(bus);
        u16::from_be_bytes([hi, lo])
    }

    fn read16<B: Bus>(&mut self, bus: &mut B, addr: u16) -> u16 {
        let lo = bus.read(addr);
        let hi = bus.read(addr.wrapping_add(1));
        u16::from_be_bytes([hi, lo])
    }

    fn write16<B: Bus>(&mut self, bus: &mut B, addr: u16, v: u16) {
        bus.write(addr, v as u8);
        bus.write(addr.wrapping_add(1), (v >> 8) as u8);
    }

    fn push<B: Bus>(&mut self, bus: &mut B, v: u16) {
        self.sp = self.sp.wrapping_sub(1);
        bus.write(self.sp, (v >> 8) as u8);
        self.sp = self.sp.wrapping_sub(1);
        bus.write(self.sp, v as u8);
    }

    fn pop<B: Bus>(&mut self, bus: &mut B) -> u16 {
        let v = self.read16(bus, self.sp);
        self.sp = self.sp.wrapping_add(2);
        v
    }

    fn index(&self, m: Idx) -> u16 {
        match m {
            Idx::Hl => self.hl(),
            Idx::Ix => self.ix,
            Idx::Iy => self.iy,
        }
    }

    fn set_index(&mut self, m: Idx, v: u16) {
        match m {
            Idx::Hl => self.set_hl(v),
            Idx::Ix => self.ix = v,
            Idx::Iy => self.iy = v,
        }
    }

    /// One of the eight operands by its three bits, 6 excepted, which is
    /// memory. H and L are halves of IX or IY after a prefix.
    fn reg(&self, n: u8, m: Idx) -> u8 {
        match n {
            0 => self.b,
            1 => self.c,
            2 => self.d,
            3 => self.e,
            4 => (self.index(m) >> 8) as u8,
            5 => self.index(m) as u8,
            _ => self.a,
        }
    }

    fn set_reg(&mut self, n: u8, m: Idx, v: u8) {
        match n {
            0 => self.b = v,
            1 => self.c = v,
            2 => self.d = v,
            3 => self.e = v,
            4 => self.set_index(m, (self.index(m) & 0x00FF) | (v as u16) << 8),
            5 => self.set_index(m, (self.index(m) & 0xFF00) | v as u16),
            _ => self.a = v,
        }
    }

    /// Where `(HL)` is: HL itself, or IX or IY plus the byte that follows,
    /// which takes five T-states more to add.
    fn place<B: Bus>(&mut self, bus: &mut B, m: Idx) -> u16 {
        if m == Idx::Hl {
            return self.hl();
        }
        let addr = self.displaced(bus, m);
        bus.idle(5);
        addr
    }

    fn displaced<B: Bus>(&mut self, bus: &mut B, m: Idx) -> u16 {
        let d = self.next(bus) as i8;
        self.wz = self.index(m).wrapping_add(d as u16);
        self.wz
    }

    fn pair(&self, p: u8, m: Idx) -> u16 {
        match p {
            0 => self.bc(),
            1 => self.de(),
            2 => self.index(m),
            _ => self.sp,
        }
    }

    fn set_pair(&mut self, p: u8, m: Idx, v: u16) {
        match p {
            0 => self.set_bc(v),
            1 => self.set_de(v),
            2 => self.set_index(m, v),
            _ => self.sp = v,
        }
    }

    fn condition(&self, y: u8) -> bool {
        let flag = [Z, C, PV, S][(y >> 1) as usize];
        (self.f & flag != 0) == (y & 1 != 0)
    }

    // ----- arithmetic -----------------------------------------------------

    fn add(&mut self, v: u8, carry: bool) {
        let r = self.a as u16 + v as u16 + carry as u16;
        let out = r as u8;
        let f = szxy(out) | ((self.a ^ v ^ out) & H) | if (self.a ^ out) & (v ^ out) & 0x80 != 0 { PV } else { 0 } | (r >> 8) as u8;
        self.a = out;
        self.flags(f);
    }

    /// Subtract, and say the result: `CP` throws it away.
    fn sub(&mut self, v: u8, carry: bool) -> u8 {
        let r = (self.a as u16).wrapping_sub(v as u16).wrapping_sub(carry as u16);
        let out = r as u8;
        let f = szxy(out) | ((self.a ^ v ^ out) & H) | if (self.a ^ v) & (self.a ^ out) & 0x80 != 0 { PV } else { 0 } | N | ((r >> 8) as u8 & C);
        self.flags(f);
        out
    }

    fn alu(&mut self, y: u8, v: u8) {
        let carry = self.f & C != 0;
        match y {
            0 => self.add(v, false),
            1 => self.add(v, carry),
            2 => self.a = self.sub(v, false),
            3 => self.a = self.sub(v, carry),
            4 => {
                self.a &= v;
                self.flags(szxy(self.a) | H | parity(self.a));
            }
            5 => {
                self.a ^= v;
                self.flags(szxy(self.a) | parity(self.a));
            }
            6 => {
                self.a |= v;
                self.flags(szxy(self.a) | parity(self.a));
            }
            _ => {
                // CP: the two undocumented flags are the operand's.
                self.sub(v, false);
                self.flags((self.f & !(X | Y)) | (v & (X | Y)));
            }
        }
    }

    fn inc(&mut self, v: u8) -> u8 {
        let r = v.wrapping_add(1);
        self.flags((self.f & C) | szxy(r) | if v & 0x0F == 0x0F { H } else { 0 } | if v == 0x7F { PV } else { 0 });
        r
    }

    fn dec(&mut self, v: u8) -> u8 {
        let r = v.wrapping_sub(1);
        self.flags((self.f & C) | szxy(r) | N | if v & 0x0F == 0 { H } else { 0 } | if v == 0x80 { PV } else { 0 });
        r
    }

    fn add16(&mut self, a: u16, v: u16) -> u16 {
        let r = a as u32 + v as u32;
        self.wz = a.wrapping_add(1);
        let f = (self.f & (S | Z | PV)) | ((r >> 8) as u8 & (X | Y)) | (((a ^ v ^ r as u16) >> 8) as u8 & H) | (r >> 16) as u8;
        self.flags(f);
        r as u16
    }

    fn adc16(&mut self, v: u16) {
        let a = self.hl();
        let r = a as u32 + v as u32 + (self.f & C) as u32;
        let out = r as u16;
        self.wz = a.wrapping_add(1);
        let f = ((out >> 8) as u8 & (S | X | Y))
            | if out == 0 { Z } else { 0 }
            | (((a ^ v ^ out) >> 8) as u8 & H)
            | if (a ^ out) & (v ^ out) & 0x8000 != 0 { PV } else { 0 }
            | (r >> 16) as u8;
        self.set_hl(out);
        self.flags(f);
    }

    fn sbc16(&mut self, v: u16) {
        let a = self.hl();
        let r = (a as u32).wrapping_sub(v as u32).wrapping_sub((self.f & C) as u32);
        let out = r as u16;
        self.wz = a.wrapping_add(1);
        let f = ((out >> 8) as u8 & (S | X | Y))
            | if out == 0 { Z } else { 0 }
            | (((a ^ v ^ out) >> 8) as u8 & H)
            | if (a ^ v) & (a ^ out) & 0x8000 != 0 { PV } else { 0 }
            | N
            | ((r >> 16) as u8 & C);
        self.set_hl(out);
        self.flags(f);
    }

    /// The eight rotates and shifts of the `CB` page, by their three bits.
    fn shift(&mut self, y: u8, v: u8) -> u8 {
        let carry = self.f & C;
        let (r, c) = match y {
            0 => (v.rotate_left(1), v >> 7),
            1 => (v.rotate_right(1), v & 1),
            2 => (v << 1 | carry, v >> 7),
            3 => (v >> 1 | carry << 7, v & 1),
            4 => (v << 1, v >> 7),
            5 => (v >> 1 | (v & 0x80), v & 1),
            // Undocumented: a shift left that brings a one in.
            6 => (v << 1 | 1, v >> 7),
            _ => (v >> 1, v & 1),
        };
        self.flags(szxy(r) | parity(r) | c);
        r
    }

    /// `BIT`: its two undocumented flags come from `from`, the register
    /// tested or, for memory, half of an address.
    fn bit(&mut self, n: u8, v: u8, from: u8) {
        let set = v & (1 << n);
        self.flags((self.f & C) | H | (from & (X | Y)) | (set & S) | if set == 0 { Z | PV } else { 0 });
    }

    fn daa(&mut self) {
        let a = self.a;
        let mut adjust = 0;
        let mut carry = self.f & C;
        if self.f & H != 0 || a & 0x0F > 9 {
            adjust |= 0x06;
        }
        if carry != 0 || a > 0x99 {
            adjust |= 0x60;
            carry = C;
        }
        let (r, half) = if self.f & N != 0 { (a.wrapping_sub(adjust), self.f & H != 0 && a & 0x0F < 6) } else { (a.wrapping_add(adjust), a & 0x0F > 9) };
        self.a = r;
        self.flags(szxy(r) | parity(r) | (self.f & N) | carry | if half { H } else { 0 });
    }

    // ----- running --------------------------------------------------------

    /// Run one instruction, its prefixes with it.
    pub fn step<B: Bus>(&mut self, bus: &mut B) {
        let was = self.q;
        self.q = 0;
        self.ei = false;
        self.p = false;
        if self.halted {
            // It fetches the byte after the HALT over and over, and does
            // nothing with it.
            bus.fetch(self.pc, self.ir());
            self.bump_r();
            return;
        }
        let mut m = Idx::Hl;
        loop {
            let op = self.fetch(bus);
            match op {
                0xDD => m = Idx::Ix,
                0xFD => m = Idx::Iy,
                0xED => return self.extended(bus),
                0xCB => return self.bits(bus, m),
                // A prefix counts as an instruction that left the flags
                // alone, for what SCF and CCF make of them.
                _ => return self.main(bus, op, m, if m == Idx::Hl { was } else { 0 }),
            }
        }
    }

    fn main<B: Bus>(&mut self, bus: &mut B, op: u8, m: Idx, was: u8) {
        let (x, y, z) = (op >> 6, (op >> 3) & 7, op & 7);
        let (p, q) = (y >> 1, y & 1);
        match (x, z) {
            (1, _) if op == 0x76 => self.halted = true,
            (1, 6) => {
                let addr = self.place(bus, m);
                let v = bus.read(addr);
                self.set_reg(y, Idx::Hl, v);
            }
            (1, _) if y == 6 => {
                let addr = self.place(bus, m);
                bus.write(addr, self.reg(z, Idx::Hl));
            }
            (1, _) => self.set_reg(y, m, self.reg(z, m)),
            (2, 6) => {
                let addr = self.place(bus, m);
                let v = bus.read(addr);
                self.alu(y, v);
            }
            (2, _) => self.alu(y, self.reg(z, m)),
            (0, 0) => match y {
                0 => {}
                1 => {
                    let af = self.af();
                    [self.a, self.f] = self.af_.to_be_bytes();
                    self.af_ = af;
                }
                2 => {
                    bus.idle(1);
                    let d = self.next(bus) as i8;
                    self.b = self.b.wrapping_sub(1);
                    if self.b != 0 {
                        self.jump_by(bus, d);
                    }
                }
                _ => {
                    let d = self.next(bus) as i8;
                    if y == 3 || self.condition(y - 4) {
                        self.jump_by(bus, d);
                    }
                }
            },
            (0, 1) if q == 0 => {
                let v = self.next16(bus);
                self.set_pair(p, m, v);
            }
            (0, 1) => {
                bus.idle(7);
                let r = self.add16(self.index(m), self.pair(p, m));
                self.set_index(m, r);
            }
            (0, 2) => match (q, p) {
                (0, 0) | (0, 1) => {
                    let addr = if p == 0 { self.bc() } else { self.de() };
                    bus.write(addr, self.a);
                    self.wz = u16::from_be_bytes([self.a, addr.wrapping_add(1) as u8]);
                }
                (0, 2) => {
                    let addr = self.next16(bus);
                    self.write16(bus, addr, self.index(m));
                    self.wz = addr.wrapping_add(1);
                }
                (0, _) => {
                    let addr = self.next16(bus);
                    bus.write(addr, self.a);
                    self.wz = u16::from_be_bytes([self.a, addr.wrapping_add(1) as u8]);
                }
                (_, 0) | (_, 1) => {
                    let addr = if p == 0 { self.bc() } else { self.de() };
                    self.a = bus.read(addr);
                    self.wz = addr.wrapping_add(1);
                }
                (_, 2) => {
                    let addr = self.next16(bus);
                    let v = self.read16(bus, addr);
                    self.set_index(m, v);
                    self.wz = addr.wrapping_add(1);
                }
                _ => {
                    let addr = self.next16(bus);
                    self.a = bus.read(addr);
                    self.wz = addr.wrapping_add(1);
                }
            },
            (0, 3) => {
                bus.idle(2);
                let v = self.pair(p, m);
                self.set_pair(p, m, if q == 0 { v.wrapping_add(1) } else { v.wrapping_sub(1) });
            }
            (0, 4) | (0, 5) => {
                if y == 6 {
                    let addr = self.place(bus, m);
                    let v = bus.read(addr);
                    bus.idle(1);
                    let r = if z == 4 { self.inc(v) } else { self.dec(v) };
                    bus.write(addr, r);
                } else {
                    let v = self.reg(y, m);
                    let r = if z == 4 { self.inc(v) } else { self.dec(v) };
                    self.set_reg(y, m, r);
                }
            }
            (0, 6) => {
                if y == 6 {
                    // With an index, the byte to store is read while the
                    // address is added up.
                    let addr = if m == Idx::Hl { self.hl() } else { self.displaced(bus, m) };
                    let v = self.next(bus);
                    if m != Idx::Hl {
                        bus.idle(2);
                    }
                    bus.write(addr, v);
                } else {
                    let v = self.next(bus);
                    self.set_reg(y, m, v);
                }
            }
            (0, _) => match y {
                0 => {
                    self.a = self.a.rotate_left(1);
                    self.flags((self.f & (S | Z | PV)) | (self.a & (X | Y | C)));
                }
                1 => {
                    let c = self.a & 1;
                    self.a = self.a.rotate_right(1);
                    self.flags((self.f & (S | Z | PV)) | (self.a & (X | Y)) | c);
                }
                2 => {
                    let c = self.a >> 7;
                    self.a = self.a << 1 | (self.f & C);
                    self.flags((self.f & (S | Z | PV)) | (self.a & (X | Y)) | c);
                }
                3 => {
                    let c = self.a & 1;
                    self.a = self.a >> 1 | (self.f & C) << 7;
                    self.flags((self.f & (S | Z | PV)) | (self.a & (X | Y)) | c);
                }
                4 => self.daa(),
                5 => {
                    self.a = !self.a;
                    self.flags((self.f & (S | Z | PV | C)) | H | N | (self.a & (X | Y)));
                }
                // SCF and CCF: the two undocumented flags are A's, with the
                // old flags' own if the instruction before left them alone.
                6 => self.flags((self.f & (S | Z | PV)) | C | (((was ^ self.f) | self.a) & (X | Y))),
                _ => self.flags((self.f & (S | Z | PV)) | if self.f & C != 0 { H } else { C } | (((was ^ self.f) | self.a) & (X | Y))),
            },
            (_, 0) => {
                bus.idle(1);
                if self.condition(y) {
                    self.pc = self.pop(bus);
                    self.wz = self.pc;
                }
            }
            (_, 1) if q == 0 => {
                let v = self.pop(bus);
                match p {
                    3 => [self.a, self.f] = v.to_be_bytes(),
                    _ => self.set_pair(p, m, v),
                }
            }
            (_, 1) => match p {
                0 => {
                    self.pc = self.pop(bus);
                    self.wz = self.pc;
                }
                1 => {
                    let (bc, de, hl) = (self.bc(), self.de(), self.hl());
                    self.set_bc(self.bc_);
                    self.set_de(self.de_);
                    self.set_hl(self.hl_);
                    (self.bc_, self.de_, self.hl_) = (bc, de, hl);
                }
                2 => self.pc = self.index(m),
                _ => {
                    bus.idle(2);
                    self.sp = self.index(m);
                }
            },
            (_, 2) => {
                let addr = self.next16(bus);
                self.wz = addr;
                if self.condition(y) {
                    self.pc = addr;
                }
            }
            (_, 3) => match y {
                0 => {
                    self.pc = self.next16(bus);
                    self.wz = self.pc;
                }
                2 => {
                    let n = self.next(bus);
                    bus.output(u16::from_be_bytes([self.a, n]), self.a);
                    self.wz = u16::from_be_bytes([self.a, n.wrapping_add(1)]);
                }
                3 => {
                    let port = u16::from_be_bytes([self.a, self.next(bus)]);
                    self.a = bus.input(port);
                    self.wz = port.wrapping_add(1);
                }
                4 => {
                    let v = self.read16(bus, self.sp);
                    bus.idle(1);
                    let old = self.index(m);
                    bus.write(self.sp.wrapping_add(1), (old >> 8) as u8);
                    bus.write(self.sp, old as u8);
                    bus.idle(2);
                    self.set_index(m, v);
                    self.wz = v;
                }
                5 => {
                    let (de, hl) = (self.de(), self.hl());
                    self.set_de(hl);
                    self.set_hl(de);
                }
                6 => {
                    self.iff1 = false;
                    self.iff2 = false;
                }
                _ => {
                    self.iff1 = true;
                    self.iff2 = true;
                    self.ei = true;
                }
            },
            (_, 4) => {
                let addr = self.next16(bus);
                self.wz = addr;
                if self.condition(y) {
                    self.call(bus, addr);
                }
            }
            (_, 5) if q == 0 => {
                bus.idle(1);
                let v = if p == 3 { self.af() } else { self.pair(p, m) };
                self.push(bus, v);
            }
            (_, 5) => {
                // CALL: the prefixes that share its column never get here.
                let addr = self.next16(bus);
                self.wz = addr;
                self.call(bus, addr);
            }
            (_, 6) => {
                let v = self.next(bus);
                self.alu(y, v);
            }
            _ => {
                bus.idle(1);
                self.push(bus, self.pc);
                self.pc = (y as u16) * 8;
                self.wz = self.pc;
            }
        }
    }

    fn jump_by<B: Bus>(&mut self, bus: &mut B, d: i8) {
        bus.idle(5);
        self.pc = self.pc.wrapping_add(d as u16);
        self.wz = self.pc;
    }

    fn call<B: Bus>(&mut self, bus: &mut B, addr: u16) {
        bus.idle(1);
        self.push(bus, self.pc);
        self.pc = addr;
    }

    /// The `CB` page: rotates, shifts and single bits.
    fn bits<B: Bus>(&mut self, bus: &mut B, m: Idx) {
        if m == Idx::Hl {
            let op = self.fetch(bus);
            let (x, y, z) = (op >> 6, (op >> 3) & 7, op & 7);
            if z != 6 {
                let v = self.reg(z, Idx::Hl);
                match x {
                    0 => {
                        let r = self.shift(y, v);
                        self.set_reg(z, Idx::Hl, r);
                    }
                    1 => self.bit(y, v, v),
                    2 => self.set_reg(z, Idx::Hl, v & !(1 << y)),
                    _ => self.set_reg(z, Idx::Hl, v | 1 << y),
                }
                return;
            }
            let addr = self.hl();
            let v = bus.read(addr);
            bus.idle(1);
            match x {
                0 => {
                    let r = self.shift(y, v);
                    bus.write(addr, r);
                }
                1 => self.bit(y, v, (self.wz >> 8) as u8),
                2 => bus.write(addr, v & !(1 << y)),
                _ => bus.write(addr, v | 1 << y),
            }
            return;
        }
        // With an index the displacement comes before the instruction's
        // last byte, which is read as data, not fetched.
        let addr = self.displaced(bus, m);
        let op = self.next(bus);
        bus.idle(2);
        let (x, y, z) = (op >> 6, (op >> 3) & 7, op & 7);
        let v = bus.read(addr);
        bus.idle(1);
        let r = match x {
            0 => self.shift(y, v),
            1 => return self.bit(y, v, (addr >> 8) as u8),
            2 => v & !(1 << y),
            _ => v | 1 << y,
        };
        bus.write(addr, r);
        // Undocumented: the result goes to a register as well.
        if z != 6 {
            self.set_reg(z, Idx::Hl, r);
        }
    }

    /// The `ED` page.
    fn extended<B: Bus>(&mut self, bus: &mut B) {
        let op = self.fetch(bus);
        let (x, y, z) = (op >> 6, (op >> 3) & 7, op & 7);
        let (p, q) = (y >> 1, y & 1);
        if x == 2 && z <= 3 && y >= 4 {
            return self.block(bus, y, z);
        }
        if x != 1 {
            return;
        }
        match z {
            0 => {
                let v = bus.input(self.bc());
                self.wz = self.bc().wrapping_add(1);
                if y != 6 {
                    self.set_reg(y, Idx::Hl, v);
                }
                self.flags((self.f & C) | szxy(v) | parity(v));
            }
            1 => {
                // Undocumented: with no register it writes a zero.
                let v = if y == 6 { 0 } else { self.reg(y, Idx::Hl) };
                bus.output(self.bc(), v);
                self.wz = self.bc().wrapping_add(1);
            }
            2 => {
                bus.idle(7);
                let v = self.pair(p, Idx::Hl);
                if q == 0 { self.sbc16(v) } else { self.adc16(v) }
            }
            3 => {
                let addr = self.next16(bus);
                self.wz = addr.wrapping_add(1);
                if q == 0 {
                    self.write16(bus, addr, self.pair(p, Idx::Hl));
                } else {
                    let v = self.read16(bus, addr);
                    self.set_pair(p, Idx::Hl, v);
                }
            }
            4 => {
                let a = self.a;
                self.a = 0;
                self.a = self.sub(a, false);
            }
            5 => {
                // RETN, and RETI, which does the same.
                self.pc = self.pop(bus);
                self.wz = self.pc;
                self.iff1 = self.iff2;
            }
            6 => self.im = [0, 0, 1, 2][(y & 3) as usize],
            _ => match y {
                0 => {
                    bus.idle(1);
                    self.i = self.a;
                }
                1 => {
                    bus.idle(1);
                    self.r = self.a;
                }
                2 | 3 => {
                    bus.idle(1);
                    self.a = if y == 2 { self.i } else { self.r };
                    self.flags((self.f & C) | szxy(self.a) | if self.iff2 { PV } else { 0 });
                    self.p = true;
                }
                4 | 5 => {
                    let addr = self.hl();
                    let v = bus.read(addr);
                    bus.idle(4);
                    let r = if y == 4 { self.a << 4 | v >> 4 } else { v << 4 | (self.a & 0x0F) };
                    self.a = (self.a & 0xF0) | if y == 4 { v & 0x0F } else { v >> 4 };
                    bus.write(addr, r);
                    self.wz = addr.wrapping_add(1);
                    self.flags((self.f & C) | szxy(self.a) | parity(self.a));
                }
                _ => {}
            },
        }
    }

    /// The block instructions: `y` is 4 to 7 (forward, back, and each
    /// repeating), `z` which of the four (load, compare, in, out).
    fn block<B: Bus>(&mut self, bus: &mut B, y: u8, z: u8) {
        let step: u16 = if y & 1 == 0 { 1 } else { 0xFFFF };
        let repeats = y >= 6;
        let hl = self.hl();
        match z {
            0 => {
                let v = bus.read(hl);
                bus.write(self.de(), v);
                bus.idle(2);
                self.set_hl(hl.wrapping_add(step));
                self.set_de(self.de().wrapping_add(step));
                self.set_bc(self.bc().wrapping_sub(1));
                let n = v.wrapping_add(self.a);
                self.flags((self.f & (S | Z | C)) | (n & X) | ((n << 4) & Y) | if self.bc() != 0 { PV } else { 0 });
                if repeats && self.bc() != 0 {
                    self.again(bus);
                }
            }
            1 => {
                let v = bus.read(hl);
                bus.idle(5);
                let r = self.a.wrapping_sub(v);
                let half = (self.a ^ v ^ r) & H;
                let n = r.wrapping_sub(half >> 4);
                self.set_hl(hl.wrapping_add(step));
                self.set_bc(self.bc().wrapping_sub(1));
                self.wz = self.wz.wrapping_add(step);
                self.flags((self.f & C) | (r & S) | if r == 0 { Z } else { 0 } | half | (n & X) | ((n << 4) & Y) | N | if self.bc() != 0 { PV } else { 0 });
                if repeats && self.bc() != 0 && r != 0 {
                    self.again(bus);
                }
            }
            _ => {
                bus.idle(1);
                let (v, k);
                if z == 2 {
                    v = bus.input(self.bc());
                    self.wz = self.bc().wrapping_add(step);
                    self.b = self.b.wrapping_sub(1);
                    bus.write(hl, v);
                    k = v as u16 + self.c.wrapping_add(step as u8) as u16;
                    self.set_hl(hl.wrapping_add(step));
                } else {
                    v = bus.read(hl);
                    self.b = self.b.wrapping_sub(1);
                    bus.output(self.bc(), v);
                    self.set_hl(hl.wrapping_add(step));
                    self.wz = self.bc().wrapping_add(step);
                    k = v as u16 + self.l as u16;
                }
                let carry = if k > 0xFF { H | C } else { 0 };
                self.flags(szxy(self.b) | ((v >> 6) & N) | carry | parity((k as u8 & 7) ^ self.b));
                if repeats && self.b != 0 {
                    self.again(bus);
                    // A repeat spoils the parity and half-carry flags, by
                    // what is left to count.
                    let b = self.b;
                    let mut f = self.f;
                    if f & C != 0 {
                        f &= !H;
                        if v & 0x80 != 0 {
                            f ^= parity(b.wrapping_sub(1) & 7) ^ PV;
                            if b & 0x0F == 0 {
                                f |= H;
                            }
                        } else {
                            f ^= parity(b.wrapping_add(1) & 7) ^ PV;
                            if b & 0x0F == 0x0F {
                                f |= H;
                            }
                        }
                    } else {
                        f ^= parity(b & 7) ^ PV;
                    }
                    self.flags(f);
                }
            }
        }
    }

    /// A block instruction that hasn't finished runs again: the program
    /// counter goes back over it, and the two undocumented flags take
    /// bits of that address.
    fn again<B: Bus>(&mut self, bus: &mut B) {
        bus.idle(5);
        self.pc = self.pc.wrapping_sub(2);
        self.wz = self.pc.wrapping_add(1);
        self.flags((self.f & !(X | Y)) | ((self.pc >> 8) as u8 & (X | Y)));
    }

    // ----- interrupts -----------------------------------------------------

    /// The interrupt line is low: take it if the chip will, and say
    /// whether it did. Call between instructions. `data` is what the
    /// device asking puts on the bus (`0xFF` where nothing does), which
    /// mode 0 runs as an instruction and mode 2 uses as half an address.
    pub fn interrupt<B: Bus>(&mut self, bus: &mut B) -> bool {
        if !self.iff1 || self.ei {
            return false;
        }
        self.wake();
        self.iff1 = false;
        self.iff2 = false;
        // An interrupt right after LD A,I or LD A,R finds the parity flag
        // cleared, whatever the instruction set it to.
        if self.p {
            self.f &= !PV;
        }
        self.p = false;
        self.q = 0;
        let data = bus.acknowledge(self.ir());
        self.bump_r();
        match self.im {
            2 => {
                bus.idle(1);
                self.push(bus, self.pc);
                let vector = u16::from_be_bytes([self.i, data]);
                self.pc = self.read16(bus, vector);
            }
            // Mode 0 runs the byte it was given, which is a restart on
            // every machine here, as mode 1 always is.
            mode => {
                bus.idle(1);
                self.push(bus, self.pc);
                self.pc = if mode == 0 { (data & 0x38) as u16 } else { 0x38 };
            }
        }
        self.wz = self.pc;
        true
    }

    /// The other interrupt line fell, which nothing can switch off.
    pub fn nmi<B: Bus>(&mut self, bus: &mut B) {
        self.wake();
        self.iff1 = false;
        self.p = false;
        self.q = 0;
        self.ei = false;
        bus.fetch(self.pc, self.ir());
        self.bump_r();
        bus.idle(1);
        self.push(bus, self.pc);
        self.pc = 0x66;
        self.wz = self.pc;
    }

    /// A halted processor's program counter is already past the HALT.
    fn wake(&mut self) {
        self.halted = false;
    }
}

impl Cpu {
    pub fn save_state(&self, w: &mut StateWriter) {
        w.bytes(&[self.a, self.f, self.b, self.c, self.d, self.e, self.h, self.l, self.i, self.r, self.im, self.q]);
        for v in [self.af_, self.bc_, self.de_, self.hl_, self.ix, self.iy, self.sp, self.pc, self.wz] {
            w.u16(v);
        }
        for v in [self.iff1, self.iff2, self.halted, self.ei, self.p] {
            w.bool(v);
        }
    }

    pub fn load_state(r: &mut StateReader) -> Result<Cpu, StateError> {
        let mut cpu = Cpu::new();
        let mut bytes = [0; 12];
        r.bytes_into(&mut bytes)?;
        [cpu.a, cpu.f, cpu.b, cpu.c, cpu.d, cpu.e, cpu.h, cpu.l, cpu.i, cpu.r, cpu.im, cpu.q] = bytes;
        cpu.im = cpu.im.min(2);
        for v in [&mut cpu.af_, &mut cpu.bc_, &mut cpu.de_, &mut cpu.hl_, &mut cpu.ix, &mut cpu.iy, &mut cpu.sp, &mut cpu.pc, &mut cpu.wz] {
            *v = r.u16()?;
        }
        for v in [&mut cpu.iff1, &mut cpu.iff2, &mut cpu.halted, &mut cpu.ei, &mut cpu.p] {
            *v = r.bool()?;
        }
        Ok(cpu)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 64 KB of memory, a count of T-states, and the byte an interrupting
    /// device gives.
    struct Ram {
        bytes: Vec<u8>,
        t: u32,
        vector: u8,
    }

    impl Ram {
        fn with(program: &[u8]) -> Ram {
            let mut bytes = vec![0; 0x1_0000];
            bytes[..program.len()].copy_from_slice(program);
            Ram { bytes, t: 0, vector: 0xFF }
        }
    }

    impl Bus for Ram {
        fn fetch(&mut self, addr: u16, _: u16) -> u8 {
            self.t += 4;
            self.bytes[addr as usize]
        }
        fn read(&mut self, addr: u16) -> u8 {
            self.t += 3;
            self.bytes[addr as usize]
        }
        fn write(&mut self, addr: u16, value: u8) {
            self.t += 3;
            self.bytes[addr as usize] = value;
        }
        fn input(&mut self, _: u16) -> u8 {
            self.t += 4;
            0xFF
        }
        fn output(&mut self, _: u16, _: u8) {
            self.t += 4;
        }
        fn idle(&mut self, t: u32) {
            self.t += t;
        }
        fn acknowledge(&mut self, _: u16) -> u8 {
            self.t += 6;
            self.vector
        }
    }

    #[test]
    fn reset_starts_at_zero_with_interrupts_off() {
        let mut cpu = Cpu { pc: 0x1234, i: 9, r: 9, iff1: true, iff2: true, im: 2, halted: true, b: 7, ..Cpu::new() };
        cpu.reset();
        assert_eq!((cpu.pc, cpu.i, cpu.r, cpu.iff1, cpu.iff2, cpu.im, cpu.halted), (0, 0, 0, false, false, 0, false));
        // The registers a reset doesn't reach keep what they had.
        assert_eq!(cpu.b, 7);
    }

    #[test]
    fn mode_1_calls_38_in_thirteen_t_states() {
        let mut ram = Ram::with(&[0x00]);
        let mut cpu = Cpu { pc: 0x1234, sp: 0x8000, iff1: true, iff2: true, im: 1, ..Cpu::new() };
        assert!(cpu.interrupt(&mut ram));
        assert_eq!((cpu.pc, cpu.sp, ram.t), (0x38, 0x7FFE, 13));
        assert_eq!((ram.bytes[0x7FFF], ram.bytes[0x7FFE]), (0x12, 0x34));
        assert!(!cpu.iff1 && !cpu.iff2);
        // With interrupts off the line is ignored.
        assert!(!cpu.interrupt(&mut ram));
    }

    #[test]
    fn mode_2_takes_its_address_from_a_table() {
        let mut ram = Ram::with(&[]);
        ram.vector = 0x10;
        ram.bytes[0x4010] = 0xCD;
        ram.bytes[0x4011] = 0xAB;
        let mut cpu = Cpu { pc: 0x1234, sp: 0x8000, i: 0x40, iff1: true, im: 2, ..Cpu::new() };
        assert!(cpu.interrupt(&mut ram));
        assert_eq!((cpu.pc, ram.t), (0xABCD, 19));
    }

    #[test]
    fn mode_0_runs_the_restart_it_is_given() {
        let mut ram = Ram::with(&[]);
        ram.vector = 0xD7; // RST 10h
        let mut cpu = Cpu { pc: 0x1234, sp: 0x8000, iff1: true, im: 0, ..Cpu::new() };
        assert!(cpu.interrupt(&mut ram));
        assert_eq!((cpu.pc, ram.t), (0x10, 13));
    }

    #[test]
    fn ei_holds_interrupts_off_for_one_instruction() {
        // EI, NOP
        let mut ram = Ram::with(&[0xFB, 0x00]);
        let mut cpu = Cpu { sp: 0x8000, im: 1, ..Cpu::new() };
        cpu.pc = 0;
        cpu.step(&mut ram);
        assert!(cpu.iff1 && !cpu.interrupt(&mut ram), "not straight after EI");
        cpu.step(&mut ram);
        assert!(cpu.interrupt(&mut ram));
        // The return address is after the NOP.
        assert_eq!(ram.bytes[0x7FFE], 2);
    }

    #[test]
    fn halt_waits_for_an_interrupt_and_returns_after_itself() {
        // HALT, then something that must not run while halted.
        let mut ram = Ram::with(&[0x76, 0x3C]);
        let mut cpu = Cpu { sp: 0x8000, iff1: true, im: 1, ..Cpu::new() };
        cpu.pc = 0;
        cpu.a = 0;
        cpu.step(&mut ram);
        assert!(cpu.halted);
        let r = cpu.r;
        cpu.step(&mut ram);
        cpu.step(&mut ram);
        // Each wait is a fetch: four T-states, and the refresh counter moves.
        assert_eq!((cpu.a, cpu.pc, ram.t, cpu.r), (0, 1, 12, r + 2));
        assert!(cpu.interrupt(&mut ram));
        assert!(!cpu.halted);
        assert_eq!((ram.bytes[0x7FFF], ram.bytes[0x7FFE]), (0, 1));
    }

    #[test]
    fn the_other_interrupt_cant_be_switched_off() {
        let mut ram = Ram::with(&[]);
        let mut cpu = Cpu { pc: 0x1234, sp: 0x8000, iff1: false, iff2: true, ..Cpu::new() };
        cpu.nmi(&mut ram);
        assert_eq!((cpu.pc, ram.t), (0x66, 11));
        // It keeps the second switch, which RETN puts back.
        assert!(!cpu.iff1 && cpu.iff2);
        ram.bytes[0x66] = 0xED;
        ram.bytes[0x67] = 0x45;
        cpu.step(&mut ram);
        assert_eq!(cpu.pc, 0x1234);
        assert!(cpu.iff1);
    }

    #[test]
    fn an_interrupt_after_ld_a_i_clears_the_parity_flag() {
        // LD A,I
        let mut ram = Ram::with(&[0xED, 0x57]);
        let mut cpu = Cpu { sp: 0x8000, iff1: true, iff2: true, im: 1, i: 1, ..Cpu::new() };
        cpu.pc = 0;
        cpu.step(&mut ram);
        assert_ne!(cpu.f & PV, 0, "the flag is the second interrupt switch");
        assert!(cpu.interrupt(&mut ram));
        assert_eq!(cpu.f & PV, 0);
    }

    #[test]
    fn prefixes_in_a_row_use_the_last() {
        // DD FD 21 34 12: LD IY,1234h
        let mut ram = Ram::with(&[0xDD, 0xFD, 0x21, 0x34, 0x12]);
        let mut cpu = Cpu::new();
        cpu.pc = 0;
        cpu.ix = 0;
        cpu.step(&mut ram);
        assert_eq!((cpu.iy, cpu.ix, cpu.pc, ram.t), (0x1234, 0, 5, 18));
    }
}
