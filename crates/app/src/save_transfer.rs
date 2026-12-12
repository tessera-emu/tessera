//! Moving battery saves between Tessera and RetroArch: `tessera
//! import-saves` and `tessera export-saves`.
//!
//! RetroArch keeps a game's save as `<game>.srm`, plus `<game>.rtc` for a
//! cartridge clock, named after the game's file (inside its zip, if it's
//! in one), as Tessera names its `.sav`. With "Sort saves into folders by
//! core name" on, as it is by default, they're in a folder per core:
//! `saves/Gambatte/`. What each core does with the clock is in
//! [`tessera_gb::retroarch`].

use std::collections::HashMap;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use anyhow::{Context, Result, bail};
use tessera_gb::retroarch::{self, Core, CoreSave};
use tessera_session::storage::{GameFiles, write_atomic};

use crate::Paths;
use crate::library::{Entry, GameFolders, listed};

/// What to do, from the command line.
#[derive(Debug, Clone, PartialEq)]
pub struct Options {
    /// RetroArch's saves folder, or one core's folder in it.
    pub folder: PathBuf,
    /// The core the saves are for: required for export; for import, only
    /// when neither the folder's name nor the clock file's size tells.
    pub core: Option<Core>,
    /// Import: replace Tessera saves newer than RetroArch's.
    pub replace_newer: bool,
    /// Say what would be done, and do nothing.
    pub dry_run: bool,
}

pub const USAGE: &str = "\
Usage:
  tessera import-saves <RetroArch saves folder> [--core <core>] [--replace-newer] [--dry-run]
  tessera export-saves <folder> --core <core> [--dry-run]

Cores: Gambatte, SameBoy, mGBA, Gearboy. Import finds the core from each
save's folder (RetroArch sorts saves into a folder per core) or its clock
file; --core is needed only when neither tells. Import never replaces a
Tessera save that's newer than RetroArch's unless --replace-newer is given,
and keeps the one it replaces as <game>.sav.bak.";

/// Read the arguments after the command's name.
pub fn parse(args: &[String]) -> Result<Options> {
    let mut folder = None;
    let mut core = None;
    let mut replace_newer = false;
    let mut dry_run = false;
    let mut args = args.iter();
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--core" => {
                let name = args.next().context("--core needs a core's name")?;
                core = Some(Core::from_name(name).with_context(|| format!("no core called {name}"))?);
            }
            "--replace-newer" => replace_newer = true,
            "--dry-run" => dry_run = true,
            a if a.starts_with("--") => bail!("unknown option {a}"),
            a if folder.is_none() => folder = Some(PathBuf::from(a)),
            a => bail!("one folder only ({a})"),
        }
    }
    Ok(Options { folder: folder.context("which folder?")?, core, replace_newer, dry_run })
}

/// The library's games, each with the name its saves have.
struct Library {
    games: Vec<Entry>,
    stems: Vec<String>,
}

impl Library {
    /// The games in `folders` now. A zip Tessera hasn't read yet is looked
    /// into, since saves are named after the file inside.
    fn list(folders: &dyn GameFolders, paths: &Paths) -> Library {
        let games = listed(folders, paths);
        let stems = games
            .iter()
            .map(|game| match &game.id {
                None if game.name.to_ascii_lowercase().ends_with(".zip") => folders
                    .read(&game.location)
                    .ok()
                    .and_then(|data| tessera_loader::unpack(&game.name, data).ok())
                    .map_or_else(|| game.files_stem(), |file| GameFiles::new(&file.name).stem),
                _ => game.files_stem(),
            })
            .collect();
        Library { games, stems }
    }

    /// The games by the names a save could have: the name Tessera gives its
    /// saves, the file's own name (a zip's), and the DAT's name.
    fn by_name(&self) -> HashMap<String, usize> {
        let mut names = HashMap::new();
        for (i, game) in self.games.iter().enumerate() {
            let keys = [Some(self.stems[i].clone()), Some(GameFiles::new(&game.name).stem), game.id.as_ref().and_then(|id| id.dat_name.clone())];
            for key in keys.into_iter().flatten() {
                names.entry(key.to_lowercase()).or_insert(i);
            }
        }
        names
    }
}

/// The game's own data, out of its zip if it's in one.
fn rom(folders: &dyn GameFolders, game: &Entry) -> Result<Vec<u8>> {
    let data = folders.read(&game.location).with_context(|| format!("reading {}", game.location))?;
    Ok(tessera_loader::unpack(&game.name, data).map_err(|e| anyhow::anyhow!("{}: {e}", game.name))?.data)
}

/// RetroArch's file, uncompressed if "Save file compression" was on.
fn read_retroarch(path: &Path) -> Result<Vec<u8>> {
    let data = std::fs::read(path).with_context(|| format!("reading {}", path.display()))?;
    unrzip(data).with_context(|| format!("{} is compressed", path.display()))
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

fn modified(path: &Path) -> Option<SystemTime> {
    std::fs::metadata(path).and_then(|m| m.modified()).ok()
}

/// When `path` was last written, in UNIX seconds.
fn written(path: &Path) -> Option<u64> {
    modified(path)?.duration_since(std::time::UNIX_EPOCH).ok().map(|d| d.as_secs())
}

/// RetroArch's saves in `folder` and the folders in it: each `.srm`, with
/// the core its folder is named after, if it is.
fn find_srms(folder: &Path) -> Result<Vec<(PathBuf, Option<Core>)>> {
    let mut found = Vec::new();
    let core = folder.file_name().and_then(|n| Core::from_name(&n.to_string_lossy()));
    for entry in std::fs::read_dir(folder).with_context(|| format!("reading {}", folder.display()))? {
        let path = entry?.path();
        if path.is_dir() {
            if let Some(core) = path.file_name().and_then(|n| Core::from_name(&n.to_string_lossy())) {
                for inner in std::fs::read_dir(&path)? {
                    let inner = inner?.path();
                    if inner.extension().is_some_and(|e| e.eq_ignore_ascii_case("srm")) {
                        found.push((inner, Some(core)));
                    }
                }
            }
        } else if path.extension().is_some_and(|e| e.eq_ignore_ascii_case("srm")) {
            found.push((path, core));
        }
    }
    found.sort_by(|a, b| a.0.cmp(&b.0));
    Ok(found)
}

/// Bring RetroArch's saves in `opts.folder` into Tessera's saves folder.
/// Returns a line for each save.
pub fn import(folders: &dyn GameFolders, paths: &Paths, opts: &Options, now: u64) -> Result<Vec<String>> {
    let library = Library::list(folders, paths);
    let names = library.by_name();
    let mut report = Vec::new();
    for (srm_path, folder_core) in find_srms(&opts.folder)? {
        let stem = srm_path.file_stem().unwrap_or_default().to_string_lossy().into_owned();
        let shown = srm_path.strip_prefix(&opts.folder).unwrap_or(&srm_path).display().to_string();
        let Some(&i) = names.get(&stem.to_lowercase()) else {
            report.push(format!("skipped {shown}: no game called {stem} in the library"));
            continue;
        };
        let (game, game_stem) = (&library.games[i], &library.stems[i]);
        let rtc_path = srm_path.with_extension("rtc");
        let result = (|| -> Result<String> {
            let srm = read_retroarch(&srm_path)?;
            let rtc = if rtc_path.exists() { Some(read_retroarch(&rtc_path)?) } else { None };
            let core = match (folder_core.or(opts.core), &rtc) {
                (Some(core), _) => core,
                // Without a clock file, the save is the RAM whichever core.
                (None, None) => Core::Gambatte,
                (None, Some(rtc)) => match Core::by_clock_size(rtc.len()) {
                    [core] => *core,
                    [] => bail!("its clock file is {} bytes, not one a Game Boy core writes", rtc.len()),
                    cores => bail!(
                        "its clock file could be {}'s; say which with --core",
                        cores.iter().map(|c| c.name()).collect::<Vec<_>>().join(" or ")
                    ),
                },
            };
            let (sav, notes) = retroarch::import(rom(folders, game)?, &CoreSave { srm, rtc, written: written(&rtc_path).or_else(|| written(&srm_path)) }, core, now).map_err(anyhow::Error::msg)?;
            let target = paths.saves.join(format!("{game_stem}.sav"));
            let mut line = format!("{shown} ({}) → {}", core.name(), target.display());
            if target.exists() {
                if modified(&target) > modified(&srm_path) && !opts.replace_newer {
                    return Ok(format!("kept {}: it's newer than {shown} (--replace-newer replaces it)", target.display()));
                }
                if !opts.dry_run {
                    let mut bak = target.clone().into_os_string();
                    bak.push(".bak");
                    std::fs::copy(&target, &bak).with_context(|| "keeping the old save")?;
                }
                line.push_str(" (the old one kept as .sav.bak)");
            }
            if !opts.dry_run {
                write_atomic(&target, &sav).with_context(|| format!("writing {}", target.display()))?;
            }
            for note in notes {
                line.push_str(&format!("; {note}"));
            }
            Ok(line)
        })();
        report.push(result.unwrap_or_else(|e| format!("skipped {shown}: {e:#}")));
    }
    if report.is_empty() {
        report.push(format!("no .srm files in {} or its core folders", opts.folder.display()));
    }
    Ok(report)
}

/// Write Tessera's saves into `opts.folder` as `opts.core` keeps them.
/// Returns a line for each save.
pub fn export(folders: &dyn GameFolders, paths: &Paths, opts: &Options, now: u64) -> Result<Vec<String>> {
    let core = opts.core.context("which core? Give --core")?;
    let library = Library::list(folders, paths);
    let by_stem: HashMap<&str, &Entry> = library.stems.iter().map(String::as_str).zip(&library.games).collect();
    let mut savs: Vec<PathBuf> = std::fs::read_dir(&paths.saves)
        .with_context(|| format!("reading {}", paths.saves.display()))?
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| p.extension().is_some_and(|e| e == "sav"))
        .collect();
    savs.sort();
    let mut report = Vec::new();
    for sav_path in savs {
        let stem = sav_path.file_stem().unwrap_or_default().to_string_lossy().into_owned();
        let Some(game) = by_stem.get(stem.as_str()) else {
            report.push(format!("skipped {stem}.sav: its game isn't in the library (it's needed to read the save)"));
            continue;
        };
        let result = (|| -> Result<String> {
            let sav = std::fs::read(&sav_path)?;
            let (save, notes) = retroarch::export(rom(folders, game)?, &sav, core, now).map_err(anyhow::Error::msg)?;
            let srm = opts.folder.join(format!("{stem}.srm"));
            let mut line = format!("{stem}.sav → {}", srm.display());
            if !opts.dry_run {
                write_atomic(&srm, &save.srm).with_context(|| format!("writing {}", srm.display()))?;
            }
            if let Some(rtc) = &save.rtc {
                line.push_str(" and .rtc");
                if !opts.dry_run {
                    write_atomic(&srm.with_extension("rtc"), rtc)?;
                }
            }
            for note in notes {
                line.push_str(&format!("; {note}"));
            }
            Ok(line)
        })();
        report.push(result.unwrap_or_else(|e| format!("skipped {stem}.sav: {e:#}")));
    }
    if report.is_empty() {
        report.push(format!("no saves in {}", paths.saves.display()));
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
    let opts = parse(args).map_err(|e| anyhow::anyhow!("{e}\n\n{USAGE}"))?;
    let config = tessera_session::config::Config::load_or_create(&paths.config_file)
        .map_err(|e| anyhow::anyhow!("{}: {e}", paths.config_file.display()))?;
    if let Some(dir) = &config.paths.game_data {
        paths.use_game_data_folder(dir);
    }
    if config.paths.roms.is_empty() {
        bail!("no game folders in {}; add one in Settings › Folders", paths.config_file.display());
    }
    let folders = crate::library::DirFolders::new(config.paths.roms.clone());
    let now = SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs());
    let report = match command {
        "import-saves" => import(&folders, &paths, &opts, now)?,
        "export-saves" => export(&folders, &paths, &opts, now)?,
        _ => bail!("no command called {command}"),
    };
    for line in report {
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
        let o = parse(&args("saves --core mgba --dry-run")).unwrap();
        assert_eq!((o.folder, o.core, o.replace_newer, o.dry_run), (PathBuf::from("saves"), Some(Core::Mgba), false, true));
        assert!(parse(&args("--core nes saves")).is_err());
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
        let ours = s.paths.saves.join("Pokemon Crystal (USA).sav");
        write_atomic(&ours, &sav).unwrap();

        let out = Options { folder: s.retroarch.join("mGBA"), core: Some(Core::Mgba), replace_newer: false, dry_run: false };
        let report = export(&folders, &s.paths, &out, NOW).unwrap();
        assert_eq!(report.len(), 1, "{report:?}");
        assert!(report[0].ends_with("and .rtc"), "{report:?}");
        let srm = s.retroarch.join("mGBA/Pokemon Crystal (USA).srm");
        assert_eq!(std::fs::read(&srm).unwrap(), vec![0x5A; 0x8000]);
        assert_eq!(std::fs::read(srm.with_extension("rtc")).unwrap().len(), 48);

        // Back in, from the saves folder: the core comes from the folder.
        // Ours is newer, so it's kept unless asked.
        let back = Options { folder: s.retroarch.clone(), core: None, replace_newer: false, dry_run: false };
        std::fs::write(&srm, vec![0x33; 0x8000]).unwrap();
        let old = std::fs::read(&ours).unwrap();
        filetime_back(&srm);
        let report = import(&folders, &s.paths, &back, NOW).unwrap();
        assert!(report[0].starts_with("kept"), "{report:?}");
        assert_eq!(std::fs::read(&ours).unwrap(), old);

        let back = Options { replace_newer: true, ..back };
        let report = import(&folders, &s.paths, &back, NOW).unwrap();
        assert!(report[0].contains("(mGBA)") && report[0].contains(".sav.bak"), "{report:?}");
        let new = std::fs::read(&ours).unwrap();
        assert_eq!(&new[..0x8000], &vec![0x33; 0x8000][..]);
        assert_eq!(new.len(), 0x8000 + 48);
        let mut bak = ours.clone().into_os_string();
        bak.push(".bak");
        assert_eq!(std::fs::read(bak).unwrap(), old);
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
        let opts = Options { folder: flat.clone(), core: None, replace_newer: false, dry_run: false };
        let report = import(&folders, &s.paths, &opts, NOW).unwrap();
        assert_eq!(report.len(), 2, "{report:?}");
        assert!(report[0].contains("mGBA or Gearboy's; say which with --core"), "{report:?}");
        assert!(report[1].contains("no game called Tetris"), "{report:?}");

        // A dry run says what it would do and writes nothing.
        let opts = Options { core: Some(Core::Gearboy), dry_run: true, ..opts };
        let report = import(&folders, &s.paths, &opts, NOW).unwrap();
        assert!(report[0].contains("(Gearboy)"), "{report:?}");
        assert!(!s.paths.saves.join("Pokemon Crystal (USA).sav").exists());
    }
}
