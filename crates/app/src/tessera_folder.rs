//! The Tessera folder: all that's a player's, in one place that can be
//! moved. It's on the device, beside the games on a card, or anywhere else.
//!
//! ```text
//! Tessera/    saves/, states/, screenshots/, cheats/, recordings/,
//!             settings.toml, played.tsv, and players/<id>/ with the same;
//!             players.toml, shaders/, skins/, dats/
//! ```
//!
//! Moving it copies everything, checks each copy, uses the new folder and
//! only then removes the originals. Stopped anywhere before that, the old
//! folder is as it was and still the one in use.
//!
//! While it can't be reached, play goes on with the files on the device.
//! What was there before is noted ([`Left`]), so that only what's new is
//! brought to the folder when it's back.

use std::collections::BTreeMap;
use std::io;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use tessera_loader::folder_key;
use tessera_session::config::PathSettings;
use tessera_session::players::FIRST;
use tessera_session::storage::{free_bak, write_atomic};
use tessera_session::{Paths, Players, stored};

use crate::Played;

const NAME: &str = "Tessera";
/// A copy that isn't finished.
const PART: &str = ".tessera-part";
/// The guests one cable joins.
const GUESTS: usize = 3;

/// Where the Tessera folder is.
#[derive(Debug, Clone, PartialEq)]
pub enum At {
    Folder(PathBuf),
    /// Tessera's own folders on this device.
    Device,
    /// In a folder that can't be used now: the card is out, or access to it
    /// was taken back.
    Missing,
}

/// The `Tessera` folder beside the `ROMs` that the game folders `roots`
/// are, are in or hold; one that's there before one that isn't.
pub fn beside_games(roots: &[PathBuf]) -> Option<PathBuf> {
    let is_roms = |p: &Path| p.file_name().is_some_and(|n| folder_key(&n.to_string_lossy()) == "roms");
    let found: Vec<PathBuf> = roots
        .iter()
        .filter_map(|root| {
            // `ROMs` itself, or `ROMs/psx`.
            if let Some(roms) = root.ancestors().take(3).find(|p| is_roms(p)) {
                return roms.parent().map(Path::to_path_buf);
            }
            // The root of a card or drive.
            let holds = std::fs::read_dir(root).ok()?.flatten().any(|e| is_roms(&e.path()) && e.path().is_dir());
            holds.then(|| root.clone())
        })
        // Games kept in the Tessera folder itself.
        .map(|root| if is_named(&root) { root } else { root.join(NAME) })
        .collect();
    found.iter().find(|p| p.is_dir()).or(found.first()).cloned()
}

fn is_named(dir: &Path) -> bool {
    dir.file_name().is_some_and(|n| n.eq_ignore_ascii_case(NAME))
}

/// The Tessera folder for a folder someone picked: that one if it is one or
/// is empty, else one in it.
pub fn picked(dir: &Path) -> PathBuf {
    let is_one = is_named(dir) || has_data(dir);
    let empty = std::fs::read_dir(dir).is_ok_and(|d| d.flatten().all(|e| e.file_name().to_string_lossy().starts_with('.')));
    if is_one || empty { dir.to_path_buf() } else { dir.join(NAME) }
}

/// Whether Tessera has kept anything in `dir`: a folder that's only called
/// `Tessera` could be anything.
pub fn has_data(dir: &Path) -> bool {
    has_saves(dir) || dir.join("settings.toml").is_file()
}

/// Whether anyone's saves or play history are in `dir`. The device has a
/// copy of the settings even when it has none of these.
pub fn has_saves(dir: &Path) -> bool {
    let kept = |name: &str| files_under(&dir.join(name)).iter().any(|f| f.extension().is_none_or(|e| e != "toml" && e != "bak"));
    dir.join("played.tsv").is_file() || ["saves", "states", "players"].into_iter().any(kept)
}

/// Whether files can be written in `dir`, made if need be. The folder it's
/// in has to be there: a missing card isn't made a folder.
pub fn usable(dir: &Path) -> bool {
    if !dir.parent().is_some_and(Path::is_dir) || std::fs::create_dir_all(dir).is_err() {
        return false;
    }
    let test = dir.join(".tessera-write-test");
    let ok = std::fs::write(&test, b"").is_ok();
    let _ = std::fs::remove_file(&test);
    ok
}

/// Where `settings` say it is, with the games in `roots` and Tessera's own
/// folders in `device`. Without a choice made, a folder another device
/// left is used if this one has no saves of its own to lose sight of.
pub fn decide(settings: &PathSettings, roots: &[PathBuf], device: &Paths) -> At {
    let at = |dir: Option<PathBuf>| dir.filter(|d| usable(d)).map_or(At::Missing, At::Folder);
    match settings {
        // One that was in use and isn't there isn't made again: where a share
        // is mounted, that would be a folder on the device.
        PathSettings { folder: Some(dir), .. } if dir.is_dir() && usable(dir) => At::Folder(dir.clone()),
        // The card may be somewhere else now.
        PathSettings { folder: Some(_), .. } => at(beside_games(roots).filter(|d| has_data(d))),
        // The two settings there were up to 0.4.0.
        PathSettings { beside_games: Some(true), .. } => at(beside_games(roots)),
        PathSettings { game_data: Some(dir), .. } => at(Some(dir.clone())),
        PathSettings { beside_games: Some(false), .. } => At::Device,
        _ if has_saves(&device.game_data_folder()) => At::Device,
        _ => match beside_games(roots).filter(|d| has_data(d) && usable(d)) {
            Some(dir) => At::Folder(dir),
            None => At::Device,
        },
    }
}

/// `device`'s paths with the Tessera folder `at`.
pub fn paths(device: &Paths, settings: &PathSettings, at: &At) -> Paths {
    let mut paths = device.clone();
    match at {
        At::Folder(dir) => {
            paths.use_portable_folder(dir);
            paths.away = Some(Box::new(Paths { portable: Some(dir.clone()), ..device.clone() }));
        }
        // Named from there still.
        At::Missing => paths.portable = settings.folder.clone().or(settings.game_data.clone()),
        At::Device => {}
    }
    paths
}

/// The Tessera folder to start with, ready to use: with this device's
/// settings, shaders and skins, if it had none. And how many files were
/// brought to it that were made while it couldn't be reached.
pub fn open(device: &Paths, roots: &[PathBuf]) -> (Paths, At, usize) {
    let here = stored::on_device(device).paths;
    let at = decide(&here, roots, device);
    let to = paths(device, &here, &at);
    let mut brought = 0;
    if let At::Folder(dir) = &at {
        let back = Move::back(device, &to);
        match back.copy().and_then(|c| back.finish(c)) {
            Ok(n) => brought = n,
            // What's on the device isn't lost sight of.
            Err(e) => {
                log::error!("bringing what's on the device to {}: {e}", dir.display());
                return (paths(device, &here, &At::Missing), At::Missing, 0);
            }
        }
        if here.folder.is_some() {
            log::info!("the Tessera folder is {}", dir.display());
            bring(device, &to, false);
        } else {
            adopt(device, &to);
        }
    }
    if at != At::Missing {
        remember(&to, device);
    } else if !Left::file(device).exists() {
        Left::of(device).save(device);
    }
    (to, at, brought)
}

/// Where the folder is, once it's back.
pub fn look(device: &Paths, roots: &[PathBuf]) -> Option<Paths> {
    let here = stored::on_device(device).paths;
    let at = decide(&here, roots, device);
    matches!(at, At::Folder(_)).then(|| paths(device, &here, &at))
}

/// What was on this device when the Tessera folder was last in use: of
/// anything else, the device has the only copy.
#[derive(Debug, Default, Serialize, Deserialize)]
struct Left {
    /// The saves, states and so on: each one's size and time.
    files: BTreeMap<PathBuf, (u64, u64)>,
    /// The settings, players and play history, which are brought by what
    /// changed in them.
    text: BTreeMap<PathBuf, String>,
}

impl Left {
    fn file(device: &Paths) -> PathBuf {
        device.config_file.with_file_name("left-on-device.json")
    }

    fn of(device: &Paths) -> Self {
        let ids: Vec<(u32, u32)> = Players::load(&device.players).players.iter().map(|p| (p.id, p.id)).collect();
        let mut left = Self::default();
        for (p, _) in everyone(device, device, &ids) {
            for f in game_dirs(&p).iter().flat_map(|d| files_under(d)) {
                left.files.insert(f.clone(), stamp(&f));
            }
            left.note(&p.played);
            left.note(&p.settings);
        }
        left.note(&device.players);
        left
    }

    fn note(&mut self, path: &Path) {
        if let Ok(text) = std::fs::read_to_string(path) {
            self.text.insert(path.to_path_buf(), text);
        }
    }

    /// Without one nothing's known to be new.
    fn load(device: &Paths) -> Self {
        let read = std::fs::read(Self::file(device)).ok().and_then(|d| serde_json::from_slice(&d).ok());
        read.unwrap_or_else(|| Self::of(device))
    }

    fn save(&self, device: &Paths) {
        let done = serde_json::to_vec(self).map_err(io::Error::other).and_then(|d| write_atomic(&Self::file(device), &d));
        if let Err(e) = done {
            log::warn!("noting what's on the device: {e}");
        }
    }

    fn is_new(&self, path: &Path) -> bool {
        self.files.get(path) != Some(&stamp(path))
    }

    fn text(&self, path: &Path) -> &str {
        self.text.get(path).map_or("", String::as_str)
    }
}

fn stamp(path: &Path) -> (u64, u64) {
    let size = std::fs::metadata(path).map_or(0, |m| m.len());
    (size, time(path).duration_since(UNIX_EPOCH).map_or(0, |t| t.as_nanos() as u64))
}

/// Copy everyone's settings to the device from `shared`, which is in use,
/// and note what's there.
pub fn remember(shared: &Paths, device: &Paths) {
    if shared.settings == device.settings {
        // It's there from now on, or it's still away.
        if shared.portable.is_none() {
            let _ = remove(&Left::file(device));
        }
        return;
    }
    for p in Players::load(&shared.players).players {
        copy_to_device(shared, device, p.id);
    }
    Left::of(device).save(device);
}

fn game_dirs(p: &Paths) -> [PathBuf; 5] {
    [&p.saves, &p.states, &p.screenshots, &p.cheats, &p.recordings].map(Clone::clone)
}

/// Use `to`, which wasn't chosen on this device or is from before 0.5.0,
/// with what this device had.
pub fn adopt(device: &Paths, to: &Paths) {
    let lists = Lists::of(device, to, false);
    bring(device, to, true);
    lists.keep(to);
}

/// Bring this device's part to the folder in use. Settings that are there
/// stay, and the device's are kept as `.bak`.
fn bring(device: &Paths, to: &Paths, played: bool) {
    let ids: Vec<(u32, u32)> = Players::load(&device.players).players.iter().map(|p| (p.id, p.id)).collect();
    bring_settings(device, to, &ids, false);
    for (from, to) in everyone(device, to, &ids) {
        if (played || !to.played.exists())
            && let Err(e) = Played::add_file(&from.played, &to.played).and_then(|()| remove(&from.played))
        {
            log::warn!("bringing the play history to {}: {e}", to.played.display());
        }
    }
    let done = copy(&shared_dirs(device, to), |_| true).and_then(|mut c| {
        c.commit()?;
        c.remove_originals();
        Ok(())
    });
    if let Err(e) = done {
        log::warn!("bringing the shaders and skins along: {e}");
    }
}

fn remove(path: &Path) -> io::Result<()> {
    match std::fs::remove_file(path) {
        Err(e) if e.kind() != io::ErrorKind::NotFound => Err(e),
        _ => Ok(()),
    }
}

/// Everyone's paths in both: the players, by their number in each, and the
/// guests.
fn everyone(from: &Paths, to: &Paths, ids: &[(u32, u32)]) -> Vec<(Paths, Paths)> {
    let players = ids.iter().map(|&(a, b)| (from.for_player(a), to.for_player(b)));
    players.chain((0..GUESTS).map(|n| (from.for_guest_at(n), to.for_guest_at(n)))).collect()
}

fn shared_dirs(from: &Paths, to: &Paths) -> Vec<(PathBuf, PathBuf)> {
    [(&from.shaders, &to.shaders), (&from.skins, &to.skins), (&from.dats, &to.dats)].map(|(a, b)| (a.clone(), b.clone())).to_vec()
}

/// The game and BIOS folders someone may have in the Tessera folder. On the
/// device they're where people can reach them.
pub fn large_dirs(p: &Paths) -> [PathBuf; 2] {
    let dir = p.portable.clone().or_else(|| p.bios.parent().map(Path::to_path_buf)).unwrap_or_default();
    let named = |key: &str| {
        let there = std::fs::read_dir(&dir).into_iter().flatten().flatten().find(|e| folder_key(&e.file_name().to_string_lossy()) == key);
        there.map_or(dir.join(key), |e| e.path())
    };
    [named("roms"), if p.portable.is_some() { named("bios") } else { p.bios.clone() }]
}

/// How many bytes of games and BIOS files are in the Tessera folder.
pub fn large(p: &Paths) -> u64 {
    large_dirs(p).iter().flat_map(|d| files_under(d)).filter_map(|f| Some(f.metadata().ok()?.len())).sum()
}

/// Bring the settings of `ids`, and the players if there are none. Of two
/// the `newer` is used, or else the one there, and the other is a `.bak`.
fn bring_settings(from: &Paths, to: &Paths, ids: &[(u32, u32)], newer: bool) {
    let files = ids.iter().map(|&(a, b)| (from.for_player(a).settings, to.for_player(b).settings));
    for (src, dst) in files.chain([(from.players.clone(), to.players.clone())]) {
        let Ok(data) = std::fs::read(&src) else { continue };
        if src == dst {
            continue;
        }
        let done = match std::fs::read(&dst) {
            Ok(there) if there == data => Ok(()),
            Ok(_) if !newer => write_atomic(&src.with_extension("toml.bak"), &data),
            // Those are together already ([`Move::new`]).
            Ok(_) if src == from.players => Ok(()),
            Ok(_) if time(&src) > time(&dst) => std::fs::rename(&dst, free_bak(&dst)).and_then(|()| write_atomic(&dst, &data)),
            Ok(_) => write_atomic(&free_bak(&dst), &data),
            Err(_) => write_atomic(&dst, &data),
        };
        if let Err(e) = done {
            log::warn!("bringing {} along: {e}", src.display());
        }
    }
}

/// Keep the device's copy of player `id`'s settings, and of the players:
/// for when the folder can't be reached.
pub fn copy_to_device(shared: &Paths, device: &Paths, id: u32) {
    if shared.settings == device.settings {
        return;
    }
    let mut left = None;
    for (from, to) in [(shared.for_player(id).settings, device.for_player(id).settings), (shared.players.clone(), device.players.clone())] {
        if let Ok(data) = std::fs::read(&from)
            && std::fs::read(&to).ok().as_ref() != Some(&data)
        {
            match write_atomic(&to, &data) {
                Ok(()) => left.get_or_insert_with(|| Left::load(device)).note(&to),
                Err(e) => log::warn!("copying {} to the device: {e}", from.display()),
            }
        }
    }
    if let Some(left) = left.filter(|_| Left::file(device).exists()) {
        left.save(device);
    }
}

/// The game and BIOS folders of two Tessera folders. They're read before
/// anything moves: the ones on the same card are named from where the
/// settings are.
struct Lists {
    roms: Vec<PathBuf>,
    bios: Vec<PathBuf>,
}

impl Lists {
    /// With `large`, the ones in the folder itself go along.
    fn of(from: &Paths, to: &Paths, large: bool) -> Self {
        let mut mine = stored::load(from, FIRST).config.paths;
        // BIOS files left in the folder are used from there.
        let [_, own_bios] = large_dirs(from);
        let own_bios = (!large && from.portable.is_some() && !files_under(&own_bios).is_empty()).then_some(own_bios);
        if large {
            for (old, new) in large_dirs(from).iter().zip(large_dirs(to)) {
                for p in mine.roms.iter_mut().chain(&mut mine.bios) {
                    if let Ok(rest) = p.strip_prefix(old) {
                        *p = new.components().chain(rest.components()).collect();
                    }
                }
            }
        }
        let mut there = PathSettings::default();
        if to.portable.is_some() && to.settings.exists() {
            there = stored::load(to, FIRST).config.paths;
        }
        for (mine, more) in [(&mut mine.roms, there.roms), (&mut mine.bios, own_bios.into_iter().chain(there.bios).collect())] {
            mine.extend(more.into_iter().filter(|p| !mine.contains(p)).collect::<Vec<_>>());
        }
        Self { roms: mine.roms, bios: mine.bios }
    }

    /// Write them to the settings in `to`, and that it's the one in use.
    fn keep(self, to: &Paths) {
        let mut main = stored::load(to, FIRST);
        main.config.paths = PathSettings {
            roms: self.roms,
            bios: self.bios,
            game_data: None,
            beside_games: to.portable.is_none().then_some(false),
            folder: to.portable.clone(),
        };
        if main.ok
            && let Err(e) = stored::save(&main.config, &mut main.saved, to, FIRST)
        {
            log::warn!("cannot save the settings: {e}");
        }
    }
}

/// Use the Tessera folder `to` as it is, and leave the one in `from`.
pub fn switch(from: &Paths, to: &Paths) {
    let lists = Lists::of(from, to, false);
    let ids: Vec<(u32, u32)> = match to.players.exists() {
        true => vec![(FIRST, FIRST)],
        false => Players::load(&from.players).players.iter().map(|p| (p.id, p.id)).collect(),
    };
    if to.portable.is_some() {
        bring_settings(from, to, &ids, false);
    } else {
        // The device's settings are a copy of the ones in use till now.
        bring_settings(from, to, &ids, true);
    }
    lists.keep(to);
}

/// A move of the Tessera folder from one place to another. If there's one
/// already the two are combined: of two files the newer is used, and the
/// other is kept as `.bak`.
#[derive(Clone)]
pub struct Move {
    from: Paths,
    pub to: Paths,
    /// Whether games and BIOS files in the folder go too.
    pub large: bool,
    before: Players,
    players: Players,
    /// Each player's number here and there.
    ids: Vec<(u32, u32)>,
    /// Only what's new since, for a folder that's back.
    since: Option<std::sync::Arc<Left>>,
}

impl Move {
    pub fn new(from: &Paths, to: &Paths) -> Self {
        let before = Players::load(&from.players);
        let mut players = if to.players.exists() && has_saves(&to.game_data_folder()) { Players::load(&to.players) } else { before.clone() };
        let mut ids = Vec::new();
        for p in &before.players {
            // A player there with the same name is the same one; the same
            // number may be someone else.
            let there = players.players.iter().find(|q| if p.id == FIRST { q.id == FIRST } else { q.id != FIRST && q.name == p.name });
            let there = there.map(|q| q.id);
            ids.push((p.id, there.unwrap_or_else(|| players.add(p.name.clone(), p.color, p.picture))));
        }
        Self { from: from.clone(), to: to.clone(), large: false, before, players, ids, since: None }
    }

    /// Bring what was made on the device while the folder `to` couldn't be
    /// reached.
    pub fn back(device: &Paths, to: &Paths) -> Self {
        let left = Left::load(device);
        let before = Players::load(&device.players);
        let was = Players::read(left.text(&device.players)).unwrap_or_default();
        let mut players = if to.players.exists() { Players::load(&to.players) } else { before.clone() };
        let mut ids = Vec::new();
        for p in &before.players {
            let there = players.players.iter_mut().find(|q| q.id == p.id);
            match (was.get(p.id), there) {
                (Some(old), Some(q)) => {
                    if old != p {
                        *q = p.clone();
                    }
                    ids.push((p.id, p.id));
                }
                // Another device removed them.
                (Some(_), None) => {}
                // New, or one another device added too.
                (None, _) => {
                    let same = players.players.iter().find(|q| q.name == p.name).map(|q| q.id);
                    ids.push((p.id, same.unwrap_or_else(|| players.add(p.name.clone(), p.color, p.picture))));
                }
            }
        }
        if before.ask != was.ask {
            players.ask = before.ask;
        }
        Self { from: device.clone(), to: to.clone(), large: false, before, players, ids, since: Some(left.into()) }
    }

    /// Whether it's a folder that's back, not one being moved.
    pub fn is_back(&self) -> bool {
        self.since.is_some()
    }

    /// Copy the large part, which can take a while: on a thread of its own.
    pub fn copy(&self) -> io::Result<Copied> {
        let mut dirs = if self.is_back() { Vec::new() } else { shared_dirs(&self.from, &self.to) };
        if self.large {
            dirs.extend(large_dirs(&self.from).into_iter().zip(large_dirs(&self.to)));
        }
        for (a, b) in everyone(&self.from, &self.to, &self.ids) {
            dirs.extend(game_dirs(&a).into_iter().zip(game_dirs(&b)));
        }
        copy(&dirs, |f| self.since.as_ref().is_none_or(|left| left.is_new(f)))
    }

    /// Bring the small files too, use the new folder, and only then remove
    /// the originals. How many files were moved.
    pub fn finish(self, mut copied: Copied) -> io::Result<usize> {
        if Players::load(&self.from.players).players != self.before.players {
            copied.undo();
            return Err(io::Error::other("the players changed meanwhile"));
        }
        if let Some(left) = self.since.clone() {
            return self.finish_back(&left, copied);
        }
        let lists = Lists::of(&self.from, &self.to, self.large);
        copied.commit()?;
        let everyone = everyone(&self.from, &self.to, &self.ids);
        for (from, to) in &everyone {
            Played::add_file(&from.played, &to.played)?;
        }
        bring_settings(&self.from, &self.to, &self.ids, true);
        let mut players = self.players;
        let current = Players::load(&self.from.players).current;
        players.current = self.ids.iter().find(|(a, _)| *a == current).map_or(FIRST, |(_, b)| *b);
        players.save(&self.to.players)?;
        lists.keep(&self.to);

        for (from, _) in &everyone {
            let _ = remove(&from.played);
        }
        copied.remove_originals();
        if let Some(dir) = &self.from.portable {
            for (from, _) in &everyone {
                let _ = remove(&from.settings);
            }
            let _ = remove(&self.from.players);
            // Not folders someone made in it.
            remove_empty(&dir.join("players"));
            for own in copied.dirs.iter().chain([&dir.join("players"), dir]) {
                let _ = std::fs::remove_dir(own);
            }
        }
        Ok(copied.originals.len())
    }
}

impl Move {
    fn finish_back(self, left: &Left, mut copied: Copied) -> io::Result<usize> {
        copied.commit()?;
        for (from, to) in everyone(&self.from, &self.to, &self.ids) {
            Played::add_since(left.text(&from.played), &from.played, &to.played)?;
            // As it was, so that it isn't added again.
            match left.text(&from.played) {
                "" => remove(&from.played)?,
                was => write_atomic(&from.played, was.as_bytes())?,
            }
        }
        for &(a, b) in &self.ids {
            let (from, to) = (self.from.for_player(a).settings, self.to.for_player(b).settings);
            // One this device had no copy of has nothing changed in it.
            if from.exists() && (left.text.contains_key(&from) || !to.exists()) {
                stored::bring(left.text(&from), &from, &to)?;
            }
        }
        if self.from.players.exists() && left.text(&self.from.players) != std::fs::read_to_string(&self.from.players)? {
            let mut players = self.players;
            if let Some((_, id)) = self.ids.iter().find(|(a, _)| *a == self.before.current) {
                players.current = *id;
            }
            players.save(&self.to.players)?;
        }
        copied.remove_originals();
        remember(&self.to, &self.from);
        Ok(copied.originals.len())
    }
}

/// Files copied and not in use yet.
#[derive(Debug, Default)]
pub struct Copied {
    /// New files, to remove if it's given up.
    made: Vec<PathBuf>,
    /// Newer files, and the ones they'll replace.
    newer: Vec<(PathBuf, PathBuf)>,
    /// The originals, with their size and time when they were copied.
    originals: Vec<(PathBuf, u64, SystemTime)>,
    dirs: Vec<PathBuf>,
}

impl Copied {
    pub fn undo(&self) {
        for f in self.made.iter().chain(self.newer.iter().map(|(new, _)| new)) {
            let _ = std::fs::remove_file(f);
        }
    }

    /// Put the newer files in place of the older.
    fn commit(&mut self) -> io::Result<()> {
        for (new, old) in self.newer.drain(..) {
            std::fs::rename(&old, free_bak(&old))?;
            std::fs::rename(&new, &old)?;
        }
        Ok(())
    }

    /// Remove the originals that are still what was copied.
    fn remove_originals(&self) {
        for (path, size, modified) in &self.originals {
            if std::fs::metadata(path).is_ok_and(|m| m.len() == *size) && time(path) == *modified
                && let Err(e) = std::fs::remove_file(path)
            {
                log::warn!("moved {}, but couldn't remove the original: {e}", path.display());
            }
        }
        self.dirs.iter().for_each(|d| remove_empty(d));
    }
}

/// Copy what's in each first folder to the second, if it's `wanted`, and
/// check it. If one fails, the copies are removed again.
fn copy(dirs: &[(PathBuf, PathBuf)], wanted: impl Fn(&Path) -> bool) -> io::Result<Copied> {
    let mut done = Copied::default();
    for (from, to) in dirs.iter().filter(|(from, to)| from != to) {
        done.dirs.push(from.clone());
        for src in files_under(from).into_iter().filter(|f| wanted(f)) {
            let Ok(rel) = src.strip_prefix(from) else { continue };
            if let Err(e) = copy_one(&src, &to.join(rel), &mut done) {
                done.undo();
                return Err(io::Error::new(e.kind(), format!("{}: {e}", src.display())));
            }
        }
    }
    Ok(done)
}

fn copy_one(src: &Path, dst: &Path, done: &mut Copied) -> io::Result<()> {
    let modified = time(src);
    let size = std::fs::metadata(src)?.len();
    let there = match std::fs::metadata(dst) {
        Ok(m) if m.is_dir() => return Err(io::Error::other("there's a folder with its name")),
        Ok(_) => true,
        Err(e) if e.kind() == io::ErrorKind::NotFound => false,
        Err(e) => return Err(e),
    };
    if !there || !same(src, dst)? {
        let part = with_end(dst, PART);
        if let Some(dir) = dst.parent() {
            std::fs::create_dir_all(dir)?;
        }
        let written = (|| {
            let mut file = std::fs::File::create(&part)?;
            io::copy(&mut std::fs::File::open(src)?, &mut file)?;
            // Not every file system keeps times.
            let _ = file.set_modified(modified);
            file.sync_all()?;
            if !same(src, &part)? {
                return Err(io::Error::other("the copy isn't the same"));
            }
            Ok(())
        })();
        if let Err(e) = written {
            let _ = std::fs::remove_file(&part);
            return Err(e);
        }
        if there && modified > time(dst) {
            done.newer.push((part, dst.to_path_buf()));
        } else {
            let to = if there { free_bak(dst) } else { dst.to_path_buf() };
            std::fs::rename(&part, &to)?;
            done.made.push(to);
        }
    }
    done.originals.push((src.to_path_buf(), size, modified));
    Ok(())
}

/// Whether two files hold the same. A disc is too large to read whole.
fn same(a: &Path, b: &Path) -> io::Result<bool> {
    use io::Read;
    let (mut a, mut b) = (std::fs::File::open(a)?, std::fs::File::open(b)?);
    if a.metadata()?.len() != b.metadata()?.len() {
        return Ok(false);
    }
    let (mut x, mut y) = (Vec::new(), Vec::new());
    loop {
        x.clear();
        y.clear();
        a.by_ref().take(1 << 20).read_to_end(&mut x)?;
        b.by_ref().take(1 << 20).read_to_end(&mut y)?;
        if x != y || x.is_empty() {
            return Ok(x == y);
        }
    }
}

fn with_end(path: &Path, end: &str) -> PathBuf {
    let mut p = path.as_os_str().to_owned();
    p.push(end);
    p.into()
}

fn time(path: &Path) -> SystemTime {
    std::fs::metadata(path).and_then(|m| m.modified()).unwrap_or(SystemTime::UNIX_EPOCH)
}

/// Every file under `dir`, at any depth, sorted. Copies that were never
/// finished aren't.
fn files_under(dir: &Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    for entry in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let path = entry.path();
        if path.is_dir() {
            out.extend(files_under(&path));
        } else if !path.to_string_lossy().ends_with(PART) {
            out.push(path);
        }
    }
    out.sort();
    out
}

/// Remove the folders in `dir` that have nothing in them.
fn remove_empty(dir: &Path) {
    for entry in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        if entry.file_type().is_ok_and(|t| t.is_dir()) {
            remove_empty(&entry.path());
            let _ = std::fs::remove_dir(entry.path());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeMap;
    use std::fs;
    use std::time::Duration;

    /// A place for a device, a card with games and another card.
    struct Place {
        dir: tempfile::TempDir,
        device: Paths,
    }

    fn place() -> Place {
        let dir = tempfile::tempdir().unwrap();
        fs::create_dir_all(dir.path().join("card/ROMs/psx")).unwrap();
        let device = Paths::new(&dir.path().join("device"), &dir.path().join("device"));
        Place { dir, device }
    }

    impl Place {
        fn at(&self, name: &str) -> PathBuf {
            self.dir.path().join(name)
        }

        fn folder(&self, name: &str) -> Paths {
            paths(&self.device, &PathSettings::default(), &At::Folder(self.at(name)))
        }
    }

    fn put(path: &Path, text: &str, age: u64) {
        write_atomic(path, text.as_bytes()).unwrap();
        fs::File::options().write(true).open(path).unwrap().set_modified(SystemTime::now() - Duration::from_secs(age)).unwrap();
    }

    fn text(path: &Path) -> String {
        fs::read_to_string(path).unwrap_or_default()
    }

    /// Every file in `dir` and what's in it.
    fn all(dir: &Path) -> BTreeMap<PathBuf, Vec<u8>> {
        files_under(dir).into_iter().map(|f| (f.strip_prefix(dir).unwrap().to_path_buf(), fs::read(&f).unwrap())).collect()
    }

    /// Two players' files, and a volume of 0.5.
    fn fill(p: &Paths) {
        let mut l = stored::load(p, FIRST);
        l.config.audio.volume = 0.5;
        stored::save(&l.config, &mut l.saved, p, FIRST).unwrap();
        let mut players = Players::default();
        let robin = players.add("Robin".into(), 2, 2);
        players.save(&p.players).unwrap();
        put(&p.saves.join("gb/Red.sav"), "red", 60);
        put(&p.states.join("gb/Red.auto.state"), "left off", 60);
        put(&p.for_player(robin).saves.join("gb/Red.sav"), "robin's red", 60);
        put(&p.for_guest_at(1).saves.join("gb/Red.sav"), "a guest's", 60);
        put(&p.shaders.join("crt/a.slangp"), "shader", 60);
        put(&p.played, "tessera played 1\ngb/Red\t9\t1\t60\n", 60);
    }

    fn go(from: &Paths, to: &Paths) -> usize {
        let plan = Move::new(from, to);
        let copied = plan.copy().unwrap();
        plan.finish(copied).unwrap()
    }

    #[test]
    fn the_folder_is_beside_roms_however_the_games_were_added() {
        let p = place();
        fs::create_dir_all(p.at("games")).unwrap();
        for root in ["card", "card/ROMs", "card/ROMs/psx"] {
            assert_eq!(beside_games(&[p.at("games"), p.at(root)]), Some(p.at("card/Tessera")), "{root}");
        }
        assert_eq!(beside_games(&[p.at("games")]), None);
        // One that's there goes before one that would be made.
        fs::create_dir_all(p.at("other/roms")).unwrap();
        fs::create_dir_all(p.at("other/Tessera")).unwrap();
        assert_eq!(beside_games(&[p.at("card"), p.at("other/roms")]), Some(p.at("other/Tessera")));
        // A picked folder: a card, an empty one, one in use.
        assert_eq!(picked(&p.at("card")), p.at("card/Tessera"));
        assert_eq!(picked(&p.at("games")), p.at("games"));
        put(&p.at("sync/saves/gb/a.sav"), "a", 0);
        assert_eq!(picked(&p.at("sync")), p.at("sync"));
    }

    #[test]
    fn a_choice_is_kept_and_a_card_from_elsewhere_just_works() {
        let p = place();
        let roots = [p.at("card/ROMs")];
        let tessera = p.at("card/Tessera");
        let none = PathSettings::default();
        let folder = PathSettings { folder: Some(tessera.clone()), ..none.clone() };
        let device = PathSettings { beside_games: Some(false), ..none.clone() };

        // Nothing there yet, or a folder that isn't Tessera's.
        assert_eq!(decide(&none, &roots, &p.device), At::Device);
        fs::create_dir_all(tessera.join("saves")).unwrap();
        assert_eq!(decide(&none, &roots, &p.device), At::Device);
        // Another device's saves.
        put(&tessera.join("saves/gb/a.sav"), "1", 0);
        assert_eq!(decide(&none, &roots, &p.device), At::Folder(tessera.clone()));
        assert_eq!(decide(&device, &roots, &p.device), At::Device);
        // This device has its own; only settings aren't.
        put(&p.device.settings, "", 0);
        assert_eq!(decide(&none, &roots, &p.device), At::Folder(tessera.clone()));
        put(&p.device.saves.join("gb/b.sav"), "2", 0);
        assert_eq!(decide(&none, &roots, &p.device), At::Device);
        assert_eq!(decide(&folder, &roots, &p.device), At::Folder(tessera.clone()));

        // The card in another slot, then out: nothing is made where it was,
        // nor beside other games.
        fs::rename(p.at("card"), p.at("E")).unwrap();
        assert_eq!(decide(&folder, &[p.at("E/ROMs")], &p.device), At::Folder(p.at("E/Tessera")));
        fs::create_dir_all(p.at("other/ROMs")).unwrap();
        assert_eq!(decide(&folder, &[p.at("other/ROMs")], &p.device), At::Missing);
        assert!(!p.at("card").exists() && !p.at("other/Tessera").exists());
        assert_eq!(paths(&p.device, &folder, &At::Missing).folder(), tessera, "folders are still named from it");
    }

    #[test]
    fn whoever_used_either_of_the_old_settings_keeps_their_folder() {
        for (set, name) in [("beside_games = true", "card/Tessera"), ("game_data = 'SYNC'", "sync")] {
            let p = place();
            fs::create_dir_all(p.at("sync")).unwrap();
            let there = p.folder(name);
            put(&there.saves.join("gb/Red.sav"), "red", 0);
            // As 0.4.0 left it: the history is on the device with a folder
            // of saves.
            put(&p.device.played, "tessera played 1\ngb/Red\t9\t1\t60\n", 0);
            put(&p.device.shaders.join("a.slangp"), "shader", 0);
            let set = set.replace("SYNC", &p.at("sync").to_string_lossy());
            put(&p.device.config_file, &format!("[audio]\nvolume = 0.5\n[paths]\nroms = ['{}']\n{set}\n", p.at("card/ROMs").display()), 0);

            let roots = [p.at("card/ROMs")];
            let (to, at, _) = open(&p.device, &roots);
            assert_eq!(at, At::Folder(p.at(name)));
            let config = stored::load(&to, FIRST).config;
            assert_eq!((config.audio.volume, config.paths.roms, config.paths.folder), (0.5, roots.to_vec(), Some(p.at(name))));
            assert_eq!((config.paths.beside_games, config.paths.game_data), (None, None));
            assert!(Played::load(&to.played).is_favorite("gb/Red") && !p.device.played.exists());
            assert!(to.shaders.join("a.slangp").exists());
            copy_to_device(&to, &p.device, FIRST);
            let before = all(p.dir.path());
            assert_eq!(open(&p.device, &[]).1, At::Folder(p.at(name)), "found without the games");
            assert_eq!(all(p.dir.path()), before, "once");
        }
    }

    #[test]
    fn it_moves_between_a_device_a_card_and_a_share() {
        let p = place();
        fs::create_dir_all(p.at("share")).unwrap();
        fill(&p.device);
        let mut l = stored::load(&p.device, FIRST);
        l.config.paths.roms = vec![p.at("card/ROMs"), "/games".into()];
        stored::save(&l.config, &mut l.saved, &p.device, FIRST).unwrap();
        let (card, share) = (p.folder("card/Tessera"), p.folder("share/Tessera"));
        put(&card.folder().join("bios/scph1001.bin"), "bios", 0);
        for (from, to) in [(&p.device, &card), (&card, &share), (&share, &card), (&card, &p.device)] {
            let name = to.folder();
            let modified = time(&from.saves.join("gb/Red.sav"));
            assert_eq!(go(from, to), 5, "{name:?}");
            assert_eq!((text(&to.saves.join("gb/Red.sav")), time(&to.saves.join("gb/Red.sav"))), ("red".into(), modified));
            assert_eq!(text(&to.for_player(1).saves.join("gb/Red.sav")), "robin's red");
            assert_eq!(text(&to.for_guest_at(1).saves.join("gb/Red.sav")), "a guest's");
            assert_eq!(text(&to.shaders.join("crt/a.slangp")), "shader");
            assert_eq!(Players::load(&to.players).get(1).unwrap().name, "Robin");
            assert!(Played::load(&to.played).is_favorite("gb/Red"));
            let config = stored::load(to, FIRST).config;
            assert_eq!((config.audio.volume, config.paths.folder), (0.5, to.portable.clone()));
            assert_eq!(config.paths.roms.len(), 2, "{:?}", config.paths.roms);
            assert!(config.paths.roms.contains(&p.at("card/ROMs")));
            assert!(!has_saves(&from.folder()), "nothing is left behind");
            assert_eq!(open(&p.device, &[]).0.folder(), name);
        }
        assert!(!p.at("share/Tessera").exists());
        // BIOS files aren't moved, and are still found.
        assert_eq!(text(&p.at("card/Tessera/bios/scph1001.bin")), "bios");
        assert!(stored::load(&p.device, FIRST).config.paths.bios.contains(&p.at("card/Tessera/bios")));
    }

    #[test]
    fn games_and_bios_files_in_the_folder_come_along_if_asked() {
        let p = place();
        let (card, share) = (p.folder("card/Tessera"), p.folder("share/Tessera"));
        fs::create_dir_all(p.at("share")).unwrap();
        fill(&card);
        let mut l = stored::load(&card, FIRST);
        l.config.paths.roms = vec![p.at("card/Tessera/ROMs")];
        stored::save(&l.config, &mut l.saved, &card, FIRST).unwrap();
        // Larger than what's compared at once.
        put(&p.at("card/Tessera/ROMs/psx/Game.bin"), &"disc ".repeat(300_000), 0);
        put(&p.at("card/Tessera/bios/scph1001.bin"), "bios", 0);
        assert_eq!(beside_games(&[p.at("card/Tessera/ROMs")]), Some(p.at("card/Tessera")));
        assert_eq!(large(&card), 1_500_004);
        let mut plan = Move::new(&card, &share);
        plan.large = true;
        let copied = plan.copy().unwrap();
        assert_eq!(plan.finish(copied).unwrap(), 7);
        assert!(!p.at("card/Tessera").exists());
        let config = stored::load(&share, FIRST).config;
        assert_eq!(config.paths.roms.len(), 1);
        assert_eq!(fs::metadata(config.paths.roms[0].join("psx/Game.bin")).unwrap().len(), 1_500_000);
        let roots = tessera_session::bios_roots(&config, &share);
        assert!(roots.iter().any(|r| r.join("scph1001.bin").is_file()), "{roots:?}");
        assert_eq!(large(&share), 1_500_004);
    }

    #[test]
    fn stopped_halfway_nothing_is_lost_and_it_can_be_done_again() {
        let p = place();
        fill(&p.device);
        let card = p.folder("card/Tessera");
        let before = all(&p.device.folder());
        // Killed after the large part, one of them half written.
        Move::new(&p.device, &card).copy().unwrap();
        fs::write(card.saves.join("gb/Red.sav.tessera-part"), "re").unwrap();
        assert_eq!(all(&p.device.folder()), before);
        assert_eq!(open(&p.device, &[]).1, At::Device, "the old one is in use");
        // An error undoes the copies.
        fs::remove_dir_all(card.folder()).unwrap();
        fs::create_dir_all(card.states.join("gb/Red.auto.state")).unwrap();
        assert!(Move::new(&p.device, &card).copy().is_err());
        assert_eq!((all(&p.device.folder()), all(&card.folder()).len()), (before.clone(), 0));
        fs::remove_dir_all(card.folder()).unwrap();
        // Again over what was copied.
        Move::new(&p.device, &card).copy().unwrap();
        go(&p.device, &card);
        assert_eq!(text(&card.saves.join("gb/Red.sav")), "red");
        assert!(all(&card.folder()).keys().all(|f| !f.to_string_lossy().contains(".bak")), "the same files aren't kept twice");
    }

    #[test]
    fn two_combined_keep_the_newer_and_the_other() {
        let p = place();
        fill(&p.device);
        let card = p.folder("card/Tessera");
        put(&p.device.saves.join("gb/Mine.sav"), "mine", 0);
        put(&card.saves.join("gb/Red.sav"), "newer red", 10);
        put(&card.saves.join("gb/Red.sav.bak"), "kept before", 90);
        put(&card.states.join("gb/Red.auto.state"), "older", 90);
        put(&card.played, "tessera played 1\ngb/Red\t20\t0\t40\n", 0);
        // Number 1 there is someone else, and number 2 is Robin.
        let mut players = Players::default();
        players.add("Kit".into(), 1, 1);
        players.add("Robin".into(), 2, 2);
        players.save(&card.players).unwrap();
        put(&card.for_player(1).saves.join("gb/Red.sav"), "kit's red", 0);

        let before: Vec<Vec<u8>> = [&p.device, &card].iter().flat_map(|p| all(&p.game_data_folder()).into_iter().filter(|(f, _)| f.extension().is_some_and(|e| e != "toml" && e != "tsv")).map(|(_, d)| d)).collect();
        go(&p.device, &card);
        let after: Vec<Vec<u8>> = all(&card.folder()).into_values().collect();
        for data in before {
            assert!(after.contains(&data), "{} is lost", String::from_utf8_lossy(&data));
        }
        assert_eq!(text(&card.saves.join("gb/Red.sav")), "newer red");
        assert_eq!(text(&card.saves.join("gb/Red.sav.bak2")), "red");
        assert_eq!(text(&card.states.join("gb/Red.auto.state")), "left off");
        assert_eq!(text(&card.states.join("gb/Red.auto.state.bak")), "older");
        assert_eq!(text(&card.saves.join("gb/Mine.sav")), "mine");
        assert_eq!(text(&card.for_player(1).saves.join("gb/Red.sav")), "kit's red");
        assert_eq!(text(&card.for_player(2).saves.join("gb/Red.sav")), "robin's red");
        let played = Played::load(&card.played);
        assert_eq!((played.last_played("gb/Red"), played.is_favorite("gb/Red"), played.total_time()), (Some(20), true, 100));
    }

    #[test]
    fn using_the_one_there_leaves_the_other() {
        let p = place();
        fill(&p.device);
        let card = p.folder("card/Tessera");
        put(&card.saves.join("gb/Red.sav"), "theirs", 0);
        put(&card.settings, "[audio]\nvolume = 0.25\n", 0);
        switch(&p.device, &card);
        assert_eq!(open(&p.device, &[]).1, At::Folder(card.folder()));
        assert_eq!((text(&card.saves.join("gb/Red.sav")), text(&p.device.saves.join("gb/Red.sav"))), ("theirs".into(), "red".into()));
        assert_eq!(stored::load(&card, FIRST).config.audio.volume, 0.25);
        assert!(text(&p.device.settings.with_extension("toml.bak")).contains("volume = 0.5"));
        // The card out, and the device chosen again.
        copy_to_device(&card, &p.device, FIRST);
        fs::remove_dir_all(p.at("card")).unwrap();
        let (away, at, _) = open(&p.device, &[]);
        assert_eq!(at, At::Missing);
        switch(&away, &p.device);
        assert_eq!(open(&p.device, &[]).1, At::Device);
        assert_eq!(text(&p.device.saves.join("gb/Red.sav")), "red");
    }

    #[test]
    fn what_was_made_while_it_was_away_is_brought_back() {
        let p = place();
        fill(&p.device);
        let card = p.folder("card/Tessera");
        // Theirs is used, so there's a save on the device that isn't new.
        put(&card.saves.join("gb/Red.sav"), "card's", 600);
        put(&card.saves.join("gb/Blue.sav"), "blue", 600);
        put(&card.settings, "[audio]\nvolume = 0.25\n", 600);
        put(&card.played, "tessera played 1\ngb/Blue\t9\t1\t60\n", 600);
        switch(&p.device, &card);
        assert_eq!(open(&p.device, &[]).2, 0);
        stored::load(&card, FIRST);
        let before = all(&p.at("card/Tessera"));

        fs::rename(p.at("card"), p.at("out")).unwrap();
        let (away, at, _) = open(&p.device, &[]);
        assert_eq!(at, At::Missing);
        assert!(look(&p.device, &[]).is_none());
        // Played on the device: a game again, a new one and a new player.
        put(&away.saves.join("gb/Blue.sav"), "blue, further", 0);
        put(&away.saves.join("nes/New.sav"), "new", 0);
        let mut played = Played::load(&away.played);
        played.started("gb/Blue");
        played.add_time("gb/Blue", 40);
        let mut players = Players::load(&away.players);
        let kit = players.add("Kit".into(), 3, 3);
        players.save(&away.players).unwrap();
        put(&away.for_player(kit).saves.join("gb/Blue.sav"), "kit's blue", 0);
        let mut l = stored::load(&away, FIRST);
        assert_eq!(l.config.audio.volume, 0.25, "the device has a copy");
        l.config.audio.volume = 0.75;
        stored::save(&l.config, &mut l.saved, &away, FIRST).unwrap();
        // It's still out at the next start.
        assert_eq!(open(&p.device, &[]).1, At::Missing);
        assert!(!p.at("card").exists());

        fs::rename(p.at("out"), p.at("card")).unwrap();
        // Another device changed something meanwhile.
        let mut theirs = Players::load(&card.players);
        theirs.add("Lee".into(), 4, 4);
        theirs.save(&card.players).unwrap();
        let (to, at, n) = open(&p.device, &[]);
        assert_eq!((at, n), (At::Folder(card.folder()), 3));
        assert_eq!(text(&to.saves.join("gb/Blue.sav")), "blue, further");
        assert_eq!(text(&to.saves.join("gb/Blue.sav.bak")), "blue");
        assert_eq!(text(&to.saves.join("nes/New.sav")), "new");
        assert_eq!(text(&to.saves.join("gb/Red.sav")), "card's", "the one on the device was there before");
        let players = Players::load(&to.players);
        let id = |name: &str| players.players.iter().find(|p| p.name == name).unwrap().id;
        assert_ne!(id("Kit"), id("Lee"));
        assert_eq!(text(&to.for_player(id("Kit")).saves.join("gb/Blue.sav")), "kit's blue");
        assert_eq!(stored::load(&to, FIRST).config.audio.volume, 0.75);
        let played = text(&to.played);
        assert!(played.contains("gb/Blue\t") && played.contains("\t1\t100"), "{played}");
        for f in before.keys() {
            assert!(p.at("card/Tessera").join(f).exists(), "{}", f.display());
        }

        // Once.
        let now = all(&p.at("card/Tessera"));
        assert_eq!(open(&p.device, &[]).2, 0);
        assert_eq!(all(&p.at("card/Tessera")), now);
        assert_eq!(text(&p.device.saves.join("gb/Red.sav")), "red");
    }

    #[test]
    fn a_folder_that_cant_take_them_stays_away() {
        let p = place();
        let card = p.folder("card/Tessera");
        put(&card.saves.join("gb/Red.sav"), "red", 60);
        switch(&p.device, &card);
        open(&p.device, &[]);
        fs::rename(p.at("card"), p.at("out")).unwrap();
        let away = open(&p.device, &[]).0;
        put(&away.saves.join("gb/Blue.sav"), "blue", 0);
        fs::rename(p.at("out"), p.at("card")).unwrap();
        // In the way of the save.
        fs::create_dir_all(card.saves.join("gb/Blue.sav")).unwrap();
        assert_eq!(open(&p.device, &[]).1, At::Missing);
        assert_eq!(text(&away.saves.join("gb/Blue.sav")), "blue");
        fs::remove_dir(card.saves.join("gb/Blue.sav")).unwrap();
        assert_eq!(open(&p.device, &[]).2, 1);
        assert_eq!(text(&card.saves.join("gb/Blue.sav")), "blue");
    }
}
