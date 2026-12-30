//! Shared intermediate representation and dynamic recompiler, for every
//! system that needs one.
//!
//! 1. A CPU front end decodes a guest block and lowers it into the IR
//!    ([`ir`]). There are two, the PS1's R3000A ([`mips`]) and the 32X's
//!    SH-2 ([`sh2`]); they live here, not in `tessera-cpu`, which stays the
//!    interpreter the recompiler checks itself against.
//! 2. Shared passes on the IR come next: register allocation first, then
//!    constant folding and dead-flag elimination as later guests need them.
//! 3. dynasm-rs emits host code from the IR, one lowering for x86-64
//!    (`x64`) and one for ARM64 (`aarch64`), shared by all systems. Chosen
//!    over Cranelift in the PS1's spike (docs/systems/psx/plan.md, decision
//!    2): 15 to 30 times faster to compile, about 20 KB of binary against 2
//!    to 5 MB, and blocks can be linked by patching bytes we chose.
//! 4. A block cache keyed by guest address holds compiled code, with each
//!    guest's own rule for when code has changed.
//!
//! The one crate of the core's that touches the OS, and the one place for
//! `unsafe` code: executable memory ([`exec`]: `mmap`, `VirtualAlloc`,
//! `MAP_JIT` on Apple Silicon), calls into compiled code and back, and,
//! later, the fault handler for fastmem.

#[cfg(target_arch = "aarch64")]
pub mod aarch64;
pub mod exec;
pub mod ir;
pub mod mips;
pub mod sh2;
pub mod spike;
#[cfg(target_arch = "x86_64")]
pub mod x64;

/// The lowering for the processor we're running on, if there is one yet.
mod host {
    #[cfg(target_arch = "aarch64")]
    pub use crate::aarch64::{Entry, lower};
    #[cfg(target_arch = "x86_64")]
    pub use crate::x64::{Entry, lower};
    pub const SUPPORTED: bool = cfg!(any(target_arch = "x86_64", target_arch = "aarch64"));

    #[cfg(not(any(target_arch = "x86_64", target_arch = "aarch64")))]
    pub type Entry = unsafe extern "C" fn(*mut u8, *mut u8);
    #[cfg(not(any(target_arch = "x86_64", target_arch = "aarch64")))]
    pub fn lower(_: &crate::ir::Block) -> Result<(Vec<u8>, usize), String> {
        Err("no lowering for this processor yet".into())
    }
}
