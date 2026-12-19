//! Shared intermediate representation and dynamic recompiler, for every
//! system that needs one.
//!
//! Plan:
//! 1. CPU front ends in `tessera-cpu` decode a guest basic block and lower it
//!    into the IR below (one IR, many guest ISAs: MIPS, PPC, ARM, SH, x86).
//! 2. Shared passes run on the IR: constant folding, dead-flag elimination,
//!    register allocation.
//! 3. dynasm-rs emits host code from the IR, one lowering for x86-64 and one
//!    for ARM64, shared by all systems. Chosen over Cranelift in the PS1's
//!    spike (docs/systems/psx/plan.md, decision 2): 15 to 30 times faster to
//!    compile, about 20 KB of binary against 2 to 5 MB, and blocks are
//!    linked by patching bytes we chose.
//! 4. A block cache keyed by guest address stores compiled code; writes to
//!    guest code pages invalidate entries (self-modifying code).
//!
//! The one crate of the core's that touches the OS, and the one place for
//! `unsafe` code: executable memory ([`exec`]: `mmap`, `VirtualAlloc`,
//! `MAP_JIT` on Apple Silicon) and, later, the fault handler for fastmem.

pub mod exec;
pub mod spike;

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
