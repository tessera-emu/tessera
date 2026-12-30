//! Saves as RetroArch's Genesis Plus GX and PicoDrive keep them: the
//! cartridge's memory as it is, with the end left off after the last byte
//! that isn't 0xFF.

use tessera_core::CoreSave;

/// A serial memory's bytes, and the most a battery keeps.
const SIZES: [usize; 2] = [128, 0x8000];

pub fn export(sav: &[u8]) -> CoreSave {
    CoreSave {
        srm: sav.to_vec(),
        rtc: None,
        written: None,
    }
}

pub fn import(core: &CoreSave) -> Vec<u8> {
    let mut sav = core.srm.clone();
    let size = SIZES.into_iter().find(|&size| sav.len() <= size);
    sav.resize(size.unwrap_or(SIZES[1]), 0xFF);
    sav
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_end_is_filled_in() {
        for (size, full) in [(100, 128), (0x2000, 0x8000), (0x1_0000, 0x8000)] {
            let sav = import(&export(&vec![7; size]));
            assert_eq!(sav.len(), full);
            assert_eq!(sav[full - 1], if size < full { 0xFF } else { 7 });
        }
    }
}
