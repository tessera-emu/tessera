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

use tessera_core::{System, SystemInfo};

mod saves;
mod sha1;
mod systems;
pub use saves::Core;
pub use sha1::sha1;
pub use systems::{GAME_BOY, GAME_BOY_COLOR, GameSystem, NES, SYSTEMS, folder_key};

/// Largest single archive entry we will decompress into memory. Guards
/// against zip bombs; raise it when disc-based systems arrive.
pub const MAX_ENTRY_BYTES: u64 = 512 * 1024 * 1024;

/// Systems the loader knows how to build.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SystemKind {
    GameBoy,
    Nes,
}

impl SystemKind {
    /// Whether two of it can be joined by a link cable ([`load_linked`]).
    pub fn links(self) -> bool {
        match self {
            SystemKind::GameBoy => true,
            SystemKind::Nes => false,
        }
    }

    pub const ALL: [SystemKind; 2] = [SystemKind::GameBoy, SystemKind::Nes];

    /// What the system is, without a game: its id, name and buttons.
    pub fn info(self) -> SystemInfo {
        match self {
            SystemKind::GameBoy => tessera_gb::GameBoy::new(None).info(),
            SystemKind::Nes => tessera_nes::Nes::without_game().info(),
        }
    }

    /// The short name players know it by, as the library and settings
    /// show it.
    pub fn label(self) -> &'static str {
        match self {
            SystemKind::GameBoy => "Game Boy",
            SystemKind::Nes => "NES",
        }
    }

    /// The firmware files the system can use.
    pub fn bios_files(self) -> &'static [tessera_core::BiosFile] {
        match self {
            SystemKind::GameBoy => tessera_gb::GameBoy::new(None).bios_files(),
            SystemKind::Nes => tessera_nes::Nes::without_game().bios_files(),
        }
    }

    /// The options the system offers, for its settings page.
    pub fn settings(self) -> &'static [tessera_core::SettingDef] {
        match self {
            SystemKind::GameBoy => tessera_gb::GameBoy::new(None).settings(),
            SystemKind::Nes => tessera_nes::Nes::without_game().settings(),
        }
    }

    /// The extensions its games' files have, in lower case.
    pub fn extensions(self) -> &'static [&'static str] {
        match self {
            // .sgb = Super Game Boy-enhanced; plays as a regular Game Boy game.
            SystemKind::GameBoy => &["gb", "gbc", "sgb"],
            SystemKind::Nes => &["nes"],
        }
    }

    /// Identify a system from a file name's extension.
    pub fn from_file_name(name: &str) -> Option<Self> {
        let ext = Path::new(name).extension()?.to_str()?.to_ascii_lowercase();
        Self::ALL.into_iter().find(|k| k.extensions().contains(&ext.as_str()))
    }

    /// What its games are for until one has been read: the first of its
    /// systems.
    pub fn main_system(self) -> &'static GameSystem {
        SYSTEMS.into_iter().find(|s| s.kind == self).expect("every kind plays a system's games")
    }
}

/// The extensions of every file that can hold a game: each system's, and
/// archives'.
pub fn extensions() -> Vec<&'static str> {
    SystemKind::ALL.iter().flat_map(|k| k.extensions()).copied().chain(["zip"]).collect()
}

/// A title from a file name's stem, without No-Intro's and GoodTools' tags:
/// "Aladdin (U) [S][!]" is "Aladdin".
pub fn clean_title(stem: &str) -> String {
    let cut = stem.find(['(', '[']).unwrap_or(stem.len());
    let t = stem[..cut].trim();
    if t.is_empty() { stem.to_string() } else { t.to_string() }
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
    /// [`load_linked`] on a system without a link cable.
    NoLinkCable { system: &'static str },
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
            Self::NoLinkCable { system } => write!(f, "{system} games can't be linked"),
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
    /// Human-readable title: from the game's header, or else its file name.
    pub title: String,
    pub file: GameFile,
}

/// What a game file is, found without starting it: for the library.
#[derive(Debug, Clone, PartialEq)]
pub struct Identity {
    pub kind: SystemKind,
    /// The game's own file name: inside its zip, if it's in one. Saves and
    /// states are named after it.
    pub file_name: String,
    /// The system the game needs: the Game Boy Color only for a game that
    /// won't start on a Game Boy. A game for both is a Game Boy game with
    /// `also`, as GoodGB files them (No-Intro lists them as Game Boy Color
    /// games).
    pub system: &'static GameSystem,
    /// A newer system the game was made for too, and does more on: the Game
    /// Boy Color, for a Game Boy game that plays in color there.
    pub also: Option<&'static GameSystem>,
    /// The title in the ROM header (short, often upper case); empty if
    /// there is none.
    pub header_title: String,
    /// Hashes of the game itself (inside its zip, if any), as DAT files
    /// list them.
    pub crc32: u32,
    pub sha1: [u8; 20],
}

/// Unpack and identify a game file, reading its header and hashing it.
pub fn identify(name: &str, data: Vec<u8>) -> Result<Identity, LoadError> {
    let file = unpack(name, data)?;
    let kind = SystemKind::from_file_name(&file.name).ok_or_else(|| LoadError::UnknownFormat { name: file.name.clone() })?;
    // What DAT files hash: for the NES, the game without its iNES header.
    let mut hashed: &[u8] = &file.data;
    let (system, also, header_title) = match kind {
        SystemKind::GameBoy => match tessera_gb::Header::parse(&file.data) {
            Some(h) if h.is_color_only() => (&GAME_BOY_COLOR, None, h.title),
            Some(h) => (&GAME_BOY, h.is_color().then_some(&GAME_BOY_COLOR), h.title),
            None => (&GAME_BOY, None, String::new()),
        },
        SystemKind::Nes => {
            if let Ok(h) = tessera_nes::Header::parse(&file.data) {
                hashed = file.data.get(h.data_offset()..).unwrap_or_default();
            }
            // iNES headers have no title.
            (&NES, None, String::new())
        }
    };
    Ok(Identity {
        kind,
        file_name: file.name.clone(),
        system,
        also,
        header_title,
        crc32: crc32fast::hash(hashed),
        sha1: sha1::sha1(hashed),
    })
}

/// The CRC-32 a game is known by ([`Identity::crc32`]).
pub fn crc32(data: &[u8]) -> u32 {
    crc32fast::hash(data)
}

/// Two games on machines joined by a link cable: one system, and each
/// game's file.
pub struct LoadedPair {
    pub system: Box<dyn System>,
    pub kind: SystemKind,
    pub files: [GameFile; 2],
}

/// [`load`] two games and join their machines with a link cable.
pub fn load_linked(games: [(&str, Vec<u8>); 2]) -> Result<LoadedPair, LoadError> {
    let mut files = Vec::new();
    let mut machines = Vec::new();
    for (name, data) in games {
        let file = unpack(name, data)?;
        match SystemKind::from_file_name(&file.name) {
            Some(SystemKind::GameBoy) => machines.push(game_boy(&file)?),
            Some(kind @ SystemKind::Nes) => return Err(LoadError::NoLinkCable { system: kind.label() }),
            None => return Err(LoadError::UnknownFormat { name: file.name }),
        }
        files.push(file);
    }
    let (second, first) = (machines.pop(), machines.pop());
    let system = Box::new(tessera_gb::Linked::new(first.expect("two games"), second.expect("two games")));
    let Ok(files) = files.try_into() else { unreachable!("two games") };
    Ok(LoadedPair { system, kind: SystemKind::GameBoy, files })
}

fn game_boy(file: &GameFile) -> Result<tessera_gb::GameBoy, LoadError> {
    let cart = tessera_gb::Cartridge::from_bytes(file.data.clone()).map_err(|e| LoadError::InvalidRom(Box::new(e)))?;
    Ok(tessera_gb::GameBoy::new(Some(cart)))
}

/// A title from a game's file name.
fn file_title(name: &str) -> String {
    clean_title(&Path::new(name).file_stem().unwrap_or_default().to_string_lossy())
}

/// Unpack, identify and build in one step.
pub fn load(name: &str, data: Vec<u8>) -> Result<Loaded, LoadError> {
    let file = unpack(name, data)?;
    let kind = SystemKind::from_file_name(&file.name).ok_or_else(|| LoadError::UnknownFormat { name: file.name.clone() })?;

    let (system, title): (Box<dyn System>, String) = match kind {
        SystemKind::GameBoy => {
            let gb = game_boy(&file)?;
            let title = gb.cartridge().map_or_else(String::new, |c| c.header.title.clone());
            (Box::new(gb), title)
        }
        SystemKind::Nes => {
            let cart = tessera_nes::Cartridge::from_bytes(&file.data).map_err(|e| LoadError::InvalidRom(Box::new(e)))?;
            // iNES headers have no title.
            (Box::new(tessera_nes::Nes::new(cart)), String::new())
        }
    };
    let title = if title.is_empty() { file_title(&file.name) } else { title };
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
    fn a_game_without_a_title_goes_by_its_file_name() {
        let z = make_zip(&[("folder/Untitled (World) [!].gb", &gb_rom(b""))]);
        assert_eq!(load("x.zip", z).unwrap().title, "Untitled");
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

    /// A 16 KiB NROM game with 8 KiB of CHR, after an iNES header.
    fn nes_rom() -> Vec<u8> {
        let mut rom = vec![b'N', b'E', b'S', 0x1A, 1, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0];
        rom.extend((0..0x6000).map(|i| i as u8));
        rom
    }

    #[test]
    fn nes_games_load_and_hash_without_their_header() {
        let l = load("Some Game (USA) [!].nes", nes_rom()).unwrap();
        assert_eq!(l.kind, SystemKind::Nes);
        assert_eq!(l.title, "Some Game");
        assert_eq!(l.system.info().id, "nes");
        let id = identify("Some Game.zip", make_zip(&[("Some Game.nes", &nes_rom())])).unwrap();
        assert_eq!((id.system.id, id.also, id.header_title.as_str()), ("nes", None, ""));
        assert_eq!(id.crc32, crc32fast::hash(&nes_rom()[16..]), "No-Intro hashes the game without the header");
        assert!(matches!(load("broken.nes", vec![0; 64]), Err(LoadError::InvalidRom(_))));
    }

    #[test]
    fn identify_reads_the_header_and_hashes_the_game() {
        let mut rom = gb_rom(b"COLORFUL");
        rom[0x143] = 0x80;
        rom[0x14D] = rom[0x134..=0x14C].iter().fold(0u8, |a, &b| a.wrapping_sub(b).wrapping_sub(1));
        let plain = identify("Colorful.gbc", rom.clone()).unwrap();
        // For both: a Game Boy game that plays in color.
        assert_eq!((plain.system.id, plain.also), ("gb", Some(&GAME_BOY_COLOR)));
        assert_eq!(plain.header_title, "COLORFUL");
        assert_eq!(plain.crc32, crc32fast::hash(&rom));
        assert_eq!(plain.sha1, sha1(&rom));
        // Zipped, the hashes are the game's, not the zip's.
        let zipped = identify("Colorful.zip", make_zip(&[("Inside.gbc", &rom)])).unwrap();
        assert_eq!(zipped.file_name, "Inside.gbc");
        assert_eq!(zipped, Identity { file_name: "Inside.gbc".into(), ..plain });

        rom[0x143] = 0xC0;
        rom[0x14D] = rom[0x134..=0x14C].iter().fold(0u8, |a, &b| a.wrapping_sub(b).wrapping_sub(1));
        let only = identify("Only.gbc", rom).unwrap();
        assert_eq!((only.system.id, only.also), ("gbc", None), "won't start on a Game Boy");

        let gray = identify("Gray.gb", gb_rom(b"GRAY")).unwrap();
        assert_eq!((gray.system.id, gray.also, gray.header_title.as_str()), ("gb", None, "GRAY"));
        // A title ends at the first unprintable byte.
        assert_eq!(identify("Odd.gb", gb_rom(b"ODD\tTITLE")).unwrap().header_title, "ODD");
        assert!(matches!(identify("notes.zip", make_zip(&[("a.txt", b"hi")])), Err(LoadError::NoGameInArchive { .. })));
    }
}
