//! Saves as RetroArch's cores keep them: the console's 2 KB as it is.

use tessera_core::CoreSave;

const SIZE: usize = 0x800;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Core {
    BeetleFast,
    Beetle,
    BeetleSuperGrafx,
    Geargrafx,
}

impl Core {
    pub const ALL: [Core; 4] = [
        Core::BeetleFast,
        Core::Beetle,
        Core::BeetleSuperGrafx,
        Core::Geargrafx,
    ];

    /// The core's name, which RetroArch also names its saves folder after.
    pub fn name(self) -> &'static str {
        match self {
            Core::BeetleFast => "Beetle PCE Fast",
            Core::Beetle => "Beetle PCE",
            Core::BeetleSuperGrafx => "Beetle SuperGrafx",
            Core::Geargrafx => "Geargrafx",
        }
    }
}

/// Also says what stays behind.
pub fn export(sav: &[u8]) -> (CoreSave, Vec<String>) {
    let more = sav.len() > SIZE;
    let save = CoreSave {
        srm: sav[..sav.len().min(SIZE)].to_vec(),
        rtc: None,
        written: None,
    };
    let left = "the Memory Base 128's saves stay here".to_string();
    (save, more.then_some(left).into_iter().collect())
}

pub fn import(save: &CoreSave) -> Result<Vec<u8>, String> {
    match save.srm.len() {
        SIZE => Ok(save.srm.clone()),
        // The memory on its card, which the Beetle cores keep in place of
        // the console's. The card has no battery.
        0x8000 => Err("this is the memory on Populous's card, not a save".into()),
        n => Err(format!("the save is {n} bytes, not {SIZE}")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_save_goes_there_and_back() {
        let sav: Vec<u8> = (0..SIZE).map(|i| i as u8).collect();
        assert_eq!(import(&export(&sav).0).unwrap(), sav);
        assert!(import(&export(&sav[1..]).0).is_err());
        let (mut save, left) = export(&[7; SIZE + 0x2_0000]);
        assert_eq!((save.srm.len(), left.len()), (SIZE, 1));
        save.srm.resize(0x8000, 0);
        assert!(import(&save).is_err());
    }
}
