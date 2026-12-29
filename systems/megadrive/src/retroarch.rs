//! Saves for RetroArch's Genesis cores. All three keep battery memory as
//! Tessera does: a byte for each address, those the chip isn't on
//! included, and a serial memory as it is. They differ in what they put
//! in the unused bytes and in how much of the end they leave off, which
//! loading a save here allows for.

use tessera_core::CoreSave;

/// RetroArch's Genesis cores.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Core {
    GenesisPlusGx,
    PicoDrive,
    BlastEm,
}

impl Core {
    pub const ALL: [Core; 3] = [Core::GenesisPlusGx, Core::PicoDrive, Core::BlastEm];

    /// The core's name, which RetroArch also names its saves folder after.
    pub fn name(self) -> &'static str {
        match self {
            Core::GenesisPlusGx => "Genesis Plus GX",
            Core::PicoDrive => "PicoDrive",
            Core::BlastEm => "BlastEm",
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
