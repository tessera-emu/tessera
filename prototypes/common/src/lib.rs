//! Shared pieces of the Phase 3 GUI prototypes: a minimal game library with
//! thumbnails, path resolution, and the desktop app's SDL input and audio.
//!
//! Prototype code: the real library (watched folders, hashing, DATs) is a
//! later Phase 3 task.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use anyhow::{Context, Result};
use tessera_core::{Framebuffer, InputState};
use tessera_session::{Config, NavAction, Paths, Session};

// The desktop frontend's SDL glue, reused as-is.
#[path = "../../../frontends/desktop/src/audio.rs"]
pub mod audio;
#[path = "../../../frontends/desktop/src/input.rs"]
pub mod input;

/// One game in the library.
pub struct Entry {
    pub path: PathBuf,
    pub title: String,
    pub system: &'static str,
    /// A frame from a few seconds in, for the tile.
    pub thumbnail: Framebuffer,
}

/// Frames to run before grabbing a thumbnail (~5 s, past most logos).
const THUMBNAIL_FRAMES: u32 = 300;

/// Every recognised game file directly inside `dirs`, sorted by title.
pub fn scan(dirs: &[PathBuf]) -> Vec<Entry> {
    let start = Instant::now();
    let mut entries = Vec::new();
    for dir in dirs {
        let Ok(read) = std::fs::read_dir(dir) else {
            log::warn!("cannot read {}", dir.display());
            continue;
        };
        for path in read.flatten().map(|e| e.path()).filter(|p| p.is_file()) {
            match probe(&path) {
                Ok(Some(e)) => entries.push(e),
                Ok(None) => {}
                Err(e) => log::debug!("{}: {e:#}", path.display()),
            }
        }
    }
    entries.sort_by_key(|e| e.title.to_lowercase());
    log::info!(
        "library: {} games in {:.2}s",
        entries.len(),
        start.elapsed().as_secs_f64()
    );
    entries
}

fn probe(path: &Path) -> Result<Option<Entry>> {
    let name = path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or_default();
    let lower = name.to_lowercase();
    if !lower.ends_with(".zip") && tessera_loader::SystemKind::from_file_name(name).is_none() {
        return Ok(None);
    }
    let loaded = tessera_loader::load(name, std::fs::read(path)?)?;
    let mut system = loaded.system;
    let input = InputState::default();
    for _ in 0..THUMBNAIL_FRAMES {
        system.run_frame(&input);
    }
    let stem = Path::new(&loaded.file.name)
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or(name)
        .to_string();
    Ok(Some(Entry {
        path: path.to_path_buf(),
        // Header titles are short and upper-case; the file name reads better.
        title: clean_title(&stem),
        system: system.info().name,
        thumbnail: system.framebuffer().clone(),
    }))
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

/// Same rules as the desktop app: `TESSERA_HOME`, else platform folders.
pub fn resolve_paths() -> Result<Paths> {
    if let Some(home) = std::env::var_os("TESSERA_HOME") {
        let home = PathBuf::from(home);
        return Ok(Paths::new(&home, &home));
    }
    let config = dirs::config_dir()
        .context("no config directory")?
        .join("tessera");
    let data = dirs::data_dir()
        .context("no data directory")?
        .join("tessera");
    Ok(Paths::new(&config, &data))
}

pub fn load_config(paths: &Paths) -> Config {
    Config::load_or_create(&paths.config_file).unwrap_or_else(|e| {
        log::error!("{}: {e}; using defaults", paths.config_file.display());
        Config::default()
    })
}

/// Open a library entry as a running session.
pub fn open(entry: &Entry, paths: &Paths, config: &Config) -> Result<Session> {
    let name = entry
        .path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or_default();
    let loaded = tessera_loader::load(name, std::fs::read(&entry.path)?)?;
    Ok(Session::new(loaded, paths.clone(), config.clone()))
}

/// Folders to scan: command-line arguments, else the current directory and
/// `test-roms/screenshots`.
pub fn library_dirs() -> Vec<PathBuf> {
    let args: Vec<PathBuf> = std::env::args_os().skip(1).map(PathBuf::from).collect();
    if !args.is_empty() {
        return args;
    }
    vec![PathBuf::from("."), PathBuf::from("test-roms/screenshots")]
}

/// Scripted input for hands-off screenshots and timing runs, enabled with
/// `TESSERA_PROTO_DEMO=1`: move around the library, start the selected
/// game, open the pause menu, move through it, then quit.
pub struct Demo {
    start: Instant,
    steps: Vec<(f32, Option<NavAction>)>,
    next: usize,
}

impl Demo {
    pub fn from_env() -> Option<Self> {
        let mode = std::env::var("TESSERA_PROTO_DEMO").ok()?;
        // "long" plays for 30 s before pausing, for pacing measurements.
        let play = if mode == "long" { 30.0 } else { 6.0 };
        use NavAction::*;
        let steps = vec![
            (1.5, Some(Right)),
            (2.0, Some(Down)),
            (2.5, Some(Left)),
            (4.0, Some(Accept)), // library screenshot taken before this
            (4.0 + play, Some(Menu)),
            (4.6 + play, Some(Down)),
            (10.0 + play, None),
        ];
        Some(Self {
            start: Instant::now(),
            steps,
            next: 0,
        })
    }

    /// Actions due now. `None` means the script has finished and the
    /// prototype should exit.
    pub fn poll(&mut self) -> Option<Vec<NavAction>> {
        let t = self.start.elapsed().as_secs_f32();
        let mut out = Vec::new();
        while let Some(&(at, step)) = self.steps.get(self.next) {
            if at > t {
                break;
            }
            self.next += 1;
            out.push(step?);
        }
        Some(out)
    }
}

/// Rolling CPU-time averages for the GUI's share of each frame, logged
/// every few seconds.
pub struct FrameStats {
    name: &'static str,
    since: Instant,
    frames: u32,
    totals: Vec<(&'static str, Duration)>,
}

impl FrameStats {
    pub fn new(name: &'static str) -> Self {
        Self {
            name,
            since: Instant::now(),
            frames: 0,
            totals: Vec::new(),
        }
    }

    pub fn add(&mut self, label: &'static str, d: Duration) {
        match self.totals.iter_mut().find(|(l, _)| *l == label) {
            Some((_, t)) => *t += d,
            None => self.totals.push((label, d)),
        }
    }

    pub fn end_frame(&mut self) {
        self.frames += 1;
        let elapsed = self.since.elapsed();
        if elapsed < Duration::from_secs(3) {
            return;
        }
        let fps = self.frames as f64 / elapsed.as_secs_f64();
        let parts: Vec<String> = self
            .totals
            .iter()
            .map(|(l, t)| {
                format!(
                    "{l} {:.3} ms",
                    t.as_secs_f64() * 1000.0 / self.frames as f64
                )
            })
            .collect();
        log::info!(
            "{}: {fps:.1} fps, per frame: {}",
            self.name,
            parts.join(", ")
        );
        *self = Self::new(self.name);
    }
}

/// How evenly frames reach the screen while a game runs.
pub struct Pacing {
    since: Instant,
    last_render: Option<Instant>,
    renders: u32,
    new_frames: u32,
    repeats: u32,
    late: u32,
    worst: Duration,
}

impl Default for Pacing {
    fn default() -> Self {
        Self::new()
    }
}

impl Pacing {
    pub fn new() -> Self {
        Self {
            since: Instant::now(),
            last_render: None,
            renders: 0,
            new_frames: 0,
            repeats: 0,
            late: 0,
            worst: Duration::ZERO,
        }
    }

    pub fn record(&mut self, now: Instant, new_frame: bool) {
        if let Some(prev) = self.last_render {
            let gap = now - prev;
            self.worst = self.worst.max(gap);
            if gap > Duration::from_micros(16_667 * 3 / 2) {
                self.late += 1;
            }
        }
        self.last_render = Some(now);
        self.renders += 1;
        if new_frame {
            self.new_frames += 1;
        } else {
            self.repeats += 1;
        }
        let elapsed = now - self.since;
        if elapsed >= Duration::from_secs(3) {
            log::info!(
                "pacing: {:.1} renders/s, {:.1} new game frames/s, {} repeated, {} late (>25 ms), worst gap {:.1} ms",
                self.renders as f64 / elapsed.as_secs_f64(),
                self.new_frames as f64 / elapsed.as_secs_f64(),
                self.repeats,
                self.late,
                self.worst.as_secs_f64() * 1000.0
            );
            *self = Self::new();
            self.last_render = Some(now);
        }
    }

    pub fn reset(&mut self) {
        *self = Self::new();
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn titles_lose_tags() {
        assert_eq!(super::clean_title("Aladdin (U) [S][!]"), "Aladdin");
        assert_eq!(super::clean_title("libbet"), "libbet");
        assert_eq!(super::clean_title("[BIOS]"), "[BIOS]");
    }
}
