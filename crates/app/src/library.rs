//! The game library: every recognized game file in the game folders.
//!
//! Where the folders are and how files are read is the platform's business
//! ([`GameFolders`]): plain folders on desktop ([`DirFolders`]), folders the
//! user picked through the Storage Access Framework on Android. Listing runs
//! on a background thread ([`Scan`]): a big collection through Android's
//! document API takes seconds. The scan then reads each game once, for its
//! header and hashes ([`Id`]), and keeps what it found for the next run.

use std::collections::{HashMap, HashSet};
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use tessera_loader::{GameSystem, ReadSeek, SystemKind, clean_title, folder_key};
use tessera_session::storage::{FirmwareFile, FirmwareSource, Paths};

use crate::labels::{Kind, label};

/// How many folder levels below a game folder are searched, and again below
/// a system's own folder: enough for `roms/Nintendo/Game Boy/Tetris.gb` and
/// for `roms/gb/Hacks/Mario/Mario.gb`.
pub const DEPTH: usize = 2;

/// A file somewhere in the game folders.
#[derive(Clone, Debug, PartialEq)]
pub struct FoundFile {
    /// The file's name, e.g. `Tetris (World).gb`.
    pub name: String,
    /// The folder named for a system it's in, however deep
    /// ([`GameSystem::by_folder`]), or a [`FIRMWARE_FOLDER`]; else the folder
    /// it's directly in, or empty for a game folder itself.
    pub folder: String,
    /// Where it is, in the platform's terms (a path, a document URI). Only
    /// ever handed back to [`GameFolders::read`].
    pub location: String,
    /// Its size in bytes and when it was last changed (milliseconds since
    /// 1970; 0 if unknown). A file whose size or time changes is read
    /// again.
    pub size: u64,
    pub modified: u64,
}

/// The folders games are listed from, and how their files are read. Shared
/// with the thread that lists them.
pub trait GameFolders: Send + Sync {
    /// Every file in every folder, up to [`DEPTH`] levels down, but none in
    /// a folder another system's games go in ([`skipped_folder`]). Files in
    /// a [`FIRMWARE_FOLDER`] are only worth listing where a path can't reach
    /// them (Android): the scan keeps where they are ([`FirmwareIndex`]). Along
    /// the way, `progress` may be shown the files found so far.
    fn list(&self, progress: &mut dyn FnMut(&[FoundFile])) -> Vec<FoundFile>;

    /// A file's contents.
    fn read(&self, location: &str) -> io::Result<Vec<u8>>;

    /// A file to read in pieces: a disc image, which can be gigabytes, is
    /// only ever read a sector at a time.
    fn open(&self, location: &str) -> io::Result<Box<dyn ReadSeek>> {
        Ok(Box::new(io::Cursor::new(self.read(location)?)))
    }

    /// Whether the folders may have changed since the last [`list`]
    /// (files added, removed or renamed; a folder added). Polled about once
    /// a second on the UI thread, so it must be cheap: never a trip to
    /// the disk (a network share can take seconds to answer).
    ///
    /// [`list`]: GameFolders::list
    fn changed(&self) -> bool;

    /// Take the folders as they are for listed, without listing them: they
    /// haven't changed then, and needn't be watched until they're listed.
    fn leave(&self) {}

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

    /// Whether [`add_firmware_folder`](GameFolders::add_firmware_folder)
    /// can ask the user for a folder of firmware.
    fn can_add_firmware(&self) -> bool {
        false
    }

    /// Ask the user for a folder of firmware (Android), whatever it's
    /// called: [`list_firmware`](GameFolders::list_firmware) gives its
    /// files. The answer comes later, through
    /// [`changed`](GameFolders::changed).
    fn add_firmware_folder(&self) {}

    /// The files in the folders of firmware, each in a [`FIRMWARE_FOLDER`];
    /// `None` if those folders haven't changed since they were last listed.
    /// Asked for after every [`list`](GameFolders::list), which leaves those
    /// folders out, and now and then while the games are read.
    fn list_firmware(&self) -> Option<Vec<FoundFile>> {
        None
    }

    /// For each of [`names`](GameFolders::names), whether it's a folder of
    /// firmware and not of games.
    fn firmware(&self) -> Vec<bool> {
        Vec::new()
    }

    /// The folders, as the user knows them, if the platform keeps them
    /// (Android). Desktop folders come from the config instead.
    fn names(&self) -> Vec<String> {
        Vec::new()
    }

    /// The folders as paths, where they can be told.
    fn paths(&self) -> Vec<PathBuf> {
        Vec::new()
    }

    /// The folders the platform keeps as paths, where they can be told, and
    /// whether each is of firmware.
    fn picked(&self) -> Vec<(PathBuf, bool)> {
        Vec::new()
    }

    /// The firmware in the folders the settings have, where that takes too
    /// long to look for each time; `None` if it's been listed.
    fn list_firmware_by_path(&self) -> Option<Vec<FoundFile>> {
        None
    }

    /// The cards, drives and shares there are, as paths. Finding them can
    /// take a while.
    fn volumes(&self) -> Vec<PathBuf> {
        let within = |dir: &Path| -> Vec<PathBuf> { std::fs::read_dir(dir).into_iter().flatten().flatten().map(|e| e.path()).filter(|p| !p.is_symlink()).collect() };
        if cfg!(windows) {
            ('D'..='Z').map(|c| PathBuf::from(format!("{c}:\\"))).filter(|p| p.is_dir()).collect()
        } else if cfg!(target_os = "macos") {
            within(Path::new("/Volumes"))
        } else {
            // `/media/<card>` or `/media/<user>/<card>`.
            let mut all = within(Path::new("/mnt"));
            for dir in ["/media", "/run/media"].iter().flat_map(|d| within(Path::new(d))) {
                all.extend(within(&dir));
                all.push(dir);
            }
            all
        }
    }

    /// Whether files can be written beside the folders.
    fn storage(&self) -> StorageAccess {
        StorageAccess::Granted
    }

    /// Ask the user to let Tessera write there ([`StorageAccess::Ask`]). The
    /// answer comes later, through [`storage`](GameFolders::storage).
    fn ask_storage(&self) {}

    /// Stop using folder `index` (in [`names`](GameFolders::names)' order).
    fn remove(&self, _index: usize) {}
}

/// Whether Tessera can write outside its own storage.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum StorageAccess {
    Granted,
    /// Once the user allows it, on a screen of the system's.
    Ask,
    /// Not on this system's version.
    No,
}

/// Folders a listing visited, with their modification times then.
type Seen = Vec<(PathBuf, Option<SystemTime>)>;

/// Folders on the file system, watched by polling their modification
/// times: adding, removing or renaming a file changes its folder's. The
/// polling is on a thread of its own ([`Watch`]): on a network share each
/// folder is a trip to the server.
pub struct DirFolders {
    roots: Vec<PathBuf>,
    watch: Arc<Watch>,
}

/// What the watching thread shares with [`DirFolders`]. The thread stops
/// once the folders are dropped.
#[derive(Default)]
struct Watch {
    /// Every folder the last listing visited (roots included, even missing
    /// ones), with its modification time then, and which listing that was.
    /// `None` before the first.
    seen: Mutex<Option<(u64, Arc<Seen>)>>,
    /// A folder's time has moved since that listing.
    changed: AtomicBool,
}

impl DirFolders {
    pub fn new(roots: Vec<PathBuf>) -> Self {
        Self::watched_every(roots, Duration::from_secs(1))
    }

    /// Folders checked for changes every `interval`.
    fn watched_every(roots: Vec<PathBuf>, interval: Duration) -> Self {
        let mut unique = Vec::new();
        for r in roots {
            if !unique.contains(&r) {
                unique.push(r);
            }
        }
        let watch = Arc::new(Watch::default());
        let weak = Arc::downgrade(&watch);
        std::thread::Builder::new()
            .name("folder watch".into())
            .spawn(move || {
                loop {
                    std::thread::sleep(interval);
                    let Some(watch) = weak.upgrade() else {
                        break;
                    };
                    let listing = watch.seen.lock().unwrap().clone();
                    if let Some((n, seen)) = listing
                        && !watch.changed.load(Ordering::Relaxed)
                        && seen.iter().any(|(dir, t)| modified(dir) != *t)
                        // Not if a newer listing came meanwhile.
                        && watch.seen.lock().unwrap().as_ref().is_some_and(|s| s.0 == n)
                    {
                        watch.changed.store(true, Ordering::Relaxed);
                    }
                }
            })
            .expect("starting the folder watch");
        Self {
            roots: unique,
            watch,
        }
    }
}

fn modified(dir: &Path) -> Option<SystemTime> {
    std::fs::metadata(dir).and_then(|m| m.modified()).ok()
}

impl GameFolders for DirFolders {
    fn list(&self, progress: &mut dyn FnMut(&[FoundFile])) -> Vec<FoundFile> {
        let mut files = Vec::new();
        let mut seen = Vec::new();
        for root in &self.roots {
            walk(root, "", DEPTH, &mut files, &mut seen, progress);
        }
        let mut listing = self.watch.seen.lock().unwrap();
        let n = listing.as_ref().map_or(0, |s| s.0 + 1);
        *listing = Some((n, Arc::new(seen)));
        self.watch.changed.store(false, Ordering::Relaxed);
        files
    }

    fn read(&self, location: &str) -> io::Result<Vec<u8>> {
        std::fs::read(location)
    }

    fn open(&self, location: &str) -> io::Result<Box<dyn ReadSeek>> {
        Ok(Box::new(io::BufReader::new(std::fs::File::open(location)?)))
    }

    fn changed(&self) -> bool {
        self.watch.seen.lock().unwrap().is_none() || self.watch.changed.load(Ordering::Relaxed)
    }

    fn leave(&self) {
        let mut seen = self.watch.seen.lock().unwrap();
        let n = seen.as_ref().map_or(0, |s| s.0 + 1);
        *seen = Some((n, Arc::default()));
        self.watch.changed.store(false, Ordering::Relaxed);
    }

    fn folder_count(&self) -> usize {
        self.roots.len()
    }

    fn paths(&self) -> Vec<PathBuf> {
        self.roots.clone()
    }
}

/// The folders picked in the platform's picker, and those in the settings
/// that weren't: a card from another device names its own.
pub struct PickedAndPaths {
    picked: Arc<dyn GameFolders>,
    dirs: DirFolders,
    bios: Vec<PathBuf>,
    bios_listed: AtomicBool,
}

impl PickedAndPaths {
    pub fn new(picked: Arc<dyn GameFolders>, roms: &[PathBuf], bios: &[PathBuf]) -> Self {
        let there = picked.picked();
        let others = |all: &[PathBuf], firmware: bool| -> Vec<PathBuf> {
            all.iter().filter(|p| !there.iter().any(|(q, f)| *f == firmware && p.starts_with(q))).cloned().collect()
        };
        // Not as often as on a computer, for the battery.
        let dirs = DirFolders::watched_every(others(roms, false), Duration::from_secs(10));
        Self { dirs, bios: others(bios, true), picked, bios_listed: AtomicBool::new(false) }
    }

    fn for_file(&self, location: &str) -> &dyn GameFolders {
        if location.starts_with("content:") { &*self.picked } else { &self.dirs }
    }
}

impl GameFolders for PickedAndPaths {
    fn list(&self, progress: &mut dyn FnMut(&[FoundFile])) -> Vec<FoundFile> {
        let mut files = self.picked.list(progress);
        files.extend(self.dirs.list(&mut |_| {}));
        files
    }

    fn read(&self, location: &str) -> io::Result<Vec<u8>> {
        self.for_file(location).read(location)
    }

    fn open(&self, location: &str) -> io::Result<Box<dyn ReadSeek>> {
        self.for_file(location).open(location)
    }

    fn changed(&self) -> bool {
        self.picked.changed() || self.dirs.changed()
    }

    fn leave(&self) {
        self.picked.leave();
        self.dirs.leave();
    }

    fn folder_count(&self) -> usize {
        self.picked.folder_count() + self.dirs.folder_count()
    }

    fn can_add(&self) -> bool {
        self.picked.can_add()
    }

    fn add_folder(&self) {
        self.picked.add_folder();
    }

    fn can_add_firmware(&self) -> bool {
        self.picked.can_add_firmware()
    }

    fn add_firmware_folder(&self) {
        self.picked.add_firmware_folder();
    }

    fn list_firmware(&self) -> Option<Vec<FoundFile>> {
        self.picked.list_firmware()
    }

    fn firmware(&self) -> Vec<bool> {
        self.picked.firmware()
    }

    fn names(&self) -> Vec<String> {
        self.picked.names()
    }

    fn paths(&self) -> Vec<PathBuf> {
        let mut all = self.picked.paths();
        all.extend(self.dirs.paths());
        all
    }

    fn picked(&self) -> Vec<(PathBuf, bool)> {
        self.picked.picked()
    }

    fn list_firmware_by_path(&self) -> Option<Vec<FoundFile>> {
        fn walk(dir: &Path, depth: usize, files: &mut Vec<FoundFile>) {
            for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
                let (Ok(meta), Ok(name)) = (e.metadata(), e.file_name().into_string()) else { continue };
                let path = e.path();
                if meta.is_file() {
                    files.push(FoundFile { name, folder: FIRMWARE_FOLDER.into(), location: path.to_string_lossy().into_owned(), size: meta.len(), modified: 0 });
                } else if meta.is_dir() && depth > 0 {
                    walk(&path, depth - 1, files);
                }
            }
        }
        (!self.bios_listed.swap(true, Ordering::Relaxed)).then(|| {
            let mut files = Vec::new();
            self.bios.iter().for_each(|dir| walk(dir, DEPTH, &mut files));
            files
        })
    }

    fn volumes(&self) -> Vec<PathBuf> {
        self.picked.volumes()
    }

    fn storage(&self) -> StorageAccess {
        self.picked.storage()
    }

    fn ask_storage(&self) {
        self.picked.ask_storage();
    }

    fn remove(&self, index: usize) {
        self.picked.remove(index);
    }
}

/// List `dir` (in `folder`, as [`FoundFile::folder`] has it) into
/// `files`, and folders below it down to `depth` more levels, showing
/// `progress` the files so far after each folder. Hidden entries (`.git`,
/// `.thumbnails`) are skipped, and so are folders of other systems' games.
fn walk(
    dir: &Path,
    folder: &str,
    depth: usize,
    files: &mut Vec<FoundFile>,
    seen: &mut Seen,
    progress: &mut dyn FnMut(&[FoundFile]),
) {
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
            if depth > 0 && !skipped_folder(&name) && folder_key(&name) != FIRMWARE_FOLDER {
                // In a system's folder everything is that system's, and it
                // can have folders of its own.
                let inside = GameSystem::by_folder(folder).is_some();
                let named = GameSystem::by_folder(&name).is_some();
                let (folder, depth) = match (inside, named) {
                    (false, true) => (name.as_str(), DEPTH),
                    (true, false) => (folder, depth - 1),
                    _ => (name.as_str(), depth - 1),
                };
                walk(&path, folder, depth, files, seen, progress);
            }
        } else {
            // The listing's own size and time: on Windows they come with
            // it, where asking again is a trip to a network share's server
            // per file. Through a link, the file it leads to.
            let meta = if kind.is_symlink() {
                std::fs::metadata(&path)
            } else {
                entry.metadata()
            }
            .ok();
            let Ok(location) = path.into_os_string().into_string() else {
                continue;
            };
            files.push(FoundFile {
                name,
                folder: folder.to_string(),
                location,
                size: meta.as_ref().map_or(0, std::fs::Metadata::len),
                modified: meta
                    .and_then(|m| m.modified().ok())
                    .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
                    .map_or(0, |d| d.as_millis() as u64),
            });
        }
    }
    progress(files);
}

/// One game in the library.
#[derive(Clone, Debug)]
pub struct Entry {
    /// The file's name, which the loader uses to tell systems apart.
    pub name: String,
    /// Where it is; see [`FoundFile::location`].
    pub location: String,
    /// From the DAT entry the game matches, else from the file name; tags
    /// such as `(World)` dropped either way.
    pub title: String,
    /// What it's for; `None` while a zip hasn't been looked into yet.
    pub system: Option<&'static GameSystem>,
    /// The file's size and modification time, as listed.
    pub size: u64,
    pub modified: u64,
    /// What reading the file found, once it has been read.
    pub id: Option<Id>,
    /// Whether it's a hack, a translation or homebrew, and that in words
    /// with what tells it from others of its title: see [`crate::labels`].
    pub kind: Kind,
    pub label: String,
}

impl Entry {
    /// Its system's name, as skins have it; empty if it isn't known.
    pub fn system_name(&self) -> &'static str {
        self.system.map_or("", |s| s.shown_name())
    }

    /// Where its disc was sold, as the disc says (`USA`); empty for a
    /// cartridge.
    pub fn region(&self) -> &'static str {
        self.id.as_ref().map_or("", |id| id.region)
    }

    /// A Game Boy game that also plays in color on a Game Boy Color.
    pub fn in_color(&self) -> bool {
        self.id.as_ref().is_some_and(|id| id.also == Some(&tessera_loader::GAME_BOY_COLOR))
    }

    /// What the game's saves, states and screenshots are named with: its
    /// system and name (`GameFiles::key`).
    pub fn files_key(&self) -> String {
        let name = self.id.as_ref().map_or(&self.name, |id| &id.file_name);
        tessera_session::storage::GameFiles::new(self.system.map_or("", |s| s.id), name).key
    }
}

/// The newest picture of each game, by [`Entry::files_key`]: the one saved
/// with a save state (the automatic state's shows where the game was left)
/// or a screenshot.
pub fn pictures(paths: &Paths) -> HashMap<String, PathBuf> {
    let mut newest: HashMap<String, (SystemTime, PathBuf)> = HashMap::new();
    for dir in [&paths.states, &paths.screenshots] {
        for (system, entry) in in_systems(dir) {
            let name = entry.file_name();
            let Some(stem) = name
                .to_str()
                .and_then(tessera_session::storage::picture_stem)
            else {
                continue;
            };
            let t = entry
                .metadata()
                .and_then(|m| m.modified())
                .unwrap_or(UNIX_EPOCH);
            let key = if system.is_empty() { stem.to_string() } else { format!("{system}/{stem}") };
            if newest.get(&key).is_none_or(|(old, _)| t > *old) {
                newest.insert(key, (t, entry.path()));
            }
        }
    }
    newest.into_iter().map(|(s, (_, p))| (s, p)).collect()
}

/// What's in `dir` and in the folder there of each system, with that
/// folder's name (empty for `dir` itself).
pub fn in_systems(dir: &Path) -> impl Iterator<Item = (&'static str, std::fs::DirEntry)> + '_ {
    let folders = std::iter::once("").chain(tessera_loader::SYSTEMS.iter().map(|s| s.id));
    folders.flat_map(move |id| std::fs::read_dir(dir.join(id)).into_iter().flatten().flatten().map(move |e| (id, e)))
}

/// What reading a game found: its hashes and header.
#[derive(Clone, Debug, PartialEq)]
pub struct Id {
    /// Of the game itself (inside its zip, if any); `None` for a disc,
    /// which isn't read whole.
    pub crc32: Option<u32>,
    pub sha1: Option<[u8; 20]>,
    /// A disc's serial (`SLUS-00594`) and region (`USA`), as it gives them;
    /// empty for a cartridge.
    pub serial: String,
    pub region: &'static str,
    /// The game's own file name, inside its zip if it's in one. Saves,
    /// states and screenshots are named after it.
    pub file_name: String,
    /// The title in the ROM header; often short and upper case.
    pub header_title: String,
    /// The game's name in a DAT file that lists it, such as
    /// `Tetris (World) (Rev 1)`.
    pub dat_name: Option<String>,
    /// A newer system it was made for too, and does more on.
    pub also: Option<&'static GameSystem>,
}

/// What reading a file found, kept between runs in
/// [`Paths::library_ids`].
#[derive(Clone, Debug, PartialEq)]
struct Known {
    /// The file's size and modification time then: if either changes, it's
    /// read again.
    size: u64,
    modified: u64,
    /// `None`: not a game (a zip of something else).
    game: Option<(&'static GameSystem, Id)>,
}

/// How many threads read games at once.
const READERS: usize = 4;

/// Every game in `folders`, sorted by title and read through. A file found
/// twice (through overlapping folders) is listed once.
pub fn scan(folders: &dyn GameFolders) -> Vec<Entry> {
    let mut last = Vec::new();
    run(folders, None, &|_| {}, &mut |entries, _| {
        last = entries;
        true
    });
    last
}

/// List `folders`, then read every game not read before, handing the
/// library to `send` along the way: first as listed, then about every two
/// seconds while reading, then once more when done (`true`). Stops when
/// `send` returns false. With `paths`, the listing and what reading found
/// are kept for [`cached`] and the next run, and DATs in `paths.dats` are
/// used along with those in the game folders. `progress` hears how far it
/// is, more often than `send`.
fn run(
    folders: &dyn GameFolders,
    paths: Option<&Paths>,
    progress: &dyn Fn(Progress),
    send: &mut dyn FnMut(Vec<Entry>, bool) -> bool,
) {
    let start = Instant::now();
    let mut known = paths.map(|p| load_ids(&p.library_ids)).unwrap_or_default();
    // A long listing (a big folder, a slow share) shows the games found so
    // far about every second, with the last scan's: they only come and go
    // once it's done.
    let last = paths
        .and_then(|p| load_list(&p.library_cache))
        .unwrap_or_default();
    let mut last_sent = start;
    let mut stopped = false;
    let files = folders.list(&mut |so_far| {
        if stopped || last_sent.elapsed() < Duration::from_secs(1) {
            return;
        }
        last_sent = Instant::now();
        progress(Progress::Looking(games(so_far.to_vec()).len()));
        let both = so_far.iter().chain(&last).cloned().collect();
        stopped = !send(known_games(both, &known), false);
    });
    if stopped {
        return;
    }
    let found = files.len();
    let beside = Beside::new(&files);
    let on_playlists = on_playlists(folders, &files, &beside);
    let mut entries = games(files.clone());
    entries.retain(|e| !on_playlists.contains(&e.location));
    let of_games: HashSet<&str> = entries.iter().map(|e| e.location.as_str()).collect();
    let kept: Vec<FoundFile> = files.iter().filter(|f| of_games.contains(f.location.as_str())).cloned().collect();
    if let Some(p) = paths
        && let Err(e) = save_list(&p.library_cache, &kept)
    {
        log::warn!(
            "cannot save the library to {}: {e}",
            p.library_cache.display()
        );
    }
    let index = paths.and_then(FirmwareIndex::of);
    if let Some(index) = index {
        index.set(FirmwareIn::GameFolders, files.iter().filter(|f| folder_key(&f.folder) == FIRMWARE_FOLDER).cloned().collect());
    }
    let dat_files: Vec<FoundFile> = files.iter().filter(|f| is_dat(&f.name)).cloned().collect();
    let mut gone = vec![false; entries.len()];
    let mut todo = Vec::new();
    for (i, e) in entries.iter_mut().enumerate() {
        match known.get(&e.location) {
            Some(k) if k.size == e.size && k.modified == e.modified => gone[i] = !apply(e, k),
            _ => todo.push(i),
        }
    }
    log::info!(
        "library: {} games ({found} files in {} folders) in {:.2}s; {} to read",
        entries.len(),
        folders.folder_count(),
        start.elapsed().as_secs_f64(),
        todo.len()
    );
    if !send(shown(&entries, &gone), false) {
        return;
    }
    // A folder picked for firmware is looked through once the library shows,
    // since a collection for every system has thousands of files, and before
    // the games are read, which can take minutes. One may be picked then.
    let look_for_firmware = || {
        if let (Some(index), Some(files)) = (index, folders.list_firmware()) {
            index.set(FirmwareIn::Picked, files);
        }
        if let (Some(index), Some(files)) = (index, folders.list_firmware_by_path()) {
            index.set(FirmwareIn::ByPath, files);
        }
    };
    look_for_firmware();

    // Match what was read before against the DATs as they are now: one may
    // have been added or updated.
    let dats = load_dats(folders, &dat_files, paths.map(|p| p.dats.as_path()));
    let mut changed = !todo.is_empty();
    for e in &mut entries {
        if let Some(k) = known.get_mut(&e.location)
            && let Some((_, id)) = &mut k.game
        {
            let dat_name = id.sha1.and_then(|h| dats.get(&h).cloned());
            if id.dat_name != dat_name {
                id.dat_name = dat_name;
                changed = true;
                if k.size == e.size && k.modified == e.modified {
                    apply(e, k);
                }
            }
        }
    }

    if !todo.is_empty() {
        let reading = Instant::now();
        let mut last_sent = Instant::now();
        let mut read = 0;
        progress(Progress::Reading(0, todo.len()));
        // Several at once: through Android's document API, opening a file
        // takes longer than reading it.
        let jobs: Vec<(usize, String, String)> = todo
            .iter()
            .map(|&i| (i, entries[i].name.clone(), entries[i].location.clone()))
            .collect();
        let beside = &beside;
        let next = AtomicUsize::new(0);
        let stop = AtomicBool::new(false);
        let finished = std::thread::scope(|s| {
            let (tx, rx) = mpsc::channel();
            for _ in 0..READERS {
                let (tx, jobs, next, stop) = (tx.clone(), &jobs, &next, &stop);
                s.spawn(move || {
                    while !stop.load(Ordering::Relaxed) {
                        let Some((i, name, location)) =
                            jobs.get(next.fetch_add(1, Ordering::Relaxed))
                        else {
                            break;
                        };
                        if tx.send((*i, read_one(folders, beside, name, location))).is_err() {
                            break;
                        }
                    }
                });
            }
            drop(tx);
            for (n, (i, result)) in rx.into_iter().enumerate() {
                progress(Progress::Reading(n + 1, todo.len()));
                // Unreadable for now (gone since the listing?): next time.
                let Some((mut game, bytes)) = result else {
                    continue;
                };
                read += bytes;
                if let Some((_, id)) = &mut game {
                    id.dat_name = id.sha1.and_then(|h| dats.get(&h).cloned());
                }
                let e = &mut entries[i];
                let k = Known {
                    size: e.size,
                    modified: e.modified,
                    game,
                };
                gone[i] = !apply(e, &k);
                known.insert(e.location.clone(), k);
                if last_sent.elapsed() >= Duration::from_secs(2) {
                    last_sent = Instant::now();
                    if let Some(p) = paths {
                        save_ids(&p.library_ids, &known);
                    }
                    look_for_firmware();
                    if !send(shown(&entries, &gone), false) {
                        stop.store(true, Ordering::Relaxed);
                        return false;
                    }
                }
            }
            true
        });
        if !finished {
            return;
        }
        log::info!(
            "library: read {} files ({} MB) in {:.2}s",
            todo.len(),
            read / 1_000_000,
            reading.elapsed().as_secs_f64()
        );
    }
    if let Some(p) = paths {
        // Forget files that are gone.
        let listed: HashSet<&str> = entries.iter().map(|e| e.location.as_str()).collect();
        let before = known.len();
        known.retain(|loc, _| listed.contains(loc.as_str()));
        if changed || known.len() != before {
            save_ids(&p.library_ids, &known);
        }
    }
    progress(Progress::Done);
    send(shown(&entries, &gone), true);
}

/// The entries not `gone`, sorted by title (a DAT may have renamed some),
/// a game on several discs once.
fn shown(entries: &[Entry], gone: &[bool]) -> Vec<Entry> {
    let mut shown: Vec<Entry> = entries
        .iter()
        .zip(gone)
        .filter(|(_, g)| !**g)
        .map(|(e, _)| e.clone())
        .collect();
    one_per_set(&mut shown);
    label(&mut shown);
    shown.sort_by_cached_key(|e| e.title.to_lowercase());
    shown
}

/// A game on several discs shows once: as its `.m3u` playlist, which hides
/// the discs named like it in its folder and below (and any it lists:
/// [`on_playlists`]); else as its lowest
/// `(Disc N)` beside the others, titled without the number. Loading it
/// finds the rest ([`tessera_loader::disc::open_set`]).
fn one_per_set(entries: &mut Vec<Entry>) {
    use tessera_loader::disc::disc_number;
    without_named(entries);
    without_music(entries);
    // The name's stem without its disc number: what a set's files share.
    let set = |name: &str| {
        let stem = name.rsplit_once('.').map_or(name, |(s, _)| s);
        match disc_number(stem) {
            Some((_, tag)) => format!("{}{}", stem[..tag.start].trim_end(), stem[tag.end..].trim_end()).to_lowercase(),
            None => stem.to_lowercase(),
        }
    };
    let lists: Vec<(String, String)> = entries
        .iter()
        .filter(|e| e.name.to_ascii_lowercase().ends_with(".m3u"))
        .map(|e| (folder_of(&e.location).to_string(), set(&e.name)))
        .collect();
    let mut lowest: HashMap<(String, String), u32> = HashMap::new();
    let mut count: HashMap<(String, String), usize> = HashMap::new();
    for e in entries.iter() {
        if let Some((n, _)) = disc_number(&e.name) {
            let key = (folder_of(&e.location).to_string(), set(&e.name));
            *count.entry(key.clone()).or_default() += 1;
            let low = lowest.entry(key).or_insert(n);
            *low = (*low).min(n);
        }
    }
    entries.retain_mut(|e| {
        let Some((n, _)) = disc_number(&e.name) else {
            return true;
        };
        let stem = set(&e.name);
        if lists.iter().any(|(folder, s)| *s == stem && e.location.starts_with(folder.as_str())) {
            return false;
        }
        let key = (folder_of(&e.location).to_string(), stem);
        if lowest[&key] != n {
            return false;
        }
        if count[&key] > 1
            && let Some((_, tag)) = disc_number(&e.title)
        {
            e.title = format!("{}{}", e.title[..tag.start].trim_end(), &e.title[tag.end..]);
        }
        true
    });
}

/// The files of the listing by the folder they're in and their name, to
/// find the ones a cue sheet names beside it.
struct Beside(HashMap<(String, String), String>);

impl Beside {
    fn new(files: &[FoundFile]) -> Self {
        Self(files.iter().map(|f| ((folder_of(&f.location).to_string(), f.name.to_lowercase()), f.location.clone())).collect())
    }

    /// Where the file `name` beside the one at `location` is.
    fn find(&self, location: &str, name: &str) -> Option<&String> {
        // A sheet's name can have a folder in it ("Track 2/x.bin"): rare,
        // and found where a path can find it.
        self.0.get(&(folder_of(location).to_string(), name.to_lowercase()))
    }
}

/// Where the discs are that an `.m3u` playlist beside them lists, whatever
/// they're called: the playlist is the game. One that lists a disc that
/// isn't there wouldn't start, so it hides nothing.
fn on_playlists(folders: &dyn GameFolders, files: &[FoundFile], beside: &Beside) -> HashSet<String> {
    let discs = |f: &FoundFile| -> Option<Vec<String>> {
        let text = folders.read(&f.location).ok()?;
        tessera_loader::disc::playlist(&String::from_utf8_lossy(&text)).iter().map(|name| beside.find(&f.location, name).cloned()).collect()
    };
    files.iter().filter(|f| f.name.to_ascii_lowercase().ends_with(".m3u")).filter_map(discs).flatten().collect()
}

/// Where the file `name` beside the one at `location` is, without a
/// listing: a path's folder and the name, or a document URI's folder and
/// the name as Android encodes it (`Uri.encode`).
pub fn beside(location: &str, name: &str) -> String {
    let folder = folder_of(location);
    if !folder.to_ascii_lowercase().ends_with("%2f") {
        return format!("{folder}{name}");
    }
    let keep = |b: u8| b.is_ascii_alphanumeric() || b"_-!.~'()*".contains(&b);
    let encoded: String = name.bytes().map(|b| if keep(b) { (b as char).to_string() } else { format!("%{b:02X}") }).collect();
    format!("{folder}{encoded}")
}

/// A location without its last part: the folder a file is in, whether the
/// location is a path or a document URI (whose parts are `%2F`).
fn folder_of(location: &str) -> &str {
    let lower = location.to_ascii_lowercase();
    let cut = [lower.rfind('/').map(|i| i + 1), lower.rfind('\\').map(|i| i + 1), lower.rfind("%2f").map(|i| i + 3)].into_iter().flatten().max();
    &location[..cut.unwrap_or(0)]
}

/// A file being read, counting the bytes that are.
struct Counted {
    file: Box<dyn ReadSeek>,
    bytes: Arc<AtomicUsize>,
}

impl io::Read for Counted {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let n = self.file.read(buf)?;
        self.bytes.fetch_add(n, Ordering::Relaxed);
        Ok(n)
    }
}

impl io::Seek for Counted {
    fn seek(&mut self, to: io::SeekFrom) -> io::Result<u64> {
        self.file.seek(to)
    }
}

/// Read and identify one file: what it is (`None`: not a game) and how
/// many bytes that read. `None` if it can't be read.
fn read_one(
    folders: &dyn GameFolders,
    beside: &Beside,
    name: &str,
    location: &str,
) -> Option<(Option<(&'static GameSystem, Id)>, usize)> {
    let file = match folders.open(location) {
        Ok(f) => f,
        Err(err) => {
            log::warn!("cannot read {location}: {err}");
            return None;
        }
    };
    let bytes = Arc::new(AtomicUsize::new(0));
    let wrap = |file: Box<dyn ReadSeek>| -> Box<dyn ReadSeek> { Box::new(Counted { file, bytes: bytes.clone() }) };
    let mut open_beside = |other: &str| -> io::Result<Box<dyn ReadSeek>> {
        let at = match beside.find(location, other) {
            Some(at) => at.clone(),
            // In a folder beside it (a playlist's `Discs/Game (Disc 1).chd`):
            // where its name says.
            None if other.contains(['/', '\\']) => self::beside(location, other),
            None => return Err(io::Error::new(io::ErrorKind::NotFound, format!("{other} isn't beside it"))),
        };
        Ok(wrap(folders.open(&at)?))
    };
    let result = tessera_loader::identify_file(name, wrap(file), &mut open_beside);
    let bytes = bytes.load(Ordering::Relaxed);
    let game = match result {
        Ok(id) => Some((
            id.system,
            Id {
                crc32: id.crc32,
                sha1: id.sha1,
                serial: id.serial,
                region: id.region,
                file_name: id.file_name,
                header_title: id.header_title,
                dat_name: None,
                also: id.also,
            },
        )),
        // A disc that can't be read yet (a sheet's file missing, say)
        // stays as listed, and is tried again next time. So does an archive
        // without the one that has the rest of its chips.
        Err(err @ (tessera_loader::LoadError::Disc(_) | tessera_loader::LoadError::NeedsArchive { .. })) => {
            log::warn!("cannot read {location}: {err}");
            return None;
        }
        Err(err) => {
            log::info!("not a game: {location} ({err})");
            None
        }
    };
    Some((game, bytes))
}

/// What MAME's list calls the Neo Geo cartridge in an archive, whose own name
/// is short: `mslug.zip` is "Metal Slug".
pub(crate) fn listed_title<'a>(name: &str, system: &GameSystem, id: &'a Id) -> Option<&'a str> {
    (system.id == "neogeo" && tessera_loader::is_archive(name) && !id.header_title.is_empty()).then_some(id.header_title.as_str())
}

/// Fill in `e` from what reading it found. False if it isn't a game.
fn apply(e: &mut Entry, k: &Known) -> bool {
    match &k.game {
        Some((system, id)) => {
            e.system = Some(system);
            if let Some(title) = id
                .dat_name
                .as_deref()
                .or_else(|| listed_title(&e.name, system, id))
                .map(clean_title)
                .or_else(|| file_title(if tessera_loader::is_eboot(&e.name) { &id.file_name } else { &e.name }))
            {
                e.title = title;
            }
            e.id = Some(id.clone());
            true
        }
        None => false,
    }
}

/// The games among `files`, sorted by title, each listed once.
fn games(files: Vec<FoundFile>) -> Vec<Entry> {
    let mut locations = HashSet::new();
    let mut entries: Vec<Entry> = files
        .into_iter()
        .filter(|f| locations.insert(f.location.clone()))
        .filter_map(probe)
        .collect();
    without_parts(&mut entries);
    entries.sort_by_cached_key(|e| e.title.to_lowercase());
    entries
}

/// Leaves out the files a disc's sheet beside them goes with (`Game (Track
/// 1).bin` and `Game.cue`), and the lesser of two sheets for one disc:
/// CloneCD can write a `.cue` with its `.ccd`.
fn without_parts(entries: &mut Vec<Entry>) {
    use tessera_loader::disc::is_loose;
    let stem = |name: &str| {
        let name = tessera_loader::disc::unpacked_name(name);
        name.rsplit_once('.').map_or(name, |(s, _)| s).to_lowercase()
    };
    let rank = sheet_rank;
    // By folder, each sheet's name and rank.
    let mut sheets: HashMap<String, Vec<(String, usize)>> = HashMap::new();
    for e in entries.iter() {
        if let Some(r) = rank(&e.name) {
            sheets.entry(folder_of(&e.location).to_string()).or_default().push((stem(&e.name), r));
        }
    }
    entries.retain(|e| {
        let loose = is_loose(&e.name);
        let own = rank(&e.name);
        if !loose && own.is_none() {
            return true;
        }
        let name = stem(&e.name);
        // A track past the first is no disc, whatever its sheet is called.
        if loose && name.split_once("(track ").is_some_and(|(_, n)| n.split(')').next().and_then(|n| n.trim().parse().ok()).is_some_and(|n: u32| n > 1)) {
            return false;
        }
        let Some(sheets) = sheets.get(folder_of(&e.location)) else { return true };
        !sheets.iter().any(|(s, r)| match own {
            Some(own) => *s == name && *r > own,
            // Named alike but for a track's number: "Game 2" is another.
            None => name.strip_prefix(s.as_str()).map(|rest| rest.trim_start_matches([' ', '(', '-', '_'])).is_some_and(|rest| rest.is_empty() || rest.starts_with("track")),
        })
    });
}

/// How much a disc's sheet tells, if `name` is one: a `.cue` most.
fn sheet_rank(name: &str) -> Option<usize> {
    let lower = name.to_ascii_lowercase();
    [".mds", ".ccd", ".cue"].into_iter().position(|x| lower.ends_with(x))
}

/// Leaves out disc images with nothing to say so (`.bin`) that turn out to
/// be the disc of a sheet beside them, called something else. Not beside
/// the same game in a file of its own (`.chd`): a translation keeps the
/// serial.
fn without_named(entries: &mut Vec<Entry>) {
    use tessera_loader::disc::is_loose;
    let disc = |e: &Entry| {
        let serial = &e.id.as_ref()?.serial;
        (!serial.is_empty()).then(|| (folder_of(&e.location).to_string(), serial.clone()))
    };
    let sheets: HashSet<(String, String)> = entries.iter().filter(|e| sheet_rank(&e.name).is_some()).filter_map(disc).collect();
    entries.retain(|e| !is_loose(&e.name) || disc(e).is_none_or(|d| !sheets.contains(&d)));
}

/// Leaves out the discs of music that cartridges beside them play
/// ([`tessera_loader::load_beside`]): ones no console starts.
fn without_music(entries: &mut Vec<Entry>) {
    let is = |e: &Entry, kind| e.system.is_some_and(|s| s.kind == kind);
    let discs: HashSet<(String, String)> = entries
        .iter()
        .filter(|e| is(e, SystemKind::Megadrive))
        .flat_map(|e| tessera_loader::disc_names(&e.name).into_iter().map(|n| (folder_of(&e.location).to_string(), n.to_lowercase())))
        .collect();
    entries.retain(|e| {
        !is(e, SystemKind::SegaCd) || e.id.is_none() || !e.region().is_empty() || !discs.contains(&(folder_of(&e.location).to_string(), e.name.to_lowercase()))
    });
}

fn is_dat(name: &str) -> bool {
    name.to_ascii_lowercase().ends_with(".dat")
}

/// Every game the DATs list, by SHA-1: from the DAT files among the game
/// folders' `files` and in `dir`.
fn load_dats(
    folders: &dyn GameFolders,
    files: &[FoundFile],
    dir: Option<&Path>,
) -> HashMap<[u8; 20], String> {
    let start = Instant::now();
    let mut texts: Vec<(String, io::Result<Vec<u8>>)> = files
        .iter()
        .map(|f| (f.name.clone(), folders.read(&f.location)))
        .collect();
    if let Some(Ok(read)) = dir.map(std::fs::read_dir) {
        for entry in read.flatten() {
            let name = entry.file_name().to_string_lossy().into_owned();
            if is_dat(&name) {
                texts.push((name, std::fs::read(entry.path())));
            }
        }
    }
    let mut games = HashMap::new();
    for (name, data) in &texts {
        let listed = match data {
            Ok(data) => parse_dat(&String::from_utf8_lossy(data)),
            Err(e) => {
                log::warn!("cannot read the DAT {name}: {e}");
                continue;
            }
        };
        if listed.is_empty() {
            log::warn!("{name}: no games found; only Logiqx XML DATs (No-Intro's) are read");
        }
        games.extend(listed);
    }
    if !texts.is_empty() {
        log::info!(
            "library: {} games in {} DATs, read in {:.2}s",
            games.len(),
            texts.len(),
            start.elapsed().as_secs_f64()
        );
    }
    games
}

/// The games a Logiqx XML DAT lists (No-Intro's, Redump's): each ROM's
/// SHA-1 with its game's name.
fn parse_dat(text: &str) -> Vec<([u8; 20], String)> {
    let options = roxmltree::ParsingOptions {
        allow_dtd: true,
        ..Default::default()
    };
    let Ok(doc) = roxmltree::Document::parse_with_options(text, options) else {
        return Vec::new();
    };
    let mut games = Vec::new();
    for game in doc
        .descendants()
        .filter(|n| n.has_tag_name("game") || n.has_tag_name("machine"))
    {
        let Some(name) = game.attribute("name") else {
            continue;
        };
        for rom in game.children().filter(|n| n.has_tag_name("rom")) {
            if let Some(sha1) = rom.attribute("sha1").and_then(parse_sha1) {
                games.push((sha1, name.to_string()));
            }
        }
    }
    games
}

fn parse_sha1(hex: &str) -> Option<[u8; 20]> {
    if hex.len() != 40 {
        return None;
    }
    let mut digest = [0u8; 20];
    for (i, b) in digest.iter_mut().enumerate() {
        *b = u8::from_str_radix(hex.get(i * 2..i * 2 + 2)?, 16).ok()?;
    }
    Some(digest)
}

/// The games the last scan found (not every file: it's read at every
/// start): one `name\tfolder\tlocation\tsize\tmodified` line each. Names
/// with tabs or line breaks aren't listed by any platform.
fn save_list(path: &Path, files: &[FoundFile]) -> io::Result<()> {
    let mut text = String::new();
    for f in files.iter().filter(|f| probe((*f).clone()).is_some()) {
        let (size, modified) = (f.size.to_string(), f.modified.to_string());
        text.push_str(
            &[&f.name, &f.folder, &f.location, &size, &modified]
                .map(String::as_str)
                .join("\t"),
        );
        text.push('\n');
    }
    write(path, &text)
}

fn write(path: &Path, text: &str) -> io::Result<()> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    tessera_session::storage::write_atomic(path, text.as_bytes())
}

/// The first line of [`Paths::library_ids`]. Change it when what's kept
/// changes (a new field, a fix in identifying): every file is then read
/// again.
const IDS_VERSION: &str = "tessera library ids 10";
/// The same, but for the Neo Geo's games, which it took for nothing.
const IDS_VERSION_9: &str = "tessera library ids 9";
/// And Games Express's discs.
const IDS_VERSION_8: &str = "tessera library ids 8";
/// That too, and the TurboGrafx's archives of several copies.
const IDS_VERSION_7: &str = "tessera library ids 7";
/// 0.5.0's, the same but for the discs it had no system for.
const IDS_VERSION_0_5: &str = "tessera library ids 6";
/// 0.4.0's. Its lines are the same, and so is what's found in the games of
/// the systems it had ([`still_right`]).
const IDS_VERSION_0_4: &str = "tessera library ids 4";

/// Whether a file is still what 0.4.0 found it to be. One that was no game
/// may be a Genesis one, and a disc without a PlayStation's serial a Sega
/// CD's.
fn still_right(k: &Known) -> bool {
    k.game.as_ref().is_some_and(|(system, id)| match system.id {
        "gb" | "gbc" | "gba" | "nes" | "fds" | "snes" | "satellaview" => true,
        "psx" => !id.serial.is_empty(),
        _ => false,
    })
}

/// Whether a file is still what 0.5.0 found it to be: any game is, but for a
/// Sega CD's that says nothing of itself. That's music, or a PC Engine disc,
/// which starts with some.
fn still_right_0_5(k: &Known) -> bool {
    k.game.as_ref().is_some_and(|(system, id)| system.id != "segacd" || !id.region.is_empty() || !id.serial.is_empty())
}

/// A text field for a tab-separated line.
fn field(s: &str) -> String {
    s.replace(['\t', '\n', '\r'], "_")
}

/// [`IDS_VERSION`], then a line per file read:
/// `location size modified system crc32 sha1 file-name header-title dat-name
/// also serial region`, tab-separated. The system and `also` are ids
/// ([`GameSystem::id`]). The system is `-` for a file that isn't a game, and
/// the rest are empty; so is the DAT name when no DAT lists the game, `also`
/// when it's for one system only, the hashes for a disc, and the serial and
/// region for a cartridge.
fn save_ids(path: &Path, known: &HashMap<String, Known>) {
    let mut text = format!("{IDS_VERSION}\n");
    for (loc, k) in known {
        let rest = match &k.game {
            Some((system, id)) => {
                let sha1: String = id.sha1.iter().flatten().map(|b| format!("{b:02x}")).collect();
                format!(
                    "{}\t{}\t{sha1}\t{}\t{}\t{}\t{}\t{}\t{}",
                    system.id,
                    id.crc32.map_or(String::new(), |c| format!("{c:08x}")),
                    field(&id.file_name),
                    field(&id.header_title),
                    field(id.dat_name.as_deref().unwrap_or("")),
                    id.also.map_or("", |s| s.id),
                    field(&id.serial),
                    id.region,
                )
            }
            None => "-\t\t\t\t\t\t\t\t".to_string(),
        };
        text.push_str(&format!("{loc}\t{}\t{}\t{rest}\n", k.size, k.modified));
    }
    if let Err(e) = write(path, &text) {
        log::warn!("cannot save {}: {e}", path.display());
    }
}

fn load_ids(path: &Path) -> HashMap<String, Known> {
    let Ok(text) = std::fs::read_to_string(path) else {
        return HashMap::new();
    };
    let mut lines = text.lines();
    let keep: fn(&Known) -> bool = match lines.next() {
        Some(IDS_VERSION) => |_| true,
        Some(IDS_VERSION_9 | IDS_VERSION_8) => |k| k.game.is_some(),
        Some(IDS_VERSION_7) => |k| k.game.as_ref().is_some_and(|(system, _)| system.id != "pcengine"),
        Some(IDS_VERSION_0_5) => still_right_0_5,
        Some(IDS_VERSION_0_4) => still_right,
        // Another version: read everything again.
        _ => return HashMap::new(),
    };
    lines
        .filter_map(|line| {
            let f: Vec<&str> = line.split('\t').collect();
            let [
                loc,
                size,
                modified,
                system,
                crc32,
                sha1,
                file_name,
                title,
                dat_name,
                also,
                serial,
                region,
            ] = f[..]
            else {
                return None;
            };
            let game = if system == "-" {
                None
            } else {
                let id = Id {
                    crc32: if crc32.is_empty() { None } else { Some(u32::from_str_radix(crc32, 16).ok()?) },
                    sha1: if sha1.is_empty() { None } else { Some(parse_sha1(sha1)?) },
                    serial: serial.to_string(),
                    region: tessera_loader::disc::REGIONS.into_iter().find(|r| *r == region).unwrap_or(""),
                    file_name: file_name.to_string(),
                    header_title: title.to_string(),
                    dat_name: (!dat_name.is_empty()).then(|| dat_name.to_string()),
                    also: GameSystem::by_id(also),
                };
                Some((GameSystem::by_id(system)?, id))
            };
            let k = Known {
                size: size.parse().ok()?,
                modified: modified.parse().ok()?,
                game,
            };
            Some((loc.to_string(), k))
        })
        .filter(|(_, k)| keep(k))
        .collect()
}

/// The games the last scan found, as it left them; `None` if there's no
/// record of one. Shown at start while the folders are listed again: on
/// Android that takes seconds.
pub fn cached(paths: &Paths) -> Option<Vec<Entry>> {
    let files = load_list(&paths.library_cache)?;
    Some(known_games(files, &load_ids(&paths.library_ids)))
}

/// Whether the last scan got through every game it found, so that [`cached`]
/// says all there is to say of them.
pub fn all_read(paths: &Paths) -> bool {
    let known = load_ids(&paths.library_ids);
    load_list(&paths.library_cache).is_some_and(|files| {
        files.iter().all(|f| known.get(&f.location).is_some_and(|k| k.size == f.size && k.modified == f.modified))
    })
}

/// The games in `folders` as they are now, with what earlier reads of them
/// found. Nothing is read, and nothing is kept.
pub fn listed(folders: &dyn GameFolders, paths: &Paths) -> Vec<Entry> {
    known_games(folders.list(&mut |_| {}), &load_ids(&paths.library_ids))
}

/// What [`save_list`] kept; `None` if there's nothing.
fn load_list(path: &Path) -> Option<Vec<FoundFile>> {
    let text = std::fs::read_to_string(path).ok()?;
    let files = text
        .lines()
        .filter_map(|line| {
            let mut fields = line.split('\t');
            Some(FoundFile {
                name: fields.next()?.to_string(),
                folder: fields.next()?.to_string(),
                location: fields.next()?.to_string(),
                size: fields.next()?.parse().ok()?,
                modified: fields.next()?.parse().ok()?,
            })
        })
        .collect();
    Some(files)
}

/// The games among `files`, filled in from what reading them found before
/// where they haven't changed since (and without those that turned out
/// not to be games), sorted by title.
fn known_games(files: Vec<FoundFile>, known: &HashMap<String, Known>) -> Vec<Entry> {
    let mut entries = games(files);
    entries.retain_mut(|e| match known.get(&e.location) {
        Some(k) if k.size == e.size && k.modified == e.modified => apply(e, k),
        _ => true,
    });
    one_per_set(&mut entries);
    label(&mut entries);
    entries.sort_by_cached_key(|e| e.title.to_lowercase());
    entries
}

/// How far a scan is.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Progress {
    /// Listing the folders, with so many games found: 0 until it's known.
    Looking(usize),
    /// So many of the games not read before are read, of so many.
    Reading(usize, usize),
    Done,
}

/// How long a scan runs before it's worth telling the user: most find
/// nothing new and are over sooner.
const QUIET: Duration = Duration::from_secs(1);

/// A [`scan`] running on its own thread.
pub struct Scan {
    updates: mpsc::Receiver<(Vec<Entry>, bool)>,
    progress: Arc<Mutex<Progress>>,
    started: Instant,
    /// Where the games shown before it are.
    before: HashSet<String>,
}

impl Scan {
    /// Scan `folders`, keeping what it finds in `paths`. `shown` are the
    /// games already in the library.
    pub fn start(folders: Arc<dyn GameFolders>, paths: Paths, shown: &[Entry]) -> Self {
        let (tx, updates) = mpsc::channel();
        let progress = Arc::new(Mutex::new(Progress::Looking(0)));
        let shared = progress.clone();
        std::thread::Builder::new()
            .name("library scan".into())
            .spawn(move || {
                run(folders.as_ref(), Some(&paths), &|p| *shared.lock().unwrap() = p, &mut |entries, done| {
                    tx.send((entries, done)).is_ok()
                });
            })
            .expect("starting the library scan");
        let before = shown.iter().map(|e| e.location.clone()).collect();
        Self { updates, progress, started: Instant::now(), before }
    }

    /// Start over in other folders. What's new is still told from the games
    /// shown before this scan.
    pub fn restart(self, folders: Arc<dyn GameFolders>, paths: Paths) -> Self {
        Self { before: self.before, ..Self::start(folders, paths, &[]) }
    }

    /// What to tell the user of a scan that takes a while, and the share
    /// done where that's known.
    pub fn status(&self) -> Option<(String, Option<f32>)> {
        if self.started.elapsed() < QUIET {
            return None;
        }
        match *self.progress.lock().unwrap() {
            Progress::Looking(0) => Some(("Looking for games".into(), None)),
            Progress::Looking(n) => Some((format!("Looking for games · {n} found"), None)),
            Progress::Reading(n, of) => Some((format!("Reading games · {n} of {of}"), Some(n as f32 / of as f32))),
            Progress::Done => None,
        }
    }

    /// How many of `entries` weren't in the library before the scan.
    pub fn new_games(&self, entries: &[Entry]) -> usize {
        entries.iter().filter(|e| !self.before.contains(&e.location)).count()
    }

    /// The latest library the scan has sent since the last call, if any,
    /// and whether the scan is done. A scan that died is done.
    pub fn poll(&self) -> (Option<Vec<Entry>>, bool) {
        let mut latest = None;
        loop {
            match self.updates.try_recv() {
                Ok((entries, done)) => {
                    latest = Some(entries);
                    if done {
                        return (latest, true);
                    }
                }
                Err(mpsc::TryRecvError::Empty) => return (latest, false),
                Err(mpsc::TryRecvError::Disconnected) => return (latest, true),
            }
        }
    }
}

/// The folder firmware is in beside the systems' folders, as ES-DE's ROMs
/// folder has it ([`folder_key`]). No games are in it.
pub const FIRMWARE_FOLDER: &str = "bios";

/// Which folders an index's firmware files are in.
#[derive(Clone, Copy)]
enum FirmwareIn {
    /// A [`FIRMWARE_FOLDER`] in a game folder ([`GameFolders::list`]).
    GameFolders = 0,
    /// A folder picked for firmware ([`GameFolders::list_firmware`]).
    Picked = 1,
    /// One in the settings ([`GameFolders::list_firmware_by_path`]).
    ByPath = 2,
}

/// Where the firmware files are in folders no path reaches (Android's picked
/// folders), so a game starts with them from where they are. The scan keeps
/// it up to date, and it's kept in a file for the next start: listing a
/// large collection takes seconds.
pub struct FirmwareIndex {
    folders: Arc<dyn GameFolders>,
    cache: PathBuf,
    files: Mutex<[Vec<FoundFile>; 3]>,
}

impl std::fmt::Debug for FirmwareIndex {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "FirmwareIndex({})", self.cache.display())
    }
}

impl FirmwareIndex {
    /// The index of `folders`' firmware, as `cache` has it from last time.
    pub fn new(folders: Arc<dyn GameFolders>, cache: PathBuf) -> Self {
        let mut files = [const { Vec::new() }; 3];
        for line in std::fs::read_to_string(&cache).unwrap_or_default().lines() {
            let mut fields = line.split('\t');
            let file = (|| {
                let which: usize = fields.next()?.parse().ok()?;
                let (name, location) = (fields.next()?.to_string(), fields.next()?.to_string());
                let size = fields.next()?.parse().ok()?;
                Some((which, FoundFile { name, folder: FIRMWARE_FOLDER.into(), location, size, modified: 0 }))
            })();
            if let Some((which, file)) = file.filter(|(which, _)| *which < 3) {
                files[which].push(file);
            }
        }
        Self { folders, cache, files: Mutex::new(files) }
    }

    /// The index `paths` has, if it's one of these.
    fn of(paths: &Paths) -> Option<&Self> {
        paths.firmware.as_ref()?.as_any().downcast_ref()
    }

    /// The files now in one kind of folder.
    fn set(&self, which: FirmwareIn, mut found: Vec<FoundFile>) {
        // Tab and newline can't be in a name the listing gives.
        found.sort_by(|a, b| a.location.cmp(&b.location));
        let mut files = self.files.lock().unwrap();
        let same = |a: &FoundFile, b: &FoundFile| (&a.name, &a.location, a.size) == (&b.name, &b.location, b.size);
        let old = &files[which as usize];
        if old.len() == found.len() && old.iter().zip(&found).all(|(a, b)| same(a, b)) {
            return;
        }
        files[which as usize] = found;
        let mut text = String::new();
        for (which, list) in files.iter().enumerate() {
            for f in list {
                text += &format!("{which}\t{}\t{}\t{}\n", f.name, f.location, f.size);
            }
        }
        let kept = self.cache.parent().map_or(Ok(()), std::fs::create_dir_all).and_then(|()| tessera_session::storage::write_atomic(&self.cache, text.as_bytes()));
        if let Err(e) = kept {
            log::warn!("cannot keep the firmware list in {}: {e}", self.cache.display());
        }
    }
}

impl FirmwareSource for FirmwareIndex {
    fn find(&self, name: &str) -> Vec<FirmwareFile> {
        let files = self.files.lock().unwrap();
        // A folder picked for firmware before one that happens to be in
        // a game folder.
        [FirmwareIn::Picked, FirmwareIn::ByPath, FirmwareIn::GameFolders]
            .into_iter()
            .flat_map(|which| &files[which as usize])
            .filter(|f| f.name.eq_ignore_ascii_case(name))
            .map(|f| FirmwareFile { shown: shown_location(&f.location), location: f.location.clone(), size: f.size })
            .collect()
    }

    fn read(&self, file: &FirmwareFile) -> io::Result<Vec<u8>> {
        self.folders.read(&file.location)
    }

    fn as_any(&self) -> &dyn std::any::Any {
        self
    }
}

/// A file's location as people know the place. A document's address
/// (`content://…/document/1234-ABCD%3ABIOS%2Fgb%2Fdmg_boot.bin`) is
/// `SD card/BIOS/gb/dmg_boot.bin`; a path is itself.
fn shown_location(location: &str) -> String {
    let Some(id) = location.strip_prefix("content://").and_then(|l| l.rsplit('/').next()) else {
        return location.to_string();
    };
    let mut bytes = Vec::new();
    let mut rest = id.as_bytes();
    while let [first, tail @ ..] = rest {
        let hex = (*first == b'%').then(|| tail.get(..2)).flatten().and_then(|h| u8::from_str_radix(std::str::from_utf8(h).ok()?, 16).ok());
        match hex {
            Some(byte) => {
                bytes.push(byte);
                rest = &tail[2..];
            }
            None => {
                bytes.push(*first);
                rest = tail;
            }
        }
    }
    let id = String::from_utf8_lossy(&bytes).into_owned();
    match id.split_once(':') {
        Some(("primary", path)) => format!("Internal storage/{path}"),
        Some((_, path)) => format!("SD card/{path}"),
        None => id,
    }
}

/// The folder names of the systems Tessera runs, as [`folder_key`] has them.
pub fn system_folders() -> impl Iterator<Item = &'static str> {
    tessera_loader::SYSTEMS.into_iter().flat_map(|s| s.folders).copied()
}

/// Whether a folder holds another system's games, which a listing doesn't
/// go into: an ES-DE `ROMs` folder has dozens, some with tens of thousands
/// of files. Folders with other names (`Nintendo`, `Homebrew`) are
/// searched.
pub fn skipped_folder(folder: &str) -> bool {
    let key = folder_key(folder);
    // Its own saves (`tessera_folder`): writing one isn't a change to the games.
    key == "tessera" || (GameSystem::by_folder(&key).is_none() && OTHER_SYSTEMS.binary_search(&key.as_str()).is_ok())
}

/// Folder names of systems Tessera doesn't run, as [`folder_key`] has them,
/// sorted: ES-DE's system folders (which RetroArch and Batocera mostly
/// share), and a few No-Intro and spelled-out names. Not `sgb`: Super Game
/// Boy folders hold Game Boy games.
pub const OTHER_SYSTEMS: &[&str] = &[
    "3do", "3ds", "adam", "adventurevision", "advision", "amiga", "amiga1200", "amiga600",
    "amigacd32", "amstradcpc", "android", "apple2", "apple2gs", "applepippin", "arcade",
    "arcadia", "archimedes", "arduboy", "astrocde", "atari2600", "atari5200", "atari7800",
    "atari800", "atarijaguar", "atarijaguarcd", "atarilynx", "atarist", "atarixe",
    "atomiswave", "bbcmicro", "c64", "cdimono1", "cdtv", "channelf", "coco", "colecovision",
    "cps", "cps1", "cps2", "cps3", "daphne", "dos", "dragon32", "dreamcast", "easyrpg",
    "electron", "fba", "fbneo", "fm7", "fmtowns", "gameandwatch", "gamecom",
    "gamecube", "gc", "gmaster", "gx4000", "intellivision",
    "j2me", "jaguar", "laserdisc", "lynx", "macintosh", "mame",
    "megaduck", "model2", "model3", "msx", "msx1", "msx2", "msxturbor",
    "multivision", "n3ds", "n64", "n64dd", "naomi", "naomi2", "nds",
    "ngage", "ngp", "ngpc", "odyssey2", "openbor", "oric", "pc", "pc88", "pc98",
    "pcfx", "pico8", "plus4", "pokemini", "ports", "ps2", "ps3",
    "ps4", "psp", "psvita", "pv1000", "samcoupe", "saturn", "scummvm",
    "scv", "solarus", "spectravideo", "stv",
    "sufami", "supervision", "switch", "ti99", "tic80",
    "trs80", "uzebox", "vectrex", "vic20", "videopac", "virtualboy", "vsmile", "wasm4",
    "wii", "wiiu", "wonderswan", "wonderswancolor", "x1", "x68000", "xbox", "xbox360",
    "zmachine", "zx81", "zxspectrum",
];

/// An entry for `file` if it looks like a game. A zip or 7z counts when it's
/// directly in a game folder or in a folder named for a system Tessera runs
/// (`gb`, `Game Boy`); elsewhere it's another system's (an ES-DE `ROMs`
/// folder holds dozens). What's inside is checked when it's opened. So is a
/// file that's a disc image or anything else (`.bin`), in the folder of a
/// system with discs, if it's larger than a BIOS.
fn probe(file: FoundFile) -> Option<Entry> {
    if folder_key(&file.folder) == FIRMWARE_FOLDER {
        return None;
    }
    let folder = GameSystem::by_folder(&file.folder);
    let system = match SystemKind::from_file_name(&file.name) {
        // Its folder says which of the systems it could be for, until
        // it's read: a disc image's name doesn't.
        Some(kind) => Some(folder.filter(|s| s.kind == kind || (s.kind.uses_discs() && kind.uses_discs())).unwrap_or_else(|| kind.main_system())),
        None if tessera_loader::disc::is_loose(&file.name) => Some(folder.filter(|s| {
            // Or a cartridge under a name that says nothing, in the folder
            // of a system that has those.
            let ext = Path::new(&file.name).extension().and_then(|x| x.to_str()).unwrap_or_default().to_ascii_lowercase();
            (s.kind.uses_discs() && file.size > 512 * 1024) || (s.kind.nameless_extensions().contains(&ext.as_str()) && file.size <= tessera_loader::MAX_NAMELESS_BYTES)
        })?),
        None if !tessera_loader::is_archive(&file.name) => return None,
        None if folder.is_none() && !file.folder.is_empty() => return None,
        None => folder,
    };
    Some(Entry {
        title: file_title(&file.name)?,
        system,
        name: file.name,
        location: file.location,
        size: file.size,
        modified: file.modified,
        id: None,
        kind: Kind::default(),
        label: String::new(),
    })
}

/// A title from a file name: `Tetris (World).gb` → `Tetris`.
pub(crate) fn file_title(name: &str) -> Option<String> {
    Some(clean_title(Path::new(tessera_loader::disc::unpacked_name(name)).file_stem()?.to_str()?))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_0_4_0_read_is_kept_where_it_still_holds() {
        let path = std::env::temp_dir().join(format!("tessera-ids-{}", std::process::id()));
        let lines = "/a.gb\t1\t2\tgb\t0000000a\t\ta.gb\tA\t\tgbc\t\t\n\
                     /b.chd\t1\t2\tpsx\t\t\tb.chd\t\t\t\tSLUS-00001\tUSA\n\
                     /c.chd\t1\t2\tpsx\t\t\tc.chd\t\t\t\t\t\n\
                     /e.chd\t1\t2\tsegacd\t\t\te.chd\t\t\t\tT-1\tUSA\n\
                     /f.chd\t1\t2\tsegacd\t\t\tf.chd\t\t\t\t\t\n\
                     /d.zip\t1\t2\t-\t\t\t\t\t\t\t\t\n";
        let loaded = |version: &str| {
            std::fs::write(&path, format!("{version}\n{lines}")).unwrap();
            let mut all: Vec<String> = load_ids(&path).into_keys().collect();
            all.sort();
            all
        };
        assert_eq!(loaded(IDS_VERSION).len(), 6);
        assert_eq!(loaded(IDS_VERSION_0_4), ["/a.gb", "/b.chd"]);
        assert_eq!(loaded(IDS_VERSION_0_5), ["/a.gb", "/b.chd", "/c.chd", "/e.chd"]);
        assert_eq!(loaded("tessera library ids 5").len(), 0);
        std::fs::remove_file(&path).unwrap();
    }

    #[test]
    fn a_bin_is_a_game_where_its_folder_says_so() {
        let system = |folder: &str, name: &str, size: u64| {
            let file = FoundFile { name: name.into(), folder: folder.into(), location: format!("/r/{folder}/{name}"), size, modified: 1 };
            probe(file).map(|e| e.system.map(|s| s.id))
        };
        // A Genesis cartridge is often a `.bin`, of any size up to a cartridge's.
        assert_eq!(system("genesis", "Game (USA).bin", 0x8_0000), Some(Some("megadrive")));
        assert_eq!(system("Sega 32X", "Game (USA).zip", 0x8_0000), Some(Some("sega32x")));
        assert_eq!(system("roms", "Game (USA).32x", 0x8_0000), Some(Some("sega32x")));
        assert_eq!(system("megadrive", "Game (USA).md", 0x8_0000), Some(Some("megadrive")));
        assert_eq!(system("genesis", "Track 1.bin", 700 << 20), None);
        // A disc's track is one only in a disc system's folder, and a
        // `.bin` anywhere else is nobody's.
        assert_eq!(system("psx", "Game (USA).bin", 700 << 20), Some(Some("psx")));
        assert_eq!(system("psx", "scph5501.bin", 0x8_0000), None);
        assert_eq!(system("segacd", "bios_CD_U.bin", 0x2_0000), None);
        // Nor does a disc image's name say whose disc it is.
        assert_eq!(system("segacd", "Game (USA).chd", 1), Some(Some("segacd")));
        assert_eq!(system("Sega - Mega-CD - Sega CD", "Game (USA).m3u", 1), Some(Some("segacd")));
        assert_eq!(system("roms", "Game (USA).chd", 1), Some(Some("psx")));
        assert_eq!(system("gb", "Game (USA).bin", 0x8_0000), None);
    }

    #[test]
    fn a_game_on_several_discs_shows_once() {
        let file = |location: &str| FoundFile {
            name: location.rsplit('/').next().unwrap().into(),
            folder: "psx".into(),
            location: location.into(),
            size: 1,
            modified: 1,
        };
        let titles = |locations: &[&str]| {
            let mut e = games(locations.iter().map(|l| file(l)).collect());
            one_per_set(&mut e);
            let mut t: Vec<String> = e.into_iter().map(|e| format!("{} {}", e.title, e.name)).collect();
            t.sort();
            t
        };
        assert_eq!(
            titles(&["/r/psx/FF7 (USA) (Disc 2).chd", "/r/psx/FF7 (USA) (Disc 1).chd", "/r/psx/FF7 (USA) (Disc 3).chd", "/r/psx/Blade (USA).chd"]),
            ["Blade Blade (USA).chd", "FF7 FF7 (USA) (Disc 1).chd"]
        );
        // A playlist hides its discs, beside it or in a folder below.
        assert_eq!(
            titles(&["/r/psx/FF7 (USA).m3u", "/r/psx/FF7/FF7 (USA) (Disc 1).chd", "/r/psx/FF7/FF7 (USA) (Disc 2).chd"]),
            ["FF7 FF7 (USA).m3u"]
        );
        // A lone disc keeps its number.
        assert_eq!(titles(&["/r/psx/Game (Disc 2).chd"]), ["Game (Disc 2) Game (Disc 2).chd"]);
    }

    #[test]
    fn a_cue_sheets_file_is_found_beside_it() {
        assert_eq!(beside("/roms/psx/Game.cue", "Game (Track 1).bin"), "/roms/psx/Game (Track 1).bin");
        // Android's document URIs: the name encoded as Uri.encode does.
        let uri = "content://x/tree/primary%3AROMs/document/primary%3AROMs%2Fpsx%2FGame.cue";
        assert_eq!(beside(uri, "Game (Track 1).bin"), "content://x/tree/primary%3AROMs/document/primary%3AROMs%2Fpsx%2FGame%20(Track%201).bin");
    }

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
            // Zips hold a game, as the scan looks inside them.
            let data = if f.ends_with(".zip") {
                zipped(&[("game.gb", &[])])
            } else {
                Vec::new()
            };
            std::fs::write(path, data).unwrap();
        }
    }

    fn zipped(files: &[(&str, &[u8])]) -> Vec<u8> {
        use std::io::Write;
        let mut zip = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
        for (name, data) in files {
            zip.start_file(*name, zip::write::SimpleFileOptions::default())
                .unwrap();
            zip.write_all(data).unwrap();
        }
        zip.finish().unwrap().into_inner()
    }

    fn titles(folders: &dyn GameFolders) -> Vec<String> {
        scan(folders).into_iter().map(|e| e.title).collect()
    }

    #[test]
    fn titles_lose_tags() {
        assert_eq!(clean_title("Aladdin (U) [S][!]"), "Aladdin");
        assert_eq!(clean_title("libbet"), "libbet");
        assert_eq!(clean_title("Final Fantasy VII (USA) (Disc 2)"), "Final Fantasy VII (Disc 2)");
        assert_eq!(clean_title("Discworld (Europe) (En,Fr,De)"), "Discworld");
        assert_eq!(clean_title("[BIOS]"), "[BIOS]");
    }

    #[test]
    fn only_games_are_listed_down_to_two_levels_and_two_more_in_a_systems() {
        let dir = temp_dir("list");
        make(
            &dir,
            &[
                "b game (U).gb",
                "a game.zip",
                "notes.txt",
                "gb/c game.gb",
                "gb/hacks/d game.gb",
                "gb/hacks/deeper/e game.gb",
                "gb/hacks/deeper/still/too deep.gb",
                "Nintendo/deeper/still/too deep.gb",
                "bios/gb_bios.gb",
                ".hidden/hidden.gb",
            ],
        );
        let found = titles(&DirFolders::new(vec![dir.clone()]));
        std::fs::remove_dir_all(&dir).unwrap();
        assert_eq!(found, ["a game", "b game", "c game", "d game", "e game"]);
    }

    #[test]
    fn zips_count_only_in_game_boy_or_top_folders() {
        let dir = temp_dir("zips");
        make(
            &dir,
            &[
                "top.zip",
                "gb/a.zip",
                "gb/hacks/c.zip",
                "sgb/d.zip",
                "Homebrew/whose.zip",
                "Nintendo - Game Boy Color/b.zip",
                "saturn/not mine.zip",
                "arcade/neogeo.zip",
            ],
        );
        let entries = scan(&DirFolders::new(vec![dir.clone()]));
        std::fs::remove_dir_all(&dir).unwrap();
        let found: Vec<(&str, &str)> = entries
            .iter()
            .map(|e| (e.title.as_str(), e.system_name()))
            .collect();
        assert_eq!(
            found,
            [("a", "Game Boy"), ("b", "Game Boy"), ("c", "Game Boy"), ("d", "Game Boy"), ("top", "Game Boy")]
        );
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
            &["roms/gb/game.gb", "roms/gb/other.zip", "roms/saturn/no.zip"],
        );
        let cache = Paths::new(&dir.join("config"), &dir.join("data"));
        assert!(cached(&cache).is_none() && !all_read(&cache));
        let folders = Arc::new(DirFolders::new(vec![dir.join("roms")]));
        let scan = Scan::start(folders, cache.clone(), &[]);
        let mut entries = Vec::new();
        loop {
            let (update, done) = scan.poll();
            if let Some(update) = update {
                entries = update;
            }
            if done {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        let kept = cached(&cache).unwrap();
        assert!(all_read(&cache));
        // As when it's stopped before it has read them.
        std::fs::remove_file(&cache.library_ids).unwrap();
        assert!(!all_read(&cache));
        std::fs::remove_dir_all(&dir).unwrap();
        let titles = |e: &[Entry]| e.iter().map(|e| e.title.clone()).collect::<Vec<_>>();
        assert_eq!(titles(&entries), ["game", "other"]);
        // Nothing to say of one so short, but both games are new, and stay
        // so when it starts over.
        assert_eq!((scan.status(), scan.new_games(&entries)), (None, 2));
        let none = || Arc::new(DirFolders::new(Vec::new()));
        let again = Scan::start(none(), cache.clone(), &entries[..1]).restart(none(), cache.clone());
        assert_eq!(again.new_games(&entries), 1);
        assert_eq!(titles(&kept), titles(&entries));
        assert_eq!(kept[1].system_name(), "Game Boy");
    }

    #[test]
    fn changes_are_noticed() {
        let dir = temp_dir("watch");
        std::fs::create_dir_all(dir.join("gb")).unwrap();
        let later = dir.join("later");
        let folders =
            DirFolders::watched_every(vec![dir.clone(), later.clone()], Duration::from_millis(10));
        assert!(folders.changed(), "never listed");
        folders.list(&mut |_| {});
        assert!(!folders.changed());

        // Modification times can be coarse: repeat the change until it shows.
        let noticed = |change: &dyn Fn(u32)| {
            for i in 0..40 {
                change(i);
                if folders.changed() {
                    folders.list(&mut |_| {});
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

        // Left as they are, they aren't watched until they're listed.
        folders.leave();
        for i in 100..110 {
            add_game(i);
            std::thread::sleep(Duration::from_millis(20));
        }
        assert!(!folders.changed());
        folders.list(&mut |_| {});
        assert!(noticed(&|i| add_game(200 + i)), "watched again");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// A PlayStation disc's data track as 2,048-byte sectors: the license,
    /// the volume descriptor, the root folder and SYSTEM.CNF.
    fn playstation_track(serial_file: &str) -> Vec<u8> {
        let mut s = vec![vec![0u8; 2048]; 32];
        let license = b"          Licensed  by          Sony Computer Entertainment Euro pe   ";
        s[4][..license.len()].copy_from_slice(license);
        s[16][..6].copy_from_slice(b"\x01CD001");
        s[16][158..162].copy_from_slice(&22u32.to_le_bytes());
        s[16][166..170].copy_from_slice(&2048u32.to_le_bytes());
        let cnf = format!("BOOT = cdrom:\\{serial_file};1\r\nTCB = 4\r\n");
        let name = b"SYSTEM.CNF;1";
        let r = &mut s[22][..46];
        r[0] = 46;
        r[2..6].copy_from_slice(&23u32.to_le_bytes());
        r[10..14].copy_from_slice(&(cnf.len() as u32).to_le_bytes());
        r[32] = name.len() as u8;
        r[33..45].copy_from_slice(name);
        s[23][..cnf.len()].copy_from_slice(cnf.as_bytes());
        s.concat()
    }

    /// Folders that count the bytes read from the files they open.
    struct Sipping(DirFolders, Arc<AtomicUsize>);

    impl GameFolders for Sipping {
        fn list(&self, progress: &mut dyn FnMut(&[FoundFile])) -> Vec<FoundFile> {
            self.0.list(progress)
        }
        fn read(&self, _: &str) -> io::Result<Vec<u8>> {
            panic!("read whole")
        }
        fn open(&self, location: &str) -> io::Result<Box<dyn ReadSeek>> {
            Ok(Box::new(Counted { file: self.0.open(location)?, bytes: self.1.clone() }))
        }
        fn changed(&self) -> bool {
            self.0.changed()
        }
        fn folder_count(&self) -> usize {
            self.0.folder_count()
        }
    }

    #[test]
    fn discs_show_with_their_region_without_being_read_whole() {
        let dir = temp_dir("discs");
        let psx = dir.join("roms/psx");
        std::fs::create_dir_all(&psx).unwrap();
        // Redump's way: a file for each track, the sheet naming them.
        std::fs::write(
            psx.join("Game (Europe).cue"),
            "FILE \"Game (Europe) (Track 1).bin\" BINARY\n  TRACK 01 MODE1/2048\n    INDEX 01 00:00:00\n\
             FILE \"Game (Europe) (Track 2).bin\" BINARY\n  TRACK 02 AUDIO\n    INDEX 00 00:00:00\n    INDEX 01 00:02:00\n",
        )
        .unwrap();
        std::fs::write(psx.join("Game (Europe) (Track 1).bin"), playstation_track("SCES_003.44")).unwrap();
        // Two seconds of gap and ten of sound.
        std::fs::write(psx.join("Game (Europe) (Track 2).bin"), vec![1u8; 12 * 75 * 2352]).unwrap();
        // A sheet whose file isn't there, and a disc that isn't a game's.
        std::fs::write(psx.join("Lost (USA).cue"), "FILE \"Lost.bin\" BINARY\nTRACK 01 MODE2/2352\nINDEX 01 00:00:00\n").unwrap();
        std::fs::write(psx.join("Photos.cue"), "FILE \"Photos.iso\" BINARY\nTRACK 01 MODE1/2048\nINDEX 01 00:00:00\n").unwrap();
        std::fs::write(psx.join("Photos.iso"), vec![0u8; 40 * 2048]).unwrap();

        let bytes = Arc::new(AtomicUsize::new(0));
        let folders = Sipping(DirFolders::new(vec![dir.join("roms")]), bytes.clone());
        let entries = scan(&folders);
        let found: Vec<_> = entries.iter().map(|e| (e.title.as_str(), e.system_name(), e.region())).collect();
        // The .bin files aren't games of their own; the sheet that can't be
        // read stays as listed, for the next scan.
        assert_eq!(found, [("Game", "PlayStation", "Europe"), ("Lost", "PlayStation", "")]);
        let id = entries[0].id.as_ref().unwrap();
        assert_eq!((id.serial.as_str(), id.crc32, id.sha1), ("SCES-00344", None, None));
        // A few sectors and the sheets, of over 2 MB.
        assert!(bytes.load(Ordering::Relaxed) < 200_000, "{} bytes read", bytes.load(Ordering::Relaxed));

        // Kept between runs.
        let cache = Paths::new(&dir.join("config"), &dir.join("data"));
        run(&folders, Some(&cache), &|_| {}, &mut |_, _| true);
        let known = load_ids(&cache.library_ids);
        let kept = known.values().find_map(|k| k.game.as_ref()).unwrap();
        assert_eq!((kept.0.id, &kept.1), ("psx", id));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_files_title_leaves_out_its_tags_and_extensions() {
        for (name, title) in [
            ("Tetris (World).gb", "Tetris"),
            ("Psp Disc [SCUS-94301].pbp", "Psp Disc"),
            ("Packed Disc (USA).bin.ecm", "Packed Disc"),
            ("Final Fantasy VII (USA) (Disc 2).chd", "Final Fantasy VII (Disc 2)"),
        ] {
            assert_eq!(file_title(name).as_deref(), Some(title));
        }
    }

    #[test]
    fn a_discs_own_files_are_not_games_beside_it() {
        let shown = |locations: &[&str]| {
            let file = |l: &&str| FoundFile {
                name: l.rsplit('/').next().unwrap().into(),
                folder: l.split('/').nth(2).unwrap().into(),
                location: l.to_string(),
                size: if l.contains("scph") { 512 * 1024 } else { 1 << 20 },
                modified: 1,
            };
            let mut names: Vec<String> = games(locations.iter().map(file).collect()).into_iter().map(|e| e.name).collect();
            names.sort();
            names
        };
        assert_eq!(shown(&["/r/psx/A.cue", "/r/psx/A.bin", "/r/psx/A (Track 1).bin", "/r/psx/A 2.bin", "/r/psx/A2.bin"]), ["A 2.bin", "A.cue", "A2.bin"]);
        assert_eq!(shown(&["/r/psx/B.ccd", "/r/psx/B.img", "/r/psx/B.sub", "/r/psx/C.mds", "/r/psx/C.mdf"]), ["B.ccd", "C.mds"]);
        assert_eq!(shown(&["/r/psx/P.cue", "/r/psx/P.bin.ecm"]), ["P.cue"]);
        assert_eq!(shown(&["/r/psx/D.ccd", "/r/psx/D.img", "/r/psx/D.cue"]), ["D.cue"]);
        // On their own: only a disc's first track, and no BIOS.
        assert_eq!(shown(&["/r/psx/E (Track 1).bin", "/r/psx/E (Track 2).bin", "/r/psx/F/F.iso", "/r/psx/G.bin.ecm", "/r/psx/scph5501.bin"]), ["E (Track 1).bin", "F.iso", "G.bin.ecm"]);
        // Elsewhere a .bin is anything.
        assert!(shown(&["/r/gb/H.bin", "/r/stuff/I.iso"]).is_empty());
    }

    #[test]
    fn a_loose_image_hides_only_beside_a_sheet_for_its_disc() {
        let dir = temp_dir("loose");
        let track = playstation_track("SLUS_005.94");
        let mut image = track.clone();
        image.resize(600 * 1024, 0);
        let sheet = |file: &str| format!("FILE \"{file}\" BINARY\nTRACK 01 MODE1/2048\nINDEX 01 00:00:00\n").into_bytes();
        let write = |name: &str, data: &[u8]| {
            let path = dir.join("roms").join(name);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, data).unwrap();
        };
        // Named by the sheet, but not like it.
        write("psx/a/Game.cue", &sheet("image.bin"));
        write("psx/a/image.bin", &image);
        // The game packed in one file, and its translation.
        let mut beside = |_: &str| -> io::Result<Box<dyn tessera_loader::ReadSeek>> { Ok(Box::new(io::Cursor::new(track.clone()))) };
        let d = tessera_loader::disc::open("x.cue", Box::new(io::Cursor::new(sheet("x.bin"))), &mut beside).unwrap();
        let mut packed = Vec::new();
        tessera_loader::disc::pbp::pack::write("Whole", &mut [d], &mut io::Cursor::new(&mut packed)).unwrap();
        write("psx/b/Whole.pbp", &packed);
        write("psx/b/Translated.iso", &image);
        let mut names: Vec<String> = scan(&DirFolders::new(vec![dir.join("roms")])).into_iter().map(|e| e.name).collect();
        names.sort();
        assert_eq!(names, ["Game.cue", "Translated.iso", "Whole.pbp"]);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn discs_all_named_eboot_show_by_the_title_inside() {
        use tessera_loader::{ReadSeek, disc};
        let dir = temp_dir("eboot");
        let psx = dir.join("roms/psx");
        let sheet = b"FILE \"x.bin\" BINARY\nTRACK 01 MODE1/2048\nINDEX 01 00:00:00\n".to_vec();
        for (folder, title, serial) in [("a", "First Game", "SCES_003.44"), ("b", "Second Game", "SLUS_005.94")] {
            let track = playstation_track(serial);
            let mut beside = |_: &str| -> io::Result<Box<dyn ReadSeek>> { Ok(Box::new(io::Cursor::new(track.clone()))) };
            let d = disc::open("x.cue", Box::new(io::Cursor::new(sheet.clone())), &mut beside).unwrap();
            std::fs::create_dir_all(psx.join(folder)).unwrap();
            let mut out = std::fs::File::create(psx.join(folder).join("EBOOT.PBP")).unwrap();
            disc::pbp::pack::write(title, &mut [d], &mut out).unwrap();
        }
        let entries = scan(&DirFolders::new(vec![dir.join("roms")]));
        let found: Vec<_> = entries.iter().map(|e| (e.title.as_str(), e.id.as_ref().unwrap().file_name.as_str())).collect();
        assert_eq!(found, [("First Game", "First Game [SCES-00344].pbp"), ("Second Game", "Second Game [SLUS-00594].pbp")]);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn other_systems_are_sorted_keys_and_not_ours() {
        assert!(OTHER_SYSTEMS.windows(2).all(|w| w[0] < w[1]), "sorted, once each");
        for key in OTHER_SYSTEMS {
            assert_eq!(folder_key(key), *key);
            assert!(GameSystem::by_folder(key).is_none(), "{key} is ours");
        }
    }

    #[test]
    fn other_systems_folders_are_skipped() {
        for name in ["saturn", "ZX Spectrum", "ColecoVision", "PS2"] {
            assert!(skipped_folder(name), "{name}");
        }
        for name in ["gb", "gbc", "Game Boy", "sgb", "PSX", "nes", "famicom", "sg-1000", "gamegear", "Nintendo", "Homebrew", "roms"] {
            assert!(!skipped_folder(name), "{name}");
        }
    }

    #[test]
    fn a_listing_skips_other_systems_and_the_cache_keeps_games() {
        let dir = temp_dir("skip");
        make(
            &dir,
            &["roms/gb/a.gb", "roms/saturn/b.gb", "roms/Game Boy/c.zip", "roms/gb/notes.txt"],
        );
        let folders = DirFolders::new(vec![dir.join("roms")]);
        let mut names: Vec<String> = folders
            .list(&mut |_| {})
            .into_iter()
            .map(|f| f.name)
            .collect();
        names.sort();
        assert_eq!(names, ["a.gb", "c.zip", "notes.txt"]);

        let cache = Paths::new(&dir.join("config"), &dir.join("data"));
        run(&folders, Some(&cache), &|_| {}, &mut |_, _| true);
        let mut kept: Vec<String> = load_list(&cache.library_cache)
            .unwrap()
            .into_iter()
            .map(|f| f.name)
            .collect();
        kept.sort();
        std::fs::remove_dir_all(&dir).unwrap();
        assert_eq!(kept, ["a.gb", "c.zip"]);
    }

    /// [`DirFolders`], counting the files read.
    struct Counting(DirFolders, std::sync::atomic::AtomicUsize);

    impl GameFolders for Counting {
        fn list(&self, progress: &mut dyn FnMut(&[FoundFile])) -> Vec<FoundFile> {
            self.0.list(progress)
        }
        fn read(&self, location: &str) -> io::Result<Vec<u8>> {
            self.1.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            self.0.read(location)
        }
        fn changed(&self) -> bool {
            self.0.changed()
        }
        fn folder_count(&self) -> usize {
            self.0.folder_count()
        }
    }

    fn reads(folders: &Counting) -> usize {
        folders.1.swap(0, std::sync::atomic::Ordering::Relaxed)
    }

    #[test]
    fn a_firmware_folder_is_looked_through_before_the_games_are_read() {
        /// Says on reading a game whether the firmware was listed by then.
        struct Picked(DirFolders, AtomicBool, Mutex<Vec<bool>>);
        impl GameFolders for Picked {
            fn list(&self, progress: &mut dyn FnMut(&[FoundFile])) -> Vec<FoundFile> {
                self.0.list(progress)
            }
            fn list_firmware(&self) -> Option<Vec<FoundFile>> {
                (!self.1.swap(true, Ordering::Relaxed)).then(|| {
                    let name = "bios_CD_U.bin".to_string();
                    vec![FoundFile { location: format!("/BIOS/{name}"), name, folder: FIRMWARE_FOLDER.into(), size: 1, modified: 0 }]
                })
            }
            fn read(&self, location: &str) -> io::Result<Vec<u8>> {
                self.2.lock().unwrap().push(self.1.load(Ordering::Relaxed));
                self.0.read(location)
            }
            fn changed(&self) -> bool {
                false
            }
            fn folder_count(&self) -> usize {
                1
            }
        }
        let dir = temp_dir("firmware-first");
        make(&dir, &["roms/gb/a.gb"]);
        let folders = Arc::new(Picked(DirFolders::new(vec![dir.join("roms")]), AtomicBool::new(false), Mutex::default()));
        let mut paths = Paths::new(&dir.join("config"), &dir.join("data"));
        paths.firmware = Some(Arc::new(FirmwareIndex::new(folders.clone(), dir.join("firmware.tsv"))));
        run(folders.as_ref(), Some(&paths), &|_| {}, &mut |_, _| true);
        assert_eq!(*folders.2.lock().unwrap(), [true]);
        assert_eq!(paths.firmware.unwrap().find("bios_CD_U.bin").len(), 1);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn folders_the_settings_name_are_read_along_with_the_picked_ones() {
        struct Picked(DirFolders);
        impl GameFolders for Picked {
            fn list(&self, progress: &mut dyn FnMut(&[FoundFile])) -> Vec<FoundFile> {
                self.0.list(progress)
            }
            fn read(&self, location: &str) -> io::Result<Vec<u8>> {
                self.0.read(location)
            }
            fn open(&self, location: &str) -> io::Result<Box<dyn ReadSeek>> {
                self.0.open(location)
            }
            fn changed(&self) -> bool {
                self.0.changed()
            }
            fn folder_count(&self) -> usize {
                self.0.folder_count()
            }
            fn picked(&self) -> Vec<(PathBuf, bool)> {
                self.0.paths().into_iter().map(|p| (p, false)).collect()
            }
        }
        let dir = temp_dir("picked-and-paths");
        make(&dir, &["a/gb/one.gb", "b/gb/two.gb", "BIOS/gb/cgb_boot.bin"]);
        let at = |p: &str| dir.join(p);
        let picked = Arc::new(Picked(DirFolders::new(vec![at("a")])));
        // `a/gb` is in a picked folder; the BIOS folder in no picked one for BIOS.
        let folders = Arc::new(PickedAndPaths::new(picked, &[at("a/gb"), at("b")], &[at("BIOS"), at("gone")]));
        assert_eq!(folders.folder_count(), 2);
        let mut paths = Paths::new(&at("config"), &at("data"));
        paths.firmware = Some(Arc::new(FirmwareIndex::new(folders.clone(), at("firmware.tsv"))));
        paths.bios_listed = true;
        let mut names = Vec::new();
        run(folders.as_ref(), Some(&paths), &|_| {}, &mut |entries, _| {
            names = entries.into_iter().map(|e| e.title).collect();
            true
        });
        assert_eq!(names, ["one", "two"]);
        assert_eq!(paths.firmware.unwrap().find("CGB_BOOT.BIN").len(), 1);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_playlist_hides_the_discs_it_lists_whatever_they_are_called() {
        let dir = temp_dir("playlists");
        make(&dir, &["segacd/Loose A.cue", "segacd/Loose A.bin", "segacd/Loose B.cue", "segacd/Loose B.bin", "segacd/Show CD 1.chd", "segacd/Show CD 2.chd", "segacd/Trap (USA) (Disc 1).chd"]);
        std::fs::write(dir.join("segacd/Show (Prototype).m3u"), "Show CD 1.chd\nshow cd 2.chd").unwrap();
        std::fs::write(dir.join("segacd/Loose.m3u"), "Loose A.cue\nLoose B.cue\n").unwrap();
        // Its second disc is missing, so the first is still a game.
        std::fs::write(dir.join("segacd/Trap (NA).m3u"), "Trap (USA) (Disc 1).chd\nTrap (USA) (Disc 2).chd\n").unwrap();
        let folders = DirFolders::new(vec![dir.clone()]);
        let mut first = None;
        let paths = Paths::new(&dir.join("config"), &dir.join("data"));
        run(&folders, Some(&paths), &|_| {}, &mut |entries, _| {
            first.get_or_insert(entries);
            true
        });
        let names = |entries: Vec<FoundFile>| {
            let mut names: Vec<String> = entries.into_iter().map(|f| f.name).collect();
            names.sort();
            names
        };
        // Kept so for the next start too.
        let kept = load_list(&paths.library_cache).unwrap();
        let first = first.unwrap();
        assert!(kept.len() == first.len() && first.iter().all(|e| kept.iter().any(|f| f.name == e.name)));
        assert_eq!(names(kept), ["Loose.m3u", "Show (Prototype).m3u", "Trap (NA).m3u", "Trap (USA) (Disc 1).chd"]);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_disc_of_music_shows_as_the_cartridge_that_plays_it() {
        let dir = temp_dir("mode-1");
        make(&dir, &["genesis/.keep"]);
        let mut rom = vec![0u8; 0x400];
        rom[0x100..0x110].copy_from_slice(b"SEGA GENESIS    ");
        std::fs::write(dir.join("genesis/Song.md"), &rom).unwrap();
        for name in ["Song", "Lone"] {
            std::fs::write(dir.join(format!("genesis/{name}.cue")), "FILE \"music.bin\" BINARY\n  TRACK 01 AUDIO\n    INDEX 01 00:00:00\n").unwrap();
        }
        std::fs::write(dir.join("genesis/music.bin"), vec![0; 2352 * 20]).unwrap();
        let mut last = Vec::new();
        run(&DirFolders::new(vec![dir.clone()]), None, &|_| {}, &mut |entries, _| {
            last = entries.iter().map(|e| e.name.clone()).collect();
            true
        });
        std::fs::remove_dir_all(&dir).unwrap();
        assert_eq!(last, ["Lone.cue", "Song.md"]);
    }

    #[test]
    fn games_are_read_once_for_their_header_and_hashes() {
        let dir = temp_dir("ids");
        let mut color = vec![0u8; 0x150];
        color[0x134..0x139].copy_from_slice(b"COLOR");
        color[0x143] = 0x80;
        make(&dir, &["roms/gray.gb"]);
        std::fs::write(dir.join("roms/color.gbc"), &color).unwrap();
        std::fs::write(dir.join("roms/zipped.zip"), zipped(&[("in.gbc", &color)])).unwrap();
        std::fs::write(dir.join("roms/photos.zip"), zipped(&[("a.jpg", b"jpeg")])).unwrap();
        let cache = Paths::new(&dir.join("config"), &dir.join("data"));
        let folders = Counting(DirFolders::new(vec![dir.join("roms")]), Default::default());

        let mut sent = Vec::new();
        let heard = Mutex::new(Vec::new());
        run(&folders, Some(&cache), &|p| heard.lock().unwrap().push(p), &mut |entries, done| {
            sent.push((entries, done));
            true
        });
        assert_eq!(reads(&folders), 4);
        let mut told: Vec<_> = (0..=4).map(|n| Progress::Reading(n, 4)).collect();
        told.push(Progress::Done);
        assert_eq!(heard.into_inner().unwrap(), told);
        // As listed (the photos are a zip at the top: maybe a game), then
        // as read.
        let names = |e: &[Entry]| {
            e.iter()
                .map(|e| (e.title.clone(), e.system_name(), e.in_color()))
                .collect::<Vec<_>>()
        };
        assert_eq!(sent.len(), 2);
        assert_eq!(names(&sent[0].0).len(), 4);
        let want = [
            // For both systems: a Game Boy game that plays in color.
            ("color".to_string(), "Game Boy", true),
            ("gray".to_string(), "Game Boy", false),
            ("zipped".to_string(), "Game Boy", true),
        ];
        assert_eq!((names(&sent[1].0), sent[1].1), (want.to_vec(), true));
        let color_id = sent[1].0[0].id.clone().unwrap();
        assert_eq!(color_id.header_title, "COLOR");
        assert_eq!(color_id.sha1, Some(tessera_loader::sha1(&color)));
        // The zip's hashes are its game's, and so is the name saves use.
        let zipped_id = sent[1].0[2].id.clone().unwrap();
        assert_eq!(
            (zipped_id.sha1, zipped_id.file_name.as_str()),
            (color_id.sha1, "in.gbc")
        );
        assert_eq!(sent[1].0[2].files_key(), "gb/in");

        // Kept: the next start shows it all at once, and the next scan
        // reads nothing.
        assert_eq!(names(&cached(&cache).unwrap()), want);
        sent.clear();
        run(&folders, Some(&cache), &|_| {}, &mut |entries, done| {
            sent.push((entries, done));
            true
        });
        assert_eq!(reads(&folders), 0);
        assert_eq!(sent.len(), 2, "as listed, then after checking the DATs");
        assert_eq!(names(&sent[1].0), want);

        // A changed file is read again.
        std::fs::write(dir.join("roms/gray.gb"), b"longer now").unwrap();
        run(&folders, Some(&cache), &|_| {}, &mut |_, _| true);
        std::fs::remove_dir_all(&dir).unwrap();
        assert_eq!(reads(&folders), 1);
    }

    fn dat(games: &[(&str, &[u8])]) -> String {
        let mut xml = String::from(
            "<?xml version=\"1.0\"?>\n<!DOCTYPE datafile PUBLIC \"-//Logiqx//DTD ROM Management Datafile//EN\" \
             \"http://www.logiqx.com/dats/datafile.dtd\">\n<datafile><header><name>Test</name></header>\n",
        );
        for (name, rom) in games {
            let sha1: String = tessera_loader::sha1(rom)
                .iter()
                .map(|b| format!("{b:02X}"))
                .collect();
            xml += &format!(
                "<game name=\"{name}\"><rom name=\"{name}.gb\" size=\"{}\" sha1=\"{sha1}\"/></game>\n",
                rom.len()
            );
        }
        xml + "</datafile>\n"
    }

    #[test]
    fn dats_name_games() {
        let dir = temp_dir("dats");
        let paths = Paths::new(&dir.join("config"), &dir.join("data"));
        let (a, b) = (vec![1u8; 0x150], vec![2u8; 0x150]);
        std::fs::create_dir_all(dir.join("roms")).unwrap();
        std::fs::write(dir.join("roms/a1b2.gb"), &a).unwrap();
        std::fs::write(dir.join("roms/zz.gb"), &b).unwrap();
        // A DAT among the games, with an XML entity in a name.
        std::fs::write(
            dir.join("roms/Nintendo - Game Boy.dat"),
            dat(&[("Mario &amp; Yoshi (Europe)", &a)]),
        )
        .unwrap();
        let folders = DirFolders::new(vec![dir.join("roms")]);
        let titles = |paths: &Paths| {
            let mut last = Vec::new();
            run(&folders, Some(paths), &|_| {}, &mut |entries, _| {
                last = entries.into_iter().map(|e| e.title).collect();
                true
            });
            last
        };
        assert_eq!(titles(&paths), ["Mario & Yoshi", "zz"]);
        // One added to the data folder's `dats` names a game read before.
        std::fs::create_dir_all(&paths.dats).unwrap();
        std::fs::write(paths.dats.join("more.dat"), dat(&[("Bubble (World)", &b)])).unwrap();
        assert_eq!(titles(&paths), ["Bubble", "Mario & Yoshi"]);
        let kept: Vec<String> = cached(&paths)
            .unwrap()
            .into_iter()
            .map(|e| e.title)
            .collect();
        assert_eq!(kept, ["Bubble", "Mario & Yoshi"]);
        // And taking it away takes its names away.
        std::fs::remove_file(paths.dats.join("more.dat")).unwrap();
        assert_eq!(titles(&paths), ["Mario & Yoshi", "zz"]);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn pictures_are_the_newest_of_each_game() {
        let dir = temp_dir("pictures");
        let paths = Paths::new(&dir.join("config"), &dir.join("data"));
        std::fs::create_dir_all(paths.states.join("gb")).unwrap();
        std::fs::create_dir_all(paths.screenshots.join("gb")).unwrap();
        let files = tessera_session::storage::GameFiles::new("gb", "Tetris.gb");
        std::fs::write(files.next_screenshot(&paths), b"old").unwrap();
        std::thread::sleep(Duration::from_millis(20));
        let state = files.thumbnail(&paths, tessera_session::storage::Slot::Auto);
        std::fs::write(&state, b"new").unwrap();
        std::fs::write(paths.states.join("gb/Tetris.auto.state"), b"not a picture").unwrap();
        let found = pictures(&paths);
        std::fs::remove_dir_all(&dir).unwrap();
        assert_eq!(found.len(), 1);
        assert_eq!(found["gb/Tetris"], state);
    }

    /// Folders only reached through a listing, as Android's are.
    struct Listed(Vec<(FoundFile, Vec<u8>)>);

    impl GameFolders for Listed {
        fn list(&self, _: &mut dyn FnMut(&[FoundFile])) -> Vec<FoundFile> {
            self.0.iter().map(|(f, _)| f.clone()).collect()
        }
        fn read(&self, location: &str) -> io::Result<Vec<u8>> {
            let found = self.0.iter().find(|(f, _)| f.location == location);
            found.map(|(_, d)| d.clone()).ok_or(io::ErrorKind::NotFound.into())
        }
        fn changed(&self) -> bool {
            false
        }
        fn folder_count(&self) -> usize {
            1
        }
    }

    #[test]
    fn firmware_in_a_bios_folder_is_used_where_it_is() {
        use tessera_session::find_firmware;
        let dir = temp_dir("firmware");
        let mut paths = Paths::new(&dir.join("config"), &dir.join("data"));
        let file = |folder: &str, name: &str, size: u64, data: Vec<u8>| {
            let location = format!("{folder}/{name}");
            let (name, folder) = (name.to_string(), folder.to_string());
            (FoundFile { name, folder, location, size, modified: 1 }, data)
        };
        let folders = Arc::new(Listed(vec![
            file("gb", "game.gb", 0x150, vec![0; 0x150]),
            // Not firmware here, however it's named.
            file("gb", "cgb_boot.bin", 2304, vec![9; 2304]),
            file("BIOS", "cgb_boot.bin", 2304, vec![1; 2304]),
            // The wrong size, and one whose size isn't known.
            file("bios", "dmg_boot.bin", 3, vec![9; 3]),
            file("bios", "DMG_BOOT.BIN", 0, vec![1; 256]),
            file("bios", "a game.gb", 0x150, vec![0; 0x150]),
        ]));
        let cache = dir.join("data").join("firmware.tsv");
        paths.firmware = Some(Arc::new(FirmwareIndex::new(folders.clone(), cache.clone())));
        let mut titles = Vec::new();
        run(folders.as_ref(), Some(&paths), &|_| {}, &mut |entries, _| {
            titles = entries.into_iter().map(|e| e.title).collect();
            true
        });
        assert_eq!(titles, ["game"], "no games in a bios folder");
        let config = tessera_session::Config::default();
        let wanted = SystemKind::GameBoy.bios_files();
        let named = |name: &str| wanted.iter().find(|b| b.file_name == name).unwrap();
        let found = |paths: &Paths, name: &str| find_firmware(named(name), "gb", &tessera_session::BiosFolders::new(&config, paths), paths);
        assert_eq!(found(&paths, "cgb_boot.bin").as_deref(), Some("BIOS/cgb_boot.bin"));
        assert_eq!(found(&paths, "dmg_boot.bin").as_deref(), Some("bios/DMG_BOOT.BIN"));
        assert_eq!(found(&paths, "sgb2_boot.bin"), None);
        // Nothing is copied: a game gets the file from where it is.
        assert!(!paths.bios.join("gb").exists());
        let source = paths.firmware.clone().unwrap();
        let cgb = source.find("cgb_boot.bin");
        assert_eq!(source.read(&cgb[0]).unwrap(), vec![1; 2304]);
        // The next start knows where they are before anything is listed.
        paths.firmware = Some(Arc::new(FirmwareIndex::new(folders, cache)));
        assert_eq!(found(&paths, "cgb_boot.bin").as_deref(), Some("BIOS/cgb_boot.bin"));
        assert_eq!(
            shown_location("content://com.android.externalstorage.documents/tree/1234-ABCD%3ABIOS/document/1234-ABCD%3ABIOS%2Fgb%2Fdmg_boot.bin"),
            "SD card/BIOS/gb/dmg_boot.bin"
        );
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// The skins have the systems' names, codes and makers in a table of
    /// their own.
    #[test]
    fn the_skins_know_every_system() {
        let tokens = include_str!("../skins/tokens.slint");
        let line = |function: &str| {
            let at = tokens.find(function).unwrap();
            let body = &tokens[at..];
            &body[..body.find("\n    }").unwrap()]
        };
        for (i, s) in tessera_loader::SYSTEMS.iter().enumerate() {
            let has = |function: &str, want: String| assert!(line(function).contains(&want), "{function}: no {want}");
            has("function system-code", format!("name == \"{}\" ? \"{}\"", s.name, s.code));
            has("function system-maker", format!("name == \"{}\"", s.name));
            has("function system-maker", format!("\"{}\"", s.maker));
            // By either name, where they differ.
            let called = if s.code == s.name { format!("system == \"{}\"", s.name) } else { format!("system == \"{}\" || system == \"{}\"", s.code, s.name) };
            has("function system-icon", format!("{called} ? system-icons[{i}]"));
            has("function system-hue", format!("code == \"{}\"", s.code));
            if let Some((name, code, _)) = s.other_name() {
                has("function system-code", format!("name == \"{name}\" ? \"{code}\""));
                has("function system-maker", format!("name == \"{name}\""));
                has("function system-icon", format!("system == \"{code}\" || system == \"{name}\" ? system-icons[{i}]"));
                has("function system-hue", format!("code == \"{code}\""));
            }
        }
    }
}
