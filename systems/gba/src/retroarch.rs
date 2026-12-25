//! Saves for RetroArch's Game Boy Advance cores.
//!
//! They all keep what the save chip holds as it is, an EEPROM's bytes in
//! the order its bits go down the wire, as Tessera does. What differs is
//! the file's length: mGBA and VBA-M write a file the chip's size (mGBA
//! 128 KiB when it hasn't worked out the chip), gpSP always 128 KiB with
//! the save at the start and `0xFF` after it. VBA Next writes 136 KiB
//! whatever the chip: 128 KiB for battery-backed RAM or Flash, then 8 KiB
//! for an EEPROM.
//!
//! Checked against saves the four cores wrote (2026-12-25), of a game
//! with each chip. A cartridge clock isn't here: none of them keeps it
//! in this file under RetroArch.

use tessera_core::CoreSave;

use crate::save::Kind;

/// RetroArch's Game Boy Advance cores.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Core {
    Mgba,
    Gpsp,
    VbaM,
    VbaNext,
}

/// The longest save: 128 KiB of Flash.
const LONGEST: usize = 0x2_0000;

/// The largest EEPROM, and the length of VBA Next's file: every chip's
/// room, one after the other.
const EEPROM: usize = 0x2000;
const VBA_NEXT: usize = LONGEST + EEPROM;

impl Core {
    pub const ALL: [Core; 4] = [Core::Mgba, Core::Gpsp, Core::VbaM, Core::VbaNext];

    /// The core's name, which RetroArch also names its saves folder after.
    pub fn name(self) -> &'static str {
        match self {
            Core::Mgba => "mGBA",
            Core::Gpsp => "gpSP",
            Core::VbaM => "VBA-M",
            Core::VbaNext => "VBA Next",
        }
    }
}

/// Tessera's `.sav`, as the core keeps it.
pub fn export(sav: &[u8], core: Core) -> CoreSave {
    let mut srm = sav.to_vec();
    if core == Core::Gpsp && srm.len() < LONGEST {
        srm.resize(LONGEST, 0xFF);
    }
    if core == Core::VbaNext {
        // Only an EEPROM's save is this short.
        let at = if sav.len() <= EEPROM { LONGEST } else { 0 };
        srm = vec![0xFF; VBA_NEXT];
        let len = sav.len().min(VBA_NEXT - at);
        srm[at..at + len].copy_from_slice(&sav[..len]);
    }
    CoreSave { srm, rtc: None, written: None }
}

/// A core's save of the game in `rom`, as Tessera keeps it: cut to the
/// size of the game's save chip. Also says what was guessed.
pub fn import(rom: &[u8], save: &CoreSave) -> Result<(Vec<u8>, Vec<String>), String> {
    if save.srm.is_empty() {
        return Err("the save file is empty".to_string());
    }
    let kind = Kind::detect(rom);
    // VBA Next's file has a part for each kind of chip.
    let (srm, parted) = match save.srm.len() {
        VBA_NEXT if kind == Kind::Eeprom => (&save.srm[LONGEST..], true),
        VBA_NEXT => (&save.srm[..LONGEST], true),
        _ => (&save.srm[..], false),
    };
    let mut notes = Vec::new();
    let size = match kind {
        // The game names no save chip: the file is taken as it is, up to
        // the 32 KiB such a cartridge could have.
        Kind::None => srm.len().min(Kind::None.size()),
        // The two sizes of EEPROM look alike from the game. A file padded
        // out past them is the small one if nothing was written beyond it.
        Kind::Eeprom => match srm.len() {
            0..=0x200 => 0x200,
            0x201..=0x2000 if !parted => 0x2000,
            _ if srm[0x200..0x2000].iter().all(|&b| b == 0xFF) => {
                notes.push("The save looks like a 512-byte one and was kept as that; if the game doesn't find it, it wasn't".to_string());
                0x200
            }
            _ => 0x2000,
        },
        kind => kind.size(),
    };
    let mut sav = srm[..size.min(srm.len())].to_vec();
    sav.resize(size, 0xFF);
    Ok((sav, notes))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rom(name: &[u8]) -> Vec<u8> {
        let mut rom = vec![0; 0x400];
        rom[0x100..0x100 + name.len()].copy_from_slice(name);
        rom
    }

    fn core_save(srm: Vec<u8>) -> CoreSave {
        CoreSave { srm, rtc: None, written: None }
    }

    #[test]
    fn a_save_goes_out_and_comes_back() {
        let game = rom(b"SRAM_V113");
        let sav: Vec<u8> = (0..0x8000).map(|i| (i * 7) as u8).collect();
        for core in Core::ALL {
            let out = export(&sav, core);
            let len = match core {
                Core::Gpsp => LONGEST,
                Core::VbaNext => VBA_NEXT,
                _ => 0x8000,
            };
            assert_eq!(out.srm.len(), len, "{}", core.name());
            let (back, notes) = import(&game, &out).unwrap();
            assert_eq!(back, sav, "{}", core.name());
            assert!(notes.is_empty());
        }
    }

    #[test]
    fn a_padded_eeprom_is_cut_to_its_size() {
        let game = rom(b"EEPROM_V124");
        let small: Vec<u8> = (0..0x200).map(|i| i as u8).collect();
        let (back, notes) = import(&game, &export(&small, Core::Gpsp)).unwrap();
        assert_eq!(back, small);
        assert_eq!(notes.len(), 1, "it says it guessed");
        let large: Vec<u8> = (0..0x2000).map(|i| (i >> 3) as u8 | 1).collect();
        let (back, notes) = import(&game, &export(&large, Core::Gpsp)).unwrap();
        assert_eq!(back, large);
        assert!(notes.is_empty());
        assert_eq!(import(&game, &export(&small, Core::Mgba)).unwrap().0, small);
    }

    #[test]
    fn vba_next_keeps_an_eeprom_after_the_other_chips() {
        let game = rom(b"EEPROM_V124");
        let small: Vec<u8> = (0..0x200).map(|i| i as u8).collect();
        let out = export(&small, Core::VbaNext);
        assert_eq!(out.srm.len(), VBA_NEXT);
        assert!(out.srm[..LONGEST].iter().all(|&b| b == 0xFF));
        assert_eq!(out.srm[LONGEST..LONGEST + 0x200], small[..]);
        let (back, notes) = import(&game, &out).unwrap();
        assert_eq!(back, small);
        assert_eq!(notes.len(), 1, "it says it guessed");
        let large: Vec<u8> = (0..0x2000).map(|i| (i >> 3) as u8 | 1).collect();
        assert_eq!(import(&game, &export(&large, Core::VbaNext)).unwrap().0, large);
        // Flash is at the start, with the EEPROM's part left empty.
        let flash: Vec<u8> = (0..0x1_0000).map(|i| (i * 3) as u8).collect();
        let out = export(&flash, Core::VbaNext);
        assert!(out.srm[LONGEST..].iter().all(|&b| b == 0xFF));
        assert_eq!(import(&rom(b"FLASH_V126"), &out).unwrap().0, flash);
    }

    #[test]
    fn a_short_flash_save_is_filled_out_and_an_empty_one_refused() {
        let game = rom(b"FLASH1M_V103");
        let (back, _) = import(&game, &core_save(vec![1; 0x1_0000])).unwrap();
        assert_eq!((back.len(), back[0], back[0x1_FFFF]), (0x2_0000, 1, 0xFF));
        assert!(import(&game, &core_save(Vec::new())).is_err());
    }
}
