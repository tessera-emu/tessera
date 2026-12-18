//! The JIT spike (docs/systems/psx/plan.md, step 1): blocks of R3000A ALU
//! instructions compiled with dynasm-rs, run from [`ExecMemory`] and
//! patched in place. It chose the backend (decision 2: dynasm-rs over
//! Cranelift) and proves executable memory on each OS; the real
//! recompiler (step 6) replaces it.
//!
//! A block is straight-line ALU code over the guest's 32 registers, kept
//! in memory as `[u32; 32]`; it returns the guest PC to continue at.
//! Loads, stores, branches and exceptions come with the real recompiler.

pub mod asm;

use crate::exec::ExecMemory;

/// A three-register ALU operation: rd = rs op rt.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RegOp {
    Addu,
    Subu,
    And,
    Or,
    Xor,
    Nor,
    Slt,
    Sltu,
    /// rd = rt << (rs & 31); the shift amount is rs.
    Sllv,
    Srlv,
    Srav,
}

/// An immediate operation: rt = rs op imm, the immediate already extended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ImmOp {
    Addiu,
    Andi,
    Ori,
    Xori,
    Slti,
    Sltiu,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ShiftOp {
    Sll,
    Srl,
    Sra,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Inst {
    Reg { op: RegOp, rd: u8, rs: u8, rt: u8 },
    Imm { op: ImmOp, rt: u8, rs: u8, imm: u32 },
    Shift { op: ShiftOp, rd: u8, rt: u8, sa: u8 },
    Lui { rt: u8, imm: u32 },
}

impl Inst {
    /// The ALU instructions the spike compiles; `None` for anything else.
    pub fn decode(word: u32) -> Option<Inst> {
        let rs = (word >> 21 & 31) as u8;
        let rt = (word >> 16 & 31) as u8;
        let rd = (word >> 11 & 31) as u8;
        let sa = (word >> 6 & 31) as u8;
        let simm = word as u16 as i16 as i32 as u32;
        let zimm = word & 0xFFFF;
        let reg = |op| Some(Inst::Reg { op, rd, rs, rt });
        let imm = |op, imm| Some(Inst::Imm { op, rt, rs, imm });
        let shift = |op| Some(Inst::Shift { op, rd, rt, sa });
        match word >> 26 {
            0 => match word & 0x3F {
                0x00 => shift(ShiftOp::Sll),
                0x02 => shift(ShiftOp::Srl),
                0x03 => shift(ShiftOp::Sra),
                0x04 => reg(RegOp::Sllv),
                0x06 => reg(RegOp::Srlv),
                0x07 => reg(RegOp::Srav),
                0x21 => reg(RegOp::Addu),
                0x23 => reg(RegOp::Subu),
                0x24 => reg(RegOp::And),
                0x25 => reg(RegOp::Or),
                0x26 => reg(RegOp::Xor),
                0x27 => reg(RegOp::Nor),
                0x2A => reg(RegOp::Slt),
                0x2B => reg(RegOp::Sltu),
                _ => None,
            },
            0x09 => imm(ImmOp::Addiu, simm),
            0x0A => imm(ImmOp::Slti, simm),
            0x0B => imm(ImmOp::Sltiu, simm),
            0x0C => imm(ImmOp::Andi, zimm),
            0x0D => imm(ImmOp::Ori, zimm),
            0x0E => imm(ImmOp::Xori, zimm),
            0x0F => Some(Inst::Lui { rt, imm: zimm << 16 }),
            _ => None,
        }
    }
}

/// A block to compile: its instructions and where the guest goes next.
#[derive(Debug, Clone)]
pub struct Source {
    pub code: Vec<Inst>,
    pub next_pc: u32,
}

/// A compiled block in executable memory.
#[derive(Debug, Clone, Copy)]
pub struct Block {
    pub offset: usize,
    pub len: usize,
    /// Where the exit (`return next_pc`) starts, if the backend knows it,
    /// so it can be patched into a jump to the next block.
    pub exit: Option<usize>,
    /// Where a jump from another block comes in: past the entry code that
    /// sets up registers the previous block already set up.
    pub body: usize,
}

/// What a compiled block is: takes the guest registers, returns the next
/// guest PC.
pub type Entry = unsafe extern "C" fn(*mut u32) -> u32;

impl Block {
    /// Run the block on `regs`.
    ///
    /// # Safety
    /// `mem` must be the memory the block was compiled into, unchanged
    /// since except by [`asm::link`].
    pub unsafe fn run(&self, mem: &ExecMemory, regs: &mut [u32; 32]) -> u32 {
        let entry: Entry = unsafe { std::mem::transmute(mem.address(self.offset)) };
        unsafe { entry(regs.as_mut_ptr()) }
    }
}

/// A deterministic block of `len` random ALU instructions, as MIPS words,
/// for testing and timing. Writes to every register, r0 included.
pub fn random_words(seed: u64, len: usize) -> Vec<u32> {
    let mut s = seed | 1;
    let mut next = move || {
        s ^= s << 13;
        s ^= s >> 7;
        s ^= s << 17;
        s
    };
    const SPECIAL: [u32; 14] = [0x00, 0x02, 0x03, 0x04, 0x06, 0x07, 0x21, 0x23, 0x24, 0x25, 0x26, 0x27, 0x2A, 0x2B];
    const IMMEDIATE: [u32; 7] = [0x09, 0x0A, 0x0B, 0x0C, 0x0D, 0x0E, 0x0F];
    (0..len)
        .map(|_| {
            let r = next();
            let fields = (r as u32) & 0x03FF_FFC0;
            if r >> 63 == 0 {
                fields | SPECIAL[(r >> 40) as usize % SPECIAL.len()]
            } else {
                (IMMEDIATE[(r >> 40) as usize % IMMEDIATE.len()] << 26) | (r as u32 & 0x03FF_FFFF)
            }
        })
        .collect()
}

/// Decode words into a block; panics on anything the spike can't compile.
pub fn source(words: &[u32], pc: u32) -> Source {
    let code = words.iter().map(|&w| Inst::decode(w).unwrap_or_else(|| panic!("{w:08x}"))).collect();
    Source { code, next_pc: pc.wrapping_add(4 * words.len() as u32) }
}
