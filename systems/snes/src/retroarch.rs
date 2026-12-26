//! Saves for RetroArch's Super Nintendo cores. They all keep the
//! cartridge's RAM as it is, as Tessera does, so a save is the same bytes
//! either way.

use tessera_core::CoreSave;

/// RetroArch's Super Nintendo cores.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Core {
    Snes9x,
    Bsnes,
    MesenS,
}

impl Core {
    pub const ALL: [Core; 3] = [Core::Snes9x, Core::Bsnes, Core::MesenS];

    /// The core's name, which RetroArch also names its saves folder after.
    pub fn name(self) -> &'static str {
        match self {
            Core::Snes9x => "Snes9x",
            Core::Bsnes => "bsnes",
            Core::MesenS => "Mesen-S",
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
