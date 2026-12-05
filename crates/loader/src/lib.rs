//! Turns a user-supplied game file into a running [`System`].
//!
//! Works on bytes rather than paths so every frontend can use it: desktop
//! reads from disk, Android hands over bytes from the Storage Access
//! Framework. Steps:
//!
//! 1. **Unpack**: if the bytes are a zip archive, pick the entry that looks
//!    like a game (by extension) and decompress it in memory.
//! 2. **Identify**: map the (inner) file name to a system.
//! 3. **Build**: construct that system with the ROM.

use std::fmt;
use std::io::{Cursor, Read};
use std::path::Path;

use tessera_core::System;

/// Largest single archive entry we will decompress into memory. Guards
/// against zip bombs; raise it when disc-based systems arrive.
pub const MAX_ENTRY_BYTES: u64 = 512 * 1024 * 1024;

/// Systems the loader knows how to build.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SystemKind {
    GameBoy,
}

impl SystemKind {
    /// Identify a system from a file name's extension.
    pub fn from_file_name(name: &str) -> Option<Self> {
        let ext = Path::new(name).extension()?.to_str()?.to_ascii_lowercase();
        match ext.as_str() {
            // .sgb = Super Game Boy-enhanced; plays as a regular Game Boy game.
            "gb" | "gbc" | "sgb" => Some(Self::GameBoy),
            _ => None,
        }
    }
}

#[derive(Debug)]
pub enum LoadError {
    /// Neither the file nor anything inside the archive is a known game type.
    UnknownFormat { name: String },
    /// The archive contains no entry with a supported extension.
    NoGameInArchive { entries: Vec<String> },
    EntryTooLarge { name: String, size: u64 },
    Archive(zip::result::ZipError),
    Io(std::io::Error),
    /// The system rejected the ROM (bad header etc.).
    InvalidRom(Box<dyn std::error::Error + Send + Sync>),
}

impl fmt::Display for LoadError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::UnknownFormat { name } => write!(f, "don't know which system plays {name:?}"),
            Self::NoGameInArchive { entries } => {
                write!(f, "archive has no supported game file (contains: {})", entries.join(", "))
            }
            Self::EntryTooLarge { name, size } => {
                write!(f, "{name:?} is {size} bytes, over the {MAX_ENTRY_BYTES}-byte limit")
            }
            Self::Archive(e) => write!(f, "could not read archive: {e}"),
            Self::Io(e) => write!(f, "could not decompress: {e}"),
            Self::InvalidRom(e) => write!(f, "invalid ROM: {e}"),
        }
    }
}

impl std::error::Error for LoadError {}

/// A game file after unpacking: the name it had (inside the archive, if
/// any) and its raw contents.
#[derive(Debug, Clone)]
pub struct GameFile {
    pub name: String,
    pub data: Vec<u8>,
    /// Name of the archive it came out of, if any.
    pub archive: Option<String>,
}

fn is_zip(data: &[u8]) -> bool {
    data.starts_with(b"PK\x03\x04") || data.starts_with(b"PK\x05\x06")
}

/// Unpack `data` if it's an archive; otherwise pass it through.
pub fn unpack(name: &str, data: Vec<u8>) -> Result<GameFile, LoadError> {
    if !is_zip(&data) {
        return Ok(GameFile { name: name.to_string(), data, archive: None });
    }

    let mut zip = zip::ZipArchive::new(Cursor::new(data)).map_err(LoadError::Archive)?;

    // Collect file entries; pick the first supported one in name order so
    // the choice is stable regardless of how the archive was built.
    let mut entries: Vec<(usize, String)> = Vec::new();
    for i in 0..zip.len() {
        let f = zip.by_index(i).map_err(LoadError::Archive)?;
        if !f.is_dir() {
            entries.push((i, f.name().map_err(LoadError::Archive)?.into_owned()));
        }
    }
    entries.sort_by(|a, b| a.1.cmp(&b.1));

    let Some((index, inner)) = entries.iter().find(|(_, n)| SystemKind::from_file_name(n).is_some()).cloned()
    else {
        return Err(LoadError::NoGameInArchive { entries: entries.into_iter().map(|e| e.1).collect() });
    };

    let file = zip.by_index(index).map_err(LoadError::Archive)?;
    let size = file.size();
    if size > MAX_ENTRY_BYTES {
        return Err(LoadError::EntryTooLarge { name: inner, size });
    }
    let mut out = Vec::with_capacity(size as usize);
    // `take` enforces the limit even if the header lied about the size.
    file.take(MAX_ENTRY_BYTES + 1).read_to_end(&mut out).map_err(LoadError::Io)?;
    if out.len() as u64 > MAX_ENTRY_BYTES {
        return Err(LoadError::EntryTooLarge { name: inner, size: out.len() as u64 });
    }

    Ok(GameFile { name: inner, data: out, archive: Some(name.to_string()) })
}

/// A loaded, ready-to-run game.
pub struct Loaded {
    pub system: Box<dyn System>,
    pub kind: SystemKind,
    /// Human-readable title (from the ROM header when available).
    pub title: String,
    pub file: GameFile,
}

/// Unpack, identify and build in one step.
pub fn load(name: &str, data: Vec<u8>) -> Result<Loaded, LoadError> {
    let file = unpack(name, data)?;
    let kind = SystemKind::from_file_name(&file.name).ok_or_else(|| LoadError::UnknownFormat { name: file.name.clone() })?;

    let (system, title): (Box<dyn System>, String) = match kind {
        SystemKind::GameBoy => {
            let cart = tessera_gb::Cartridge::from_bytes(file.data.clone())
                .map_err(|e| LoadError::InvalidRom(Box::new(e)))?;
            let title = cart.header.title.clone();
            (Box::new(tessera_gb::GameBoy::new(Some(cart))), title)
        }
    };
    Ok(Loaded { system, kind, title, file })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
    use zip::write::SimpleFileOptions;

    /// Smallest valid Game Boy ROM: 32 KiB with a correct header checksum.
    fn gb_rom(title: &[u8]) -> Vec<u8> {
        let mut rom = vec![0u8; 0x8000];
        rom[0x134..0x134 + title.len()].copy_from_slice(title);
        rom[0x14D] = rom[0x134..=0x14C].iter().fold(0u8, |a, &b| a.wrapping_sub(b).wrapping_sub(1));
        rom
    }

    fn make_zip(files: &[(&str, &[u8])]) -> Vec<u8> {
        let mut buf = Cursor::new(Vec::new());
        let mut w = zip::ZipWriter::new(&mut buf);
        for (name, data) in files {
            let opts = SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored);
            w.start_file(*name, opts).unwrap();
            w.write_all(data).unwrap();
        }
        w.finish().unwrap();
        buf.into_inner()
    }

    #[test]
    fn plain_rom_loads() {
        let l = load("game.gb", gb_rom(b"PLAIN")).unwrap();
        assert_eq!(l.kind, SystemKind::GameBoy);
        assert_eq!(l.title, "PLAIN");
        assert!(l.file.archive.is_none());
    }

    #[test]
    fn zipped_rom_loads_and_skips_extras() {
        let rom = gb_rom(b"ZIPPED");
        let z = make_zip(&[("readme.txt", b"hi"), ("folder/Game (U).sgb", &rom)]);
        let l = load("Game.zip", z).unwrap();
        assert_eq!(l.title, "ZIPPED");
        assert_eq!(l.file.name, "folder/Game (U).sgb");
        assert_eq!(l.file.archive.as_deref(), Some("Game.zip"));
        assert_eq!(l.file.data, rom);
    }

    #[test]
    fn zip_without_game_reports_contents() {
        let z = make_zip(&[("notes.txt", b"x")]);
        match load("x.zip", z) {
            Err(LoadError::NoGameInArchive { entries }) => assert_eq!(entries, ["notes.txt"]),
            other => panic!("unexpected: {:?}", other.err()),
        }
    }

    #[test]
    fn unknown_extension_is_rejected() {
        assert!(matches!(load("song.mp3", vec![1, 2, 3]), Err(LoadError::UnknownFormat { .. })));
    }

    #[test]
    fn extension_matching_is_case_insensitive() {
        assert_eq!(SystemKind::from_file_name("A.GBC"), Some(SystemKind::GameBoy));
    }
}
