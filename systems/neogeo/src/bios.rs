//! The board's own chips, from the player's `neogeo.zip` and `aes.zip`.

use std::collections::BTreeMap;
use std::io::{Cursor, Read};

use crate::controls::Held;

/// Which BIOS a player would have.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Region {
    Europe,
    America,
    Japan,
    /// Of no region: the Universe BIOS, which can be any.
    Universe,
}

use Region::{America, Europe, Japan, Universe};

/// The 68000's programs by the names MAME gives them, the one to have first
/// of each region first, and whether it's the home console's. Europe's is in
/// English. A save state knows them by their place here, so new ones go last.
const MAIN: &[(&str, Region, bool)] = &[
    ("sp-s2.sp1", Europe, false),
    ("sp-s.sp1", Europe, false),
    ("sp-45.sp1", Europe, false),
    ("sp-s3.sp1", Europe, false),
    ("sp-u2.sp1", America, false),
    ("sp-e.sp1", America, false),
    ("sp1-u2", America, false),
    ("sp1-u4.bin", America, false),
    ("sp1-u3.bin", America, false),
    ("japan-j3.bin", Japan, false),
    ("sp-j2.sp1", Japan, false),
    ("sp1.jipan.1024", Japan, false),
    ("sp1-j3.bin", Japan, false),
    ("vs-bios.rom", Japan, false),
    ("neo-epo.bin", Europe, true),
    ("neo-po.bin", Japan, true),
    // These run on either.
    ("uni-bios_4_0.rom", Universe, false),
    ("uni-bios_3_3.rom", Universe, false),
    ("uni-bios_3_2.rom", Universe, false),
    ("uni-bios_3_1.rom", Universe, false),
    ("uni-bios_3_0.rom", Universe, false),
    ("uni-bios_2_3.rom", Universe, false),
    ("uni-bios_2_2.rom", Universe, false),
    ("uni-bios_2_1.rom", Universe, false),
    ("uni-bios_2_0.rom", Universe, false),
    ("uni-bios_1_3.rom", Universe, false),
    ("uni-bios_1_2.rom", Universe, false),
    ("uni-bios_1_1.rom", Universe, false),
    ("uni-bios_1_0.rom", Universe, false),
    // *The Irritating Maze*'s: below.
    ("236-bios.sp1", Europe, false),
];
/// Besides them: the text's tiles, the sprites' shrinking, and the Z80's.
const TEXT: &str = "sfix.sfix";
const SHRINK: &str = "000-lo.lo";
const SOUND: &str = "sm1.sm1";

/// Each chip's size, or the part of it that's used.
const SIZE: usize = 0x2_0000;

/// Where a program that isn't one of those above is.
const OTHER: u8 = 0xFF;

/// The chips the player has, by name.
#[derive(Default)]
pub struct Chips(BTreeMap<&'static str, Vec<u8>>);

impl Chips {
    /// Those in an archive, over the ones of the same name from before.
    pub fn add_zip(&mut self, data: &[u8]) -> Result<(), String> {
        let mut zip = zip::ZipArchive::new(Cursor::new(data)).map_err(|e| e.to_string())?;
        for name in MAIN
            .iter()
            .map(|(name, ..)| *name)
            .chain([TEXT, SHRINK, SOUND])
        {
            let Ok(file) = zip.by_name(name) else {
                continue;
            };
            let mut chip = Vec::new();
            if file.take(SIZE as u64).read_to_end(&mut chip).is_ok() && chip.len() == SIZE {
                self.0.insert(name, chip);
            }
        }
        Ok(())
    }

    /// The BIOS for a console of this region, or the next best there is. The
    /// home console's works only at home, and the arcade's only there.
    pub fn bios(&self, region: Region, home: bool) -> Result<Bios, String> {
        let fits = |(_, its, at_home): &(&str, Region, bool)| *its == Universe || *at_home == home;
        let any = |its: Region| {
            let mut mains = MAIN.iter().enumerate();
            mains.find(|(_, m)| m.1 == its && fits(m) && self.0.contains_key(m.0))
        };
        let best = [region, Europe, America, Japan, Universe]
            .into_iter()
            .find_map(any);
        let (which, _) = best.ok_or("there's no BIOS in it that's known")?;
        self.numbered(which as u8, home)
    }

    /// The arcade's that knows the game's own controller, if it's there.
    /// Nothing else has to do with the ball, and only the last boards' know
    /// of four pads.
    pub fn knowing(&self, held: Held, region: Region) -> Option<Bios> {
        let names: &[&str] = match (held, region) {
            (Held::Ball, Europe | America | Japan) => &["236-bios.sp1"],
            (Held::Four, Europe | America) => &["sp-45.sp1", "japan-j3.bin"],
            (Held::Four, Japan) => &["japan-j3.bin", "sp-45.sp1"],
            _ => &[],
        };
        names.iter().find_map(|name| {
            let which = MAIN.iter().position(|(n, ..)| n == name)?;
            self.numbered(which as u8, false).ok()
        })
    }

    /// The one that a save state knows by `which`.
    pub fn numbered(&self, which: u8, home: bool) -> Result<Bios, String> {
        let chip = |name: &str| {
            let chip = self.0.get(name).cloned();
            chip.ok_or_else(|| format!("{name} isn't in it"))
        };
        // The home console uses the cartridge's text and sound alone.
        let boards_own = |name| if home { Ok(Vec::new()) } else { chip(name) };
        let name = MAIN.get(usize::from(which)).map_or("it", |m| m.0);
        let mut main = chip(name)?;
        swap(&mut main);
        Ok(Bios {
            which,
            main,
            text: boards_own(TEXT)?,
            shrink: chip(SHRINK)?,
            sound: boards_own(SOUND)?,
        })
    }
}

#[derive(Clone)]
pub struct Bios {
    /// Which of the known ones it is.
    pub which: u8,
    /// The 68000's: 128 KB, its words high byte first.
    pub main: Vec<u8>,
    /// The text's tiles.
    pub text: Vec<u8>,
    /// Which lines of a sprite are left when it's shrunk.
    pub shrink: Vec<u8>,
    /// The Z80's.
    pub sound: Vec<u8>,
}

impl Bios {
    /// The arcade's, from a `neogeo.zip`.
    pub fn from_zip(data: &[u8]) -> Result<Bios, String> {
        let mut chips = Chips::default();
        chips.add_zip(data)?;
        chips.bios(Europe, false)
    }

    /// With another program for the 68000, as its chip has it.
    pub fn with_main(mut self, mut main: Vec<u8>) -> Bios {
        main.resize(SIZE, 0xFF);
        swap(&mut main);
        self.main = main;
        self.which = OTHER;
        self
    }
}

/// A chip's words have their low byte first, and the 68000's the high one.
pub fn swap(data: &mut [u8]) {
    for word in data.as_chunks_mut::<2>().0 {
        word.swap(0, 1);
    }
}

#[cfg(test)]
pub mod tests {
    use std::io::Write;

    use super::*;

    /// An archive of chips that hold the first letters of their names.
    pub fn archive(names: &[&str]) -> Vec<u8> {
        let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
        for name in names {
            let options = zip::write::SimpleFileOptions::default();
            zip.start_file(*name, options).unwrap();
            let chip = name.as_bytes()[..6].repeat(SIZE / 6 + 1);
            zip.write_all(&chip[..SIZE]).unwrap();
        }
        zip.finish().unwrap().into_inner()
    }

    #[test]
    fn a_region_has_its_bios_or_the_next_best() {
        let mut chips = Chips::default();
        let common = [TEXT, SHRINK, SOUND];
        chips.add_zip(&archive(&common)).unwrap();
        assert!(chips.bios(Europe, false).is_err());
        chips
            .add_zip(&archive(&["sp-u2.sp1", "sp-s.sp1", "uni-bios_3_3.rom"]))
            .unwrap();
        let name = |region, home| {
            let bios = chips.bios(region, home);
            bios.map(|b| MAIN[usize::from(b.which)].0).ok()
        };
        assert_eq!(name(America, false), Some("sp-u2.sp1"));
        assert_eq!(name(Japan, false), Some("sp-s.sp1"), "there's none");
        assert_eq!(name(Universe, false), Some("uni-bios_3_3.rom"));
        // Without one of its own, the home console takes only that.
        assert_eq!(name(Japan, true), Some("uni-bios_3_3.rom"));
        let words = chips.bios(America, false).unwrap().main;
        assert_eq!(&words[..6], b"psu-.2");
    }
}
