//! Saves for RetroArch's Super Nintendo cores. They all keep the
//! cartridge's RAM as it is, as Tessera does, so a save is the same bytes
//! either way. A cartridge's clock is the exception: Tessera keeps its 16
//! bytes after the RAM, and bsnes in a file of its own, in the same form.
//! The other cores' clock files are in forms of their own and are left.

use tessera_core::CoreSave;

use crate::rtc::SAVED;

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
pub fn export(core: Core, sav: &[u8]) -> CoreSave {
    // Save memory comes in whole kilobytes: 16 bytes over is a clock.
    match sav.split_last_chunk::<SAVED>() {
        Some((ram, clock)) if sav.len() % 0x400 == SAVED => CoreSave { srm: ram.to_vec(), rtc: (core == Core::Bsnes).then(|| clock.to_vec()), written: None },
        _ => CoreSave { srm: sav.to_vec(), rtc: None, written: None },
    }
}

/// A core's save, as Tessera keeps it.
pub fn import(core: Core, save: &CoreSave) -> Vec<u8> {
    let mut sav = save.srm.clone();
    if let Some(clock) = save.rtc.as_ref().filter(|clock| core == Core::Bsnes && clock.len() == SAVED) {
        sav.extend(clock);
    }
    sav
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_clock_goes_to_a_file_of_its_own_and_back() {
        let plain = vec![7u8; 0x2000];
        assert_eq!(export(Core::Bsnes, &plain), CoreSave { srm: plain.clone(), rtc: None, written: None });
        let mut clocked = plain.clone();
        clocked.extend(1..=16u8);
        let theirs = export(Core::Bsnes, &clocked);
        assert_eq!((theirs.srm.len(), theirs.rtc.as_deref()), (0x2000, Some(&clocked[0x2000..])));
        assert_eq!(import(Core::Bsnes, &theirs), clocked);
        // Another core's clock file is in a form of its own: the clock
        // stays behind, either way.
        assert_eq!(export(Core::Snes9x, &clocked), CoreSave { srm: plain.clone(), rtc: None, written: None });
        assert_eq!(import(Core::Snes9x, &theirs), plain);
        assert_eq!(import(Core::Bsnes, &CoreSave { rtc: Some(vec![0; 20]), ..theirs }), plain);
    }
}
