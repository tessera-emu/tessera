//! The CD consoles' own program, from the player's `neocdz.zip` and
//! `neocd.zip`, or a file of one chip.

use std::io::{Cursor, Read};

use crate::bios::swap;

const SIZE: usize = 0x8_0000;

/// The consoles: the front loader was the first. A save state has their
/// numbers.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Kind {
    Cdz,
    Top,
    Front,
}

#[derive(Clone)]
pub struct Bios {
    pub kind: Kind,
    /// Razoola's Universe BIOS, which is a CDZ's with more in it.
    pub universe: bool,
    /// Its words high byte first.
    pub data: Vec<u8>,
}

impl Bios {
    /// The one in a chip, if it's known by what's in it. The names differ.
    fn known(mut data: Vec<u8>) -> Option<Bios> {
        if data.starts_with(&[0x10, 0, 0, 0xF3]) {
            swap(&mut data);
        }
        // Programs made to run copies start elsewhere, and aren't needed.
        if data.len() != SIZE || !data.starts_with(&[0, 0x10, 0xF3, 0, 0, 0xC0, 4, 2]) {
            return None;
        }
        let kind = match data[0x6C..0x70] {
            [0, 0xC0, 0xA3, 0xE8] => Kind::Cdz,
            [0, 0xC0, 0xC2, 0x22] => Kind::Top,
            [0, 0xC0, 0xC8, 0x5E] => Kind::Front,
            _ => return None,
        };
        // SNK's own has nothing here.
        let universe = data.windows(8).any(|w| w == b"UNIVERSE");
        Some(Bios {
            kind,
            universe,
            data,
        })
    }

    /// What a save state knows it by.
    pub fn which(&self) -> u8 {
        self.kind as u8 | u8::from(self.universe) << 7
    }
}

/// Those the player has.
#[derive(Default)]
pub struct Shelf(Vec<Bios>);

impl Shelf {
    /// Those in a file: an archive, or one by itself.
    pub fn add(&mut self, data: &[u8]) -> Result<(), String> {
        let mut found = Vec::new();
        if data.starts_with(b"PK") {
            let mut zip = zip::ZipArchive::new(Cursor::new(data)).map_err(|e| e.to_string())?;
            for i in 0..zip.len() {
                let Ok(file) = zip.by_index(i) else { continue };
                let mut chip = Vec::new();
                if file.size() == SIZE as u64
                    && file.take(SIZE as u64).read_to_end(&mut chip).is_ok()
                {
                    found.extend(Bios::known(chip));
                }
            }
        } else {
            found.extend(Bios::known(data.to_vec()));
        }
        if found.is_empty() {
            return Err("there's no Neo Geo CD BIOS in it that's known".into());
        }
        for bios in found {
            if self.numbered(bios.which()).is_none() {
                self.0.push(bios);
            }
        }
        Ok(())
    }

    /// The one for a console, or the next best there is.
    pub fn bios(&self, kind: Kind, universe: bool) -> Option<&Bios> {
        let rank = |b: &&Bios| (b.universe != universe, b.kind != kind, b.kind as u8);
        self.0.iter().min_by_key(rank)
    }

    pub fn numbered(&self, which: u8) -> Option<&Bios> {
        self.0.iter().find(|b| b.which() == which)
    }
}
