//! Moving battery saves between Tessera and RetroArch: `tessera
//! import-saves` and `tessera export-saves`, and the rows in Settings ›
//! Folders.
//!
//! RetroArch keeps a game's save as `<game>.srm`, plus `<game>.rtc` for a
//! cartridge clock, named after the game's file (inside its zip, if it's
//! in one), as Tessera names its `.sav`. With "Sort saves into folders by
//! core name" on, as it is by default, they're in a folder per core:
//! `saves/Gambatte/`. Each system converts between its cores' saves
//! and Tessera's ([`Core`]); what the Game Boy's do with the clock is in
//! `tessera_gb::retroarch`.

use std::collections::{HashMap, HashSet};
use std::io::{self, Read};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use anyhow::{Context, Result, bail};
use tessera_core::CoreSave;
use tessera_loader::{Core, SystemKind};
use tessera_session::storage::{GameFiles, key_name, replace_save, write_atomic};

use crate::Paths;
use crate::library::{Entry, GameFolders, listed};

/// A file in a [`SaveFolder`].
#[derive(Debug, Clone, PartialEq)]
pub struct SaveFile {
    /// The folder it's in: empty directly in the save folder, else the name
    /// of the folder in it.
    pub folder: String,
    pub name: String,
    /// Seconds since 1970; 0 if not known.
    pub modified: u64,
    /// Where it is, in the platform's terms; only handed back to
    /// [`SaveFolder::read`].
    pub location: String,
}

/// Another emulator's saves folder, picked by the player: a path on
/// desktop, a folder granted through the system's picker on Android.
pub trait SaveFolder: Send {
    /// Its name, to show.
    fn name(&self) -> String;

    /// The files in it, and in the folders directly inside it.
    fn list(&self) -> io::Result<Vec<SaveFile>>;

    fn read(&self, file: &SaveFile) -> io::Result<Vec<u8>>;

    /// Write a file directly in it, replacing one of that name.
    fn write(&self, name: &str, data: &[u8]) -> io::Result<()>;

    /// Where it is, if that can be told.
    fn path(&self) -> Option<PathBuf> {
        None
    }
}

/// The system's folder picker, where it answers later rather than at once
/// (Android's): [`ask`](Self::ask) shows it, and [`picked`](Self::picked)
/// then gives the folder, once, when there is one.
pub trait SaveFolderPicker {
    /// Show it; at RetroArch's folder of saves, if that's what it's for.
    fn ask(&self, retroarch: bool);

    fn picked(&self) -> Option<Box<dyn SaveFolder>>;
}

/// A folder on disk.
pub struct DirSaveFolder(pub PathBuf);

fn secs(t: io::Result<SystemTime>) -> u64 {
    t.ok().and_then(|t| t.duration_since(UNIX_EPOCH).ok()).map_or(0, |d| d.as_secs())
}

impl SaveFolder for DirSaveFolder {
    fn name(&self) -> String {
        self.0.display().to_string()
    }

    fn list(&self) -> io::Result<Vec<SaveFile>> {
        let mut out = Vec::new();
        let add = |dir: &Path, folder: &str, out: &mut Vec<SaveFile>| -> io::Result<Vec<(PathBuf, String)>> {
            let mut dirs = Vec::new();
            for entry in std::fs::read_dir(dir)? {
                let entry = entry?;
                let name = entry.file_name().to_string_lossy().into_owned();
                let meta = entry.metadata()?;
                if meta.is_dir() {
                    dirs.push((entry.path(), name));
                } else {
                    let location = entry.path().to_string_lossy().into_owned();
                    out.push(SaveFile { folder: folder.into(), name, modified: secs(meta.modified()), location });
                }
            }
            Ok(dirs)
        };
        for (dir, name) in add(&self.0, "", &mut out)? {
            // A folder that can't be read is left out, as RetroArch would.
            let _ = add(&dir, &name, &mut out);
        }
        Ok(out)
    }

    fn read(&self, file: &SaveFile) -> io::Result<Vec<u8>> {
        std::fs::read(&file.location)
    }

    fn write(&self, name: &str, data: &[u8]) -> io::Result<()> {
        write_atomic(&self.0.join(name), data)
    }
}

/// How to import or export.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Options {
    /// The core the saves are for, by name ([`Core::names`]): required for
    /// export; for import, only when neither the folder's name nor the clock
    /// file's size tells.
    pub core: Option<&'static str>,
    /// Import: replace Tessera saves newer than RetroArch's.
    pub replace_newer: bool,
    /// Say what would be done, and do nothing.
    pub dry_run: bool,
}

/// What an import or export did: a line for each save, and how many of
/// each outcome.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Report {
    pub lines: Vec<String>,
    /// Saves imported or exported.
    pub moved: usize,
    /// Tessera saves kept because they were newer.
    pub kept: usize,
    /// Saves left alone: no game for them, or one that couldn't be read.
    pub skipped: usize,
}

impl Report {
    /// One line for a toast: "Imported 3 saves; 1 newer kept; 2 skipped".
    pub fn summary(&self, verb: &str) -> String {
        let saves = |n: usize| if n == 1 { "1 save".to_string() } else { format!("{n} saves") };
        let mut s = format!("{verb} {}", saves(self.moved));
        if self.kept > 0 {
            s.push_str(&format!("; {} newer kept", self.kept));
        }
        if self.skipped > 0 {
            s.push_str(&format!("; {} skipped", self.skipped));
        }
        s
    }
}

pub const USAGE: &str = "\
Usage:
  tessera import-saves <RetroArch saves folder> [--core <core>] [--replace-newer] [--dry-run]
  tessera export-saves <folder> --core <core> [--dry-run]

Cores: Gambatte, SameBoy, mGBA, Gearboy (Game Boy); FCEUmm, Nestopia,
Mesen, QuickNES (NES). Export writes the saves of the games the core
plays. Import finds the core from each save's folder (RetroArch sorts saves
into a folder per core) or its clock file; --core is needed only when
neither tells. Import never replaces a Tessera save that's newer than
RetroArch's unless --replace-newer is given, and keeps the one it replaces
as <game>.sav.bak.";

/// Read the arguments after the command's name: the folder, and how.
pub fn parse(args: &[String]) -> Result<(PathBuf, Options)> {
    let mut folder = None;
    let mut opts = Options::default();
    let mut args = args.iter();
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--core" => {
                let name = args.next().context("--core needs a core's name")?;
                opts.core = Some(Core::named(name).with_context(|| format!("no core called {name}"))?);
            }
            "--replace-newer" => opts.replace_newer = true,
            "--dry-run" => opts.dry_run = true,
            a if a.starts_with("--") => bail!("unknown option {a}"),
            a if folder.is_none() => folder = Some(PathBuf::from(a)),
            a => bail!("one folder only ({a})"),
        }
    }
    Ok((folder.context("which folder?")?, opts))
}

/// The library's games, each with the name its saves have
/// ([`GameFiles::key`]).
struct Library {
    games: Vec<Entry>,
    keys: Vec<String>,
    /// Each game's key is its saves' name: an unread zip's isn't until
    /// it's been looked into, since saves are named after the file inside.
    known: Vec<bool>,
    all_known: bool,
}

impl Library {
    /// The games in `folders` now.
    fn list(folders: &dyn GameFolders, paths: &Paths) -> Library {
        let games = listed(folders, paths);
        let keys = games.iter().map(Entry::files_key).collect();
        let known: Vec<bool> = games.iter().map(|g| !Self::unread_zip(g)).collect();
        let all_known = known.iter().all(|k| *k);
        Library { games, keys, known, all_known }
    }

    fn unread_zip(game: &Entry) -> bool {
        game.id.is_none() && tessera_loader::is_archive(&game.name)
    }

    /// The name game `i`'s saves have, looking into its zip if need be.
    fn key(&mut self, folders: &dyn GameFolders, i: usize) -> String {
        if !self.known[i] {
            self.known[i] = true;
            let game = &self.games[i];
            if let Some(file) = folders.read(&game.location).ok().and_then(|data| tessera_loader::unpack(&game.name, data).ok())
                && let Some(system) = SystemKind::of(&file).map(|kind| kind.game_system(&file))
            {
                self.keys[i] = GameFiles::new(system.id, &file.name).key;
                self.games[i].system = Some(system);
            }
        }
        self.keys[i].clone()
    }

    /// Look into every zip not read yet: slow (each is read), so only when
    /// a save matches no game otherwise.
    fn look_inside_all(&mut self, folders: &dyn GameFolders) -> bool {
        if self.all_known {
            return false;
        }
        for i in 0..self.games.len() {
            self.key(folders, i);
        }
        self.all_known = true;
        true
    }

    /// The game whose saves are called `key`, if its name is known.
    fn by_key(&self, key: &str) -> Option<usize> {
        (0..self.games.len()).find(|&i| self.known[i] && self.keys[i] == key)
    }

    /// The games by the names a save could have: the name Tessera gives its
    /// saves, the file's own name (a zip's), and the DAT's name. Several
    /// systems can have a game of one name.
    fn by_name(&self) -> HashMap<String, Vec<usize>> {
        let mut names: HashMap<String, Vec<usize>> = HashMap::new();
        for (i, game) in self.games.iter().enumerate() {
            let keys = [Some(key_name(&self.keys[i]).to_string()), Some(GameFiles::new("", &game.name).key), game.id.as_ref().and_then(|id| id.dat_name.clone())];
            for key in keys.into_iter().flatten() {
                let games = names.entry(key.to_lowercase()).or_default();
                if !games.contains(&i) {
                    games.push(i);
                }
            }
        }
        names
    }
}

/// The game's own data, out of its zip if it's in one, and what plays it.
fn rom(folders: &dyn GameFolders, game: &Entry) -> Result<(SystemKind, Vec<u8>)> {
    // A disc isn't read: its saves (memory cards) convert without it.
    if let Some(kind) = game.system.map(|s| s.kind).filter(|k| k.uses_discs()) {
        return Ok((kind, Vec::new()));
    }
    let data = folders.read(&game.location).with_context(|| format!("reading {}", game.location))?;
    let file = tessera_loader::unpack(&game.name, data).map_err(|e| anyhow::anyhow!("{}: {e}", game.name))?;
    let kind = SystemKind::from_file_name(&file.name).with_context(|| format!("{} isn't a game", file.name))?;
    Ok((kind, file.data))
}

/// RetroArch's file, uncompressed if "Save file compression" was on.
fn read_retroarch(from: &dyn SaveFolder, file: &SaveFile) -> Result<Vec<u8>> {
    let data = from.read(file).with_context(|| format!("reading {}", file.name))?;
    unrzip(data).with_context(|| format!("{} is compressed", file.name))
}

/// RetroArch's RZIP: a 20-byte header (`#RZIPv`, the version, `#`, the
/// chunk size, the whole size), then chunks, each a 32-bit size and that
/// much zlib data. Anything else is passed through, as RetroArch reads it.
fn unrzip(data: Vec<u8>) -> Result<Vec<u8>> {
    if data.len() < 20 || &data[..6] != b"#RZIPv" || data[7] != b'#' || !matches!(data[6], 1 | 2) {
        return Ok(data);
    }
    if data[6] == 2 {
        bail!("with zstd, which Tessera can't read yet; turn off Save file compression in RetroArch and save again");
    }
    let size = u64::from_le_bytes(data[12..20].try_into().unwrap());
    if size > 64 << 20 {
        bail!("it says it's {size} bytes, too big for a save");
    }
    let mut out = Vec::with_capacity(size as usize);
    let mut at = 20;
    while at + 4 <= data.len() && (out.len() as u64) < size {
        let n = u32::from_le_bytes(data[at..at + 4].try_into().unwrap()) as usize;
        let chunk = data.get(at + 4..at + 4 + n).context("a chunk runs past the end")?;
        flate2::read::ZlibDecoder::new(chunk).read_to_end(&mut out).context("a chunk doesn't unpack")?;
        at += 4 + n;
    }
    if out.len() as u64 != size {
        bail!("it unpacks to {} bytes, not {size}", out.len());
    }
    Ok(out)
}

/// A file name's stem and extension, the extension in lower case.
fn split_name(name: &str) -> (&str, String) {
    match name.rfind('.') {
        Some(i) if i > 0 => (&name[..i], name[i + 1..].to_ascii_lowercase()),
        _ => (name, String::new()),
    }
}

/// Bring RetroArch's saves in `from` (`.srm` files in it, and in its
/// folders named after a core) into Tessera's saves folder.
pub fn import(folders: &dyn GameFolders, paths: &Paths, from: &dyn SaveFolder, opts: &Options, now: u64) -> Result<Report> {
    let mut library = Library::list(folders, paths);
    let mut names = library.by_name();
    let files = from.list().with_context(|| format!("reading {}", from.name()))?;
    let own_core = Core::named(from.name().rsplit(['/', '\\', ':']).next().unwrap_or_default());
    let mut srms: Vec<(&SaveFile, Option<&str>)> = files
        .iter()
        .filter(|f| split_name(&f.name).1 == "srm")
        .filter_map(|f| match f.folder.as_str() {
            "" => Some((f, own_core)),
            folder => Core::named(folder).map(|core| (f, Some(core))),
        })
        .collect();
    srms.sort_by(|a, b| (&a.0.folder, &a.0.name).cmp(&(&b.0.folder, &b.0.name)));
    let mut report = Report::default();
    for (srm_file, folder_core) in srms {
        let stem = split_name(&srm_file.name).0;
        let shown = if srm_file.folder.is_empty() { srm_file.name.clone() } else { format!("{}/{}", srm_file.folder, srm_file.name) };
        if !names.contains_key(&stem.to_lowercase()) && library.look_inside_all(folders) {
            names = library.by_name();
        }
        let Some(named) = names.get(&stem.to_lowercase()) else {
            report.skipped += 1;
            report.lines.push(format!("skipped {shown}: no game called {stem} in the library"));
            continue;
        };
        // Of games of one name, the one the core plays.
        for &i in named {
            library.key(folders, i);
        }
        let kind = |i: usize| library.games[i].system.map(|s| s.kind);
        let plays = |i: &usize| folder_core.or(opts.core).is_none_or(|name| kind(*i).is_none_or(|k| k.core(name).is_some()));
        let mut of_core: Vec<usize> = named.iter().copied().filter(plays).collect();
        if of_core.is_empty() {
            of_core.push(named[0]);
        }
        if let Some(other) = of_core.iter().find(|&&i| library.keys[i] != library.keys[of_core[0]]) {
            let system = |i: usize| library.games[i].system_name();
            report.skipped += 1;
            report.lines.push(format!("skipped {shown}: {stem} is a {} game and a {} one, and nothing says which it's of", system(of_core[0]), system(*other)));
            continue;
        }
        let i = of_core[0];
        let key = library.key(folders, i);
        let game = &library.games[i];
        let rtc_file = files.iter().find(|f| f.folder == srm_file.folder && split_name(&f.name) == (stem, "rtc".into()));
        let result = (|| -> Result<(String, bool)> {
            let srm = read_retroarch(from, srm_file)?;
            let rtc = rtc_file.map(|f| read_retroarch(from, f)).transpose()?;
            let (kind, rom) = rom(folders, game)?;
            let core = match (folder_core.or(opts.core), &rtc) {
                (Some(name), _) => kind.core(name).with_context(|| format!("{name} doesn't play {} games", kind.label()))?,
                // Without a clock file, the save is the same whichever core.
                (None, None) => *kind.cores().first().with_context(|| format!("{} saves can't be imported yet", kind.label()))?,
                (None, Some(rtc)) => match kind.cores_by_clock_size(rtc.len())[..] {
                    [core] => core,
                    [] => bail!("its clock file is {} bytes, not one a {} core writes", rtc.len(), kind.label()),
                    ref cores => bail!(
                        "its clock file could be {}'s; say which core it's for",
                        cores.iter().map(|c| c.name()).collect::<Vec<_>>().join(" or ")
                    ),
                },
            };
            let (sav, notes) = core.import(rom, &CoreSave { srm, rtc, written: rtc_file.or(Some(srm_file)).map(|f| f.modified).filter(|t| *t > 0) }, now).map_err(anyhow::Error::msg)?;
            let files = GameFiles { key };
            let target = files.battery(paths);
            let mut line = format!("{shown} ({}) → {}", core.name(), target.display());
            if target.exists() {
                if secs(std::fs::metadata(&target).and_then(|m| m.modified())) > srm_file.modified && !opts.replace_newer {
                    return Ok((format!("kept {}: it's newer than {shown}", target.display()), false));
                }
                line.push_str(" (the old one kept as .sav.bak)");
            }
            if !opts.dry_run {
                replace_save(&files, paths, &sav).with_context(|| format!("writing {}", target.display()))?;
            }
            for note in notes {
                line.push_str(&format!("; {note}"));
            }
            Ok((line, true))
        })();
        match result {
            Ok((line, moved)) => {
                if moved {
                    report.moved += 1;
                } else {
                    report.kept += 1;
                }
                report.lines.push(line);
            }
            Err(e) => {
                report.skipped += 1;
                report.lines.push(format!("skipped {shown}: {e:#}"));
            }
        }
    }
    if report.lines.is_empty() {
        report.lines.push(format!("no .srm files in {} or its core folders", from.name()));
    }
    Ok(report)
}

/// Write Tessera's saves of the games `opts.core` plays into `to`, as it
/// keeps them.
pub fn export(folders: &dyn GameFolders, paths: &Paths, to: &dyn SaveFolder, opts: &Options, now: u64) -> Result<Report> {
    let core = opts.core.context("which core?")?;
    let mut library = Library::list(folders, paths);
    if let Err(e) = std::fs::read_dir(&paths.saves)
        && e.kind() != io::ErrorKind::NotFound
    {
        return Err(e).with_context(|| format!("reading {}", paths.saves.display()));
    }
    let mut savs: Vec<(&str, PathBuf)> =
        crate::library::in_systems(&paths.saves).map(|(system, e)| (system, e.path())).filter(|(_, p)| p.extension().is_some_and(|e| e == "sav")).collect();
    savs.sort();
    let mut report = Report::default();
    // RetroArch has no folder for each system, so two games of one name
    // that a core plays would be one file.
    let mut written: HashSet<String> = HashSet::new();
    for (system, sav_path) in savs {
        let stem = sav_path.file_stem().unwrap_or_default().to_string_lossy().into_owned();
        let key = if system.is_empty() { stem.clone() } else { format!("{system}/{stem}") };
        let found = library.by_key(&key).or_else(|| library.look_inside_all(folders).then(|| library.by_key(&key)).flatten());
        let Some(game) = found.map(|i| &library.games[i]) else {
            report.skipped += 1;
            report.lines.push(format!("skipped {key}.sav: its game isn't in the library (it's needed to read the save)"));
            continue;
        };
        let result = (|| -> Result<Option<String>> {
            let (kind, rom) = rom(folders, game)?;
            // Another system's game: not for this core's folder.
            let Some(core) = kind.core(core) else {
                return Ok(None);
            };
            if !written.insert(stem.to_lowercase()) {
                bail!("{stem}.srm is already another system's");
            }
            let sav = std::fs::read(&sav_path)?;
            let (save, notes) = core.export(rom, &sav, now).map_err(anyhow::Error::msg)?;
            let srm = format!("{stem}.srm");
            let mut line = format!("{key}.sav → {}", srm);
            if !opts.dry_run {
                to.write(&srm, &save.srm).with_context(|| format!("writing {srm}"))?;
            }
            if let Some(rtc) = &save.rtc {
                line.push_str(" and .rtc");
                if !opts.dry_run {
                    to.write(&format!("{stem}.rtc"), rtc).with_context(|| format!("writing {stem}.rtc"))?;
                }
            }
            for note in notes {
                line.push_str(&format!("; {note}"));
            }
            Ok(Some(line))
        })();
        match result {
            Ok(None) => {}
            Ok(Some(line)) => {
                report.moved += 1;
                report.lines.push(line);
            }
            Err(e) => {
                report.skipped += 1;
                report.lines.push(format!("skipped {key}.sav: {e:#}"));
            }
        }
    }
    if report.lines.is_empty() {
        report.lines.push(format!("no saves for {core} in {}", paths.saves.display()));
    }
    Ok(report)
}

/// Whether `arg` is one of the commands here.
pub fn is_command(arg: &str) -> bool {
    matches!(arg, "import-saves" | "export-saves")
}

/// Run `command` (`import-saves` or `export-saves`) with `args`, on the
/// games in the config's folders, and print what it did.
pub fn run(command: &str, args: &[String], mut paths: Paths) -> Result<()> {
    if args.iter().any(|a| a == "--help" || a == "-h") {
        println!("{USAGE}");
        return Ok(());
    }
    let (folder, opts) = parse(args).map_err(|e| anyhow::anyhow!("{e}\n\n{USAGE}"))?;
    let roots = tessera_session::stored::on_device(&paths).paths.roms;
    let (shared, at, _) = crate::tessera_folder::open(&paths, &roots);
    if at == crate::tessera_folder::At::Missing {
        bail!("the Tessera folder can't be reached");
    }
    paths = shared;
    let tessera_session::stored::Loaded { config, ok, .. } = tessera_session::stored::load(&paths, tessera_session::players::FIRST);
    if !ok {
        bail!("can't read the settings in {} and {}", paths.config_file.display(), paths.settings.display());
    }
    if config.paths.roms.is_empty() {
        bail!("no game folders in the settings; add one in Settings › Folders");
    }
    let folders = crate::library::DirFolders::new(config.paths.roms.clone());
    let now = secs(Ok(SystemTime::now()));
    if !opts.dry_run {
        crate::by_system::sort_files(&paths, &crate::by_system::Names::of(&listed(&folders, &paths)));
    }
    let folder = DirSaveFolder(folder);
    let report = match command {
        "import-saves" => import(&folders, &paths, &folder, &opts, now)?,
        "export-saves" => {
            if opts.core.is_none() {
                bail!("which core? Give --core\n\n{USAGE}");
            }
            std::fs::create_dir_all(&folder.0).with_context(|| format!("making {}", folder.0.display()))?;
            export(&folders, &paths, &folder, &opts, now)?
        }
        _ => bail!("no command called {command}"),
    };
    for line in report.lines {
        println!("{line}");
    }
    if opts.dry_run {
        println!("(a dry run: nothing was written)");
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::io::Write;

    use super::*;
    use crate::library::DirFolders;

    fn args(s: &str) -> Vec<String> {
        s.split_whitespace().map(String::from).collect()
    }

    #[test]
    fn parses_the_arguments() {
        let (folder, o) = parse(&args("saves --core mgba --dry-run")).unwrap();
        assert_eq!((folder, o.core, o.replace_newer, o.dry_run), (PathBuf::from("saves"), Some("mGBA"), false, true));
        assert!(parse(&args("--core nope saves")).is_err());
        assert!(parse(&args("a b")).is_err());
        assert!(parse(&args("--dry-run")).is_err());
    }

    fn rzip(data: &[u8], chunk: usize) -> Vec<u8> {
        let mut out = b"#RZIPv\x01#".to_vec();
        out.extend_from_slice(&(chunk as u32).to_le_bytes());
        out.extend_from_slice(&(data.len() as u64).to_le_bytes());
        for part in data.chunks(chunk) {
            let mut z = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::default());
            z.write_all(part).unwrap();
            let z = z.finish().unwrap();
            out.extend_from_slice(&(z.len() as u32).to_le_bytes());
            out.extend_from_slice(&z);
        }
        out
    }

    #[test]
    fn reads_compressed_saves() {
        let data: Vec<u8> = (0..20_000u32).map(|i| (i * 7) as u8).collect();
        assert_eq!(unrzip(rzip(&data, 4096)).unwrap(), data);
        assert_eq!(unrzip(data.clone()).unwrap(), data, "uncompressed passes through");
        let mut zstd = rzip(&data, 4096);
        zstd[6] = 2;
        assert!(unrzip(zstd).is_err());
        let mut cut = rzip(&data, 4096);
        cut.truncate(cut.len() - 10);
        assert!(unrzip(cut).is_err());
    }

    /// A 32 KB MBC3 game with a clock and battery, like Pokémon Crystal.
    fn clock_game() -> Vec<u8> {
        let mut rom = vec![0; 0x8000 * 4];
        rom[0x134..0x13B].copy_from_slice(b"CRYSTAL");
        rom[0x147] = 0x10;
        rom[0x148] = 2;
        rom[0x149] = 3;
        rom
    }

    fn zipped(name: &str, data: &[u8]) -> Vec<u8> {
        let mut out = std::io::Cursor::new(Vec::new());
        let mut zip = zip::ZipWriter::new(&mut out);
        zip.start_file(name, zip::write::SimpleFileOptions::default()).unwrap();
        zip.write_all(data).unwrap();
        zip.finish().unwrap();
        out.into_inner()
    }

    struct Setup {
        _dir: tempfile::TempDir,
        roms: PathBuf,
        retroarch: PathBuf,
        paths: Paths,
    }

    fn setup() -> Setup {
        let dir = tempfile::tempdir().unwrap();
        let roms = dir.path().join("roms");
        let retroarch = dir.path().join("retroarch");
        std::fs::create_dir_all(&roms).unwrap();
        std::fs::create_dir_all(retroarch.join("mGBA")).unwrap();
        // Zipped: saves are named after the file inside.
        std::fs::write(roms.join("Crystal.zip"), zipped("Pokemon Crystal (USA).gbc", &clock_game())).unwrap();
        let paths = Paths::new(dir.path(), dir.path());
        Setup { roms, retroarch, paths, _dir: dir }
    }

    const NOW: u64 = 1_900_000_000;

    #[test]
    fn saves_go_out_to_a_core_and_back() {
        let s = setup();
        let folders = DirFolders::new(vec![s.roms.clone()]);
        let mut sav = vec![0x5A; 0x8000];
        // Clock block: 1:00:00, current and latched, saved just now.
        let regs = [0u32, 0, 1, 0, 0];
        for v in regs.iter().chain(&regs) {
            sav.extend_from_slice(&v.to_le_bytes());
        }
        sav.extend_from_slice(&NOW.to_le_bytes());
        let ours = s.paths.saves.join("gb/Pokemon Crystal (USA).sav");
        write_atomic(&ours, &sav).unwrap();

        std::fs::create_dir_all(s.retroarch.join("mGBA")).unwrap();
        let out = Options { core: Some("mGBA"), ..Options::default() };
        let report = export(&folders, &s.paths, &DirSaveFolder(s.retroarch.join("mGBA")), &out, NOW).unwrap().lines;
        assert_eq!(report.len(), 1, "{report:?}");
        assert!(report[0].ends_with("and .rtc"), "{report:?}");
        let srm = s.retroarch.join("mGBA/Pokemon Crystal (USA).srm");
        assert_eq!(std::fs::read(&srm).unwrap(), vec![0x5A; 0x8000]);
        assert_eq!(std::fs::read(srm.with_extension("rtc")).unwrap().len(), 48);

        // Back in, from the saves folder: the core comes from the folder.
        // Ours is newer, so it's kept unless asked.
        let back = Options::default();
        let from = DirSaveFolder(s.retroarch.clone());
        std::fs::write(&srm, vec![0x33; 0x8000]).unwrap();
        let old = std::fs::read(&ours).unwrap();
        filetime_back(&srm);
        let report = import(&folders, &s.paths, &from, &back, NOW).unwrap().lines;
        assert!(report[0].starts_with("kept"), "{report:?}");
        assert_eq!(std::fs::read(&ours).unwrap(), old);

        let back = Options { replace_newer: true, ..back };
        let report = import(&folders, &s.paths, &from, &back, NOW).unwrap().lines;
        assert!(report[0].contains("(mGBA)") && report[0].contains(".sav.bak"), "{report:?}");
        let new = std::fs::read(&ours).unwrap();
        assert_eq!(&new[..0x8000], &vec![0x33; 0x8000][..]);
        assert_eq!(new.len(), 0x8000 + 48);
        let mut bak = ours.clone().into_os_string();
        bak.push(".bak");
        assert_eq!(std::fs::read(bak).unwrap(), old);
    }

    #[test]
    fn the_game_starts_from_the_imported_save() {
        let s = setup();
        let folders = DirFolders::new(vec![s.roms.clone()]);
        let start = || {
            let game = tessera_loader::load("Pokemon Crystal (USA).gbc", clock_game()).unwrap();
            tessera_session::Session::new(game, s.paths.clone(), Default::default())
        };
        // Played here before, and left somewhere in the middle.
        start().shutdown();
        let left_off = s.paths.states.join("gb/Pokemon Crystal (USA).auto.state");
        assert!(left_off.exists());

        std::fs::write(s.retroarch.join("mGBA/Pokemon Crystal (USA).srm"), vec![0x33; 0x8000]).unwrap();
        let from = DirSaveFolder(s.retroarch.clone());
        let dry = Options { replace_newer: true, dry_run: true, ..Options::default() };
        import(&folders, &s.paths, &from, &dry, NOW).unwrap();
        assert!(left_off.exists());
        let report = import(&folders, &s.paths, &from, &Options { dry_run: false, ..dry }, NOW).unwrap();
        assert_eq!(report.moved, 1, "{report:?}");
        let mut ram = [0; 16];
        assert!(start().system().read_memory("cart_ram", 0, &mut ram));
        assert_eq!(ram, [0x33; 16]);
    }

    #[test]
    fn a_cores_own_folder_names_the_core_and_the_summary_counts() {
        let s = setup();
        let folders = DirFolders::new(vec![s.roms.clone()]);
        let mgba = s.retroarch.join("mGBA");
        std::fs::write(mgba.join("Pokemon Crystal (USA).srm"), vec![7; 0x8000]).unwrap();
        std::fs::write(mgba.join("Pokemon Crystal (USA).rtc"), vec![0; 48]).unwrap();
        std::fs::write(mgba.join("Tetris.srm"), vec![1; 0x2000]).unwrap();
        let report = import(&folders, &s.paths, &DirSaveFolder(mgba), &Options::default(), NOW).unwrap();
        assert!(report.lines.iter().any(|l| l.contains("(mGBA)")), "{report:?}");
        assert_eq!(report.summary("Imported"), "Imported 1 save; 1 skipped");
        let more = Report { moved: 2, kept: 1, ..Report::default() };
        assert_eq!(more.summary("Exported"), "Exported 2 saves; 1 newer kept");
    }

    #[test]
    fn nes_saves_copy_both_ways_as_they_are() {
        let s = setup();
        let mut rom = vec![b'N', b'E', b'S', 0x1A, 1, 1, 0x02, 0, 0, 0, 0, 0, 0, 0, 0, 0];
        rom.resize(16 + 0x6000, 0);
        std::fs::write(s.roms.join("Quest (USA).nes"), rom).unwrap();
        let folders = DirFolders::new(vec![s.roms.clone()]);
        let fceumm = s.retroarch.join("FCEUmm");
        std::fs::create_dir_all(&fceumm).unwrap();
        std::fs::write(fceumm.join("Quest (USA).srm"), vec![9; 0x2000]).unwrap();
        let report = import(&folders, &s.paths, &DirSaveFolder(s.retroarch.clone()), &Options::default(), NOW).unwrap();
        assert_eq!(report.moved, 1, "{report:?}");
        assert_eq!(std::fs::read(s.paths.saves.join("nes/Quest (USA).sav")).unwrap(), vec![9; 0x2000]);

        let out = s.retroarch.join("out");
        std::fs::create_dir_all(&out).unwrap();
        let opts = Options { core: Some("Nestopia"), ..Options::default() };
        let report = export(&folders, &s.paths, &DirSaveFolder(out.clone()), &opts, NOW).unwrap();
        assert_eq!(std::fs::read(out.join("Quest (USA).srm")).unwrap(), vec![9; 0x2000], "{report:?}");

        // A Game Boy core doesn't play it.
        std::fs::remove_file(out.join("Quest (USA).srm")).unwrap();
        let opts = Options { core: Some("Gambatte"), ..opts };
        let report = export(&folders, &s.paths, &DirSaveFolder(out.clone()), &opts, NOW).unwrap();
        assert_eq!(report.moved, 0, "{report:?}");
        assert!(!out.join("Quest (USA).srm").exists());
    }

    #[test]
    fn two_systems_games_of_one_name_keep_apart() {
        let s = setup();
        let mut nes = vec![b'N', b'E', b'S', 0x1A, 1, 1, 0x02, 0, 0, 0, 0, 0, 0, 0, 0, 0];
        nes.resize(16 + 0x6000, 0);
        std::fs::write(s.roms.join("Quest (USA).nes"), nes).unwrap();
        std::fs::write(s.roms.join("Quest (USA).gbc"), clock_game()).unwrap();
        let folders = DirFolders::new(vec![s.roms.clone()]);
        // The core's folder says which game it's of.
        let fceumm = s.retroarch.join("FCEUmm");
        std::fs::create_dir_all(&fceumm).unwrap();
        std::fs::write(fceumm.join("Quest (USA).srm"), vec![9; 0x2000]).unwrap();
        let report = import(&folders, &s.paths, &DirSaveFolder(s.retroarch.clone()), &Options::default(), NOW).unwrap();
        assert_eq!(report.moved, 1, "{report:?}");
        assert!(s.paths.saves.join("nes/Quest (USA).sav").exists());
        // Nothing does.
        let flat = s.retroarch.join("flat");
        std::fs::create_dir_all(&flat).unwrap();
        std::fs::write(flat.join("Quest (USA).srm"), vec![9; 0x2000]).unwrap();
        let report = import(&folders, &s.paths, &DirSaveFolder(flat), &Options::default(), NOW).unwrap();
        assert_eq!((report.moved, report.skipped), (0, 1), "{report:?}");
        assert!(report.lines[0].contains("nothing says which"), "{report:?}");
    }

    /// Make `path` an hour older than now.
    fn filetime_back(path: &Path) {
        let f = std::fs::File::options().write(true).open(path).unwrap();
        f.set_modified(SystemTime::now() - std::time::Duration::from_secs(3600)).unwrap();
    }

    #[test]
    fn import_matches_names_and_asks_for_the_core_when_it_cant_tell() {
        let s = setup();
        let folders = DirFolders::new(vec![s.roms.clone()]);
        let flat = s.retroarch.join("flat");
        std::fs::create_dir_all(&flat).unwrap();
        // By the zip's name; a 48-byte clock could be mGBA's or Gearboy's.
        std::fs::write(flat.join("Crystal.srm"), vec![1; 0x8000]).unwrap();
        std::fs::write(flat.join("Crystal.rtc"), vec![0; 48]).unwrap();
        std::fs::write(flat.join("Tetris.srm"), vec![1; 0x2000]).unwrap();
        let opts = Options::default();
        let from = DirSaveFolder(flat.clone());
        let report = import(&folders, &s.paths, &from, &opts, NOW).unwrap();
        assert_eq!((report.moved, report.kept, report.skipped), (0, 0, 2));
        let report = report.lines;
        assert_eq!(report.len(), 2, "{report:?}");
        assert!(report[0].contains("mGBA or Gearboy's; say which core"), "{report:?}");
        assert!(report[1].contains("no game called Tetris"), "{report:?}");

        // A dry run says what it would do and writes nothing.
        let opts = Options { core: Some("Gearboy"), dry_run: true, ..opts };
        let report = import(&folders, &s.paths, &from, &opts, NOW).unwrap().lines;
        assert!(report[0].contains("(Gearboy)"), "{report:?}");
        assert!(!s.paths.saves.join("gb/Pokemon Crystal (USA).sav").exists());
    }
}
