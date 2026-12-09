//! The game library: every recognised game file in the game folders.
//!
//! Where the folders are and how files are read is the platform's business
//! ([`GameFolders`]): plain folders on desktop ([`DirFolders`]), folders the
//! user picked through the Storage Access Framework on Android. Listing runs
//! on a background thread ([`Scan`]): a big collection through Android's
//! document API takes seconds. Thumbnails, metadata and a database come with
//! the rest of the library milestone.

use std::collections::HashSet;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::mpsc;
use std::sync::{Arc, Mutex};
use std::time::{Instant, SystemTime};

/// How many folder levels below a game folder are searched: enough for
/// `roms/gb/Tetris.gb` and `roms/Nintendo/Game Boy/Tetris.gb`.
pub const DEPTH: usize = 2;

/// A file somewhere in the game folders.
#[derive(Clone, Debug, PartialEq)]
pub struct FoundFile {
    /// The file's name, e.g. `Tetris (World).gb`.
    pub name: String,
    /// The name of the folder it's in, or empty when it's directly in a
    /// game folder.
    pub folder: String,
    /// Where it is, in the platform's terms (a path, a document URI). Only
    /// ever handed back to [`GameFolders::read`].
    pub location: String,
}

/// The folders games are listed from, and how their files are read. Shared
/// with the thread that lists them.
pub trait GameFolders: Send + Sync {
    /// Every file in every folder, up to [`DEPTH`] levels down.
    fn list(&self) -> Vec<FoundFile>;

    /// A file's contents.
    fn read(&self, location: &str) -> io::Result<Vec<u8>>;

    /// Whether the folders may have changed since the last [`list`]
    /// (files added, removed or renamed; a folder added). Polled about once
    /// a second while the library is on screen, so it must be cheap.
    ///
    /// [`list`]: GameFolders::list
    fn changed(&self) -> bool;

    /// How many folders there are.
    fn folder_count(&self) -> usize;

    /// Whether [`add_folder`](GameFolders::add_folder) can ask the user
    /// for a folder.
    fn can_add(&self) -> bool {
        false
    }

    /// Ask the user for another folder (Android: the system's folder
    /// picker). The answer comes later, through
    /// [`changed`](GameFolders::changed).
    fn add_folder(&self) {}
}

/// Folders a listing visited, with their modification times then.
type Seen = Vec<(PathBuf, Option<SystemTime>)>;

/// Folders on the file system, watched by polling their modification
/// times: adding, removing or renaming a file changes its folder's.
pub struct DirFolders {
    roots: Vec<PathBuf>,
    /// Every folder the last listing visited (roots included, even missing
    /// ones), with its modification time then. `None` before the first.
    seen: Mutex<Option<Seen>>,
}

impl DirFolders {
    pub fn new(roots: Vec<PathBuf>) -> Self {
        let mut unique = Vec::new();
        for r in roots {
            if !unique.contains(&r) {
                unique.push(r);
            }
        }
        Self {
            roots: unique,
            seen: Mutex::new(None),
        }
    }
}

fn modified(dir: &Path) -> Option<SystemTime> {
    std::fs::metadata(dir).and_then(|m| m.modified()).ok()
}

impl GameFolders for DirFolders {
    fn list(&self) -> Vec<FoundFile> {
        let mut files = Vec::new();
        let mut seen = Vec::new();
        for root in &self.roots {
            walk(root, "", DEPTH, &mut files, &mut seen);
        }
        *self.seen.lock().unwrap() = Some(seen);
        files
    }

    fn read(&self, location: &str) -> io::Result<Vec<u8>> {
        std::fs::read(location)
    }

    fn changed(&self) -> bool {
        match &*self.seen.lock().unwrap() {
            None => true,
            Some(seen) => seen.iter().any(|(dir, t)| modified(dir) != *t),
        }
    }

    fn folder_count(&self) -> usize {
        self.roots.len()
    }
}

/// List `dir` (called `folder`; empty for a game folder itself) into
/// `files`, and folders below it down to `depth` more levels. Hidden
/// entries (`.git`, `.thumbnails`) are skipped.
fn walk(dir: &Path, folder: &str, depth: usize, files: &mut Vec<FoundFile>, seen: &mut Seen) {
    seen.push((dir.to_path_buf(), modified(dir)));
    let read = match std::fs::read_dir(dir) {
        Ok(r) => r,
        Err(e) => {
            if dir.exists() {
                log::warn!("cannot read {}: {e}", dir.display());
            }
            return;
        }
    };
    for entry in read.flatten() {
        let Ok(name) = entry.file_name().into_string() else {
            continue;
        };
        if name.starts_with('.') {
            continue;
        }
        let Ok(kind) = entry.file_type() else {
            continue;
        };
        let path = entry.path();
        // Follow links to folders, as a file manager would.
        let is_dir = kind.is_dir() || (kind.is_symlink() && path.is_dir());
        if is_dir {
            if depth > 0 {
                walk(&path, &name, depth - 1, files, seen);
            }
        } else if let Ok(location) = path.into_os_string().into_string() {
            files.push(FoundFile {
                name,
                folder: folder.to_string(),
                location,
            });
        }
    }
}

/// One game in the library.
#[derive(Clone, Debug)]
pub struct Entry {
    /// The file's name, which the loader uses to tell systems apart.
    pub name: String,
    /// Where it is; see [`FoundFile::location`].
    pub location: String,
    pub title: String,
    pub system: &'static str,
}

/// Every game in `folders`, sorted by title. A file found twice (through
/// overlapping folders) is listed once.
pub fn scan(folders: &dyn GameFolders) -> Vec<Entry> {
    scan_and_keep(folders, None)
}

/// [`scan`], also saving what was found to `cache` for [`cached`].
fn scan_and_keep(folders: &dyn GameFolders, cache: Option<&Path>) -> Vec<Entry> {
    let start = Instant::now();
    let files = folders.list();
    let found = files.len();
    if let Some(cache) = cache
        && let Err(e) = save_cache(cache, &files)
    {
        log::warn!("cannot save the library to {}: {e}", cache.display());
    }
    let entries = games(files);
    log::info!(
        "library: {} games ({found} files in {} folders) in {:.2}s",
        entries.len(),
        folders.folder_count(),
        start.elapsed().as_secs_f64()
    );
    entries
}

/// The games among `files`, sorted by title, each listed once.
fn games(files: Vec<FoundFile>) -> Vec<Entry> {
    let mut locations = HashSet::new();
    let mut entries: Vec<Entry> = files
        .into_iter()
        .filter(|f| locations.insert(f.location.clone()))
        .filter_map(probe)
        .collect();
    entries.sort_by_key(|e| e.title.to_lowercase());
    entries
}

/// The files the last scan found: one `name\tfolder\tlocation` line each.
/// Names with tabs or line breaks aren't listed by any platform.
fn save_cache(path: &Path, files: &[FoundFile]) -> io::Result<()> {
    let mut text = String::new();
    for f in files {
        for field in [&f.name, &f.folder, &f.location] {
            text.push_str(field);
            text.push('\t');
        }
        text.pop();
        text.push('\n');
    }
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    tessera_session::storage::write_atomic(path, text.as_bytes())
}

/// The games the last scan found, from `cache`; `None` if there is none.
/// Shown at start while the folders are listed again: on Android that takes
/// seconds.
pub fn cached(cache: &Path) -> Option<Vec<Entry>> {
    let text = std::fs::read_to_string(cache).ok()?;
    let files = text
        .lines()
        .filter_map(|line| {
            let mut fields = line.split('\t');
            Some(FoundFile {
                name: fields.next()?.to_string(),
                folder: fields.next()?.to_string(),
                location: fields.next()?.to_string(),
            })
        })
        .collect();
    Some(games(files))
}

/// A [`scan`] running on its own thread.
pub struct Scan(mpsc::Receiver<Vec<Entry>>);

impl Scan {
    /// Scan `folders`, saving the result to `cache`.
    pub fn start(folders: Arc<dyn GameFolders>, cache: PathBuf) -> Self {
        let (tx, rx) = mpsc::channel();
        std::thread::Builder::new()
            .name("library scan".into())
            .spawn(move || {
                let _ = tx.send(scan_and_keep(folders.as_ref(), Some(&cache)));
            })
            .expect("starting the library scan");
        Self(rx)
    }

    /// The games, once the scan is done. A scan that died gives an empty
    /// list.
    pub fn result(&self) -> Option<Vec<Entry>> {
        match self.0.try_recv() {
            Ok(entries) => Some(entries),
            Err(mpsc::TryRecvError::Empty) => None,
            Err(mpsc::TryRecvError::Disconnected) => Some(Vec::new()),
        }
    }
}

/// The system a folder is named for, among those Tessera runs: the names
/// ES-DE, RetroArch playlists and No-Intro sets use.
fn folder_system(folder: &str) -> Option<&'static str> {
    let key: String = folder
        .chars()
        .filter(char::is_ascii_alphanumeric)
        .map(|c| c.to_ascii_lowercase())
        .collect();
    match key.as_str() {
        "gb" | "gbc" | "gameboy" | "gameboycolor" | "nintendogameboy" | "nintendogameboycolor" => {
            Some("Game Boy")
        }
        _ => None,
    }
}

/// An entry for `file` if it looks like a game. A zip counts when it's
/// directly in a game folder or in a folder named for a system Tessera runs
/// (`gb`, `Game Boy`); elsewhere it's another system's (an ES-DE `ROMs`
/// folder holds dozens). What's inside is checked when it's opened.
fn probe(file: FoundFile) -> Option<Entry> {
    let system = match tessera_loader::SystemKind::from_file_name(&file.name) {
        Some(tessera_loader::SystemKind::GameBoy) => "Game Boy",
        None if file.name.to_lowercase().ends_with(".zip") => match folder_system(&file.folder) {
            Some(system) => system,
            None if file.folder.is_empty() => "",
            None => return None,
        },
        None => return None,
    };
    let stem = Path::new(&file.name).file_stem()?.to_str()?;
    Some(Entry {
        title: clean_title(stem),
        system,
        name: file.name,
        location: file.location,
    })
}

/// "Aladdin (U) [S][!]" → "Aladdin": drop No-Intro/GoodTools tags.
fn clean_title(stem: &str) -> String {
    let cut = stem.find(['(', '[']).unwrap_or(stem.len());
    let t = stem[..cut].trim();
    if t.is_empty() {
        stem.to_string()
    } else {
        t.to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("tessera-app-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn make(dir: &Path, files: &[&str]) {
        for f in files {
            let path = dir.join(f);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, b"").unwrap();
        }
    }

    fn titles(folders: &dyn GameFolders) -> Vec<String> {
        scan(folders).into_iter().map(|e| e.title).collect()
    }

    #[test]
    fn titles_lose_tags() {
        assert_eq!(clean_title("Aladdin (U) [S][!]"), "Aladdin");
        assert_eq!(clean_title("libbet"), "libbet");
        assert_eq!(clean_title("[BIOS]"), "[BIOS]");
    }

    #[test]
    fn only_games_are_listed_down_to_two_levels() {
        let dir = temp_dir("list");
        make(
            &dir,
            &[
                "b game (U).gb",
                "a game.zip",
                "notes.txt",
                "gb/c game.gb",
                "gb/hacks/d game.gb",
                "gb/hacks/deeper/too deep.gb",
                ".hidden/hidden.gb",
            ],
        );
        let found = titles(&DirFolders::new(vec![dir.clone()]));
        std::fs::remove_dir_all(&dir).unwrap();
        assert_eq!(found, ["a game", "b game", "c game", "d game"]);
    }

    #[test]
    fn zips_count_only_in_game_boy_or_top_folders() {
        let dir = temp_dir("zips");
        make(
            &dir,
            &[
                "top.zip",
                "gb/a.zip",
                "Nintendo - Game Boy Color/b.zip",
                "snes/not mine.zip",
                "arcade/neogeo.zip",
            ],
        );
        let entries = scan(&DirFolders::new(vec![dir.clone()]));
        std::fs::remove_dir_all(&dir).unwrap();
        let found: Vec<(&str, &str)> = entries
            .iter()
            .map(|e| (e.title.as_str(), e.system))
            .collect();
        assert_eq!(found, [("a", "Game Boy"), ("b", "Game Boy"), ("top", "")]);
    }

    #[test]
    fn a_file_found_twice_is_listed_once() {
        let dir = temp_dir("twice");
        make(&dir, &["gb/game.gb"]);
        // Same spelling of the path both ways: `dir/gb/game.gb`.
        let found = titles(&DirFolders::new(vec![dir.clone(), dir.clone()]));
        std::fs::remove_dir_all(&dir).unwrap();
        assert_eq!(found, ["game"]);
    }

    #[test]
    fn scans_run_in_the_background_and_are_kept() {
        let dir = temp_dir("thread");
        make(
            &dir,
            &["roms/gb/game.gb", "roms/gb/other.zip", "roms/snes/no.zip"],
        );
        let cache = dir.join("data/library.tsv");
        assert!(cached(&cache).is_none());
        let folders = Arc::new(DirFolders::new(vec![dir.join("roms")]));
        let scan = Scan::start(folders, cache.clone());
        let entries = loop {
            if let Some(entries) = scan.result() {
                break entries;
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        };
        let kept = cached(&cache).unwrap();
        std::fs::remove_dir_all(&dir).unwrap();
        let titles = |e: &[Entry]| e.iter().map(|e| e.title.clone()).collect::<Vec<_>>();
        assert_eq!(titles(&entries), ["game", "other"]);
        assert_eq!(titles(&kept), titles(&entries));
        assert_eq!(kept[1].system, "Game Boy");
    }

    #[test]
    fn changes_are_noticed() {
        let dir = temp_dir("watch");
        std::fs::create_dir_all(dir.join("gb")).unwrap();
        let later = dir.join("later");
        let folders = DirFolders::new(vec![dir.clone(), later.clone()]);
        assert!(folders.changed(), "never listed");
        folders.list();
        assert!(!folders.changed());

        // Modification times can be coarse: repeat the change until it shows.
        let noticed = |change: &dyn Fn(u32)| {
            for i in 0..40 {
                change(i);
                if folders.changed() {
                    folders.list();
                    return true;
                }
                std::thread::sleep(std::time::Duration::from_millis(50));
            }
            false
        };
        let add_game =
            |i: u32| std::fs::write(dir.join("gb").join(format!("{i}.gb")), b"").unwrap();
        assert!(noticed(&add_game), "a game added in a subfolder");
        let make_later = |_| {
            let _ = std::fs::create_dir(&later);
        };
        assert!(noticed(&make_later), "a missing folder appearing");
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
