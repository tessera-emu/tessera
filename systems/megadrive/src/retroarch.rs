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

/// A Sega CD game's save, as PicoDrive keeps it: the console's 8 KB, as
/// they are. The memory cartridge's stays here. (Genesis Plus GX keeps
/// the same 8 KB in a `.brm` file of its own, which loads here as it is
/// under the save's name.)
pub fn export_cd(sav: &[u8]) -> CoreSave {
    CoreSave { srm: sav[..sav.len().min(crate::cd::BACKUP)].to_vec(), rtc: None, written: None }
}

/// PicoDrive's save of a Sega CD game, as Tessera keeps it: the
/// console's memory, with the cartridge's left as it is.
pub fn import_cd(save: &CoreSave) -> Result<Vec<u8>, String> {
    if save.srm.len() != crate::cd::BACKUP {
        return Err(format!("a Sega CD's memory is {} bytes; this save is {}", crate::cd::BACKUP, save.srm.len()));
    }
    Ok(save.srm.clone())
}
