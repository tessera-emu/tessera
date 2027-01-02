//! The settings' two files. `settings.toml` is in the Tessera folder and
//! goes where it goes: controls, picture, each system's and game's, and the
//! game folders beside it. `config.toml` stays on the device: its window,
//! its sound and folders that are only there.
//!
//! Only what was changed is written, into the files as they are by then, so
//! what another device changed or a newer version added is kept.

use std::path::{Component, Path, PathBuf};

use toml::{Table, Value};

use crate::config::Config;
use crate::players::FIRST;
use crate::storage::{Paths, write_atomic};

/// What each file has of the settings, as last read or written.
#[derive(Debug, Clone, Default)]
pub struct Saved {
    device: Table,
    folder: Table,
}

/// A player's settings as read.
#[derive(Debug, Default)]
pub struct Loaded {
    pub config: Config,
    pub saved: Saved,
    /// Whether they may be saved: a file that couldn't be read is left as
    /// it is.
    pub ok: bool,
}

/// Player `id`'s settings, with what everyone shares from the first
/// player's. `shared` is the first player's paths. Files that aren't there
/// are made, from the one there was before there were two.
pub fn load(shared: &Paths, id: u32) -> Loaded {
    if id == FIRST { load_first(shared) } else { load_other(shared, id) }
}

/// Only what's on the device, which says where the rest is.
pub fn on_device(shared: &Paths) -> Config {
    read(&shared.config_file).ok().flatten().unwrap_or_default().1
}

fn load_first(paths: &Paths) -> Loaded {
    let (device, folder) = match (read(&paths.config_file), read(&paths.settings)) {
        (Ok(device), Ok(folder)) => (device, folder),
        // What could be read is used.
        (device, folder) => {
            let mut config = folder.ok().flatten().map(|(_, c)| c).unwrap_or_default();
            config.share_from(&device.ok().flatten().unwrap_or_default().1);
            return Loaded { config, ..Default::default() };
        }
    };
    let was = device.clone().unwrap_or_default();
    let mut config = folder.as_ref().map_or_else(|| was.1.clone(), |(_, c)| c.clone());
    let there = std::mem::take(&mut config.paths);
    config.share_from(&was.1);
    if folder.is_some() {
        for (all, own) in [(&mut config.paths.roms, there.roms), (&mut config.paths.bios, there.bios)] {
            let mut found: Vec<PathBuf> = own.iter().map(|p| from_folder(&paths.folder(), p)).collect();
            found.extend(all.drain(..).filter(|p| !found.contains(p)).collect::<Vec<_>>());
            *all = found;
        }
    }
    if let Some(dir) = &paths.portable {
        config.paths.folder = Some(dir.clone());
        (config.paths.beside_games, config.paths.game_data) = (None, None);
    }

    let Ok(now) = parts(&config, paths, FIRST) else { return Loaded { config, ..Default::default() } };
    // The folder's own list of folders may be missing one this device had.
    let mut before = now.folder.clone();
    match &folder {
        Some((_, c)) => _ = before.insert("paths".into(), folders_table(&c.paths.roms, &c.paths.bios)),
        None => before.clear(),
    }
    let mut done = write_changes(&paths.settings, &before, &now.folder);
    // Then they needn't be on the device too.
    if done.is_ok() {
        if ["input", "video", "emulation", "systems", "games", "touch"].iter().any(|k| was.0.contains_key(*k)) {
            done = std::fs::copy(&paths.config_file, paths.config_file.with_extension("toml.bak")).map(drop);
        }
        let all = if device.is_some() { Table::try_from(&was.1).unwrap_or_default() } else { Table::new() };
        done = done.and_then(|()| write_changes(&paths.config_file, &all, &now.device));
    }
    if let Err(e) = done {
        log::warn!("cannot write the settings: {e}");
    }
    Loaded { config, saved: now, ok: true }
}

fn load_other(shared: &Paths, id: u32) -> Loaded {
    let paths = shared.for_player(id);
    let found = read(&paths.settings).and_then(|own| if own.is_none() { read(&paths.config_file) } else { Ok(own) });
    let ok = found.is_ok();
    let mut config = found.ok().flatten().unwrap_or_default().1;
    config.share_from(&load_first(shared).config);
    let saved = parts(&config, shared, id).unwrap_or_default();
    if ok
        && !paths.settings.exists()
        && let Err(e) = write_changes(&paths.settings, &Table::new(), &saved.folder)
    {
        log::warn!("cannot write {}: {e}", paths.settings.display());
    }
    Loaded { config, saved, ok }
}

/// Write what changed in `config`, player `id`'s, since `saved`.
pub fn save(config: &Config, saved: &mut Saved, shared: &Paths, id: u32) -> std::io::Result<()> {
    let now = parts(config, shared, id).map_err(std::io::Error::other)?;
    write_changes(&shared.for_player(id).settings, &saved.folder, &now.folder)?;
    saved.folder = now.folder;
    write_changes(&shared.config_file, &saved.device, &now.device)?;
    saved.device = now.device;
    Ok(())
}

/// Write what was changed in the settings at `from` since they were
/// `before` to those at `to`.
pub fn bring(before: &str, from: &Path, to: &Path) -> std::io::Result<()> {
    let table = |text: &str| text.parse::<Table>().map_err(std::io::Error::other);
    write_changes(to, &table(before)?, &table(&std::fs::read_to_string(from)?)?)
}

/// A settings file's contents, `None` if there's none.
fn read(path: &Path) -> Result<Option<(Table, Config)>, ()> {
    let failed = |e: &dyn std::fmt::Display| log::error!("{}: {e}; using defaults (file left untouched)", path.display());
    let text = match std::fs::read_to_string(path) {
        Ok(text) => text,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => {
            failed(&e);
            return Err(());
        }
    };
    let table: Table = text.parse().map_err(|e| failed(&e))?;
    let mut config: Config = toml::from_str(&text).map_err(|e| failed(&e))?;
    config.update();
    Ok(Some((table, config)))
}

/// What goes in each file.
fn parts(config: &Config, paths: &Paths, id: u32) -> Result<Saved, toml::ser::Error> {
    let mut folder = Table::try_from(config)?;
    let mut device = Table::new();
    for (table, keys) in [("general", &["check_updates", "find_games", "setup_pending"][..]), ("audio", &["device", "latency_ms"])] {
        if let Some(Value::Table(from)) = folder.get_mut(table) {
            let own = keys.iter().filter_map(|k| from.remove_entry(*k)).collect();
            device.insert(table.into(), Value::Table(own));
        }
    }
    for table in ["window", "paths"] {
        device.extend(folder.remove_entry(table));
    }
    if id != FIRST {
        return Ok(Saved { device: Table::new(), folder });
    }
    let split = |all: &[PathBuf]| -> (Vec<PathBuf>, Vec<PathBuf>) {
        let (mut here, mut there) = (Vec::new(), Vec::new());
        for p in all {
            match to_folder(&paths.folder(), p) {
                Some(p) => there.push(p),
                None => here.push(p.clone()),
            }
        }
        (here, there)
    };
    let ((roms, own_roms), (bios, own_bios)) = (split(&config.paths.roms), split(&config.paths.bios));
    folder.insert("paths".into(), folders_table(&own_roms, &own_bios));
    if let (Some(Value::Table(to)), Value::Table(lists)) = (device.get_mut("paths"), folders_table(&roms, &bios)) {
        to.extend(lists);
    }
    Ok(Saved { device, folder })
}

fn folders_table(roms: &[PathBuf], bios: &[PathBuf]) -> Value {
    let list = |all: &[PathBuf]| Value::Array(all.iter().map(|p| Value::String(p.to_string_lossy().into_owned())).collect());
    Value::Table(Table::from_iter([("roms".to_string(), list(roms)), ("bios".to_string(), list(bios))]))
}

/// `path` as it's written in the Tessera folder `dir`, if it's in it or
/// beside it: `../ROMs`, whatever the card is called on another device.
fn to_folder(dir: &Path, path: &Path) -> Option<PathBuf> {
    let (up, rest) = match path.strip_prefix(dir) {
        Ok(rest) => (".", rest),
        Err(_) => ("..", path.strip_prefix(dir.parent()?).ok()?),
    };
    let parts = rest.components().map(|c| c.as_os_str().to_str()).collect::<Option<Vec<_>>>()?;
    Some([&[up][..], &parts].concat().join("/").into())
}

/// Where `path`, written in the Tessera folder `dir`, is.
fn from_folder(dir: &Path, path: &Path) -> PathBuf {
    if path.is_absolute() {
        return path.to_path_buf();
    }
    let mut out = dir.to_path_buf();
    for part in path.components() {
        match part {
            Component::ParentDir => _ = out.pop(),
            Component::Normal(name) => out.push(name),
            _ => {}
        }
    }
    out
}

/// Write to `path` what differs in `now` from `before`, which is what the
/// file had when it was read or written; empty if it wasn't there.
fn write_changes(path: &Path, before: &Table, now: &Table) -> std::io::Result<()> {
    if before == now {
        return Ok(());
    }
    // A card that was taken out isn't made a folder.
    if !before.is_empty() && !path.parent().is_some_and(Path::is_dir) {
        return Err(std::io::Error::new(std::io::ErrorKind::NotFound, format!("{} is gone", path.display())));
    }
    let table = match std::fs::read_to_string(path) {
        Ok(text) => {
            let was: Table = text.parse().map_err(std::io::Error::other)?;
            let mut table = was.clone();
            merge(&mut table, before, now);
            if table == was {
                return Ok(());
            }
            table
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => now.clone(),
        Err(e) => return Err(e),
    };
    write_atomic(path, toml::to_string_pretty(&table).map_err(std::io::Error::other)?.as_bytes())
}

fn merge(into: &mut Table, before: &Table, now: &Table) {
    for (key, value) in now {
        let old = before.get(key);
        if old == Some(value) {
            continue;
        }
        let Value::Table(value) = value else {
            into.insert(key.clone(), value.clone());
            continue;
        };
        let none = Table::new();
        let old = old.and_then(Value::as_table).unwrap_or(&none);
        if let Value::Table(own) = into.entry(key.clone()).or_insert_with(|| Value::Table(Table::new())) {
            merge(own, old, value);
        }
    }
    into.retain(|key, _| now.contains_key(key) || !before.contains_key(key));
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::input::Action;
    use std::fs;

    fn set(config: &mut Config, system: &str, key: &str, value: &str) {
        config.systems.entry(system.into()).or_default().insert(key.into(), value.into());
    }

    #[test]
    fn a_folder_copied_elsewhere_has_the_settings_and_its_folders() {
        let d = tempfile::tempdir().unwrap();
        let here = |card: &str, device: &str| {
            let mut p = Paths::new(&d.path().join(device), &d.path().join(device));
            p.use_portable_folder(&d.path().join(card).join("Tessera"));
            p
        };
        let a = here("card", "a");
        let mut l = load(&a, FIRST);
        assert!(l.ok);
        l.config.input.bindings.insert("start".into(), vec!["Key:Space".into()]);
        set(&mut l.config, "gb", "shader", "handheld/lcd.slangp");
        l.config.paths.roms = vec![d.path().join("card/ROMs"), "/elsewhere/games".into(), a.folder().join("roms")];
        l.config.paths.bios = vec![d.path().join("card")];
        l.config.window.fullscreen = true;
        l.config.audio.latency_ms = 90;
        save(&l.config, &mut l.saved, &a, FIRST).unwrap();
        let mut again = load(&a, FIRST).config;
        assert_eq!(again.paths.roms.len(), 3);
        again.paths.roms.sort();
        l.config.paths.roms.sort();
        l.config.paths.folder = Some(a.folder());
        assert_eq!(again, l.config);

        fs::create_dir_all(d.path().join("E/Tessera")).unwrap();
        fs::copy(&a.settings, d.path().join("E/Tessera/settings.toml")).unwrap();
        let text = fs::read_to_string(&a.settings).unwrap();
        assert!(!text.contains("elsewhere") && !text.contains("[window]") && !text.contains("latency"), "{text}");
        let b = load(&here("E", "b"), FIRST).config;
        assert_eq!(b.bindings_for(Action::Start), ["Key:Space"]);
        assert_eq!(b.systems["gb"]["shader"], "handheld/lcd.slangp");
        assert_eq!(b.paths.roms, [d.path().join("E/ROMs"), d.path().join("E/Tessera/roms")]);
        assert_eq!(b.paths.bios, [d.path().join("E")]);
        assert!(!b.window.fullscreen && b.audio.latency_ms == 64, "the device's own");
    }

    #[test]
    fn two_that_change_different_settings_both_keep_theirs() {
        let d = tempfile::tempdir().unwrap();
        let p = Paths::new(d.path(), d.path());
        let mut one = load(&p, FIRST);
        one.config.input.profiles.entry("Old".into()).or_default();
        save(&one.config, &mut one.saved, &p, FIRST).unwrap();
        let mut two = load(&p, FIRST);
        // A newer version's setting.
        let text = fs::read_to_string(&p.settings).unwrap();
        fs::write(&p.settings, text.replace("[general]", "[general]\nfrom_later = 7")).unwrap();

        set(&mut one.config, "gb", "palette", "gray");
        one.config.input.bindings.insert("start".into(), vec!["Key:Space".into()]);
        one.config.input.profiles.clear();
        save(&one.config, &mut one.saved, &p, FIRST).unwrap();
        set(&mut two.config, "gb", "startup", "off");
        two.config.audio.volume = 0.5;
        two.config.window.fullscreen = true;
        save(&two.config, &mut two.saved, &p, FIRST).unwrap();

        let both = load(&p, FIRST).config;
        assert_eq!((both.systems["gb"]["palette"].as_str(), both.systems["gb"]["startup"].as_str()), ("gray", "off"));
        assert_eq!(both.bindings_for(Action::Start), ["Key:Space"]);
        assert!(both.audio.volume == 0.5 && both.window.fullscreen && both.input.profiles.is_empty());
        assert!(fs::read_to_string(&p.settings).unwrap().contains("from_later = 7"));
    }

    #[test]
    fn the_one_file_there_was_becomes_two() {
        let d = tempfile::tempdir().unwrap();
        let mut p = Paths::new(&d.path().join("device"), &d.path().join("device"));
        let mut old = Config::default();
        set(&mut old, "gb", "palette", "gray");
        old.paths.roms = vec![d.path().join("card/ROMs"), "/other".into()];
        old.window.borderless = true;
        let text = toml::to_string_pretty(&old).unwrap();
        write_atomic(&p.config_file, text.as_bytes()).unwrap();
        let mut robin = Config::default();
        robin.general.auto_resume = false;
        write_atomic(&p.for_player(1).config_file, toml::to_string_pretty(&robin).unwrap().as_bytes()).unwrap();

        p.use_portable_folder(&d.path().join("card/Tessera"));
        let l = load(&p, FIRST);
        assert!(l.ok);
        assert_eq!((l.config.systems, l.config.paths.roms), (old.systems, old.paths.roms));
        assert!(l.config.window.borderless);
        assert_eq!(fs::read_to_string(d.path().join("device/config.toml.bak")).unwrap(), text);
        let device = fs::read_to_string(&p.config_file).unwrap();
        assert!(!device.contains("palette") && !device.contains("card/ROMs") && device.contains("/other"), "{device}");
        assert_eq!(on_device(&p).paths.folder, Some(p.folder()), "it can be found again");

        let own = load(&p, 1).config;
        assert!(!own.general.auto_resume && own.window.borderless && own.paths.roms.len() == 2);
        let text = fs::read_to_string(p.for_player(1).settings).unwrap();
        assert!(!text.contains("[paths]") && !text.contains("[window]"), "{text}");
    }

    #[test]
    fn a_broken_file_is_left_alone_and_a_missing_card_isnt_made() {
        let d = tempfile::tempdir().unwrap();
        let mut p = Paths::new(&d.path().join("device"), &d.path().join("device"));
        p.use_portable_folder(&d.path().join("card/Tessera"));
        let mut l = load(&p, FIRST);
        fs::remove_dir_all(d.path().join("card")).unwrap();
        l.config.audio.volume = 0.5;
        assert!(save(&l.config, &mut l.saved, &p, FIRST).is_err());
        assert!(!d.path().join("card").exists());

        write_atomic(&p.settings, b"this is = = not toml").unwrap();
        assert!(!load(&p, FIRST).ok);
        assert_eq!(fs::read(&p.settings).unwrap(), b"this is = = not toml");
    }
}
