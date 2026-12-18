//! The console: the CPU and everything on its bus.

use crate::bus::Bus;
use tessera_cpu::mips::Cpu;

/// Where the BIOS hands over to its shell, which shows the logo and the
/// memory card screen (and where emulators load `.exe` files).
pub const SHELL_ENTRY: u32 = 0x8003_0000;

pub struct Psx {
    pub cpu: Cpu,
    pub bus: Bus,
}

impl Psx {
    /// A console with this BIOS, at reset.
    pub fn new(bios: &[u8]) -> Result<Self, String> {
        Ok(Self { cpu: Cpu::new(), bus: Bus::new(bios)? })
    }

    /// One instruction. Two cycles each until real timing arrives.
    pub fn step(&mut self) {
        self.cpu.step(&mut self.bus);
        self.bus.tick(2);
    }

    /// Run until the PC is `pc`, at most `limit` instructions; how many it
    /// took, or `None`.
    pub fn run_to(&mut self, pc: u32, limit: u64) -> Option<u64> {
        for n in 0..limit {
            if self.cpu.pc == pc {
                return Some(n);
            }
            self.step();
        }
        None
    }
}
