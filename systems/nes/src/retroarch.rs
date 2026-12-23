//! Saves for RetroArch's NES cores. They all keep the cartridge's RAM as it
//! is, as Tessera does, so a save is the same bytes either way.

use tessera_core::CoreSave;

/// RetroArch's NES cores.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Core {
    Fceumm,
    Nestopia,
    Mesen,
    QuickNes,
}

impl Core {
    pub const ALL: [Core; 4] = [Core::Fceumm, Core::Nestopia, Core::Mesen, Core::QuickNes];

    /// The core's name, which RetroArch also names its saves folder after.
    pub fn name(self) -> &'static str {
        match self {
            Core::Fceumm => "FCEUmm",
            Core::Nestopia => "Nestopia",
            Core::Mesen => "Mesen",
            Core::QuickNes => "QuickNES",
        }
    }
}

/// Tessera's `.sav`, as the cores keep it.
pub fn export(sav: &[u8]) -> CoreSave {
    CoreSave { srm: sav.to_vec(), rtc: None, written: None }
}

/// A core's save, as Tessera keeps it.
pub fn import(save: &CoreSave) -> Vec<u8> {
    save.srm.clone()
}
