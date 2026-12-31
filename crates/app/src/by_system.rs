//! Files from before each system had a folder of its own, when games of one
//! name shared a save: moving `saves/Tetris.sav` to `saves/gb/Tetris.sav`,
//! with the states and the rest, and the favorites and settings kept by the
//! same name. A file whose game isn't in the library stays until it is, or
//! until the game is started.

use std::collections::{BTreeMap, HashMap};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use tessera_loader::GameSystem;
use tessera_session::stored;
use tessera_session::storage::{self, GameFiles, Slot, key_name};

use crate::library::Entry;
use crate::{Paths, Played, State, save_config};

/// The systems with a game of each name.
#[derive(Default)]
pub struct Names(HashMap<String, Vec<&'static GameSystem>>);

impl Names {
    /// Those in the library. A name is left out while a file that has it
    /// hasn't been read: it could be of another system.
    pub fn of(entries: &[Entry]) -> Self {
        let mut names: HashMap<String, Option<Vec<_>>> = HashMap::new();
        for e in entries {
            let systems = names
                .entry(key_name(&e.files_key()).to_string())
                .or_insert_with(|| Some(Vec::new()));
            match (e.system.filter(|_| e.id.is_some()), systems.as_mut()) {
                (Some(system), Some(systems)) if !systems.contains(&system) => systems.push(system),
                (Some(_), _) => {}
                (None, _) => *systems = None,
            }
        }
        Self(
            names
                .into_iter()
                .filter_map(|(name, systems)| Some((name, systems?)))
                .collect(),
        )
    }

    /// Only a game about to start: its system, and any other in the library
    /// with a game of its name.
    fn starting(key: &str, entries: &[Entry]) -> Self {
        let Some((system, name)) = key
            .split_once('/')
            .and_then(|(s, name)| Some((GameSystem::by_id(s)?, name)))
        else {
            return Self::default();
        };
        let mut systems = vec![system];
        for other in entries
            .iter()
            .filter(|e| key_name(&e.files_key()) == name)
            .filter_map(|e| e.system)
        {
            if !systems.contains(&other) {
                systems.push(other);
            }
        }
        Self(HashMap::from([(name.to_string(), systems)]))
    }

    /// The systems of the game called `name`. Linked games' states have all
    /// their names, `A + B`, and go by the first.
    fn systems(&self, name: &str) -> &[&'static GameSystem] {
        let firsts = name.match_indices(" + ").map(|(i, _)| &name[..i]);
        std::iter::once(name)
            .chain(firsts)
            .find_map(|n| self.0.get(n))
            .map_or(&[], Vec::as_slice)
    }

    /// The keys a thing kept by `name` alone has now.
    fn keys(&self, name: &str) -> Vec<String> {
        self.systems(name)
            .iter()
            .map(|s| format!("{}/{name}", s.id))
            .collect()
    }
}

/// The name of the game a file is of, by what the folder it's in holds.
fn owner(file: &str) -> Option<&str> {
    let file = file
        .strip_suffix(".bak")
        .or_else(|| file.strip_suffix(".unreadable"))
        .unwrap_or(file);
    if let Some(name) = file
        .strip_suffix(".sav")
        .or_else(|| file.strip_suffix(".cht"))
    {
        return Some(name);
    }
    // A state is named as its picture is, and a recording as a screenshot.
    let picture = file
        .strip_suffix(".state")
        .or_else(|| file.strip_suffix(".trec"))
        .map(|f| format!("{f}.png"));
    let len = storage::picture_stem(picture.as_deref().unwrap_or(file))?.len();
    Some(&file[..len])
}

/// The system a state or recording says it's of.
fn says(path: &Path) -> Option<String> {
    let mut head = Vec::new();
    std::fs::File::open(path)
        .ok()?
        .take(64)
        .read_to_end(&mut head)
        .ok()?;
    storage::file_system(&head).map(str::to_string)
}

/// Move the files of `names` in `paths` to their systems' folders. How many
/// were.
pub fn sort_files(paths: &Paths, names: &Names) -> usize {
    let mut moved = 0;
    // The states last: they say whose the save beside them is.
    for dir in [
        &paths.saves,
        &paths.screenshots,
        &paths.cheats,
        &paths.recordings,
        &paths.states,
    ] {
        let mut files: Vec<String> = std::fs::read_dir(dir)
            .into_iter()
            .flatten()
            .flatten()
            .filter(|e| e.file_type().is_ok_and(|t| t.is_file()))
            .filter_map(|e| e.file_name().into_string().ok())
            .collect();
        // And a state after its picture.
        files.sort();
        for file in files {
            let Some(name) = owner(&file) else { continue };
            let mut systems = names.systems(name).to_vec();
            if systems.is_empty() {
                continue;
            }
            let path = dir.join(&file);
            let said = if dir == &paths.saves {
                // Where a game was left off is written with its save.
                let old = GameFiles {
                    key: name.to_string(),
                };
                says(&old.state(paths, Slot::Auto))
            } else if dir == &paths.states && file.ends_with(".png") {
                says(&path.with_extension("state"))
            } else {
                says(&path)
            };
            if let Some(id) = said {
                systems.retain(|s| s.kind.info().id == id);
            }
            let to: Vec<PathBuf> = systems.iter().map(|s| dir.join(s.id).join(&file)).collect();
            match place(&path, &to) {
                Ok(true) => moved += 1,
                Ok(false) => {}
                Err(e) => log::warn!("{} stays where it is: {e}", path.display()),
            }
        }
    }
    moved
}

/// Move `from` to `to`: a copy to each, if there are several. Of two files
/// the newer is used, and the other is kept as `.bak`. False if it stays:
/// it's nowhere to go, or older than what's there.
fn place(from: &Path, to: &[PathBuf]) -> std::io::Result<bool> {
    let time = |p: &Path| {
        std::fs::metadata(p)
            .and_then(|m| m.modified())
            .unwrap_or(SystemTime::UNIX_EPOCH)
    };
    if to.is_empty() || to.iter().any(|to| to.exists() && time(to) >= time(from)) {
        return Ok(false);
    }
    for (i, to) in to.iter().enumerate() {
        to.parent().map_or(Ok(()), std::fs::create_dir_all)?;
        let with = |end: &str| {
            let mut p = to.as_os_str().to_owned();
            p.push(end);
            PathBuf::from(p)
        };
        // Beside it first, so nothing is lost if this stops halfway.
        let new = with(".tmp");
        std::fs::copy(from, &new)?;
        let _ = std::fs::File::options()
            .write(true)
            .open(&new)
            .and_then(|f| f.set_modified(time(from)));
        if std::fs::metadata(&new)?.len() != std::fs::metadata(from)?.len() {
            std::fs::remove_file(&new)?;
            return Err(std::io::Error::other(format!(
                "copy {} came out short",
                i + 1
            )));
        }
        if to.exists() {
            std::fs::rename(to, with(".bak"))?;
        }
        std::fs::rename(&new, to)?;
    }
    std::fs::remove_file(from)?;
    Ok(true)
}

/// Give the settings of `names`' games their systems. Whether there were
/// any.
fn sort_settings(games: &mut BTreeMap<String, BTreeMap<String, String>>, names: &Names) -> bool {
    let old: Vec<String> = games
        .keys()
        .filter(|k| !k.contains('/') && !names.systems(k).is_empty())
        .cloned()
        .collect();
    for name in &old {
        let own = games.remove(name).unwrap_or_default();
        for key in names.keys(name) {
            let to = games.entry(key).or_default();
            for (k, v) in &own {
                to.entry(k.clone()).or_insert_with(|| v.clone());
            }
        }
    }
    !old.is_empty()
}

/// The keys of `name`, the ones with a save or state in `paths` first.
fn played_keys(paths: &Paths, names: &Names, name: &str) -> (Vec<String>, bool) {
    let mut keys = names.keys(name);
    let has = |key: &String| {
        let files = GameFiles { key: key.clone() };
        files.state(paths, Slot::Auto).exists() || files.battery(paths).exists()
    };
    keys.sort_by_key(|k| !has(k));
    let sure = keys.iter().filter(|k| has(k)).count() == 1;
    (keys, sure)
}

/// Sort what the library has a system for: everyone's files, favorites and
/// settings. Whether there was any that shows.
pub fn sort(st: &mut State) -> bool {
    let names = Names::of(&st.entries);
    sort_named(st, &names)
}

/// Sort what's of the game `key`, which is about to start.
pub fn sort_one(st: &mut State, key: &str) {
    let names = Names::starting(key, &st.entries);
    sort_named(st, &names);
}

fn sort_named(st: &mut State, names: &Names) -> bool {
    let (mut moved, mut news) = (0, false);
    let current = st.players.current;
    let ids: Vec<u32> = st.players.players.iter().map(|p| p.id).collect();
    for id in ids {
        let paths = st.shared.for_player(id);
        moved += sort_files(&paths, names);
        let keys = |name: &str| played_keys(&paths, names, name);
        if id == current {
            news |= st.played.give_systems(keys);
            if sort_settings(&mut st.config.games, names) {
                save_config(st);
            }
            continue;
        }
        Played::load(&paths.played).give_systems(keys);
        // Not made for a player who has none.
        if paths.settings.exists() || paths.config_file.exists() {
            let mut own = stored::load(&st.shared, id);
            if own.ok
                && sort_settings(&mut own.config.games, names)
                && let Err(e) = stored::save(&own.config, &mut own.saved, &st.shared, id)
            {
                log::warn!("cannot save {}: {e}", paths.settings.display());
            }
        }
    }
    // As many guests as one cable joins.
    for paths in (0..3).map(|n| st.shared.for_guest_at(n)) {
        moved += sort_files(&paths, names);
        Played::load(&paths.played).give_systems(|name| played_keys(&paths, names, name));
    }
    if moved > 0 {
        log::info!("{moved} files moved to their systems' folders");
        st.pictures = None;
    }
    news || moved > 0
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::library::Id;
    use std::fs;

    fn game(system: &str, name: &str, read: bool) -> Entry {
        let id = Id {
            crc32: None,
            sha1: None,
            serial: String::new(),
            region: "",
            file_name: name.into(),
            header_title: String::new(),
            dat_name: None,
            also: None,
        };
        Entry {
            name: name.into(),
            location: format!("/{system}/{name}"),
            title: name.into(),
            system: GameSystem::by_id(system),
            size: 0,
            modified: 0,
            id: read.then_some(id),
            kind: Default::default(),
            label: String::new(),
        }
    }

    fn put(dir: &Path, name: &str, data: &[u8]) {
        let path = dir.join(name);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, data).unwrap();
    }

    fn has(dir: &Path, name: &str) -> bool {
        dir.join(name).exists()
    }

    #[test]
    fn a_file_names_its_game() {
        for file in [
            "A (USA).sav",
            "A (USA).sav.bak",
            "A (USA).cht",
            "A (USA).auto.state",
            "A (USA).slot3.state.bak",
            "A (USA).auto.state.unreadable",
            "A (USA).slot3.png",
            "A (USA)-001.png",
            "A (USA)-012.trec",
        ] {
            assert_eq!(owner(file), Some("A (USA)"), "{file}");
        }
        for file in ["notes.txt", "A (USA).png", ".DS_Store"] {
            assert_eq!(owner(file), None, "{file}");
        }
    }

    #[test]
    fn old_files_go_to_their_systems() {
        let d = tempfile::tempdir().unwrap();
        let p = Paths::new(d.path(), d.path());
        let state = |id: &str| storage::wrap_state(id, b"s");
        let names = Names::of(&[
            game("gb", "Tetris.gb", true),
            game("gba", "Hawk.gba", true),
            game("megadrive", "Hawk.md", true),
            game("gba", "Aero.gba", true),
            game("snes", "Aero.sfc", true),
            game("nes", "Soon.nes", true),
            game("snes", "Soon.zip", false),
            game("gb", "Red.gb", true),
        ]);
        // One system's.
        put(&p.saves, "Tetris.sav", b"tetris");
        put(&p.saves, "Tetris.sav.bak", b"older");
        put(&p.screenshots, "Tetris-001.png", b"shot");
        put(&p.cheats, "Tetris.cht", b"cheat");
        // Where Hawk was left off says whose its save is.
        put(&p.saves, "Hawk.sav", b"hawk");
        put(&p.states, "Hawk.auto.state", &state("megadrive"));
        put(&p.states, "Hawk.auto.png", b"picture");
        put(&p.states, "Hawk.slot1.state", &state("gba"));
        // Nothing says whose Aero's is: each has it, as before.
        put(&p.saves, "Aero.sav", b"aero");
        // Not known yet, not in the library, and of a game that isn't.
        put(&p.saves, "Soon.sav", b"soon");
        put(&p.saves, "Gone.sav", b"gone");
        put(&p.saves, "Red.sav", b"another's");
        put(&p.states, "Red.auto.state", &state("gba"));
        // Two linked, by the first's.
        put(&p.states, "Tetris + Red.slot1.state", &state("gb"));

        assert_eq!(sort_files(&p, &names), 10);
        assert_eq!(fs::read(p.saves.join("gb/Tetris.sav")).unwrap(), b"tetris");
        assert!(
            has(&p.saves, "gb/Tetris.sav.bak")
                && has(&p.screenshots, "gb/Tetris-001.png")
                && has(&p.cheats, "gb/Tetris.cht")
        );
        assert!(has(&p.saves, "megadrive/Hawk.sav") && !has(&p.saves, "gba/Hawk.sav"));
        assert!(
            has(&p.states, "megadrive/Hawk.auto.state")
                && has(&p.states, "megadrive/Hawk.auto.png")
                && has(&p.states, "gba/Hawk.slot1.state")
        );
        assert!(
            has(&p.saves, "gba/Aero.sav")
                && has(&p.saves, "snes/Aero.sav")
                && !has(&p.saves, "Aero.sav")
        );
        assert!(
            has(&p.saves, "Soon.sav")
                && has(&p.saves, "Gone.sav")
                && has(&p.saves, "Red.sav")
                && has(&p.states, "Red.auto.state")
        );
        assert!(has(&p.states, "gb/Tetris + Red.slot1.state"));
        assert_eq!(sort_files(&p, &names), 0, "once");

        // Starting a game brings its save, whatever the library knows.
        assert_eq!(sort_files(&p, &Names::starting("nes/Gone", &[])), 1);
        assert!(has(&p.saves, "nes/Gone.sav"));
    }

    #[test]
    fn the_newer_of_two_saves_is_used_and_the_other_kept() {
        let d = tempfile::tempdir().unwrap();
        let p = Paths::new(d.path(), d.path());
        let names = Names::of(&[game("gb", "Tetris.gb", true)]);
        let age = |name: &str, secs: u64| {
            let f = fs::File::options()
                .write(true)
                .open(p.saves.join(name))
                .unwrap();
            f.set_modified(SystemTime::now() - std::time::Duration::from_secs(secs))
                .unwrap();
        };
        put(&p.saves, "Tetris.sav", b"old");
        put(&p.saves, "gb/Tetris.sav", b"new");
        age("Tetris.sav", 60);
        assert_eq!(sort_files(&p, &names), 0);
        assert_eq!(fs::read(p.saves.join("gb/Tetris.sav")).unwrap(), b"new");
        assert!(has(&p.saves, "Tetris.sav"), "kept where it was");
        // An older Tessera played on since.
        age("gb/Tetris.sav", 120);
        assert_eq!(sort_files(&p, &names), 1);
        assert_eq!(fs::read(p.saves.join("gb/Tetris.sav")).unwrap(), b"old");
        assert_eq!(fs::read(p.saves.join("gb/Tetris.sav.bak")).unwrap(), b"new");
    }

    #[test]
    fn favorites_time_and_settings_get_their_systems() {
        let d = tempfile::tempdir().unwrap();
        let p = Paths::new(d.path(), d.path());
        let names = Names::of(&[
            game("gba", "Aero.gba", true),
            game("snes", "Aero.sfc", true),
            game("gb", "Tetris.gb", true),
        ]);
        put(&p.states, "snes/Aero.auto.state", b"");
        fs::write(
            &p.played,
            "tessera played 1\nAero\t9\t1\t60\nTetris\t5\t0\t10\nGone\t3\t1\t0\n",
        )
        .unwrap();
        let mut played = Played::load(&p.played);
        assert!(played.give_systems(|name| played_keys(&p, &names, name)));
        let played = Played::load(&p.played);
        assert!(
            played.is_favorite("gba/Aero")
                && played.is_favorite("snes/Aero")
                && played.is_favorite("Gone")
        );
        assert_eq!(
            (
                played.last_played("snes/Aero"),
                played.last_played("gba/Aero"),
                played.last_played("gb/Tetris")
            ),
            (Some(9), None, Some(5))
        );
        assert_eq!(played.total_time(), 70);

        let own = |v: &str| BTreeMap::from([("region".to_string(), v.to_string())]);
        let mut games = BTreeMap::from([
            ("Aero".to_string(), own("pal")),
            ("gba/Aero".to_string(), own("ntsc")),
            ("Gone".to_string(), own("pal")),
        ]);
        assert!(sort_settings(&mut games, &names));
        assert_eq!(
            games,
            BTreeMap::from([
                ("gba/Aero".into(), own("ntsc")),
                ("snes/Aero".into(), own("pal")),
                ("Gone".into(), own("pal"))
            ])
        );
        assert!(!sort_settings(&mut games, &names));
    }
}
