//! ARM7TDMI, the Game Boy Advance's CPU: an interpreter.
//!
//! Both instruction sets (ARM and Thumb), as ARMv4T has them:
//!
//! - **The pipeline.** Two instructions are fetched ahead of the one that
//!   runs, so R15 reads as its address plus 8 (ARM) or 4 (Thumb), and what
//!   was fetched before a write to memory is what runs. [`Cpu::pipeline`]
//!   holds them.
//! - **Bus cycles.** Every cycle is a fetch, a data access or an internal
//!   cycle, and an access is sequential (it follows the last address) or
//!   not. The CPU says which through [`ArmBus`]; what each costs is the
//!   machine's business (the Game Boy Advance's wait states and its
//!   prefetch buffer depend on it). The fetch after an instruction with a
//!   data access or an internal cycle isn't sequential.
//! - **Modes** with their banked registers and saved status registers, and
//!   **exceptions**: reset, undefined instruction, `SWI`, IRQ. FIQ, and the
//!   aborts a memory manager would raise, aren't wired on the Game Boy
//!   Advance and aren't here.
//! - **Edge cases** real programs and test ROMs meet: shifts by 0 and by 32
//!   or more, R15 as any operand, unaligned loads, `LDM`/`STM` with an empty
//!   list or with the base in the list, the user-bank forms, and the cycles
//!   a multiply takes.
//!
//! The multiply's carry flag follows the Booth multiplier inside the chip,
//! as worked out by calc84maniac and Zayd; the code for it is ported from
//! NanoBoyAdvance (GPL-3.0-or-later), which has it from zaydlang and
//! calc84maniac.

use tessera_core::{StateError, StateReader, StateWriter};

/// What kind of cycle an access is.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Access {
    /// It follows the address of the cycle before.
    pub seq: bool,
    /// An instruction fetch, not data.
    pub code: bool,
}

impl Access {
    pub const N: Access = Access { seq: false, code: false };
    pub const S: Access = Access { seq: true, code: false };

    fn code(seq: bool) -> Access {
        Access { seq, code: true }
    }

    fn data(seq: bool) -> Access {
        Access { seq, code: false }
    }
}

/// What the CPU reaches. Each call is one bus cycle, and the bus runs the
/// rest of the machine for as long as it takes. Addresses come as the CPU
/// drives them: the low bits of a 16-bit or 32-bit access aren't cleared.
pub trait ArmBus {
    fn read8(&mut self, addr: u32, access: Access) -> u8;
    fn read16(&mut self, addr: u32, access: Access) -> u16;
    fn read32(&mut self, addr: u32, access: Access) -> u32;
    fn write8(&mut self, addr: u32, value: u8, access: Access);
    fn write16(&mut self, addr: u32, value: u16, access: Access);
    fn write32(&mut self, addr: u32, value: u32, access: Access);
    /// An internal cycle: the CPU works, and nothing is on the bus.
    fn idle(&mut self);
}

pub const FLAG_N: u32 = 1 << 31;
pub const FLAG_Z: u32 = 1 << 30;
pub const FLAG_C: u32 = 1 << 29;
pub const FLAG_V: u32 = 1 << 28;
/// IRQs off.
pub const FLAG_I: u32 = 1 << 7;
/// FIQs off.
pub const FLAG_F: u32 = 1 << 6;
/// Thumb state.
pub const FLAG_T: u32 = 1 << 5;

pub const MODE_USR: u32 = 0x10;
pub const MODE_FIQ: u32 = 0x11;
pub const MODE_IRQ: u32 = 0x12;
pub const MODE_SVC: u32 = 0x13;
pub const MODE_ABT: u32 = 0x17;
pub const MODE_UND: u32 = 0x1B;
pub const MODE_SYS: u32 = 0x1F;

/// The register banks: user and system share one.
const BANK_USR: usize = 0;
const BANK_FIQ: usize = 1;
const BANKS: usize = 6;

fn bank(mode: u32) -> usize {
    match mode & 0x1F {
        MODE_FIQ => BANK_FIQ,
        MODE_SVC => 2,
        MODE_ABT => 3,
        MODE_IRQ => 4,
        MODE_UND => 5,
        // User, system, and the mode numbers that aren't modes.
        _ => BANK_USR,
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Cpu {
    /// The registers of the mode the CPU is in. R15 is the address being
    /// fetched: two instructions past the one that runs.
    pub r: [u32; 16],
    pub cpsr: u32,
    /// The saved status register of each bank; the user bank has none.
    pub spsr: [u32; BANKS],
    /// R13 and R14 of each bank, while the CPU is in another.
    pub banked: [[u32; 2]; BANKS],
    /// R8 to R12 as FIQ mode has them, while the CPU is in another mode.
    pub fiq_high: [u32; 5],
    /// R8 to R12 as every other mode has them, while the CPU is in FIQ mode.
    pub usr_high: [u32; 5],
    /// The next instruction to run, and the one after it.
    pub pipeline: [u32; 2],
    /// Whether the next fetch follows the last one.
    pub fetch_seq: bool,
    /// The IRQ line, which the machine drives.
    pub irq: bool,
}

impl Default for Cpu {
    fn default() -> Self {
        Self::new()
    }
}

#[derive(Clone, Copy)]
enum Arm {
    DataProc,
    Mul,
    MulLong,
    Swap,
    Bx,
    Mrs,
    MsrReg,
    MsrImm,
    Half,
    Single,
    Block,
    Branch,
    Swi,
    Undefined,
}

/// By bits 27 to 20 and 7 to 4, which tell the ARM instructions apart.
static ARM: [Arm; 4096] = {
    let mut table = [Arm::Undefined; 4096];
    let mut key = 0;
    while key < 4096 {
        let (hi, lo) = (key >> 4, key & 0xF);
        table[key] = match hi >> 5 {
            0b000 => {
                if lo == 0b1001 {
                    if hi & 0xFC == 0x00 {
                        Arm::Mul
                    } else if hi & 0xF8 == 0x08 {
                        Arm::MulLong
                    } else if hi & 0xFB == 0x10 {
                        Arm::Swap
                    } else {
                        Arm::Undefined
                    }
                } else if lo & 0b1001 == 0b1001 {
                    Arm::Half
                } else if hi & 0x19 == 0x10 {
                    // The compare instructions without S: the status
                    // register ones and BX live there.
                    if hi == 0x12 && lo == 0b0001 {
                        Arm::Bx
                    } else if lo == 0 {
                        if hi & 0x02 != 0 { Arm::MsrReg } else { Arm::Mrs }
                    } else {
                        Arm::Undefined
                    }
                } else {
                    Arm::DataProc
                }
            }
            0b001 => {
                if hi & 0x19 == 0x10 {
                    if hi & 0x02 != 0 { Arm::MsrImm } else { Arm::Undefined }
                } else {
                    Arm::DataProc
                }
            }
            0b010 => Arm::Single,
            0b011 => {
                if lo & 1 != 0 {
                    Arm::Undefined
                } else {
                    Arm::Single
                }
            }
            0b100 => Arm::Block,
            0b101 => Arm::Branch,
            // Coprocessors: there are none.
            0b110 => Arm::Undefined,
            _ => {
                if hi & 0x10 != 0 {
                    Arm::Swi
                } else {
                    Arm::Undefined
                }
            }
        };
        key += 1;
    }
    table
};

#[derive(Clone, Copy)]
enum Thumb {
    ShiftImm,
    AddSub,
    Imm,
    Alu,
    HiReg,
    LoadPc,
    LoadStoreReg,
    LoadStoreSign,
    LoadStoreImm,
    LoadStoreHalf,
    LoadStoreSp,
    LoadAddr,
    SpAdjust,
    PushPop,
    Block,
    CondBranch,
    Swi,
    Branch,
    BlHigh,
    BlLow,
    Undefined,
}

/// By the top ten bits.
static THUMB: [Thumb; 1024] = {
    let mut table = [Thumb::Undefined; 1024];
    let mut i = 0;
    while i < 1024 {
        // Bits 11 to 8 of the instruction.
        let nibble = (i >> 2) & 0xF;
        table[i] = match i >> 5 {
            0b00000..=0b00010 => Thumb::ShiftImm,
            0b00011 => Thumb::AddSub,
            0b00100..=0b00111 => Thumb::Imm,
            0b01000 => {
                if i & 0x10 == 0 {
                    Thumb::Alu
                } else {
                    Thumb::HiReg
                }
            }
            0b01001 => Thumb::LoadPc,
            0b01010 | 0b01011 => {
                if i & 0x08 != 0 {
                    Thumb::LoadStoreSign
                } else {
                    Thumb::LoadStoreReg
                }
            }
            0b01100..=0b01111 => Thumb::LoadStoreImm,
            0b10000 | 0b10001 => Thumb::LoadStoreHalf,
            0b10010 | 0b10011 => Thumb::LoadStoreSp,
            0b10100 | 0b10101 => Thumb::LoadAddr,
            0b10110 | 0b10111 => {
                if nibble == 0b0000 {
                    Thumb::SpAdjust
                } else if nibble & 0b0110 == 0b0100 {
                    Thumb::PushPop
                } else {
                    Thumb::Undefined
                }
            }
            0b11000 | 0b11001 => Thumb::Block,
            0b11010 | 0b11011 => match nibble {
                15 => Thumb::Swi,
                // Condition 14 has no name in Thumb, but Thumb instructions
                // are turned into ARM ones inside the chip, where 14 is
                // "always": it branches.
                _ => Thumb::CondBranch,
            },
            0b11100 => Thumb::Branch,
            // The second half of BLX, which came later.
            0b11101 => Thumb::Undefined,
            0b11110 => Thumb::BlHigh,
            _ => Thumb::BlLow,
        };
        i += 1;
    }
    table
};

fn lsl(v: u32, n: u32, c: bool) -> (u32, bool) {
    match n {
        0 => (v, c),
        1..=31 => (v << n, v >> (32 - n) & 1 != 0),
        32 => (0, v & 1 != 0),
        _ => (0, false),
    }
}

fn lsr(v: u32, n: u32, c: bool) -> (u32, bool) {
    match n {
        0 => (v, c),
        1..=31 => (v >> n, v >> (n - 1) & 1 != 0),
        32 => (0, v >> 31 != 0),
        _ => (0, false),
    }
}

fn asr(v: u32, n: u32, c: bool) -> (u32, bool) {
    match n {
        0 => (v, c),
        1..=31 => (((v as i32) >> n) as u32, v >> (n - 1) & 1 != 0),
        _ => (((v as i32) >> 31) as u32, v >> 31 != 0),
    }
}

fn ror(v: u32, n: u32, c: bool) -> (u32, bool) {
    if n == 0 {
        return (v, c);
    }
    let out = v.rotate_right(n & 31);
    (out, out >> 31 != 0)
}

/// Rotate right through carry, by one: what `ROR #0` means.
fn rrx(v: u32, c: bool) -> (u32, bool) {
    ((c as u32) << 31 | v >> 1, v & 1 != 0)
}

/// A shift by a constant, where 0 means something else for all but LSL.
fn shift_imm(kind: u32, v: u32, n: u32, c: bool) -> (u32, bool) {
    match kind {
        0 => lsl(v, n, c),
        1 => lsr(v, if n == 0 { 32 } else { n }, c),
        2 => asr(v, if n == 0 { 32 } else { n }, c),
        _ if n == 0 => rrx(v, c),
        _ => ror(v, n, c),
    }
}

/// A shift by a register's low byte, where 0 changes nothing.
fn shift_reg(kind: u32, v: u32, n: u32, c: bool) -> (u32, bool) {
    match kind {
        0 => lsl(v, n, c),
        1 => lsr(v, n, c),
        2 => asr(v, n, c),
        _ => ror(v, n, c),
    }
}

/// The carry of a multiply that took all four cycles: the last Booth
/// addend is negative only when the multiplier's top two bits are 10
/// (ported from NanoBoyAdvance).
fn multiply_carry_simple(multiplier: u32) -> bool {
    multiplier >> 30 == 2
}

/// The carry a multiply that ended early leaves, from the last carry of
/// the chip's Booth multiplier (ported from NanoBoyAdvance). Ending early
/// is what ends the loop: the steps so far cover the multiplier.
fn multiply_carry_lo(multiplicand: u32, multiplier: u32, mut accum: u32) -> bool {
    // The low bit makes a negation invert the upper bits; it can't reach
    // the carry.
    let multiplicand = multiplicand | 1;
    let mut booth = ((multiplier << 31) as i32 >> 31) as u32;
    let mut carry = multiplicand.wrapping_mul(booth);
    let mut sum = carry.wrapping_add(accum);
    let mut shift = 29i32;
    loop {
        // Eight bits of the multiplier, in four Booth steps.
        for _ in 0..4 {
            let next = ((multiplier << shift) as i32 >> shift) as u32;
            let factor = next.wrapping_sub(booth);
            booth = next;
            let addend = multiplicand.wrapping_mul(factor);
            // A carry-save add.
            accum ^= carry ^ addend;
            sum = sum.wrapping_add(addend);
            carry = sum.wrapping_sub(accum);
            shift -= 2;
        }
        if booth == multiplier {
            break;
        }
    }
    carry >> 31 != 0
}

/// The carry a 64-bit multiply leaves (ported from NanoBoyAdvance).
fn multiply_carry_hi(signed: bool, multiplicand: u32, multiplier: u32, accum_hi: u32) -> bool {
    // Only the last three Booth steps reach the carry: scale both down to
    // get the top of their 64-bit addends into 32 bits.
    let (multiplicand, multiplier) = if signed {
        (((multiplicand as i32) >> 6) as u32, ((multiplier as i32) >> 26) as u32)
    } else {
        (multiplicand >> 6, multiplier >> 26)
    };
    let multiplicand = multiplicand | 1;
    let carry = !accum_hi & 0x2000_0000;
    let mut accum = accum_hi.wrapping_sub(0x0800_0000);
    let booth0 = ((multiplier << 27) as i32 >> 27) as u32;
    let booth1 = ((multiplier << 29) as i32 >> 29) as u32;
    let booth2 = ((multiplier << 31) as i32 >> 31) as u32;
    let factor0 = multiplier.wrapping_sub(booth0);
    let factor1 = booth0.wrapping_sub(booth1);
    let factor2 = booth1.wrapping_sub(booth2);
    let mut addend = multiplicand.wrapping_mul(factor2);
    accum = accum.wrapping_sub(addend & 0x1000_0000);
    addend = multiplicand.wrapping_mul(factor1);
    accum = accum.wrapping_sub(addend & 0x4000_0000);
    let mut sum = accum.wrapping_add(addend & 0x2000_0000);
    accum = accum.wrapping_sub(carry);
    addend = multiplicand.wrapping_mul(factor0);
    sum = sum.wrapping_add(addend & 0x4000_0000);
    (sum ^ accum) >> 31 != 0
}

impl Cpu {
    /// A CPU as reset leaves it, before its first fetch: [`Cpu::reset`]
    /// fills the pipeline.
    pub fn new() -> Self {
        Self {
            r: [0; 16],
            cpsr: MODE_SVC | FLAG_I | FLAG_F,
            spsr: [0; BANKS],
            banked: [[0; 2]; BANKS],
            fiq_high: [0; 5],
            usr_high: [0; 5],
            pipeline: [0; 2],
            fetch_seq: false,
            irq: false,
        }
    }

    /// Reset: supervisor mode, interrupts off, ARM state, from address 0.
    pub fn reset(&mut self, bus: &mut impl ArmBus) {
        self.set_cpsr(MODE_SVC | FLAG_I | FLAG_F);
        self.r[15] = 0;
        self.reload(bus);
    }

    /// Carry on from `addr`, in the state CPSR says, as a branch would.
    pub fn jump(&mut self, bus: &mut impl ArmBus, addr: u32) {
        self.r[15] = addr;
        self.reload(bus);
    }

    pub fn thumb(&self) -> bool {
        self.cpsr & FLAG_T != 0
    }

    /// The address of the instruction that runs next.
    pub fn pc(&self) -> u32 {
        self.r[15].wrapping_sub(if self.thumb() { 4 } else { 8 })
    }

    fn flag(&self, f: u32) -> bool {
        self.cpsr & f != 0
    }

    fn set_flag(&mut self, f: u32, on: bool) {
        self.cpsr = if on { self.cpsr | f } else { self.cpsr & !f };
    }

    fn set_nz(&mut self, v: u32) {
        self.cpsr = self.cpsr & !(FLAG_N | FLAG_Z) | v & FLAG_N | if v == 0 { FLAG_Z } else { 0 };
    }

    /// Change mode: put the registers of the old one away and bring out
    /// the new one's.
    fn switch_mode(&mut self, mode: u32) {
        let (old, new) = (bank(self.cpsr), bank(mode));
        if old == new {
            return;
        }
        self.banked[old] = [self.r[13], self.r[14]];
        if old == BANK_FIQ {
            self.fiq_high.copy_from_slice(&self.r[8..13]);
            self.r[8..13].copy_from_slice(&self.usr_high);
        }
        if new == BANK_FIQ {
            self.usr_high.copy_from_slice(&self.r[8..13]);
            self.r[8..13].copy_from_slice(&self.fiq_high);
        }
        [self.r[13], self.r[14]] = self.banked[new];
    }

    /// Write CPSR whole, changing mode with it.
    pub fn set_cpsr(&mut self, value: u32) {
        // Bit 4 of the mode is wired to 1.
        let value = value | 0x10;
        self.switch_mode(value);
        self.cpsr = value;
    }

    /// The saved status register of this mode; user and system mode have
    /// none and read CPSR.
    pub fn spsr(&self) -> u32 {
        match bank(self.cpsr) {
            BANK_USR => self.cpsr,
            b => self.spsr[b],
        }
    }

    pub fn set_spsr(&mut self, value: u32) {
        let b = bank(self.cpsr);
        if b != BANK_USR {
            self.spsr[b] = value;
        }
    }

    /// Fill the pipeline from R15, as after any write to it. Low bits a
    /// load or a sum left in R15 stay there: only the address on the bus is
    /// aligned.
    fn reload(&mut self, bus: &mut impl ArmBus) {
        if self.thumb() {
            let at = self.r[15] & !1;
            self.pipeline[0] = bus.read16(at, Access::code(false)) as u32;
            self.pipeline[1] = bus.read16(at.wrapping_add(2), Access::code(true)) as u32;
            self.r[15] = self.r[15].wrapping_add(4);
        } else {
            let at = self.r[15] & !3;
            self.pipeline[0] = bus.read32(at, Access::code(false));
            self.pipeline[1] = bus.read32(at.wrapping_add(4), Access::code(true));
            self.r[15] = self.r[15].wrapping_add(8);
        }
        self.fetch_seq = true;
    }

    /// On to the next instruction.
    #[inline]
    fn advance(&mut self) {
        self.r[15] = self.r[15].wrapping_add(if self.thumb() { 2 } else { 4 });
    }

    /// Take an exception: save the status, change mode, and go to its
    /// vector in ARM state with IRQs off.
    fn exception(&mut self, bus: &mut impl ArmBus, mode: u32, vector: u32, lr: u32) {
        let old = self.cpsr;
        self.set_cpsr(old & !(0x1F | FLAG_T) | mode | FLAG_I);
        self.set_spsr(old);
        self.r[14] = lr;
        self.r[15] = vector;
        self.reload(bus);
    }

    fn undefined(&mut self, bus: &mut impl ArmBus) {
        bus.idle();
        let lr = self.r[15].wrapping_sub(if self.thumb() { 2 } else { 4 });
        self.exception(bus, MODE_UND, 0x04, lr);
    }

    fn swi(&mut self, bus: &mut impl ArmBus) {
        let lr = self.r[15].wrapping_sub(if self.thumb() { 2 } else { 4 });
        self.exception(bus, MODE_SVC, 0x08, lr);
    }

    fn condition(&self, cond: u32) -> bool {
        let (n, z, c, v) = (self.flag(FLAG_N), self.flag(FLAG_Z), self.flag(FLAG_C), self.flag(FLAG_V));
        match cond {
            0x0 => z,
            0x1 => !z,
            0x2 => c,
            0x3 => !c,
            0x4 => n,
            0x5 => !n,
            0x6 => v,
            0x7 => !v,
            0x8 => c && !z,
            0x9 => !c || z,
            0xA => n == v,
            0xB => n != v,
            0xC => !z && n == v,
            0xD => z || n != v,
            0xE => true,
            // "Never" on this CPU.
            _ => false,
        }
    }

    /// Run one instruction, or take an interrupt.
    pub fn step(&mut self, bus: &mut impl ArmBus) {
        if self.irq && !self.flag(FLAG_I) {
            // The fetch that was under way goes ahead, and is thrown away.
            let lr = if self.thumb() {
                bus.read16(self.r[15] & !1, Access::code(self.fetch_seq));
                self.r[15]
            } else {
                bus.read32(self.r[15] & !3, Access::code(self.fetch_seq));
                self.r[15].wrapping_sub(4)
            };
            self.exception(bus, MODE_IRQ, 0x18, lr);
            return;
        }
        let op = self.pipeline[0];
        self.pipeline[0] = self.pipeline[1];
        let access = Access::code(self.fetch_seq);
        self.fetch_seq = true;
        if self.thumb() {
            self.pipeline[1] = bus.read16(self.r[15] & !1, access) as u32;
            self.thumb_op(bus, op);
        } else {
            self.pipeline[1] = bus.read32(self.r[15] & !3, access);
            if self.condition(op >> 28) {
                self.arm_op(bus, op);
            } else {
                self.advance();
            }
        }
    }

    /// The internal cycles of a multiply: one for each byte of the
    /// multiplier that isn't just the sign carried on.
    /// Says whether it took all four.
    fn multiply_cycles(bus: &mut impl ArmBus, mut multiplier: u32, signed: bool) -> bool {
        let mut mask = 0xFFFF_FF00u32;
        bus.idle();
        loop {
            multiplier &= mask;
            if multiplier == 0 || (signed && multiplier == mask) {
                break;
            }
            mask <<= 8;
            bus.idle();
        }
        mask == 0
    }

    /// `a + b + carry`, with all four flags.
    fn add(&mut self, a: u32, b: u32, carry: bool, set: bool) -> u32 {
        let wide = a as u64 + b as u64 + carry as u64;
        let out = wide as u32;
        if set {
            self.set_nz(out);
            self.set_flag(FLAG_C, wide >> 32 != 0);
            self.set_flag(FLAG_V, (!(a ^ b) & (a ^ out)) >> 31 != 0);
        }
        out
    }

    /// `a - b - !carry`.
    fn sub(&mut self, a: u32, b: u32, carry: bool, set: bool) -> u32 {
        self.add(a, !b, carry, set)
    }

    fn arm_op(&mut self, bus: &mut impl ArmBus, op: u32) {
        match ARM[(op >> 16 & 0xFF0 | op >> 4 & 0xF) as usize] {
            Arm::DataProc => self.arm_data_proc(bus, op),
            Arm::Mul => self.arm_mul(bus, op),
            Arm::MulLong => self.arm_mul_long(bus, op),
            Arm::Swap => self.arm_swap(bus, op),
            Arm::Bx => {
                let to = self.r[(op & 0xF) as usize];
                self.set_flag(FLAG_T, to & 1 != 0);
                self.r[15] = to & !1;
                self.reload(bus);
            }
            Arm::Mrs => {
                let rd = (op >> 12 & 0xF) as usize;
                self.r[rd] = if op & 1 << 22 != 0 { self.spsr() } else { self.cpsr };
                self.advance();
            }
            Arm::MsrReg => self.arm_msr(op, self.r[(op & 0xF) as usize]),
            Arm::MsrImm => self.arm_msr(op, (op & 0xFF).rotate_right((op >> 8 & 0xF) * 2)),
            Arm::Half => self.arm_half(bus, op),
            Arm::Single => self.arm_single(bus, op),
            Arm::Block => self.arm_block(bus, op),
            Arm::Branch => {
                let offset = ((op << 8) as i32 >> 6) as u32;
                if op & 1 << 24 != 0 {
                    self.r[14] = self.r[15].wrapping_sub(4);
                }
                self.r[15] = self.r[15].wrapping_add(offset);
                self.reload(bus);
            }
            Arm::Swi => self.swi(bus),
            Arm::Undefined => self.undefined(bus),
        }
    }

    fn arm_data_proc(&mut self, bus: &mut impl ArmBus, op: u32) {
        let (rn, rd) = ((op >> 16 & 0xF) as usize, (op >> 12 & 0xF) as usize);
        let (code, set) = (op >> 21 & 0xF, op & 1 << 20 != 0);
        let carry = self.flag(FLAG_C);
        let mut a = self.r[rn];
        let (b, shift_carry) = if op & 1 << 25 != 0 {
            let rot = (op >> 8 & 0xF) * 2;
            let v = (op & 0xFF).rotate_right(rot);
            (v, if rot == 0 { carry } else { v >> 31 != 0 })
        } else {
            let rm = (op & 0xF) as usize;
            let kind = op >> 5 & 3;
            if op & 1 << 4 != 0 {
                // Shifted by a register: a cycle to read it, by when R15
                // has moved on.
                bus.idle();
                self.fetch_seq = false;
                let ahead = |cpu: &Cpu, i: usize| cpu.r[i].wrapping_add(if i == 15 { 4 } else { 0 });
                a = ahead(self, rn);
                let n = self.r[(op >> 8 & 0xF) as usize] & 0xFF;
                shift_reg(kind, ahead(self, rm), n, carry)
            } else {
                shift_imm(kind, self.r[rm], op >> 7 & 0x1F, carry)
            }
        };
        // With R15 as the destination, S also brings CPSR back from the
        // saved one, which then replaces these flags. User and system mode
        // have none saved, and keep them.
        let flags = set;
        let logic = |cpu: &mut Cpu, v: u32| {
            if flags {
                cpu.set_nz(v);
                cpu.set_flag(FLAG_C, shift_carry);
            }
            v
        };
        let out = match code {
            0x0 | 0x8 => logic(self, a & b),
            0x1 | 0x9 => logic(self, a ^ b),
            0x2 | 0xA => self.sub(a, b, true, flags),
            0x3 => self.sub(b, a, true, flags),
            0x4 | 0xB => self.add(a, b, false, flags),
            0x5 => self.add(a, b, carry, flags),
            0x6 => self.sub(a, b, carry, flags),
            0x7 => self.sub(b, a, carry, flags),
            0xC => logic(self, a | b),
            0xD => logic(self, b),
            0xE => logic(self, a & !b),
            _ => logic(self, !b),
        };
        if set && rd == 15 {
            let spsr = self.spsr();
            self.set_cpsr(spsr);
        }
        if (0x8..=0xB).contains(&code) {
            // The compares write no register.
            self.advance();
        } else {
            self.r[rd] = out;
            if rd == 15 {
                self.reload(bus);
            } else {
                self.advance();
            }
        }
    }

    fn arm_mul(&mut self, bus: &mut impl ArmBus, op: u32) {
        let (rd, rn) = ((op >> 16 & 0xF) as usize, (op >> 12 & 0xF) as usize);
        // R15 has moved on before any operand is read.
        self.advance();
        let (rs, rm) = (self.r[(op >> 8 & 0xF) as usize], self.r[(op & 0xF) as usize]);
        let accumulate = op & 1 << 21 != 0;
        let add = if accumulate { self.r[rn] } else { 0 };
        let full = Self::multiply_cycles(bus, rs, true);
        if accumulate {
            bus.idle();
        }
        let out = rm.wrapping_mul(rs).wrapping_add(add);
        if op & 1 << 20 != 0 {
            self.set_nz(out);
            self.set_flag(FLAG_C, if full { multiply_carry_simple(rs) } else { multiply_carry_lo(rm, rs, add) });
        }
        self.fetch_seq = false;
        self.r[rd] = out;
        if rd == 15 {
            self.reload(bus);
        }
    }

    fn arm_mul_long(&mut self, bus: &mut impl ArmBus, op: u32) {
        let (hi, lo) = ((op >> 16 & 0xF) as usize, (op >> 12 & 0xF) as usize);
        // R15 has moved on before any operand is read.
        self.advance();
        let (rs, rm) = (self.r[(op >> 8 & 0xF) as usize], self.r[(op & 0xF) as usize]);
        let (signed, accumulate) = (op & 1 << 22 != 0, op & 1 << 21 != 0);
        let add = if accumulate { (self.r[hi] as u64) << 32 | self.r[lo] as u64 } else { 0 };
        let full = Self::multiply_cycles(bus, rs, signed);
        bus.idle();
        if accumulate {
            bus.idle();
        }
        let product = if signed { (rm as i32 as i64).wrapping_mul(rs as i32 as i64) as u64 } else { rm as u64 * rs as u64 };
        let out = product.wrapping_add(add);
        if op & 1 << 20 != 0 {
            self.set_flag(FLAG_N, out >> 63 != 0);
            self.set_flag(FLAG_Z, out == 0);
            let carry = if full { multiply_carry_hi(signed, rm, rs, (add >> 32) as u32) } else { multiply_carry_lo(rm, rs, add as u32) };
            self.set_flag(FLAG_C, carry);
        }
        self.fetch_seq = false;
        self.r[lo] = out as u32;
        self.r[hi] = (out >> 32) as u32;
        if hi == 15 || lo == 15 {
            self.reload(bus);
        }
    }

    fn arm_swap(&mut self, bus: &mut impl ArmBus, op: u32) {
        let (rn, rd, rm) = ((op >> 16 & 0xF) as usize, (op >> 12 & 0xF) as usize, (op & 0xF) as usize);
        // R15 has moved on before any operand is read.
        self.advance();
        let (addr, value) = (self.r[rn], self.r[rm]);
        let old = if op & 1 << 22 != 0 {
            let old = bus.read8(addr, Access::N) as u32;
            bus.write8(addr, value as u8, Access::N);
            old
        } else {
            let old = bus.read32(addr, Access::N).rotate_right((addr & 3) * 8);
            bus.write32(addr, value, Access::N);
            old
        };
        bus.idle();
        self.fetch_seq = false;
        self.r[rd] = old;
        if rd == 15 {
            self.reload(bus);
        }
    }

    fn arm_msr(&mut self, op: u32, value: u32) {
        // On to the next ARM instruction first: the write can set the
        // Thumb bit, and the pipeline still holds ARM ones.
        self.advance();
        let mut mask = 0;
        for (bit, field) in [(19, 0xFF00_0000u32), (18, 0x00FF_0000), (17, 0x0000_FF00), (16, 0x0000_00FF)] {
            if op & 1 << bit != 0 {
                mask |= field;
            }
        }
        if op & 1 << 22 != 0 {
            let spsr = self.spsr();
            self.set_spsr(spsr & !mask | value & mask);
        } else {
            // User mode reaches only the flags.
            if self.cpsr & 0x1F == MODE_USR {
                mask &= 0xFF00_0000;
            }
            self.set_cpsr(self.cpsr & !mask | value & mask);
        }
    }

    fn arm_single(&mut self, bus: &mut impl ArmBus, op: u32) {
        let (rn, rd) = ((op >> 16 & 0xF) as usize, (op >> 12 & 0xF) as usize);
        let (pre, up, byte, load) = (op & 1 << 24 != 0, op & 1 << 23 != 0, op & 1 << 22 != 0, op & 1 << 20 != 0);
        let writeback = !pre || op & 1 << 21 != 0;
        let offset = if op & 1 << 25 != 0 { shift_imm(op >> 5 & 3, self.r[(op & 0xF) as usize], op >> 7 & 0x1F, self.flag(FLAG_C)).0 } else { op & 0xFFF };
        let base = self.r[rn];
        let moved = if up { base.wrapping_add(offset) } else { base.wrapping_sub(offset) };
        let addr = if pre { moved } else { base };
        // R15 as a base that's written back has moved on by then.
        let moved = moved.wrapping_add(if rn == 15 { 4 } else { 0 });
        self.fetch_seq = false;
        if load {
            let value = if byte { bus.read8(addr, Access::N) as u32 } else { bus.read32(addr, Access::N).rotate_right((addr & 3) * 8) };
            if writeback {
                self.r[rn] = moved;
            }
            bus.idle();
            self.r[rd] = value;
            if rd == 15 || (writeback && rn == 15) {
                self.reload(bus);
            } else {
                self.advance();
            }
        } else {
            // R15 has moved on by the time it's stored.
            let value = self.r[rd].wrapping_add(if rd == 15 { 4 } else { 0 });
            if byte {
                bus.write8(addr, value as u8, Access::N);
            } else {
                bus.write32(addr, value, Access::N);
            }
            if writeback {
                self.r[rn] = moved;
            }
            if writeback && rn == 15 {
                self.reload(bus);
            } else {
                self.advance();
            }
        }
    }

    fn arm_half(&mut self, bus: &mut impl ArmBus, op: u32) {
        let (rn, rd) = ((op >> 16 & 0xF) as usize, (op >> 12 & 0xF) as usize);
        let (pre, up, load) = (op & 1 << 24 != 0, op & 1 << 23 != 0, op & 1 << 20 != 0);
        let writeback = !pre || op & 1 << 21 != 0;
        let offset = if op & 1 << 22 != 0 { op >> 4 & 0xF0 | op & 0xF } else { self.r[(op & 0xF) as usize] };
        let base = self.r[rn];
        let moved = if up { base.wrapping_add(offset) } else { base.wrapping_sub(offset) };
        let addr = if pre { moved } else { base };
        // R15 as a base that's written back has moved on by then.
        let moved = moved.wrapping_add(if rn == 15 { 4 } else { 0 });
        let kind = op >> 5 & 3;
        self.fetch_seq = false;
        if load {
            let value = match kind {
                // Unsigned halfword; from an odd address its bytes come swapped.
                1 => (bus.read16(addr, Access::N) as u32).rotate_right((addr & 1) * 8),
                2 => bus.read8(addr, Access::N) as i8 as u32,
                // Signed halfword; from an odd address, the byte there.
                _ if addr & 1 != 0 => (bus.read16(addr, Access::N) >> 8) as i8 as u32,
                _ => bus.read16(addr, Access::N) as i16 as u32,
            };
            if writeback {
                self.r[rn] = moved;
            }
            bus.idle();
            self.r[rd] = value;
            if rd == 15 || (writeback && rn == 15) {
                self.reload(bus);
            } else {
                self.advance();
            }
        } else {
            // Only the halfword store exists; the other two came with
            // later CPUs, and here do nothing but move the base.
            if kind == 1 {
                let value = self.r[rd].wrapping_add(if rd == 15 { 4 } else { 0 });
                bus.write16(addr, value as u16, Access::N);
            }
            if writeback {
                self.r[rn] = moved;
            }
            if writeback && rn == 15 {
                self.reload(bus);
            } else {
                self.advance();
            }
        }
    }

    // The index is the register's number.
    #[allow(clippy::needless_range_loop)]
    fn arm_block(&mut self, bus: &mut impl ArmBus, op: u32) {
        let rn = (op >> 16 & 0xF) as usize;
        let (pre, up, load) = (op & 1 << 24 != 0, op & 1 << 23 != 0, op & 1 << 20 != 0);
        let writeback = op & 1 << 21 != 0;
        let mut list = op & 0xFFFF;
        // An empty list moves R15 alone, and the base by 16 registers.
        let bytes = if list == 0 { 0x40 } else { list.count_ones() * 4 };
        if list == 0 {
            list = 0x8000;
        }
        // The user's registers, unless it's a load that brings CPSR back.
        let user = op & 1 << 22 != 0 && !(load && list & 0x8000 != 0);
        let base = self.r[rn];
        let moved = if up { base.wrapping_add(bytes) } else { base.wrapping_sub(bytes) };
        // For the user's registers the CPU is in user mode while it moves
        // them, so a changed base is the user's too.
        let mode = self.cpsr & 0x1F;
        if user {
            self.set_cpsr(self.cpsr & !0x1F | MODE_USR);
        }
        // Whichever way it counts, the lowest register goes to the lowest address.
        let mut addr = match (up, pre) {
            (true, true) => base.wrapping_add(4),
            (true, false) => base,
            (false, true) => moved,
            (false, false) => moved.wrapping_add(4),
        };
        self.fetch_seq = false;
        let mut first = true;
        if load {
            if writeback {
                self.r[rn] = moved;
            }
            for i in 0..16 {
                if list & 1 << i == 0 {
                    continue;
                }
                self.r[i] = bus.read32(addr, Access::data(!first));
                addr = addr.wrapping_add(4);
                first = false;
            }
            bus.idle();
            if user {
                self.set_cpsr(self.cpsr & !0x1F | mode);
            }
            if list & 0x8000 != 0 {
                if op & 1 << 22 != 0 {
                    let spsr = self.spsr();
                    self.set_cpsr(spsr);
                }
                self.reload(bus);
            } else if writeback && rn == 15 {
                // The new base is where it carries on.
                self.reload(bus);
            } else {
                self.advance();
            }
        } else {
            // R15 has moved on by the time it's stored.
            self.advance();
            for i in 0..16 {
                if list & 1 << i == 0 {
                    continue;
                }
                bus.write32(addr, self.r[i], Access::data(!first));
                // The base changes after the first store: stored first,
                // it's the old one.
                if first && writeback {
                    self.r[rn] = moved;
                }
                addr = addr.wrapping_add(4);
                first = false;
            }
            if user {
                self.set_cpsr(self.cpsr & !0x1F | mode);
            }
            if writeback && rn == 15 {
                self.reload(bus);
            }
        }
    }

    fn thumb_op(&mut self, bus: &mut impl ArmBus, op: u32) {
        let (rd, rs) = ((op & 7) as usize, (op >> 3 & 7) as usize);
        match THUMB[(op >> 6) as usize] {
            Thumb::ShiftImm => {
                let (out, carry) = shift_imm(op >> 11 & 3, self.r[rs], op >> 6 & 0x1F, self.flag(FLAG_C));
                self.set_nz(out);
                self.set_flag(FLAG_C, carry);
                self.r[rd] = out;
                self.advance();
            }
            Thumb::AddSub => {
                let b = if op & 1 << 10 != 0 { op >> 6 & 7 } else { self.r[(op >> 6 & 7) as usize] };
                self.r[rd] = if op & 1 << 9 != 0 { self.sub(self.r[rs], b, true, true) } else { self.add(self.r[rs], b, false, true) };
                self.advance();
            }
            Thumb::Imm => {
                let (rd, imm) = ((op >> 8 & 7) as usize, op & 0xFF);
                match op >> 11 & 3 {
                    0 => {
                        self.set_nz(imm);
                        self.r[rd] = imm;
                    }
                    1 => {
                        self.sub(self.r[rd], imm, true, true);
                    }
                    2 => self.r[rd] = self.add(self.r[rd], imm, false, true),
                    _ => self.r[rd] = self.sub(self.r[rd], imm, true, true),
                }
                self.advance();
            }
            Thumb::Alu => self.thumb_alu(bus, op),
            Thumb::HiReg => {
                let (rd, rs) = ((op & 7 | op >> 4 & 8) as usize, (op >> 3 & 0xF) as usize);
                let (a, b) = (self.r[rd], self.r[rs]);
                match op >> 8 & 3 {
                    0 | 2 => {
                        self.r[rd] = if op >> 8 & 3 == 0 { a.wrapping_add(b) } else { b };
                        if rd == 15 {
                            self.r[15] &= !1;
                            self.reload(bus);
                        } else {
                            self.advance();
                        }
                    }
                    1 => {
                        self.sub(a, b, true, true);
                        self.advance();
                    }
                    _ => {
                        self.set_flag(FLAG_T, b & 1 != 0);
                        self.r[15] = b & !1;
                        self.reload(bus);
                    }
                }
            }
            Thumb::LoadPc => {
                let addr = (self.r[15] & !2).wrapping_add((op & 0xFF) * 4);
                self.thumb_load(bus, (op >> 8 & 7) as usize, addr, 2, false);
            }
            Thumb::LoadStoreReg => {
                let addr = self.r[rs].wrapping_add(self.r[(op >> 6 & 7) as usize]);
                let size = if op & 1 << 10 != 0 { 0 } else { 2 };
                if op & 1 << 11 != 0 {
                    self.thumb_load(bus, rd, addr, size, false);
                } else {
                    self.thumb_store(bus, rd, addr, size);
                }
            }
            Thumb::LoadStoreSign => {
                let addr = self.r[rs].wrapping_add(self.r[(op >> 6 & 7) as usize]);
                match op >> 10 & 3 {
                    0 => self.thumb_store(bus, rd, addr, 1),
                    1 => self.thumb_load(bus, rd, addr, 0, true),
                    2 => self.thumb_load(bus, rd, addr, 1, false),
                    _ => self.thumb_load(bus, rd, addr, 1, true),
                }
            }
            Thumb::LoadStoreImm => {
                let (offset, byte) = (op >> 6 & 0x1F, op & 1 << 12 != 0);
                let addr = self.r[rs].wrapping_add(if byte { offset } else { offset * 4 });
                let size = if byte { 0 } else { 2 };
                if op & 1 << 11 != 0 {
                    self.thumb_load(bus, rd, addr, size, false);
                } else {
                    self.thumb_store(bus, rd, addr, size);
                }
            }
            Thumb::LoadStoreHalf => {
                let addr = self.r[rs].wrapping_add((op >> 6 & 0x1F) * 2);
                if op & 1 << 11 != 0 {
                    self.thumb_load(bus, rd, addr, 1, false);
                } else {
                    self.thumb_store(bus, rd, addr, 1);
                }
            }
            Thumb::LoadStoreSp => {
                let addr = self.r[13].wrapping_add((op & 0xFF) * 4);
                let rd = (op >> 8 & 7) as usize;
                if op & 1 << 11 != 0 {
                    self.thumb_load(bus, rd, addr, 2, false);
                } else {
                    self.thumb_store(bus, rd, addr, 2);
                }
            }
            Thumb::LoadAddr => {
                let base = if op & 1 << 11 != 0 { self.r[13] } else { self.r[15] & !2 };
                self.r[(op >> 8 & 7) as usize] = base.wrapping_add((op & 0xFF) * 4);
                self.advance();
            }
            Thumb::SpAdjust => {
                let by = (op & 0x7F) * 4;
                self.r[13] = if op & 1 << 7 != 0 { self.r[13].wrapping_sub(by) } else { self.r[13].wrapping_add(by) };
                self.advance();
            }
            Thumb::PushPop => self.thumb_push_pop(bus, op),
            Thumb::Block => self.thumb_block(bus, op),
            Thumb::CondBranch => {
                if self.condition(op >> 8 & 0xF) {
                    self.r[15] = self.r[15].wrapping_add(((op & 0xFF) as i8 as i32 * 2) as u32);
                    self.reload(bus);
                } else {
                    self.advance();
                }
            }
            Thumb::Swi => self.swi(bus),
            Thumb::Branch => {
                self.r[15] = self.r[15].wrapping_add((((op & 0x7FF) << 21) as i32 >> 20) as u32);
                self.reload(bus);
            }
            Thumb::BlHigh => {
                self.r[14] = self.r[15].wrapping_add((((op & 0x7FF) << 21) as i32 >> 9) as u32);
                self.advance();
            }
            Thumb::BlLow => {
                let next = self.r[15].wrapping_sub(2) | 1;
                self.r[15] = self.r[14].wrapping_add((op & 0x7FF) << 1) & !1;
                self.r[14] = next;
                self.reload(bus);
            }
            Thumb::Undefined => self.undefined(bus),
        }
    }

    fn thumb_alu(&mut self, bus: &mut impl ArmBus, op: u32) {
        let (rd, rs) = ((op & 7) as usize, (op >> 3 & 7) as usize);
        let (a, b, carry) = (self.r[rd], self.r[rs], self.flag(FLAG_C));
        let code = op >> 6 & 0xF;
        let logic = |cpu: &mut Cpu, v: u32, write: bool| {
            cpu.set_nz(v);
            if write {
                cpu.r[rd] = v;
            }
        };
        match code {
            0x0 => logic(self, a & b, true),
            0x1 => logic(self, a ^ b, true),
            0x2 | 0x3 | 0x4 | 0x7 => {
                // Shifts by a register take a cycle to read it.
                bus.idle();
                self.fetch_seq = false;
                let kind = match code {
                    0x2 => 0,
                    0x3 => 1,
                    0x4 => 2,
                    _ => 3,
                };
                let (out, c) = shift_reg(kind, a, b & 0xFF, carry);
                self.set_flag(FLAG_C, c);
                logic(self, out, true);
            }
            0x5 => self.r[rd] = self.add(a, b, carry, true),
            0x6 => self.r[rd] = self.sub(a, b, carry, true),
            0x8 => logic(self, a & b, false),
            0x9 => self.r[rd] = self.sub(0, b, true, true),
            0xA => {
                self.sub(a, b, true, true);
            }
            0xB => {
                self.add(a, b, false, true);
            }
            0xC => logic(self, a | b, true),
            0xD => {
                // The destination is the multiplier.
                let full = Self::multiply_cycles(bus, a, true);
                self.fetch_seq = false;
                self.set_flag(FLAG_C, if full { multiply_carry_simple(a) } else { multiply_carry_lo(b, a, 0) });
                logic(self, a.wrapping_mul(b), true);
            }
            0xE => logic(self, a & !b, true),
            _ => logic(self, !b, true),
        }
        self.advance();
    }

    /// A load of 1, 2 or 4 bytes (`size` 0, 1, 2), sign-extended or not.
    fn thumb_load(&mut self, bus: &mut impl ArmBus, rd: usize, addr: u32, size: u32, signed: bool) {
        let value = match (size, signed) {
            (0, false) => bus.read8(addr, Access::N) as u32,
            (0, true) => bus.read8(addr, Access::N) as i8 as u32,
            (1, false) => (bus.read16(addr, Access::N) as u32).rotate_right((addr & 1) * 8),
            (1, true) if addr & 1 != 0 => (bus.read16(addr, Access::N) >> 8) as i8 as u32,
            (1, true) => bus.read16(addr, Access::N) as i16 as u32,
            _ => bus.read32(addr, Access::N).rotate_right((addr & 3) * 8),
        };
        bus.idle();
        self.fetch_seq = false;
        self.r[rd] = value;
        self.advance();
    }

    fn thumb_store(&mut self, bus: &mut impl ArmBus, rd: usize, addr: u32, size: u32) {
        let value = self.r[rd];
        match size {
            0 => bus.write8(addr, value as u8, Access::N),
            1 => bus.write16(addr, value as u16, Access::N),
            _ => bus.write32(addr, value, Access::N),
        }
        self.fetch_seq = false;
        self.advance();
    }

    // The index is the register's number.
    #[allow(clippy::needless_range_loop)]
    fn thumb_push_pop(&mut self, bus: &mut impl ArmBus, op: u32) {
        let (pop, extra) = (op & 1 << 11 != 0, op & 1 << 8 != 0);
        // PUSH takes R14 with it, POP takes R15.
        let mut list = op & 0xFF | if extra { if pop { 0x8000 } else { 0x4000 } } else { 0 };
        let bytes = if list == 0 { 0x40 } else { list.count_ones() * 4 };
        if list == 0 {
            list = 0x8000;
        }
        self.fetch_seq = false;
        let mut first = true;
        if pop {
            let mut addr = self.r[13];
            self.r[13] = addr.wrapping_add(bytes);
            for i in 0..16 {
                if list & 1 << i != 0 {
                    self.r[i] = bus.read32(addr, Access::data(!first));
                    addr = addr.wrapping_add(4);
                    first = false;
                }
            }
            bus.idle();
            // A PC that was asked for loses its low bit; the one an empty
            // list brings doesn't.
            if extra {
                self.r[15] &= !1;
            }
            if list & 0x8000 != 0 {
                self.reload(bus);
            } else {
                self.advance();
            }
        } else {
            let mut addr = self.r[13].wrapping_sub(bytes);
            self.r[13] = addr;
            for i in 0..16 {
                if list & 1 << i != 0 {
                    let value = self.r[i].wrapping_add(if i == 15 { 2 } else { 0 });
                    bus.write32(addr, value, Access::data(!first));
                    addr = addr.wrapping_add(4);
                    first = false;
                }
            }
            self.advance();
        }
    }

    // The index is the register's number.
    #[allow(clippy::needless_range_loop)]
    fn thumb_block(&mut self, bus: &mut impl ArmBus, op: u32) {
        let rb = (op >> 8 & 7) as usize;
        let load = op & 1 << 11 != 0;
        let mut list = op & 0xFF;
        let bytes = if list == 0 { 0x40 } else { list.count_ones() * 4 };
        if list == 0 {
            list = 0x8000;
        }
        let mut addr = self.r[rb];
        let moved = addr.wrapping_add(bytes);
        self.fetch_seq = false;
        let mut first = true;
        if load {
            self.r[rb] = moved;
            for i in 0..16 {
                if list & 1 << i != 0 {
                    self.r[i] = bus.read32(addr, Access::data(!first));
                    addr = addr.wrapping_add(4);
                    first = false;
                }
            }
            bus.idle();
            if list & 0x8000 != 0 {
                self.reload(bus);
            } else {
                self.advance();
            }
        } else {
            for i in 0..16 {
                if list & 1 << i != 0 {
                    let value = self.r[i].wrapping_add(if i == 15 { 2 } else { 0 });
                    bus.write32(addr, value, Access::data(!first));
                    if first {
                        self.r[rb] = moved;
                    }
                    addr = addr.wrapping_add(4);
                    first = false;
                }
            }
            self.advance();
        }
    }

    pub fn save(&self, w: &mut StateWriter) {
        for v in self.r {
            w.u32(v);
        }
        w.u32(self.cpsr);
        for v in self.spsr {
            w.u32(v);
        }
        for pair in self.banked {
            w.u32(pair[0]);
            w.u32(pair[1]);
        }
        for v in self.fiq_high.into_iter().chain(self.usr_high).chain(self.pipeline) {
            w.u32(v);
        }
        w.bool(self.fetch_seq);
        w.bool(self.irq);
    }

    pub fn load(&mut self, r: &mut StateReader) -> Result<(), StateError> {
        for v in &mut self.r {
            *v = r.u32()?;
        }
        self.cpsr = r.u32()?;
        for v in &mut self.spsr {
            *v = r.u32()?;
        }
        for pair in &mut self.banked {
            *pair = [r.u32()?, r.u32()?];
        }
        for v in self.fiq_high.iter_mut().chain(&mut self.usr_high).chain(&mut self.pipeline) {
            *v = r.u32()?;
        }
        self.fetch_seq = r.bool()?;
        self.irq = r.bool()?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 64 KiB of memory, and a record of the cycles.
    struct Mem {
        bytes: Vec<u8>,
        /// 'N' or 'S' for an access, lower case for a fetch; 'I' for an
        /// internal cycle.
        cycles: String,
    }

    impl Mem {
        fn with_arm(code: &[u32]) -> Self {
            let mut bytes = vec![0; 0x10000];
            for (i, op) in code.iter().enumerate() {
                bytes[i * 4..i * 4 + 4].copy_from_slice(&op.to_le_bytes());
            }
            Self { bytes, cycles: String::new() }
        }

        fn with_thumb(code: &[u16]) -> Self {
            let mut bytes = vec![0; 0x10000];
            for (i, op) in code.iter().enumerate() {
                bytes[i * 2..i * 2 + 2].copy_from_slice(&op.to_le_bytes());
            }
            Self { bytes, cycles: String::new() }
        }

        fn note(&mut self, a: Access) {
            self.cycles.push(match (a.seq, a.code) {
                (false, false) => 'N',
                (true, false) => 'S',
                (false, true) => 'n',
                (true, true) => 's',
            });
        }
    }

    impl ArmBus for Mem {
        fn read8(&mut self, addr: u32, a: Access) -> u8 {
            self.note(a);
            self.bytes[addr as usize & 0xFFFF]
        }
        fn read16(&mut self, addr: u32, a: Access) -> u16 {
            self.note(a);
            let at = addr as usize & 0xFFFE;
            u16::from_le_bytes([self.bytes[at], self.bytes[at + 1]])
        }
        fn read32(&mut self, addr: u32, a: Access) -> u32 {
            self.note(a);
            let at = addr as usize & 0xFFFC;
            u32::from_le_bytes(self.bytes[at..at + 4].try_into().unwrap())
        }
        fn write8(&mut self, addr: u32, v: u8, a: Access) {
            self.note(a);
            self.bytes[addr as usize & 0xFFFF] = v;
        }
        fn write16(&mut self, addr: u32, v: u16, a: Access) {
            self.note(a);
            let at = addr as usize & 0xFFFE;
            self.bytes[at..at + 2].copy_from_slice(&v.to_le_bytes());
        }
        fn write32(&mut self, addr: u32, v: u32, a: Access) {
            self.note(a);
            let at = addr as usize & 0xFFFC;
            self.bytes[at..at + 4].copy_from_slice(&v.to_le_bytes());
        }
        fn idle(&mut self) {
            self.cycles.push('I');
        }
    }

    /// A CPU in system mode at address 0, and the cycles of its first
    /// `steps` instructions.
    fn run(mem: &mut Mem, thumb: bool, steps: usize) -> Cpu {
        let mut cpu = Cpu::new();
        cpu.set_cpsr(MODE_SYS | if thumb { FLAG_T } else { 0 });
        cpu.r[13] = 0x8000;
        cpu.jump(mem, 0);
        mem.cycles.clear();
        for _ in 0..steps {
            cpu.step(mem);
        }
        cpu
    }

    #[test]
    fn r15_reads_two_instructions_ahead() {
        // MOV R0, PC ; (ARM)
        let mut mem = Mem::with_arm(&[0xE1A0_000F]);
        let cpu = run(&mut mem, false, 1);
        assert_eq!(cpu.r[0], 8);
        assert_eq!(cpu.pc(), 4);
        // MOV R0, PC (Thumb, the high-register form)
        let mut mem = Mem::with_thumb(&[0x4678]);
        let cpu = run(&mut mem, true, 1);
        assert_eq!(cpu.r[0], 4);
    }

    #[test]
    fn each_kind_of_instruction_takes_its_cycles() {
        // MOV R0, #1 ; LDR R1, [R0] ; STR R1, [R0] ; MUL R2, R0, R0 ; B +0
        let mut mem = Mem::with_arm(&[0xE3A0_0001, 0xE590_1000, 0xE580_1000, 0xE002_0090, 0xEAFF_FFFE]);
        run(&mut mem, false, 5);
        // A fetch each; the load a read and an internal cycle, with the
        // fetch after it not sequential; the store a write; the multiply
        // one internal cycle for a small number; the branch two more fetches.
        assert_eq!(mem.cycles, "s sNI nN nI nns".replace(' ', ""));
    }

    #[test]
    fn shifts_by_32_and_more() {
        assert_eq!(lsl(1, 32, false), (0, true));
        assert_eq!(lsl(1, 33, true), (0, false));
        assert_eq!(lsr(0x8000_0000, 32, false), (0, true));
        assert_eq!(asr(0x8000_0000, 40, false), (0xFFFF_FFFF, true));
        assert_eq!(ror(0x8000_0001, 32, false), (0x8000_0001, true));
        assert_eq!(shift_imm(1, 0x8000_0000, 0, false), (0, true), "LSR #0 is LSR #32");
        assert_eq!(shift_imm(3, 3, 0, true), (0x8000_0001, true), "ROR #0 is RRX");
        assert_eq!(shift_reg(1, 5, 0, true), (5, true), "by a register, 0 changes nothing");
    }

    #[test]
    fn flags_of_add_and_subtract() {
        let mut cpu = Cpu::new();
        assert_eq!(cpu.add(0x7FFF_FFFF, 1, false, true), 0x8000_0000);
        assert_eq!(cpu.cpsr & 0xF000_0000, FLAG_N | FLAG_V);
        assert_eq!(cpu.sub(5, 5, true, true), 0);
        assert_eq!(cpu.cpsr & 0xF000_0000, FLAG_Z | FLAG_C, "no borrow is carry set");
        assert_eq!(cpu.sub(0, 1, true, true), 0xFFFF_FFFF);
        assert_eq!(cpu.cpsr & 0xF000_0000, FLAG_N);
    }

    #[test]
    fn modes_keep_their_own_registers() {
        let mut cpu = Cpu::new();
        cpu.set_cpsr(MODE_SYS);
        cpu.r[8..15].copy_from_slice(&[8, 9, 10, 11, 12, 13, 14]);
        cpu.set_cpsr(MODE_FIQ);
        cpu.r[8..15].copy_from_slice(&[80, 90, 100, 110, 120, 130, 140]);
        cpu.set_cpsr(MODE_IRQ);
        assert_eq!(cpu.r[8..13], [8, 9, 10, 11, 12], "only FIQ has its own R8 to R12");
        cpu.r[13] = 1300;
        cpu.set_cpsr(MODE_USR);
        assert_eq!(cpu.r[8..15], [8, 9, 10, 11, 12, 13, 14]);
        cpu.set_cpsr(MODE_FIQ);
        assert_eq!(cpu.r[8..15], [80, 90, 100, 110, 120, 130, 140]);
        cpu.set_cpsr(MODE_IRQ);
        assert_eq!(cpu.r[13], 1300);
    }

    #[test]
    fn an_interrupt_saves_where_to_come_back_to() {
        // Three NOPs (MOV R0, R0); the vector at 0x18 returns: SUBS PC, LR, #4.
        let mut mem = Mem::with_arm(&[0xE1A0_0000; 3]);
        mem.bytes[0x18..0x1C].copy_from_slice(&0xE25E_F004u32.to_le_bytes());
        let mut cpu = run(&mut mem, false, 1);
        cpu.irq = true;
        cpu.step(&mut mem);
        assert_eq!((cpu.pc(), cpu.cpsr & 0x1F, cpu.r[14]), (0x18, MODE_IRQ, 8));
        assert!(cpu.flag(FLAG_I));
        cpu.irq = false;
        cpu.step(&mut mem);
        assert_eq!((cpu.pc(), cpu.cpsr & 0x1F), (4, MODE_SYS), "back at the instruction it interrupted");
    }

    #[test]
    fn a_block_store_with_the_base_first_stores_the_old_base() {
        // STMIA R0!, {R0, R1} then STMIA R2!, {R1, R2}
        let mut mem = Mem::with_arm(&[0xE8A0_0003, 0xE8A2_0006]);
        let mut cpu = Cpu::new();
        cpu.set_cpsr(MODE_SYS);
        cpu.jump(&mut mem, 0);
        (cpu.r[0], cpu.r[1], cpu.r[2]) = (0x100, 0x11, 0x200);
        cpu.step(&mut mem);
        cpu.step(&mut mem);
        let word = |at: usize| u32::from_le_bytes(mem.bytes[at..at + 4].try_into().unwrap());
        assert_eq!((word(0x100), word(0x104), cpu.r[0]), (0x100, 0x11, 0x108));
        assert_eq!((word(0x200), word(0x204), cpu.r[2]), (0x11, 0x208, 0x208), "second, it's the new one");
    }

    #[test]
    fn thumb_calls_and_returns() {
        // BL +4 (two halves) ; (skipped) ; BX LR at 8
        let mut mem = Mem::with_thumb(&[0xF000, 0xF802, 0x0000, 0x0000, 0x4770]);
        let mut cpu = run(&mut mem, true, 2);
        assert_eq!((cpu.pc(), cpu.r[14]), (8, 5), "the return address, with the Thumb bit");
        cpu.step(&mut mem);
        assert_eq!(cpu.pc(), 4);
        assert!(cpu.thumb());
    }

    #[test]
    fn unaligned_loads_rotate() {
        // LDR R1, [R0] ; LDRH R2, [R0] ; LDRSH R3, [R0] with R0 = 0x101
        let mut mem = Mem::with_arm(&[0xE590_1000, 0xE1D0_20B0, 0xE1D0_30F0]);
        mem.bytes[0x100..0x104].copy_from_slice(&[0x11, 0x82, 0x33, 0x44]);
        let mut cpu = Cpu::new();
        cpu.set_cpsr(MODE_SYS);
        cpu.jump(&mut mem, 0);
        cpu.r[0] = 0x101;
        for _ in 0..3 {
            cpu.step(&mut mem);
        }
        assert_eq!(cpu.r[1], 0x1144_3382);
        assert_eq!(cpu.r[2], 0x1100_0082);
        assert_eq!(cpu.r[3], 0xFFFF_FF82, "the byte at the odd address, sign-extended");
    }

    #[test]
    fn a_state_comes_back_whole() {
        let mut mem = Mem::with_arm(&[0xE3A0_0001, 0xE3A0_1002]);
        let cpu = run(&mut mem, false, 1);
        let mut w = StateWriter::new();
        cpu.save(&mut w);
        let bytes = w.into_bytes();
        let mut back = Cpu::new();
        back.load(&mut StateReader::new(&bytes)).unwrap();
        assert_eq!(back, cpu);
    }
}
