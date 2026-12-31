//! Saves kept with the games: a `Tessera` folder beside `ROMs`, so a card
//! moved to another device has them too.
//!
//! ```text
//! <root>/ROMs/       the games (a system's folder in it counts too)
//! <root>/Tessera/    saves/, states/, screenshots/, cheats/, recordings/,
//!                    settings.toml, played.tsv, and players/<id>/ with the
//!                    same; players.toml, shaders/, skins/, dats/
//! ```

use std::path::{Path, PathBuf};

use tessera_session::Paths;
use tessera_session::config::PathSettings;
use tessera_session::players::FIRST;
use tessera_session::storage::write_atomic;
use tessera_session::stored;

use tessera_loader::folder_key;

const FOLDER: &str = "Tessera";

/// Whether to keep saves with the games, and where.
#[derive(Debug, PartialEq)]
pub enum Beside {
    /// In this folder.
    Use(PathBuf),
    No,
    /// The player wants them there, but the folder can't be used now: the
    /// card is out, or access to it was taken back.
    Missing,
}

/// The `Tessera` folder beside the `ROMs` that the game folders `roots`
/// are, are in or hold; one that's there before one that isn't.
pub fn folder(roots: &[PathBuf]) -> Option<PathBuf> {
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
        .map(|root| root.join(FOLDER))
        .collect();
    found.iter().find(|p| p.is_dir()).or(found.first()).cloned()
}

/// Whether Tessera has kept anything in `dir`: a folder that's only called
/// `Tessera` could be anything.
fn has_data(dir: &Path) -> bool {
    let holds_files = |name: &str| std::fs::read_dir(dir.join(name)).is_ok_and(|mut d| d.next().is_some());
    ["saves", "states", "players"].into_iter().any(holds_files) || ["played.tsv", "settings.toml"].iter().any(|f| dir.join(f).is_file())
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

/// What `settings` say, with the games in `roots` and Tessera's own
/// folders in `device`. Without a choice made, a folder another device
/// left is used if this one has no saves of its own to lose sight of.
pub fn decide(settings: &PathSettings, roots: &[PathBuf], device: &Paths) -> Beside {
    match settings.beside_games {
        Some(false) => Beside::No,
        Some(true) => match &settings.folder {
            Some(dir) if usable(dir) => Beside::Use(dir.clone()),
            // Not another in its place, unless it's Tessera's: the card may
            // be somewhere else now.
            last => match folder(roots).filter(|d| (last.is_none() || has_data(d)) && usable(d)) {
                Some(dir) => Beside::Use(dir),
                None => Beside::Missing,
            },
        },
        None if settings.game_data.is_some() || has_data(&device.game_data_folder()) => Beside::No,
        None => match folder(roots).filter(|d| has_data(d) && usable(d)) {
            Some(dir) => Beside::Use(dir),
            None => Beside::No,
        },
    }
}

/// `device`'s paths with the game data where `settings` and `beside` say.
pub fn paths(device: &Paths, settings: &PathSettings, beside: &Beside) -> Paths {
    let mut paths = device.clone();
    match (beside, &settings.game_data) {
        (Beside::Use(dir), _) => paths.use_portable_folder(dir),
        (Beside::No, Some(dir)) => paths.use_game_data_folder(dir),
        (Beside::Missing, _) => paths.portable = settings.folder.clone(),
        _ => {}
    }
    paths
}

/// Bring what isn't a game's along from `from` to `to`, for each of `ids`:
/// settings, players, shaders, skins and DATs. In a folder with its own
/// settings those stay, and the device's are kept as `.bak`. The device has
/// a copy, for when the folder can't be reached.
pub fn carry_over(from: &Paths, to: &Paths, ids: &[u32]) {
    let files = |p: &Paths| -> Vec<PathBuf> { ids.iter().map(|id| p.for_player(*id).settings).chain([p.players.clone()]).collect() };
    for (from, dest) in files(from).into_iter().zip(files(to)) {
        let Ok(data) = std::fs::read(&from) else { continue };
        if from == dest {
            continue;
        }
        let there = std::fs::read(&dest).ok();
        let done = match there {
            // Back to the device: the folder's are the newer.
            _ if to.portable.is_none() => write_atomic(&dest, &data).and_then(|()| std::fs::remove_file(&from)),
            None => write_atomic(&dest, &data),
            Some(own) if own != data => write_atomic(&from.with_extension("toml.bak"), &data),
            Some(_) => Ok(()),
        };
        if let Err(e) = done {
            log::warn!("bringing {} along: {e}", from.display());
        }
    }
    if let Err(e) = tessera_session::move_dirs(&[(&from.shaders, &to.shaders), (&from.skins, &to.skins), (&from.dats, &to.dats)]) {
        log::warn!("bringing the shaders and skins along: {e}");
    }
}

/// Use the settings in `to` instead of those in `from` from now on, as
/// `chosen` says, bringing them along if there are none.
pub fn settle(from: &Paths, to: &Paths, chosen: PathSettings, ids: &[u32]) {
    // The game folders, before the file that names them from its own place
    // is in another.
    let mut mine = stored::load(from, FIRST).config.paths;
    if to.settings != from.settings {
        let has_own = to.portable.is_some() && to.settings.exists();
        carry_over(from, to, ids);
        if has_own {
            let there = stored::load(to, FIRST).config.paths;
            for (mine, there) in [(&mut mine.roms, there.roms), (&mut mine.bios, there.bios)] {
                mine.extend(there.into_iter().filter(|p| !mine.contains(p)).collect::<Vec<_>>());
            }
        }
    }
    let mut main = stored::load(to, FIRST);
    let own = &mut main.config.paths;
    (own.roms, own.bios) = (mine.roms, mine.bios);
    (own.beside_games, own.game_data, own.folder) = (chosen.beside_games, chosen.game_data, to.portable.clone());
    if main.ok
        && let Err(e) = stored::save(&main.config, &mut main.saved, to, FIRST)
    {
        log::warn!("cannot save the settings: {e}");
    }
}

/// Keep the device's copy of player `id`'s settings, and of the players.
pub fn copy_to_device(shared: &Paths, device: &Paths, id: u32) {
    if shared.settings == device.settings {
        return;
    }
    for (from, to) in [(shared.for_player(id).settings, device.for_player(id).settings), (shared.players.clone(), device.players.clone())] {
        if let Ok(data) = std::fs::read(&from)
            && std::fs::read(&to).ok().as_ref() != Some(&data)
            && let Err(e) = write_atomic(&to, &data)
        {
            log::warn!("copying {} to the device: {e}", from.display());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dir(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("tessera-beside-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn the_folder_is_beside_roms_however_the_games_were_added() {
        let d = dir("where");
        std::fs::create_dir_all(d.join("card/ROMs/psx")).unwrap();
        std::fs::create_dir_all(d.join("games")).unwrap();
        let card = Some(d.join("card/Tessera"));
        for root in ["card", "card/ROMs", "card/ROMs/psx"] {
            assert_eq!(folder(&[d.join("games"), d.join(root)]), card, "{root}");
        }
        assert_eq!(folder(&[d.join("games")]), None);
        // One that's there goes before one that would be made.
        std::fs::create_dir_all(d.join("other/roms")).unwrap();
        std::fs::create_dir_all(d.join("other/Tessera")).unwrap();
        assert_eq!(folder(&[d.join("card"), d.join("other/roms")]), Some(d.join("other/Tessera")));
        std::fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn a_choice_is_kept_and_a_card_from_elsewhere_just_works() {
        let d = dir("decide");
        let roms = d.join("card/ROMs");
        let tessera = d.join("card/Tessera");
        std::fs::create_dir_all(&roms).unwrap();
        let roots = [roms.clone()];
        let device = Paths::new(&d.join("device"), &d.join("device"));
        let set = |beside_games| PathSettings { beside_games, ..Default::default() };

        // Nothing there yet, or a folder that isn't Tessera's.
        assert_eq!(decide(&set(None), &roots, &device), Beside::No);
        std::fs::create_dir_all(tessera.join("src")).unwrap();
        assert_eq!(decide(&set(None), &roots, &device), Beside::No);
        // Another device's saves.
        std::fs::create_dir_all(tessera.join("saves")).unwrap();
        assert_eq!(decide(&set(None), &roots, &device), Beside::No, "an empty folder");
        std::fs::write(tessera.join("saves/a.sav"), b"1").unwrap();
        assert_eq!(decide(&set(None), &roots, &device), Beside::Use(tessera.clone()));
        assert_eq!(decide(&set(Some(false)), &roots, &device), Beside::No);
        let moved = PathSettings { game_data: Some(d.join("sync")), ..Default::default() };
        assert_eq!(decide(&moved, &roots, &device), Beside::No);
        // This device has its own.
        std::fs::create_dir_all(&device.saves).unwrap();
        std::fs::write(device.saves.join("b.sav"), b"2").unwrap();
        assert_eq!(decide(&set(None), &roots, &device), Beside::No);
        assert_eq!(decide(&set(Some(true)), &roots, &device), Beside::Use(tessera.clone()));

        // The card taken out: nothing is made where it was.
        std::fs::remove_dir_all(d.join("card")).unwrap();
        assert_eq!(decide(&set(Some(true)), &roots, &device), Beside::Missing);
        // Nor is one made beside other games in its place.
        let other = [d.join("other/ROMs")];
        std::fs::create_dir_all(&other[0]).unwrap();
        let last = PathSettings { folder: Some(tessera.clone()), ..set(Some(true)) };
        assert_eq!(decide(&last, &other, &device), Beside::Missing);
        assert_eq!(paths(&device, &last, &Beside::Missing).portable, Some(tessera));
        assert!(!d.join("card").exists());
        std::fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn turning_it_on_and_off_keeps_the_settings_and_the_game_folders() {
        let d = tempfile::tempdir().unwrap();
        let device = Paths::new(&d.path().join("device"), &d.path().join("device"));
        let mut card = device.clone();
        card.use_portable_folder(&d.path().join("card/Tessera"));
        let mut l = stored::load(&device, FIRST);
        l.config.audio.volume = 0.5;
        // One is beside the device's folder too, one is neither's.
        l.config.paths.roms = vec![d.path().join("card/ROMs"), "/games".into()];
        stored::save(&l.config, &mut l.saved, &device, FIRST).unwrap();
        let read = |p: &Path| std::fs::read_to_string(p).unwrap();

        settle(&device, &card, PathSettings { beside_games: Some(true), ..Default::default() }, &[FIRST]);
        let on = stored::load(&card, FIRST).config;
        assert_eq!((on.audio.volume, on.paths.roms.len(), on.paths.folder), (0.5, 2, Some(d.path().join("card/Tessera"))));
        assert!(on.paths.roms.contains(&d.path().join("card/ROMs")));
        assert!(read(&card.settings).contains("\"../ROMs\"") && !read(&device.config_file).contains("card/ROMs"));

        settle(&card, &device, PathSettings { beside_games: Some(false), ..Default::default() }, &[FIRST]);
        let off = stored::load(&device, FIRST).config;
        assert_eq!((off.audio.volume, off.paths.beside_games, off.paths.folder), (0.5, Some(false), None));
        assert_eq!(off.paths.roms, l.config.paths.roms);
        assert!(!read(&device.settings).contains("\"../ROMs\""));

        // On a card that has settings: those, and this device's folders too.
        let mut other = device.clone();
        other.use_portable_folder(&d.path().join("card2/Tessera"));
        write_atomic(&other.settings, b"[audio]\nvolume = 0.25\n[paths]\nroms = [\"../ROMs\"]\n").unwrap();
        settle(&device, &other, PathSettings { beside_games: Some(true), ..Default::default() }, &[FIRST]);
        let there = stored::load(&other, FIRST).config;
        assert_eq!((there.audio.volume, there.paths.roms.len()), (0.25, 3));
    }

    #[test]
    fn settings_players_and_shaders_come_along_and_back() {
        let d = tempfile::tempdir().unwrap();
        let device = Paths::new(&d.path().join("device"), &d.path().join("device"));
        let mut card = device.clone();
        card.use_portable_folder(&d.path().join("card/Tessera"));
        let put = |p: &Path, text: &str| write_atomic(p, text.as_bytes()).unwrap();
        let read = |p: &Path| std::fs::read_to_string(p).unwrap_or_default();
        put(&device.settings, "mine");
        put(&device.for_player(1).settings, "robin's");
        put(&device.players, "players");
        put(&device.shaders.join("crt/a.slangp"), "shader");

        carry_over(&device, &card, &[0, 1]);
        assert_eq!((read(&card.settings), read(&card.for_player(1).settings), read(&card.players)), ("mine".into(), "robin's".into(), "players".into()));
        assert_eq!(read(&card.shaders.join("crt/a.slangp")), "shader");
        assert_eq!(read(&device.settings), "mine", "a copy, for when the card is out");
        assert!(!device.shaders.join("crt/a.slangp").exists());

        // Another device changed the card's: they stay, and so do these.
        put(&card.settings, "changed");
        carry_over(&device, &card, &[0, 1]);
        assert_eq!((read(&card.settings), read(&device.settings.with_extension("toml.bak"))), ("changed".into(), "mine".into()));
        copy_to_device(&card, &device, 0);
        assert_eq!(read(&device.settings), "changed");

        put(&card.settings, "last");
        carry_over(&card, &device, &[0, 1]);
        assert_eq!((read(&device.settings), read(&device.for_player(1).settings)), ("last".into(), "robin's".into()));
        assert!(!card.settings.exists() && !card.players.exists());
        assert_eq!(read(&device.shaders.join("crt/a.slangp")), "shader");
    }

    #[test]
    fn everyones_game_data_and_history_go_there() {
        let device = Paths::new(Path::new("c"), Path::new("d"));
        let moved = PathSettings { game_data: Some("sync".into()), ..Default::default() };
        let p = paths(&device, &moved, &Beside::Use("card/Tessera".into()));
        assert_eq!((p.saves.clone(), p.played.clone()), ("card/Tessera/saves".into(), "card/Tessera/played.tsv".into()));
        let other = p.for_player(2);
        assert_eq!((other.states, other.played), ("card/Tessera/players/2/states".into(), "card/Tessera/players/2/played.tsv".into()));
        // The device's own stay on it.
        assert_eq!((p.config_file, p.bios, p.library_ids), (device.config_file.clone(), device.bios.clone(), device.library_ids.clone()));
        assert_eq!(other.config_file, Path::new("c/players/2/config.toml"));

        assert_eq!(paths(&device, &moved, &Beside::No).saves, Path::new("sync/saves"));
        assert_eq!(paths(&device, &moved, &Beside::Missing).saves, device.saves);
    }
}
