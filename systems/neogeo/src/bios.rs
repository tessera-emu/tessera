//! The board's own chips, from the player's `neogeo.zip`.

use std::io::{Cursor, Read};

/// The arcade BIOSes one slot takes, by the names MAME gives them, and the
/// one to have first. Europe's is in English.
const MAIN: &[&str] = &[
    "sp-s2.sp1",
    "sp-s.sp1",
    "sp-u2.sp1",
    "sp-e.sp1",
    "sp1-u2",
    "sp-s3.sp1",
    "sp-45.sp1",
    "vs-bios.rom",
    "sp-j2.sp1",
    "japan-j3.bin",
];

#[derive(Clone)]
pub struct Bios {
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
    pub fn from_zip(data: &[u8]) -> Result<Bios, String> {
        let mut zip = zip::ZipArchive::new(Cursor::new(data)).map_err(|e| e.to_string())?;
        let mut file = |name: &str, size: usize| -> Option<Vec<u8>> {
            let mut out = Vec::new();
            let file = zip.by_name(name).ok()?;
            file.take(size as u64).read_to_end(&mut out).ok()?;
            (out.len() == size).then_some(out)
        };
        let main = MAIN.iter().find_map(|name| file(name, 0x2_0000));
        let mut main = main.ok_or("there's no arcade BIOS in it that's known")?;
        swap(&mut main);
        Ok(Bios {
            main,
            text: file("sfix.sfix", 0x2_0000).ok_or("sfix.sfix isn't in it")?,
            shrink: file("000-lo.lo", 0x2_0000).ok_or("000-lo.lo isn't in it")?,
            sound: file("sm1.sm1", 0x2_0000).ok_or("sm1.sm1 isn't in it")?,
        })
    }

    /// With another program for the 68000, as its chip has it.
    pub fn with_main(mut self, mut main: Vec<u8>) -> Bios {
        main.resize(0x2_0000, 0xFF);
        swap(&mut main);
        self.main = main;
        self
    }
}

/// A chip's words have their low byte first, and the 68000's the high one.
pub fn swap(data: &mut [u8]) {
    for word in data.as_chunks_mut::<2>().0 {
        word.swap(0, 1);
    }
}
