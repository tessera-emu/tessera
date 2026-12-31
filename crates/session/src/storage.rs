//! Where files live and how they're written.
//!
//! Files are named after the game's ROM file (`Aladdin (U) [S][!].sav`), the
//! convention other emulators use, so users can move saves between them.

use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use tessera_core::Framebuffer;

/// A firmware file in a folder no path reaches.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FirmwareFile {
    /// Where it is, as people know the place.
    pub shown: String,
    /// What [`FirmwareSource::read`] opens it by.
    pub location: String,
    /// 0 if it isn't known.
    pub size: u64,
}

/// Firmware in folders that are read some other way than by a path: on
/// Android, the folders picked in the system's picker. They're used where
/// they are, after the folders paths reach ([`bios_roots`](crate::bios_roots)).
pub trait FirmwareSource: Send + Sync + std::fmt::Debug {
    /// The files called `name`, whatever its case, best first.
    fn find(&self, name: &str) -> Vec<FirmwareFile>;

    /// A file's contents.
    fn read(&self, file: &FirmwareFile) -> std::io::Result<Vec<u8>>;

    /// Itself, for the one that keeps it up to date.
    fn as_any(&self) -> &dyn std::any::Any;
}

/// Directories the session reads and writes. Frontends choose them:
/// platform data folders on desktop, app storage on Android.
#[derive(Debug, Clone)]
pub struct Paths {
    /// The settings that are this device's own.
    pub config_file: PathBuf,
    /// Those that go with the Tessera folder.
    pub settings: PathBuf,
    /// The Tessera folder in use, if it isn't the device's. It's kept while
    /// it can't be reached, for the folders that are named from it.
    pub portable: Option<PathBuf>,
    pub saves: PathBuf,
    pub states: PathBuf,
    pub screenshots: PathBuf,
    /// Cheat files, one per game, as RetroArch writes them (`.cht`).
    pub cheats: PathBuf,
    /// Recordings of play (`<game>-001.trec`).
    pub recordings: PathBuf,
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
    /// When each game was last played, and favorites.
    pub played: PathBuf,
    /// Who plays on this device ([`Players`](crate::Players)).
    pub players: PathBuf,
    /// Skins to choose from: `name.slint`, or `name/skin.slint` with the
    /// pictures it uses.
    pub skins: PathBuf,
    /// RetroArch slang shader presets (`.slangp`), in folders as they come.
    pub shaders: PathBuf,
    /// Firmware that isn't under a path, if the platform has any.
    pub firmware: Option<std::sync::Arc<dyn FirmwareSource>>,
}

impl Paths {
    /// Config in `config_dir`, everything else under `data_dir`.
    pub fn new(config_dir: &Path, data_dir: &Path) -> Self {
        Self {
            config_file: config_dir.join("config.toml"),
            settings: data_dir.join("settings.toml"),
            portable: None,
            saves: data_dir.join("saves"),
            states: data_dir.join("states"),
            screenshots: data_dir.join("screenshots"),
            cheats: data_dir.join("cheats"),
            recordings: data_dir.join("recordings"),
            bios: data_dir.join("bios"),
            library_cache: data_dir.join("library.tsv"),
            library_ids: data_dir.join("library-ids.tsv"),
            skins: data_dir.join("skins"),
            shaders: data_dir.join("shaders"),
            dats: data_dir.join("dats"),
            played: data_dir.join("played.tsv"),
            players: data_dir.join("players.toml"),
            firmware: None,
        }
    }
}

impl Paths {
    /// Keep saves, states, screenshots, cheats and recordings in `dir` (in
    /// folders of those names there) instead of the data folder.
    pub fn use_game_data_folder(&mut self, dir: &Path) {
        self.saves = dir.join("saves");
        self.states = dir.join("states");
        self.screenshots = dir.join("screenshots");
        self.cheats = dir.join("cheats");
        self.recordings = dir.join("recordings");
    }

    /// Keep all that isn't about the device in `dir`: the game data, play
    /// history, settings, players, shaders, skins and DATs.
    pub fn use_portable_folder(&mut self, dir: &Path) {
        self.use_game_data_folder(dir);
        self.played = dir.join("played.tsv");
        self.settings = dir.join("settings.toml");
        self.players = dir.join("players.toml");
        self.shaders = dir.join("shaders");
        self.skins = dir.join("skins");
        self.dats = dir.join("dats");
        self.portable = Some(dir.to_path_buf());
    }

    /// The Tessera folder: what its settings name folders from.
    pub fn folder(&self) -> PathBuf {
        self.portable.clone().or_else(|| self.settings.parent().map(Path::to_path_buf)).unwrap_or_default()
    }

    /// The paths of whoever joins a linked game without a profile, in
    /// `players/guest`: they have a game to carry on with too.
    pub fn for_guest(&self) -> Self {
        self.for_guest_at(0)
    }

    /// The paths of the guest `n` places after the first of them, when
    /// more than one plays: `players/guest 2` and on.
    pub fn for_guest_at(&self, n: usize) -> Self {
        let own = if n == 0 { "players/guest".to_string() } else { format!("players/guest {}", n + 1) };
        let own = Path::new(&own);
        let mut paths = self.clone();
        paths.use_game_data_folder(&self.game_data_folder().join(own));
        paths.played = self.played.with_file_name(own).join("played.tsv");
        paths
    }

    /// The paths a player's games use: their own saves, states, screenshots,
    /// cheats, played times and config, in `players/<id>` folders beside the
    /// shared ones. The first player's are these themselves.
    pub fn for_player(&self, id: u32) -> Self {
        let mut paths = self.clone();
        if id != crate::players::FIRST {
            let [game_data, config, data] = self.player_folders(id);
            paths.use_game_data_folder(&game_data);
            paths.config_file = config.join("config.toml");
            paths.played = data.join("played.tsv");
            paths.settings = self.settings.with_file_name("players").join(id.to_string()).join("settings.toml");
        }
        paths
    }

    /// The folders that hold only player `id`'s files: game data, config and
    /// data. They can be one and the same.
    pub fn player_folders(&self, id: u32) -> [PathBuf; 3] {
        let own = Path::new("players").join(id.to_string());
        [self.game_data_folder().join(&own), self.config_file.with_file_name(&own), self.played.with_file_name(&own)]
    }

    /// The folder holding saves, states, screenshots, cheats and recordings.
    pub fn game_data_folder(&self) -> PathBuf {
        self.saves.parent().map_or_else(|| self.saves.clone(), Path::to_path_buf)
    }
}

/// What moving the game data did.
#[derive(Debug, Default, PartialEq)]
pub struct Moved {
    /// Files now in the new folder.
    pub moved: usize,
    /// Files left where they were, because the new folder already had a
    /// file of that name.
    pub kept: usize,
}

/// Move saves, states, screenshots, cheats and recordings from each first paths' folders
/// to the second's (a pair for each player).
/// Everything is copied first; only when every copy has worked are the
/// originals removed, so a failure part way leaves them all where they
/// were (and the copies made so far are removed again). A file already in
/// the new folder wins: the old one stays where it was.
pub fn move_game_data(moves: &[(Paths, Paths)]) -> std::io::Result<Moved> {
    let pairs: Vec<_> = moves.iter().flat_map(|(from, to)| [
        (&from.saves, &to.saves),
        (&from.states, &to.states),
        (&from.screenshots, &to.screenshots),
        (&from.cheats, &to.cheats),
        (&from.recordings, &to.recordings),
    ]).collect();
    move_dirs(&pairs)
}

/// Move the files in each first folder to the second, as
/// [`move_game_data`] does.
pub fn move_dirs(pairs: &[(&PathBuf, &PathBuf)]) -> std::io::Result<Moved> {
    let mut copied: Vec<(PathBuf, PathBuf)> = Vec::new();
    let mut kept = 0;
    let mut result = Ok(());
    'pairs: for &(src_dir, dst_dir) in pairs {
        if src_dir == dst_dir {
            continue;
        }
        for src in files_under(src_dir) {
            let Ok(rel) = src.strip_prefix(src_dir) else { continue };
            let dst = dst_dir.join(rel);
            if dst.exists() {
                kept += 1;
                continue;
            }
            let copy = dst.parent().map_or(Ok(()), std::fs::create_dir_all).and_then(|()| std::fs::copy(&src, &dst));
            match copy {
                Ok(n) if std::fs::metadata(&src).is_ok_and(|m| m.len() == n) => copied.push((src, dst)),
                Ok(_) => {
                    let _ = std::fs::remove_file(&dst);
                    result = Err(std::io::Error::other(format!("{} copied short", src.display())));
                    break 'pairs;
                }
                Err(e) => {
                    let _ = std::fs::remove_file(&dst);
                    result = Err(std::io::Error::new(e.kind(), format!("{}: {e}", src.display())));
                    break 'pairs;
                }
            }
        }
    }
    if let Err(e) = result {
        for (_, dst) in &copied {
            let _ = std::fs::remove_file(dst);
        }
        return Err(e);
    }
    for (src, _) in &copied {
        if let Err(e) = std::fs::remove_file(src) {
            log::warn!("moved {}, but couldn't remove the original: {e}", src.display());
        }
    }
    // Folders the move emptied go too (best effort; the top ones stay).
    for (src_dir, _) in pairs {
        for dir in dirs_under(src_dir).into_iter().rev() {
            let _ = std::fs::remove_dir(dir);
        }
    }
    Ok(Moved { moved: copied.len(), kept })
}

/// Every file under `dir`, at any depth, sorted.
fn files_under(dir: &Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    let mut stack = vec![dir.to_path_buf()];
    while let Some(d) = stack.pop() {
        for entry in std::fs::read_dir(&d).into_iter().flatten().flatten() {
            let path = entry.path();
            if path.is_dir() {
                stack.push(path);
            } else {
                out.push(path);
            }
        }
    }
    out.sort();
    out
}

/// Every folder under `dir` (not `dir` itself), parents before children.
fn dirs_under(dir: &Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    let mut stack = vec![dir.to_path_buf()];
    while let Some(d) = stack.pop() {
        for entry in std::fs::read_dir(&d).into_iter().flatten().flatten() {
            let path = entry.path();
            if path.is_dir() {
                out.push(path.clone());
                stack.push(path);
            }
        }
    }
    out.sort();
    out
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
    /// The game's system and its ROM file's name without extension, made
    /// safe for every filesystem: `gba/Tetris (World)`. A folder for each
    /// system keeps games of one name apart. Only the name where the
    /// system isn't known.
    pub key: String,
}

impl GameFiles {
    /// `system` is its ES-DE folder name (`GameSystem::id`), or "".
    pub fn new(system: &str, rom_file_name: &str) -> Self {
        // Done by hand rather than with `Path`: on Windows `Path` would read
        // "a:b.gb" as drive `a:`. Archive entry names may contain anything.
        let name = rom_file_name.rsplit(['/', '\\']).next().unwrap_or(rom_file_name);
        let stem = match name.rfind('.') {
            Some(i) if i > 0 => &name[..i],
            _ => name,
        };
        let stem: String =
            stem.chars().map(|c| if matches!(c, ':' | '*' | '?' | '"' | '<' | '>' | '|') || c.is_control() { '_' } else { c }).collect();
        let name = if stem.trim().is_empty() { "game" } else { &stem };
        Self { key: if system.is_empty() { name.into() } else { format!("{system}/{name}") } }
    }

    /// The name without its system.
    pub fn name(&self) -> &str {
        key_name(&self.key)
    }

    pub fn battery(&self, paths: &Paths) -> PathBuf {
        paths.saves.join(format!("{}.sav", self.key))
    }

    pub fn cheats(&self, paths: &Paths) -> PathBuf {
        paths.cheats.join(format!("{}.cht", self.key))
    }

    pub fn state(&self, paths: &Paths, slot: Slot) -> PathBuf {
        paths.states.join(format!("{}.{}.state", self.key, slot.suffix()))
    }

    pub fn thumbnail(&self, paths: &Paths, slot: Slot) -> PathBuf {
        paths.states.join(format!("{}.{}.png", self.key, slot.suffix()))
    }

    /// The numbered slot saved to last, and when: the newest of the slots'
    /// files. `None` if none is used.
    pub fn last_slot(&self, paths: &Paths) -> Option<(u8, SystemTime)> {
        (1..=crate::session::SLOT_COUNT)
            .filter_map(|n| {
                let saved = std::fs::metadata(self.state(paths, Slot::Numbered(n))).and_then(|m| m.modified()).ok()?;
                Some((n, saved))
            })
            .max_by_key(|&(_, saved)| saved)
    }

    /// Next unused recording path, past every one so far: `<key>-001.trec`.
    pub fn next_recording(&self, paths: &Paths) -> PathBuf {
        let last = self.recordings(paths).last().map_or(0, |(n, _)| *n);
        paths.recordings.join(format!("{}-{:03}.trec", self.key, last + 1))
    }

    /// The game's recordings, with their numbers, oldest first.
    pub fn recordings(&self, paths: &Paths) -> Vec<(u32, PathBuf)> {
        let number = |p: &Path| {
            let name = p.file_name()?.to_str()?.strip_suffix(".trec")?;
            name.strip_prefix(self.name())?.strip_prefix('-')?.parse().ok()
        };
        let folder = self.key.rsplit_once('/').map_or_else(|| paths.recordings.clone(), |(system, _)| paths.recordings.join(system));
        let mut found: Vec<_> = std::fs::read_dir(folder)
            .into_iter()
            .flatten()
            .flatten()
            .filter_map(|e| number(&e.path()).map(|n| (n, e.path())))
            .collect();
        found.sort();
        found
    }

    /// Next unused screenshot path: `<key>-001.png`, `<key>-002.png`...
    pub fn next_screenshot(&self, paths: &Paths) -> PathBuf {
        (1..)
            .map(|n| paths.screenshots.join(format!("{}-{n:03}.png", self.key)))
            .find(|p| !p.exists())
            .unwrap()
    }
}

/// A game's name out of its [`GameFiles::key`].
pub fn key_name(key: &str) -> &str {
    key.rsplit_once('/').map_or(key, |(_, name)| name)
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

/// Copy a game's own save (with `save`) and states from one player to
/// another: each of `states` is the slot it's in and the empty one it goes
/// to. The save they had is kept: see [`replace_save`].
pub fn copy_game(files: &GameFiles, from: &Paths, to: &Paths, save: bool, states: &[(u8, u8)]) -> std::io::Result<()> {
    for &(slot, empty) in states {
        let [slot, empty] = [slot, empty].map(Slot::Numbered);
        let target = files.state(to, empty);
        if target.exists() {
            return Err(std::io::Error::new(std::io::ErrorKind::AlreadyExists, "the slot isn't empty"));
        }
        write_atomic(&target, &std::fs::read(files.state(from, slot))?)?;
        // A state without its picture is still a state.
        if let Ok(picture) = std::fs::read(files.thumbnail(from, slot)) {
            write_atomic(&files.thumbnail(to, empty), &picture)?;
        }
    }
    if save {
        replace_save(files, to, &std::fs::read(files.battery(from))?)?;
    }
    Ok(())
}

/// Put `data` in place of a game's save, for the game to start from. The
/// save that was there becomes `.sav.bak`, and so does where the game was
/// left off, which would otherwise be resumed instead of the save.
pub fn replace_save(files: &GameFiles, paths: &Paths, data: &[u8]) -> std::io::Result<()> {
    let bak = |p: &Path| {
        let mut bak = p.as_os_str().to_owned();
        bak.push(".bak");
        PathBuf::from(bak)
    };
    let (save, left_off) = (files.battery(paths), files.state(paths, Slot::Auto));
    if save.exists() {
        std::fs::copy(&save, bak(&save))?;
    }
    if left_off.exists() {
        std::fs::rename(&left_off, bak(&left_off))?;
    }
    write_atomic(&save, data)
}

/// Move a state that couldn't be loaded out of the way, so the one written
/// in its place doesn't destroy it: it becomes `.state.unreadable`, over any
/// older one. It may be from another version of Tessera, which can read it.
pub fn set_aside(path: &Path) -> std::io::Result<PathBuf> {
    let mut aside = path.as_os_str().to_owned();
    aside.push(".unreadable");
    let aside = PathBuf::from(aside);
    std::fs::rename(path, &aside)?;
    Ok(aside)
}

pub fn encode_png(fb: &Framebuffer) -> Result<Vec<u8>, png::EncodingError> {
    let mut out = Vec::new();
    let mut enc = png::Encoder::new(&mut out, fb.width, fb.height);
    enc.set_color(png::ColorType::Rgba);
    enc.set_depth(png::BitDepth::Eight);
    enc.write_header()?.write_image_data(&fb.pixels)?;
    Ok(out)
}

/// A picture saved by [`encode_png`], or any PNG in color.
pub fn decode_png(png: &[u8]) -> Option<Framebuffer> {
    let mut dec = png::Decoder::new(std::io::Cursor::new(png));
    dec.set_transformations(png::Transformations::normalize_to_color8() | png::Transformations::ALPHA);
    let mut reader = dec.read_info().ok()?;
    let mut pixels = vec![0; reader.output_buffer_size()?];
    let info = reader.next_frame(&mut pixels).ok()?;
    pixels.truncate(info.buffer_size());
    (info.color_type == png::ColorType::Rgba).then_some(Framebuffer { width: info.width, height: info.height, pixels })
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

/// The system a state or recording says it's of (`SystemInfo::id`), from
/// its first bytes: both start alike.
pub fn file_system(file: &[u8]) -> Option<&str> {
    let id = file.strip_prefix(STATE_MAGIC).or_else(|| file.strip_prefix(&crate::recording::MAGIC))?.get(2..)?;
    std::str::from_utf8(id.get(1..1 + *id.first()? as usize)?).ok()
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
    fn a_picture_reads_back_as_saved() {
        let mut fb = Framebuffer::new(3, 2);
        fb.set_pixel(1, 1, [10, 20, 30, 255]);
        let back = decode_png(&encode_png(&fb).unwrap()).unwrap();
        assert_eq!((back.width, back.height, back.pixels), (3, 2, fb.pixels));
        assert!(decode_png(b"not a picture").is_none());
    }

    #[test]
    fn the_last_slot_is_the_newest_file() {
        let dir = tempfile::tempdir().unwrap();
        let paths = Paths::new(dir.path(), &dir.path().join("data"));
        std::fs::create_dir_all(paths.states.join("gb")).unwrap();
        let files = GameFiles::new("gb", "Tetris.gb");
        assert!(files.last_slot(&paths).is_none());
        let at = |n: u8, secs: u64| {
            let f = std::fs::File::create(files.state(&paths, Slot::Numbered(n))).unwrap();
            f.set_modified(UNIX_EPOCH + std::time::Duration::from_secs(secs)).unwrap();
        };
        at(1, 1_000);
        at(7, 3_000);
        at(2, 2_000);
        std::fs::write(files.state(&paths, Slot::Auto), "").unwrap();
        assert_eq!(files.last_slot(&paths), Some((7, UNIX_EPOCH + std::time::Duration::from_secs(3_000))));
    }

    #[test]
    fn a_game_is_copied_to_another_player() {
        let dir = tempfile::tempdir().unwrap();
        let sam = Paths::new(dir.path(), dir.path());
        let robin = sam.for_player(1);
        let files = GameFiles::new("gb", "Red.gb");
        let read = |p: PathBuf| std::fs::read_to_string(p).ok();
        write_atomic(&files.battery(&sam), b"sam's").unwrap();
        write_atomic(&files.state(&sam, Slot::Numbered(2)), b"state").unwrap();
        write_atomic(&files.thumbnail(&sam, Slot::Numbered(2)), b"png").unwrap();
        write_atomic(&files.battery(&robin), b"robin's").unwrap();
        write_atomic(&files.state(&robin, Slot::Auto), b"left off").unwrap();

        copy_game(&files, &sam, &robin, true, &[(2, 1)]).unwrap();
        assert_eq!(read(files.battery(&robin)).unwrap(), "sam's");
        assert_eq!(read(robin.saves.join("gb/Red.sav.bak")).unwrap(), "robin's");
        assert!(!files.state(&robin, Slot::Auto).exists(), "it would hide the save");
        assert_eq!(read(robin.states.join("gb/Red.auto.state.bak")).unwrap(), "left off");
        assert_eq!(read(files.state(&robin, Slot::Numbered(1))).unwrap(), "state");
        assert_eq!(read(files.thumbnail(&robin, Slot::Numbered(1))).unwrap(), "png");
        assert_eq!(read(files.battery(&sam)).unwrap(), "sam's", "kept");
        // Never over a state of theirs.
        assert!(copy_game(&files, &sam, &robin, true, &[(2, 1)]).is_err());
    }

    #[test]
    fn game_data_moves_and_keeps_what_is_there() {
        let dir = tempfile::tempdir().unwrap();
        let old = Paths::new(dir.path(), &dir.path().join("old"));
        let mut new = old.clone();
        new.use_game_data_folder(&dir.path().join("new"));
        assert_eq!(new.game_data_folder(), dir.path().join("new"));
        let put = |p: &Path, text: &str| {
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(p, text).unwrap();
        };
        put(&old.saves.join("Tetris.sav"), "old save");
        put(&old.states.join("Tetris.slot1.state"), "state");
        put(&old.screenshots.join("gb/Tetris-1.png"), "png");
        put(&old.saves.join("Zelda.sav"), "old zelda");
        put(&new.saves.join("Zelda.sav"), "new zelda");

        let moved = move_game_data(&[(old.clone(), new.clone())]).unwrap();
        assert_eq!(moved, Moved { moved: 3, kept: 1 });
        assert_eq!(std::fs::read_to_string(new.saves.join("Tetris.sav")).unwrap(), "old save");
        assert_eq!(std::fs::read_to_string(new.screenshots.join("gb/Tetris-1.png")).unwrap(), "png");
        assert_eq!(std::fs::read_to_string(new.saves.join("Zelda.sav")).unwrap(), "new zelda");
        assert!(!old.saves.join("Tetris.sav").exists());
        assert!(!old.screenshots.join("gb").exists(), "emptied folders go");
        assert_eq!(std::fs::read_to_string(old.saves.join("Zelda.sav")).unwrap(), "old zelda", "kept");
    }

    #[test]
    fn file_names_are_sanitized() {
        let g = GameFiles::new("gb", "Aladdin (U) [S][!].sgb");
        assert_eq!((g.key.as_str(), g.name()), ("gb/Aladdin (U) [S][!]", "Aladdin (U) [S][!]"));
        assert_eq!(GameFiles::new("", "a:b?.gb").key, "a_b_");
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
        let g = GameFiles::new("gb", "Game.gb");
        let first = g.next_screenshot(&paths);
        write_atomic(&first, b"x").unwrap();
        assert!(first.ends_with("Game-001.png"));
        assert!(g.next_screenshot(&paths).ends_with("Game-002.png"));
    }

    #[test]
    fn pictures_name_their_game() {
        let paths = Paths::new(Path::new("c"), Path::new("d"));
        let files = GameFiles::new("gb", "Tetris (World) (Rev 1).gb");
        for path in [files.thumbnail(&paths, Slot::Auto), files.thumbnail(&paths, Slot::Numbered(3)), files.next_screenshot(&paths)] {
            let name = path.file_name().unwrap().to_str().unwrap();
            assert_eq!(picture_stem(name), Some("Tetris (World) (Rev 1)"), "{name}");
        }
        assert_eq!(picture_stem("Tetris (World) (Rev 1).png"), None);
        assert_eq!(picture_stem("Tetris.auto.state"), None);
        assert_eq!(picture_stem("Mega-Man.png"), None);
    }
}
