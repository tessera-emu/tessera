/// A block of emulated memory exposed to tools: cheat engines, the memory
/// viewer, the debugger and RetroAchievements all address memory as
/// `(region id, offset)`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MemoryRegion {
    /// Stable identifier used in cheat files and config, e.g. `"wram"`.
    pub id: &'static str,
    /// Human-readable name, e.g. `"Work RAM"`.
    pub name: &'static str,
    /// Size in bytes.
    pub size: usize,
    /// Where offset 0 appears in the guest's address space, for display.
    pub guest_base: u64,
    pub writable: bool,
}
