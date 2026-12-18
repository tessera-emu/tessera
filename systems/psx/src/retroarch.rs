//! RetroArch's PlayStation cores' saves: memory card 1 as `<game>.srm`,
//! 128 KB as Tessera keeps it, so they come and go as they are.

use crate::sio::CARD_SIZE;
use tessera_core::CoreSave;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Core {
    Beetle,
    BeetleHw,
    PcsxRearmed,
}

impl Core {
    /// Beetle PSX first: the one Tessera's cards match by default.
    pub const ALL: [Core; 3] = [Core::Beetle, Core::BeetleHw, Core::PcsxRearmed];

    /// The core's name, which RetroArch names its saves folder after.
    pub fn name(self) -> &'static str {
        match self {
            Core::Beetle => "Beetle PSX",
            Core::BeetleHw => "Beetle PSX HW",
            Core::PcsxRearmed => "PCSX-ReARMed",
        }
    }
}

/// Tessera's card `sav` as the core keeps it.
pub fn export(sav: &[u8]) -> Result<(CoreSave, Vec<String>), String> {
    let card = card(sav)?;
    Ok((
        CoreSave {
            srm: card.to_vec(),
            rtc: None,
            written: None,
        },
        Vec::new(),
    ))
}

/// The core's card as Tessera keeps it.
pub fn import(save: &CoreSave) -> Result<(Vec<u8>, Vec<String>), String> {
    Ok((card(&save.srm)?.to_vec(), Vec::new()))
}

/// A memory card's 128 KB: the last of a longer file (some formats put a
/// header in front), an error for a shorter one.
pub fn card(data: &[u8]) -> Result<&[u8], String> {
    match data.len().checked_sub(CARD_SIZE) {
        Some(extra) => Ok(&data[extra..]),
        None => Err(format!(
            "a memory card is 128 KB; this is {} bytes",
            data.len()
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_card_comes_through_and_a_header_is_dropped() {
        let mut gme = vec![0xAA; 3904];
        gme.extend(vec![7u8; CARD_SIZE]);
        assert_eq!(card(&gme).unwrap(), &vec![7u8; CARD_SIZE][..]);
        assert!(card(&[0; 100]).is_err());
        let (save, _) = export(&vec![1u8; CARD_SIZE]).unwrap();
        assert_eq!(import(&save).unwrap().0, vec![1u8; CARD_SIZE]);
    }
}
