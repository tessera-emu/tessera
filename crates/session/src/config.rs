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
    /// One game's own system settings, over its system's:
    /// `[games."gb/Tetris (World)"] palette = "gray"`, by its system and the
    /// ROM file's name without its extension (as saves are).
    pub games: BTreeMap<String, BTreeMap<String, String>>,
    /// How the player arranged the on-screen gamepad, per system and
    /// orientation: `[touch.gb-landscape] scale = 1.2`, and
    /// `moved = { East = [0.9, 0.5] }` for a control centered at those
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
    /// The FPS counter while a game plays: off, the frame rate, or that
    /// with a panel of what the app is doing.
    pub fps_counter: FpsCounter,
    /// Rewind and fast-forward buttons on the on-screen gamepad.
    pub touch_speed_buttons: bool,
    /// The skin, by name: a `.slint` file or a folder with `skin.slint` in
    /// the skins folder. None is the built-in one.
    pub skin: Option<String>,
    /// Dark or light screens, or the system's choice (General > Theme).
    pub theme: ThemeChoice,
    /// Whose names the hints give a controller's buttons (Settings › Button
    /// names); `auto` goes by the controller's name.
    pub button_names: ButtonNames,
    /// What search types with (General › Search keyboard): the system's
    /// keyboard, or Tessera's on-screen keys picked with the d-pad. `auto`
    /// is the system's on Android and Tessera's elsewhere.
    pub search_keyboard: SearchKeyboard,
    /// How the system screens draw each system (General › System icons):
    /// the console or its controller.
    pub system_icons: SystemIcons,
    /// Ask GitHub at start whether a newer release of the channel is out
    /// (General › Check for updates). Dev builds never ask.
    pub check_updates: bool,
}

/// General > Theme.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ThemeChoice {
    #[default]
    Dark,
    Light,
    System,
}

/// Whose names the hints give a controller's buttons.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ButtonNames {
    #[default]
    Auto,
    Xbox,
    PlayStation,
    Nintendo,
}

/// General › FPS counter (in Video).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum FpsCounter {
    #[default]
    Off,
    /// Frames per second, and how many times faster while fast-forwarding.
    Simple,
    /// That, and a panel: speed, frame time, display, picture, shader,
    /// audio and GPU.
    Advanced,
}

impl FpsCounter {
    /// The next one, for the hotkey: off, simple, advanced, off.
    pub fn next(self) -> Self {
        match self {
            Self::Off => Self::Simple,
            Self::Simple => Self::Advanced,
            Self::Advanced => Self::Off,
        }
    }
}

/// General › System icons.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SystemIcons {
    #[default]
    Consoles,
    Controllers,
}

/// What search types with.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SearchKeyboard {
    #[default]
    Auto,
    System,
    Tessera,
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
    /// How opaque the controls are drawn, 0.1 to 0.6.
    pub opacity: f32,
}

impl Default for TouchLayout {
    fn default() -> Self {
        Self { scale: 1.0, moved: BTreeMap::new(), opacity: 0.14 }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum LibraryView {
    #[default]
    Grid,
    List,
}

/// Extra folders, and where game data goes.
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
    /// Where saves, states and screenshots go (in `saves`, `states` and
    /// `screenshots` folders there), if not the data folder.
    pub game_data: Option<std::path::PathBuf>,
    /// Keep them, and the play history, in a `Tessera` folder beside the
    /// `ROMs` folder the games are in, so they go where a card goes. Not
    /// set: only if another device left some there and this one has none.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub beside_games: Option<bool>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Emulation {
    /// How far back rewind can go, in at most 128 MB (fewer seconds where
    /// states change a lot). 0 disables rewind.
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
    pub aspect: Aspect,
}

/// The shape of a picture whose pixels weren't square on its display.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Aspect {
    /// As the display showed them (`SystemInfo::pixel_aspect`).
    #[default]
    #[serde(rename = "original")]
    Original,
    /// The whole picture at 4:3.
    #[serde(rename = "4:3")]
    FourThree,
    #[serde(rename = "square")]
    Square,
}

impl Aspect {
    /// How many times as wide as tall to show the pixels of a `width` by
    /// `height` picture. `original` is `SystemInfo::pixel_aspect`, `now`
    /// `System::pixel_aspect`. A system of square pixels, or with a shape
    /// of its own (the PlayStation's 4:3), keeps it.
    pub fn of(self, original: f32, now: f32, (width, height): (u32, u32)) -> f32 {
        match self {
            _ if original == 1.0 => now,
            Aspect::Original => now,
            Aspect::FourThree => 4.0 / 3.0 * height as f32 / width as f32,
            Aspect::Square => 1.0,
        }
    }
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
    /// Per-system changes to `bindings`: `[input.systems.gb] east = ["Key:X"]`
    /// replaces what `east` is bound to while a Game Boy game plays.
    pub systems: BTreeMap<String, BTreeMap<String, Vec<String>>>,
    /// Named sets of bindings to choose from: `[input.profiles."Couch"]`.
    pub profiles: BTreeMap<String, Profile>,
    /// The profile each system's games use, by system id; Default (the
    /// bindings above) where there's none.
    pub use_profile: BTreeMap<String, String>,
}

/// A named set of bindings: per-system changes to the shared bindings, as
/// in `Input::systems`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Profile {
    /// Use this profile whenever this controller (by name) is connected,
    /// whatever profile the system uses otherwise.
    pub device: Option<String>,
    pub systems: BTreeMap<String, BTreeMap<String, Vec<String>>>,
}

impl Default for General {
    fn default() -> Self {
        Self { auto_resume: true, library_view: LibraryView::Grid, fps_counter: FpsCounter::Off, touch_speed_buttons: true, skin: None, theme: ThemeChoice::Dark, button_names: ButtonNames::Auto, search_keyboard: SearchKeyboard::Auto, system_icons: SystemIcons::Consoles, check_updates: true }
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
        Self {
            bindings: default_bindings(),
            systems: BTreeMap::new(),
            profiles: BTreeMap::new(),
            use_profile: BTreeMap::new(),
        }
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
                cfg.us_spelling();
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

    /// Take what every player shares from `main`, the first player's config:
    /// the folders, the window, the audio device and the update check.
    pub fn share_from(&mut self, main: &Config) {
        self.paths = main.paths.clone();
        self.window = main.window.clone();
        self.audio.device = main.audio.device.clone();
        self.general.check_updates = main.general.check_updates;
    }

    pub fn save(&self, path: &Path) -> std::io::Result<()> {
        let text = toml::to_string_pretty(self).map_err(std::io::Error::other)?;
        crate::storage::write_atomic(path, text.as_bytes())
    }

    /// Settings saved before Tessera moved to US spelling: the Game Boy's
    /// "grey" palette is now "gray", and `palette_colours` is `palette_colors`.
    fn us_spelling(&mut self) {
        for settings in self.systems.values_mut().chain(self.games.values_mut()) {
            if let Some(colors) = settings.remove("palette_colours") {
                settings.entry("palette_colors".into()).or_insert(colors);
            }
            if let Some(palette) = settings.get_mut("palette")
                && palette == "grey"
            {
                *palette = "gray".into();
            }
        }
    }

    /// Actions added in newer versions get their default bindings without
    /// touching anything the user customized. So do controller bindings
    /// added to an action still at its keyboard-only default from before.
    fn fill_missing_bindings(&mut self) {
        for (action, codes) in default_bindings() {
            let keys: Vec<String> = codes.iter().filter(|c| c.starts_with("Key:")).cloned().collect();
            let is_rewind = action == "rewind";
            let saved = self.input.bindings.entry(action).or_insert_with(|| codes.clone());
            let old_rewind = is_rewind && *saved == crate::input::OLD_REWIND;
            if (*saved == keys && keys != codes) || old_rewind {
                *saved = codes;
            }
        }
    }

    /// Settings for one system, as stored in `[systems.<id>]`.
    pub fn system_settings(&self, system_id: &str) -> Option<&BTreeMap<String, String>> {
        self.systems.get(system_id)
    }

    /// The file to put in the slot of a game's cartridge, by its name in
    /// the library: `[games."snes/RPG Tsukuru 2 (Japan)"] memory_pack = "..."`.
    pub fn slot_file(&self, game: &str) -> Option<&str> {
        self.games.get(game)?.get(SLOT).map(String::as_str).filter(|name| !name.is_empty())
    }

    /// Put the next of `files` in the slot of a game's cartridge, or the
    /// one before; past either end the slot is empty.
    pub fn step_slot_file(&mut self, game: &str, files: &[String], forward: bool) {
        let now = self.slot_file(game).and_then(|name| files.iter().position(|f| f == name));
        let next = match (now, forward) {
            (None, true) => files.first(),
            (None, false) => files.last(),
            (Some(i), true) => files.get(i + 1),
            (Some(i), false) => i.checked_sub(1).and_then(|i| files.get(i)),
        };
        match next {
            Some(name) => {
                self.games.entry(game.to_string()).or_default().insert(SLOT.to_string(), name.clone());
            }
            None => self.empty_slot(game),
        }
    }

    /// Take out what is in the slot of a game's cartridge.
    pub fn empty_slot(&mut self, game: &str) {
        if let Some(own) = self.games.get_mut(game) {
            own.remove(SLOT);
            if own.is_empty() {
                self.games.remove(game);
            }
        }
    }

    /// The settings a game plays with: its own over its system's.
    pub fn game_settings(&self, system_id: &str, game: &str) -> BTreeMap<String, String> {
        let mut all = self.systems.get(system_id).cloned().unwrap_or_default();
        if let Some(own) = self.games.get(game) {
            all.extend(own.iter().map(|(k, v)| (k.clone(), v.clone())));
        }
        all
    }

    /// Codes bound to `action`.
    pub fn bindings_for(&self, action: Action) -> &[String] {
        self.input.bindings.get(action.name()).map_or(&[], Vec::as_slice)
    }

    /// The profile a system's games use: a connected controller's own
    /// profile, or else the one chosen for the system (`None`: Default).
    pub fn profile_for(&self, system_id: &str, connected: &[String]) -> Option<&str> {
        let by_device = self.input.profiles.iter().find(|(_, p)| p.device.as_ref().is_some_and(|d| connected.contains(d)));
        by_device
            .map(|(name, _)| name.as_str())
            .or_else(|| self.chosen_profile(system_id))
    }

    /// The profile chosen for a system, if it still exists (`None`: Default).
    pub fn chosen_profile(&self, system_id: &str) -> Option<&str> {
        self.input.use_profile.get(system_id).map(String::as_str).filter(|n| self.input.profiles.contains_key(*n))
    }

    /// The bindings in force for a system's games: the shared ones, with the
    /// system's own changes over them.
    pub fn bindings_for_system(&self, system_id: &str) -> BTreeMap<String, Vec<String>> {
        self.bindings_in(system_id, None)
    }

    /// The bindings for a system's games under a profile (`None`: Default).
    pub fn bindings_in(&self, system_id: &str, profile: Option<&str>) -> BTreeMap<String, Vec<String>> {
        let own = match profile {
            Some(name) => self.input.profiles.get(name).and_then(|p| p.systems.get(system_id)),
            None => self.input.systems.get(system_id),
        };
        let mut all = self.input.bindings.clone();
        if let Some(own) = own {
            all.extend(own.iter().map(|(k, v)| (k.clone(), v.clone())));
        }
        all
    }
}

/// The key of what goes in the slot of a game's cartridge, among the
/// game's own settings.
pub const SLOT: &str = "memory_pack";

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_slots_file_steps_through_the_files_and_out() {
        let mut c = Config::default();
        let files = ["A.bs".to_string(), "B.bs".to_string()];
        assert_eq!(c.slot_file("Game"), None);
        c.step_slot_file("Game", &files, true);
        assert_eq!(c.slot_file("Game"), Some("A.bs"));
        c.step_slot_file("Game", &files, true);
        assert_eq!(c.slot_file("Game"), Some("B.bs"));
        c.step_slot_file("Game", &files, true);
        assert!(c.slot_file("Game").is_none() && c.games.is_empty(), "empty past the last");
        c.step_slot_file("Game", &files, false);
        assert_eq!(c.slot_file("Game"), Some("B.bs"));
        // A file that has gone from the library steps as an empty slot.
        c.step_slot_file("Game", &files[..1], true);
        assert_eq!(c.slot_file("Game"), Some("A.bs"));
        c.empty_slot("Game");
        assert!(c.games.is_empty());
    }

    #[test]
    fn empty_file_gives_defaults() {
        let cfg: Config = toml::from_str("").unwrap();
        assert_eq!(cfg.emulation.rewind_seconds, 20);
        assert!(cfg.general.auto_resume);
    }

    #[test]
    fn aspect_changes_only_pixels_that_were_not_square() {
        let nes = (256, 240);
        assert_eq!(Aspect::Original.of(1.25, 1.25, nes), 1.25);
        assert_eq!(Aspect::Square.of(1.25, 1.25, nes), 1.0);
        let width = 256.0 * Aspect::FourThree.of(1.25, 1.25, nes);
        assert!((width - 320.0).abs() < 0.01);
        // A Game Boy, and a PlayStation that says 4:3 itself.
        for a in [Aspect::Original, Aspect::FourThree, Aspect::Square] {
            assert_eq!(a.of(1.0, 1.0, (160, 144)), 1.0);
            assert_eq!(a.of(1.0, 0.5, (640, 240)), 0.5);
        }
        // Betas and 0.1 had an on/off switch, off by default.
        let old: Config = toml::from_str("[video]\naspect_correction = false").unwrap();
        assert_eq!(old.video.aspect, Aspect::Original);
        let set: Config = toml::from_str("[video]\naspect = \"4:3\"").unwrap();
        assert_eq!(set.video.aspect, Aspect::FourThree);
    }

    #[test]
    fn profiles_by_choice_or_by_controller() {
        let mut cfg = Config::default();
        let p = cfg.input.profiles.entry("Couch".into()).or_default();
        p.systems.entry("gb".into()).or_default().insert("east".into(), vec!["Pad:North".into()]);
        assert_eq!(cfg.profile_for("gb", &[]), None, "Default until chosen");
        cfg.input.use_profile.insert("gb".into(), "Couch".into());
        assert_eq!(cfg.profile_for("gb", &[]), Some("Couch"));
        assert_eq!(cfg.bindings_in("gb", Some("Couch"))["east"], ["Pad:North"]);
        assert_eq!(cfg.bindings_in("gb", Some("Couch"))["south"], ["Key:Z", "Pad:South"], "the rest shared");

        // A controller's own profile wins while it's connected.
        cfg.input.profiles.entry("Xbox".into()).or_default().device = Some("Xbox Wireless Controller".into());
        assert_eq!(cfg.profile_for("gb", &["Xbox Wireless Controller".into()]), Some("Xbox"));
        // A deleted profile falls back to Default.
        cfg.input.profiles.remove("Couch");
        assert_eq!(cfg.profile_for("gb", &[]), None);
    }

    #[test]
    fn old_british_settings_still_load() {
        let mut cfg: Config = toml::from_str(
            "[systems.gb]\npalette = \"grey\"\n[games.\"Tetris\"]\npalette = \"custom\"\npalette_colours = \"#ffffff #aaaaaa #555555 #000000\"\n",
        )
        .unwrap();
        cfg.us_spelling();
        assert_eq!(cfg.systems["gb"]["palette"], "gray");
        assert_eq!(cfg.games["Tetris"]["palette_colors"], "#ffffff #aaaaaa #555555 #000000");
        assert!(!cfg.games["Tetris"].contains_key("palette_colours"));
    }

    #[test]
    fn round_trips_through_toml() {
        let mut cfg = Config::default();
        cfg.systems.entry("gb".into()).or_default().insert("palette".into(), "pocket".into());
        let touch = cfg.touch.entry("gb-landscape".into()).or_default();
        touch.scale = 1.25;
        touch.moved.insert("East".into(), [0.9, 0.5]);
        let couch = cfg.input.profiles.entry("Couch".into()).or_default();
        couch.device = Some("Xbox Wireless Controller".into());
        couch.systems.entry("gb".into()).or_default().insert("east".into(), vec!["Pad:North".into()]);
        cfg.input.use_profile.insert("gb".into(), "Couch".into());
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
    fn old_keyboard_only_hotkeys_get_controller_defaults() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.toml");
        let text = "[input.bindings]
save_state = [\"Key:F5\"]
load_state = [\"Key:F9\"]
";
        std::fs::write(&path, text).unwrap();
        let cfg = Config::load_or_create(&path).unwrap();
        assert_eq!(cfg.bindings_for(Action::SaveState), ["Key:F5", "Pad:Back+Pad:RightShoulder"]);
        assert_eq!(cfg.bindings_for(Action::LoadState), ["Key:F9"], "changed by the user: kept");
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
