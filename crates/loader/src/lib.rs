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

use tessera_core::{DiscError, System, SystemInfo};

pub mod disc;
mod neogeo;
mod saves;
mod systems;
pub use disc::{Beside, ReadSeek};
pub use saves::Core;
pub use tessera_core::hash::sha1;
pub use systems::{FAMICOM_DISK_SYSTEM, GAME_BOY, GAME_BOY_ADVANCE, GAME_BOY_COLOR, GAME_GEAR, GameSystem, MASTER_SYSTEM, MEGA_DRIVE, NEO_GEO, NEO_GEO_CD, SEGA_32X, SEGA_CD, NES, PLAYSTATION, SATELLAVIEW, SG_1000, SUPER_NINTENDO, SUPERGRAFX, SYSTEMS, TURBOGRAFX_16, TURBOGRAFX_CD, folder_key, use_names};

/// Largest single archive entry we will decompress into memory. Guards
/// against zip bombs; raise it when disc-based systems arrive.
pub const MAX_ENTRY_BYTES: u64 = 512 * 1024 * 1024;

/// Systems the loader knows how to build.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SystemKind {
    GameBoy,
    PlayStation,
    Nes,
    Gba,
    /// The Super Nintendo: games with no chip in the cartridge play, and
    /// those with a Super FX.
    Snes,
    /// The Genesis and Mega Drive.
    Megadrive,
    /// The Sega CD, on the Genesis's core with its drive.
    SegaCd,
    /// The 32X, which the Genesis core plays.
    Sega32x,
    Sg1000,
    MasterSystem,
    GameGear,
    /// The TurboGrafx-16 and the SuperGrafx.
    PcEngine,
    /// The TurboGrafx-CD, which the same core plays.
    PcEngineCd,
    /// The Neo Geo, in the arcade and at home.
    NeoGeo,
    NeoGeoCd,
}

impl SystemKind {
    /// Whether its games can be played on machines with no cartridge,
    /// sent down the cable from the one that has it ([`NO_CARTRIDGE`]).
    pub fn shares_a_cartridge(self) -> bool {
        self == SystemKind::Gba
    }

    /// Whether its games can link with no cable ([`load_wireless`]).
    pub fn has_wireless(self) -> bool {
        self == SystemKind::Gba
    }

    /// How many of it one link cable joins.
    pub fn most_linked(self) -> usize {
        match self {
            SystemKind::Gba => tessera_gba::link::MOST,
            kind if kind.links() => 2,
            _ => 1,
        }
    }

    /// Whether two of it can be joined by a link cable ([`load_linked`]).
    pub fn links(self) -> bool {
        match self {
            SystemKind::GameBoy => true,
            SystemKind::PlayStation => false,
            SystemKind::Nes => false,
            SystemKind::Gba => true,
            SystemKind::Snes => false,
            SystemKind::Megadrive => false,
            SystemKind::SegaCd => false,
            SystemKind::Sega32x => false,
            SystemKind::Sg1000 => false,
            SystemKind::MasterSystem => false,
            SystemKind::GameGear => true,
            SystemKind::PcEngine | SystemKind::PcEngineCd => false,
            SystemKind::NeoGeo | SystemKind::NeoGeoCd => false,
        }
    }

    pub const ALL: [SystemKind; 15] = [SystemKind::GameBoy, SystemKind::PlayStation, SystemKind::Nes, SystemKind::Gba, SystemKind::Snes, SystemKind::Megadrive, SystemKind::SegaCd, SystemKind::Sega32x, SystemKind::Sg1000, SystemKind::MasterSystem, SystemKind::GameGear, SystemKind::PcEngine, SystemKind::PcEngineCd, SystemKind::NeoGeo, SystemKind::NeoGeoCd];

    /// What the system is, without a game: its id, name and buttons.
    pub fn info(self) -> SystemInfo {
        match self {
            SystemKind::GameBoy => tessera_gb::GameBoy::new(None).info(),
            SystemKind::PlayStation => tessera_psx::INFO,
            SystemKind::Nes => tessera_nes::Nes::without_game().info(),
            SystemKind::Gba => tessera_gba::INFO,
            SystemKind::Snes => tessera_snes::INFO,
            SystemKind::Megadrive => SystemInfo { name: self.label(), ..tessera_megadrive::INFO },
            SystemKind::SegaCd => SystemInfo { name: self.label(), ..tessera_megadrive::SEGA_CD_INFO },
            SystemKind::Sega32x => tessera_megadrive::SEGA_32X_INFO,
            SystemKind::Sg1000 => tessera_sg1000::INFO,
            SystemKind::MasterSystem => tessera_mastersystem::INFO,
            SystemKind::GameGear => tessera_mastersystem::GAME_GEAR_INFO,
            SystemKind::PcEngine => SystemInfo { name: self.label(), ..tessera_pcengine::INFO },
            SystemKind::PcEngineCd => SystemInfo { name: self.label(), ..tessera_pcengine::CD_INFO },
            SystemKind::NeoGeo => tessera_neogeo::INFO,
            SystemKind::NeoGeoCd => tessera_neogeo::CD_INFO,
        }
    }

    /// Every button its games may use, for binding them: with the NES's mat,
    /// which few games have plugged in.
    pub fn all_buttons(self) -> &'static [(tessera_core::Button, &'static str)] {
        match self {
            SystemKind::Nes => tessera_nes::ALL_BUTTONS,
            _ => self.info().buttons,
        }
    }

    /// The short name players know it by, as the library and settings
    /// show it.
    pub fn label(self) -> &'static str {
        match self {
            SystemKind::GameBoy => "Game Boy",
            SystemKind::PlayStation => "PlayStation",
            SystemKind::Nes => "NES",
            SystemKind::Gba => "Game Boy Advance",
            SystemKind::Snes => "Super Nintendo",
            SystemKind::Sega32x => "32X",
            SystemKind::Sg1000 => "SG-1000",
            SystemKind::MasterSystem => "Master System",
            SystemKind::GameGear => "Game Gear",
            SystemKind::NeoGeo => "Neo Geo",
            SystemKind::NeoGeoCd => "Neo Geo CD",
            // Sold under two names.
            SystemKind::Megadrive | SystemKind::SegaCd | SystemKind::PcEngine | SystemKind::PcEngineCd => self.main_system().shown_name(),
        }
    }

    /// The firmware files the system can use.
    pub fn bios_files(self) -> &'static [tessera_core::BiosFile] {
        match self {
            SystemKind::GameBoy => tessera_gb::GameBoy::new(None).bios_files(),
            SystemKind::PlayStation => tessera_psx::BIOS,
            SystemKind::Nes => tessera_nes::Nes::without_game().bios_files(),
            SystemKind::Gba => tessera_gba::BIOS,
            SystemKind::Snes => tessera_snes::BIOS,
            SystemKind::Megadrive => tessera_megadrive::BIOS,
            SystemKind::SegaCd => tessera_megadrive::SEGA_CD_BIOS,
            SystemKind::Sega32x => tessera_megadrive::SEGA_32X_BIOS,
            // It had none.
            SystemKind::Sg1000 => &[],
            SystemKind::MasterSystem => tessera_mastersystem::bios_files(false),
            SystemKind::GameGear => tessera_mastersystem::bios_files(true),
            // Its games are cards, and start by themselves.
            SystemKind::PcEngine => &[],
            SystemKind::PcEngineCd => tessera_pcengine::CD_BIOS,
            SystemKind::NeoGeo => tessera_neogeo::BIOS,
            SystemKind::NeoGeoCd => tessera_neogeo::CD_BIOS,
        }
    }

    /// The options the system offers, for its settings page.
    pub fn settings(self) -> &'static [tessera_core::SettingDef] {
        match self {
            SystemKind::GameBoy => tessera_gb::GameBoy::new(None).settings(),
            SystemKind::PlayStation => tessera_psx::system::SETTINGS,
            SystemKind::Nes => tessera_nes::Nes::without_game().settings(),
            SystemKind::Gba => tessera_gba::SETTINGS,
            SystemKind::Snes => tessera_snes::SETTINGS,
            SystemKind::Megadrive => tessera_megadrive::SETTINGS,
            SystemKind::SegaCd => tessera_megadrive::SEGA_CD_SETTINGS,
            SystemKind::Sega32x => tessera_megadrive::SEGA_32X_SETTINGS,
            SystemKind::Sg1000 => tessera_sg1000::SETTINGS,
            SystemKind::MasterSystem => tessera_mastersystem::SETTINGS,
            SystemKind::GameGear => tessera_mastersystem::GAME_GEAR_SETTINGS,
            SystemKind::PcEngine => tessera_pcengine::SETTINGS,
            SystemKind::PcEngineCd => tessera_pcengine::CD_SETTINGS,
            SystemKind::NeoGeo => tessera_neogeo::SETTINGS,
            SystemKind::NeoGeoCd => tessera_neogeo::CD_SETTINGS,
        }
    }

    /// The extensions its games' files have, in lower case; a disc can be
    /// in a file with one that says nothing too ([`disc::is_loose`]).
    pub fn extensions(self) -> &'static [&'static str] {
        match self {
            // .sgb = Super Game Boy-enhanced; plays as a regular Game Boy game.
            SystemKind::GameBoy => &["gb", "gbc", "sgb"],
            SystemKind::PlayStation => &disc::DISC_EXTENSIONS,
            // Not a PSP's way of packing one.
            SystemKind::SegaCd | SystemKind::PcEngineCd | SystemKind::NeoGeoCd => &["cue", "chd", "m3u", "ccd", "mds"],
            // .fds and .qd = a Famicom Disk System disk.
            SystemKind::Nes => &["nes", "fds", "qd"],
            // .mb = a game sent over the link cable, which starts in RAM.
            SystemKind::Gba => &["gba", "agb", "mb"],
            // .smc, .swc and .fig = as the copiers of the 1990s wrote them;
            // .bs = a Satellaview download, as its memory pack held it.
            SystemKind::Snes => &["sfc", "smc", "swc", "fig", "bs"],
            // .smd = as a copier of the 1990s wrote it. Many are `.bin`
            // too, which says nothing: [`SystemKind::of`].
            SystemKind::Megadrive => &["md", "gen", "smd"],
            // Many are named as a Genesis game: [`SystemKind::of`].
            SystemKind::Sega32x => &["32x"],
            // .sc = for the SC-3000, the same machine with a keyboard.
            SystemKind::Sg1000 => &["sg", "sc"],
            SystemKind::MasterSystem => &["sms"],
            SystemKind::GameGear => &["gg"],
            // .sgx = for the SuperGrafx, though most of its are .pce too.
            SystemKind::PcEngine => &["pce", "sgx"],
            // Or an archive with its chips in it: [`neogeo`].
            SystemKind::NeoGeo => &["neo"],
        }
    }

    /// Whether its firmware does something by itself, with no game
    /// ([`firmware_alone`]): the Sega CD's plays music and keeps the saves.
    pub fn starts_alone(self) -> bool {
        self == SystemKind::SegaCd
    }

    /// Whether its games are on discs, which are read in pieces and never
    /// whole.
    pub fn uses_discs(self) -> bool {
        matches!(self, SystemKind::PlayStation | SystemKind::SegaCd | SystemKind::PcEngineCd | SystemKind::NeoGeoCd)
    }

    /// Identify a system from a file name's extension: the first it could
    /// be, as a disc image's name doesn't say which system's it is.
    pub fn from_file_name(name: &str) -> Option<Self> {
        let ext = Path::new(name).extension()?.to_str()?.to_ascii_lowercase();
        Self::ALL.into_iter().find(|k| k.extensions().contains(&ext.as_str()))
    }

    /// The extensions its games' files have that say nothing of the
    /// system, which a disc's track has too: such a file is its game only
    /// by what it holds ([`SystemKind::of`]), and the library looks for
    /// one only in the system's own folders.
    pub fn nameless_extensions(self) -> &'static [&'static str] {
        match self {
            SystemKind::Megadrive => &["bin"],
            _ => &[],
        }
    }

    /// The system an unpacked file's game is for: by its name, or by what
    /// it holds where the name says nothing (a Genesis game in a `.bin`).
    /// A 32X game is often called what a Genesis game is, and is known by
    /// what it holds too.
    pub fn of(file: &GameFile) -> Option<Self> {
        let kind = Self::from_file_name(&file.name);
        if kind == Some(SystemKind::Megadrive) || (kind.is_none() && is_nameless(&file.name)) {
            if tessera_megadrive::is_32x(&file.data) {
                return Some(SystemKind::Sega32x);
            }
            return kind.or_else(|| tessera_megadrive::is_cartridge(&file.data).then_some(SystemKind::Megadrive));
        }
        kind
    }

    /// The system an unpacked game of its is for: which of the two, where
    /// it plays two systems' games.
    pub fn game_system(self, file: &GameFile) -> &'static GameSystem {
        match self {
            SystemKind::GameBoy if tessera_gb::Header::parse(&file.data).is_some_and(|h| h.is_color_only()) => &GAME_BOY_COLOR,
            SystemKind::Nes if tessera_nes::is_disk(&file.data) => &FAMICOM_DISK_SYSTEM,
            SystemKind::Snes if is_pack(&file.name) => &SATELLAVIEW,
            SystemKind::PcEngine if tessera_pcengine::is_supergrafx(&file.name, crc32(tessera_pcengine::card(&file.data))) => &SUPERGRAFX,
            _ => self.main_system(),
        }
    }

    /// What its games are for until one has been read: the first of its
    /// systems.
    pub fn main_system(self) -> &'static GameSystem {
        SYSTEMS.into_iter().find(|s| s.kind == self).expect("every kind plays a system's games")
    }
}

/// Whether a file's name says nothing of its system, though a cartridge's
/// game can be in it ([`SystemKind::nameless_extensions`]).
pub fn is_nameless(name: &str) -> bool {
    let Some(ext) = Path::new(name).extension().and_then(|x| x.to_str()).map(str::to_ascii_lowercase) else { return false };
    SystemKind::ALL.iter().any(|k| k.nameless_extensions().contains(&ext.as_str()))
}

/// The longest a file with such a name can be and still be a cartridge:
/// past this it's a disc's track, which isn't read whole.
pub const MAX_NAMELESS_BYTES: u64 = (16 << 20) + 512;

/// Whether a file is an archive a cartridge's game can be in, by its name.
pub fn is_archive(name: &str) -> bool {
    let name = name.to_ascii_lowercase();
    name.ends_with(".zip") || name.ends_with(".7z")
}

/// The extensions of every file that can hold a game: each system's, and
/// archives'.
pub fn extensions() -> Vec<&'static str> {
    SystemKind::ALL.iter().flat_map(|k| k.extensions()).copied().chain(disc::LOOSE_EXTENSIONS).chain(["zip", "7z"]).collect()
}

/// A title from a file name's stem, without No-Intro's, Redump's and
/// GoodTools' tags: "Aladdin (U) [S][!]" is "Aladdin". A disc's number
/// stays, so a game's discs tell apart: "Final Fantasy VII (USA) (Disc 2)"
/// is "Final Fantasy VII (Disc 2)".
pub fn clean_title(stem: &str) -> String {
    let cut = stem.find(['(', '[']).unwrap_or(stem.len());
    let t = stem[..cut].trim();
    if t.is_empty() {
        return stem.to_string();
    }
    let disc = stem[cut..].split('(').map(|tag| tag.split(')').next().unwrap_or("").trim()).find(|tag| {
        tag.strip_prefix("Disc ").is_some_and(|n| !n.is_empty() && n.chars().all(|c| c.is_ascii_digit()))
    });
    match disc {
        Some(disc) => format!("{t} ({disc})"),
        None => t.to_string(),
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
    /// A 7z archive that couldn't be read.
    SevenZip(String),
    Io(std::io::Error),
    /// The system rejected the ROM (bad header etc.).
    InvalidRom(Box<dyn std::error::Error + Send + Sync>),
    /// The disc image couldn't be read.
    Disc(DiscError),
    /// A disc image of something that isn't a game Tessera knows.
    NotAGameDisc { name: String },
    /// A system whose games show in the library but don't run yet.
    NotPlayableYet { system: &'static str },
    /// An archive without some of its chips, which another that should be
    /// beside it has.
    NeedsArchive { name: String },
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
            Self::SevenZip(e) => write!(f, "could not read 7z archive: {e}"),
            Self::Io(e) => write!(f, "could not decompress: {e}"),
            Self::InvalidRom(e) => write!(f, "invalid ROM: {e}"),
            Self::Disc(e) => write!(f, "{e}"),
            Self::NotAGameDisc { name } => write!(f, "{name:?} isn't a disc of a game Tessera plays"),
            Self::NotPlayableYet { system } => write!(f, "{system} games can't be played yet"),
            Self::NeedsArchive { name } => write!(f, "it needs {name} beside it, which has the rest of its chips"),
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

fn is_7z(data: &[u8]) -> bool {
    data.starts_with(b"7z\xBC\xAF\x27\x1C")
}

/// How poor a copy its name says a file is, as the collections that put a
/// game's copies in one archive mark them: `[b1]` is a bad one, `[o1]` too
/// long, `[h1]` and others changed, and `[!]` one known to be good. `Sounds`
/// has the game's sounds alone, with nothing to play. So far
/// only for the TurboGrafx: saves go by the copy's name, and another system's
/// players would lose sight of theirs.
fn how_poor(name: &str) -> u8 {
    if SystemKind::from_file_name(name) != Some(SystemKind::PcEngine) {
        return 0;
    }
    let marks = || name.split('[').skip(1);
    match () {
        _ if name.contains(" Sounds.") => 4,
        _ if marks().any(|m| m.starts_with(['b', 'o'])) => 3,
        _ if marks().any(|m| !m.starts_with('!')) => 2,
        _ if marks().next().is_none() => 1,
        _ => 0,
    }
}

/// The game in a 7z archive: as [`unpack`] picks from a zip, the first
/// supported file in name order.
fn unpack_7z(name: &str, data: Vec<u8>) -> Result<GameFile, LoadError> {
    let failed = |e: sevenz_rust2::Error| LoadError::SevenZip(e.to_string());
    let mut archive = sevenz_rust2::ArchiveReader::new(Cursor::new(data), sevenz_rust2::Password::empty()).map_err(failed)?;
    let mut entries: Vec<(String, u64)> =
        archive.archive().files.iter().filter(|f| f.has_stream() && !f.is_directory()).map(|f| (f.name().to_string(), f.size())).collect();
    entries.sort();
    entries.sort_by_key(|(n, _)| how_poor(n));
    let named = entries.iter().find(|(n, _)| SystemKind::from_file_name(n).is_some());
    let Some((inner, size)) = named.or_else(|| entries.iter().find(|(n, size)| is_nameless(n) && *size <= MAX_NAMELESS_BYTES)).cloned() else {
        return Err(LoadError::NoGameInArchive { entries: entries.into_iter().map(|e| e.0).collect() });
    };
    if size > MAX_ENTRY_BYTES {
        return Err(LoadError::EntryTooLarge { name: inner, size });
    }
    let out = archive.read_file(&inner).map_err(failed)?;
    Ok(GameFile { name: inner, data: out, archive: Some(name.to_string()) })
}

/// Put a file in the slot of a game's cartridge
/// ([`System::slot`]), out of its archive if it is in one.
pub fn fill_slot(system: &mut dyn System, name: &str, data: Vec<u8>) -> Result<(), LoadError> {
    let file = unpack(name, data)?;
    system.set_slot(Some(&file.data)).map_err(|_| LoadError::UnknownFormat { name: file.name })
}

/// Unpack `data` if it's an archive; otherwise pass it through.
pub fn unpack(name: &str, data: Vec<u8>) -> Result<GameFile, LoadError> {
    if is_7z(&data) {
        return unpack_7z(name, data);
    }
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
    entries.sort_by(|a, b| how_poor(&a.1).cmp(&how_poor(&b.1)).then_with(|| a.1.cmp(&b.1)));

    let named = entries.iter().find(|(_, n)| SystemKind::from_file_name(n).is_some());
    let Some((index, inner)) = named.or_else(|| entries.iter().find(|(_, n)| is_nameless(n))).cloned() else {
        return Err(LoadError::NoGameInArchive { entries: entries.into_iter().map(|e| e.1).collect() });
    };

    let file = zip.by_index(index).map_err(LoadError::Archive)?;
    let size = file.size();
    // A disc's track isn't a cartridge, and isn't unpacked to find out.
    if is_nameless(&inner) && size > MAX_NAMELESS_BYTES {
        drop(file);
        return Err(LoadError::NoGameInArchive { entries: entries.into_iter().map(|e| e.1).collect() });
    }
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
    /// list them. `None` for a disc, which isn't read whole.
    pub crc32: Option<u32>,
    pub sha1: Option<[u8; 20]>,
    /// A disc's serial, as on its case (`SLUS-00594`); empty for a
    /// cartridge or a disc that doesn't give one.
    pub serial: String,
    /// Where a disc was sold (`USA`, `Europe`, `Japan`), as it says;
    /// empty if it doesn't, and for a cartridge.
    pub region: &'static str,
}

/// Whether a file is a Satellaview download, by its name: `.bs`.
fn is_pack(name: &str) -> bool {
    Path::new(name).extension().is_some_and(|e| e.eq_ignore_ascii_case("bs"))
}

/// Unpack and identify a game file, reading its header and hashing it.
pub fn identify(name: &str, data: Vec<u8>) -> Result<Identity, LoadError> {
    let file = unpack(name, data)?;
    let kind = SystemKind::of(&file).ok_or_else(|| LoadError::UnknownFormat { name: file.name.clone() })?;
    // What DAT files hash: for the NES, the game without its iNES header;
    // for the Super Nintendo, without a copier's.
    let mut hashed: &[u8] = &file.data;
    let in_order;
    let system = kind.game_system(&file);
    let (also, header_title) = match kind {
        SystemKind::GameBoy => match tessera_gb::Header::parse(&file.data) {
            Some(h) => ((h.is_color() && !h.is_color_only()).then_some(&GAME_BOY_COLOR), h.title),
            None => (None, String::new()),
        },
        // Discs aren't read whole: `identify_file`.
        SystemKind::PlayStation | SystemKind::SegaCd | SystemKind::PcEngineCd | SystemKind::NeoGeoCd => return Err(LoadError::UnknownFormat { name: file.name }),
        SystemKind::Nes if tessera_nes::is_disk(&file.data) => {
            // A disk's sides, without the header some files have.
            if file.data.starts_with(b"FDS\x1A") {
                hashed = file.data.get(16..).unwrap_or_default();
            }
            (None, String::new())
        }
        SystemKind::Nes => {
            if let Ok(h) = tessera_nes::Header::parse(&file.data) {
                hashed = file.data.get(h.data_offset()..).unwrap_or_default();
            }
            // iNES headers have no title.
            (None, String::new())
        }
        SystemKind::Gba => {
            let title = tessera_gba::Header::parse(&file.data).map_or_else(String::new, |h| h.title);
            (None, title)
        }
        // A download has a header of its own, and no copier wrote one.
        SystemKind::Snes if is_pack(&file.name) => {
            (None, tessera_snes::PackHeader::parse(&file.data).map_or_else(String::new, |h| h.title))
        }
        SystemKind::Snes => {
            let header = tessera_snes::Header::parse(&file.data);
            // A copier's header is there or not by the file's length,
            // whether or not the game's own is found.
            if file.data.len() % 0x400 == tessera_snes::COPIER_HEADER {
                hashed = &file.data[tessera_snes::COPIER_HEADER..];
            }
            (None, header.map_or_else(String::new, |h| h.title))
        }
        SystemKind::Megadrive | SystemKind::Sega32x => {
            // A copier's file is hashed as the cartridge has it.
            in_order = tessera_megadrive::plain(&file.data);
            hashed = &in_order;
            (None, tessera_megadrive::Header::parse(&file.data).map_or_else(String::new, |h| h.title))
        }
        // Its games say nothing of themselves.
        SystemKind::Sg1000 => (None, String::new()),
        SystemKind::MasterSystem | SystemKind::GameGear => {
            hashed = tessera_mastersystem::Console::game(&file.data);
            (None, String::new())
        }
        // Nor do a card's.
        SystemKind::PcEngine => {
            hashed = tessera_pcengine::card(&file.data);
            (None, String::new())
        }
        SystemKind::NeoGeo => return neo_identity(&file.name, &file.data),
    };
    Ok(Identity {
        kind,
        file_name: file.name.clone(),
        system,
        also,
        header_title,
        crc32: Some(crc32fast::hash(hashed)),
        sha1: Some(sha1(hashed)),
        serial: String::new(),
        region: "",
    })
}

/// [`identify`] a game file read in pieces: a disc image only as far as
/// telling what's on it takes (a few sectors), a cartridge whole. A cue
/// sheet's files are opened with `beside`.
pub fn identify_file(name: &str, file: Box<dyn ReadSeek>, beside: &mut Beside) -> Result<Identity, LoadError> {
    let mut file = file;
    // A name that says nothing is a cartridge's if it's short enough to
    // be one and holds one; otherwise it's read on as a disc's track.
    if is_nameless(name) {
        let len = file.seek(std::io::SeekFrom::End(0)).map_err(LoadError::Io)?;
        file.seek(std::io::SeekFrom::Start(0)).map_err(LoadError::Io)?;
        if len <= MAX_NAMELESS_BYTES {
            let mut data = Vec::new();
            file.read_to_end(&mut data).map_err(LoadError::Io)?;
            let game = GameFile { name: name.to_string(), data, archive: None };
            if SystemKind::of(&game).is_some() {
                return identify(name, game.data);
            }
            file.seek(std::io::SeekFrom::Start(0)).map_err(LoadError::Io)?;
        }
    }
    // Neither of a Neo Geo cartridge's files is read whole, as large as
    // they are.
    if name.to_ascii_lowercase().ends_with(".neo") {
        let mut header = Vec::new();
        file.take(tessera_neogeo::NEO_HEADER as u64).read_to_end(&mut header).map_err(LoadError::Io)?;
        return neo_identity(name, &header);
    }
    if name.to_ascii_lowercase().ends_with(".zip") {
        if let Some(game) = neo_geo_archive(name, &mut file, beside)? {
            return Ok(Identity {
                kind: SystemKind::NeoGeo,
                file_name: format!("{}.neo", game.name),
                system: &NEO_GEO,
                also: None,
                header_title: game.title.to_string(),
                crc32: None,
                sha1: None,
                serial: String::new(),
                region: "",
            });
        }
        file.seek(std::io::SeekFrom::Start(0)).map_err(LoadError::Io)?;
    }
    if !disc::is_disc(name) {
        let mut data = Vec::new();
        // No cartridge or zip of one comes near this.
        file.take(MAX_ENTRY_BYTES + 1).read_to_end(&mut data).map_err(LoadError::Io)?;
        if data.len() as u64 > MAX_ENTRY_BYTES {
            return Err(LoadError::EntryTooLarge { name: name.to_string(), size: data.len() as u64 });
        }
        return identify(name, data);
    }
    if name.to_ascii_lowercase().ends_with(".pbp") && !disc::pbp::is_playstation(file.as_mut()).map_err(LoadError::Disc)? {
        return Err(LoadError::NotAGameDisc { name: name.to_string() });
    }
    let eboot = eboot_title(name, file.as_mut());
    let not_a_game = || LoadError::NotAGameDisc { name: name.to_string() };
    let mut d = disc::peek(name, file, beside).map_err(LoadError::Disc)?.ok_or_else(not_a_game)?;
    // Before the Sega CD, which takes any disc that starts with music.
    if disc::pc_engine(d.as_mut()).map_err(LoadError::Disc)? {
        return Ok(Identity {
            kind: SystemKind::PcEngineCd,
            file_name: disc::unpacked_name(name).to_string(),
            system: &TURBOGRAFX_CD,
            also: None,
            header_title: String::new(),
            crc32: None,
            sha1: None,
            serial: String::new(),
            region: "",
        });
    }
    if let Some(cd) = disc::sega_cd(d.as_mut()).map_err(LoadError::Disc)? {
        return Ok(Identity {
            kind: SystemKind::SegaCd,
            file_name: disc::unpacked_name(name).to_string(),
            system: &SEGA_CD,
            also: None,
            header_title: cd.title,
            crc32: None,
            sha1: None,
            serial: cd.serial,
            region: cd.region,
        });
    }
    if disc::neo_geo(d.as_mut()).map_err(LoadError::Disc)? {
        return Ok(Identity {
            kind: SystemKind::NeoGeoCd,
            file_name: disc::unpacked_name(name).to_string(),
            system: &NEO_GEO_CD,
            also: None,
            header_title: String::new(),
            crc32: None,
            sha1: None,
            serial: String::new(),
            region: "",
        });
    }
    let ps = disc::playstation(d.as_mut()).map_err(LoadError::Disc)?.ok_or_else(not_a_game)?;
    Ok(Identity {
        kind: SystemKind::PlayStation,
        file_name: eboot.and_then(|t| eboot_name(&t, &ps.serial)).unwrap_or_else(|| disc::unpacked_name(name).to_string()),
        system: &PLAYSTATION,
        also: None,
        header_title: String::new(),
        crc32: None,
        sha1: None,
        serial: ps.serial,
        region: ps.region,
    })
}

/// The Neo Geo cartridge a zip holds, if it's one's: with the archive of the
/// game it's a variant of beside it, where that has some of its chips.
fn neo_geo_archive(name: &str, file: impl Read + std::io::Seek, beside: &mut Beside) -> Result<Option<&'static neogeo::Cartridge>, LoadError> {
    let Some(mut chips) = neogeo::chips(file) else { return Ok(None) };
    let Some((game, in_two)) = neogeo::find(name, &chips) else { return Ok(None) };
    if in_two {
        let other = format!("{}.zip", game.parent);
        chips.extend(beside(&other).ok().and_then(neogeo::chips).unwrap_or_default());
        if !neogeo::is_whole(game, &chips) {
            return Err(LoadError::NeedsArchive { name: other });
        }
    }
    Ok(Some(game))
}

/// Build a Neo Geo game from the archive `data`, and the one of the game
/// it's a variant of.
fn neo_geo(name: &str, data: Vec<u8>, game: &neogeo::Cartridge, beside: &mut Beside) -> Result<Loaded, LoadError> {
    let invalid = |e: zip::result::ZipError| LoadError::InvalidRom(Box::new(e));
    // Many archives have the BIOS in with the game's chips.
    let mut bios = tessera_neogeo::Chips::default();
    bios.add_zip(&data).map_err(|e| LoadError::InvalidRom(e.into()))?;
    let mut other = Vec::new();
    if !game.parent.is_empty() && let Ok(mut file) = beside(&format!("{}.zip", game.parent)) {
        file.read_to_end(&mut other).map_err(LoadError::Io)?;
    }
    let mut archives = vec![zip::ZipArchive::new(Cursor::new(&data[..])).map_err(invalid)?];
    archives.extend(zip::ZipArchive::new(Cursor::new(&other[..])).ok());
    let image = neogeo::put_together(game, &archives).map_err(invalid)?;
    let mut console = tessera_neogeo::NeoGeo::new(image).map_err(|e| LoadError::InvalidRom(Box::new(e)))?;
    console.take_bios(bios);
    Ok(Loaded {
        system: Box::new(console),
        kind: SystemKind::NeoGeo,
        title: game.title.to_string(),
        // As with a disc: too much to keep twice.
        file: GameFile { name: name.to_string(), data: Vec::new(), archive: None },
    })
}

/// What a `.neo` file is, from its header.
fn neo_identity(name: &str, header: &[u8]) -> Result<Identity, LoadError> {
    if !tessera_neogeo::is_neo(header) {
        return Err(LoadError::UnknownFormat { name: name.to_string() });
    }
    Ok(Identity {
        kind: SystemKind::NeoGeo,
        file_name: name.to_string(),
        system: &NEO_GEO,
        also: None,
        header_title: String::new(),
        crc32: None,
        sha1: None,
        serial: String::new(),
        region: "",
    })
}

/// Whether `name` is the one every disc packed for a PSP has, so it says
/// nothing of the game.
pub fn is_eboot(name: &str) -> bool {
    name.eq_ignore_ascii_case("EBOOT.PBP")
}

/// The title inside the disc file `file`, if `name` doesn't say what it
/// is ([`is_eboot`]); empty if there's none inside either.
fn eboot_title(name: &str, file: &mut dyn ReadSeek) -> Option<String> {
    is_eboot(name).then(|| disc::pbp::title(file).unwrap_or_default())
}

/// The file name an `EBOOT.PBP` goes by, for its title and its saves:
/// `Title [SLUS-00594].pbp`.
fn eboot_name(title: &str, serial: &str) -> Option<String> {
    let title = title.replace(['/', '\\'], "-");
    match (title.is_empty(), serial.is_empty()) {
        (true, true) => None,
        (true, false) => Some(format!("{serial}.pbp")),
        (false, true) => Some(format!("{title}.pbp")),
        (false, false) => Some(format!("{title} [{serial}].pbp")),
    }
}

/// The CRC-32 a game is known by ([`Identity::crc32`]).
pub fn crc32(data: &[u8]) -> u32 {
    crc32fast::hash(data)
}

/// Games on machines joined by a link cable: one system, and each game's
/// file, the first machine's first.
pub struct LoadedPair {
    pub system: Box<dyn System>,
    pub kind: SystemKind,
    pub files: Vec<GameFile>,
}

/// The file name of no game at all, with no data: a machine past the
/// first with no cartridge in it, which plays from the first's
/// ([`SystemKind::shares_a_cartridge`]).
pub const NO_CARTRIDGE: &str = "No cartridge.gba";

/// A system with no game in it, to start on firmware file `i` of its
/// list: a Sega CD of that file's region with its drive empty. `None`
/// for a system whose firmware shows nothing by itself. Its saves are
/// its own, as each game's are.
pub fn firmware_alone(kind: SystemKind, i: usize) -> Option<Loaded> {
    use tessera_megadrive::Region;
    if !kind.starts_alone() {
        return None;
    }
    let (region, title) = match i {
        0 => (Region::Americas, "Sega CD BIOS (USA)"),
        1 => (Region::Europe, "Mega-CD BIOS (Europe)"),
        2 => (Region::Japan, "Mega-CD BIOS (Japan)"),
        _ => return None,
    };
    Some(Loaded {
        system: Box::new(tessera_megadrive::SegaCd::new(Vec::new(), Vec::new(), 0, region)),
        kind,
        title: title.to_string(),
        file: GameFile { name: format!("{title}.bin"), data: Vec::new(), archive: None },
    })
}

/// [`load`] two games or more ([`SystemKind::most_linked`] at most) and
/// join their machines with a link cable.
pub fn load_linked(games: Vec<(&str, Vec<u8>)>) -> Result<LoadedPair, LoadError> {
    load_joined(games, false)
}

/// As [`load_linked`], with no cable: each machine has a Wireless
/// Adapter, for a system that has one ([`SystemKind::has_wireless`]).
pub fn load_wireless(games: Vec<(&str, Vec<u8>)>) -> Result<LoadedPair, LoadError> {
    load_joined(games, true)
}

fn load_joined(games: Vec<(&str, Vec<u8>)>, wireless: bool) -> Result<LoadedPair, LoadError> {
    if games.first().is_some_and(|g| g.1.is_empty()) {
        return Err(LoadError::UnknownFormat { name: games[0].0.to_string() });
    }
    let mut files = Vec::new();
    let mut machines = Vec::new();
    let mut advances = Vec::new();
    let mut gears = Vec::new();
    for (name, data) in games {
        let file = unpack(name, data)?;
        match SystemKind::from_file_name(&file.name) {
            Some(SystemKind::GameBoy) => machines.push(game_boy(&file)?),
            Some(SystemKind::Gba) => advances.push(tessera_gba::Gba::new(file.data.clone())),
            Some(SystemKind::PlayStation) => return Err(LoadError::NotPlayableYet { system: "PlayStation" }),
            Some(kind @ (SystemKind::Nes | SystemKind::Snes | SystemKind::Megadrive | SystemKind::SegaCd | SystemKind::Sega32x | SystemKind::Sg1000 | SystemKind::MasterSystem | SystemKind::PcEngine | SystemKind::PcEngineCd | SystemKind::NeoGeo | SystemKind::NeoGeoCd)) => return Err(LoadError::NoLinkCable { system: kind.label() }),
            Some(SystemKind::GameGear) => gears.push(game_gear(&file)?),
            None => return Err(LoadError::UnknownFormat { name: file.name }),
        }
        files.push(file);
    }
    if machines.is_empty() && (2..=tessera_gba::link::MOST).contains(&advances.len()) {
        let joined = if wireless { tessera_gba::Linked::wireless(advances) } else { tessera_gba::Linked::new(advances) };
        return Ok(LoadedPair { system: Box::new(joined), kind: SystemKind::Gba, files });
    }
    if machines.is_empty() && advances.is_empty() && gears.len() == 2 {
        let (Some(second), Some(first)) = (gears.pop(), gears.pop()) else { unreachable!("two games") };
        let system = Box::new(tessera_mastersystem::Linked::new(first, second));
        return Ok(LoadedPair { system, kind: SystemKind::GameGear, files });
    }
    if !gears.is_empty() {
        let system = if machines.is_empty() && advances.is_empty() { "That many" } else { "A Game Gear and another system" };
        return Err(LoadError::NoLinkCable { system });
    }
    // The two cables don't fit each other's machines, and a Game Boy's
    // joins two.
    if !advances.is_empty() || machines.len() != 2 {
        let system = if advances.is_empty() || machines.is_empty() { "That many" } else { "A Game Boy and a Game Boy Advance" };
        return Err(LoadError::NoLinkCable { system });
    }
    let (Some(second), Some(first)) = (machines.pop(), machines.pop()) else { unreachable!("two games") };
    let system = Box::new(tessera_gb::Linked::new(first, second));
    Ok(LoadedPair { system, kind: SystemKind::GameBoy, files })
}

fn game_gear(file: &GameFile) -> Result<tessera_mastersystem::Console, LoadError> {
    let crc32 = crc32(tessera_mastersystem::Console::game(&file.data));
    tessera_mastersystem::Console::new(&file.data, crc32, true).map_err(|e| LoadError::InvalidRom(Box::new(e)))
}

fn game_boy(file: &GameFile) -> Result<tessera_gb::GameBoy, LoadError> {
    let cart = tessera_gb::Cartridge::from_bytes(file.data.clone()).map_err(|e| LoadError::InvalidRom(Box::new(e)))?;
    Ok(tessera_gb::GameBoy::new(Some(cart)))
}

/// A title from a game's file name.
fn file_title(name: &str) -> String {
    clean_title(&Path::new(name).file_stem().unwrap_or_default().to_string_lossy())
}

/// A disc game, ready to run: read a sector at a time from `file`, a cue
/// sheet's files opened with `beside`, with the game's other discs
/// ([`disc::open_set`]). Its save is its memory card.
pub fn load_disc(name: &str, file: Box<dyn ReadSeek>, beside: &mut Beside) -> Result<Loaded, LoadError> {
    let mut file = file;
    let eboot = eboot_title(name, file.as_mut());
    let mut set = disc::open_set(name, file, beside).map_err(LoadError::Disc)?;
    if disc::pc_engine(set.discs[set.first].as_mut()).map_err(LoadError::Disc)? {
        let name = disc::unpacked_name(name);
        return Ok(Loaded {
            system: Box::new(tessera_pcengine::PcEngine::with_disc(set.discs.swap_remove(set.first))),
            kind: SystemKind::PcEngineCd,
            title: file_title(name),
            file: GameFile { name: name.to_string(), data: Vec::new(), archive: None },
        });
    }
    if let Some(cd) = disc::sega_cd(set.discs[set.first].as_mut()).map_err(LoadError::Disc)? {
        let region = match cd.region {
            "USA" => tessera_megadrive::Region::Americas,
            "Europe" => tessera_megadrive::Region::Europe,
            "Japan" => tessera_megadrive::Region::Japan,
            _ => tessera_megadrive::Region::Auto,
        };
        let name = disc::unpacked_name(name);
        return Ok(Loaded {
            system: Box::new(tessera_megadrive::SegaCd::new(set.discs, set.names, set.first, region)),
            kind: SystemKind::SegaCd,
            title: file_title(name),
            file: GameFile { name: name.to_string(), data: Vec::new(), archive: None },
        });
    }
    if disc::neo_geo(set.discs[set.first].as_mut()).map_err(LoadError::Disc)? {
        let name = disc::unpacked_name(name);
        return Ok(Loaded {
            system: Box::new(tessera_neogeo::NeoGeoCd::new(set.discs.swap_remove(set.first))),
            kind: SystemKind::NeoGeoCd,
            title: file_title(name),
            file: GameFile { name: name.to_string(), data: Vec::new(), archive: None },
        });
    }
    let own = eboot.and_then(|title| {
        let ps = disc::playstation(set.discs[set.first].as_mut()).ok().flatten();
        eboot_name(&title, &ps.map_or(String::new(), |p| p.serial))
    });
    let name = own.as_deref().unwrap_or(disc::unpacked_name(name));
    Ok(Loaded {
        system: Box::new(tessera_psx::PlayStation::with_discs(set.discs, set.names, set.first)),
        kind: SystemKind::PlayStation,
        title: file_title(name),
        file: GameFile { name: name.to_string(), data: Vec::new(), archive: None },
    })
}

/// The names a disc that comes with the cartridge file `name` can have: a
/// Genesis game that plays its music from one, with a Sega CD attached.
/// None for a file that isn't a Genesis cartridge's by its name, or one
/// that could be the disc's own track (`.bin`).
pub fn disc_names(name: &str) -> Vec<String> {
    match name.rsplit_once('.') {
        Some((stem, x)) if ["md", "gen", "smd", "zip", "7z"].iter().any(|e| x.eq_ignore_ascii_case(e)) => ["cue", "chd"].map(|x| format!("{stem}.{x}")).to_vec(),
        _ => Vec::new(),
    }
}

/// [`load`], and for a Genesis cartridge the disc of the same name beside
/// it ([`disc_names`]), if there is one.
pub fn load_beside(name: &str, data: Vec<u8>, beside: &mut Beside) -> Result<Loaded, LoadError> {
    if is_zip(&data)
        && let Some(game) = neo_geo_archive(name, Cursor::new(&data), beside)?
    {
        return neo_geo(name, data, game, beside);
    }
    let mut loaded = load(name, data)?;
    if loaded.kind != SystemKind::Megadrive {
        return Ok(loaded);
    }
    for disc in disc_names(name) {
        let Ok(file) = beside(&disc) else { continue };
        let mut opened = match disc::open(&disc, file, beside) {
            Ok(d) => d,
            // The cartridge plays without it.
            Err(e) => {
                log::warn!("{name} plays without its disc {disc}: {e}");
                continue;
            }
        };
        // One that starts by itself is another game of the same name.
        if disc::sega_cd(opened.as_mut()).ok().flatten().is_some_and(|d| !d.region.is_empty()) {
            continue;
        }
        let console = tessera_megadrive::Genesis::new(&loaded.file.data, tessera_megadrive::Region::Auto).map_err(|e| LoadError::InvalidRom(Box::new(e)))?;
        loaded.system = Box::new(console.with_disc(opened));
        break;
    }
    Ok(loaded)
}

/// Unpack, identify and build in one step.
pub fn load(name: &str, data: Vec<u8>) -> Result<Loaded, LoadError> {
    let mut file = unpack(name, data)?;
    let kind = SystemKind::of(&file).ok_or_else(|| LoadError::UnknownFormat { name: file.name.clone() })?;

    let (system, title): (Box<dyn System>, String) = match kind {
        SystemKind::GameBoy => {
            let gb = game_boy(&file)?;
            let title = gb.cartridge().map_or_else(String::new, |c| c.header.title.clone());
            (Box::new(gb), title)
        }
        // Discs are read in pieces: `load_disc`.
        SystemKind::PlayStation | SystemKind::SegaCd | SystemKind::PcEngineCd | SystemKind::NeoGeoCd => return Err(LoadError::UnknownFormat { name: file.name }),
        SystemKind::Megadrive | SystemKind::Sega32x => {
            let console = tessera_megadrive::Genesis::new(&file.data, tessera_megadrive::Region::Auto).map_err(|e| LoadError::InvalidRom(Box::new(e)))?;
            let title = tessera_megadrive::Header::parse(&file.data).map_or_else(String::new, |h| h.title);
            (Box::new(console), title)
        }
        SystemKind::PcEngine => {
            let console = tessera_pcengine::PcEngine::new(&file.data, crc32(tessera_pcengine::card(&file.data)), kind.game_system(&file).id == SUPERGRAFX.id).map_err(|e| LoadError::InvalidRom(Box::new(e)))?;
            (Box::new(console), String::new())
        }
        SystemKind::NeoGeo => {
            let console = tessera_neogeo::NeoGeo::new(std::mem::take(&mut file.data)).map_err(|e| LoadError::InvalidRom(Box::new(e)))?;
            (Box::new(console), String::new())
        }
        SystemKind::Sg1000 => {
            let console = tessera_sg1000::Sg1000::new(&file.data, crc32(&file.data), file.name.to_ascii_lowercase().ends_with(".sc")).map_err(|e| LoadError::InvalidRom(Box::new(e)))?;
            (Box::new(console), String::new())
        }
        SystemKind::MasterSystem | SystemKind::GameGear => {
            let crc32 = crc32(tessera_mastersystem::Console::game(&file.data));
            let console = tessera_mastersystem::Console::new(&file.data, crc32, kind == SystemKind::GameGear).map_err(|e| LoadError::InvalidRom(Box::new(e)))?;
            (Box::new(console), String::new())
        }
        SystemKind::Nes => {
            let cart = tessera_nes::Cartridge::from_bytes(&file.data).map_err(|e| LoadError::InvalidRom(Box::new(e)))?;
            // iNES headers have no title.
            (Box::new(tessera_nes::Nes::new(cart)), String::new())
        }
        SystemKind::Gba => {
            let title = tessera_gba::Header::parse(&file.data).map_or_else(String::new, |h| h.title);
            (Box::new(tessera_gba::Gba::new(file.data.clone())), title)
        }
        // A download starts as the BS-X cartridge would start it, with
        // no town before it, once that cartridge's file is found.
        SystemKind::Snes if is_pack(&file.name) => {
            let cart = tessera_snes::Cart::for_pack(&file.data).map_err(|e| LoadError::InvalidRom(Box::new(e)))?;
            let title = cart.header.title.clone();
            (Box::new(tessera_snes::Snes::new(cart)), title)
        }
        SystemKind::Snes => {
            let cart = tessera_snes::Cart::from_bytes(&file.data).map_err(|e| LoadError::InvalidRom(Box::new(e)))?;
            // Most of the cartridges with a chip of their own come later.
            if !cart.playable() {
                return Err(LoadError::NotPlayableYet { system: "Super Nintendo special-chip" });
            }
            let title = cart.header.title.trim().to_string();
            (Box::new(tessera_snes::Snes::new(cart)), title)
        }
    };
    let title = if title.is_empty() { file_title(&file.name) } else { title };
    Ok(Loaded { system, kind, title, file })
}

/// The hardware renderer for a system (by [`tessera_core::SystemInfo`]'s
/// id) that has one, on this device: it draws what
/// [`tessera_core::System::hardware_video`] gives.
pub fn hardware_renderer(system: &str, device: &tessera_gpu::wgpu::Device, queue: &tessera_gpu::wgpu::Queue) -> Option<Box<dyn tessera_gpu::HardwareRenderer + Send>> {
    match system {
        "psx" => {
            // A GPU that can't make it (too few storage buffers, say) says
            // so here, and the game draws in software, instead of wgpu's
            // error stopping the thread.
            let scope = device.push_error_scope(tessera_gpu::wgpu::ErrorFilter::Validation);
            let renderer = tessera_psx::hw::Renderer::new(device, queue, 1);
            if let Some(e) = tessera_gpu::spin_on(scope.pop()) {
                log::error!("gpu: the PlayStation's renderer can't be made on this GPU, so it draws in software: {e}");
                return None;
            }
            Some(Box::new(renderer))
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_cable_joins_as_many_as_the_system_allows() {
        let advance = |n: usize| (0..n).map(|_| ("Race.gba", vec![0u8; 0x200])).collect::<Vec<_>>();
        for n in 2..=4 {
            let linked = load_linked(advance(n)).unwrap();
            assert_eq!((linked.kind, linked.files.len()), (SystemKind::Gba, n));
            assert!(linked.system.machine(n - 1).is_some() && linked.system.machine(n).is_none());
        }
        let gear = || ("Race.gg", vec![0u8; 0x8000]);
        assert_eq!(load_linked(vec![gear(), gear()]).unwrap().kind, SystemKind::GameGear);
        for wrong in [vec![gear()], vec![gear(), gear(), gear()], vec![gear(), ("Race.gba", vec![0u8; 0x200])]] {
            assert!(matches!(load_linked(wrong), Err(LoadError::NoLinkCable { .. })));
        }
        assert!(matches!(load_linked(advance(5)), Err(LoadError::NoLinkCable { .. })));
        // One cartridge between them: the first has it.
        let shared = load_linked(vec![("Race.gba", vec![0u8; 0x200]), (NO_CARTRIDGE, Vec::new())]).unwrap();
        assert_eq!(shared.files[1].name, NO_CARTRIDGE);
        assert!(load_linked(vec![(NO_CARTRIDGE, Vec::new()), ("Race.gba", vec![0u8; 0x200])]).is_err());
        assert!(SystemKind::Gba.shares_a_cartridge() && !SystemKind::GameBoy.shares_a_cartridge());
        assert!(matches!(load_linked(advance(1)), Err(LoadError::NoLinkCable { .. })));
        // With no cable: as many, for the system that has an adapter.
        assert_eq!(load_wireless(advance(4)).unwrap().files.len(), 4);
        assert!(SystemKind::Gba.has_wireless() && !SystemKind::GameBoy.has_wireless());
        assert_eq!((SystemKind::Gba.most_linked(), SystemKind::GameBoy.most_linked(), SystemKind::Nes.most_linked()), (4, 2, 1));
    }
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
    fn a_good_copy_is_picked_from_an_archive() {
        let pick = |names: &[&str]| {
            let files: Vec<(&str, &[u8])> = names.iter().map(|n| (*n, &b"x"[..])).collect();
            unpack("x.zip", make_zip(&files)).unwrap().name
        };
        assert_eq!(pick(&["A (J) [a1].pce", "A (J) [b1].pce", "A (J).pce"]), "A (J).pce");
        assert_eq!(pick(&["A (J) [b1].pce", "A (J) [T+Eng].pce", "A (J) [o1].pce"]), "A (J) [T+Eng].pce");
        assert_eq!(pick(&["A (J).pce", "A (U) [!].pce"]), "A (U) [!].pce");
        assert_eq!(pick(&["A (J) Sounds.pce", "A (J).pce"]), "A (J).pce");
        assert_eq!(pick(&["A (J) [b1].gb", "A (J).gb"]), "A (J) [b1].gb");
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

    /// A 7z archive (LZMA2) holding readme.txt and game.gb, which is 300
    /// bytes of 7.
    const SEVEN_ZIP: &[u8] = b"\x37\x7a\xbc\xaf\x27\x1c\x00\x04\x8a\xa7\x9d\x15\x88\x00\x00\x00\x00\x00\x00\x00\x20\x00\x00\x00\x00\x00\x00\x00\x46\x11\xe0\x0c\xe0\x01\x35\x00\x13\x5d\x00\x03\xef\xfb\xb7\xc1\xb4\x29\x6c\x7a\x30\xec\xcf\x41\xc7\x2f\xe2\xd7\x06\x00\x00\x00\x00\x81\x33\x07\xae\x0f\xcf\xb5\xef\x10\x0f\xeb\xea\x9c\xbf\x36\x3d\xfe\xd4\x16\x43\x1a\x27\x40\xec\x88\xf9\x99\x27\x23\x66\xe0\x86\x28\x77\xa3\x57\x4f\x68\x68\x05\xf8\xb9\xdc\xc6\xc5\x4d\x3f\x7b\x19\xa9\xea\x42\x03\x93\xeb\x61\x5f\x35\x32\xaa\xa4\xcf\x06\x67\x96\x11\x4c\x89\xb8\x5d\xd6\xe6\x71\x1c\x68\xf3\x64\x5b\x50\x15\x17\x4d\x8a\xdc\xf9\x21\xc3\xc8\x0c\x88\x6e\xd1\x46\xeb\x1e\xa1\x35\xdf\x88\x51\xb1\x2c\xf1\x0b\x5b\x5c\x00\x17\x06\x1b\x01\x09\x6d\x00\x07\x0b\x01\x00\x01\x23\x03\x01\x01\x05\x5d\x00\x10\x00\x00\x0c\x7e\x0a\x01\xd3\x22\xbe\x59\x00\x00";

    #[test]
    fn a_7z_gives_its_game_and_skips_extras() {
        let f = unpack("Game.7z", SEVEN_ZIP.to_vec()).unwrap();
        assert_eq!((f.name.as_str(), f.archive.as_deref()), ("game.gb", Some("Game.7z")));
        assert_eq!(f.data, [7; 300]);
        assert!(is_archive("A Game (Japan).7Z") && is_archive("a.zip") && !is_archive("a.gb"));
        // Cut short, it says so.
        assert!(matches!(unpack("Game.7z", SEVEN_ZIP[..150].to_vec()), Err(LoadError::SevenZip(_))));
    }

    /// Game Boy Advance games are known by their header, and start.
    /// Super Nintendo games are known by their header, hashed without a
    /// copier's; one with a chip of its own says plainly that it can't be
    /// played yet.
    #[test]
    fn a_satellaview_download_is_its_own_system() {
        let mut pack = vec![0u8; 0x10_0000];
        pack[0x7FC0..0x7FC7].copy_from_slice(b"BS TEST");
        pack[0x7FD6..0x7FDB].copy_from_slice(&[0x90, 0x60, 0x20, 0x30, 0x33]);
        let sum = tessera_snes::pack::checksum(&pack, 0x7FB0, 0);
        pack[0x7FDC..0x7FDE].copy_from_slice(&(sum ^ 0xFFFF).to_le_bytes());
        pack[0x7FDE..0x7FE0].copy_from_slice(&sum.to_le_bytes());
        let id = identify("Test (Japan).bs", pack.clone()).unwrap();
        assert_eq!((id.kind, id.system.id, id.header_title.as_str()), (SystemKind::Snes, "satellaview", "BS TEST"));
        assert_eq!(GameSystem::by_folder("satellaview").map(|s| s.name), Some("Satellaview"));
        // The same bytes named as a cartridge are the Super Nintendo's.
        assert_eq!(identify("Test (Japan).sfc", pack.clone()).unwrap().system.id, "snes");
        // It waits for the BS-X cartridge's file, whose program it may
        // call.
        let game = load("Test (Japan).bs", pack).unwrap();
        assert_eq!((game.title.as_str(), game.system.missing_firmware()), ("BS TEST", Some("BS-X.bin")));
        let mut system = game.system;
        // Another cartridge's file isn't it.
        let mut bios = vec![0u8; 0x10_0000];
        bios[0x7FC0..0x7FD0].copy_from_slice(b"Satellaview BS-X");
        bios[0x7FD5..0x7FDB].copy_from_slice(&[0x30, 0xE5, 0x0A, 0x05, 0x00, 0x33]);
        bios[0x7FFC..0x7FFE].copy_from_slice(&[0x00, 0x80]);
        bios[0] = 0x78;
        assert!(system.load_bios("BS-X.bin", &bios).is_err());
        bios[0x7FB2..0x7FB6].copy_from_slice(b"ZBSJ");
        system.load_bios("BS-X.bin", &bios).unwrap();
        assert_eq!(system.missing_firmware(), None);
        // The cartridge's save memory is kept, and the pack's only once
        // something is written to it.
        assert_eq!(system.battery_save().map(|save| save.len()), Some(0x8000));
    }

    #[test]
    fn a_cartridge_with_a_slot_takes_a_memory_pack() {
        let mut rom = vec![0u8; 0x10_0000];
        rom[0x7FC0..0x7FD5].copy_from_slice(b"SLOT TEST            ");
        rom[0x7FB2..0x7FB6].copy_from_slice(b"ZSTJ");
        rom[0x7FD5..0x7FDB].copy_from_slice(&[0x20, 0x02, 0x0A, 0x05, 0x00, 0x33]);
        rom[0x7FFC..0x7FFE].copy_from_slice(&[0x00, 0x80]);
        rom[0] = 0x78;
        let mut game = load("Slot Test (Japan).sfc", rom.clone()).unwrap();
        assert_eq!(game.system.slot(), Some("Memory pack"));
        assert!(game.system.diagnostics()[0].ends_with("an empty slot)"), "{}", game.system.diagnostics()[0]);
        // A pack is so many blocks of 128 KiB, and nothing else goes in.
        assert!(fill_slot(game.system.as_mut(), "Data (Japan).bs", vec![0xFF; 0x1_0000]).is_err());
        fill_slot(game.system.as_mut(), "Data (Japan).bs", vec![0xFF; 0x2_0000]).unwrap();
        assert!(game.system.diagnostics()[0].ends_with("a memory pack in its slot)"));
        game.system.set_slot(None).unwrap();
        assert!(game.system.diagnostics()[0].ends_with("an empty slot)"));
        // A plain cartridge has no slot, and a download's own cartridge
        // doesn't offer its.
        rom[0x7FB2..0x7FB6].copy_from_slice(b"ASTJ");
        let mut plain = load("Plain (Japan).sfc", rom).unwrap();
        assert!(plain.system.slot().is_none() && plain.system.set_slot(None).is_err());
    }

    /// A Genesis game of 32 KB with a header, and the same as a copier
    /// wrote it.
    fn genesis_game() -> (Vec<u8>, Vec<u8>) {
        let mut rom = vec![0u8; 0x8000];
        rom[0x100..0x110].copy_from_slice(b"SEGA GENESIS    ");
        rom[0x120..0x180].fill(b' ');
        rom[0x150..0x159].copy_from_slice(b"TEST GAME");
        rom[0x1F0..0x1F3].copy_from_slice(b"U  ");
        let mut smd = vec![0u8; tessera_megadrive::SMD_HEADER];
        (smd[8], smd[9]) = (0xAA, 0xBB);
        for block in rom.chunks(0x4000) {
            smd.extend(block.iter().skip(1).step_by(2));
            smd.extend(block.iter().step_by(2));
        }
        (rom, smd)
    }

    #[test]
    fn an_sg_1000_game_is_known_and_starts() {
        // JR to itself.
        let mut rom = vec![0u8; 0x2000];
        rom[..2].copy_from_slice(&[0x18, 0xFE]);
        let id = identify("Test Game (Japan).sg", rom.clone()).unwrap();
        assert_eq!((id.kind, id.system.id, id.crc32), (SystemKind::Sg1000, "sg-1000", Some(crc32fast::hash(&rom))));
        for folder in ["sg-1000", "Sega - SG-1000"] {
            assert_eq!(GameSystem::by_folder(folder), Some(&SG_1000));
        }
        let mut loaded = load("Test Game (Japan).sg", rom).unwrap();
        assert_eq!((loaded.kind, loaded.title.as_str()), (SystemKind::Sg1000, "Test Game"));
        loaded.system.run_frame(&tessera_core::InputState::default());
        assert_eq!((loaded.system.framebuffer().width, loaded.system.framebuffer().height), (256, 192));
    }

    #[test]
    fn master_system_and_game_gear_games_are_known_and_start() {
        // JR to itself.
        let mut rom = vec![0u8; 0x8000];
        rom[..2].copy_from_slice(&[0x18, 0xFE]);
        for (ext, kind, system, size) in [
            ("sms", SystemKind::MasterSystem, &MASTER_SYSTEM, (256, 192)),
            ("gg", SystemKind::GameGear, &GAME_GEAR, (160, 144)),
        ] {
            let name = format!("Test Game (USA).{ext}");
            let id = identify(&name, rom.clone()).unwrap();
            assert_eq!((id.kind, id.system, id.crc32), (kind, system, Some(crc32fast::hash(&rom))));
            // The same with what a copier put before it.
            let copied = [vec![0; 0x200], rom.clone()].concat();
            assert_eq!(identify(&name, copied.clone()).unwrap().crc32, id.crc32);
            let mut loaded = load(&name, copied).unwrap();
            assert_eq!((loaded.kind, loaded.title.as_str(), loaded.system.info().id), (kind, "Test Game", system.id));
            loaded.system.run_frame(&tessera_core::InputState::default());
            assert_eq!((loaded.system.framebuffer().width, loaded.system.framebuffer().height), size);
        }
        for folder in ["mastersystem", "Sega - Master System - Mark III", "Mark III"] {
            assert_eq!(GameSystem::by_folder(folder), Some(&MASTER_SYSTEM));
        }
        assert_eq!(GameSystem::by_folder("Sega - Game Gear"), Some(&GAME_GEAR));
    }

    #[test]
    fn a_genesis_game_is_known_and_starts() {
        let (rom, smd) = genesis_game();
        let id = identify("Test Game (USA).md", rom.clone()).unwrap();
        assert_eq!((id.kind, id.system.id, id.header_title.as_str()), (SystemKind::Megadrive, "megadrive", "TEST GAME"));
        assert_eq!(id.crc32, Some(crc32fast::hash(&rom)));
        // A copier's file is the same game: hashed as the cartridge has it.
        let copied = identify("Test Game (USA).smd", smd).unwrap();
        assert_eq!((copied.crc32, copied.sha1, copied.header_title.as_str()), (id.crc32, id.sha1, "TEST GAME"));
        assert_eq!(SystemKind::from_file_name("game.GEN"), Some(SystemKind::Megadrive));
        assert_eq!(GameSystem::by_folder("genesis").map(|s| s.id), Some("megadrive"));
        assert_eq!(GameSystem::by_folder("Sega Mega Drive").map(|s| s.id), Some("megadrive"));
        let loaded = load("Test Game (USA).md", rom).unwrap();
        assert_eq!((loaded.kind, loaded.title.as_str()), (SystemKind::Megadrive, "TEST GAME"));
    }

    #[test]
    fn a_bin_is_a_genesis_game_by_what_it_holds() {
        let (rom, _) = genesis_game();
        // The name says nothing, so only what's in it does.
        assert_eq!(SystemKind::from_file_name("Test Game.bin"), None);
        assert!(is_nameless("Test Game.BIN") && !is_nameless("Test Game.md"));
        assert_eq!(identify("Test Game.bin", rom.clone()).unwrap().kind, SystemKind::Megadrive);
        assert!(matches!(identify("Track 1.bin", vec![0u8; 0x8000]), Err(LoadError::UnknownFormat { .. })));
        // In an archive too, behind a file whose name does say.
        let zip = make_zip(&[("Test Game.bin", &rom), ("readme.txt", b"hello")]);
        assert_eq!(identify("Test Game.zip", zip).unwrap().system.id, "megadrive");
        let both = make_zip(&[("a.bin", &rom), ("b.gb", &[0u8; 0x8000])]);
        assert_eq!(unpack("both.zip", both).unwrap().name, "b.gb");
        // Read in pieces, as the library reads: a cartridge is found, and a
        // disc's track still goes to the disc reader.
        let mut none = |_: &str| -> std::io::Result<Box<dyn ReadSeek>> { Err(std::io::ErrorKind::NotFound.into()) };
        let id = identify_file("Test Game.bin", Box::new(Cursor::new(rom)), &mut none).unwrap();
        assert_eq!(id.kind, SystemKind::Megadrive);
        let track = identify_file("Track 1.bin", Box::new(Cursor::new(vec![0u8; 2352 * 20])), &mut none);
        assert!(matches!(track, Err(LoadError::NotAGameDisc { .. } | LoadError::Disc(_))), "{:?}", track.err());
    }

    #[test]
    fn a_snes_game_is_known_and_starts() {
        let mut rom = vec![0u8; 0x8000];
        rom[0x7FC0..0x7FD5].copy_from_slice(b"SUPER MARIOWORLD     ");
        rom[0x7FD5] = 0x20;
        rom[0x7FFC..0x7FFE].copy_from_slice(&[0x00, 0x80]);
        rom[0] = 0x78;
        let id = identify("Super Mario World (USA).sfc", rom.clone()).unwrap();
        assert_eq!((id.kind, id.system.id, id.header_title.as_str()), (SystemKind::Snes, "snes", "SUPER MARIOWORLD"));
        let mut copied = vec![0u8; 512];
        copied.extend(&rom);
        let with = identify("Super Mario World (USA).smc", copied).unwrap();
        assert_eq!((with.crc32, with.header_title), (Some(crc32fast::hash(&rom)), id.header_title));
        assert_eq!(GameSystem::by_folder("Super Nintendo").map(|s| s.id), Some("snes"));
        assert_eq!(GameSystem::by_folder("sfc").map(|s| s.id), Some("snes"));
        assert_eq!(SystemKind::from_file_name("game.SWC"), Some(SystemKind::Snes));
        let mut loaded = load("game.sfc", rom.clone()).unwrap();
        loaded.system.run_frame(&Default::default());
        assert_eq!((loaded.title.as_str(), loaded.system.framebuffer().width), ("SUPER MARIOWORLD", 256));
        // An SA-1 starts too, and an S-DD1; a Super Game Boy doesn't.
        rom[0x7FD6] = 0x35;
        assert!(load("game.sfc", rom.clone()).is_ok());
        rom[0x7FD6] = 0x45;
        assert!(load("game.sfc", rom.clone()).is_ok());
        // A DSP starts once it has its chip's file, and says which.
        rom[0x7FD6] = 0x03;
        let mut dsp = load("game.sfc", rom.clone()).unwrap().system;
        assert!(dsp.missing_firmware().is_some_and(|m| m.contains("dsp1b.rom")));
        dsp.load_bios("dsp1b.rom", &[0; 0x2000]).unwrap();
        assert_eq!(dsp.missing_firmware(), None);
        rom[0x7FD6] = 0xE3;
        let Err(e) = load("game.sfc", rom) else { panic!("its chip isn't there yet") };
        assert_eq!(e.to_string(), "Super Nintendo special-chip games can't be played yet");
    }

    #[test]
    fn a_gba_game_is_known_and_starts() {
        let mut rom = vec![0u8; 0x200];
        rom[0xA0..0xAC].copy_from_slice(b"POKEMON EMER");
        rom[0xAC..0xB0].copy_from_slice(b"BPEE");
        let id = identify("Pokemon - Emerald Version (USA, Europe).gba", rom.clone()).unwrap();
        assert_eq!((id.kind, id.system.id, id.header_title.as_str()), (SystemKind::Gba, "gba", "POKEMON EMER"));
        assert_eq!(id.crc32, Some(crc32fast::hash(&rom)));
        assert_eq!(GameSystem::by_folder("Game Boy Advance").map(|s| s.id), Some("gba"));
        assert_eq!(SystemKind::from_file_name("game.AGB"), Some(SystemKind::Gba));
        let loaded = load("game.gba", rom).unwrap();
        assert_eq!((loaded.kind, loaded.title.as_str()), (SystemKind::Gba, "POKEMON EMER"));
        // It answers the BIOS's calls itself: no file is needed.
        assert!(loaded.system.missing_firmware().is_none());
    }

    #[test]
    fn a_disk_is_a_disk_system_game() {
        // Two sides, each starting as a disk's header does.
        let mut disk = vec![0u8; 2 * 65_500];
        for side in disk.chunks_mut(65_500) {
            side[..15].copy_from_slice(b"\x01*NINTENDO-HVC*");
        }
        let id = identify("Game (Japan).fds", disk.clone()).unwrap();
        assert_eq!((id.kind, id.system.id), (SystemKind::Nes, "fds"));
        // With the header some files have, it's the same disk.
        let mut headed = b"FDS\x1A\x02".to_vec();
        headed.resize(16, 0);
        headed.extend_from_slice(&disk);
        assert_eq!(identify("Game (Japan).fds", headed).unwrap().crc32, id.crc32);
        let l = load("Game (Japan).fds", disk).unwrap();
        assert_eq!(l.system.discs(), ["Side A", "Side B"]);
        assert!(l.system.missing_firmware().is_some());
        assert_eq!(GameSystem::by_folder("fds").map(|s| s.name), Some("Famicom Disk System"));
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
        assert_eq!(id.crc32, Some(crc32fast::hash(&nes_rom()[16..])), "No-Intro hashes the game without the header");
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
        assert_eq!(plain.crc32, Some(crc32fast::hash(&rom)));
        assert_eq!(plain.sha1, Some(sha1(&rom)));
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

    #[test]
    fn a_disc_game_loads_without_being_read_whole() {
        let sheet = "FILE \"Game.bin\" BINARY\n  TRACK 01 MODE2/2352\n    INDEX 01 00:00:00\n";
        let mut beside = |name: &str| -> std::io::Result<Box<dyn ReadSeek>> {
            // Its sheet's file, and a .sbi file if there is one.
            if name == "Game (USA).sbi" {
                return Err(std::io::ErrorKind::NotFound.into());
            }
            assert_eq!(name, "Game.bin");
            Ok(Box::new(Cursor::new(vec![0u8; 2352 * 20])))
        };
        let l = load_disc("Game (USA).cue", Box::new(Cursor::new(sheet.as_bytes().to_vec())), &mut beside).unwrap();
        assert_eq!(l.kind, SystemKind::PlayStation);
        assert_eq!(l.title, "Game");
        assert_eq!(l.system.info().id, "psx");
    }

    #[test]
    fn a_32x_game_is_known_by_what_it_holds() {
        let mut rom = vec![0; 0x1000];
        rom[0x100..0x110].copy_from_slice(b"SEGA MEGA DRIVE ");
        rom[0x150..0x155].copy_from_slice(b"RINGS");
        assert_eq!(identify("Game.md", rom.clone()).unwrap().system.id, "megadrive");
        rom[0x3C0..0x3D0].copy_from_slice(b"MARS CHECK MODE ");
        for name in ["Game.32x", "Game.md", "Game.bin"] {
            let id = identify(name, rom.clone()).unwrap();
            assert_eq!((id.kind, id.system.id, id.header_title.as_str(), id.crc32), (SystemKind::Sega32x, "sega32x", "RINGS", Some(crc32(&rom))), "{name}");
            assert_eq!(load(name, rom.clone()).unwrap().system.info().id, "sega32x");
        }
        assert_eq!(identify("Game.zip", make_zip(&[("Game.bin", &rom)])).unwrap().system.id, "sega32x");
    }

    #[test]
    fn a_genesis_cartridge_takes_the_disc_of_its_name_beside_it() {
        let mut rom = vec![0; 0x1000];
        rom[0x100..0x110].copy_from_slice(b"SEGA GENESIS    ");
        let takes = |name: &str, sheet: &str, data: Vec<u8>| {
            let mut beside = |n: &str| -> std::io::Result<Box<dyn ReadSeek>> {
                match n {
                    "Game.cue" => Ok(Box::new(Cursor::new(sheet.as_bytes().to_vec()))),
                    "Game.iso" => Ok(Box::new(Cursor::new(data.clone()))),
                    _ => Err(std::io::ErrorKind::NotFound.into()),
                }
            };
            let l = load_beside(name, rom.clone(), &mut beside).unwrap();
            assert_eq!((l.kind, l.system.info().id), (SystemKind::Megadrive, "megadrive"));
            l.system.bios_files().iter().any(|b| b.file_name == "bios_CD_U.bin")
        };
        let music = "FILE \"Game.iso\" BINARY\n  TRACK 01 AUDIO\n    INDEX 01 00:00:00\n";
        let data = "FILE \"Game.iso\" BINARY\n  TRACK 01 MODE1/2048\n    INDEX 01 00:00:00\n";
        assert!(takes("Game.md", music, vec![0; 2352 * 20]));
        assert!(takes("Game.md", data, vec![0; 2048 * 20]));
        assert!(!takes("Other.md", music, vec![0; 2352 * 20]));
        assert!(!takes("Game.md", data, disc::tests::sega_cd_image(0x7A).concat()), "a game of its own");
        assert!(!takes("Game.md", "not a sheet", Vec::new()), "plays without");
    }

    #[test]
    fn turbografx_games_are_known() {
        let mut copied = vec![0; 512];
        copied.resize(512 + 0x4000, 7);
        for (name, system) in [("Game.pce", "pcengine"), ("Game.sgx", "supergrafx")] {
            let id = identify(name, copied.clone()).unwrap();
            assert_eq!((id.kind, id.system.id, id.crc32), (SystemKind::PcEngine, system, Some(crc32(&copied[512..]))));
            let mut console = load(name, copied.clone()).unwrap().system;
            let ram = |s: &dyn System| s.memory_regions()[0].size;
            assert_eq!(ram(console.as_ref()), if system == "pcengine" { 0x2000 } else { 0x8000 });
            console.apply_setting("console", "turbografx").unwrap();
            assert_eq!(ram(console.as_ref()), 0x2000);
        }
        // A disc starts with music, a warning for CD players, as a Sega
        // CD's soundtrack does.
        let mut beside = |_: &str| -> std::io::Result<Box<dyn ReadSeek>> { Ok(Box::new(Cursor::new(disc::tests::pc_engine_image()))) };
        let sheet = || Box::new(Cursor::new(b"FILE \"Game.bin\" BINARY\n  TRACK 01 AUDIO\n    INDEX 01 00:00:00\n  TRACK 02 MODE1/2352\n    INDEX 01 00:00:10\n".to_vec()));
        let id = identify_file("Game.cue", sheet(), &mut beside).unwrap();
        assert_eq!((id.kind, id.system.id), (SystemKind::PcEngineCd, "pcenginecd"));
        let mut loaded = load_disc("Game.cue", sheet(), &mut beside).unwrap();
        assert_eq!((loaded.kind, loaded.system.info().id, loaded.title.as_str()), (SystemKind::PcEngineCd, "pcenginecd", "Game"));
        assert!(loaded.system.missing_firmware().is_some());
        loaded.system.load_bios("gexpress.pce", &[0xEA; 0x8000]).unwrap();
        assert!(loaded.system.missing_firmware().is_some(), "that card is for other discs");
        loaded.system.load_bios("syscard3.pce", &[0xEA; 0x4_0000]).unwrap();
        assert!(loaded.system.missing_firmware().is_none());
        // And one of those, which takes no other card.
        let mut beside = |_: &str| -> std::io::Result<Box<dyn ReadSeek>> { Ok(Box::new(Cursor::new(disc::tests::games_express_image()))) };
        let sheet = || Box::new(Cursor::new(b"FILE \"Game.bin\" BINARY\n  TRACK 01 MODE1/2352\n    INDEX 01 00:00:00\n".to_vec()));
        assert_eq!(identify_file("Game.cue", sheet(), &mut beside).unwrap().kind, SystemKind::PcEngineCd);
        let mut console = load_disc("Game.cue", sheet(), &mut beside).unwrap().system;
        console.load_bios("syscard3.pce", &[0xEA; 0x4_0000]).unwrap();
        assert_eq!(console.missing_firmware(), Some("the Games Express card (gexpress.pce)"));
        console.load_bios("gexpress.pce", &[0xEA; 0x8000]).unwrap();
        assert!(console.missing_firmware().is_none());
    }

    #[test]
    fn a_sega_cd_disc_shows_and_starts_with_its_regions_bios() {
        let mut beside = |_: &str| -> std::io::Result<Box<dyn ReadSeek>> { Ok(Box::new(Cursor::new(disc::tests::sega_cd_image(0x64).concat()))) };
        let sheet = || Box::new(Cursor::new(b"FILE \"Game.iso\" BINARY\n  TRACK 01 MODE1/2048\n    INDEX 01 00:00:00\n".to_vec()));
        let id = identify_file("Game.cue", sheet(), &mut beside).unwrap();
        assert_eq!((id.kind, id.system.id, id.header_title.as_str(), id.serial.as_str(), id.region), (SystemKind::SegaCd, "segacd", "TEST GAME", "T-93175", "Europe"));
        let mut l = load_disc("Game (Europe).cue", sheet(), &mut beside).unwrap();
        assert_eq!((l.kind, l.title.as_str(), l.system.info().id), (SystemKind::SegaCd, "Game", "segacd"));
        // A European disc, on a 50 Hz console once its BIOS comes.
        assert_eq!(l.system.missing_firmware(), Some("the Mega-CD BIOS for Europe"));
        assert!(l.system.info().frame_rate < 51.0);
        l.system.load_bios("bios_CD_E.bin", &vec![0; 0x2_0000]).unwrap();
        assert_eq!(l.system.missing_firmware(), None);
    }

    #[test]
    fn a_sega_cd_starts_on_its_bios_with_no_disc() {
        for (i, what) in ["the Sega CD BIOS for the USA", "the Mega-CD BIOS for Europe", "the Mega-CD BIOS for Japan"].into_iter().enumerate() {
            let mut l = firmware_alone(SystemKind::SegaCd, i).unwrap();
            assert_eq!((l.kind, l.system.missing_firmware()), (SystemKind::SegaCd, Some(what)));
            l.system.load_bios(SystemKind::SegaCd.bios_files()[i].file_name, &vec![0; 0x2_0000]).unwrap();
            assert_eq!(l.system.missing_firmware(), None);
        }
        assert!(firmware_alone(SystemKind::SegaCd, 3).is_none());
        assert!(firmware_alone(SystemKind::PlayStation, 0).is_none());
    }

    #[test]
    fn a_disc_packed_for_a_psp_goes_by_the_title_inside() {
        let cnf = b"BOOT = cdrom:\\SLUS_005.94;1\r\n";
        let disc = || -> Box<dyn tessera_core::Disc> { Box::new(disc::tests::Image::new("Amer  ica", &[("SYSTEM.CNF", cnf)])) };
        let pack = |mut discs: Vec<Box<dyn tessera_core::Disc>>| -> Box<dyn ReadSeek> {
            let mut out = Cursor::new(Vec::new());
            disc::pbp::pack::write("Fate/Stay: A Game", &mut discs, &mut out).unwrap();
            Box::new(out)
        };
        let mut beside = |_: &str| -> std::io::Result<Box<dyn ReadSeek>> { Err(std::io::ErrorKind::NotFound.into()) };
        let id = identify_file("EBOOT.PBP", pack(vec![disc()]), &mut beside).unwrap();
        assert_eq!((id.file_name.as_str(), id.serial.as_str(), id.region), ("Fate-Stay: A Game [SLUS-00594].pbp", "SLUS-00594", "USA"));
        let l = load_disc("EBOOT.PBP", pack(vec![disc(), disc()]), &mut beside).unwrap();
        assert_eq!((l.file.name.as_str(), l.title.as_str()), ("Fate-Stay: A Game [SLUS-00594].pbp", "Fate-Stay: A Game"));
        assert_eq!(l.system.discs(), ["Disc 1", "Disc 2"]);
        // A name of its own is kept.
        assert_eq!(identify_file("Game (USA).pbp", pack(vec![disc()]), &mut beside).unwrap().file_name, "Game (USA).pbp");

        // A PSP's own program isn't a game here.
        let mut psp = b"\0PBP\0\0\x01\0".to_vec();
        psp.extend([0x28u8, 0, 0, 0].repeat(8));
        assert!(matches!(identify_file("EBOOT.PBP", Box::new(Cursor::new(psp)), &mut beside), Err(LoadError::NotAGameDisc { .. })));
    }

    #[test]
    fn a_games_other_discs_come_with_it() {
        let sheet = |bin: &str| format!("FILE \"{bin}\" BINARY\n  TRACK 01 MODE2/2352\n    INDEX 01 00:00:00\n");
        let files: std::collections::HashMap<String, Vec<u8>> = [
            ("Game (Disc 1).cue".to_string(), sheet("Game (Disc 1).bin").into_bytes()),
            ("Game (Disc 2).cue".into(), sheet("Game (Disc 2).bin").into_bytes()),
            ("Game (Disc 1).bin".into(), vec![0; 2352 * 20]),
            ("Game (Disc 2).bin".into(), vec![0; 2352 * 20]),
            ("Discs/Game (Disc 1).cue".into(), sheet("Game (Disc 1).bin").into_bytes()),
            ("Discs/Game (Disc 1).bin".into(), vec![0; 2352 * 20]),
            ("Discs/Game (Disc 2).cue".into(), sheet("Game (Disc 2).bin").into_bytes()),
            ("Discs/Game (Disc 2).bin".into(), vec![0; 2352 * 20]),
        ]
        .into();
        let mut beside = |name: &str| -> std::io::Result<Box<dyn ReadSeek>> {
            let data = files.get(name).ok_or(std::io::ErrorKind::NotFound)?;
            Ok(Box::new(Cursor::new(data.clone())))
        };
        // Named "(Disc 2)": disc 1 beside it is found, and it starts on 2.
        let open = |name: &str, beside: &mut Beside| load_disc(name, beside(name).unwrap(), beside).unwrap().system;
        let l = open("Game (Disc 2).cue", &mut beside);
        assert_eq!((l.discs(), l.current_disc()), (vec!["Disc 1".to_string(), "Disc 2".into()], 1));
        // A playlist, its discs in a folder beside it.
        let m3u = "# Game\nDiscs/Game (Disc 1).cue\nDiscs/Game (Disc 2).cue\n";
        let l = load_disc("Game.m3u", Box::new(Cursor::new(m3u.as_bytes().to_vec())), &mut beside).unwrap();
        assert_eq!((l.system.discs().len(), l.system.current_disc()), (2, 0));
        // One disc alone is no set.
        let mut lone = |_: &str| -> std::io::Result<Box<dyn ReadSeek>> { Ok(Box::new(Cursor::new(vec![0u8; 2352 * 20]))) };
        assert!(load_disc("Game.cue", Box::new(Cursor::new(sheet("Game.bin").into_bytes())), &mut lone).unwrap().system.discs().is_empty());
    }
}
