//! Where files live and how they're written.
//!
//! Files are named after the game's ROM file (`Aladdin (U) [S][!].sav`), the
//! convention other emulators use, so users can move saves between them.

use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use tessera_core::Framebuffer;

/// Directories the session reads and writes. Frontends choose them:
/// platform data folders on desktop, app storage on Android.
#[derive(Debug, Clone)]
pub struct Paths {
    pub config_file: PathBuf,
    pub saves: PathBuf,
    pub states: PathBuf,
    pub screenshots: PathBuf,
    /// Firmware, one folder per system: `bios/gb/dmg_boot.bin`.
    pub bios: PathBuf,
    /// The last library listing, shown at start while the folders are
    /// listed again.
    pub library_cache: PathBuf,
    /// What reading each game found (hashes, header, DAT match), so it is
    /// read once.
    pub library_ids: PathBuf,
    /// No-Intro (Logiqx XML) DAT files, for proper titles. DATs in the game
    /// folders are used too.
    pub dats: PathBuf,
    /// When each game was last played, and favourites.
    pub played: PathBuf,
    /// Skins to choose from: `name.slint`, or `name/skin.slint` with the
    /// pictures it uses.
    pub skins: PathBuf,
}

impl Paths {
    /// Config in `config_dir`, everything else under `data_dir`.
    pub fn new(config_dir: &Path, data_dir: &Path) -> Self {
        Self {
            config_file: config_dir.join("config.toml"),
            saves: data_dir.join("saves"),
            states: data_dir.join("states"),
            screenshots: data_dir.join("screenshots"),
            bios: data_dir.join("bios"),
            library_cache: data_dir.join("library.tsv"),
            library_ids: data_dir.join("library-ids.tsv"),
            skins: data_dir.join("skins"),
            dats: data_dir.join("dats"),
            played: data_dir.join("played.tsv"),
        }
    }
}

/// A save-state slot: numbered, or the automatic resume slot.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Slot {
    Numbered(u8),
    Auto,
}

impl Slot {
    fn suffix(self) -> String {
        match self {
            Slot::Numbered(n) => format!("slot{n}"),
            Slot::Auto => "auto".into(),
        }
    }
}

/// File names for one game.
#[derive(Debug, Clone)]
pub struct GameFiles {
    /// ROM file name without extension, made safe for every filesystem.
    pub stem: String,
}

impl GameFiles {
    pub fn new(rom_file_name: &str) -> Self {
        // Done by hand rather than with `Path`: on Windows `Path` would read
        // "a:b.gb" as drive `a:`. Archive entry names may contain anything.
        let name = rom_file_name.rsplit(['/', '\\']).next().unwrap_or(rom_file_name);
        let stem = match name.rfind('.') {
            Some(i) if i > 0 => &name[..i],
            _ => name,
        };
        let stem: String =
            stem.chars().map(|c| if matches!(c, ':' | '*' | '?' | '"' | '<' | '>' | '|') || c.is_control() { '_' } else { c }).collect();
        Self { stem: if stem.trim().is_empty() { "game".into() } else { stem } }
    }

    pub fn battery(&self, paths: &Paths) -> PathBuf {
        paths.saves.join(format!("{}.sav", self.stem))
    }

    pub fn state(&self, paths: &Paths, slot: Slot) -> PathBuf {
        paths.states.join(format!("{}.{}.state", self.stem, slot.suffix()))
    }

    pub fn thumbnail(&self, paths: &Paths, slot: Slot) -> PathBuf {
        paths.states.join(format!("{}.{}.png", self.stem, slot.suffix()))
    }

    /// Next unused screenshot path: `<stem>-001.png`, `<stem>-002.png`...
    pub fn next_screenshot(&self, paths: &Paths) -> PathBuf {
        (1..)
            .map(|n| paths.screenshots.join(format!("{}-{n:03}.png", self.stem)))
            .find(|p| !p.exists())
            .unwrap()
    }
}

/// The stem of the game a picture is of, from the picture's file name: a
/// save state's thumbnail (`<stem>.auto.png`, `<stem>.slot1.png`) or a
/// screenshot (`<stem>-001.png`). `None` for other files.
pub fn picture_stem(file_name: &str) -> Option<&str> {
    let rest = file_name.strip_suffix(".png")?;
    if let Some((stem, slot)) = rest.rsplit_once('.')
        && (slot == "auto" || slot.strip_prefix("slot").is_some_and(|n| n.parse::<u8>().is_ok()))
    {
        return Some(stem);
    }
    let (stem, n) = rest.rsplit_once('-')?;
    (n.len() == 3 && n.bytes().all(|b| b.is_ascii_digit())).then_some(stem)
}

/// Write via a temporary file and rename, so a crash mid-write never leaves
/// a truncated save behind.
pub fn write_atomic(path: &Path, data: &[u8]) -> std::io::Result<()> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let mut tmp = path.as_os_str().to_owned();
    tmp.push(".tmp");
    let tmp = PathBuf::from(tmp);
    std::fs::write(&tmp, data)?;
    std::fs::rename(&tmp, path)
}

pub fn encode_png(fb: &Framebuffer) -> Result<Vec<u8>, png::EncodingError> {
    let mut out = Vec::new();
    let mut enc = png::Encoder::new(&mut out, fb.width, fb.height);
    enc.set_color(png::ColorType::Rgba);
    enc.set_depth(png::BitDepth::Eight);
    enc.write_header()?.write_image_data(&fb.pixels)?;
    Ok(out)
}

// ----- save-state file format -----------------------------------------------
//
// "TSST" | version u16 | system id (u8 len + bytes) | unix time u64 | state

const STATE_MAGIC: &[u8; 4] = b"TSST";
const STATE_FILE_VERSION: u16 = 1;

pub fn wrap_state(system_id: &str, state: &[u8]) -> Vec<u8> {
    let now = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs());
    let mut out = Vec::with_capacity(state.len() + 32);
    out.extend_from_slice(STATE_MAGIC);
    out.extend_from_slice(&STATE_FILE_VERSION.to_le_bytes());
    out.push(system_id.len() as u8);
    out.extend_from_slice(system_id.as_bytes());
    out.extend_from_slice(&now.to_le_bytes());
    out.extend_from_slice(state);
    out
}

/// Validate a state file's header and return the raw state.
pub fn unwrap_state<'a>(system_id: &str, file: &'a [u8]) -> Result<&'a [u8], String> {
    let bad = || "not a Tessera save state".to_string();
    if file.len() < 7 || &file[..4] != STATE_MAGIC {
        return Err(bad());
    }
    let version = u16::from_le_bytes([file[4], file[5]]);
    if version != STATE_FILE_VERSION {
        return Err(format!("save state file version {version} is not supported"));
    }
    let id_len = file[6] as usize;
    let id = file.get(7..7 + id_len).ok_or_else(bad)?;
    if id != system_id.as_bytes() {
        return Err(format!("save state is for {:?}, not {system_id:?}", String::from_utf8_lossy(id)));
    }
    file.get(7 + id_len + 8..).ok_or_else(bad)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn file_names_are_sanitised() {
        let g = GameFiles::new("Aladdin (U) [S][!].sgb");
        assert_eq!(g.stem, "Aladdin (U) [S][!]");
        assert_eq!(GameFiles::new("a:b?.gb").stem, "a_b_");
    }

    #[test]
    fn state_wrapper_checks_system() {
        let w = wrap_state("gb", b"payload");
        assert_eq!(unwrap_state("gb", &w).unwrap(), b"payload");
        assert!(unwrap_state("nes", &w).is_err());
        assert!(unwrap_state("gb", b"junk").is_err());
    }

    #[test]
    fn screenshots_get_sequential_names() {
        let dir = tempfile::tempdir().unwrap();
        let paths = Paths::new(dir.path(), dir.path());
        let g = GameFiles::new("Game.gb");
        let first = g.next_screenshot(&paths);
        write_atomic(&first, b"x").unwrap();
        assert!(first.ends_with("Game-001.png"));
        assert!(g.next_screenshot(&paths).ends_with("Game-002.png"));
    }

    #[test]
    fn pictures_name_their_game() {
        let paths = Paths::new(Path::new("c"), Path::new("d"));
        let files = GameFiles::new("Tetris (World) (Rev 1).gb");
        for path in [files.thumbnail(&paths, Slot::Auto), files.thumbnail(&paths, Slot::Numbered(3)), files.next_screenshot(&paths)] {
            let name = path.file_name().unwrap().to_str().unwrap();
            assert_eq!(picture_stem(name), Some("Tetris (World) (Rev 1)"), "{name}");
        }
        assert_eq!(picture_stem("Tetris (World) (Rev 1).png"), None);
        assert_eq!(picture_stem("Tetris.auto.state"), None);
        assert_eq!(picture_stem("Mega-Man.png"), None);
    }
}
