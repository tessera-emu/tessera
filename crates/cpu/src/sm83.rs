//! Sharp SM83, the Game Boy / Game Boy Color CPU.
//!
//! A complete instruction-level interpreter: all 245 base opcodes, all 256
//! `CB`-prefixed opcodes, interrupt dispatch, `HALT` (including the HALT
//! bug), the one-instruction `EI` delay, and illegal-opcode lockup.
//!
//! Timing is per M-cycle: each memory access takes one, at its start, and
//! the CPU calls `Bus::tick(4)` after it, as it does for each internal
//! M-cycle. So the timer, PPU and DMA see every access at the cycle it
//! happens on (what Blargg's `mem_timing` tests check). `step` returns the
//! T-cycles the instruction took; the hardware has already run them.
//!
//! Interrupt registers live on the bus at the hardware addresses
//! (`IF` = `0xFF0F`, `IE` = `0xFFFF`), so the CPU reads and acknowledges them
//! like real hardware does.

use tessera_core::Bus;

pub const FLAG_Z: u8 = 0x80;
pub const FLAG_N: u8 = 0x40;
pub const FLAG_H: u8 = 0x20;
pub const FLAG_C: u8 = 0x10;

/// Interrupt flag register address.
pub const REG_IF: u64 = 0xFF0F;
/// Interrupt enable register address.
pub const REG_IE: u64 = 0xFFFF;

/// Interrupt bits, in priority order (bit 0 = highest).
pub mod irq {
    pub const VBLANK: u8 = 1 << 0;
    pub const STAT: u8 = 1 << 1;
    pub const TIMER: u8 = 1 << 2;
    pub const SERIAL: u8 = 1 << 3;
    pub const JOYPAD: u8 = 1 << 4;
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Registers {
    pub a: u8,
    pub f: u8,
    pub b: u8,
    pub c: u8,
    pub d: u8,
    pub e: u8,
    pub h: u8,
    pub l: u8,
    pub sp: u16,
    pub pc: u16,
}

impl Registers {
    /// Register values after the DMG boot ROM hands off to the cartridge.
    pub fn post_boot_dmg() -> Self {
        Self { a: 0x01, f: 0xB0, b: 0x00, c: 0x13, d: 0x00, e: 0xD8, h: 0x01, l: 0x4D, sp: 0xFFFE, pc: 0x0100 }
    }

    /// After the CGB boot ROM hands off to a Color game. A = 0x11 is how
    /// games tell they're on a Color.
    pub fn post_boot_cgb() -> Self {
        Self { a: 0x11, f: 0x80, b: 0x00, c: 0x00, d: 0xFF, e: 0x56, h: 0x00, l: 0x0D, sp: 0xFFFE, pc: 0x0100 }
    }

    /// After the Super Game Boy 2 boot ROM hands off. A = 0xFF is how games
    /// tell it from the first one (0x01), and C = 0x14 from a Game Boy.
    pub fn post_boot_sgb2() -> Self {
        Self { a: 0xFF, f: 0x00, b: 0x00, c: 0x14, d: 0x00, e: 0x00, h: 0xC0, l: 0x60, sp: 0xFFFE, pc: 0x0100 }
    }

    pub fn af(&self) -> u16 {
        u16::from_be_bytes([self.a, self.f])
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
    pub fn set_af(&mut self, v: u16) {
        // The low nibble of F does not exist in hardware and always reads 0.
        [self.a, self.f] = v.to_be_bytes();
        self.f &= 0xF0;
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

    pub fn flag(&self, mask: u8) -> bool {
        self.f & mask != 0
    }

    fn set_flags(&mut self, z: bool, n: bool, h: bool, c: bool) {
        self.f = (z as u8) << 7 | (n as u8) << 6 | (h as u8) << 5 | (c as u8) << 4;
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StepError {
    /// One of the 11 undefined opcodes. Real hardware locks up until power-off;
    /// so does this CPU (every later `step` returns the same error).
    IllegalOpcode { opcode: u8, pc: u16 },
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Cpu {
    pub regs: Registers,
    /// Interrupt master enable.
    pub ime: bool,
    /// `EI` was just executed: IME turns on after the next instruction.
    pub ei_pending: bool,
    pub halted: bool,
    /// HALT bug armed: the next opcode fetch does not advance PC.
    pub halt_bug: bool,
    /// Set by an illegal opcode; the CPU never runs again.
    pub locked: Option<StepError>,
    /// STOP ran; the system takes it (the CGB switches speed on it).
    pub stopped: bool,
    /// T-cycles of the current `step` so far.
    elapsed: u32,
}

impl Cpu {
    pub fn new() -> Self {
        Self { regs: Registers::post_boot_dmg(), ..Self::default() }
    }

    // ----- M-cycles ---------------------------------------------------------

    /// One M-cycle passes: the hardware around the CPU runs 4 T-cycles.
    fn cycle(&mut self, bus: &mut impl Bus) {
        bus.tick(4);
        self.elapsed += 4;
    }

    /// A read, at the start of its M-cycle.
    fn read(&mut self, bus: &mut impl Bus, addr: u16) -> u8 {
        let v = bus.read8(addr as u64);
        self.cycle(bus);
        v
    }

    /// A write, at the start of its M-cycle.
    fn write(&mut self, bus: &mut impl Bus, addr: u16, v: u8) {
        bus.write8(addr as u64, v);
        self.cycle(bus);
    }

    // ----- fetch / stack helpers ------------------------------------------

    fn fetch8(&mut self, bus: &mut impl Bus) -> u8 {
        if !self.halt_bug {
            bus.idu(self.regs.pc);
        }
        let v = self.read(bus, self.regs.pc);
        if self.halt_bug {
            self.halt_bug = false;
        } else {
            self.regs.pc = self.regs.pc.wrapping_add(1);
        }
        v
    }

    fn fetch16(&mut self, bus: &mut impl Bus) -> u16 {
        let lo = self.fetch8(bus);
        let hi = self.fetch8(bus);
        u16::from_le_bytes([lo, hi])
    }

    /// PUSH, CALL and RST: an internal M-cycle (SP goes down), then the
    /// high byte (SP goes down again) and the low byte.
    fn push(&mut self, bus: &mut impl Bus, v: u16) {
        let [hi, lo] = v.to_be_bytes();
        bus.idu(self.regs.sp);
        self.cycle(bus);
        self.regs.sp = self.regs.sp.wrapping_sub(1);
        bus.idu(self.regs.sp);
        self.write(bus, self.regs.sp, hi);
        self.regs.sp = self.regs.sp.wrapping_sub(1);
        self.write(bus, self.regs.sp, lo);
    }

    /// POP and RET: the low byte (SP goes up) and the high byte. The second
    /// step up doesn't reach the address bus (Pan Docs: three OAM bug
    /// triggers, not four).
    fn pop(&mut self, bus: &mut impl Bus) -> u16 {
        bus.idu(self.regs.sp);
        let lo = self.read(bus, self.regs.sp);
        self.regs.sp = self.regs.sp.wrapping_add(1);
        let hi = self.read(bus, self.regs.sp);
        self.regs.sp = self.regs.sp.wrapping_add(1);
        u16::from_le_bytes([lo, hi])
    }

    // ----- operand decoding -----------------------------------------------

    /// 8-bit operand by its 3-bit encoding: B C D E H L (HL) A.
    fn r8(&mut self, bus: &mut impl Bus, idx: u8) -> u8 {
        let r = &self.regs;
        match idx {
            0 => r.b,
            1 => r.c,
            2 => r.d,
            3 => r.e,
            4 => r.h,
            5 => r.l,
            6 => {
                let hl = r.hl();
                self.read(bus, hl)
            }
            _ => r.a,
        }
    }

    fn set_r8(&mut self, bus: &mut impl Bus, idx: u8, v: u8) {
        let r = &mut self.regs;
        match idx {
            0 => r.b = v,
            1 => r.c = v,
            2 => r.d = v,
            3 => r.e = v,
            4 => r.h = v,
            5 => r.l = v,
            6 => {
                let hl = r.hl();
                self.write(bus, hl, v)
            }
            _ => r.a = v,
        }
    }

    /// 16-bit register by its 2-bit encoding: BC DE HL SP.
    fn r16(&self, idx: u8) -> u16 {
        match idx {
            0 => self.regs.bc(),
            1 => self.regs.de(),
            2 => self.regs.hl(),
            _ => self.regs.sp,
        }
    }

    fn set_r16(&mut self, idx: u8, v: u16) {
        match idx {
            0 => self.regs.set_bc(v),
            1 => self.regs.set_de(v),
            2 => self.regs.set_hl(v),
            _ => self.regs.sp = v,
        }
    }

    /// Branch condition by its 2-bit encoding: NZ Z NC C.
    fn cond(&self, idx: u8) -> bool {
        match idx {
            0 => !self.regs.flag(FLAG_Z),
            1 => self.regs.flag(FLAG_Z),
            2 => !self.regs.flag(FLAG_C),
            _ => self.regs.flag(FLAG_C),
        }
    }

    // ----- ALU ------------------------------------------------------------

    /// The eight accumulator ops by 3-bit encoding: ADD ADC SUB SBC AND XOR OR CP.
    fn alu(&mut self, op: u8, v: u8) {
        let a = self.regs.a;
        let carry = self.regs.flag(FLAG_C) as u8;
        match op {
            0 | 1 => {
                let c = if op == 1 { carry } else { 0 };
                let res = a as u16 + v as u16 + c as u16;
                let h = (a & 0xF) + (v & 0xF) + c > 0xF;
                self.regs.a = res as u8;
                self.regs.set_flags(res as u8 == 0, false, h, res > 0xFF);
            }
            2 | 3 | 7 => {
                let c = if op == 3 { carry } else { 0 };
                let res = (a as i16) - (v as i16) - (c as i16);
                let h = ((a & 0xF) as i16) - ((v & 0xF) as i16) - (c as i16) < 0;
                if op != 7 {
                    self.regs.a = res as u8;
                }
                self.regs.set_flags(res as u8 == 0, true, h, res < 0);
            }
            4 => {
                self.regs.a = a & v;
                self.regs.set_flags(self.regs.a == 0, false, true, false);
            }
            5 => {
                self.regs.a = a ^ v;
                self.regs.set_flags(self.regs.a == 0, false, false, false);
            }
            _ => {
                self.regs.a = a | v;
                self.regs.set_flags(self.regs.a == 0, false, false, false);
            }
        }
    }

    fn inc8(&mut self, v: u8) -> u8 {
        let r = v.wrapping_add(1);
        let c = self.regs.flag(FLAG_C);
        self.regs.set_flags(r == 0, false, v & 0xF == 0xF, c);
        r
    }

    fn dec8(&mut self, v: u8) -> u8 {
        let r = v.wrapping_sub(1);
        let c = self.regs.flag(FLAG_C);
        self.regs.set_flags(r == 0, true, v & 0xF == 0, c);
        r
    }

    fn add_hl(&mut self, v: u16) {
        let hl = self.regs.hl();
        let (res, carry) = hl.overflowing_add(v);
        let h = (hl & 0x0FFF) + (v & 0x0FFF) > 0x0FFF;
        let z = self.regs.flag(FLAG_Z);
        self.regs.set_hl(res);
        self.regs.set_flags(z, false, h, carry);
    }

    /// SP + signed 8-bit offset. Flags come from the unsigned low-byte add.
    fn sp_plus_e8(&mut self, e: u8) -> u16 {
        let sp = self.regs.sp;
        let h = (sp & 0xF) + (e as u16 & 0xF) > 0xF;
        let c = (sp & 0xFF) + e as u16 > 0xFF;
        self.regs.set_flags(false, false, h, c);
        sp.wrapping_add(e as i8 as u16)
    }

    fn daa(&mut self) {
        let mut a = self.regs.a;
        let n = self.regs.flag(FLAG_N);
        let mut c = self.regs.flag(FLAG_C);
        let h = self.regs.flag(FLAG_H);
        if !n {
            if c || a > 0x99 {
                a = a.wrapping_add(0x60);
                c = true;
            }
            if h || a & 0x0F > 0x09 {
                a = a.wrapping_add(0x06);
            }
        } else {
            if c {
                a = a.wrapping_sub(0x60);
            }
            if h {
                a = a.wrapping_sub(0x06);
            }
        }
        self.regs.a = a;
        self.regs.set_flags(a == 0, n, false, c);
    }

    /// Rotates/shifts by 3-bit encoding: RLC RRC RL RR SLA SRA SWAP SRL.
    fn rot(&mut self, op: u8, v: u8) -> u8 {
        let carry_in = self.regs.flag(FLAG_C) as u8;
        let (r, c) = match op {
            0 => (v.rotate_left(1), v & 0x80 != 0),
            1 => (v.rotate_right(1), v & 1 != 0),
            2 => ((v << 1) | carry_in, v & 0x80 != 0),
            3 => ((v >> 1) | (carry_in << 7), v & 1 != 0),
            4 => (v << 1, v & 0x80 != 0),
            5 => ((v >> 1) | (v & 0x80), v & 1 != 0),
            6 => (v.rotate_left(4), false),
            _ => (v >> 1, v & 1 != 0),
        };
        self.regs.set_flags(r == 0, false, false, c);
        r
    }

    // ----- execution ------------------------------------------------------

    /// Bits that are both requested (`IF`) and enabled (`IE`).
    fn pending_interrupts(bus: &mut impl Bus) -> u8 {
        bus.read8(REG_IE) & bus.read8(REG_IF) & 0x1F
    }

    /// Execute one instruction (or service one interrupt, or idle one
    /// M-cycle while halted), returning the T-cycles consumed. The hardware
    /// on the bus has run them already, through `Bus::tick`.
    pub fn step(&mut self, bus: &mut impl Bus) -> Result<u32, StepError> {
        if let Some(e) = self.locked {
            return Err(e);
        }
        self.elapsed = 0;

        let pending = Self::pending_interrupts(bus);
        if self.halted {
            if pending == 0 {
                self.cycle(bus);
                return Ok(self.elapsed);
            }
            // Any pending interrupt wakes the CPU, even with IME off.
            self.halted = false;
        }

        if self.ime && pending != 0 {
            self.dispatch(bus);
            return Ok(self.elapsed);
        }

        if self.ei_pending {
            self.ei_pending = false;
            self.ime = true;
        }

        let pc = self.regs.pc;
        let op = self.fetch8(bus);
        self.execute(bus, op, pc)?;
        Ok(self.elapsed)
    }

    /// Interrupt dispatch, 5 M-cycles: two internal, the push of PC (high
    /// byte, then low) and the jump. Which interrupt is taken is decided
    /// after the high byte is pushed, so a push onto IE (SP at 0x0000) can
    /// cancel it, and the CPU jumps to 0x0000 instead (Mooneye's `ie_push`).
    fn dispatch(&mut self, bus: &mut impl Bus) {
        self.ime = false;
        // An EI that ran with interrupts already on changed nothing: it must
        // not turn them back on inside the handler (a game that runs EI
        // twice in a row, as Batman does, would be interrupted there).
        self.ei_pending = false;
        self.cycle(bus);
        bus.idu(self.regs.sp);
        self.cycle(bus);
        let [hi, lo] = self.regs.pc.to_be_bytes();
        self.regs.sp = self.regs.sp.wrapping_sub(1);
        bus.idu(self.regs.sp);
        self.write(bus, self.regs.sp, hi);
        let pending = Self::pending_interrupts(bus);
        self.regs.sp = self.regs.sp.wrapping_sub(1);
        self.write(bus, self.regs.sp, lo);
        self.regs.pc = if pending == 0 {
            0x0000
        } else {
            let bit = pending.trailing_zeros() as u8;
            let iflag = bus.read8(REG_IF);
            bus.write8(REG_IF, iflag & !(1 << bit));
            0x0040 + 8 * bit as u16
        };
        self.cycle(bus);
    }

    fn execute(&mut self, bus: &mut impl Bus, op: u8, pc: u16) -> Result<(), StepError> {
        // Field decoding per the standard x/y/z/p/q opcode layout.
        let x = op >> 6;
        let y = (op >> 3) & 7;
        let z = op & 7;
        let p = y >> 1;

        match x {
            // LD r, r' / HALT
            1 => {
                if op == 0x76 {
                    self.halt(bus);
                } else {
                    let v = self.r8(bus, z);
                    self.set_r8(bus, y, v);
                }
            }
            // ALU A, r
            2 => {
                let v = self.r8(bus, z);
                self.alu(y, v);
            }
            0 => match z {
                0 => match y {
                    0 => {} // NOP
                    1 => {
                        // LD (nn), SP
                        let addr = self.fetch16(bus);
                        let [hi, lo] = self.regs.sp.to_be_bytes();
                        self.write(bus, addr, lo);
                        self.write(bus, addr.wrapping_add(1), hi);
                    }
                    2 => {
                        // STOP: skips a padding byte. The system acts on it
                        // (the CGB speed switch); low-power mode isn't
                        // modeled.
                        self.regs.pc = self.regs.pc.wrapping_add(1);
                        self.stopped = true;
                    }
                    3 => {
                        // JR e
                        let e = self.fetch8(bus) as i8;
                        self.regs.pc = self.regs.pc.wrapping_add(e as u16);
                        self.cycle(bus);
                    }
                    _ => {
                        // JR cc, e
                        let e = self.fetch8(bus) as i8;
                        if self.cond(y - 4) {
                            self.regs.pc = self.regs.pc.wrapping_add(e as u16);
                            self.cycle(bus);
                        }
                    }
                },
                1 => {
                    if y & 1 == 0 {
                        // LD rr, nn
                        let v = self.fetch16(bus);
                        self.set_r16(p, v);
                    } else {
                        // ADD HL, rr
                        self.add_hl(self.r16(p));
                        self.cycle(bus);
                    }
                }
                2 => {
                    // LD (BC)/(DE)/(HL+)/(HL-), A  and the reverse
                    let addr = match p {
                        0 => self.regs.bc(),
                        1 => self.regs.de(),
                        _ => {
                            let hl = self.regs.hl();
                            bus.idu(hl);
                            self.regs.set_hl(if p == 2 { hl.wrapping_add(1) } else { hl.wrapping_sub(1) });
                            hl
                        }
                    };
                    if y & 1 == 0 {
                        self.write(bus, addr, self.regs.a);
                    } else {
                        self.regs.a = self.read(bus, addr);
                    }
                }
                3 => {
                    // INC rr / DEC rr (no flags)
                    let v = self.r16(p);
                    self.set_r16(p, if y & 1 == 0 { v.wrapping_add(1) } else { v.wrapping_sub(1) });
                    bus.idu(v);
                    self.cycle(bus);
                }
                4 => {
                    let v = self.r8(bus, y);
                    let r = self.inc8(v);
                    self.set_r8(bus, y, r);
                }
                5 => {
                    let v = self.r8(bus, y);
                    let r = self.dec8(v);
                    self.set_r8(bus, y, r);
                }
                6 => {
                    // LD r, n
                    let v = self.fetch8(bus);
                    self.set_r8(bus, y, v);
                }
                _ => match y {
                    0..=3 => {
                        // RLCA RRCA RLA RRA: like the CB versions but Z is always clear.
                        self.regs.a = self.rot(y, self.regs.a);
                        self.regs.f &= !FLAG_Z;
                    }
                    4 => self.daa(),
                    5 => {
                        // CPL
                        self.regs.a = !self.regs.a;
                        self.regs.f |= FLAG_N | FLAG_H;
                    }
                    6 => {
                        // SCF
                        self.regs.f = (self.regs.f & FLAG_Z) | FLAG_C;
                    }
                    _ => {
                        // CCF
                        self.regs.f = (self.regs.f & (FLAG_Z | FLAG_C)) ^ FLAG_C;
                    }
                },
            },
            // x == 3
            _ => match op {
                // RET cc: an internal M-cycle for the condition, then as RET.
                0xC0 | 0xC8 | 0xD0 | 0xD8 => {
                    self.cycle(bus);
                    if self.cond(y) {
                        self.regs.pc = self.pop(bus);
                        self.cycle(bus);
                    }
                }
                0xE0 => {
                    // LDH (n), A
                    let n = self.fetch8(bus);
                    self.write(bus, 0xFF00 | n as u16, self.regs.a);
                }
                0xF0 => {
                    // LDH A, (n)
                    let n = self.fetch8(bus);
                    self.regs.a = self.read(bus, 0xFF00 | n as u16);
                }
                0xE8 => {
                    // ADD SP, e
                    let e = self.fetch8(bus);
                    self.regs.sp = self.sp_plus_e8(e);
                    self.cycle(bus);
                    self.cycle(bus);
                }
                0xF8 => {
                    // LD HL, SP+e
                    let e = self.fetch8(bus);
                    let v = self.sp_plus_e8(e);
                    self.regs.set_hl(v);
                    self.cycle(bus);
                }
                // POP rr
                0xC1 | 0xD1 | 0xE1 | 0xF1 => {
                    let v = self.pop(bus);
                    if p == 3 {
                        self.regs.set_af(v);
                    } else {
                        self.set_r16(p, v);
                    }
                }
                0xC9 => {
                    // RET
                    self.regs.pc = self.pop(bus);
                    self.cycle(bus);
                }
                0xD9 => {
                    // RETI: IME is enabled immediately, no EI-style delay.
                    self.regs.pc = self.pop(bus);
                    self.ime = true;
                    self.cycle(bus);
                }
                0xE9 => {
                    // JP HL
                    self.regs.pc = self.regs.hl();
                }
                0xF9 => {
                    // LD SP, HL
                    self.regs.sp = self.regs.hl();
                    self.cycle(bus);
                }
                // JP cc, nn
                0xC2 | 0xCA | 0xD2 | 0xDA => {
                    let addr = self.fetch16(bus);
                    if self.cond(y) {
                        self.regs.pc = addr;
                        self.cycle(bus);
                    }
                }
                0xE2 => {
                    // LD (C), A
                    self.write(bus, 0xFF00 | self.regs.c as u16, self.regs.a);
                }
                0xF2 => {
                    // LD A, (C)
                    self.regs.a = self.read(bus, 0xFF00 | self.regs.c as u16);
                }
                0xEA => {
                    // LD (nn), A
                    let addr = self.fetch16(bus);
                    self.write(bus, addr, self.regs.a);
                }
                0xFA => {
                    // LD A, (nn)
                    let addr = self.fetch16(bus);
                    self.regs.a = self.read(bus, addr);
                }
                0xC3 => {
                    // JP nn
                    self.regs.pc = self.fetch16(bus);
                    self.cycle(bus);
                }
                0xCB => {
                    let cb = self.fetch8(bus);
                    self.execute_cb(bus, cb);
                }
                0xF3 => {
                    // DI (also cancels a pending EI)
                    self.ime = false;
                    self.ei_pending = false;
                }
                0xFB => {
                    // EI
                    self.ei_pending = true;
                }
                // CALL cc, nn
                0xC4 | 0xCC | 0xD4 | 0xDC => {
                    let addr = self.fetch16(bus);
                    if self.cond(y) {
                        let ret = self.regs.pc;
                        self.push(bus, ret);
                        self.regs.pc = addr;
                    }
                }
                // PUSH rr
                0xC5 | 0xD5 | 0xE5 | 0xF5 => {
                    let v = if p == 3 { self.regs.af() } else { self.r16(p) };
                    self.push(bus, v);
                }
                0xCD => {
                    // CALL nn
                    let addr = self.fetch16(bus);
                    let ret = self.regs.pc;
                    self.push(bus, ret);
                    self.regs.pc = addr;
                }
                // ALU A, n
                0xC6 | 0xCE | 0xD6 | 0xDE | 0xE6 | 0xEE | 0xF6 | 0xFE => {
                    let n = self.fetch8(bus);
                    self.alu(y, n);
                }
                // RST
                0xC7 | 0xCF | 0xD7 | 0xDF | 0xE7 | 0xEF | 0xF7 | 0xFF => {
                    let ret = self.regs.pc;
                    self.push(bus, ret);
                    self.regs.pc = (y as u16) * 8;
                }
                // D3 DB DD E3 E4 EB EC ED F4 FC FD
                _ => {
                    let e = StepError::IllegalOpcode { opcode: op, pc };
                    self.locked = Some(e);
                    return Err(e);
                }
            },
        }
        Ok(())
    }

    fn execute_cb(&mut self, bus: &mut impl Bus, op: u8) {
        let x = op >> 6;
        let y = (op >> 3) & 7;
        let z = op & 7;
        let v = self.r8(bus, z);
        match x {
            0 => {
                let r = self.rot(y, v);
                self.set_r8(bus, z, r);
            }
            1 => {
                // BIT y, r: Z from the bit, N=0, H=1, C unchanged.
                let c = self.regs.flag(FLAG_C);
                self.regs.set_flags(v & (1 << y) == 0, false, true, c);
            }
            2 => self.set_r8(bus, z, v & !(1 << y)), // RES
            _ => self.set_r8(bus, z, v | (1 << y)),  // SET
        }
    }

    fn halt(&mut self, bus: &mut impl Bus) {
        if !self.ime && Self::pending_interrupts(bus) != 0 {
            // HALT bug: the CPU doesn't halt, and the following byte is
            // read twice because PC fails to increment.
            self.halt_bug = true;
        } else {
            self.halted = true;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 64 KiB flat RAM; IE/IF live in it at their real addresses.
    struct Mem(Vec<u8>);

    impl Mem {
        fn with_program(at: u16, code: &[u8]) -> Self {
            let mut m = Mem(vec![0; 0x10000]);
            m.0[at as usize..at as usize + code.len()].copy_from_slice(code);
            m
        }
    }

    impl Bus for Mem {
        fn read8(&mut self, a: u64) -> u8 {
            self.0[a as usize & 0xFFFF]
        }
        fn write8(&mut self, a: u64, v: u8) {
            self.0[a as usize & 0xFFFF] = v;
        }
    }

    fn run(cpu: &mut Cpu, mem: &mut Mem, steps: usize) -> u32 {
        (0..steps).map(|_| cpu.step(mem).unwrap()).sum()
    }

    #[test]
    fn nop_then_jump() {
        let mut mem = Mem::with_program(0x100, &[0x00, 0xC3, 0x50, 0x01]);
        let mut cpu = Cpu::new();
        assert_eq!(run(&mut cpu, &mut mem, 2), 20);
        assert_eq!(cpu.regs.pc, 0x0150);
    }

    #[test]
    fn illegal_opcode_locks_up() {
        let mut mem = Mem::with_program(0x100, &[0xD3]);
        let mut cpu = Cpu::new();
        let err = StepError::IllegalOpcode { opcode: 0xD3, pc: 0x100 };
        assert_eq!(cpu.step(&mut mem), Err(err));
        assert_eq!(cpu.step(&mut mem), Err(err));
    }

    #[test]
    fn add_sets_half_carry_and_carry() {
        // LD A,0x8F ; ADD A,0x81
        let mut mem = Mem::with_program(0x100, &[0x3E, 0x8F, 0xC6, 0x81]);
        let mut cpu = Cpu::new();
        run(&mut cpu, &mut mem, 2);
        assert_eq!(cpu.regs.a, 0x10);
        assert_eq!(cpu.regs.f, FLAG_H | FLAG_C);
    }

    #[test]
    fn sbc_with_borrow() {
        // SCF ; LD A,0x10 ; SBC A,0x0F  → 0x10 - 0x0F - 1 = 0, H set
        let mut mem = Mem::with_program(0x100, &[0x37, 0x3E, 0x10, 0xDE, 0x0F]);
        let mut cpu = Cpu::new();
        run(&mut cpu, &mut mem, 3);
        assert_eq!(cpu.regs.a, 0x00);
        assert_eq!(cpu.regs.f, FLAG_Z | FLAG_N | FLAG_H);
    }

    #[test]
    fn daa_after_bcd_add() {
        // LD A,0x45 ; ADD A,0x38 ; DAA  → BCD 45 + 38 = 83
        let mut mem = Mem::with_program(0x100, &[0x3E, 0x45, 0xC6, 0x38, 0x27]);
        let mut cpu = Cpu::new();
        run(&mut cpu, &mut mem, 3);
        assert_eq!(cpu.regs.a, 0x83);
        assert!(!cpu.regs.flag(FLAG_C));
    }

    #[test]
    fn push_pop_af_masks_low_nibble() {
        // LD BC,0x12FF ; PUSH BC ; POP AF
        let mut mem = Mem::with_program(0x100, &[0x01, 0xFF, 0x12, 0xC5, 0xF1]);
        let mut cpu = Cpu::new();
        run(&mut cpu, &mut mem, 3);
        assert_eq!(cpu.regs.a, 0x12);
        assert_eq!(cpu.regs.f, 0xF0);
        assert_eq!(cpu.regs.sp, 0xFFFE);
    }

    #[test]
    fn call_and_ret_timing() {
        // CALL 0x0200 ; (0x200) RET
        let mut mem = Mem::with_program(0x100, &[0xCD, 0x00, 0x02]);
        mem.0[0x200] = 0xC9;
        let mut cpu = Cpu::new();
        assert_eq!(cpu.step(&mut mem), Ok(24));
        assert_eq!(cpu.regs.pc, 0x200);
        assert_eq!(cpu.step(&mut mem), Ok(16));
        assert_eq!(cpu.regs.pc, 0x103);
    }

    #[test]
    fn conditional_branch_timing() {
        // XOR A (Z=1) ; JR NZ,+5 (not taken) ; JR Z,+0 (taken)
        let mut mem = Mem::with_program(0x100, &[0xAF, 0x20, 0x05, 0x28, 0x00]);
        let mut cpu = Cpu::new();
        cpu.step(&mut mem).unwrap();
        assert_eq!(cpu.step(&mut mem), Ok(8));
        assert_eq!(cpu.step(&mut mem), Ok(12));
    }

    #[test]
    fn add_sp_e8_flags_use_low_byte() {
        // LD SP,0x00FF ; ADD SP,-1  → 0x00FE, H and C set from 0xFF + 0xFF
        let mut mem = Mem::with_program(0x100, &[0x31, 0xFF, 0x00, 0xE8, 0xFF]);
        let mut cpu = Cpu::new();
        run(&mut cpu, &mut mem, 2);
        assert_eq!(cpu.regs.sp, 0x00FE);
        assert_eq!(cpu.regs.f, FLAG_H | FLAG_C);
    }

    #[test]
    fn cb_ops_on_hl_memory() {
        // LD HL,0xC000 ; LD (HL),0x81 ; RLC (HL) ; BIT 0,(HL) ; RES 0,(HL) ; SWAP (HL)
        let mut mem = Mem::with_program(
            0x100,
            &[0x21, 0x00, 0xC0, 0x36, 0x81, 0xCB, 0x06, 0xCB, 0x46, 0xCB, 0x86, 0xCB, 0x36],
        );
        let mut cpu = Cpu::new();
        run(&mut cpu, &mut mem, 2);
        assert_eq!(cpu.step(&mut mem), Ok(16));
        assert_eq!(mem.0[0xC000], 0x03);
        assert!(cpu.regs.flag(FLAG_C));
        assert_eq!(cpu.step(&mut mem), Ok(12));
        assert!(!cpu.regs.flag(FLAG_Z));
        run(&mut cpu, &mut mem, 2);
        assert_eq!(mem.0[0xC000], 0x20);
    }

    #[test]
    fn interrupt_dispatch_after_ei_delay() {
        // EI ; NOP ; NOP   with timer interrupt requested and enabled
        let mut mem = Mem::with_program(0x100, &[0xFB, 0x00, 0x00]);
        mem.0[REG_IE as usize] = irq::TIMER;
        mem.0[REG_IF as usize] = irq::TIMER;
        let mut cpu = Cpu::new();
        cpu.step(&mut mem).unwrap(); // EI
        cpu.step(&mut mem).unwrap(); // NOP still runs (EI delay)
        assert_eq!(cpu.regs.pc, 0x102);
        assert_eq!(cpu.step(&mut mem), Ok(20)); // dispatch
        assert_eq!(cpu.regs.pc, 0x0050);
        assert!(!cpu.ime);
        assert_eq!(mem.0[REG_IF as usize] & irq::TIMER, 0);
        assert_eq!(cpu.pop(&mut mem), 0x102);
    }

    /// EI twice, with two interrupts waiting: the second EI must not turn
    /// interrupts back on inside the first handler.
    #[test]
    fn a_second_ei_does_not_reach_into_the_handler() {
        let mut mem = Mem::with_program(0x100, &[0xFB, 0xFB, 0x00]);
        mem.0[REG_IE as usize] = irq::VBLANK | irq::TIMER;
        mem.0[REG_IF as usize] = irq::VBLANK | irq::TIMER;
        let mut cpu = Cpu::new();
        run(&mut cpu, &mut mem, 3); // EI, EI, dispatch
        assert_eq!(cpu.regs.pc, 0x0040);
        // The handler's first instructions run; the timer waits.
        run(&mut cpu, &mut mem, 2);
        assert_eq!(cpu.regs.pc, 0x0042);
        assert!(!cpu.ime);
    }

    #[test]
    fn di_cancels_pending_ei() {
        let mut mem = Mem::with_program(0x100, &[0xFB, 0xF3, 0x00]);
        mem.0[REG_IE as usize] = irq::VBLANK;
        mem.0[REG_IF as usize] = irq::VBLANK;
        let mut cpu = Cpu::new();
        run(&mut cpu, &mut mem, 3);
        assert_eq!(cpu.regs.pc, 0x103);
    }

    #[test]
    fn halt_wakes_on_interrupt_without_ime() {
        let mut mem = Mem::with_program(0x100, &[0x76, 0x00]);
        mem.0[REG_IE as usize] = irq::VBLANK;
        let mut cpu = Cpu::new();
        cpu.step(&mut mem).unwrap();
        assert!(cpu.halted);
        assert_eq!(cpu.step(&mut mem), Ok(4));
        assert!(cpu.halted);
        mem.0[REG_IF as usize] = irq::VBLANK;
        cpu.step(&mut mem).unwrap(); // wakes and executes NOP, no dispatch
        assert!(!cpu.halted);
        assert_eq!(cpu.regs.pc, 0x102);
    }

    #[test]
    fn halt_bug_repeats_next_byte() {
        // HALT with IME=0 and an interrupt already pending; then INC A.
        // The INC A byte is executed twice.
        let mut mem = Mem::with_program(0x100, &[0x76, 0x3C, 0x00]);
        mem.0[REG_IE as usize] = irq::VBLANK;
        mem.0[REG_IF as usize] = irq::VBLANK;
        let mut cpu = Cpu::new();
        cpu.regs.a = 0;
        run(&mut cpu, &mut mem, 3);
        assert_eq!(cpu.regs.a, 2);
        assert_eq!(cpu.regs.pc, 0x102);
    }

    /// Every defined opcode must execute without hitting the illegal path.
    #[test]
    fn all_defined_opcodes_decode() {
        const ILLEGAL: [u8; 11] = [0xD3, 0xDB, 0xDD, 0xE3, 0xE4, 0xEB, 0xEC, 0xED, 0xF4, 0xFC, 0xFD];
        for op in 0..=255u8 {
            let mut mem = Mem::with_program(0x100, &[op, 0x00, 0x00]);
            let mut cpu = Cpu::new();
            let r = cpu.step(&mut mem);
            assert_eq!(r.is_err(), ILLEGAL.contains(&op), "opcode {op:#04x}");
        }
        for op in 0..=255u8 {
            let mut mem = Mem::with_program(0x100, &[0xCB, op]);
            let mut cpu = Cpu::new();
            assert!(cpu.step(&mut mem).is_ok(), "CB {op:#04x}");
        }
    }
}
