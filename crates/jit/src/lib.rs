//! Shared intermediate representation and dynamic recompiler (placeholder).
//!
//! Plan:
//! 1. CPU front ends in `tessera-cpu` decode a guest basic block and lower it
//!    into the IR below (one IR, many guest ISAs: MIPS, PPC, ARM, SH, x86).
//! 2. Shared passes run on the IR: constant folding, dead-flag elimination,
//!    register allocation hints.
//! 3. Cranelift compiles the IR to host code (x86_64 or ARM64).
//! 4. A block cache keyed by guest address stores compiled code; writes to
//!    guest code pages invalidate entries (self-modifying code).
//!
//! Host-specific pieces live behind `cfg`: executable memory allocation
//! (`mmap` / `VirtualAlloc` / `MAP_JIT` on Apple Silicon) and the fault
//! handler used for fastmem.

/// A virtual register in the IR. Front ends map guest registers onto these.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct VReg(pub u32);

/// Starting point for the IR; will grow as the PS1 front end lands.
#[derive(Debug, Clone, PartialEq)]
pub enum Op {
    Const { dst: VReg, value: u64 },
    Add { dst: VReg, a: VReg, b: VReg },
    Load { dst: VReg, addr: VReg, size: u8 },
    Store { addr: VReg, value: VReg, size: u8 },
    /// Leave the block and continue at a guest address.
    Exit { next_pc: VReg },
}

/// A translated guest basic block.
#[derive(Debug, Clone, Default)]
pub struct Block {
    pub guest_pc: u64,
    pub ops: Vec<Op>,
    /// Guest cycles the block costs, charged to the scheduler on exit.
    pub cycles: u32,
}
