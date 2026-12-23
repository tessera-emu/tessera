//! Saves kept with the games: a `Tessera` folder beside `ROMs`, so a card
//! moved to another device has them too.
//!
//! ```text
//! <root>/ROMs/       the games (a system's folder in it counts too)
//! <root>/Tessera/    saves/, states/, screenshots/, cheats/, recordings/,
//!                    played.tsv, and players/<id>/ with the same
//! ```

use std::path::{Path, PathBuf};

use tessera_session::Paths;
use tessera_session::config::PathSettings;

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
    ["saves", "states", "players"].into_iter().any(holds_files) || dir.join("played.tsv").is_file()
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
        Some(true) => match folder(roots).filter(|d| usable(d)) {
            Some(dir) => Beside::Use(dir),
            None => Beside::Missing,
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
        _ => {}
    }
    paths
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
        assert!(!d.join("card").exists());
        std::fs::remove_dir_all(&d).unwrap();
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
