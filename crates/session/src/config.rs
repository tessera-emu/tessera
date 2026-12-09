//! User configuration, stored as TOML.
//!
//! Every field has a default, so a partial or empty file is valid and new
//! options never break old config files. Unknown keys are ignored.

use std::collections::BTreeMap;
use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::input::{Action, default_bindings};

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    pub general: General,
    pub emulation: Emulation,
    pub video: Video,
    pub audio: Audio,
    pub input: Input,
    pub paths: PathSettings,
    /// Per-system settings: `[systems.gb] palette = "pocket"`. Keys and
    /// values come from each system's `SystemSettings` schema.
    pub systems: BTreeMap<String, BTreeMap<String, String>>,
    /// How the player arranged the on-screen gamepad, per system and
    /// orientation: `[touch.gb-landscape] scale = 1.2`, and
    /// `moved = { East = [0.9, 0.5] }` for a control centred at those
    /// shares of the screen's width and height.
    pub touch: BTreeMap<String, TouchLayout>,
    pub window: WindowSettings,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct General {
    /// Save the game's state on exit and restore it on the next launch.
    pub auto_resume: bool,
    /// How the library shows games: `"grid"` or `"list"`.
    pub library_view: LibraryView,
    /// Show the frame rate and speed while a game plays.
    pub show_fps: bool,
    /// Rewind and fast-forward buttons on the on-screen gamepad.
    pub touch_speed_buttons: bool,
}

/// The desktop window.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct WindowSettings {
    pub fullscreen: bool,
    /// No title bar or border.
    pub borderless: bool,
    /// The size last picked from the window sizes in the pause menu, in
    /// physical pixels; the window opens at it.
    pub size: Option<[u32; 2]>,
}

/// One arrangement of the on-screen gamepad.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct TouchLayout {
    /// Every control's size, times the default.
    pub scale: f32,
    /// Controls moved from their default places, by name (`dpad`, or the
    /// button: `East`, `Start`...).
    pub moved: BTreeMap<String, [f32; 2]>,
}

impl Default for TouchLayout {
    fn default() -> Self {
        Self { scale: 1.0, moved: BTreeMap::new() }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum LibraryView {
    #[default]
    Grid,
    List,
}

/// Extra folders. Saves, states and screenshots always use the data folder.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct PathSettings {
    /// Firmware collections to search, before the built-in `bios` folder.
    /// Files are found by name anywhere up to two folder levels deep, so
    /// existing collections work as they are: `bios = ["L:/library/bios"]`.
    pub bios: Vec<std::path::PathBuf>,
    /// Game folders for the library, watched for changes (desktop). Games
    /// are found up to two folder levels deep: `roms = ["L:/roms"]` lists
    /// `L:/roms/gb/Tetris.gb`. Android uses folders picked in the app.
    pub roms: Vec<std::path::PathBuf>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Emulation {
    /// How far back rewind can go. 0 disables rewind.
    pub rewind_seconds: u32,
    /// Capture a rewind point every N frames (higher = less memory, coarser rewind).
    pub rewind_interval: u32,
    /// Fast-forward multiplier; 0 runs as fast as possible.
    pub fast_forward_speed: u32,
}

/// How the game picture is shown.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Video {
    pub scaling: Scaling,
    /// Show pixels at the original display's shape (`SystemInfo::pixel_aspect`)
    /// rather than square.
    pub aspect_correction: bool,
}

/// How the game picture fills the window.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Scaling {
    /// The largest whole multiple that fits: every pixel the same size.
    #[default]
    Integer,
    /// As large as fits, keeping the shape.
    Fit,
    /// Fill the window.
    Stretch,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Audio {
    /// 0.0 to 1.0.
    pub volume: f32,
    /// Target amount of queued audio. Lower = less lag, higher = fewer dropouts.
    pub latency_ms: u32,
    /// The output device by name; `None` follows the system's default.
    pub device: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Input {
    /// Action name → input codes (`"Key:Z"`, `"Pad:South"`). Any code in the
    /// list triggers the action.
    pub bindings: BTreeMap<String, Vec<String>>,
}

impl Default for General {
    fn default() -> Self {
        Self { auto_resume: true, library_view: LibraryView::Grid, show_fps: false, touch_speed_buttons: true }
    }
}

impl Default for Emulation {
    fn default() -> Self {
        Self { rewind_seconds: 20, rewind_interval: 2, fast_forward_speed: 0 }
    }
}

impl Default for Audio {
    fn default() -> Self {
        Self { volume: 1.0, latency_ms: 64, device: None }
    }
}

impl Default for Input {
    fn default() -> Self {
        Self { bindings: default_bindings() }
    }
}

#[derive(Debug)]
pub enum ConfigError {
    Io(std::io::Error),
    Parse(toml::de::Error),
}

impl std::fmt::Display for ConfigError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Io(e) => write!(f, "{e}"),
            Self::Parse(e) => write!(f, "{e}"),
        }
    }
}

impl std::error::Error for ConfigError {}

impl Config {
    /// Load from `path`. A missing file yields the defaults (and writes them
    /// out so users have something to edit). A broken file is an error, so
    /// the caller can report it instead of silently overwriting it.
    pub fn load_or_create(path: &Path) -> Result<Self, ConfigError> {
        match std::fs::read_to_string(path) {
            Ok(text) => {
                let mut cfg: Config = toml::from_str(&text).map_err(ConfigError::Parse)?;
                cfg.fill_missing_bindings();
                Ok(cfg)
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                let cfg = Config::default();
                if let Err(e) = cfg.save(path) {
                    log::warn!("could not write default config to {}: {e}", path.display());
                }
                Ok(cfg)
            }
            Err(e) => Err(ConfigError::Io(e)),
        }
    }

    pub fn save(&self, path: &Path) -> std::io::Result<()> {
        let text = toml::to_string_pretty(self).map_err(std::io::Error::other)?;
        crate::storage::write_atomic(path, text.as_bytes())
    }

    /// Actions added in newer versions get their default bindings without
    /// touching anything the user customised.
    fn fill_missing_bindings(&mut self) {
        for (action, codes) in default_bindings() {
            self.input.bindings.entry(action).or_insert(codes);
        }
    }

    /// Settings for one system, as stored in `[systems.<id>]`.
    pub fn system_settings(&self, system_id: &str) -> Option<&BTreeMap<String, String>> {
        self.systems.get(system_id)
    }

    /// Codes bound to `action`.
    pub fn bindings_for(&self, action: Action) -> &[String] {
        self.input.bindings.get(action.name()).map_or(&[], Vec::as_slice)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn empty_file_gives_defaults() {
        let cfg: Config = toml::from_str("").unwrap();
        assert_eq!(cfg.emulation.rewind_seconds, 20);
        assert!(cfg.general.auto_resume);
    }

    #[test]
    fn round_trips_through_toml() {
        let mut cfg = Config::default();
        cfg.systems.entry("gb".into()).or_default().insert("palette".into(), "pocket".into());
        let touch = cfg.touch.entry("gb-landscape".into()).or_default();
        touch.scale = 1.25;
        touch.moved.insert("East".into(), [0.9, 0.5]);
        let text = toml::to_string_pretty(&cfg).unwrap();
        let back: Config = toml::from_str(&text).unwrap();
        assert_eq!(back, cfg);
    }

    #[test]
    fn partial_bindings_keep_other_defaults() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.toml");
        std::fs::write(&path, "[input.bindings]\nstart = [\"Key:Space\"]\n").unwrap();
        let cfg = Config::load_or_create(&path).unwrap();
        assert_eq!(cfg.bindings_for(Action::Start), ["Key:Space"]);
        assert!(!cfg.bindings_for(Action::Up).is_empty(), "missing actions get defaults");
    }

    #[test]
    fn missing_file_is_created_and_broken_file_is_an_error() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("sub/config.toml");
        Config::load_or_create(&path).unwrap();
        assert!(path.exists());
        std::fs::write(&path, "this is = = not toml").unwrap();
        assert!(matches!(Config::load_or_create(&path), Err(ConfigError::Parse(_))));
    }
}
