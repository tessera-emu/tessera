//! The Hitachi SH-2: the 32X has two, and the Saturn two more. Here is the
//! processor itself; the chip it came in, with its cache and timers, is
//! [`crate::sh7604`].
//!
//! Every instruction is here, with the exceptions they cause: the illegal
//! ones, TRAPA and the address error. Checked against SingleStepTests' SH-4
//! set for the instructions the two share (`crates/cpu/tests/sh2.rs`), which
//! come from another emulator and not from a chip. Those the SH-4 changed
//! (RTE, TRAPA, loading SR) and those the set leaves out (MAC.W and MAC.L)
//! are tested by hand below.
//!
//! An instruction takes the clock cycles Hitachi's table gives it, and
//! the [`Bus`] adds what memory takes. Two things that cost a cycle now and
//! then are not counted: using a register in the instruction right after
//! its load, and an instruction's memory access landing on a fetch.

use tessera_core::{StateError, StateReader, StateWriter};

/// What the processor reads and writes, by its whole 32-bit address. A
/// word's address is even and a long's a multiple of four: any other is an
/// address error and never gets here.
pub trait Bus {
    /// Whether such an address is an error: only the tests, whose addresses
    /// are drawn at random, have it otherwise.
    const ALIGNED: bool = true;

    fn fetch(&mut self, addr: u32) -> u16;
    fn read8(&mut self, addr: u32) -> u8;
    fn read16(&mut self, addr: u32) -> u16;
    fn read32(&mut self, addr: u32) -> u32;
    fn write8(&mut self, addr: u32, value: u8);
    fn write16(&mut self, addr: u32, value: u16);
    fn write32(&mut self, addr: u32, value: u32);
    /// TAS's read, which goes to memory whatever the cache holds.
    fn read8_locked(&mut self, addr: u32) -> u8 {
        self.read8(addr)
    }
}

const T: u32 = 1;
const S: u32 = 1 << 1;
const Q: u32 = 1 << 8;
const M: u32 = 1 << 9;
/// The bits SR has: M, Q, the interrupt mask, S and T.
const SR_BITS: u32 = 0x3F3;

const ILLEGAL: u32 = 4;
const ILLEGAL_SLOT: u32 = 6;
const ADDRESS_ERROR: u32 = 9;
const DMA_ADDRESS_ERROR: u32 = 10;

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Cpu {
    pub r: [u32; 16],
    /// The next instruction's address, and the one's after it: a delayed
    /// branch only changes the second.
    pub pc: u32,
    pub next: u32,
    pub sr: u32,
    pub gbr: u32,
    pub vbr: u32,
    pub mach: u32,
    pub macl: u32,
    pub pr: u32,
    /// SLEEP ran: nothing happens until an interrupt.
    pub asleep: bool,
    /// The next instruction is in a delayed branch's slot.
    pub delay: bool,
    /// No interrupt is taken before the next instruction.
    pub hold: bool,
    /// The address error to take before the next instruction, by its
    /// vector; 0 for none.
    pub fault: u8,
}

/// The low byte of an instruction, with its sign.
fn sign8(v: u16) -> u32 {
    v as u8 as i8 as u32
}

impl Cpu {
    /// Start as after a reset, which puts the first two longs of memory in
    /// PC and the stack pointer.
    pub fn reset(&mut self, bus: &mut impl Bus) {
        *self = Cpu { sr: 0xF0, r: self.r, ..Cpu::default() };
        self.jump(bus.read32(0));
        self.r[15] = bus.read32(4);
    }

    /// Whether an interrupt of `level` would be taken now.
    pub fn accepts(&self, level: u8) -> bool {
        u32::from(level) > self.sr >> 4 & 15 && !self.delay && !self.hold && self.fault == 0
    }

    /// Take an interrupt, and return the cycles it took.
    pub fn interrupt(&mut self, bus: &mut impl Bus, level: u8, vector: u8) -> u32 {
        self.asleep = false;
        self.exception(bus, u32::from(vector), self.pc);
        self.sr = self.sr & !0xF0 | u32::from(level.min(15)) << 4;
        8
    }

    /// The DMA was given an address that isn't a multiple of its unit.
    pub fn dma_address_error(&mut self) {
        self.fault = DMA_ADDRESS_ERROR as u8;
    }

    /// Run one instruction, and return the cycles it took without what
    /// memory added.
    #[inline]
    pub fn step<B: Bus>(&mut self, bus: &mut B) -> u32 {
        if self.fault != 0 && !self.delay && !self.hold {
            self.asleep = false;
            self.exception(bus, u32::from(self.fault), self.pc);
            return 8;
        }
        if self.asleep {
            return 1;
        }
        let at = self.pc;
        let slot = std::mem::take(&mut self.delay);
        self.hold = false;
        self.pc = self.next;
        self.next = self.pc.wrapping_add(2);
        if B::ALIGNED && at & 1 != 0 {
            self.exception(bus, ADDRESS_ERROR, at);
            return 8;
        }
        let op = bus.fetch(at);
        self.execute(bus, op, at, slot)
    }

    /// Go on at `to`.
    pub fn jump(&mut self, to: u32) {
        self.pc = to;
        self.next = to.wrapping_add(2);
        self.delay = false;
    }

    /// The stack takes SR and `pc`, and the vector's address says where to
    /// go on. An address error in here is not another exception.
    fn exception(&mut self, bus: &mut impl Bus, vector: u32, pc: u32) {
        self.fault = 0;
        self.r[15] = self.r[15].wrapping_sub(4);
        bus.write32(self.r[15] & !3, self.sr);
        self.r[15] = self.r[15].wrapping_sub(4);
        bus.write32(self.r[15] & !3, pc);
        self.jump(bus.read32(self.vbr.wrapping_add(vector * 4) & !3));
    }

    /// An instruction the chip doesn't have, or a branch in a branch's slot
    /// (`self.pc` is then where the first one goes).
    #[cold]
    fn illegal(&mut self, bus: &mut impl Bus, at: u32, slot: bool) -> u32 {
        let (vector, pc) = if slot { (ILLEGAL_SLOT, self.pc) } else { (ILLEGAL, at) };
        self.exception(bus, vector, pc);
        8
    }

    fn t(&self) -> bool {
        self.sr & T != 0
    }

    fn set_t(&mut self, t: bool) {
        self.sr = self.sr & !T | t as u32;
    }

    fn read16<B: Bus>(&mut self, bus: &mut B, addr: u32) -> u16 {
        if B::ALIGNED && addr & 1 != 0 {
            self.fault = ADDRESS_ERROR as u8;
            return 0;
        }
        bus.read16(addr)
    }

    fn read32<B: Bus>(&mut self, bus: &mut B, addr: u32) -> u32 {
        if B::ALIGNED && addr & 3 != 0 {
            self.fault = ADDRESS_ERROR as u8;
            return 0;
        }
        bus.read32(addr)
    }

    fn write16<B: Bus>(&mut self, bus: &mut B, addr: u32, value: u32) {
        if B::ALIGNED && addr & 1 != 0 {
            self.fault = ADDRESS_ERROR as u8;
            return;
        }
        bus.write16(addr, value as u16);
    }

    fn write32<B: Bus>(&mut self, bus: &mut B, addr: u32, value: u32) {
        if B::ALIGNED && addr & 3 != 0 {
            self.fault = ADDRESS_ERROR as u8;
            return;
        }
        bus.write32(addr, value);
    }

    /// Push `value` with the stack register `n`.
    fn push(&mut self, bus: &mut impl Bus, n: usize, value: u32) {
        self.r[n] = self.r[n].wrapping_sub(4);
        self.write32(bus, self.r[n], value);
    }

    fn pop(&mut self, bus: &mut impl Bus, n: usize) -> u32 {
        let v = self.read32(bus, self.r[n]);
        self.r[n] = self.r[n].wrapping_add(4);
        v
    }

    fn mac(&self) -> i64 {
        (u64::from(self.mach) << 32 | u64::from(self.macl)) as i64
    }

    fn set_mac(&mut self, v: i64) {
        self.mach = (v >> 32) as u32;
        self.macl = v as u32;
    }

    fn div1(&mut self, n: usize, m: usize) {
        let (old_q, neg) = (self.sr & Q != 0, self.sr & M != 0);
        let out = self.r[n] >> 31 != 0;
        self.r[n] = self.r[n] << 1 | self.sr & T;
        let by = self.r[m];
        let (v, carry) = if old_q == neg { self.r[n].overflowing_sub(by) } else { self.r[n].overflowing_add(by) };
        self.r[n] = v;
        let q = out ^ carry ^ neg;
        self.sr = self.sr & !(Q | T) | if q { Q } else { 0 } | (q == neg) as u32;
    }

    fn mac_l(&mut self, bus: &mut impl Bus, n: usize, m: usize) {
        let a = self.pop(bus, n) as i32;
        let b = self.pop(bus, m) as i32;
        let product = i64::from(a) * i64::from(b);
        if self.sr & S != 0 {
            // It stops at 48 bits.
            self.set_mac(self.mac().saturating_add(product).clamp(-(1 << 47), (1 << 47) - 1));
        } else {
            self.set_mac(self.mac().wrapping_add(product));
        }
    }

    fn mac_w(&mut self, bus: &mut impl Bus, n: usize, m: usize) {
        let a = self.read16(bus, self.r[n]) as i16;
        self.r[n] = self.r[n].wrapping_add(2);
        let b = self.read16(bus, self.r[m]) as i16;
        self.r[m] = self.r[m].wrapping_add(2);
        let product = i32::from(a) * i32::from(b);
        if self.sr & S != 0 {
            // It stops at 32 bits, and MACH only says that it did, as
            // Mednafen has it.
            let (sum, over) = (self.macl as i32).overflowing_add(product);
            self.macl = if !over { sum as u32 } else { i32::MAX as u32 ^ (product >> 31) as u32 };
            self.mach |= over as u32;
        } else {
            self.set_mac(self.mac().wrapping_add(i64::from(product)));
        }
    }

    #[inline(always)]
    fn execute<B: Bus>(&mut self, bus: &mut B, op: u16, at: u32, slot: bool) -> u32 {
        let n = (op >> 8 & 15) as usize;
        let m = (op >> 4 & 15) as usize;
        let low = u32::from(op & 15);
        let byte = u32::from(op & 0xFF);
        // What the instruction reads as PC: four past itself, or two past
        // where the branch goes when it's in a slot.
        let pc = self.pc.wrapping_add(2);

        /// A branch, which can't be in another's slot.
        macro_rules! branch {
            ($to:expr, $cycles:expr) => {{
                if slot {
                    return self.illegal(bus, at, slot);
                }
                self.next = $to;
                self.delay = true;
                $cycles
            }};
        }

        match op >> 12 {
            0x0 => match low {
                0x2 if m < 3 => {
                    self.r[n] = [self.sr, self.gbr, self.vbr][m];
                    self.hold = true;
                    1
                }
                0x3 if m == 0 => {
                    let to = self.r[n].wrapping_add(pc);
                    if !slot {
                        self.pr = pc;
                    }
                    branch!(to, 2)
                }
                0x3 if m == 2 => branch!(self.r[n].wrapping_add(pc), 2),
                0x4 => {
                    bus.write8(self.r[n].wrapping_add(self.r[0]), self.r[m] as u8);
                    1
                }
                0x5 => {
                    self.write16(bus, self.r[n].wrapping_add(self.r[0]), self.r[m]);
                    1
                }
                0x6 => {
                    self.write32(bus, self.r[n].wrapping_add(self.r[0]), self.r[m]);
                    1
                }
                0x7 => {
                    self.macl = self.r[n].wrapping_mul(self.r[m]);
                    2
                }
                0x8 if op == 0x0008 => {
                    self.set_t(false);
                    1
                }
                0x8 if op == 0x0018 => {
                    self.set_t(true);
                    1
                }
                0x8 if op == 0x0028 => {
                    self.set_mac(0);
                    1
                }
                0x9 if op == 0x0009 => 1,
                0x9 if op == 0x0019 => {
                    self.sr &= !(M | Q | T);
                    1
                }
                0x9 if m == 2 => {
                    self.r[n] = self.sr & T;
                    1
                }
                0xA if m < 3 => {
                    self.r[n] = [self.mach, self.macl, self.pr][m];
                    self.hold = true;
                    1
                }
                0xB if op == 0x000B => branch!(self.pr, 2),
                0xB if op == 0x001B => {
                    self.asleep = true;
                    3
                }
                0xB if op == 0x002B => {
                    if slot {
                        return self.illegal(bus, at, slot);
                    }
                    let to = self.pop(bus, 15);
                    self.sr = self.pop(bus, 15) & SR_BITS;
                    branch!(to, 4)
                }
                0xC => {
                    self.r[n] = bus.read8(self.r[m].wrapping_add(self.r[0])) as i8 as u32;
                    1
                }
                0xD => {
                    self.r[n] = self.read16(bus, self.r[m].wrapping_add(self.r[0])) as i16 as u32;
                    1
                }
                0xE => {
                    self.r[n] = self.read32(bus, self.r[m].wrapping_add(self.r[0]));
                    1
                }
                0xF => {
                    self.mac_l(bus, n, m);
                    3
                }
                _ => self.illegal(bus, at, slot),
            },
            0x1 => {
                self.write32(bus, self.r[n].wrapping_add(low * 4), self.r[m]);
                1
            }
            0x2 => {
                let (a, b) = (self.r[n], self.r[m]);
                match low {
                    0x0 => bus.write8(a, b as u8),
                    0x1 => self.write16(bus, a, b),
                    0x2 => self.write32(bus, a, b),
                    0x4 => {
                        self.r[n] = a.wrapping_sub(1);
                        bus.write8(self.r[n], b as u8);
                    }
                    0x5 => {
                        self.r[n] = a.wrapping_sub(2);
                        self.write16(bus, self.r[n], b);
                    }
                    0x6 => self.push(bus, n, b),
                    0x7 => {
                        let (q, neg) = (a >> 31, b >> 31);
                        self.sr = self.sr & !(M | Q | T) | neg << 9 | q << 8 | (q ^ neg);
                    }
                    0x8 => self.set_t(a & b == 0),
                    0x9 => self.r[n] = a & b,
                    0xA => self.r[n] = a ^ b,
                    0xB => self.r[n] = a | b,
                    0xC => self.set_t((a ^ b).to_be_bytes().contains(&0)),
                    0xD => self.r[n] = b << 16 | a >> 16,
                    0xE => self.macl = (a & 0xFFFF) * (b & 0xFFFF),
                    0xF => self.macl = (i32::from(a as i16) * i32::from(b as i16)) as u32,
                    _ => return self.illegal(bus, at, slot),
                }
                1
            }
            0x3 => {
                let (a, b) = (self.r[n], self.r[m]);
                match low {
                    0x0 => self.set_t(a == b),
                    0x2 => self.set_t(a >= b),
                    0x3 => self.set_t(a as i32 >= b as i32),
                    0x4 => self.div1(n, m),
                    0x5 => {
                        self.set_mac((u64::from(a) * u64::from(b)) as i64);
                        return 2;
                    }
                    0x6 => self.set_t(a > b),
                    0x7 => self.set_t(a as i32 > b as i32),
                    0x8 => self.r[n] = a.wrapping_sub(b),
                    0xA => {
                        let (v, c) = a.overflowing_sub(b);
                        let (v, d) = v.overflowing_sub(self.sr & T);
                        self.r[n] = v;
                        self.set_t(c | d);
                    }
                    0xB => {
                        let (v, over) = (a as i32).overflowing_sub(b as i32);
                        self.r[n] = v as u32;
                        self.set_t(over);
                    }
                    0xC => self.r[n] = a.wrapping_add(b),
                    0xD => {
                        self.set_mac(i64::from(a as i32) * i64::from(b as i32));
                        return 2;
                    }
                    0xE => {
                        let (v, c) = a.overflowing_add(b);
                        let (v, d) = v.overflowing_add(self.sr & T);
                        self.r[n] = v;
                        self.set_t(c | d);
                    }
                    0xF => {
                        let (v, over) = (a as i32).overflowing_add(b as i32);
                        self.r[n] = v as u32;
                        self.set_t(over);
                    }
                    _ => return self.illegal(bus, at, slot),
                }
                1
            }
            0x4 => {
                let a = self.r[n];
                match op & 0xFF {
                    // SHLL, SHAL
                    0x00 | 0x20 => {
                        self.r[n] = a << 1;
                        self.set_t(a >> 31 != 0);
                    }
                    0x01 => {
                        self.r[n] = a >> 1;
                        self.set_t(a & 1 != 0);
                    }
                    0x21 => {
                        self.r[n] = (a as i32 >> 1) as u32;
                        self.set_t(a & 1 != 0);
                    }
                    0x04 => {
                        self.r[n] = a.rotate_left(1);
                        self.set_t(a >> 31 != 0);
                    }
                    0x05 => {
                        self.r[n] = a.rotate_right(1);
                        self.set_t(a & 1 != 0);
                    }
                    0x24 => {
                        self.r[n] = a << 1 | self.sr & T;
                        self.set_t(a >> 31 != 0);
                    }
                    0x25 => {
                        self.r[n] = a >> 1 | (self.sr & T) << 31;
                        self.set_t(a & 1 != 0);
                    }
                    0x08 => self.r[n] = a << 2,
                    0x18 => self.r[n] = a << 8,
                    0x28 => self.r[n] = a << 16,
                    0x09 => self.r[n] = a >> 2,
                    0x19 => self.r[n] = a >> 8,
                    0x29 => self.r[n] = a >> 16,
                    0x10 => {
                        self.r[n] = a.wrapping_sub(1);
                        self.set_t(a == 1);
                    }
                    0x11 => self.set_t(a as i32 >= 0),
                    0x15 => self.set_t(a as i32 > 0),
                    0x1B => {
                        let v = bus.read8_locked(a);
                        self.set_t(v == 0);
                        bus.write8(a, v | 0x80);
                        return 4;
                    }
                    0x0B => {
                        if !slot {
                            self.pr = pc;
                        }
                        return branch!(a, 2);
                    }
                    0x2B => return branch!(a, 2),
                    0x02 | 0x12 | 0x22 => {
                        self.push(bus, n, [self.mach, self.macl, self.pr][m]);
                        self.hold = true;
                    }
                    0x03 | 0x13 | 0x23 => {
                        self.push(bus, n, [self.sr, self.gbr, self.vbr][m]);
                        self.hold = true;
                        return 2;
                    }
                    0x06 => {
                        self.mach = self.pop(bus, n);
                        self.hold = true;
                    }
                    0x16 => {
                        self.macl = self.pop(bus, n);
                        self.hold = true;
                    }
                    0x26 => {
                        self.pr = self.pop(bus, n);
                        self.hold = true;
                    }
                    0x07 => {
                        self.sr = self.pop(bus, n) & SR_BITS;
                        self.hold = true;
                        return 3;
                    }
                    0x17 => {
                        self.gbr = self.pop(bus, n);
                        self.hold = true;
                        return 3;
                    }
                    0x27 => {
                        self.vbr = self.pop(bus, n);
                        self.hold = true;
                        return 3;
                    }
                    0x0A => {
                        self.mach = a;
                        self.hold = true;
                    }
                    0x1A => {
                        self.macl = a;
                        self.hold = true;
                    }
                    0x2A => {
                        self.pr = a;
                        self.hold = true;
                    }
                    0x0E => {
                        self.sr = a & SR_BITS;
                        self.hold = true;
                    }
                    0x1E => {
                        self.gbr = a;
                        self.hold = true;
                    }
                    0x2E => {
                        self.vbr = a;
                        self.hold = true;
                    }
                    _ if low == 0xF => {
                        self.mac_w(bus, n, m);
                        return 3;
                    }
                    _ => return self.illegal(bus, at, slot),
                }
                1
            }
            0x5 => {
                self.r[n] = self.read32(bus, self.r[m].wrapping_add(low * 4));
                1
            }
            0x6 => {
                let b = self.r[m];
                self.r[n] = match low {
                    0x0 => bus.read8(b) as i8 as u32,
                    0x1 => self.read16(bus, b) as i16 as u32,
                    0x2 => self.read32(bus, b),
                    0x3 => b,
                    0x4 => {
                        self.r[m] = b.wrapping_add(1);
                        bus.read8(b) as i8 as u32
                    }
                    0x5 => {
                        self.r[m] = b.wrapping_add(2);
                        self.read16(bus, b) as i16 as u32
                    }
                    0x6 => self.pop(bus, m),
                    0x7 => !b,
                    0x8 => b & 0xFFFF_0000 | u32::from((b as u16).swap_bytes()),
                    0x9 => b.rotate_left(16),
                    0xA => {
                        let (v, c) = 0u32.overflowing_sub(b);
                        let (v, d) = v.overflowing_sub(self.sr & T);
                        self.set_t(c | d);
                        v
                    }
                    0xB => b.wrapping_neg(),
                    0xC => b & 0xFF,
                    0xD => b & 0xFFFF,
                    0xE => b as i8 as u32,
                    _ => b as i16 as u32,
                };
                1
            }
            0x7 => {
                self.r[n] = self.r[n].wrapping_add(sign8(op));
                1
            }
            0x8 => match n {
                0x0 => {
                    bus.write8(self.r[m].wrapping_add(low), self.r[0] as u8);
                    1
                }
                0x1 => {
                    self.write16(bus, self.r[m].wrapping_add(low * 2), self.r[0]);
                    1
                }
                0x4 => {
                    self.r[0] = bus.read8(self.r[m].wrapping_add(low)) as i8 as u32;
                    1
                }
                0x5 => {
                    self.r[0] = self.read16(bus, self.r[m].wrapping_add(low * 2)) as i16 as u32;
                    1
                }
                0x8 => {
                    self.set_t(self.r[0] == sign8(op));
                    1
                }
                // BT, BF and the two with a slot.
                0x9 | 0xB | 0xD | 0xF => {
                    if slot {
                        return self.illegal(bus, at, slot);
                    }
                    if self.t() != matches!(n, 0x9 | 0xD) {
                        return 1;
                    }
                    let to = pc.wrapping_add(sign8(op) << 1);
                    if n & 4 == 0 {
                        self.jump(to);
                        3
                    } else {
                        branch!(to, 2)
                    }
                }
                _ => self.illegal(bus, at, slot),
            },
            0x9 => {
                self.r[n] = self.read16(bus, pc.wrapping_add(byte * 2)) as i16 as u32;
                1
            }
            // BRA, BSR
            0xA | 0xB => {
                let to = pc.wrapping_add(((i32::from(op) << 20) >> 19) as u32);
                if op >> 12 == 0xB && !slot {
                    self.pr = pc;
                }
                branch!(to, 2)
            }
            0xC => {
                let at_gbr = self.gbr.wrapping_add(self.r[0]);
                match n {
                    0x0 => bus.write8(self.gbr.wrapping_add(byte), self.r[0] as u8),
                    0x1 => self.write16(bus, self.gbr.wrapping_add(byte * 2), self.r[0]),
                    0x2 => self.write32(bus, self.gbr.wrapping_add(byte * 4), self.r[0]),
                    0x3 => {
                        if slot {
                            return self.illegal(bus, at, slot);
                        }
                        self.exception(bus, byte, self.pc);
                        return 8;
                    }
                    0x4 => self.r[0] = bus.read8(self.gbr.wrapping_add(byte)) as i8 as u32,
                    0x5 => self.r[0] = self.read16(bus, self.gbr.wrapping_add(byte * 2)) as i16 as u32,
                    0x6 => self.r[0] = self.read32(bus, self.gbr.wrapping_add(byte * 4)),
                    0x7 => self.r[0] = (pc & !3).wrapping_add(byte * 4),
                    0x8 => self.set_t(self.r[0] & byte == 0),
                    0x9 => self.r[0] &= byte,
                    0xA => self.r[0] ^= byte,
                    0xB => self.r[0] |= byte,
                    0xC => {
                        let v = bus.read8(at_gbr);
                        self.set_t(v & byte as u8 == 0);
                        return 3;
                    }
                    _ => {
                        let v = bus.read8(at_gbr);
                        let v = match n {
                            0xD => v & byte as u8,
                            0xE => v ^ byte as u8,
                            _ => v | byte as u8,
                        };
                        bus.write8(at_gbr, v);
                        return 3;
                    }
                }
                1
            }
            0xD => {
                self.r[n] = self.read32(bus, (pc & !3).wrapping_add(byte * 4));
                1
            }
            0xE => {
                self.r[n] = sign8(op);
                1
            }
            _ => self.illegal(bus, at, slot),
        }
    }

    pub fn save_state(&self, w: &mut StateWriter) {
        for v in self.r {
            w.u32(v);
        }
        for v in [self.pc, self.next, self.sr, self.gbr, self.vbr, self.mach, self.macl, self.pr] {
            w.u32(v);
        }
        for v in [self.asleep, self.delay, self.hold] {
            w.bool(v);
        }
        w.u8(self.fault);
    }

    pub fn load_state(&mut self, r: &mut StateReader) -> Result<(), StateError> {
        for v in &mut self.r {
            *v = r.u32()?;
        }
        for v in [&mut self.pc, &mut self.next, &mut self.sr, &mut self.gbr, &mut self.vbr, &mut self.mach, &mut self.macl, &mut self.pr] {
            *v = r.u32()?;
        }
        for v in [&mut self.asleep, &mut self.delay, &mut self.hold] {
            *v = r.bool()?;
        }
        self.fault = r.u8()?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 64 KB of memory, all the way up.
    struct Ram(Vec<u8>);

    impl Bus for Ram {
        fn fetch(&mut self, addr: u32) -> u16 {
            self.read16(addr)
        }
        fn read8(&mut self, addr: u32) -> u8 {
            self.0[addr as u16 as usize]
        }
        fn read16(&mut self, addr: u32) -> u16 {
            u16::from_be_bytes([self.read8(addr), self.read8(addr + 1)])
        }
        fn read32(&mut self, addr: u32) -> u32 {
            u32::from(self.read16(addr)) << 16 | u32::from(self.read16(addr + 2))
        }
        fn write8(&mut self, addr: u32, value: u8) {
            self.0[addr as u16 as usize] = value;
        }
        fn write16(&mut self, addr: u32, value: u16) {
            self.write8(addr, (value >> 8) as u8);
            self.write8(addr + 1, value as u8);
        }
        fn write32(&mut self, addr: u32, value: u32) {
            self.write16(addr, (value >> 16) as u16);
            self.write16(addr + 2, value as u16);
        }
    }

    /// `code` at 0x1000 and the stack at 0x8000, with vector v's routine
    /// at 0x2000 + 16v.
    fn start(code: &[u16]) -> (Cpu, Ram) {
        let mut ram = Ram(vec![0; 0x1_0000]);
        for v in 0..256 {
            ram.write32(v * 4, 0x2000 + v * 16);
        }
        ram.write32(0, 0x1000);
        ram.write32(4, 0x8000);
        for (i, &op) in code.iter().enumerate() {
            ram.write16(0x1000 + i as u32 * 2, op);
        }
        let mut cpu = Cpu::default();
        cpu.reset(&mut ram);
        assert_eq!((cpu.pc, cpu.r[15], cpu.sr), (0x1000, 0x8000, 0xF0));
        (cpu, ram)
    }

    fn stacked(cpu: &Cpu, ram: &mut Ram) -> (u32, u32) {
        (ram.read32(cpu.r[15]), ram.read32(cpu.r[15] + 4))
    }

    #[test]
    fn multiply_and_add_with_and_without_a_limit() {
        // MAC.W @R1+,@R2+ and MAC.L @R1+,@R2+
        for (op, s, mac, a, b, want) in [
            (0x421Fu16, false, 5i64, -3i32, 7i32, -16i64),
            (0x421F, false, 0xFFFF_FFFF, 1, 1, 0x1_0000_0000),
            // With the limit, MACH's lowest bit says it was reached.
            (0x421F, true, 0x12_7FFF_0000, 0x10, 0x10, 0x12_7FFF_0100),
            (0x421F, true, 0x12_7FFF_FFF0, 0x100, 0x100, 0x13_7FFF_FFFF),
            (0x421F, true, 0x8000_0010, -0x100, 0x100, 0x1_8000_0000),
            (0x021F, false, -1, 0x4000_0000, 4, 0xFFFF_FFFF),
            (0x021F, true, (1 << 47) - 10, 0x1000, 0x1000, (1 << 47) - 1),
            (0x021F, true, -(1 << 47) + 10, -0x1000, 0x1000, -(1 << 47)),
            (0x021F, true, 7, -2, 3, 1),
        ] {
            let (mut cpu, mut ram) = start(&[op]);
            if op >> 12 == 4 {
                ram.write16(0x3000, a as u16);
                ram.write16(0x4000, b as u16);
            } else {
                ram.write32(0x3000, a as u32);
                ram.write32(0x4000, b as u32);
            }
            (cpu.r[1], cpu.r[2]) = (0x3000, 0x4000);
            cpu.sr |= if s { S } else { 0 };
            cpu.set_mac(mac);
            assert_eq!(cpu.step(&mut ram), 3);
            assert_eq!(cpu.mac(), want, "{op:04X} {s} {mac:X}");
            let size = if op >> 12 == 4 { 2 } else { 4 };
            assert_eq!((cpu.r[1], cpu.r[2]), (0x3000 + size, 0x4000 + size));
        }
        // The same register for both: two numbers in a row.
        let (mut cpu, mut ram) = start(&[0x011F]);
        cpu.r[1] = 0x3000;
        ram.write32(0x3000, 6);
        ram.write32(0x3004, 7);
        cpu.step(&mut ram);
        assert_eq!((cpu.mac(), cpu.r[1]), (42, 0x3008));
    }

    #[test]
    fn a_trap_and_back() {
        // TRAPA #$21; at its routine RTE with ADD #1,R0 in the slot.
        let (mut cpu, mut ram) = start(&[0xC321, 0x7010]);
        ram.write16(0x2210, 0x002B);
        ram.write16(0x2212, 0x7001);
        cpu.sr = 0x3F3;
        assert_eq!(cpu.step(&mut ram), 8);
        assert_eq!((cpu.pc, cpu.sr, stacked(&cpu, &mut ram)), (0x2210, 0x3F3, (0x1002, 0x3F3)));
        // Bits SR doesn't have stay clear.
        ram.write32(cpu.r[15] + 4, 0xFFFF_FF0F);
        assert_eq!(cpu.step(&mut ram), 4);
        assert!(!cpu.accepts(15));
        cpu.step(&mut ram);
        assert_eq!((cpu.pc, cpu.sr, cpu.r[0], cpu.r[15]), (0x1002, 0x303, 1, 0x8000));
        assert!(cpu.accepts(1) && !cpu.accepts(0));
    }

    #[test]
    fn interrupts_wait_for_the_slot_and_for_the_control_registers() {
        // LDC R1,SR; NOP; BRA to itself; NOP
        let (mut cpu, mut ram) = start(&[0x410E, 0x0009, 0xAFFE, 0x0009]);
        cpu.r[1] = 0x50;
        cpu.step(&mut ram);
        assert!(!cpu.accepts(15));
        cpu.step(&mut ram);
        assert!(cpu.accepts(6) && !cpu.accepts(5));
        cpu.step(&mut ram);
        assert!(!cpu.accepts(15));
        cpu.step(&mut ram);
        assert_eq!(cpu.interrupt(&mut ram, 12, 70), 8);
        assert_eq!((cpu.pc, cpu.sr, stacked(&cpu, &mut ram)), (0x2000 + 70 * 16, 0xC0, (0x1004, 0x50)));
        // One wakes it from SLEEP, and comes back to what follows.
        let (mut cpu, mut ram) = start(&[0x001B]);
        cpu.sr = 0;
        cpu.step(&mut ram);
        assert_eq!((cpu.step(&mut ram), cpu.pc, cpu.asleep), (1, 0x1002, true));
        cpu.interrupt(&mut ram, 1, 64);
        assert_eq!((stacked(&cpu, &mut ram).0, cpu.asleep), (0x1002, false));
    }

    #[test]
    fn instructions_it_hasnt_got() {
        // The FPU's; a branch in a slot; SHAD, the SH-3's.
        for (code, steps, vector, back) in [(&[0xF000u16][..], 1, 4, 0x1000), (&[0xA00E, 0xA000], 2, 6, 0x1020), (&[0x0009, 0x412C], 2, 4, 0x1002), (&[0xB00E, 0x8900], 2, 6, 0x1020)] {
            let (mut cpu, mut ram) = start(code);
            for _ in 0..steps {
                cpu.step(&mut ram);
            }
            assert_eq!((cpu.pc, stacked(&cpu, &mut ram).0), (0x2000 + vector * 16, back), "{code:04X?}");
        }
    }

    #[test]
    fn an_address_that_isnt_even_enough() {
        // MOV.L @R1,R0 and MOV.W R0,@R1: neither gets to the bus.
        for (op, addr) in [(0x6012u16, 0x3002), (0x2101, 0x3001)] {
            let (mut cpu, mut ram) = start(&[op]);
            (cpu.r[0], cpu.r[1]) = (0x1234, addr);
            cpu.step(&mut ram);
            assert!(!cpu.accepts(15));
            assert_eq!(cpu.step(&mut ram), 8);
            assert_eq!((cpu.pc, stacked(&cpu, &mut ram).0, ram.read32(0x3000)), (0x2090, 0x1002, 0));
        }
        // A jump to an odd address.
        let (mut cpu, mut ram) = start(&[0x412B, 0x0009]);
        cpu.r[1] = 0x3001;
        for _ in 0..3 {
            cpu.step(&mut ram);
        }
        assert_eq!((cpu.pc, stacked(&cpu, &mut ram).0), (0x2090, 0x3001));
    }
}
