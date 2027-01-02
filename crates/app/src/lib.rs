//! The Tessera app: library, menus and skins on Slint.
//!
//! Platform shells (`frontends/desktop`, `frontends/android`) set up Slint's
//! backend for their platform, then call [`run`] with what only they know
//! (where games, settings and skins live, how to read controllers). Everything
//! the user sees is decided here and drawn by the skin.
//!
//! Phase 3.1, in progress: the library is browsed with a controller, keys or
//! touch; a picked game runs in Slint's frame hook, paced to the display, and
//! is drawn through the game pass. The menu button pauses it (resume, reset,
//! quit to library). Sound plays through the platform's output (see
//! [`Platform::audio`]).

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime};

use anyhow::{Context, Result, anyhow};
use slint::{ComponentHandle, ModelRc, VecModel};
use slint_interpreter::{ComponentInstance, Value};
use tessera_core::{Framebuffer, InputState};
use tessera_loader::{Core, GameSystem, SYSTEMS, SystemKind};
use tessera_session::input::Action;
use tessera_session::nav::{self, NavAction, NavInput};
use tessera_session::{
    ButtonNames, Config, FpsCounter, InputMapper, LibraryView, Notice, SLOT_COUNT, SearchKeyboard,
    Session, Status,
};

mod app_menu;
mod update_check;
mod audio;
pub mod bench;
mod bindings;
mod browse;
mod by_system;
mod choices;
mod copy_save;
mod fonts;
mod link;
mod game_pass;
pub mod gpu;
mod gun;
mod icons;
mod keyboard;
mod labels;
pub mod input;
pub mod library;
pub mod save_transfer;
mod pacing;
mod places;
mod played;
mod players;
mod recordings;
mod settings;
pub mod shader_get;
mod setup;
mod shaders;
mod stats;
pub mod skin;
mod system_page;
mod tessera_folder;
mod touch;

pub use audio::NullAudio;
pub use input::{InputFrame, InputSource, Pad};
pub use library::{DirFolders, FoundFile, GameFolders};
pub use tessera_loader::ReadSeek;
pub use pacing::VsyncSource;
pub use skin::SkinSource;
pub use tessera_loader::extensions as game_extensions;
pub use tessera_platform::AudioOutput;
use tessera_session::config::PathSettings;
use tessera_session::stored::{self, Loaded};
use tessera_folder::At;
pub use tessera_session::Paths;

use browse::Browse;
use game_pass::GamePass;
use browse::Filter;
use library::Entry;
use pacing::FrameClock;
use played::Played;

/// How often input is read and menus updated. Input runs on its own timer
/// so menus respond while nothing is being redrawn.
const INPUT_INTERVAL: Duration = Duration::from_millis(4);

/// How often the library screen checks its folders for changes.
const FOLDER_CHECK_INTERVAL: Duration = Duration::from_secs(1);

/// Where the library's games come from.
pub enum Folders {
    /// Folders on the file system: these (say, from the command line) plus
    /// `roms` under `[paths]` in the config file. Watched for changes.
    Dirs(Vec<PathBuf>),
    /// The platform's own (Android: folders the user picked).
    Platform(Box<dyn GameFolders>),
}

/// Asks for a folder, with a title; None if the user cancels.
pub type PickFolder = dyn Fn(&str) -> Option<PathBuf>;

/// What the platform shell tells the app.
pub struct Platform {
    /// Where games are found.
    pub folders: Folders,
    /// Where the config file, saves, states and screenshots go.
    pub paths: Paths,
    /// The skin to start with; the built-in one is used if it fails.
    pub skin: SkinSource,
    /// Part of a game's title (any case) to start at launch, for hands-off
    /// test runs.
    pub autostart: Option<String>,
    /// A game file to start at launch: one the system opened Tessera with
    /// ("Open with", a file given on the command line).
    pub open: Option<PathBuf>,
    /// Run the benchmark on a made-up library of this many games, then
    /// quit (see [`bench`]). Its library and config replace `folders` and
    /// `paths`; `skin` is measured.
    pub bench: Option<usize>,
    /// Display vsync timestamps, where the platform has them (Android).
    /// Without one, frames are driven by continuous redraws.
    pub vsync: Option<std::sync::Arc<dyn VsyncSource>>,
    /// Keyboards and controllers.
    pub input: Box<dyn InputSource>,
    /// Where sound goes: one stream, open for the app's lifetime. The
    /// session resamples each game's audio to its rate. [`NullAudio`] if
    /// the platform's output can't be opened.
    pub audio: Box<dyn AudioOutput>,
    /// Ask the user for a game file to open (desktop: the system's open
    /// dialog). Blocks until they choose; `None` if they cancel. Without
    /// one, games come only from the library.
    pub pick_file: Option<Box<dyn Fn() -> Option<PathBuf>>>,
    /// Ask the user for a folder, with this title (desktop: the system's
    /// folder dialog). Blocks until they choose. Without one, the Folders
    /// settings can't add folders or move the game data.
    pub pick_folder: Option<Box<PickFolder>>,
    /// Ask for another emulator's saves folder where the picker can't
    /// block for an answer (Android). Without one, the RetroArch rows in
    /// Settings › Folders use `pick_folder`.
    pub pick_save_folder: Option<Box<dyn save_transfer::SaveFolderPicker>>,
    /// A desktop window's extras: with one, the pause menu offers
    /// fullscreen, borderless and window sizes, and F11 works.
    pub window: Option<Box<dyn DesktopWindow>>,
}

thread_local! {
    /// What `exiting` does, while the app runs.
    static CLOSE: RefCell<Option<Box<dyn FnOnce()>>> = const { RefCell::new(None) };
}

/// Save what is being played and let go of the sound, once. `run` calls it
/// at its end, which macOS doesn't let it get to: there Quit (its key, the
/// menu, the Dock, logging out) ends the process from inside the event
/// loop. So the desktop calls it as the loop exits.
pub fn exiting() {
    if let Some(close) = CLOSE.take() {
        close();
    }
}

/// What a desktop window can do beyond Slint's own window API.
pub trait DesktopWindow {
    /// The size of the monitor the window is on, in physical pixels.
    fn monitor_size(&self, window: &slint::Window) -> Option<(u32, u32)>;
}

/// The skin's `screen` property.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Screen {
    Library = 0,
    Playing = 1,
    Paused = 2,
    Settings = 3,
    /// The systems to pick from: the home screen.
    Systems = 4,
    /// Searching, with an on-screen keyboard.
    Search = 5,
    /// The TV's home: the games played last, one large.
    TvHome = 6,
    /// Typing a cheat's code and name, or a player's name, on the search
    /// screen's keyboard.
    Typing = 7,
    /// Who's playing? The players to pick from.
    Players = 8,
    /// Adding or changing a player.
    EditPlayer = 9,
    /// Where things go, at the first start ([`setup`]).
    Setup = 10,
}

/// Where a game was started from.
#[derive(Clone, Debug, PartialEq)]
enum CameFrom {
    Screen(Screen),
    /// A settings page, for firmware that starts alone: the page, those
    /// opened from it, the row and where the settings were opened from.
    Settings(usize, Vec<(SettingsPage, usize)>, usize, Screen),
}

/// The pause menu's items. Settings come with milestone 3.4.
#[derive(Clone, Copy, PartialEq, Debug)]
enum MenuItem {
    Resume,
    SaveState,
    LoadState,
    Cheats,
    Recordings,
    /// Join another Game Boy, or while joined, take the cable out.
    Link,
    Unplug,
    /// What a player past the first holds (2 to 8): a linked pair's second,
    /// or one at the system's other controllers.
    Player(u8),
    /// A game on several discs: the disc in the drive, stepped through.
    Disc,
    Settings,
    TouchControls,
    /// The keyboard on the screen, for a system that has one, on or off.
    Keyboard,
    WindowSize,
    /// The picture's scaling (Integer, Fit, Stretch), without a window.
    Picture,
    Fullscreen,
    Borderless,
    Reset,
    /// The rest of the menu, in a skin with places.
    More,
    Quit,
}

impl MenuItem {
    fn label(self) -> &'static str {
        match self {
            MenuItem::Resume => "Resume",
            MenuItem::SaveState => "Save state",
            MenuItem::LoadState => "Load state",
            MenuItem::Cheats => "Cheats",
            MenuItem::Recordings => "Recordings",
            MenuItem::Link => "Link cable",
            MenuItem::Unplug => "Unplug the cable",
            MenuItem::Player(n) => ["Player 2", "Player 3", "Player 4", "Player 5", "Player 6", "Player 7", "Player 8"][(n.clamp(2, 8) - 2) as usize],
            MenuItem::Disc => "Disc",
            MenuItem::Settings => "Settings",
            MenuItem::TouchControls => "Touch controls",
            MenuItem::Keyboard => "Keyboard",
            MenuItem::WindowSize => "Window size",
            MenuItem::Picture => "Picture",
            MenuItem::Fullscreen => "Fullscreen",
            MenuItem::Borderless => "Borderless",
            MenuItem::Reset => "Reset",
            MenuItem::More => "More",
            MenuItem::Quit => "Quit game",
        }
    }

    /// Its icon, by icons.slint's names.
    fn icon(self) -> &'static str {
        match self {
            MenuItem::Resume => "play",
            MenuItem::SaveState => "floppy",
            MenuItem::LoadState => "load",
            MenuItem::Cheats => "bolt",
            MenuItem::Recordings => "record",
            MenuItem::Link | MenuItem::Unplug => "link",
            MenuItem::Player(_) => "pad",
            MenuItem::Disc => "load",
            MenuItem::Settings => "settings",
            MenuItem::TouchControls | MenuItem::Keyboard => "grid",
            MenuItem::WindowSize
            | MenuItem::Picture
            | MenuItem::Fullscreen
            | MenuItem::Borderless => "expand",
            MenuItem::Reset => "reset",
            MenuItem::More => "chevron-right",
            MenuItem::Quit => "exit",
        }
    }
}

/// The pause menu for a skin: the save-state items only if it can show the
/// slots, arranging the on-screen gamepad once the screen's been touched,
/// and the window's size and kind on desktop. With a settings screen, the
/// cheats and recordings, and fullscreen and borderless are found there instead. Without a window, the
/// picture's scaling takes the window size's place.
fn menu_for(
    has_slots: bool,
    touch: bool,
    window: bool,
    settings: bool,
) -> Vec<MenuItem> {
    use MenuItem::*;
    let mut menu = vec![Resume];
    if has_slots {
        menu.extend([SaveState, LoadState]);
    }
    if settings {
        menu.extend([Cheats, Recordings, Settings]);
    }
    if touch {
        menu.push(TouchControls);
    }
    if window {
        menu.push(WindowSize);
    } else {
        menu.push(Picture);
    }
    if window && !settings {
        menu.extend([Fullscreen, Borderless]);
    }
    menu.extend([Reset, Quit]);
    menu
}

/// Put the pause menu for the skin and the screen in the skin.
fn set_menu(st: &mut State, ui: &ComponentInstance) {
    // The selection stays on its item when rows come and go (a multitap's
    // Player rows), not on its place.
    let selected = st.menu.get(st.menu_item).copied();
    st.menu = menu_for(
        ui.get_property("slots").is_ok(),
        st.touch_used,
        st.window.is_some(),
        has_settings(ui),
    );
    // A linked pair isn't recorded (yet).
    let at = st.menu.iter().position(|&m| m == MenuItem::Recordings);
    match at {
        Some(i) if link::is_linked(st) => {
            let players = (2..=link::places(st) as u8 + 1).map(MenuItem::Player);
            st.menu.splice(i..=i, players.chain([MenuItem::Unplug]));
        }
        Some(i) if link::can_link(st) => st.menu.insert(i + 1, MenuItem::Link),
        _ => {}
    }
    // A system with more controllers: who plays each, but not while a
    // recording runs, which keeps only the first player's buttons (and
    // none while they play).
    let movie = st.session.as_ref().is_some_and(|s| s.movie().is_some());
    if link::has_second_port(st) && !movie {
        let at = st.menu.iter().position(|&m| m == MenuItem::Recordings);
        let at = at.or_else(|| st.menu.iter().position(|&m| m == MenuItem::Reset)).unwrap_or(st.menu.len());
        let rows = (2..=link::places(st) as u8 + 1).map(MenuItem::Player);
        st.menu.splice(at..at, rows);
        if link::others_hold(st) {
            st.menu.retain(|&m| m != MenuItem::Recordings);
        }
    }
    if st.session.as_ref().is_some_and(|s| !s.system().keyboard().is_empty()) {
        st.menu.insert(1, MenuItem::Keyboard);
    }
    // A game on several discs can change them, after the state items.
    if st.session.as_ref().is_some_and(|s| !s.system().discs().is_empty()) {
        let at = st.menu.iter().position(|&m| m == MenuItem::LoadState).map_or(1, |i| i + 1);
        st.menu.insert(at, MenuItem::Disc);
    }
    // Borderless needs the skin to bind `no-frame` to it.
    if ui.get_property("borderless").is_err() {
        st.menu.retain(|&m| m != MenuItem::Borderless);
    }
    // With places the menu is short, and the rest is under More.
    if st.places {
        use MenuItem::*;
        let main = |m: &MenuItem| matches!(m, Resume | Keyboard | SaveState | LoadState | Disc | Settings | Quit);
        if st.menu_more {
            st.menu.retain(|m| !main(m));
        } else {
            st.menu.retain(main);
            st.menu.insert(st.menu.len() - 1, More);
        }
    }
    skin::set_if_changed(ui, "menu-more", Value::Bool(st.menu_more));
    st.menu_item = match selected.and_then(|s| st.menu.iter().position(|&m| m == s)) {
        Some(i) => i,
        None => st.menu_item.min(st.menu.len().saturating_sub(1)),
    };
    let entries: Vec<Value> = st
        .menu
        .iter()
        .map(|&m| skin::menu_entry(m.label(), &menu_detail(st, ui, m), m.icon()))
        .collect();
    skin::set(ui, "menu", skin::model(entries));
}

/// The setting a menu item shows beside its label: "Slot 1", "5×", "On".
fn menu_detail(st: &State, ui: &ComponentInstance, item: MenuItem) -> String {
    let on_off = |on: bool| if on { "On" } else { "Off" }.to_string();
    match item {
        MenuItem::SaveState => st
            .session
            .as_ref()
            .map_or_else(String::new, |s| format!("Slot {}", s.slot().max(1))),
        MenuItem::Cheats => match st.session.as_ref().map_or(0, |s| s.cheats_on()) {
            0 => String::new(),
            n => format!("{n} on"),
        },
        MenuItem::Recordings => recordings::menu_detail(st),
        MenuItem::Player(n) => link::held_name(st, n as usize - 2),
        MenuItem::Disc => st.session.as_ref().map_or_else(String::new, |s| {
            let discs = s.system().discs();
            format!("{} of {}", s.system().current_disc() + 1, discs.len())
        }),
        MenuItem::Fullscreen => on_off(st.config.window.fullscreen),
        MenuItem::Borderless => on_off(st.config.window.borderless),
        MenuItem::WindowSize => {
            window_scale(st, ui).map_or_else(String::new, |n| format!("{n}\u{00D7}"))
        }
        MenuItem::Picture => settings::by_key("scaling").map_or_else(String::new, |e| {
            settings::shown(e, &st.config, &settings_context(st))
        }),
        _ => String::new(),
    }
}

/// What picking a save slot does.
#[derive(Clone, Copy, PartialEq, Debug)]
enum SlotAction {
    Save,
    Load,
}

/// The slots screen's columns: 5, unless the skin's `slot-columns` says.
fn slot_columns(ui: &ComponentInstance) -> usize {
    match skin::get_number(ui, "slot-columns") as usize {
        0 => 5,
        n => n,
    }
}

/// How long ago, in words: "Just now", "5 minutes ago", "Yesterday",
/// "3 days ago", "Last week", "2 weeks ago", "4 months ago".
fn ago(secs: u64) -> String {
    ago_in(secs, false)
}

/// [`ago`], or with `short` the 4:3 screen's shorter units ("12 min ago",
/// "3 hr ago", "2 wk ago", "4 mo ago", "1 yr ago").
fn ago_in(secs: u64, short: bool) -> String {
    const DAY: u64 = 86_400;
    let (n, long, abbr) = match secs {
        0..60 => return "Just now".into(),
        60..3600 => (secs / 60, "minute", "min"),
        3600..DAY => (secs / 3600, "hour", "hr"),
        DAY..172_800 => return "Yesterday".into(),
        172_800..604_800 => (secs / DAY, "day", ""),
        604_800..1_209_600 => return "Last week".into(),
        1_209_600..5_184_000 => (secs / (7 * DAY), "week", "wk"),
        5_184_000..31_536_000 => (secs / (30 * DAY), "month", "mo"),
        _ => (secs / (365 * DAY), "year", "yr"),
    };
    if short && !abbr.is_empty() {
        format!("{n} {abbr} ago")
    } else {
        format!("{n} {long}{} ago", if n == 1 { "" } else { "s" })
    }
}

/// When a game was last played, for the list view's column: [`ago_in`], or
/// "—" for never. `last` and `now` are in milliseconds.
fn played_when(last: Option<u64>, now: u64, short: bool) -> String {
    last.map_or_else(
        || "—".into(),
        |t| ago_in(now.saturating_sub(t) / 1000, short),
    )
}

/// A library control the skin reported.
enum LibraryEvent {
    AddFolder,
    /// A system filter choice, by index.
    System(usize),
    View(LibraryView),
    /// The search field was tapped or clicked.
    Search,
    SearchEdited(String),
    /// The search was confirmed (Enter, or the on-screen keyboard's Done).
    SearchDone,
    /// Mark or unmark the selected game as a favorite.
    Favorite,
    /// Show the next kind of game: originals, hacks...
    Kind,
    /// Ask for a game file to open.
    OpenFile,
}

struct State {
    folders: Arc<dyn GameFolders>,
    /// Desktop: the game folders given on the command line (the config's
    /// come after them). None where the platform keeps the folders.
    cli_dirs: Option<Vec<PathBuf>>,
    /// The platform's game folders, by name, for the Folders page.
    folder_names: Vec<String>,
    /// Which of `folder_names` hold firmware ([`GameFolders::firmware`]).
    folder_firmware: Vec<bool>,
    /// The BIOS folders as last looked at, for [`firmware_place`].
    bios_seen: RefCell<Option<(BiosPlaces, tessera_session::BiosFolders)>>,
    /// The platform's folders when games were last looked for, and which of
    /// them hold firmware.
    searched: (Vec<String>, Vec<bool>),
    /// The player asked for the scan that runs, and hears if it finds nothing.
    scan_asked: bool,
    /// The same folders as paths ([`GameFolders::picked`]).
    folder_paths: Vec<(PathBuf, bool)>,
    /// Android's own folders, which `folders` has along with the settings'.
    picked_folders: Option<Arc<dyn GameFolders>>,
    setup: Option<setup::Setup>,
    setup_clicked: Option<usize>,
    /// What setup's page showed last.
    setup_seen: (usize, usize, bool, bool),
    /// Everyone's paths with the game data in Tessera's own storage, where
    /// it is unless the config moves it.
    device_paths: Paths,
    /// Waiting for the user to allow writing beside the games, to move the
    /// saves there.
    awaiting_storage: bool,
    /// Android's picker is up for the Tessera folder.
    awaiting_folder: bool,
    /// The Tessera folder on its way to another place.
    moving: Option<(tessera_folder::Move, std::sync::mpsc::Receiver<std::io::Result<tessera_folder::Copied>>)>,
    /// Whether a Tessera folder that couldn't be reached is back: being
    /// looked for, and when that was last done.
    looking: Option<std::sync::mpsc::Receiver<Option<Paths>>>,
    looked: Instant,
    /// Where it was to go, when there's one already: to use or combine.
    move_found: Option<At>,
    /// Where it's to go, with this many bytes of games and BIOS files in
    /// it: to bring or leave.
    move_large: Option<(At, u64)>,
    entries: Vec<Entry>,
    /// The library being listed again, if it is.
    scan: Option<library::Scan>,
    /// When the library last checked its folders for changes.
    folders_checked: Instant,
    /// Part of a title to start once the first scan is done (lower case).
    autostart: Option<String>,
    /// A game file to start once the window is up ([`Platform::open`]).
    open_at_start: Option<PathBuf>,
    /// The AppImage's app menu entry (Settings > About), or None when not
    /// running from an AppImage.
    app_menu: Option<app_menu::Status>,
    /// The update check at start, until it answers.
    update_check: update_check::Check,
    /// A newer release, if the check found one (Home and Settings > About).
    update: Option<update_check::Update>,
    /// The benchmark, while it runs.
    bench: Option<bench::Bench>,
    /// What the library shows: filter, search, and which games pass.
    browse: Browse,
    /// The newest picture of each game that has one, by
    /// [`Entry::files_key`]; loaded again when a game ends.
    pictures: Option<HashMap<String, slint::Image>>,
    /// The picture a system's shaders are previewed on while none of its
    /// games has drawn one: its id, and the picture if there is any.
    still: Option<(&'static str, Option<Framebuffer>)>,
    /// When each game was last played, and favorites.
    played: Played,
    /// When the FPS counter last measured, and the frame count then.
    /// When the counter last updated, with the frames run and the game's
    /// pictures shown then.
    fps_since: Option<(Instant, u64, Option<u64>)>,
    /// What the FPS counter gathers between updates.
    stats: stats::Stats,
    /// The time since the frame before and the display's rate, from the
    /// latest frame hook, for the counter.
    frame_gap: Option<(Duration, Option<f64>)>,
    /// The GPU and graphics API, for the advanced counter: looked up once.
    gpu_name: Option<Option<String>>,
    /// The on-screen gamepad: shown after a touch, hidden on key or
    /// controller input.
    touch_visible: bool,
    touch_controls: Vec<touch::Control>,
    keyboard: keyboard::OnScreen,
    /// The window size and picture rectangle the controls were laid out
    /// for.
    touch_laid_out_for: Option<[f32; 7]>,
    /// How the controls looked when last sent to the skin.
    touch_looks: Vec<touch::Pressed>,
    /// The fingers on the gamepad, and the stick each has.
    touch_fingers: touch::Fingers,
    /// The hotkeys held on the gamepad (rewind, fast-forward).
    touch_hotkeys: Vec<Action>,
    /// A light gun's aim, in a game that has one.
    aiming: gun::Aiming,
    /// The screen has been touched this run: the pause menu offers to
    /// arrange the gamepad.
    touch_used: bool,
    /// Arranging the gamepad, from the pause menu.
    arranging: bool,
    /// The control a finger carries while arranging, and the finger's
    /// offset from its center.
    drag: Option<(usize, (f32, f32))>,
    /// A button on the arranging bar was tapped.
    arrange_clicked: Option<String>,
    /// See [`Platform::pick_file`].
    pick_file: Option<Rc<dyn Fn() -> Option<PathBuf>>>,
    /// See [`Platform::pick_folder`].
    pick_folder: Option<Rc<PickFolder>>,
    /// A folder to ask for, and what it's for, when the state is free.
    want_folder: Option<FolderFor>,
    /// See [`Platform::pick_save_folder`].
    save_picker: Option<Box<dyn save_transfer::SaveFolderPicker>>,
    /// The platform's picker was asked for a saves folder, for this.
    awaiting_save_folder: Option<SaveDirection>,
    /// The RetroArch core the export row writes saves for.
    export_core: &'static str,
    /// An import or export running on its own thread.
    transfer: Option<(SaveDirection, std::sync::mpsc::Receiver<Result<save_transfer::Report, String>>)>,
    /// What the last import or export did, for its row's help.
    transfer_result: Option<(SaveDirection, String)>,
    /// See [`Platform::window`].
    window: Option<Box<dyn DesktopWindow>>,
    /// The saved window settings have been applied (once the window
    /// exists).
    window_applied: bool,
    /// Until when to hold the window at its chosen size: dropping or
    /// adding the frame changes it a moment later, as Windows keeps the
    /// outer size.
    hold_size_until: Option<Instant>,
    /// The settings screen: its page and selected entry, and the screen
    /// to go back to.
    settings_page: usize,
    /// Pages opened inside the current tab (a system's page from Systems,
    /// Folders from General), each with the row to come back to.
    settings_sub: Vec<(SettingsPage, usize)>,
    /// The skin's Options | Controls switch: true for controls.
    settings_section_clicked: Option<bool>,
    /// A row of the other column of a system's page was tapped.
    settings_other_clicked: Option<usize>,
    /// The game being played, or played last, and where it is.
    game: Option<link::Game>,
    link: link::Link,
    /// The controllers connected, with their numbers, in the order they
    /// came, and the one used last.
    pads: Vec<(i32, String)>,
    last_pad: Option<i32>,
    /// The game being played, as the library names it (the skin's `game-title`).
    game_title: String,
    /// Its system, as the library names it (the skin's `game-system`).
    game_system: String,
    /// The keyboard was used after any controller (for the hints' names).
    keyboard_last: bool,
    /// The screen was touched after any key or button was pressed: search
    /// then types with the system's keyboard on Android.
    touch_last: bool,
    /// The screen Start was last pressed on: a tap counts only there, so a
    /// press that moved on (search's Go to results) doesn't open Settings
    /// on the next screen when it's let go.
    start_screen: Option<Screen>,
    /// The skin's `Theme.compact`: the tighter sizes on a small 4:3 screen,
    /// as last set.
    compact: bool,
    /// A system's page changes the game being played, not all its games.
    settings_for_game: bool,
    settings_item: usize,
    settings_from: Screen,
    /// Taps and clicks on the settings screen and the library's Settings.
    settings_events: Vec<SettingsEvent>,
    /// The audio devices offered, listed when the settings open.
    audio_devices: Vec<String>,
    /// Waiting for a key or button to bind, on a bindings page.
    capture: Option<bindings::Capture>,
    /// Delete this profile was pressed once: the next press deletes it.
    confirm_delete: bool,
    /// The controllers connected, by name.
    controllers: Vec<String>,
    /// The profile the running game's bindings come from (`None`: Default).
    active_profile: Option<String>,
    /// The window size the menu's labels were made for.
    menu_window_size: (u32, u32),
    /// The user asked to open a file: the input timer asks for it once the
    /// tick is over.
    want_file: bool,
    /// Library controls used on the skin (touch, mouse) since the last
    /// input tick.
    library_events: Vec<LibraryEvent>,
    /// Input codes held at the last input tick, to tell fresh presses.
    held: HashSet<String>,
    /// The player's paths: `shared`, with their own saves, config and times.
    paths: Paths,
    /// The paths everyone shares, which are the first player's.
    shared: Paths,
    players: tessera_session::Players,
    /// The picker: the player in focus, or one past the last for Add.
    player_item: usize,
    /// Taps on the players' screens since the last input tick.
    player_events: Vec<players::PlayerEvent>,
    editing: Option<players::Editing>,
    removing: Option<players::Removing>,
    /// Since when a game has been played, and its name, to count the time.
    playing_since: Option<(Instant, String)>,
    config: Config,
    /// The config file loaded, so changes may be saved to it. A file that
    /// didn't load is left alone.
    config_ok: bool,
    /// What the settings' files have, to write only what changes.
    config_saved: stored::Saved,
    session: Option<Session>,
    audio: audio::Metered,
    audio_fill: audio::FillMonitor,
    screen: Screen,
    /// The selected game, as an index into the games shown
    /// (`browse.shown`).
    selected: usize,
    /// The systems screen: the focused system and the maker tab.
    system_item: usize,
    maker: usize,
    /// How many systems and maker tabs the systems screen shows. Counting
    /// them goes through the whole library, which input, running every few
    /// milliseconds, mustn't.
    system_count: usize,
    maker_count: usize,
    /// The skin's taps on the systems screen.
    system_opened: Option<usize>,
    maker_clicked: Option<usize>,
    all_games_clicked: bool,
    /// The TV home: a game tapped (its place in the row), or -1 for Systems.
    tv_clicked: Option<i32>,
    /// A tab of the TV bar tapped: 0 Home, 1 Systems, 2 All games.
    tv_tab_clicked: Option<usize>,
    /// Where the caret is: `ROW_CONTENT`, `ROW_TABS` or `ROW_BAR`.
    nav_row: u8,
    /// Which of the bar's icons the caret is on, in `ROW_BAR`: `ICON_SEARCH`,
    /// `ICON_SETTINGS`, `ICON_PLAYER`, or 0 on its tabs.
    nav_icon: u8,
    /// The search screen's scope button was tapped.
    search_scope_clicked: bool,
    /// The search screen: the on-screen key in focus, a tapped key, and the
    /// screen to go back to.
    search_key: usize,
    /// The search result in focus, when the controller moved up into them
    /// from the keys; `None` while on the keys.
    search_result: Option<usize>,
    search_key_clicked: Option<usize>,
    search_from: Screen,
    /// The cheat being typed, on the typing screen.
    typing: Option<Typing>,
    /// The TV home: the game in focus in its row.
    tv_item: usize,
    /// How many games the TV home shows.
    tv_count: usize,
    /// The skin has places ([`places`]).
    places: bool,
    /// A place tapped, and a game whose options were asked for by a tap.
    place_clicked: Option<u8>,
    options_asked: Option<usize>,
    /// A game's options, while they show, and a tap on them.
    options: Option<places::Options>,
    options_clicked: Option<i32>,
    /// Home's caret, in a skin with places.
    home_row: usize,
    home_item: usize,
    /// The library's filter and kind, to go back to after a search.
    search_filter: Option<(Filter, Option<labels::Kind>)>,
    /// Settings opened on the game's own page: B goes back to the game.
    settings_direct: bool,
    /// The screen the game was started from, to go back to after it.
    came_from: CameFrom,
    /// A key or button was pressed since the app started.
    keys_used: bool,
    /// The pause menu shows what's under More.
    menu_more: bool,
    /// The pause menu, for this skin.
    menu: Vec<MenuItem>,
    /// The selected pause-menu item.
    menu_item: usize,
    /// The save slots shown over the pause menu, and what picking one does.
    slot_action: Option<SlotAction>,
    /// The selected slot, from 0.
    slot_item: usize,
    /// A slot tapped or clicked since the last input tick.
    slot_clicked: Option<usize>,
    /// The skin's Save / Load switch on the slots screen: "save" or "load".
    slot_mode_clicked: Option<String>,
    /// The page that copies a save to another player, over the slots, and a
    /// tap on it (or on the slots, to open it).
    copying: Option<copy_save::Copying>,
    copy_clicked: Option<usize>,
    /// The skin's back button.
    back_clicked: bool,
    input: Box<dyn InputSource>,
    nav: NavInput,
    mapper: InputMapper,
    /// Ignore the game controls until everything is released, so the
    /// button that started or resumed a game doesn't also press a button in
    /// it.
    hold_until_release: bool,
    /// A tile or menu item tapped or clicked since the last input tick.
    clicked: Option<usize>,
    menu_clicked: Option<usize>,
    /// Controller state for the next emulated frame.
    pad: InputState,
    /// Drives frames while a game runs, and measures the display.
    clock: FrameClock,
    /// The game pass's CRT effect (scanlines and an aperture grille).
    crt: bool,
    /// Notices on screen (the session's and the app's), newest last.
    toasts: Vec<Notice>,
    /// A game that takes a moment to put together, started once the notice
    /// that says so has been on the screen for this many polls more.
    starting: Option<(link::Game, u8)>,
    /// A notice was added outside the session since the skin was told.
    toasts_added: bool,
    /// The skin in use, when its file last changed, and when that was
    /// last looked at: a skin is reloaded when its file changes.
    skin: SkinSource,
    skin_modified: Option<SystemTime>,
    skin_checked: Instant,
    /// A skin to change to (or reload), at the end of the input tick.
    skin_wanted: Option<SkinSource>,
    /// Theme.system-icons, and the settings and skin they were made for.
    system_icons: Option<((tessera_session::SystemIcons, bool), SkinSource, Value)>,
    /// The skin changed in the same window: the game pass gives it the
    /// picture again.
    skin_needs_picture: bool,
    /// The skins folder's skins, and their names for the settings.
    skins: Vec<(String, PathBuf)>,
    skin_names: Vec<String>,
    /// The shaders folder's presets, for the settings.
    shader_names: Vec<String>,
    /// Presets' parameters, read once per visit to the settings.
    shader_params: RefCell<HashMap<String, Vec<shaders::Param>>>,
    /// The preset the game pass was given (its path in the shaders folder
    /// and when its files last changed), whether it loaded or not, and the
    /// parameter values it has.
    shader_given: Option<(String, Option<std::time::SystemTime>)>,
    shader_values: Vec<(String, f32)>,
    shader_checked: Instant,
    /// Presets that can be downloaded, the downloads under way, and the
    /// folder the Get shaders page shows (`""` for the top).
    shader_catalog: shader_get::Catalog,
    shader_downloads: shader_get::Downloads,
    shader_folder: String,
}

const MISSING_SAVES: &str = "Your Tessera folder can't be reached: saves and settings go on this device until it's back";

/// Run the app until its window closes. Slint's backend must already be set
/// up by the shell.
pub fn run(mut platform: Platform) -> Result<()> {
    // A benchmark runs on its own library with a fresh config, next to the
    // data folder.
    let bench = match platform.bench {
        Some(games) => {
            let data = platform.paths.library_cache.parent().map(Path::to_path_buf).unwrap_or_default();
            let setup = bench::set_up(&data, games).context("setting up the bench")?;
            platform.paths = Paths::new(&setup.config_dir, &setup.data_dir);
            platform.folders = Folders::Dirs(vec![setup.games_dir]);
            platform.autostart = None;
            Some(bench::Bench::new(&data, games))
        }
        None => None,
    };
    let cli_dirs = match &platform.folders {
        Folders::Dirs(dirs) => Some(dirs.clone()),
        Folders::Platform(_) => None,
    };
    let device_paths = platform.paths.clone();
    let roots: Vec<PathBuf> = match &platform.folders {
        Folders::Dirs(dirs) => dirs.iter().cloned().chain(stored::on_device(&device_paths).paths.roms).collect(),
        Folders::Platform(f) => f.paths(),
    };
    // Before anything is written.
    let first = bench.is_none() && setup::is_first(&device_paths);
    let (shared, at, brought) = tessera_folder::open(&device_paths, &roots);
    log::info!("saves: in {}", shared.game_data_folder().display());
    let players = tessera_session::Players::load(&shared.players);
    let Loaded { mut config, saved: config_saved, ok: config_ok } = stored::load(&shared, players.current);
    tessera_loader::use_names(config.general.pc_engine, config.general.mega_drive);
    // Until it's done, whatever this start is for.
    config.general.setup_pending |= first;
    tessera_folder::copy_to_device(&shared, &device_paths, players.current);
    let picked_folders: Option<Arc<dyn GameFolders>> = match platform.folders {
        Folders::Dirs(_) => None,
        Folders::Platform(f) => Some(Arc::from(f)),
    };
    let folders = game_folders(&picked_folders, cli_dirs.as_deref().unwrap_or_default(), &config.paths);
    // The rest of the paths are the player's own.
    platform.paths = shared.for_player(players.current);
    // Firmware in folders only the platform's own reader reaches.
    let firmware_list = platform.paths.library_cache.with_file_name("firmware.tsv");
    let firmware: Arc<dyn tessera_session::FirmwareSource> = Arc::new(library::FirmwareIndex::new(folders.clone(), firmware_list));
    let [mut device_paths, mut shared] = [device_paths, shared];
    for paths in [&mut platform.paths, &mut device_paths, &mut shared] {
        paths.firmware = Some(firmware.clone());
    }
    // The last listing shows at once; the window comes up while the
    // folders are listed again.
    let entries = library::cached(&platform.paths).unwrap_or_default();
    // Not if the player asks for that by hand, once there's a library.
    let given = platform.autostart.is_some() || cli_dirs.as_ref().is_some_and(|d| !d.is_empty());
    let scan = if config.general.find_games || given || !library::all_read(&platform.paths) {
        Some(library::Scan::start(folders.clone(), platform.paths.clone(), &entries))
    } else {
        folders.leave();
        None
    };

    // The design's fonts, before any skin draws text.
    fonts::register();

    // The skin: one given at launch, or the one chosen in the settings.
    let _ = std::fs::create_dir_all(&platform.paths.skins);
    let skins = skin::find(&platform.paths.skins);
    match shaders::install_bundled(&platform.paths.shaders) {
        Ok(true) => log::info!(
            "shaders: bundled set written to {}",
            platform.paths.shaders.display()
        ),
        Ok(false) => {}
        Err(e) => log::warn!("shaders: cannot write the bundled set: {e}"),
    }
    let shader_names = shaders::find(&platform.paths.shaders);
    let mut skin_source = match (&platform.skin, &config.general.skin) {
        (SkinSource::BuiltIn, Some(name)) => skin_named(&skins, Some(name)).unwrap_or_else(|| {
            log::warn!("no skin {name:?} in {}", platform.paths.skins.display());
            SkinSource::BuiltIn
        }),
        (given, _) => given.clone(),
    };
    // Skin problems show as toasts too: the log isn't where people look.
    let (ui, skin_problems) = match skin::load(&skin_source) {
        Ok(loaded) => loaded,
        Err(e) if skin_source != SkinSource::BuiltIn => {
            skin_source = SkinSource::BuiltIn;
            log::error!("{e:#}; using the built-in skin");
            let (ui, mut problems) = skin::load(&SkinSource::BuiltIn)?;
            problems.insert(
                0,
                "The skin didn't load (see the log): using the built-in one".into(),
            );
            (ui, problems)
        }
        Err(e) => return Err(e),
    };

    skin::set(&ui, "selected", Value::Number(0.0));
    skin::set(&ui, "screen", Value::Number(Screen::Library as i32 as f64));
    // Skins without the slots screen get the menu without save states.
    let menu = menu_for(ui.get_property("slots").is_ok(), false, false, false);
    let menu_entries: Vec<Value> = menu
        .iter()
        .map(|m| skin::menu_entry(m.label(), "", m.icon()))
        .collect();
    skin::set(&ui, "menu", skin::model(menu_entries));
    skin::set(&ui, "slot-action", Value::String("".into()));
    skin::set(&ui, "app-version", Value::String(app_version().into()));

    let mut input = platform.input;
    input.attach(ui.window());
    let mut audio = audio::Metered::new(platform.audio);
    // The device the user chose, if not the system's default.
    if let Some(name) = config.audio.device.as_deref() {
        audio.use_device(Some(name));
    }
    let state = Rc::new(RefCell::new(State {
        mapper: InputMapper::new(&config.input.bindings),
        folder_names: folders.names(),
        bios_seen: RefCell::default(),
        folder_firmware: folders.firmware(),
        searched: (folders.names(), folders.firmware()),
        scan_asked: false,
        folder_paths: folders.picked(),
        picked_folders,
        setup: None,
        setup_clicked: None,
        setup_seen: Default::default(),
        folders,
        cli_dirs,
        device_paths,
        awaiting_storage: false,
        awaiting_folder: false,
        moving: None,
        move_found: None,
        move_large: None,
        entries,
        scan,
        folders_checked: Instant::now(),
        looking: None,
        looked: Instant::now(),
        autostart: platform.autostart.map(|s| s.to_lowercase()),
        open_at_start: platform.open,
        app_menu: app_menu::status_at_start(app_id()),
        // Not for a benchmark, which runs on a fresh config.
        update_check: if config.general.check_updates && bench.is_none() {
            update_check::Check::start(CHANNEL)
        } else {
            update_check::Check::default()
        },
        update: None,
        bench,
        browse: Browse::default(),
        pictures: None,
        still: None,
        played: Played::load(&platform.paths.played),
        fps_since: None,
        stats: stats::Stats::default(),
        frame_gap: None,
        gpu_name: None,
        touch_visible: false,
        touch_controls: Vec::new(),
        keyboard: keyboard::OnScreen::default(),
        touch_laid_out_for: None,
        touch_looks: Vec::new(),
        touch_fingers: touch::Fingers::default(),
        touch_hotkeys: Vec::new(),
        aiming: gun::Aiming::default(),
        touch_used: false,
        arranging: false,
        drag: None,
        arrange_clicked: None,
        pick_file: platform.pick_file.map(Rc::from),
        pick_folder: platform.pick_folder.map(Rc::from),
        want_folder: None,
        save_picker: platform.pick_save_folder,
        awaiting_save_folder: None,
        export_core: Core::names()[0],
        transfer: None,
        transfer_result: None,
        window: platform.window,
        window_applied: false,
        menu_window_size: (0, 0),
        settings_page: 0,
        settings_sub: Vec::new(),
        settings_section_clicked: None,
        settings_other_clicked: None,
        game: None,
        link: link::Link::default(),
        pads: Vec::new(),
        last_pad: None,
        game_title: String::new(),
        game_system: String::new(),
        compact: false,
        keyboard_last: true,
        touch_last: false,
        start_screen: None,
        settings_for_game: false,
        settings_item: 0,
        settings_from: Screen::Library,
        settings_events: Vec::new(),
        audio_devices: Vec::new(),
        capture: None,
        confirm_delete: false,
        controllers: Vec::new(),
        active_profile: None,
        hold_size_until: None,
        want_file: false,
        library_events: Vec::new(),
        held: HashSet::new(),
        paths: platform.paths,
        shared,
        players,
        player_item: 0,
        player_events: Vec::new(),
        editing: None,
        removing: None,
        playing_since: None,
        config,
        config_ok,
        config_saved,
        session: None,
        audio,
        audio_fill: audio::FillMonitor::new(),
        screen: Screen::Library,
        selected: 0,
        system_item: 0,
        maker: 0,
        system_count: 0,
        maker_count: 0,
        system_opened: None,
        maker_clicked: None,
        all_games_clicked: false,
        tv_clicked: None,
        tv_tab_clicked: None,
        nav_row: ROW_CONTENT,
        nav_icon: 0,
        search_scope_clicked: false,
        search_key: 0,
        search_result: None,
        search_key_clicked: None,
        search_from: Screen::Systems,
        places: false,
        place_clicked: None,
        options_asked: None,
        options: None,
        options_clicked: None,
        home_row: 0,
        home_item: 0,
        search_filter: None,
        came_from: CameFrom::Screen(Screen::TvHome),
        settings_direct: false,
        keys_used: false,
        menu_more: false,
        typing: None,
        tv_item: 0,
        tv_count: 0,
        menu,
        menu_item: 0,
        slot_action: None,
        slot_item: 0,
        slot_clicked: None,
        slot_mode_clicked: None,
        copying: None,
        copy_clicked: None,
        back_clicked: false,
        input,
        nav: NavInput::new(),
        hold_until_release: false,
        clicked: None,
        menu_clicked: None,
        pad: InputState::default(),
        clock: FrameClock::new(platform.vsync),
        crt: false,
        toasts: Vec::new(),
        starting: None,
        toasts_added: false,
        skin_modified: skin::modified(&skin_source),
        skin: skin_source,
        skin_checked: Instant::now(),
        skin_wanted: None,
        system_icons: None,
        skin_needs_picture: false,
        skin_names: skins.iter().map(|(n, _)| n.clone()).collect(),
        shader_names,
        shader_params: RefCell::default(),
        shader_given: None,
        shader_values: Vec::new(),
        shader_checked: Instant::now(),
        shader_catalog: shader_get::Catalog::load(),
        shader_downloads: shader_get::Downloads::default(),
        shader_folder: String::new(),
        skins,
    }));
    if at == At::Missing {
        log::warn!("saves: the folder with the games can't be used");
        toast_for(&mut state.borrow_mut(), MISSING_SAVES.into(), Duration::from_secs(10));
    }
    if brought > 0 {
        toast_for(&mut state.borrow_mut(), folder_back(brought), Duration::from_secs(10));
    }
    for p in skin_problems {
        toast_for(&mut state.borrow_mut(), p, Duration::from_secs(10));
    }
    {
        let mut st = state.borrow_mut();
        // Silent until a game plays.
        st.audio.pause();
        st.places = places::on(&ui);
        keep_picked(&mut st);
        let _ = by_system::sort(&mut st);
        select_last_played(&mut st, &ui);
        players::show_players(&st, &ui);
        // Home is the systems, on the system played last, once it's known
        // who's playing. A hands-off test run (autostart) picks its game from
        // the library instead.
        if st.autostart.is_none() {
            let size = ui.window().size().to_logical(ui.window().scale_factor());
            st.compact = small_four_three((size.width, size.height));
            let alone = st.open_at_start.is_none() && st.bench.is_none();
            if first {
                save_config(&mut st);
            }
            if alone && st.config.general.setup_pending {
                setup::open(&mut st, &ui, false);
            } else if alone {
                go_home(&mut st, &ui);
            } else {
                show_tv_home_screen(&mut st, &ui);
            }
            skin::set(&ui, "screen", Value::Number(st.screen as i32 as f64));
        }
    }

    // The skin can change while the app runs: the input tick and the
    // rendering hook reach the one in use through `current`.
    let current = Rc::new(RefCell::new(ui.clone_strong()));
    wire(&state, &ui);
    hook_rendering(&state, &current)?;
    let input_timer = slint::Timer::default();
    {
        let st = state.clone();
        let current = current.clone();
        input_timer.start(slint::TimerMode::Repeated, INPUT_INTERVAL, move || {
            let ui = current.borrow().clone_strong();
            {
                let from = Instant::now();
                input_tick(&mut st.borrow_mut(), &ui);
                if let Some(b) = st.borrow_mut().bench.as_mut() {
                    b.input_tick(from.elapsed());
                }
                let wanted = st.borrow_mut().skin_wanted.take();
                if let Some(source) = wanted {
                    change_skin(&st, &current, source);
                    return;
                }
                // The open dialog runs its own event loop, and Slint may
                // draw meanwhile, which needs the state: ask with it free.
                let pick = {
                    let mut s = st.borrow_mut();
                    s.pick_file
                        .clone()
                        .filter(|_| std::mem::take(&mut s.want_file))
                };
                if let Some(path) = pick.and_then(|pick| pick()) {
                    open_file(&mut st.borrow_mut(), &ui, &path);
                }
                // A file Tessera was opened with starts on the first tick.
                let opened = st.borrow_mut().open_at_start.take();
                if let Some(path) = opened {
                    open_file(&mut st.borrow_mut(), &ui, &path);
                }
                let folder = {
                    let mut s = st.borrow_mut();
                    let pick = s.pick_folder.clone();
                    s.want_folder.take().zip(pick)
                };
                if let Some((what, pick)) = folder
                    && let Some(path) = pick(what.title())
                {
                    folder_picked(&mut st.borrow_mut(), &ui, what, path);
                }
            }
        });
    }

    CLOSE.set(Some(Box::new(move || {
        let Ok(mut st) = state.try_borrow_mut() else {
            log::error!("quit in the middle of something: the game isn't saved");
            return;
        };
        st.clock.stop();
        st.input.set_rumble(0.0);
        players::count_time(&mut st, false);
        if let Some(mut s) = st.session.take() {
            s.shutdown();
        }
        // Close the sound stream now. The skin's callbacks and rendering
        // notifier hold this state and can outlive the run: on an Android
        // activity restart, the next run starts in the same process.
        st.audio = audio::Metered::new(Box::new(NullAudio));
        log::info!("app closed");
    })));

    ui.show()?;
    drop(ui);
    slint::run_event_loop()?;
    let _ = current.borrow().hide();
    input_timer.stop();
    exiting();
    Ok(())
}

/// Put the library on the game played last (A carries on with it), and the
/// systems on its system.
fn select_last_played(st: &mut State, ui: &ComponentInstance) {
    let last = st
        .played
        .most_recent()
        .and_then(|key| st.entries.iter().find(|e| e.files_key() == key))
        .map(|e| (e.location.clone(), e.system));
    let (keep, system) = last.unzip();
    refresh_library(st, ui, keep);
    st.system_item = system
        .and_then(|system| system_cards(st).iter().position(|c| Some(c.system) == system))
        .unwrap_or(0);
}

/// Connect a skin's callbacks to the state. Optional in the skin contract
/// (touch and mouse); the load check has already reported a skin without
/// them.
fn wire(state: &Rc<RefCell<State>>, ui: &ComponentInstance) {
    icons::wire(ui);
    let st = state.clone();
    let _ = ui.set_callback("tile-clicked", move |args| {
        if let Some(Value::Number(i)) = args.first() {
            st.borrow_mut().clicked = Some(*i as usize);
        }
        Value::Void
    });
    let st = state.clone();
    let _ = ui.set_callback("place-clicked", move |args| {
        if let Some(Value::Number(i)) = args.first() {
            st.borrow_mut().place_clicked = Some(*i as u8);
        }
        Value::Void
    });
    let st = state.clone();
    let _ = ui.set_callback("options-clicked", move |args| {
        if let Some(Value::Number(i)) = args.first() {
            st.borrow_mut().options_clicked = Some(*i as i32);
        }
        Value::Void
    });
    let st = state.clone();
    let _ = ui.set_callback("game-options-clicked", move |args| {
        if let Some(Value::Number(i)) = args.first() {
            st.borrow_mut().options_asked = Some(*i as usize);
        }
        Value::Void
    });
    let st = state.clone();
    let _ = ui.set_callback("menu-clicked", move |args| {
        if let Some(Value::Number(i)) = args.first() {
            st.borrow_mut().menu_clicked = Some(*i as usize);
        }
        Value::Void
    });
    for (name, to_event) in [
        (
            "settings-clicked",
            (|_| Some(SettingsEvent::Open)) as fn(&[Value]) -> Option<SettingsEvent>,
        ),
        ("settings-back-clicked", |_| Some(SettingsEvent::Back)),
        ("settings-page-clicked", |args| match args.first() {
            Some(Value::Number(i)) => Some(SettingsEvent::Page(*i as usize)),
            _ => None,
        }),
        ("settings-row-clicked", |args| match args.first() {
            Some(Value::Number(i)) => Some(SettingsEvent::Select(*i as usize)),
            _ => None,
        }),
        ("settings-step", |args| match (args.first(), args.get(1)) {
            (Some(Value::Number(i)), Some(Value::Bool(forward))) => {
                Some(SettingsEvent::Step(*i as usize, *forward))
            }
            _ => None,
        }),
        ("settings-choice", |args| {
            match (args.first(), args.get(1)) {
                (Some(Value::Number(i)), Some(Value::Number(c))) => {
                    Some(SettingsEvent::Choose(*i as usize, *c as usize))
                }
                _ => None,
            }
        }),
        ("settings-set", |args| match (args.first(), args.get(1)) {
            (Some(Value::Number(i)), Some(Value::Number(v))) => {
                Some(SettingsEvent::Set(*i as usize, *v))
            }
            _ => None,
        }),
    ] {
        let st = state.clone();
        let _ = ui.set_callback(name, move |args| {
            if let Some(e) = to_event(args) {
                st.borrow_mut().settings_events.push(e);
            }
            Value::Void
        });
    }
    let st = state.clone();
    let _ = ui.set_callback("touch-arrange", move |args| {
        if let Some(Value::String(what)) = args.first() {
            st.borrow_mut().arrange_clicked = Some(what.to_string());
        }
        Value::Void
    });
    let st = state.clone();
    let _ = ui.set_callback("slot-mode-clicked", move |args| {
        if let Some(Value::String(mode)) = args.first() {
            st.borrow_mut().slot_mode_clicked = Some(mode.to_string());
        }
        Value::Void
    });
    let st = state.clone();
    let _ = ui.set_callback("settings-section-clicked", move |args| {
        if let Some(Value::Number(i)) = args.first() {
            st.borrow_mut().settings_section_clicked = Some(*i > 0.5);
        }
        Value::Void
    });
    let st = state.clone();
    let _ = ui.set_callback("settings-other-row-clicked", move |args| {
        if let Some(Value::Number(i)) = args.first() {
            st.borrow_mut().settings_other_clicked = Some(*i as usize);
        }
        Value::Void
    });
    let st = state.clone();
    let _ = ui.set_callback("system-opened", move |args| {
        if let Some(Value::Number(i)) = args.first() {
            st.borrow_mut().system_opened = Some(*i as usize);
        }
        Value::Void
    });
    let st = state.clone();
    let _ = ui.set_callback("maker-clicked", move |args| {
        if let Some(Value::Number(i)) = args.first() {
            st.borrow_mut().maker_clicked = Some(*i as usize);
        }
        Value::Void
    });
    let st = state.clone();
    let _ = ui.set_callback("search-key-clicked", move |args| {
        if let Some(Value::Number(i)) = args.first() {
            st.borrow_mut().search_key_clicked = Some(*i as usize);
        }
        Value::Void
    });
    let st = state.clone();
    let _ = ui.set_callback("all-games-clicked", move |_| {
        st.borrow_mut().all_games_clicked = true;
        Value::Void
    });
    let st = state.clone();
    let _ = ui.set_callback("search-scope-clicked", move |_| {
        st.borrow_mut().search_scope_clicked = true;
        Value::Void
    });
    let st = state.clone();
    let _ = ui.set_callback("tv-clicked", move |args| {
        if let Some(Value::Number(i)) = args.first() {
            st.borrow_mut().tv_clicked = Some(*i as i32);
        }
        Value::Void
    });
    let st = state.clone();
    let _ = ui.set_callback("tv-tab-clicked", move |args| {
        if let Some(Value::Number(i)) = args.first() {
            st.borrow_mut().tv_tab_clicked = Some(*i as usize);
        }
        Value::Void
    });
    let st = state.clone();
    let _ = ui.set_callback("back-clicked", move |_| {
        st.borrow_mut().back_clicked = true;
        Value::Void
    });
    let st = state.clone();
    let _ = ui.set_callback("copy-clicked", move |args| {
        if let Some(Value::Number(i)) = args.first() {
            st.borrow_mut().copy_clicked = Some(*i as usize);
        }
        Value::Void
    });
    let st = state.clone();
    let _ = ui.set_callback("setup-clicked", move |args| {
        if let Some(Value::Number(i)) = args.first() {
            st.borrow_mut().setup_clicked = Some(*i as usize);
        }
        Value::Void
    });
    let st = state.clone();
    let _ = ui.set_callback("slot-clicked", move |args| {
        if let Some(Value::Number(i)) = args.first() {
            st.borrow_mut().slot_clicked = Some(*i as usize);
        }
        Value::Void
    });
    type ToPlayerEvent = fn(&[Value]) -> Option<players::PlayerEvent>;
    let player: [(&str, ToPlayerEvent); 6] = [
        ("player-clicked", |a| index(a).map(players::PlayerEvent::Pick)),
        ("switch-player-clicked", |_| Some(players::PlayerEvent::Switch)),
        ("edit-clicked", |a| index(a).map(players::PlayerEvent::Control)),
        ("edit-done-clicked", |_| Some(players::PlayerEvent::Done)),
        ("edit-remove-clicked", |_| Some(players::PlayerEvent::Remove)),
        ("remove-answered", |a| match a.first() {
            Some(Value::Bool(yes)) => Some(players::PlayerEvent::Answer(*yes)),
            _ => None,
        }),
    ];
    for (name, to_event) in player {
        let st = state.clone();
        let _ = ui.set_callback(name, move |args| {
            if let Some(e) = to_event(args) {
                st.borrow_mut().player_events.push(e);
            }
            Value::Void
        });
    }
    type ToEvent = fn(&[Value]) -> Option<LibraryEvent>;
    fn index(args: &[Value]) -> Option<usize> {
        match args.first() {
            Some(Value::Number(i)) if *i >= 0.0 => Some(*i as usize),
            _ => None,
        }
    }
    let library: [(&str, ToEvent); 8] = [
        ("kind-clicked", |_| Some(LibraryEvent::Kind)),
        ("add-folder-clicked", |_| Some(LibraryEvent::AddFolder)),
        ("open-file-clicked", |_| Some(LibraryEvent::OpenFile)),
        ("system-clicked", |a| index(a).map(LibraryEvent::System)),
        ("view-clicked", |a| {
            index(a).map(|i| {
                LibraryEvent::View(if i == 1 {
                    LibraryView::List
                } else {
                    LibraryView::Grid
                })
            })
        }),
        ("search-clicked", |_| Some(LibraryEvent::Search)),
        ("search-edited", |a| match a.first() {
            Some(Value::String(s)) => Some(LibraryEvent::SearchEdited(s.to_string())),
            _ => None,
        }),
        ("search-done", |_| Some(LibraryEvent::SearchDone)),
    ];
    for (name, to_event) in library {
        let st = state.clone();
        let _ = ui.set_callback(name, move |args| {
            if let (Some(ev), Ok(mut st)) = (to_event(args), st.try_borrow_mut()) {
                st.library_events.push(ev);
            }
            Value::Void
        });
    }
}

/// Emulation and the game pass run in Slint's per-frame rendering hook, on
/// the device Slint renders with, for the skin in `current`. Every skin is
/// made in the same window, so the hook stays as the skins change.
fn hook_rendering(
    state: &Rc<RefCell<State>>,
    current: &Rc<RefCell<ComponentInstance>>,
) -> Result<()> {
    let st = state.clone();
    let ui = current.borrow().clone_strong();
    let current = current.clone();
    let mut pass: Option<GamePass> = None;
    ui.window()
        .set_rendering_notifier(move |rs, api| match (rs, api) {
            (
                slint::RenderingState::RenderingSetup,
                slint::GraphicsAPI::WGPU30 { device, queue, .. },
            ) => {
                pass = Some(GamePass::new(device.clone(), queue.clone()));
                // A new pass has no shader yet.
                if let Ok(mut st) = st.try_borrow_mut() {
                    st.shader_given = None;
                }
            }
            (slint::RenderingState::RenderingSetup, other) => {
                log::error!("Slint is not rendering with wgpu: {other:?}");
            }
            (slint::RenderingState::BeforeRendering, _) => {
                let ui = current.try_borrow().ok().map(|c| c.clone_strong());
                // macOS can draw synchronously while the state is in use (a
                // window resize inside the input tick): skip this frame's
                // hook then rather than panic; the next frame runs it.
                if let (Some(pass), Some(ui)) = (pass.as_mut(), ui)
                    && let Ok(mut st) = st.try_borrow_mut()
                {
                    let from = Instant::now();
                    if let Some(b) = st.bench.as_mut() {
                        b.before_draw(from);
                    }
                    frame_hook(&mut st, &ui, pass);
                    let took = from.elapsed();
                    let gap = st.frame_gap.take();
                    if st.screen == Screen::Playing {
                        if let Some(b) = st.bench.as_mut() {
                            b.game_frame(took);
                        }
                        if let Some((gap, hz)) = gap {
                            st.stats.frame(took, gap, hz);
                        }
                    }
                }
            }
            (slint::RenderingState::AfterRendering, _) => {
                if let Ok(mut st) = st.try_borrow_mut()
                    && let Some(b) = st.bench.as_mut()
                {
                    b.after_draw(Instant::now());
                }
            }
            (slint::RenderingState::RenderingTeardown, _) => {
                pass = None;
                // On Android the window goes when the app leaves the
                // screen, and the process may be killed after.
                if let Ok(mut st) = st.try_borrow_mut() {
                    suspend(&mut st);
                }
            }
            _ => {}
        })
        .map_err(|e| anyhow!("rendering notifier: {e:?}"))?;
    Ok(())
}

/// The skin with this name in the skins folder; None is the built-in one.
fn skin_named(skins: &[(String, PathBuf)], name: Option<&str>) -> Option<SkinSource> {
    match name {
        None => Some(SkinSource::BuiltIn),
        Some(name) => skins
            .iter()
            .find(|(n, _)| n == name)
            .map(|(_, path)| SkinSource::File(path.clone())),
    }
}

/// Once a second, reload the skin if its file changed (someone is editing
/// it).
fn check_skin_file(st: &mut State, now: Instant) {
    if now.duration_since(st.skin_checked) < FOLDER_CHECK_INTERVAL {
        return;
    }
    st.skin_checked = now;
    let modified = skin::modified(&st.skin);
    if modified.is_some() && modified != st.skin_modified {
        st.skin_modified = modified;
        st.skin_wanted = Some(st.skin.clone());
    }
}

/// Load a skin and put it in place of the one in use, carrying on where
/// the app was: same screen, game and selection, window the same size. If
/// it doesn't load, the one in use stays.
fn change_skin(
    state: &Rc<RefCell<State>>,
    current: &Rc<RefCell<ComponentInstance>>,
    source: SkinSource,
) {
    let reload = state.borrow().skin == source;
    let didnt = |e: anyhow::Error| {
        log::error!("{e:#}");
        let what = if reload {
            "The skin didn't reload"
        } else {
            "That skin didn't load"
        };
        toast_for(
            &mut state.borrow_mut(),
            format!("{what} (see the log): keeping the one in use"),
            Duration::from_secs(10),
        );
    };
    let (def, problems) = match skin::compile(&source) {
        Ok(compiled) => compiled,
        Err(e) => return didnt(e),
    };
    let old = current.borrow().clone_strong();
    // The new skin is made in the window the old one is in, which keeps its
    // place, size and rendering hook: no new window to flash up. (Android
    // has the one window anyway.)
    let size = old.window().size();
    let (ui, problems, source) = match skin::create(&def, problems, Some(old.window())) {
        Ok((ui, problems)) => (ui, problems, source),
        Err(e) => {
            didnt(e);
            // The skin turned down is in the window now: put a new copy of
            // the one in use in its place. It loaded before, so it loads.
            let in_use = state.borrow().skin.clone();
            match skin::compile(&in_use)
                .and_then(|(def, _)| skin::create(&def, Vec::new(), Some(old.window())))
            {
                Ok((ui, _)) => (ui, Vec::new(), in_use),
                Err(e) => {
                    log::error!("the skin in use didn't load again: {e:#}");
                    return;
                }
            }
        }
    };
    wire(state, &ui);
    {
        let mut st = state.borrow_mut();
        st.input.attach(ui.window());
        if st.window.is_some() {
            // The new skin's own preferred size mustn't resize the window.
            ui.window().set_size(size);
            skin::set(&ui, "borderless", Value::Bool(st.config.window.borderless));
        }
        skin::set(&ui, "app-version", Value::String(app_version().into()));
        let notice = st.update.as_ref().map(update_shown).unwrap_or_default();
        skin::set(&ui, "update-notice", Value::String(notice.into()));
        show_state(&mut st, &ui);
        st.skin_modified = skin::modified(&source);
        st.skin = source;
        for p in problems {
            toast_for(&mut st, p, Duration::from_secs(10));
        }
        if reload {
            toast(&mut st, "Skin reloaded".into());
        }
    }
    *current.borrow_mut() = ui.clone_strong();
    if let Err(e) = ui.show() {
        log::error!("showing the skin: {e}");
    }
    ui.window().request_redraw();
}

/// Put everything the app shows into a skin that has just been made.
fn show_state(st: &mut State, ui: &ComponentInstance) {
    // The save slots close: the pause menu shows again.
    st.slot_action = None;
    st.places = places::on(ui);
    st.menu_more = false;
    if st.places {
        // It has no page for one system, nor one of them all.
        if let Some(system) = st.browse.system.take() {
            st.browse.pick(Filter::System(system));
        }
        if st.screen == Screen::Systems {
            st.screen = Screen::TvHome;
        }
        for from in [&mut st.settings_from, &mut st.search_from] {
            if *from == Screen::Systems {
                *from = Screen::TvHome;
            }
        }
    } else {
        st.browse.kind = None;
    }
    skin::set(ui, "slot-action", Value::String("".into()));
    let view = st.config.general.library_view as i32;
    skin::set(ui, "library-view", Value::Number(view as f64));
    set_menu(st, ui);
    let keep = selected_location(st);
    // A skin whose home is the library has no one-system page: leave one
    // the last skin had open (its filter choices would be that page's tabs,
    // and the sidebar would show no systems), wherever the player is now.
    if st.browse.system.is_some() && library_home(ui) {
        st.browse.system = None;
        st.browse.filter = 0;
    }
    refresh_library(st, ui, keep);
    if st.session.is_some() {
        skin::set(
            ui,
            "game-title",
            Value::String(st.game_title.as_str().into()),
        );
        skin::set(
            ui,
            "game-system",
            Value::String(st.game_system.as_str().into()),
        );
    }
    // The skin's own state starts again: send it all.
    st.skin_needs_picture = true;
    st.toasts_added = true;
    st.touch_looks.clear();
    st.touch_laid_out_for = None;
    st.fps_since = None;
    set_nav_row(st, ui, ROW_CONTENT);
    // A skin whose home is the library never shows the systems.
    if st.screen == Screen::Systems && library_home(ui) {
        open_all_games(st, ui);
    }
    // Nor goes back to them: a skin picked in the settings opened from the
    // systems would otherwise come back to the last skin's systems screen.
    if library_home(ui) {
        for from in [&mut st.settings_from, &mut st.search_from] {
            if *from == Screen::Systems {
                *from = Screen::Library;
            }
        }
    }
    if st.screen == Screen::Systems {
        show_systems(st, ui);
    }
    if st.screen == Screen::TvHome {
        show_tv_home(st, ui);
    }
    players::show_players(st, ui);
    let system = st.browse.system;
    let detail = system.map_or(String::new(), |s| {
        let n = st.entries.iter().filter(|e| e.system == system).count();
        format!("{} · {}", s.maker, games_text(n))
    });
    skin::set(ui, "library-system", Value::String(system.map_or("", |s| s.shown_name()).into()));
    skin::set(ui, "library-system-detail", Value::String(detail.into()));
    match st.screen {
        Screen::Settings if has_settings(ui) => {
            let pages: Vec<String> = settings_pages().into_iter().map(page_title).collect();
            skin::set(ui, "settings-pages", skin::strings(&pages));
            show_settings(st, ui);
        }
        Screen::Settings => st.screen = st.settings_from,
        Screen::Typing => show_typing(st, ui),
        Screen::EditPlayer => players::show_editor(st, ui),
        Screen::Setup => setup::show(st, ui),
        _ => {}
    }
    skin::set(ui, "screen", Value::Number(shown_screen(st, ui) as i32 as f64));
    skin::set(ui, "selected", Value::Number(st.selected as f64));
    skin::set(ui, "menu-item", Value::Number(st.menu_item as f64));
}

/// The Button names page's cards, in order: the choice, the names it
/// draws (`Theme.glyphs`), its title and what tells its controller apart.
const BUTTON_NAMES: [(ButtonNames, &str, &str, &str); 4] = [
    (ButtonNames::Auto, "", "Automatic", ""),
    (ButtonNames::Xbox, "xbox", "Xbox", "A at the bottom"),
    (
        ButtonNames::PlayStation,
        "playstation",
        "PlayStation",
        "Cross at the bottom",
    ),
    (
        ButtonNames::Nintendo,
        "nintendo",
        "Nintendo",
        "A on the right, B at the bottom",
    ),
];

/// The release channel this build is for: `"stable"` or `"beta"` for a
/// release, `"dev"` for every other build (`TESSERA_CHANNEL` when it was
/// built; see docs/development/releases.md).
pub const CHANNEL: &str = env!("TESSERA_CHANNEL");

/// The app id of this build's channel: what Linux desktops match windows,
/// menu entries and icons by, and macOS's bundle id. Channels have their
/// own, so they install side by side.
pub fn app_id() -> &'static str {
    match CHANNEL {
        "stable" => "io.github.tessera_emu.Tessera",
        "beta" => "io.github.tessera_emu.Tessera.Beta",
        _ => "io.github.tessera_emu.Tessera.Dev",
    }
}

/// The version, the commit it's built from when known, and the channel
/// unless it's Stable: "0.1.0 (60ecf15) · Dev", with "+" after the hash
/// for uncommitted changes.
fn app_version() -> String {
    let version = env!("CARGO_PKG_VERSION");
    let mut shown = match env!("TESSERA_COMMIT") {
        "" => version.to_string(),
        commit => format!("{version} ({commit})"),
    };
    match CHANNEL {
        "beta" => shown.push_str(" · Beta"),
        "dev" => shown.push_str(" · Dev"),
        _ => {}
    }
    shown
}

/// The About page's rows: label, value and help.
const ABOUT: [(&str, &str); 5] = [
    (
        "Version",
        "The version of Tessera and the commit it was built from. Beta and Dev \
         builds say so; Dev is any build that isn't a release.",
    ),
    ("Built", "When that commit was made."),
    (
        "License",
        "Tessera is free software: you can share and change it under the GNU \
         General Public License, version 3 or any later version.",
    ),
    ("Source code", "Where Tessera's code, issues and releases are."),
    (
        "Fonts",
        "Chakra Petch, Inter and Space Grotesk, under the SIL Open Font License.",
    ),
];

fn about_rows(st: &State) -> (Vec<Value>, String) {
    let value = |label: &str| match label {
        "Version" => app_version(),
        "Built" => match env!("TESSERA_COMMIT_DATE") {
            "" => "Unknown".into(),
            date => date.into(),
        },
        "License" => "GPL-3.0 or later".into(),
        "Source code" => env!("CARGO_PKG_REPOSITORY")
            .trim_start_matches("https://")
            .into(),
        _ => "Chakra Petch, Inter, Space Grotesk".into(),
    };
    let mut rows: Vec<Value> = ABOUT
        .iter()
        .map(|&(label, _)| skin::setting_row(label, &value(label), false))
        .collect();
    let mut help = ABOUT
        .get(st.settings_item)
        .map_or(String::new(), |&(_, help)| help.to_string());
    if let Some(update) = &st.update {
        rows.push(skin::setting_row("Update", &update_shown(update), false));
        if st.settings_item == ABOUT.len() {
            help = format!(
                "Tessera {} is out. Get it where you got this one: an app store, or \
                 the releases on {}. Nothing is downloaded for you.",
                update.version,
                env!("CARGO_PKG_REPOSITORY").trim_start_matches("https://"),
            );
        }
    }
    if let Some(status) = st.app_menu {
        let (value, _, row_help) = app_menu_shown(status);
        rows.push(skin::setting_row("App menu", value, false));
        if st.settings_item == app_menu_row(st) {
            help = row_help.to_string();
        }
    }
    (rows, help)
}

/// "0.2.0 is out": the Update row's value and Home's notice.
fn update_shown(update: &update_check::Update) -> String {
    format!("{} is out", update.version)
}

/// About's rows: its facts, then Update when a newer release is out, then
/// App menu when running from an AppImage.
fn about_len(st: &State) -> usize {
    app_menu_row(st) + usize::from(st.app_menu.is_some())
}

/// Where About's App menu row is (or would be).
fn app_menu_row(st: &State) -> usize {
    ABOUT.len() + usize::from(st.update.is_some())
}

/// The update check's answer, when it comes: note it for Home and About.
fn update_check_finished(st: &mut State, ui: &ComponentInstance) {
    let Some(found) = st.update_check.finished() else {
        return;
    };
    st.update = found;
    let notice = st.update.as_ref().map(update_shown).unwrap_or_default();
    skin::set(ui, "update-notice", Value::String(notice.into()));
    if st.screen == Screen::Settings && current_page(st) == SettingsPage::About {
        show_settings(st, ui);
    }
}

/// The App menu row: its value, what A does, and its help.
fn app_menu_shown(status: app_menu::Status) -> (&'static str, &'static str, &'static str) {
    match status {
        app_menu::Status::Absent => (
            "Not added",
            "Add",
            "Put Tessera in your desktop's app menu, with its icon, starting this \
             AppImage. Choose it again to take it out.",
        ),
        app_menu::Status::Added => (
            "Added",
            "Remove",
            "Tessera is in your desktop's app menu, starting this AppImage. Choose \
             it to take it out.",
        ),
        app_menu::Status::Elsewhere => (
            "Starts another copy",
            "Use this one",
            "The app menu's Tessera starts another copy of the AppImage, one that's \
             still there (an older version, say). Choose it to start this one \
             instead.",
        ),
    }
}

/// What A does on the About page's current row: "" when nothing.
fn about_action(st: &State) -> &'static str {
    match st.app_menu {
        Some(status)
            if current_page(st) == SettingsPage::About && st.settings_item == app_menu_row(st) =>
        {
            app_menu_shown(status).1
        }
        _ => "",
    }
}

/// A on About's App menu row: add the entry, point it here, or take it out.
fn toggle_app_menu(st: &mut State) {
    match app_menu::toggle(app_id()) {
        Ok(status) => {
            st.app_menu = Some(status);
            toast(
                st,
                match status {
                    app_menu::Status::Absent => "Taken out of the app menu",
                    _ => "Added to the app menu",
                }
                .into(),
            );
        }
        Err(e) => {
            log::warn!("app menu: {e}");
            toast(st, format!("Couldn't change the app menu: {e}"));
        }
    }
}

/// The Button names page: a card for each choice, of the "pad" kind, its
/// `choices` the names it draws and "on" for the one chosen. Automatic
/// draws, and says, what the controller in use gets.
fn button_names_rows(st: &State) -> (Vec<Value>, String) {
    let detected = st.controllers.last().map_or("xbox", |n| glyphs_for(n));
    let rows = BUTTON_NAMES
        .iter()
        .map(|&(choice, glyphs, title, caption)| {
            let (glyphs, caption) = if choice == ButtonNames::Auto {
                let maker = BUTTON_NAMES
                    .iter()
                    .find(|b| b.1 == detected)
                    .map_or("Xbox", |b| b.2);
                let from = match st.controllers.last() {
                    Some(name) => format!("{maker} now · {name}"),
                    None => format!("No controller: {maker}"),
                };
                (detected, from)
            } else {
                (glyphs, caption.to_string())
            };
            let on = if st.config.general.button_names == choice {
                "on"
            } else {
                ""
            };
            skin::with_kind(
                skin::setting_row(title, &caption, false),
                "pad",
                &[glyphs.to_string(), on.to_string()],
                Vec::new(),
            )
        })
        .collect();
    let help = "What the hints call your controller's buttons. Automatic goes by the \
                controller's name; pick another if your buttons are labeled differently.";
    (rows, help.to_string())
}

/// The names the hints give the controller's buttons: as chosen in Settings ›
/// Button names, or by the controller's name.
fn pad_glyphs(st: &State) -> &'static str {
    match st.config.general.button_names {
        ButtonNames::Auto => st.controllers.last().map_or("xbox", |n| glyphs_for(n)),
        ButtonNames::Xbox => "xbox",
        ButtonNames::PlayStation => "playstation",
        ButtonNames::Nintendo => "nintendo",
    }
}

/// Whose button names a controller has, by its name (SDL's or Android's):
/// `"playstation"`, `"nintendo"`, or `"xbox"` for the rest, which mostly
/// follow the Xbox layout.
fn glyphs_for(name: &str) -> &'static str {
    let n = name.to_lowercase();
    let any = |words: &[&str]| words.iter().any(|w| n.contains(w));
    if any(&[
        "playstation",
        "dualshock",
        "dualsense",
        "ps3",
        "ps4",
        "ps5",
        "sony",
    ]) || n == "wireless controller"
    {
        "playstation"
    } else if any(&["nintendo", "switch", "joy-con", "joycon", "pro controller"]) {
        "nintendo"
    } else {
        "xbox"
    }
}

/// Input, menus and screen changes. Runs every few milliseconds.
fn input_tick(st: &mut State, ui: &ComponentInstance) {
    apply_window_settings(st, ui);
    fit_window_scale(st, ui);
    let size = ui.window().size().to_logical(ui.window().scale_factor());
    skin::set_global_if_changed(ui, "Theme", "form-factor", Value::Number(TV as f64));
    // The 4:3 sizes, on a small 4:3 screen.
    let compact = small_four_three((size.width, size.height));
    skin::set_global_if_changed(ui, "Theme", "compact", Value::Bool(compact));
    // General > Theme; the skin works out "system" from the OS.
    let theme = match st.config.general.theme {
        tessera_session::ThemeChoice::Dark => "dark",
        tessera_session::ThemeChoice::Light => "light",
        tessera_session::ThemeChoice::System => "system",
    };
    skin::set_if_changed(ui, "theme", Value::String(theme.into()));
    st.compact = compact;
    hold_window_size(st, ui);
    let was = st.screen;
    let now = Instant::now();
    check_skin_file(st, now);
    shader_downloads_finished(st, ui);
    update_check_finished(st, ui);
    let mut frame = st.input.poll();
    if let Some(b) = st.bench.as_mut() {
        let t = b.tick(now, st.screen as i32, st.scan.is_none());
        frame.codes.extend(t.codes);
        if t.redraw {
            ui.window().request_redraw();
        }
        if t.done {
            b.finish();
            st.bench = None;
            let _ = slint::quit_event_loop();
        }
    }
    for name in &frame.connected {
        toast(st, format!("{name} connected"));
    }
    for name in &frame.disconnected {
        toast(st, format!("{name} disconnected"));
    }
    // A controller with its own profile brings it in, or takes it out.
    if frame.controllers != st.controllers {
        st.controllers = frame.controllers.clone();
        rebuild_mapper(st);
    }
    if link::note_pads(st, &frame) && st.screen == Screen::Paused {
        // The menu says what the second player holds.
        set_menu(st, ui);
    }
    // The hints name the buttons of whatever was pressed last: a controller,
    // or on the desktop the keyboard.
    if frame.codes.iter().any(|c| c.starts_with("Pad:")) {
        st.keyboard_last = false;
    } else if frame.codes.iter().any(|c| c.starts_with("Key:")) {
        st.keyboard_last = true;
    }
    // Enter on Android's on-screen keyboard comes as a key, but it's a touch.
    let touch_enter = cfg!(target_os = "android")
        && st.touch_last
        && matches!(st.screen, Screen::Search | Screen::Typing)
        && frame.codes.iter().all(|c| c == "Key:Return");
    if !frame.codes.is_empty() && !touch_enter {
        st.touch_last = false;
        st.keys_used = true;
    } else if frame.touch_began && !matches!(st.screen, Screen::Search | Screen::Typing) {
        // Not while typing: the on-screen keys would go from under the finger.
        st.touch_last = true;
    }
    let glyphs = if st.window.is_some() && (st.keyboard_last || st.controllers.is_empty()) {
        "keyboard"
    } else {
        pad_glyphs(st)
    };
    skin::set_global_if_changed(ui, "Theme", "glyphs", Value::String(glyphs.into()));
    let set = (st.config.general.system_icons, st.config.general.pc_engine);
    if !matches!(&st.system_icons, Some((s, k, _)) if *s == set && *k == st.skin) {
        st.system_icons = Some((set, st.skin.clone(), system_icons(set, &st.skin)));
    }
    if let Some((_, _, icons)) = &st.system_icons {
        skin::set_global_if_changed(ui, "Theme", "system-icons", icons.clone());
    }
    let caret = !st.touch_last && (st.keys_used || !st.controllers.is_empty());
    skin::set_if_changed(ui, "caret", Value::Bool(caret));
    // A game file dropped on the window starts, in place of any running.
    if let Some(path) = frame.dropped.first() {
        open_file(st, ui, path);
        st.nav.swallow(frame.codes.iter().map(String::as_str), now);
    }
    let codes = || frame.codes.iter().map(String::as_str);
    // With two players, the second's buttons are their own.
    let (mut mine, their_menu) = link::split(st, &frame);
    // The system's own keyboard: the player's types on it.
    let rows = st.session.as_ref().filter(|_| st.screen == Screen::Playing).map_or(&[][..], |s| s.system().keyboard());
    let typed = keyboard::typed(rows, &mut mine.codes);

    // While the search field has the keyboard, keys type into it: only Enter
    // and Escape reach the menus. Controllers still move through the games.
    let typing = st.screen == Screen::Library && st.browse.searching;
    // In a linked game one's Start and the other's Select aren't the menu's
    // pair.
    let for_nav = if st.screen == Screen::Playing { &mine.codes } else { &frame.codes };
    let nav_codes: Vec<&str> = for_nav
        .iter()
        .map(String::as_str)
        .filter(|c| {
            !typing
                || !c.starts_with("Key:")
                || matches!(*c, "Key:Return" | "Key:Keypad Enter" | "Key:Escape")
        })
        .collect();
    let mut actions = st.nav.update(nav_codes, frame.left_stick, now);
    // Outside a game Start alone opens Settings, as Guide does (and closes
    // them, and the pause menu): many pads have no Guide the app can see.
    // A keyboard's S opens them from the home screens.
    let menus = matches!(
        st.screen,
        Screen::Library | Screen::Systems | Screen::TvHome | Screen::Players | Screen::Settings | Screen::Paused
    );
    let home = matches!(st.screen, Screen::Library | Screen::Systems | Screen::TvHome | Screen::Players);
    if frame.codes.iter().any(|c| c == "Pad:Start") && !st.held.contains("Pad:Start") {
        st.start_screen = Some(st.screen);
    }
    let start_tap = st.nav.start_tapped() && st.start_screen == Some(st.screen);
    let key_s = !typing && frame.codes.iter().any(|c| c == "Key:S") && !st.held.contains("Key:S");
    if st.capture.is_none()
        && ((menus && start_tap) || (home && key_s))
        && !actions.contains(&NavAction::Menu)
    {
        actions.push(NavAction::Menu);
    }
    let (mut pad, hotkeys) = st.mapper.update(mine.codes.iter().map(String::as_str));
    if st.window.is_some()
        && st.capture.is_none()
        && hotkeys
            .iter()
            .any(|e| e.action == Action::Fullscreen && e.pressed)
    {
        toggle_fullscreen(st, ui);
        if st.screen == Screen::Paused {
            set_menu(st, ui);
        }
    }
    let size = ui.window().size();
    if st.screen == Screen::Paused
        && st.window.is_some()
        && st.menu_window_size != (size.width, size.height)
    {
        st.menu_window_size = (size.width, size.height);
        set_menu(st, ui);
    }
    pad.left_stick = mine.left_stick;
    pad.right_stick = mine.right_stick;
    pad.triggers = mine.triggers;
    if st.hold_until_release {
        st.hold_until_release = !frame.codes.is_empty();
        pad = InputState::default();
        st.link.others.iter_mut().for_each(|o| o.input = InputState::default());
    }

    let mut open = st.clicked.take().filter(|_| st.options.is_none());
    if let Some(place) = st.place_clicked.take()
        && st.places
        && st.options.is_none()
        && st.removing.is_none()
        && matches!(st.screen, Screen::TvHome | Screen::Library | Screen::Search | Screen::Settings)
    {
        places::go(st, ui, place);
        actions.clear();
    }
    if let Some(i) = st.menu_clicked.take() {
        st.menu_item = i.min(st.menu.len() - 1);
        actions.push(NavAction::Accept);
    }

    if st.screen == Screen::Library && st.settings_events.contains(&SettingsEvent::Open) {
        open_settings(st, ui, Screen::Library);
    }
    if matches!(st.screen, Screen::Systems | Screen::TvHome)
        && st.settings_events.contains(&SettingsEvent::Open)
    {
        open_settings(st, ui, st.screen);
    }
    poll_save_transfer(st, ui);
    match st.screen {
        // Over the settings or the edit screen.
        _ if st.removing.is_some() => players::remove_input(st, ui, &actions),
        _ if st.options.is_some() => places::options_input(st, ui, &actions, &frame, now),
        Screen::TvHome if st.places => places::home_input(st, ui, &actions, &frame, now),
        Screen::Library => {
            if let Some(i) = library_input(st, ui, &actions, &frame, now) {
                open = Some(i);
            }
        }
        Screen::Systems => systems_input(st, ui, &actions, &frame, now),
        Screen::Search => search_input(st, ui, &actions, &frame),
        Screen::Typing => typing_input(st, ui, &actions, &frame, now),
        Screen::TvHome => tv_home_input(st, ui, &actions, &frame, now),
        Screen::Players => players::picker_input(st, ui, &actions, &frame, now),
        Screen::EditPlayer => players::editor_input(st, ui, &actions, &frame),
        Screen::Setup => setup::input(st, ui, &actions, &frame, now),
        Screen::Playing => {
            let mut open_menu = actions.contains(&NavAction::Menu) || their_menu;
            let mut show_fps = false;
            if let Some(s) = st.session.as_mut() {
                for ev in hotkeys {
                    match ev.action {
                        Action::Quit => open_menu |= ev.pressed,
                        Action::ShowFps => show_fps |= ev.pressed,
                        _ => {
                            s.hotkey(ev.action, ev.pressed);
                        }
                    }
                }
            }
            if show_fps {
                let next = st.config.general.fps_counter.next();
                st.config.general.fps_counter = next;
                save_config(st);
                toast(
                    st,
                    format!(
                        "FPS counter: {}",
                        match next {
                            FpsCounter::Off => "off",
                            FpsCounter::Simple => "simple",
                            FpsCounter::Advanced => "advanced",
                        }
                    ),
                );
            }
            if open_menu {
                pause(st, ui, now, &frame);
            }
        }
        Screen::Paused => paused_input(st, ui, &mut actions, &frame),
        Screen::Settings => {
            // A folder the platform's picker added shows at once, and so
            // does the firmware found in it.
            if on_folder_page(st) {
                poll_library(st, ui, now);
            }
            settings_input(st, ui, &actions, &frame, now)
        }
    }

    // A result picked on the search screen, which it comes back to; without
    // places, the results in the library, then the game.
    if st.places
        && st.screen == Screen::Search
        && let Some(i) = open.take()
    {
        st.search_result = Some(i);
        open_game(st, ui, i);
        st.nav.swallow(codes(), now);
    }
    if open.is_some() && st.screen == Screen::Search {
        st.browse.searching = false;
        skin::set_if_changed(ui, "searching", Value::Bool(false));
        st.screen = Screen::Library;
        refresh_library(st, ui, None);
    }
    if let Some(i) = open.filter(|_| st.screen == Screen::Library) {
        st.selected = i;
        open_game(st, ui, i);
        st.nav.swallow(codes(), now);
    }

    let typing = st.keyboard.shown && !rows.is_empty() && st.screen == Screen::Playing;
    let touched = if typing {
        update_keyboard(st, ui, rows, &frame, &mine, &actions, now)
    } else {
        update_touch(st, ui, &frame)
    };
    if touch_hotkeys(st, &touched.hotkeys) && st.screen == Screen::Playing {
        pause(st, ui, now, &frame);
    }
    let gun = update_gun(st, ui, &frame, &pad, now);
    st.pad = if st.screen == Screen::Playing {
        // A controller typing on the screen isn't playing.
        let mut pad = merge(if typing { InputState::default() } else { pad }, touched.state);
        pad.keys = touched.state.keys | if st.hold_until_release { 0 } else { typed };
        pad.gun = gun;
        pad
    } else {
        InputState::default()
    };
    let rumble = match (&st.session, st.screen) {
        (Some(s), Screen::Playing) => s.system().rumble(),
        _ => 0.0,
    };
    st.input.set_rumble(rumble);

    // A playback that's over pauses: the game is back where it was.
    if st.session.as_mut().is_some_and(Session::take_playback_ended) && st.screen == Screen::Playing {
        pause(st, ui, now, &frame);
    }
    recordings::show_status(st, ui);
    let (text, share) = st.scan.as_ref().and_then(library::Scan::status).unwrap_or_default();
    skin::set_if_changed(ui, "scan-status", Value::String(text.into()));
    skin::set_if_changed(ui, "scan-share", Value::Number(share.map_or(-1.0, f64::from)));
    players::count_time(st, st.screen == Screen::Playing);
    if st.screen != was {
        log::info!("screen: {was:?} -> {:?}", st.screen);
    }

    // Push changed state to the skin.
    skin::set_number_if_changed(ui, "screen", shown_screen(st, ui) as i32 as f64);
    skin::set_number_if_changed(ui, "selected", st.selected as f64);
    skin::set_number_if_changed(ui, "menu-item", st.menu_item as f64);
    update_stats(st, ui, now);
    update_toasts(st, ui, now);
    match st.starting.take() {
        Some((game, 0)) => start_loaded(st, ui, game),
        Some((game, left)) => st.starting = Some((game, left - 1)),
        None => {}
    }
    st.held = frame.codes.iter().cloned().collect();
}

/// The library screen's input: moving and opening, game folders, the view,
/// the system filter and search. Returns the shown game to open, if any.
fn library_input(
    st: &mut State,
    ui: &ComponentInstance,
    actions: &[NavAction],
    frame: &InputFrame,
    now: Instant,
) -> Option<usize> {
    poll_library(st, ui, now);
    // B in a system's games goes back to the systems; so does the back button.
    // A skin whose home is the library has nowhere further back.
    let back = std::mem::take(&mut st.back_clicked);
    if (back || actions.contains(&NavAction::Back))
        && !st.places
        && !st.browse.searching
        && st.browse.query.is_empty()
        && !library_home(ui)
    {
        // Back one step: a system's games to the systems, every game to
        // Home. In the bar, the caret goes with the tab.
        set_nav_icon(st, ui, 0);
        if st.browse.system.is_none() {
            show_tv_home_screen(st, ui);
        } else {
            show_systems_screen(st, ui);
        }
        return None;
    }
    if std::mem::take(&mut st.all_games_clicked) {
        open_all_games(st, ui);
    }
    // (Select is the view's here: only the bar's player switches.)
    if tv_tab_clicked(st, ui) || players::switch_asked(st, ui, false) {
        return None;
    }
    // Buttons fire once per press. Keyboard letters don't while typing.
    let typing = st.browse.searching;
    let fresh = |code: &str| {
        (!typing || !code.starts_with("Key:"))
            && frame.codes.iter().any(|c| c == code)
            && !st.held.contains(code)
    };
    let mut events = std::mem::take(&mut st.library_events);
    let mut jump = None;
    if fresh("Pad:Back") || fresh("Key:V") {
        events.push(LibraryEvent::View(other_view(st)));
    }
    // F steps to the next filter, Shift+F back to the one before. The
    // filters are a tab row (Up from the top of the games), the bumpers step
    // along the bar, the triggers jump by letter and X marks a favorite.
    let shift = frame.codes.iter().any(|c| c == "Key:Left Shift" || c == "Key:Right Shift");
    if shift && fresh("Key:F") {
        events.push(LibraryEvent::System(st.browse.prev_filter()));
    } else if fresh("Key:F") {
        events.push(LibraryEvent::System(st.browse.next_filter()));
    }
    if (fresh("Pad:North") && !st.places) || fresh("Key:/") {
        events.push(LibraryEvent::Search);
    }
    let on_game = !st.places || st.nav_row == ROW_CONTENT;
    if st.places {
        let asked = st.options_asked.take();
        let key = on_game && (fresh("Pad:North") || fresh("Key:Tab"));
        if let Some(&e) = asked.or(key.then_some(st.selected)).and_then(|i| st.browse.shown.get(i)) {
            places::open_options(st, ui, e);
            return None;
        }
    }
    if fresh("Key:O") {
        events.push(LibraryEvent::OpenFile);
    }
    if fresh("Pad:LeftTrigger") || fresh("Key:[") {
        jump = Some(false);
    }
    if fresh("Pad:RightTrigger") || fresh("Key:]") {
        jump = Some(true);
    }
    if on_game && (fresh("Pad:West") || fresh("Key:Space")) {
        events.push(LibraryEvent::Favorite);
    }

    let keep = selected_location(st);
    let mut refresh = false;
    let mut open = None;
    let columns = skin::get_number(ui, "columns").max(1.0) as usize;
    let own = own_library(ui);
    for a in actions {
        if st.places {
            match places::library_input(st, ui, *a, columns, &mut events) {
                Some(true) => return None,
                Some(false) => continue,
                None if *a == NavAction::Back => {
                    places::go(st, ui, places::HOME);
                    return None;
                }
                None => {}
            }
        } else if let Some(own) = own.as_ref().filter(|_| !st.browse.searching) {
            match own_library_input(st, ui, own, *a, columns, &mut events) {
                Some(true) => return None,
                Some(false) => continue,
                None => {}
            }
        } else if !st.browse.searching {
            match tv_bar(st, ui, *a, true) {
                Some(true) => return None,
                Some(false) => continue,
                None => {}
            }
            match tv_tabs(st, ui, *a) {
                Some(Some(forward)) => {
                    let i = if forward { st.browse.next_filter() } else { st.browse.prev_filter() };
                    events.push(LibraryEvent::System(i));
                    continue;
                }
                Some(None) => continue,
                None => {}
            }
            // Up from the top row of games goes to the filters.
            if *a == NavAction::Up && st.selected < columns {
                set_nav_row(st, ui, ROW_TABS);
                continue;
            }
        }
        match a {
            NavAction::Accept if st.browse.searching => events.push(LibraryEvent::SearchDone),
            // A in an empty library asks for a folder.
            NavAction::Accept if st.entries.is_empty() && st.scan.is_none() => {
                events.push(LibraryEvent::AddFolder)
            }
            NavAction::Accept if !st.browse.shown.is_empty() => open = Some(st.selected),
            NavAction::Accept => {}
            // B leaves the search and clears it.
            NavAction::Back => {
                if st.browse.searching || !st.browse.query.is_empty() {
                    st.browse.query.clear();
                    st.browse.searching = false;
                    refresh = true;
                }
            }
            NavAction::Menu if has_settings(ui) => open_settings(st, ui, Screen::Library),
            // The library's shoulders jump by letter (above).
            NavAction::PrevPage | NavAction::NextPage => {}
            NavAction::Menu => {}
            dir => {
                st.selected = nav::grid_move(st.selected, st.browse.shown.len(), columns, *dir)
            }
        }
    }
    for ev in events {
        match ev {
            LibraryEvent::AddFolder => {
                if can_add_game_folder(st) {
                    change_folder_row(st, ui, FolderRow::AddGames);
                }
            }
            LibraryEvent::System(i) if i < st.browse.filters.len() => {
                st.browse.filter = i;
                refresh = true;
            }
            LibraryEvent::System(_) => {}
            LibraryEvent::View(view) => {
                if st.config.general.library_view != view {
                    st.config.general.library_view = view;
                    skin::set(ui, "library-view", Value::Number(view as i32 as f64));
                    save_config(st);
                }
            }
            LibraryEvent::Search => {
                open_search(st, ui);
                return None;
            }
            LibraryEvent::SearchEdited(text) => {
                st.browse.query = text;
                refresh = true;
            }
            LibraryEvent::SearchDone => st.browse.searching = false,
            LibraryEvent::OpenFile => st.want_file = true,
            LibraryEvent::Kind => {
                st.browse.kind = st.browse.next_kind();
                refresh = true;
            }
            LibraryEvent::Favorite => {
                if let Some(&i) = st.browse.shown.get(st.selected) {
                    places::toggle_favorite(st, i);
                    refresh = true;
                }
            }
        }
    }
    if refresh {
        refresh_library(st, ui, keep);
    }
    skin::set_if_changed(ui, "searching", Value::Bool(st.browse.searching));
    if let Some(forward) = jump {
        st.selected = st.browse.jump(&st.entries, st.selected, forward);
    }
    open
}

/// Where the selected game is, to find it again after the list changes.
fn selected_location(st: &State) -> Option<String> {
    let &i = st.browse.shown.get(st.selected)?;
    Some(st.entries[i].location.clone())
}

/// How long a notice stays on screen.
const TOAST_TIME: Duration = Duration::from_secs(3);

/// Show the session's notices ("Paused", "Resumed where you left off") for
/// a few seconds each.
fn update_toasts(st: &mut State, ui: &ComponentInstance, now: Instant) {
    let before = st.toasts.len();
    st.toasts.retain(|t| now.duration_since(t.at) < TOAST_TIME);
    let mut changed = st.toasts.len() != before || std::mem::take(&mut st.toasts_added);
    // The pause menu shows "Paused" itself.
    let menu_up = st.screen == Screen::Paused;
    if let Some(s) = st.session.as_mut() {
        let new = s.take_notices();
        changed |= !new.is_empty();
        st.toasts
            .extend(new.into_iter().filter(|n| !(menu_up && n.text == "Paused")));
    }
    if changed {
        let texts: Vec<String> = st.toasts.iter().map(|t| t.text.clone()).collect();
        let toasts: Vec<Value> = texts
            .iter()
            .map(|t| skin::toast(t, toast_icon(t)))
            .collect();
        skin::set(ui, "toasts", skin::model(toasts));
    }
}

/// The on-screen gamepad: show or hide it, lay it out for the window and
/// the picture, and return what the fingers on it do.
fn update_touch(st: &mut State, ui: &ComponentInstance, frame: &InputFrame) -> touch::Touched {
    if frame.touch_began {
        st.touch_visible = true;
        st.touch_used = true;
    }
    // Keys or a controller: the player has buttons, so out of the way.
    if !frame.codes.is_empty() {
        st.touch_visible = false;
    }
    let shown = (st.touch_visible && st.screen == Screen::Playing) || st.arranging;
    skin::set_if_changed(ui, "touch-visible", Value::Bool(shown));
    skin::set_if_changed(
        ui,
        "touch-speed-buttons",
        Value::Bool(st.config.general.touch_speed_buttons),
    );
    let opacity = st
        .session
        .as_ref()
        .and_then(|s| {
            let size = ui.window().size().to_logical(ui.window().scale_factor());
            st.config
                .touch
                .get(&touch_key(s, (size.width, size.height)))
        })
        .map_or(
            tessera_session::config::TouchLayout::default().opacity,
            |t| t.opacity,
        );
    skin::set_if_changed(ui, "touch-opacity", Value::Number(opacity.into()));
    let Some(session) = st.session.as_ref().filter(|_| shown) else {
        st.drag = None;
        st.touch_fingers = touch::Fingers::default();
        return touch::Touched::default();
    };

    let window = ui.window();
    let sf = window.scale_factor();
    let size = window.size().to_logical(sf);
    let screen = (size.width, size.height);
    let num = |name| skin::get_number(ui, name) as f32;
    let picture = (
        num("frame-x"),
        num("frame-y"),
        num("frame-width"),
        num("frame-height"),
    );
    let key = [
        size.width,
        size.height,
        picture.0,
        picture.1,
        picture.2,
        picture.3,
        session.info().buttons.len() as f32,
    ];
    let mut relaid = st.touch_laid_out_for != Some(key);
    if relaid {
        st.touch_controls = touch::layout(session.info().buttons, screen, picture);
        if !st.config.general.touch_speed_buttons {
            st.touch_controls.retain(|c| !touch::is_speed_button(c));
        }
        if let Some(arranged) = st.config.touch.get(&touch_key(session, screen)) {
            touch::arrange(
                &mut st.touch_controls,
                arranged.scale,
                &arranged.moved,
                screen,
            );
        }
        st.touch_laid_out_for = Some(key);
        st.touch_fingers = touch::Fingers::default();
    }

    let fingers: Vec<(u64, f32, f32)> = frame
        .touches
        .iter()
        .map(|&(id, x, y)| (id, x / sf, y / sf))
        .collect();
    let mut touched = if st.arranging {
        let at: Vec<(f32, f32)> = fingers.iter().map(|&(_, x, y)| (x, y)).collect();
        relaid |= drag_control(st, &at, frame.touch_began, screen);
        let mut looks = vec![touch::Pressed::default(); st.touch_controls.len()];
        if let Some((i, _)) = st.drag {
            looks[i].on = true;
        }
        touch::Touched {
            looks,
            ..Default::default()
        }
    } else {
        touch::press(&st.touch_controls, &fingers, &mut st.touch_fingers)
    };
    if relaid || touched.looks != st.touch_looks {
        let controls: Vec<Value> = st
            .touch_controls
            .iter()
            .zip(&touched.looks)
            .map(|(c, p)| skin::touch_control(c, p))
            .collect();
        skin::set(
            ui,
            "touch-controls",
            Value::Model(ModelRc::new(VecModel::from(controls))),
        );
        st.touch_looks = std::mem::take(&mut touched.looks);
    }
    touched
}

/// The system's keyboard on the screen, in the on-screen gamepad's place.
fn update_keyboard(
    st: &mut State,
    ui: &ComponentInstance,
    rows: keyboard::Rows,
    frame: &InputFrame,
    mine: &InputFrame,
    actions: &[NavAction],
    now: Instant,
) -> touch::Touched {
    let sf = ui.window().scale_factor();
    let size = ui.window().size().to_logical(sf);
    let controls = keyboard::layout(rows, (size.width, size.height));
    let mouse = frame.mouse.filter(|m| m.2).map(|(x, y, _)| (u64::MAX, x, y));
    let fingers: Vec<_> = frame.touches.iter().copied().chain(mouse).map(|(id, x, y)| (id, x / sf, y / sf)).collect();
    let on: Vec<usize> = fingers.iter().filter_map(|&(_, x, y)| touch::hit(&controls, x, y)).collect();
    let menu = on.contains(&(controls.len() - 1));
    let pad = keyboard::Pad { actions, held: &mine.codes, before: &st.held };
    let (keys, looks) = st.keyboard.update(rows, &controls, &on, &pad, now);
    if !st.keyboard.shown {
        st.keyboard.release();
        // The gamepad is laid out again.
        st.touch_laid_out_for = None;
        return touch::Touched::default();
    }
    skin::set_if_changed(ui, "touch-visible", Value::Bool(true));
    skin::set_if_changed(ui, "touch-opacity", Value::Number(0.2));
    if st.touch_laid_out_for.take().is_some() || controls != st.touch_controls || looks != st.touch_looks {
        let shown: Vec<Value> = controls.iter().zip(&looks).map(|(c, p)| skin::touch_control(c, p)).collect();
        skin::set(ui, "touch-controls", Value::Model(ModelRc::new(VecModel::from(shown))));
        (st.touch_controls, st.touch_looks) = (controls, looks);
    }
    let mut state = InputState::default();
    state.keys = keys;
    touch::Touched { state, hotkeys: if menu { vec![Action::Quit] } else { Vec::new() }, looks: Vec::new() }
}

/// A light gun's aim and trigger, for a game that has one, and the
/// crosshair a stick moves.
fn update_gun(
    st: &mut State,
    ui: &ComponentInstance,
    frame: &InputFrame,
    pad: &InputState,
    now: Instant,
) -> tessera_core::Gun {
    let playing = st.screen == Screen::Playing
        && !st.hold_until_release
        && st.session.as_ref().is_some_and(|s| s.system().light_gun());
    let sf = ui.window().scale_factor();
    let num = |name| skin::get_number(ui, name) as f32;
    let picture = (num("frame-x"), num("frame-y"), num("frame-width"), num("frame-height"));
    let fingers: Vec<_> = frame.touches.iter().map(|&(id, x, y)| (id, x / sf, y / sf)).collect();
    let aim = gun::Aim {
        picture,
        mouse: frame.mouse.map(|(x, y, down)| (x / sf, y / sf, down)),
        moved: frame.mouse_moved,
        fingers: &fingers,
        stick: pad.right_stick,
        button: pad.is_pressed(tessera_core::Button::R1),
    };
    let controls = &st.touch_controls;
    let shown = st.touch_visible;
    let gun = st.aiming.update(&aim, playing, |x, y| shown && touch::hit(controls, x, y).is_some(), now);
    let own = st.session.as_ref().is_some_and(|s| s.system().own_pointer());
    st.input.hold_mouse(ui.window(), playing && own);
    let crosshair = st.aiming.crosshair().filter(|_| !own);
    skin::set_if_changed(ui, "crosshair-visible", Value::Bool(crosshair.is_some()));
    if let Some((x, y)) = crosshair {
        skin::set_number_if_changed(ui, "crosshair-x", (picture.0 + x * picture.2) as f64);
        skin::set_number_if_changed(ui, "crosshair-y", (picture.1 + y * picture.3) as f64);
    }
    gun
}

/// Rewind and fast-forward held on the gamepad: tell the session when
/// they start and stop, as the triggers do. True when the menu button was
/// just pressed, to open the pause menu.
fn touch_hotkeys(st: &mut State, held: &[Action]) -> bool {
    if held == st.touch_hotkeys.as_slice() {
        return false;
    }
    let menu = held.contains(&Action::Quit) && !st.touch_hotkeys.contains(&Action::Quit);
    if let Some(s) = st.session.as_mut() {
        for &a in st
            .touch_hotkeys
            .iter()
            .filter(|a| **a != Action::Quit && !held.contains(a))
        {
            s.hotkey(a, false);
        }
        for &a in held
            .iter()
            .filter(|a| **a != Action::Quit && !st.touch_hotkeys.contains(a))
        {
            s.hotkey(a, true);
        }
    }
    st.touch_hotkeys = held.to_vec();
    menu
}

/// Where the arrangement for this game's system and the screen's shape is
/// kept in the config.
fn touch_key(session: &Session, screen: (f32, f32)) -> String {
    let shape = if screen.0 >= screen.1 {
        "landscape"
    } else {
        "portrait"
    };
    // A mat's games have more on the screen.
    let mat = if touch::has_mat(session.info().buttons) { "-mat" } else { "" };
    format!("{}{mat}-{shape}", session.info().id)
}

/// While arranging: a finger put on a control carries it, and where it's
/// let go is saved. Whether a control moved.
fn drag_control(st: &mut State, fingers: &[(f32, f32)], began: bool, screen: (f32, f32)) -> bool {
    let Some(&(fx, fy)) = fingers.first() else {
        // Let go: keep the place.
        if let Some((i, _)) = st.drag.take()
            && let Some(session) = st.session.as_ref()
        {
            let c = &st.touch_controls[i];
            let (cx, cy) = c.center();
            let name = touch::key(c);
            let key = touch_key(session, screen);
            st.config
                .touch
                .entry(key)
                .or_default()
                .moved
                .insert(name, [cx / screen.0, cy / screen.1]);
            save_config(st);
        }
        return false;
    };
    if st.drag.is_none() && began {
        st.drag = touch::hit(&st.touch_controls, fx, fy).map(|i| {
            let (cx, cy) = st.touch_controls[i].center();
            (i, (cx - fx, cy - fy))
        });
    }
    let Some((i, (ox, oy))) = st.drag else {
        return false;
    };
    let c = &mut st.touch_controls[i];
    let before = (c.x, c.y);
    touch::place(c, fx + ox, fy + oy, screen);
    (c.x, c.y) != before
}

/// The arranging bar's buttons: resize everything, or go back to the
/// default arrangement.
fn arrange_touch(st: &mut State, what: &str, screen: (f32, f32)) {
    let Some(session) = st.session.as_ref() else {
        return;
    };
    let key = touch_key(session, screen);
    match what {
        "smaller" | "larger" => {
            let arranged = st.config.touch.entry(key).or_default();
            let step = if what == "larger" { 1.1 } else { 1.0 / 1.1 };
            arranged.scale = (arranged.scale * step).clamp(0.6, 1.8);
        }
        "fainter" | "bolder" => {
            let arranged = st.config.touch.entry(key).or_default();
            let step = if what == "bolder" { 0.05 } else { -0.05 };
            arranged.opacity = ((arranged.opacity + step) * 100.0)
                .round()
                .clamp(10.0, 60.0)
                / 100.0;
        }
        "reset" => {
            st.config.touch.remove(&key);
        }
        "speed" => st.config.general.touch_speed_buttons ^= true,
        _ => return,
    }
    save_config(st);
    // Lay out afresh on the next tick.
    st.touch_laid_out_for = None;
}

/// The buttons pressed on either; sticks and triggers from `a`.
fn merge(a: InputState, b: InputState) -> InputState {
    use tessera_core::Button::*;
    let mut out = a;
    for button in [
        Up, Down, Left, Right, South, East, West, North, L1, R1, L2, R2, L3, R3, Start, Select,
        Home, Analog,
    ] {
        if b.is_pressed(button) {
            out.set(button, true);
        }
    }
    // A stick pushed on the screen, over a controller's left alone.
    if b.left_stick != (0.0, 0.0) {
        out.left_stick = b.left_stick;
    }
    if b.right_stick != (0.0, 0.0) {
        out.right_stick = b.right_stick;
    }
    out
}

/// Keep a setting the user changed. A config file that didn't load is left
/// alone.
fn save_config(st: &mut State) {
    let id = st.players.current;
    if id != tessera_session::players::FIRST {
        players::save_shared(&st.shared, &st.config);
    }
    if !st.config_ok {
        return;
    }
    match stored::save(&st.config, &mut st.config_saved, &st.shared, id) {
        Ok(()) => tessera_folder::copy_to_device(&st.shared, &st.device_paths, id),
        Err(e) => log::warn!("cannot save the settings: {e}"),
    }
}

/// How often the FPS counter is worked out again.
const FPS_INTERVAL: Duration = Duration::from_millis(500);

/// A game's monogram for its placeholder: the first letter or digit of each
/// of the title's first two words ("Super Mario Land" → "SM", "libbet" → "L"),
/// or, when the title starts with a number, that number ("10-Pin Bowling" →
/// "10", "007 - The World is Not Enough" → "007"; at most four digits).
fn monogram(title: &str) -> String {
    let number: String = title
        .trim_start()
        .chars()
        .take_while(char::is_ascii_digit)
        .take(4)
        .collect();
    if !number.is_empty() {
        return number;
    }
    title
        .split_whitespace()
        .filter_map(|w| w.chars().find(|c| c.is_alphanumeric()))
        .take(2)
        .flat_map(char::to_uppercase)
        .collect()
}

/// A notice's icon: a check for something done, pause bars for "Paused", an
/// alert for something that went wrong ("Could not start…", "Save
/// failed"), none for the rest (a controller connected).
// ponytail: by the notice's words; contract v2's toast kinds replace this.
fn toast_icon(text: &str) -> &'static str {
    if text.starts_with("Saved to slot") || text.starts_with("Copied to")
        || text.starts_with("Loaded slot")
        || text.starts_with("Screenshot saved")
        || text.starts_with("Deleted ")
        || text == "Recording saved"
        || text.ends_with(" added")
    {
        "check"
    } else if text == "Paused" {
        "pause"
    } else if text.ends_with("can't be played yet") || text.starts_with("Could not")
        || text.contains(" failed")
        || text.ends_with("isn't in the skins folder any more")
    {
        "alert"
    } else {
        ""
    }
}

/// Follow the library's scan, and look for changed folders now and then.
fn poll_library(st: &mut State, ui: &ComponentInstance, now: Instant) {
    let on_folders = st.screen == Screen::Settings && on_folder_page(st);
    if let Some(scan) = &st.scan {
        let (entries, done) = scan.poll();
        let new = entries.as_ref().filter(|_| done).map_or(0, |e| scan.new_games(e));
        if done {
            st.scan = None;
        }
        let news = done || entries.is_some();
        let asked = done && std::mem::take(&mut st.scan_asked);
        match new {
            0 if asked => toast(st, "No new games found".into()),
            0 => {}
            1 => toast(st, "1 new game added".into()),
            n => toast(st, format!("{n} new games added")),
        }
        match entries {
            Some(entries) => show_entries(st, ui, entries),
            // The status may say it's still looking.
            None if done => refresh_library(st, ui, selected_location(st)),
            None => {}
        }
        if done && st.moving.is_none() && by_system::sort(st) {
            refresh_library(st, ui, selected_location(st));
        }
        // The systems and their counts follow the library; with none left
        // (the folders hold no games) the library says what to do.
        if news && st.screen == Screen::Systems {
            show_systems_screen(st, ui);
        }
        if news && st.screen == Screen::TvHome {
            show_tv_home(st, ui);
        }
        // The scan may have found firmware, in a folder picked as it ran.
        if news && on_folders {
            note_folders(st);
            show_settings(st, ui);
        }
    } else if now.duration_since(st.folders_checked) >= FOLDER_CHECK_INTERVAL {
        st.folders_checked = now;
        if st.folders.changed() {
            // Folders picked or removed are looked through all the same.
            if !st.config.general.find_games && st.searched == (st.folders.names(), st.folders.firmware()) {
                st.folders.leave();
                return;
            }
            keep_picked(st);
            if st.picked_folders.is_some() {
                // One read by its path may be picked now.
                st.folders = game_folders(&st.picked_folders, &[], &st.config.paths);
            }
            st.scan = Some(library::Scan::start(st.folders.clone(), st.paths.clone(), &st.entries));
            note_folders(st);
            st.searched = (st.folder_names.clone(), st.folder_firmware.clone());
            use_saves_beside(st, ui);
            if on_folders {
                show_settings(st, ui);
            }
        }
    }
}

/// How many games each filter choice holds (`browse.filters`), ignoring the
/// search: for a sidebar's counts.
fn filter_counts(st: &State) -> Vec<usize> {
    let in_view: Vec<&library::Entry> = st
        .entries
        .iter()
        .filter(|e| st.browse.system.is_none() || e.system == st.browse.system)
        .collect();
    st.browse
        .filters
        .iter()
        .map(|choice| match *choice {
            Filter::All => in_view.len(),
            Filter::Recent => in_view
                .iter()
                .filter(|e| st.played.last_played(&e.files_key()).is_some())
                .count(),
            Filter::Favorites => in_view
                .iter()
                .filter(|e| st.played.is_favorite(&e.files_key()))
                .count(),
            Filter::Kind(k) => in_view.iter().filter(|e| e.kind == k).count(),
            Filter::System(s) => in_view.iter().filter(|e| e.system == Some(s)).count(),
            Filter::Other => in_view.iter().filter(|e| e.system.is_none()).count(),
        })
        .collect()
}

/// One system on the systems screen: how many games it has, and the
/// stems of up to three of them played most recently.
struct SystemCard {
    system: &'static GameSystem,
    count: usize,
    recent: Vec<String>,
    last: u64,
}

/// The maker tabs: All, each maker in the library, and Recently played
/// once anything has been played.
fn maker_tabs(st: &State) -> Vec<String> {
    let mut makers: Vec<String> = st
        .entries
        .iter()
        .filter_map(|e| e.system)
        .map(|s| s.maker.to_string())
        .collect();
    makers.sort();
    makers.dedup();
    makers.insert(0, browse::ALL.into());
    if st.played.any_played() {
        makers.push(browse::RECENT.into());
    }
    makers
}

/// The systems in the library under the chosen maker tab, by name, or the
/// played ones, the last played first.
fn system_cards(st: &State) -> Vec<SystemCard> {
    let mut cards: Vec<SystemCard> = Vec::new();
    for e in &st.entries {
        let Some(system) = e.system else {
            continue;
        };
        let at = match cards.iter().position(|c| c.system == system) {
            Some(at) => at,
            None => {
                cards.push(SystemCard {
                    system,
                    count: 0,
                    recent: Vec::new(),
                    last: 0,
                });
                cards.len() - 1
            }
        };
        let card = &mut cards[at];
        card.count += 1;
        let key = e.files_key();
        if let Some(t) = st.played.last_played(&key) {
            card.recent.push(key);
            card.last = card.last.max(t);
        }
    }
    for card in &mut cards {
        card.recent
            .sort_by_key(|s| std::cmp::Reverse(st.played.last_played(s)));
        card.recent.truncate(3);
    }
    let tabs = maker_tabs(st);
    match tabs.get(st.maker).map(String::as_str) {
        Some(browse::RECENT) => {
            cards.retain(|c| c.last > 0);
            cards.sort_by_key(|c| std::cmp::Reverse(c.last));
        }
        Some(browse::ALL) | None => cards.sort_by_key(|c| c.system.shown_name()),
        Some(maker) => {
            cards.retain(|c| c.system.maker == maker);
            cards.sort_by_key(|c| c.system.shown_name());
        }
    }
    cards
}

/// Put the systems screen's state in the skin.
fn show_systems(st: &mut State, ui: &ComponentInstance) {
    let cards = system_cards(st);
    let makers = maker_tabs(st);
    st.system_count = cards.len();
    st.maker_count = makers.len();
    st.system_item = st.system_item.min(cards.len().saturating_sub(1));
    let pictures = st.pictures.get_or_insert_with(|| load_pictures(&st.paths));
    let values: Vec<Value> = cards
        .iter()
        .map(|c| {
            let recent: Vec<Value> = c
                .recent
                .iter()
                .map(|s| Value::Image(pictures.get(s).cloned().unwrap_or_default()))
                .collect();
            Value::Struct(slint_interpreter::Struct::from_iter([
                ("name".to_string(), Value::String(c.system.shown_name().into())),
                (
                    "code".to_string(),
                    Value::String(c.system.shown_code().into()),
                ),
                (
                    "maker".to_string(),
                    Value::String(c.system.maker.into()),
                ),
                (
                    "count".to_string(),
                    Value::String(games_text(c.count).into()),
                ),
                ("recent".to_string(), skin::model(recent)),
            ]))
        })
        .collect();
    skin::set(ui, "system-cards", skin::model(values));
    skin::set(ui, "system-item", Value::Number(st.system_item as f64));
    skin::set(ui, "makers", skin::strings(&makers));
    skin::set(ui, "maker", Value::Number(st.maker as f64));
}

/// The built-in system icons (crates/app/systems), by ES-DE folder: the
/// console's and the controller's.
const SYSTEM_ICONS: [(&str, &[u8], &[u8]); 19] = [
    (
        "gb",
        include_bytes!("../systems/consoles/gb.svg"),
        include_bytes!("../systems/controllers/gb.svg"),
    ),
    (
        "gbc",
        include_bytes!("../systems/consoles/gbc.svg"),
        include_bytes!("../systems/controllers/gbc.svg"),
    ),
    (
        "psx",
        include_bytes!("../systems/consoles/psx.svg"),
        include_bytes!("../systems/controllers/psx.svg"),
    ),
    (
        "nes",
        include_bytes!("../systems/consoles/nes.svg"),
        include_bytes!("../systems/controllers/nes.svg"),
    ),
    (
        "fds",
        include_bytes!("../systems/consoles/fds.svg"),
        // It's played with the Famicom's.
        include_bytes!("../systems/controllers/fds.svg"),
    ),
    (
        "gba",
        include_bytes!("../systems/consoles/gba.svg"),
        include_bytes!("../systems/controllers/gba.svg"),
    ),
    (
        "snes",
        include_bytes!("../systems/consoles/snes.svg"),
        include_bytes!("../systems/controllers/snes.svg"),
    ),
    (
        "satellaview",
        include_bytes!("../systems/consoles/satellaview.svg"),
        // It's played with the Super Famicom's.
        include_bytes!("../systems/controllers/satellaview.svg"),
    ),
    (
        "megadrive",
        include_bytes!("../systems/consoles/megadrive.svg"),
        include_bytes!("../systems/controllers/megadrive.svg"),
    ),
    (
        "segacd",
        include_bytes!("../systems/consoles/segacd.svg"),
        // It's played with the Genesis's.
        include_bytes!("../systems/controllers/megadrive.svg"),
    ),
    (
        "sega32x",
        include_bytes!("../systems/consoles/sega32x.svg"),
        include_bytes!("../systems/controllers/megadrive.svg"),
    ),
    (
        "sg-1000",
        include_bytes!("../systems/consoles/sg-1000.svg"),
        include_bytes!("../systems/controllers/sg-1000.svg"),
    ),
    (
        "mastersystem",
        include_bytes!("../systems/consoles/mastersystem.svg"),
        include_bytes!("../systems/controllers/mastersystem.svg"),
    ),
    (
        "gamegear",
        include_bytes!("../systems/consoles/gamegear.svg"),
        include_bytes!("../systems/controllers/gamegear.svg"),
    ),
    (
        "pcengine",
        include_bytes!("../systems/consoles/pcengine.svg"),
        include_bytes!("../systems/controllers/pcengine.svg"),
    ),
    (
        "supergrafx",
        include_bytes!("../systems/consoles/supergrafx.svg"),
        include_bytes!("../systems/controllers/supergrafx.svg"),
    ),
    (
        "pcenginecd",
        include_bytes!("../systems/consoles/pcenginecd.svg"),
        include_bytes!("../systems/controllers/pcengine.svg"),
    ),
    (
        "neogeo",
        include_bytes!("../systems/consoles/neogeo.svg"),
        include_bytes!("../systems/controllers/neogeo.svg"),
    ),
    (
        "neogeocd",
        include_bytes!("../systems/consoles/neogeocd.svg"),
        include_bytes!("../systems/controllers/neogeocd.svg"),
    ),
];

/// Theme.system-icons: an icon for each of [`SYSTEMS`], in its
/// order. A skin in a folder can bring its own as `systems/<folder>.svg`;
/// a system with neither is an empty image (the skin shows its code).
fn system_icons((set, pc_engine): (tessera_session::SystemIcons, bool), skin: &SkinSource) -> Value {
    thread_local! {
        /// The built-in ones loaded so far, by their SVG's address: the same
        /// image each time, so `icons::drawn` draws it once.
        static BUILT_IN: RefCell<HashMap<*const u8, slint::Image>> = RefCell::default();
    }
    let own = match skin {
        SkinSource::File(path) if path.ends_with("skin.slint") => {
            path.parent().map(|d| d.join("systems"))
        }
        _ => None,
    };
    let icons = SYSTEMS
        .iter()
        .map(|s| {
            let own = own
                .as_ref()
                .and_then(|d| slint::Image::load_from_path(&d.join(format!("{}.svg", s.id))).ok());
            let built_in = || {
                let (_, console, pad) = SYSTEM_ICONS.iter().find(|i| i.0 == s.id)?;
                let svg: &[u8] = match set {
                    tessera_session::SystemIcons::Consoles if pc_engine && s.id == "pcengine" => include_bytes!("../systems/consoles/pcengine-jp.svg"),
                    tessera_session::SystemIcons::Consoles if pc_engine && s.id == "pcenginecd" => include_bytes!("../systems/consoles/pcenginecd-jp.svg"),
                    tessera_session::SystemIcons::Consoles => console,
                    tessera_session::SystemIcons::Controllers => pad,
                };
                BUILT_IN.with_borrow_mut(|loaded| {
                    if let Some(icon) = loaded.get(&svg.as_ptr()) {
                        return Some(icon.clone());
                    }
                    let icon = slint::Image::load_from_svg_data(svg).ok()?;
                    loaded.insert(svg.as_ptr(), icon.clone());
                    Some(icon)
                })
            };
            Value::Image(own.or_else(built_in).unwrap_or_default())
        })
        .collect();
    skin::model(icons)
}

/// "1 game", "6 games".
fn games_text(n: usize) -> String {
    if n == 1 {
        "1 game".into()
    } else {
        format!("{n} games")
    }
}

/// Whether the skin's home is the library (every game) rather than the
/// systems: the skin says so with `home: "library"`.
fn library_home(ui: &ComponentInstance) -> bool {
    matches!(ui.get_property("home"), Ok(Value::String(s)) if s.as_str() == "library")
}

/// Go to the systems screen, or straight to the library when it has no
/// systems to pick from (empty, or still being read) or the skin's home is
/// the library.
fn show_systems_screen(st: &mut State, ui: &ComponentInstance) {
    if library_home(ui) || no_systems(st) {
        open_all_games(st, ui);
        return;
    }
    st.browse.searching = false;
    st.screen = Screen::Systems;
    show_systems(st, ui);
}

/// No system has games (the library is empty, or still being read): the
/// library's own screen says what to do then.
fn no_systems(st: &State) -> bool {
    system_cards(st).is_empty() && st.entries.iter().all(|e| e.system.is_none())
}

/// Show one system's games.
fn open_system(st: &mut State, ui: &ComponentInstance, i: usize) {
    let Some(card) = system_cards(st).into_iter().nth(i) else {
        return;
    };
    st.system_item = i;
    if st.places {
        st.browse.query.clear();
        st.browse.pick(Filter::System(card.system));
        st.selected = 0;
        st.screen = Screen::Library;
        return refresh_library(st, ui, None);
    }
    st.browse.system = Some(card.system);
    st.browse.filter = 0;
    st.browse.query.clear();
    st.selected = 0;
    st.screen = Screen::Library;
    skin::set(ui, "library-system", Value::String(card.system.shown_name().into()));
    skin::set(
        ui,
        "library-system-detail",
        Value::String(format!("{} · {}", card.system.maker, games_text(card.count)).into()),
    );
    refresh_library(st, ui, None);
}

/// Show every game.
fn open_all_games(st: &mut State, ui: &ComponentInstance) {
    st.browse.system = None;
    st.browse.filter = 0;
    st.screen = Screen::Library;
    skin::set(ui, "library-system", Value::String("".into()));
    skin::set(ui, "library-system-detail", Value::String("".into()));
    refresh_library(st, ui, selected_location(st));
}

/// The search screen's keys, in rows of ten, then Space, Delete, Clear and
/// Done (keys 40-43).
const SEARCH_KEYS: &str = "1234567890qwertyuiopasdfghjkl'zxcvbnm-.&";
const KEY_SPACE: usize = 40;
const KEY_DELETE: usize = 41;
const KEY_CLEAR: usize = 42;
const KEY_DONE: usize = 43;

/// The on-screen key a direction moves to. The last row's keys span
/// columns: Space 0-3, Delete 4-5, Clear 6-7, Done 8-9.
/// The result cards the search screen shows at once: usually, and on 4:3.
/// The skin draws the same numbers.
const SEARCH_CARDS: [usize; 2] = [7, 4];

fn search_key_move(key: usize, a: NavAction) -> usize {
    let span = |k: usize| match k {
        KEY_SPACE => (0, 3),
        KEY_DELETE => (4, 5),
        KEY_CLEAR => (6, 7),
        _ => (8, 9),
    };
    let bottom = |col: usize| match col {
        0..=3 => KEY_SPACE,
        4..=5 => KEY_DELETE,
        6..=7 => KEY_CLEAR,
        _ => KEY_DONE,
    };
    if key >= KEY_SPACE {
        return match a {
            NavAction::Left => key.saturating_sub(1).max(KEY_SPACE),
            NavAction::Right => (key + 1).min(KEY_DONE),
            NavAction::Up => 30 + span(key).0,
            _ => key,
        };
    }
    let (row, col) = (key / 10, key % 10);
    match a {
        NavAction::Left => row * 10 + col.saturating_sub(1),
        NavAction::Right => row * 10 + (col + 1).min(9),
        NavAction::Up if row == 0 => key,
        NavAction::Up => key - 10,
        NavAction::Down if row == 3 => bottom(col),
        NavAction::Down => key + 10,
        _ => key,
    }
}

/// Open the search screen: every game from the systems, or the games of
/// the system shown.
fn open_search(st: &mut State, ui: &ComponentInstance) {
    st.search_from = st.screen;
    if st.places {
        st.search_filter = st.browse.filters.get(st.browse.filter).map(|&f| (f, st.browse.kind));
        st.browse.pick(Filter::All);
        st.options_asked = None;
        set_nav_row(st, ui, ROW_CONTENT);
    }
    if st.screen == Screen::Systems {
        st.browse.system = None;
        st.browse.filter = 0;
        skin::set(ui, "library-system", Value::String("".into()));
    }
    st.search_key = first_key(st);
    st.search_result = None;
    st.selected = 0;
    st.browse.searching = true;
    st.screen = Screen::Search;
    show_search(st, ui);
}

/// Whether search types with the system's keyboard rather than Tessera's
/// on-screen keys (General › Search keyboard; automatic: the system's on
/// Android when the screen was touched last, since a controller can't type
/// on it).
fn system_keyboard(st: &State) -> bool {
    match st.config.general.search_keyboard {
        SearchKeyboard::System => true,
        SearchKeyboard::Tessera => false,
        // With places, a keyboard in use hides the on-screen keys.
        SearchKeyboard::Auto if st.places && st.window.is_some() => st.keyboard_last || st.controllers.is_empty(),
        SearchKeyboard::Auto => cfg!(target_os = "android") && st.touch_last,
    }
}

fn show_search(st: &mut State, ui: &ComponentInstance) {
    refresh_library(st, ui, None);
    // A new query can leave fewer results than the one in focus.
    let count = st.browse.shown.len();
    st.search_result = st.search_result.filter(|_| count > 0).map(|i| i.min(count - 1));
    skin::set_if_changed(ui, "system-keyboard", Value::Bool(system_keyboard(st)));
    let scope = st
        .browse
        .system
        .map_or("All systems", |s| s.shown_name());
    skin::set(ui, "search-scope", Value::String(scope.into()));
    // No key has focus while a result does. The row shows the result in
    // focus, scrolling once it passes the last card.
    let key = if st.search_result.is_some() { -1.0 } else { st.search_key as f64 };
    skin::set(ui, "search-key", Value::Number(key));
    let result = st.search_result.map_or(-1.0, |i| i as f64);
    let first = st.search_result.map_or(0, |i| (i + 1).saturating_sub(SEARCH_CARDS[usize::from(st.compact)]));
    skin::set(ui, "search-result", Value::Number(result));
    skin::set(ui, "search-first", Value::Number(first as f64));
    skin::set(ui, "search", Value::String(st.browse.query.clone().into()));
    skin::set_if_changed(ui, "searching", Value::Bool(true));
}

/// Search the next or previous of All systems and each system the library
/// holds.
fn step_scope(st: &mut State, ui: &ComponentInstance, step: isize) {
    let mut scopes: Vec<Option<&'static GameSystem>> = vec![None];
    scopes.extend(
        SYSTEMS
            .into_iter()
            .map(Some)
            .filter(|s| st.entries.iter().any(|e| e.system == *s)),
    );
    let at = scopes
        .iter()
        .position(|s| *s == st.browse.system)
        .unwrap_or(0) as isize;
    let next = (at + step).rem_euclid(scopes.len() as isize) as usize;
    st.browse.system = scopes[next];
    st.browse.filter = 0;
    st.selected = 0;
    skin::set(
        ui,
        "library-system",
        Value::String(st.browse.system.map_or("", |s| s.shown_name()).into()),
    );
}

/// The search screen's input: the arrows move over the on-screen keyboard,
/// A types the key, X deletes, Y adds a space, Start (or Done) goes to the
/// results, B goes back. A keyboard types straight into the field: Enter
/// goes to the results, and Backspace deletes rather than going back.
fn search_input(st: &mut State, ui: &ComponentInstance, actions: &[NavAction], frame: &InputFrame) {
    // The scope: the button, or LB / RB.
    let step =
        if std::mem::take(&mut st.search_scope_clicked) || actions.contains(&NavAction::NextPage) {
            1
        } else if actions.contains(&NavAction::PrevPage) {
            -1
        } else {
            0
        };
    if step != 0 {
        step_scope(st, ui, step);
        show_search(st, ui);
    }
    let held = st.held.clone();
    let fresh = |code: &str| frame.codes.iter().any(|c| c == code) && !held.contains(code);
    let mut typed: Option<usize> = st.search_key_clicked.take();
    // Enter on the scope button or a game comes from the field as well.
    if (st.nav_row == ROW_TABS || st.search_result.is_some()) && st.keyboard_last && typed == Some(KEY_DONE) {
        typed = None;
    }
    // A tapped key brings the focus back to the keys.
    if typed.is_some() {
        st.search_result = None;
    }
    let mut edited = false;
    for ev in std::mem::take(&mut st.library_events) {
        if let LibraryEvent::SearchEdited(text) = ev {
            st.browse.query = text;
            edited = true;
            // Enter goes to the new results, and doesn't play an old one.
            st.search_result = None;
            // Typed in the field: the system's keyboard is up.
            st.touch_last = true;
        }
    }
    let typing_key = frame.codes.iter().any(|c| c.starts_with("Key:"));
    // With the system's keyboard there are no on-screen keys to move over
    // or type: A goes to the results.
    let system = system_keyboard(st);
    let back_tapped = std::mem::take(&mut st.back_clicked);
    let mut moved = false;
    let tapped = [NavAction::Back];
    let results = st.browse.shown.len();
    let actions = if back_tapped { &tapped[..] } else { actions };
    for &a in actions {
        if st.places {
            match places::search_input(st, ui, a, !system) {
                Some(true) => return,
                Some(false) => {
                    moved = true;
                    continue;
                }
                None => {}
            }
        }
        match a {
            // In the results: Left and Right move, A plays, Down or B goes
            // back to the keys (or the field, with the system's keyboard).
            NavAction::Left if st.search_result.is_some() => {
                st.search_result = st.search_result.map(|i| i.saturating_sub(1));
                moved = true;
            }
            NavAction::Right if st.search_result.is_some() => {
                st.search_result = st.search_result.map(|i| (i + 1).min(results.saturating_sub(1)));
                moved = true;
            }
            NavAction::Up if st.search_result.is_some() => {}
            NavAction::Down if st.search_result.is_some() => {
                st.search_result = None;
                moved = true;
            }
            NavAction::Accept if st.search_result.is_some() => st.clicked = st.search_result,
            NavAction::Back if st.search_result.is_some() && !back_tapped && !fresh("Key:Backspace") => {
                st.search_result = None;
                moved = true;
            }
            // Up from the top row of keys goes into the results; with the
            // system's keyboard, Up or Down does.
            NavAction::Up | NavAction::Down
                if results > 0 && (system || (a == NavAction::Up && st.search_key < 10)) =>
            {
                st.search_result = Some(0);
                moved = true;
            }
            NavAction::Up | NavAction::Down | NavAction::Left | NavAction::Right if system => {}
            NavAction::Up | NavAction::Down | NavAction::Left | NavAction::Right => {
                st.search_key = search_key_move(st.search_key, a);
                moved = true;
            }
            // Enter on a keyboard goes to the results; A types the key.
            NavAction::Accept if typing_key || system => typed = Some(KEY_DONE),
            NavAction::Accept => typed = Some(st.search_key),
            // Backspace edits the field; Esc and B go back.
            NavAction::Back if fresh("Key:Backspace") && !back_tapped => {}
            NavAction::Back if st.places => {
                let library = st.search_from == Screen::Library;
                return places::go(st, ui, if library { places::LIBRARY } else { places::HOME });
            }
            NavAction::Back => {
                st.browse.query.clear();
                st.browse.searching = false;
                // Before the library shows: its search field takes focus
                // while searching, and focus opens the search again.
                skin::set_if_changed(ui, "searching", Value::Bool(false));
                st.screen = st.search_from;
                match st.screen {
                    Screen::Systems => show_systems(st, ui),
                    Screen::TvHome => show_tv_home(st, ui),
                    _ => refresh_library(st, ui, None),
                }
                return;
            }
            _ => {}
        }
    }
    // With places, a result has the options and favorites of any game.
    let on_result = st.search_result.filter(|_| st.places && st.nav_row == ROW_CONTENT);
    let asked = if st.places { st.options_asked.take() } else { None };
    if let Some(&e) = asked.or(on_result.filter(|_| fresh("Pad:North") || fresh("Key:Tab"))).and_then(|i| st.browse.shown.get(i)) {
        return places::open_options(st, ui, e);
    }
    if let Some(&e) = on_result.filter(|_| fresh("Pad:West")).and_then(|i| st.browse.shown.get(i)) {
        places::toggle_favorite(st, e);
        moved = true;
    }
    if on_result.is_none() && fresh("Pad:West") {
        typed = Some(KEY_DELETE);
    }
    if on_result.is_none() && fresh("Pad:North") {
        typed = Some(KEY_SPACE);
    }
    if fresh("Pad:Start") {
        typed = Some(KEY_DONE);
    }
    if let Some(k) = typed {
        match k {
            KEY_DONE if st.places => {
                st.search_result = (!st.browse.shown.is_empty()).then_some(0);
            }
            KEY_SPACE => st.browse.query.push(' '),
            KEY_DELETE => {
                st.browse.query.pop();
            }
            KEY_CLEAR => st.browse.query.clear(),
            KEY_DONE => {
                // The results, in the library; B there clears them.
                st.browse.searching = false;
                skin::set_if_changed(ui, "searching", Value::Bool(false));
                st.selected = 0;
                st.screen = Screen::Library;
                refresh_library(st, ui, None);
                return;
            }
            _ => {
                if let Some(c) = SEARCH_KEYS.chars().nth(k) {
                    st.browse.query.push(c);
                    st.search_key = k;
                }
            }
        }
        edited = true;
    }
    if edited && st.nav_row == ROW_TABS {
        set_nav_row(st, ui, ROW_CONTENT);
    }
    if edited || moved {
        show_search(st, ui);
    }
}

/// The typing screen's keys: the search's, with what joins codes and gives
/// memory its value in place of two it has no use for.
const TYPING_KEYS: &str = "1234567890qwertyuiopasdfghjkl+zxcvbnm-.=";

/// What's typed on the typing screen.
#[derive(Clone, Copy, PartialEq)]
enum Typed {
    Cheat,
    /// The name of the player being edited.
    Player,
    /// Part of a game's name, for the second player of a linked pair.
    Game,
}

/// A cheat being typed: its code, then its name. Or one of the others.
struct Typing {
    what: Typed,
    /// The code, once it's typed and the name is being typed.
    code: Option<String>,
    text: String,
    /// Why the code can't be used.
    error: String,
    key: usize,
    /// When this step began. Enter can arrive twice, as a key and from the
    /// field, and must not finish the next step as well.
    since: Instant,
}

impl Typing {
    fn new() -> Self {
        Typing { what: Typed::Cheat, code: None, text: String::new(), error: String::new(), key: 0, since: Instant::now() }
    }

    fn player_name(name: &str) -> Self {
        Typing { what: Typed::Player, text: name.into(), ..Typing::new() }
    }

    fn game(query: &str) -> Self {
        Typing { what: Typed::Game, text: query.into(), ..Typing::new() }
    }

    /// Type on-screen key `k`: codes in capitals, names starting with one
    /// (each word of a player's).
    fn press(&mut self, k: usize) {
        match k {
            KEY_SPACE => self.text.push(' '),
            KEY_DELETE => {
                self.text.pop();
            }
            KEY_CLEAR => self.text.clear(),
            _ => {
                if let Some(c) = TYPING_KEYS.chars().nth(k) {
                    let capital = if self.what != Typed::Cheat { self.text.is_empty() || self.text.ends_with(' ') } else { self.code.is_none() || self.text.is_empty() };
                    self.text.push(if capital { c.to_ascii_uppercase() } else { c });
                    self.key = k;
                }
            }
        }
        self.error.clear();
    }
}

/// The cheats of the game being played.
fn cheats(st: &State) -> &[tessera_session::Cheat] {
    st.session.as_ref().map_or(&[], |s| s.cheats())
}

/// Change the cheats, or say why they can't be.
fn change_cheats(st: &mut State, change: impl FnOnce(&mut Session) -> Result<(), String>) {
    if let Some(Err(e)) = st.session.as_mut().map(change) {
        toast(st, e);
    }
}

/// The kinds of code the game's system takes, each with an example.
fn cheat_kinds(st: &State) -> String {
    let mut kinds: Vec<String> = st.session.iter().flat_map(|s| s.system().cheat_formats()).map(|f| format!("{} ({})", f.name, f.example)).collect();
    kinds.push("an address and its value (C123=05)".into());
    let last = kinds.pop().unwrap_or_default();
    if kinds.is_empty() { last } else { format!("{} or {last}", kinds.join(", ")) }
}

/// The Cheats page's rows, a switch each and then Add a cheat, and the
/// selected one's help.
fn cheat_rows(st: &State) -> (Vec<Value>, String) {
    let Some(session) = &st.session else {
        return (Vec::new(), String::new());
    };
    let mut help = format!("Codes for this game: {}.", cheat_kinds(st));
    let mut rows: Vec<Value> = session
        .cheats()
        .iter()
        .enumerate()
        .map(|(i, c)| {
            let usable = session.check_cheat(&c.code);
            if i == st.settings_item {
                let remove = if st.confirm_delete { ". Remove it? Press the button again." } else { "" };
                help = match &usable {
                    Ok(()) => format!("{}{remove}", c.code),
                    Err(e) => format!("{}: {e}{remove}", c.code),
                };
            }
            let name = if c.name.is_empty() { &c.code } else { &c.name };
            match usable {
                Ok(()) => {
                    let row = skin::setting_row(name, if c.on { "On" } else { "Off" }, true);
                    skin::with_kind(row, "toggle", &[], Vec::new())
                }
                Err(_) => skin::setting_row(name, "Can't be used", false),
            }
        })
        .collect();
    rows.push(skin::setting_row("Add a cheat", "", false));
    (rows, help)
}

/// Type a new cheat, coming back to the Cheats page.
fn open_typing(st: &mut State, ui: &ComponentInstance) {
    if ui.get_property("text-title").is_err() {
        toast(st, "This skin has no screen to type a cheat on".into());
        return;
    }
    start_typing(st, ui, Typing::new());
}

/// Where the caret starts on the on-screen keys: at their top left.
fn first_key(st: &State) -> usize {
    if st.places { places::first_key() } else { 0 }
}

/// The screen the skin draws: a player's name is typed on the edit screen,
/// where the skin has room for it there.
fn shown_screen(st: &State, ui: &ComponentInstance) -> Screen {
    let name = st.typing.as_ref().is_some_and(|t| t.what == Typed::Player);
    if st.screen == Screen::Typing && name && players::names_in_place(ui) { Screen::EditPlayer } else { st.screen }
}

/// Go to the typing screen.
fn start_typing(st: &mut State, ui: &ComponentInstance, typing: Typing) {
    st.typing = Some(Typing { key: first_key(st), ..typing });
    st.search_key_clicked = None;
    st.library_events.clear();
    st.back_clicked = false;
    st.screen = Screen::Typing;
    show_typing(st, ui);
}

fn show_typing(st: &State, ui: &ComponentInstance) {
    let Some(t) = &st.typing else { return };
    if t.what == Typed::Player {
        players::show_editor(st, ui);
    }
    let (title, help) = match &t.code {
        _ if t.what == Typed::Player => ("Player's name", "What to call them on this device.".to_string()),
        _ if t.what == Typed::Game => ("Find a game", "Part of its name.".to_string()),
        None => ("Cheat code", format!("{}. Join codes that belong together with +.", cheat_kinds(st))),
        Some(code) => ("Name", format!("What {code} does. Leave it empty to show the code.")),
    };
    // A kind's name starts the sentence; on a system with none, "an" does.
    let help = help.replacen("an address", if help.starts_with("an ") { "An address" } else { "an address" }, 1);
    let help = if t.error.is_empty() { help } else { t.error.clone() };
    skin::set(ui, "text-title", Value::String(title.into()));
    skin::set(ui, "text-help", Value::String(help.into()));
    skin::set(ui, "text-error", Value::Bool(!t.error.is_empty()));
    skin::set_if_changed(ui, "system-keyboard", Value::Bool(system_keyboard(st)));
    skin::set(ui, "search-key", Value::Number(t.key as f64));
    skin::set(ui, "search", Value::String(t.text.as_str().into()));
}

/// The typing screen's input: the search screen's, without results. Start,
/// Enter or Done goes from the code to the name, and then adds the cheat;
/// B goes back a step.
fn typing_input(st: &mut State, ui: &ComponentInstance, actions: &[NavAction], frame: &InputFrame, now: Instant) {
    let Some(mut t) = st.typing.take() else {
        st.screen = Screen::Settings;
        return;
    };
    let fresh = |code: &str| frame.codes.iter().any(|c| c == code) && !st.held.contains(code);
    let typing_key = frame.codes.iter().any(|c| c.starts_with("Key:"));
    let system = system_keyboard(st);
    let mut changed = false;
    for ev in std::mem::take(&mut st.library_events) {
        if let LibraryEvent::SearchEdited(text) = ev {
            t.text = if t.code.is_none() && t.what == Typed::Cheat { text.to_ascii_uppercase() } else { text };
            t.error.clear();
            changed = true;
            st.touch_last = true;
        }
    }
    // The rest of the edit screen is there to tap: the name stays as typed,
    // and the tap does what it does.
    if t.what == Typed::Player && players::names_in_place(ui) {
        st.player_events.retain(|e| *e != players::PlayerEvent::Control(0));
        if st.back_clicked || !st.player_events.is_empty() {
            skin::set(ui, "search", Value::String(st.browse.query.clone().into()));
            return players::name_typed(st, ui, Some(t.text));
        }
    }
    let mut typed = st.search_key_clicked.take();
    let mut back = std::mem::take(&mut st.back_clicked);
    for &a in actions {
        match a {
            NavAction::Up | NavAction::Down | NavAction::Left | NavAction::Right if !system => {
                t.key = if st.places { places::key_move(t.key, a).unwrap_or(t.key) } else { search_key_move(t.key, a) };
                changed = true;
            }
            NavAction::Accept if typing_key || system => typed = Some(KEY_DONE),
            NavAction::Accept => typed = Some(t.key),
            // Backspace edits the field.
            NavAction::Back if !fresh("Key:Backspace") => back = true,
            _ => {}
        }
    }
    for (button, key) in [("Pad:West", KEY_DELETE), ("Pad:North", KEY_SPACE), ("Pad:Start", KEY_DONE)] {
        if fresh(button) {
            typed = Some(key);
        }
    }
    let mut close = false;
    let finished = typed == Some(KEY_DONE) && now.saturating_duration_since(t.since) > Duration::from_millis(300);
    if t.what != Typed::Cheat && (back || finished) {
        skin::set(ui, "search", Value::String(st.browse.query.clone().into()));
        let text = finished.then_some(t.text);
        return if t.what == Typed::Game { link::query_typed(st, ui, text) } else { players::name_typed(st, ui, text) };
    }
    if back {
        match t.code.take() {
            Some(code) => t = Typing { text: code, ..Typing::new() },
            None => close = true,
        }
        changed = true;
    } else if typed == Some(KEY_DONE) {
        if finished
            && let Some(session) = &mut st.session
        {
            let text = t.text.trim().to_string();
            match &t.code {
                None => match session.check_cheat(&text) {
                    Ok(()) => t = Typing { code: Some(text), ..Typing::new() },
                    Err(e) => t.error = e,
                },
                Some(code) => match session.add_cheat(&text, code) {
                    Ok(()) => {
                        st.settings_item = session.cheats().len() - 1;
                        close = true;
                    }
                    Err(e) => t.error = e,
                },
            }
            changed = true;
        }
    } else if let Some(k) = typed {
        t.press(k);
        changed = true;
    }
    if close {
        // The library's search has its own text.
        skin::set(ui, "search", Value::String(st.browse.query.clone().into()));
        st.screen = Screen::Settings;
        show_settings(st, ui);
        return;
    }
    st.typing = Some(t);
    if changed {
        show_typing(st, ui);
    }
}

/// The games played last, the last first, as library indices: the TV home's
/// row.
fn recent_entries(st: &State) -> Vec<usize> {
    let mut played: Vec<(u64, usize)> = st
        .entries
        .iter()
        .enumerate()
        .filter_map(|(i, e)| st.played.last_played(&e.files_key()).map(|t| (t, i)))
        .collect();
    played.sort_by_key(|&(t, _)| std::cmp::Reverse(t));
    played.into_iter().take(12).map(|(_, i)| i).collect()
}

/// Put the TV home's state in the skin.
fn show_tv_home(st: &mut State, ui: &ComponentInstance) {
    let recent = recent_entries(st);
    st.tv_count = recent.len();
    st.tv_item = st.tv_item.min(recent.len().saturating_sub(1));
    // Played times are in milliseconds.
    let now = SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as u64);
    let pictures = st.pictures.get_or_insert_with(|| load_pictures(&st.paths));
    let games: Vec<Value> = recent
        .iter()
        .map(|&i| {
            let e = &st.entries[i];
            let key = e.files_key();
            let thumb = pictures.get(&key).cloned().unwrap_or_default();
            let when = st.played.last_played(&key).unwrap_or(now);
            let saved = tessera_session::storage::GameFiles { key: key.clone() }
                .last_slot(&st.paths)
                .map(|(n, t)| (n, millis(t)));
            let mut detail = tv_meta(when, saved, now);
            if !e.label.is_empty() {
                detail = format!("{} · {detail}", e.label);
            }
            skin::game(
                &e.title,
                e.system_name(),
                e.in_color(),
                thumb,
                &monogram(&e.title),
                &detail,
                st.played.is_favorite(&key),
                &played_when(Some(when), now, false),
            )
        })
        .collect();
    skin::set(ui, "tv-games", skin::model(games));
    skin::set(ui, "tv-item", Value::Number(st.tv_item as f64));
    if st.places {
        places::show_home(st, ui);
    }
}

/// A time as milliseconds since 1970, as `Played` keeps them.
fn millis(t: SystemTime) -> u64 {
    t.duration_since(SystemTime::UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as u64)
}

/// The TV home's line about a game: "Saved to slot 2 just now" when its
/// newest slot was saved since it was last started, else "Played yesterday".
/// Times in milliseconds.
fn tv_meta(played: u64, saved: Option<(u8, u64)>, now: u64) -> String {
    let when = |t: u64| ago(now.saturating_sub(t) / 1000).to_lowercase();
    match saved {
        Some((n, t)) if t >= played => {
            let ago = when(t);
            // "Saved to slot 2, 3 days ago" reads better than two numbers.
            let sep = if ago.starts_with(|c: char| c.is_ascii_digit()) {
                ", "
            } else {
                " "
            };
            format!("Saved to slot {n}{sep}{ago}")
        }
        _ => format!("Played {}", when(played)),
    }
}

/// Go to the TV home. With nothing played yet it says so, and A goes to
/// the systems; with no games at all, the library says how to add some.
/// Where Tessera opens: who's playing, if that's asked, or Home.
fn go_home(st: &mut State, ui: &ComponentInstance) {
    if players::asks(&st.players, ui) {
        players::open_picker(st, ui);
    } else {
        show_tv_home_screen(st, ui);
    }
}

fn show_tv_home_screen(st: &mut State, ui: &ComponentInstance) {
    // A skin whose home is the library has no other: it would show the TV
    // home at start and never lead back to it.
    // One with places has a Home to come to even before there are games.
    if (no_systems(st) && !st.places) || library_home(ui) {
        show_systems_screen(st, ui);
        return;
    }
    st.browse.searching = false;
    st.screen = Screen::TvHome;
    (st.home_row, st.home_item) = (0, 0);
    show_tv_home(st, ui);
}

/// Where the caret is: in the screen's content, in its tab row (the
/// systems' makers, the library's filters) or in the bar at the top (Home,
/// Systems, All games). The skin's `nav-row`.
const ROW_CONTENT: u8 = 0;
const ROW_TABS: u8 = 1;
const ROW_BAR: u8 = 2;

/// The icons at the end of the bar, after All games. The skin's `nav-icon`.
const ICON_SEARCH: u8 = 1;
const ICON_SETTINGS: u8 = 2;
const ICON_PLAYER: u8 = 3;

/// Put the caret in `row`: in the bar, on its tab.
fn set_nav_row(st: &mut State, ui: &ComponentInstance, row: u8) {
    st.nav_row = row;
    skin::set_if_changed(ui, "nav-row", Value::Number(row as f64));
    set_nav_icon(st, ui, 0);
}

fn set_nav_icon(st: &mut State, ui: &ComponentInstance, icon: u8) {
    st.nav_icon = icon;
    if has_nav_icon(ui) {
        skin::set_if_changed(ui, "nav-icon", Value::Number(icon as f64));
    }
}

/// Whether the skin draws the caret on the bar's icons.
fn has_nav_icon(ui: &ComponentInstance) -> bool {
    ui.get_property("nav-icon").is_ok()
}

/// How many of the bar's icons the caret can go to: the player's is there
/// with more than one player. None in a skin that wouldn't show the caret
/// on them, or whose home is the library (it has no bar).
fn bar_icons(st: &State, ui: &ComponentInstance) -> u8 {
    if !has_nav_icon(ui) || library_home(ui) || !has_settings(ui) {
        0
    } else if players::can_switch(st, ui) {
        ICON_PLAYER
    } else {
        ICON_SETTINGS
    }
}

/// The library of a skin whose home it is (the Library skin), as the caret
/// moves in it: its filters, beside the games or over them, and a row of
/// buttons at the top.
struct OwnLibrary {
    /// The filters are a column left of the games with Settings under them
    /// (the skin's `nav-side`), not a row over them.
    side: bool,
    /// The buttons of the top row, left to right (the skin's `nav-bar`).
    bar: Vec<String>,
}

/// `None` in a skin that has Tessera's bar, or doesn't say what it has.
fn own_library(ui: &ComponentInstance) -> Option<OwnLibrary> {
    if !library_home(ui) || !has_nav_icon(ui) {
        return None;
    }
    let bar = skin::get_strings(ui, "nav-bar");
    let side = matches!(ui.get_property("nav-side"), Ok(Value::Bool(true)));
    (!bar.is_empty()).then_some(OwnLibrary { side, bar })
}

/// The caret in an [`OwnLibrary`]: its row; in the top row the button it's
/// on, from 1, and in the side column 1 on Settings (else 0); and the filter.
#[derive(Debug, Clone, Copy, PartialEq)]
struct LibraryCaret {
    row: u8,
    icon: u8,
    filter: usize,
}

impl OwnLibrary {
    /// Where `a` takes the caret, with `filters` filters. `edge` is whether
    /// the selected game is in the first column and in the first row. `None`
    /// when `a` isn't a move between or in the rows: it's the games' or
    /// opens something.
    fn step(&self, c: LibraryCaret, filters: usize, edge: (bool, bool), a: NavAction) -> Option<LibraryCaret> {
        let to = |row, icon| Some(LibraryCaret { row, icon, ..c });
        let filter = |filter| Some(LibraryCaret { icon: 0, filter, ..c });
        let last = filters.saturating_sub(1);
        match (c.row, a) {
            (ROW_CONTENT, NavAction::Left) if self.side && edge.0 => to(ROW_TABS, 0),
            (ROW_CONTENT, NavAction::Up) if edge.1 => {
                if self.side { to(ROW_BAR, 1) } else { to(ROW_TABS, 0) }
            }
            (ROW_CONTENT, _) => None,
            (_, NavAction::Back) => to(ROW_CONTENT, 0),
            (ROW_TABS, NavAction::Up) if self.side && c.icon != 0 => to(ROW_TABS, 0),
            (ROW_TABS, NavAction::Up) if self.side => filter(c.filter.saturating_sub(1)),
            (ROW_TABS, NavAction::Down) if self.side && (c.icon != 0 || c.filter >= last) => to(ROW_TABS, 1),
            (ROW_TABS, NavAction::Down) if self.side => filter(c.filter + 1),
            (ROW_TABS, NavAction::Left) if self.side => Some(c),
            (ROW_TABS, NavAction::Right) if self.side => to(ROW_CONTENT, 0),
            (ROW_TABS, NavAction::Left) => filter(c.filter.saturating_sub(1)),
            (ROW_TABS, NavAction::Right) => filter((c.filter + 1).min(last)),
            (ROW_TABS, NavAction::Up) => to(ROW_BAR, 1),
            (ROW_TABS, NavAction::Down) => to(ROW_CONTENT, 0),
            (ROW_BAR, NavAction::Left) if c.icon <= 1 && self.side => to(ROW_TABS, 0),
            (ROW_BAR, NavAction::Left) => to(ROW_BAR, c.icon.saturating_sub(1).max(1)),
            (ROW_BAR, NavAction::Right) => to(ROW_BAR, (c.icon + 1).min(self.bar.len() as u8)),
            (ROW_BAR, NavAction::Down) if self.side => to(ROW_CONTENT, 0),
            (ROW_BAR, NavAction::Down) => to(ROW_TABS, 0),
            (ROW_BAR, NavAction::Up) => Some(c),
            _ => None,
        }
    }
}

/// What an [`OwnLibrary`] does with `a`: the bumpers step its filters from
/// anywhere, the arrows move the caret, and A opens what it's on.
/// `Some(true)` when the screen changed, `Some(false)` when it took `a`,
/// `None` when it's the games'.
fn own_library_input(
    st: &mut State,
    ui: &ComponentInstance,
    own: &OwnLibrary,
    a: NavAction,
    columns: usize,
    events: &mut Vec<LibraryEvent>,
) -> Option<bool> {
    match a {
        NavAction::PrevPage => {
            events.push(LibraryEvent::System(st.browse.prev_filter()));
            return Some(false);
        }
        NavAction::NextPage => {
            events.push(LibraryEvent::System(st.browse.next_filter()));
            return Some(false);
        }
        _ => {}
    }
    let at = LibraryCaret { row: st.nav_row, icon: st.nav_icon, filter: st.browse.filter };
    let edge = (st.selected.is_multiple_of(columns), st.selected < columns);
    if let Some(to) = own.step(at, st.browse.filters.len(), edge, a) {
        if to.row != at.row {
            set_nav_row(st, ui, to.row);
        }
        set_nav_icon(st, ui, to.icon);
        if to.filter != at.filter {
            events.push(LibraryEvent::System(to.filter));
        }
        return Some(false);
    }
    if a != NavAction::Accept || at.row == ROW_CONTENT {
        return None;
    }
    // On a filter, A goes to its games.
    let button = match (at.row, at.icon) {
        (ROW_TABS, 0) => "",
        (ROW_TABS, _) => "settings",
        (_, i) => own.bar.get((i as usize).saturating_sub(1)).map_or("", String::as_str),
    };
    match button {
        "search" => events.push(LibraryEvent::Search),
        "view" => events.push(LibraryEvent::View(other_view(st))),
        "open-file" => events.push(LibraryEvent::OpenFile),
        "settings" if has_settings(ui) => {
            open_settings(st, ui, Screen::Library);
            return Some(true);
        }
        _ => set_nav_row(st, ui, ROW_CONTENT),
    }
    Some(false)
}

/// The library view that isn't on.
fn other_view(st: &State) -> LibraryView {
    match st.config.general.library_view {
        LibraryView::Grid => LibraryView::List,
        LibraryView::List => LibraryView::Grid,
    }
}

/// Where Left or Right goes in the bar from tab `tab`, or from icon `icon`
/// if that isn't 0: along the three tabs, then the `icons` after them. It
/// stops at both ends.
fn bar_step(tab: usize, icon: u8, icons: u8, right: bool) -> (usize, u8) {
    match (right, icon) {
        (true, 0) if tab < 2 => (tab + 1, 0),
        (true, _) => (tab, (icon + 1).min(icons)),
        (false, 0) => (tab.saturating_sub(1), 0),
        (false, _) => (tab, icon - 1),
    }
}

/// The TV bar's tab the screen is under: Home, Systems (a system's games
/// too) or All games.
fn tv_tab(st: &State) -> usize {
    match st.screen {
        Screen::TvHome => 0,
        Screen::Library if st.browse.system.is_none() => 2,
        _ => 1,
    }
}

/// Go to the TV bar's tab `to`. The caret stays in the bar if it's there,
/// so Left and Right walk along it; otherwise it goes to the content.
fn tv_go(st: &mut State, ui: &ComponentInstance, to: usize) {
    let row = if st.nav_row == ROW_BAR { ROW_BAR } else { ROW_CONTENT };
    match to {
        0 => show_tv_home_screen(st, ui),
        1 => show_systems_screen(st, ui),
        _ => open_all_games(st, ui),
    }
    set_nav_row(st, ui, row);
}

/// A tab of the TV bar tapped or clicked: go there. True if one was.
fn tv_tab_clicked(st: &mut State, ui: &ComponentInstance) -> bool {
    let Some(to) = st.tv_tab_clicked.take() else {
        return false;
    };
    set_nav_row(st, ui, ROW_CONTENT);
    tv_go(st, ui, to);
    true
}

/// What the TV bar does with `a`: the bumpers step along it from anywhere
/// (LB left, RB right, as it reads); while the caret is in it, Left and
/// Right do the same and go on to the icons after the tabs, A opens the
/// icon it's on, and Down (or A on a tab) goes down to the screen (its tab
/// row if it has one). `Some(true)` when the screen changed, `Some(false)`
/// when the bar took `a`, `None` when it's the screen's.
fn tv_bar(st: &mut State, ui: &ComponentInstance, a: NavAction, has_tabs: bool) -> Option<bool> {
    let tab = tv_tab(st);
    let step = |st: &mut State, to: Option<usize>| match to {
        Some(to) if to <= 2 => {
            tv_go(st, ui, to);
            Some(true)
        }
        _ => Some(false),
    };
    match a {
        NavAction::PrevPage => step(st, tab.checked_sub(1)),
        NavAction::NextPage => step(st, Some(tab + 1)),
        _ if st.nav_row != ROW_BAR => None,
        NavAction::Left | NavAction::Right => {
            let icons = bar_icons(st, ui);
            let (to, icon) = bar_step(tab, st.nav_icon, icons, a == NavAction::Right);
            if to != tab {
                return step(st, Some(to));
            }
            set_nav_icon(st, ui, icon);
            Some(false)
        }
        // The caret stays on the icon, for when its screen closes.
        NavAction::Accept if st.nav_icon != 0 => {
            match st.nav_icon {
                ICON_SEARCH => open_search(st, ui),
                ICON_SETTINGS => open_settings(st, ui, st.screen),
                _ => {
                    players::switch_asked(st, ui, true);
                }
            }
            Some(true)
        }
        NavAction::Down | NavAction::Accept => {
            set_nav_row(st, ui, if has_tabs { ROW_TABS } else { ROW_CONTENT });
            Some(false)
        }
        NavAction::Up => Some(false),
        _ => None,
    }
}

/// What a screen's tab row does with `a` while the caret is in it: Left
/// and Right are the screen's to step the tabs (`Some(Left/Right)` back),
/// Up goes to the bar, Down or A to the content. `None` when the caret isn't in it
/// or `a` is the screen's (B, Start).
fn tv_tabs(st: &mut State, ui: &ComponentInstance, a: NavAction) -> Option<Option<bool>> {
    if st.nav_row != ROW_TABS {
        return None;
    }
    match a {
        NavAction::Left => Some(Some(false)),
        NavAction::Right => Some(Some(true)),
        NavAction::Up => {
            set_nav_row(st, ui, ROW_BAR);
            Some(None)
        }
        NavAction::Down | NavAction::Accept => {
            set_nav_row(st, ui, ROW_CONTENT);
            Some(None)
        }
        _ => None,
    }
}

/// The TV home's input: Left and Right pick a game, A plays it, Up goes to
/// the bar, LB / RB step along it to Systems and All games, Y searches,
/// Start (or Guide) opens the settings.
fn tv_home_input(
    st: &mut State,
    ui: &ComponentInstance,
    actions: &[NavAction],
    frame: &InputFrame,
    now: Instant,
) {
    poll_library(st, ui, now);
    let fresh = |code: &str| frame.codes.iter().any(|c| c == code) && !st.held.contains(code);
    let searched = std::mem::take(&mut st.library_events)
        .iter()
        .any(|e| matches!(e, LibraryEvent::Search));
    if searched || fresh("Pad:North") || fresh("Key:/") {
        open_search(st, ui);
        return;
    }
    let select = fresh("Pad:Back") || fresh("Key:V");
    if players::switch_asked(st, ui, select) {
        return;
    }
    if std::mem::take(&mut st.all_games_clicked) {
        open_all_games(st, ui);
        return;
    }
    if tv_tab_clicked(st, ui) {
        return;
    }
    let mut actions = actions.to_vec();
    match st.tv_clicked.take() {
        // Its Systems tab, from skins older than `tv-tab-clicked`.
        Some(-1) => {
            tv_go(st, ui, 1);
            return;
        }
        Some(i) if i >= 0 => {
            st.tv_item = i as usize;
            set_nav_row(st, ui, ROW_CONTENT);
            actions.insert(0, NavAction::Accept);
        }
        _ => {}
    }
    let mut moved = false;
    for a in actions {
        match tv_bar(st, ui, a, false) {
            Some(true) => return,
            Some(false) => continue,
            None => {}
        }
        match a {
            // The row is the home's only content: Up goes to the bar.
            NavAction::Up => set_nav_row(st, ui, ROW_BAR),
            NavAction::Left => st.tv_item = st.tv_item.saturating_sub(1),
            NavAction::Right => st.tv_item = (st.tv_item + 1).min(st.tv_count.saturating_sub(1)),
            NavAction::Accept => {
                if let Some(&i) = recent_entries(st).get(st.tv_item) {
                    let entry = st.entries[i].clone();
                    start_game(st, ui, link::Game::entry(&entry));
                } else {
                    show_systems_screen(st, ui);
                }
                return;
            }
            NavAction::Menu if has_settings(ui) => {
                open_settings(st, ui, Screen::TvHome);
                return;
            }
            _ => continue,
        }
        moved = true;
    }
    if moved {
        skin::set(ui, "tv-item", Value::Number(st.tv_item as f64));
    }
}

/// The systems screen's input: Left and Right pick a system, A opens it,
/// LB / RB step along the bar, LT / RT change the maker tab, Up goes to the
/// makers, X shows every game, Y searches them, O opens a file, Start the
/// settings.
fn systems_input(
    st: &mut State,
    ui: &ComponentInstance,
    actions: &[NavAction],
    frame: &InputFrame,
    now: Instant,
) {
    poll_library(st, ui, now);
    let fresh = |code: &str| frame.codes.iter().any(|c| c == code) && !st.held.contains(code);
    let mut changed = false;
    let mut moved = false;
    if let Some(i) = st.system_opened.take() {
        open_system(st, ui, i);
        return;
    }
    // The bar's Home button.
    if std::mem::take(&mut st.back_clicked) {
        show_tv_home_screen(st, ui);
        return;
    }
    if let Some(m) = st.maker_clicked.take() {
        st.maker = m;
        st.system_item = 0;
        changed = true;
    }
    if std::mem::take(&mut st.all_games_clicked) || fresh("Pad:West") || fresh("Key:F") {
        open_all_games(st, ui);
        return;
    }
    if fresh("Pad:North") || fresh("Key:/") {
        open_search(st, ui);
        return;
    }
    if fresh("Key:O") {
        st.want_file = true;
    }
    // The triggers step the makers, as the bumpers step the bar.
    let lt = fresh("Pad:LeftTrigger") || fresh("Key:[");
    let rt = fresh("Pad:RightTrigger") || fresh("Key:]");
    let select = fresh("Pad:Back") || fresh("Key:V");
    if players::switch_asked(st, ui, select) || tv_tab_clicked(st, ui) {
        return;
    }
    let tabs = st.maker_count.max(1);
    if lt {
        st.maker = (st.maker + tabs - 1) % tabs;
        st.system_item = 0;
        changed = true;
    } else if rt {
        st.maker = (st.maker + 1) % tabs;
        st.system_item = 0;
        changed = true;
    }
    for &a in actions {
        match tv_bar(st, ui, a, true) {
            Some(true) => return,
            Some(false) => continue,
            None => {}
        }
        match tv_tabs(st, ui, a) {
            Some(Some(forward)) => {
                st.maker = if forward { (st.maker + 1) % tabs } else { (st.maker + tabs - 1) % tabs };
                st.system_item = 0;
                changed = true;
                continue;
            }
            Some(None) => continue,
            None => {}
        }
        match a {
            // The systems are a row under the makers: Up goes to them.
            NavAction::Up => set_nav_row(st, ui, ROW_TABS),
            NavAction::Down => continue,
            NavAction::Left => {
                st.system_item = st.system_item.saturating_sub(1);
                moved = true;
                continue;
            }
            NavAction::Right => {
                st.system_item = (st.system_item + 1).min(st.system_count.saturating_sub(1));
                moved = true;
                continue;
            }
            NavAction::Accept if st.system_count > 0 => {
                open_system(st, ui, st.system_item);
                return;
            }
            NavAction::PrevPage => {
                st.maker = (st.maker + tabs - 1) % tabs;
                st.system_item = 0;
            }
            NavAction::NextPage => {
                st.maker = (st.maker + 1) % tabs;
                st.system_item = 0;
            }
            NavAction::Menu if has_settings(ui) => {
                open_settings(st, ui, Screen::Systems);
                return;
            }
            // The systems are a step from Home.
            NavAction::Back => {
                show_tv_home_screen(st, ui);
                return;
            }
            _ => continue,
        }
        changed = true;
    }
    if changed {
        show_systems(st, ui);
    } else if moved {
        // The same systems, another one picked.
        skin::set(ui, "system-item", Value::Number(st.system_item as f64));
    }
}

/// The skin's `Theme.form-factor`: always the TV design (2), scaled to the
/// screen, on every device. (0 desktop, 1 handheld and 3 4:3 were the
/// layouts before it.)
const TV: i32 = 2;

/// A small landscape screen near 4:3 (640 × 480, 800 × 600), where the TV
/// design takes the tighter sizes (`Theme.compact`).
fn small_four_three((w, h): (f32, f32)) -> bool {
    w >= h && w <= 800.0 && w < h * 1.45
}

/// The scale factor for a screen or window of `width` × `height` physical
/// pixels, on every device: the design's 1280×720 logical pixels scaled up
/// to fill it, so every screen looks the same on a phone, a 4K monitor or a
/// TV. A 1080p screen gets 1.5, 4K gets 3, an ultrawide 2560×1080 gets 1.5
/// (and the extra width), a 960×540 window 0.75. The OS's own scale
/// (Windows' display scale, Android's density) doesn't count. Never below
/// 0.75, where text gets too small; and a small 4:3 screen (640×480) keeps
/// 1, taking `Theme.compact`'s tighter sizes instead.
pub fn screen_scale(width: u32, height: u32) -> f32 {
    if small_four_three((width as f32, height as f32)) {
        return 1.0;
    }
    let (long, short) = (width.max(height) as f32, width.min(height) as f32);
    (long / 1280.0).min(short / 720.0).max(0.75)
}

/// Scale a desktop window's screens to it ([`screen_scale`]). The winit
/// backend takes its scale from the OS; this replaces it whenever the window
/// changes size or moves to another monitor. Android sets it through the
/// backend's scale policy instead.
fn fit_window_scale(st: &State, ui: &ComponentInstance) {
    if st.window.is_none() {
        return;
    }
    let window = ui.window();
    let size = window.size();
    if size.width == 0 || size.height == 0 {
        return;
    }
    let scale = screen_scale(size.width, size.height);
    if (window.scale_factor() - scale).abs() > 0.001 {
        window.dispatch_event(slint::platform::WindowEvent::ScaleFactorChanged { scale_factor: scale });
        window.dispatch_event(slint::platform::WindowEvent::Resized { size: size.to_logical(scale) });
    }
}

/// Keep the skin's FPS counter current while it's on and a game plays;
/// empty otherwise. `stats-detail` holds the advanced panel's lines.
fn update_stats(st: &mut State, ui: &ComponentInstance, now: Instant) {
    let mode = st.config.general.fps_counter;
    let shown = mode != FpsCounter::Off && st.screen == Screen::Playing;
    if !shown || st.session.is_none() {
        st.fps_since = None;
        skin::set_if_changed(ui, "stats", Value::String("".into()));
        skin::set_if_changed(ui, "stats-fps", Value::String("".into()));
        skin::set_if_changed(ui, "stats-speed", Value::String("".into()));
        if !skin::model_is_empty(ui, "stats-detail") {
            skin::set(ui, "stats-detail", skin::model(Vec::new()));
        }
        return;
    }
    let advanced = mode == FpsCounter::Advanced;
    if advanced && st.gpu_name.is_none() {
        st.gpu_name = Some(tessera_gpu::GpuDevice::get().ok().map(|d| {
            let info = d.adapter.get_info();
            format!("{} ({:?})", info.name, info.backend)
        }));
    }
    let Some(s) = st.session.as_ref() else {
        return;
    };
    skin::set_if_changed(ui, "fast-forward", Value::Bool(s.fast_forwarding()));
    let frames = s.frames_run();
    let pictures = s.system().game_frames();
    match st.fps_since {
        Some((t0, f0, p0)) if now.duration_since(t0) >= FPS_INTERVAL => {
            let secs = now.duration_since(t0).as_secs_f64();
            let info = s.info();
            let fb = s.framebuffer();
            let rate = st.audio.sample_rate().max(1);
            let facts = stats::Facts {
                fps: frames.saturating_sub(f0) as f64 / secs,
                game_fps: pictures.zip(p0).map(|(p, p0)| p.saturating_sub(p0) as f64 / secs),
                native: info.frame_rate,
                fast_forward: s.fast_forwarding(),
                rewinding: s.rewinding(),
                game_size: (fb.width, fb.height),
                shader: shaders::label(&shaders::preset(&st.config, info.id, Some(s.game())).0),
                audio_rate: rate,
                audio_buffered: Duration::from_secs_f64(st.audio.buffered_frames() as f64 / rate as f64),
                gpu: st.gpu_name.clone().flatten(),
            };
            let text = stats::show(&mut st.stats, &facts, advanced);
            skin::set_if_changed(ui, "stats", Value::String(text.one_line().into()));
            // The counter's parts, for a skin that lays them out itself.
            skin::set_if_changed(ui, "stats-fps", Value::String(text.fps.as_str().into()));
            skin::set_if_changed(ui, "stats-speed", Value::String(text.speed.as_str().into()));
            let lines = text
                .lines
                .iter()
                .map(|(label, value)| skin::stat_line(label, value))
                .collect();
            skin::set(ui, "stats-detail", skin::model(lines));
            st.fps_since = Some((now, frames, pictures));
        }
        Some(_) => {}
        None => {
            st.stats.reset();
            st.fps_since = Some((now, frames, pictures));
        }
    }
}

/// Show a notice of the app's own for a few seconds.
fn toast(st: &mut State, text: String) {
    st.toasts.push(Notice {
        text,
        at: Instant::now(),
    });
    st.toasts_added = true;
}

/// A notice that stays up for `time` rather than the usual few seconds:
/// for problems the user needs time to read.
fn toast_for(st: &mut State, text: String, time: Duration) {
    st.toasts.push(Notice {
        text,
        // Notices go after TOAST_TIME from `at`.
        at: Instant::now() + time.saturating_sub(TOAST_TIME),
    });
    st.toasts_added = true;
}

/// Pause the game and show the menu.
fn pause(st: &mut State, ui: &ComponentInstance, now: Instant, frame: &InputFrame) {
    if let Some(s) = st.session.as_mut()
        && s.status() != Status::Paused
    {
        s.toggle_pause();
    }
    // The button that opened the menu mustn't also act in it.
    st.nav.swallow(frame.codes.iter().map(String::as_str), now);
    st.menu_item = 0;
    st.menu_more = false;
    set_menu(st, ui);
    close_slots(st, ui);
    st.screen = Screen::Paused;
    st.clock.stop();
    st.audio.pause();
    ui.window().request_redraw();
}

/// Show what's under the pause menu's More, or the menu again.
fn show_more(st: &mut State, ui: &ComponentInstance, more: bool) {
    st.menu_more = more;
    st.menu_item = 0;
    set_menu(st, ui);
    if !more {
        st.menu_item = st.menu.iter().position(|&m| m == MenuItem::More).unwrap_or(0);
    }
}

/// The pause menu's input, and the save slots' when they're shown over it.
fn paused_input(st: &mut State, ui: &ComponentInstance, actions: &mut Vec<NavAction>, frame: &InputFrame) {
    if st.copying.is_some() {
        return copy_save::input(st, ui, actions);
    }
    if st.arranging {
        let clicked = st.arrange_clicked.take();
        let done = clicked.as_deref() == Some("done")
            || actions
                .iter()
                .any(|a| matches!(a, NavAction::Back | NavAction::Menu | NavAction::Accept));
        if done {
            set_arranging(st, ui, false);
        } else if let Some(what) = clicked {
            let size = ui.window().size().to_logical(ui.window().scale_factor());
            arrange_touch(st, &what, (size.width, size.height));
        }
        return;
    }
    if let Some(i) = st.slot_clicked.take()
        && st.slot_action.is_some()
    {
        st.slot_item = i.min(SLOT_COUNT as usize - 1);
        skin::set_number_if_changed(ui, "slot-item", st.slot_item as f64);
        actions.push(NavAction::Accept);
    }
    if let Some(action) = st.slot_action {
        let mut moved = false;
        let fresh = |code: &str| frame.codes.iter().any(|c| c == code) && !st.held.contains(code);
        if fresh("Pad:West") || fresh("Key:C") || st.copy_clicked.take().is_some() {
            return copy_save::open(st, ui);
        }
        // LB / RB, or the skin's switch, turn saving into loading and back.
        let mut switch = match st.slot_mode_clicked.take().as_deref() {
            Some("save") => Some(SlotAction::Save),
            Some("load") => Some(SlotAction::Load),
            _ => None,
        };
        if std::mem::take(&mut st.back_clicked) {
            close_slots(st, ui);
            return;
        }
        for &a in actions.iter() {
            match a {
                NavAction::Up | NavAction::Down | NavAction::Left | NavAction::Right => {
                    st.slot_item = slot_move(st, action, slot_columns(ui), a);
                    moved = true;
                }
                NavAction::PrevPage | NavAction::NextPage => {
                    switch = Some(match action {
                        SlotAction::Save => SlotAction::Load,
                        SlotAction::Load => SlotAction::Save,
                    });
                }
                NavAction::Back => {
                    close_slots(st, ui);
                    return;
                }
                NavAction::Accept => {
                    pick_slot(st, ui, action);
                    return;
                }
                _ => {}
            }
        }
        if let Some(to) = switch.filter(|&to| to != action) {
            set_slot_action(st, ui, to);
            return;
        }
        if moved {
            skin::set_number_if_changed(ui, "slot-item", st.slot_item as f64);
        }
        return;
    }

    let (mut resume, mut quit) = (false, false);
    if std::mem::take(&mut st.back_clicked) {
        actions.push(NavAction::Back);
    }
    for &a in actions.iter() {
        match a {
            NavAction::Up | NavAction::Down => {
                st.menu_item = nav::list_move(st.menu_item, st.menu.len(), a)
            }
            NavAction::Left | NavAction::Right if st.menu[st.menu_item] == MenuItem::WindowSize => {
                step_window_size(st, ui, a == NavAction::Right)
            }
            NavAction::Left | NavAction::Right if st.menu[st.menu_item] == MenuItem::Picture => {
                step_picture(st, ui, a == NavAction::Right)
            }
            NavAction::Left | NavAction::Right if st.menu[st.menu_item] == MenuItem::Disc => {
                step_disc(st, ui, a == NavAction::Right)
            }
            NavAction::Left | NavAction::Right if matches!(st.menu[st.menu_item], MenuItem::Player(_)) => {
                if let MenuItem::Player(n) = st.menu[st.menu_item] {
                    link::step_held(st, n as usize - 2, a == NavAction::Right);
                }
                set_menu(st, ui);
            }
            // B under More goes back to the menu, on More.
            NavAction::Back if st.menu_more => show_more(st, ui, false),
            NavAction::Back | NavAction::Menu => resume = true,
            NavAction::Accept => match st.menu[st.menu_item] {
                MenuItem::More => show_more(st, ui, true),
                MenuItem::Resume => resume = true,
                MenuItem::Link => {
                    link::open(st, ui);
                    return;
                }
                MenuItem::Unplug => {
                    link::unplug(st, ui);
                    return;
                }
                MenuItem::Player(n) => {
                    link::step_held(st, n as usize - 2, true);
                    set_menu(st, ui);
                }
                MenuItem::SaveState => {
                    open_slots(st, ui, SlotAction::Save);
                    return;
                }
                MenuItem::LoadState => {
                    open_slots(st, ui, SlotAction::Load);
                    return;
                }
                MenuItem::Cheats => {
                    open_settings(st, ui, Screen::Paused);
                    st.settings_sub.push((SettingsPage::Cheats, 0));
                    show_settings(st, ui);
                    return;
                }
                MenuItem::Recordings => {
                    open_settings(st, ui, Screen::Paused);
                    st.settings_sub.push((SettingsPage::Recordings, 0));
                    show_settings(st, ui);
                    return;
                }
                MenuItem::Settings => {
                    open_settings(st, ui, Screen::Paused);
                    return;
                }
                MenuItem::Keyboard => {
                    st.keyboard.shown = !st.keyboard.shown;
                    resume = true;
                }
                MenuItem::TouchControls => {
                    set_arranging(st, ui, true);
                    return;
                }
                MenuItem::WindowSize => step_window_size(st, ui, true),
                MenuItem::Picture => step_picture(st, ui, true),
                MenuItem::Disc => step_disc(st, ui, true),
                MenuItem::Fullscreen => {
                    toggle_fullscreen(st, ui);
                    set_menu(st, ui);
                }
                MenuItem::Borderless => {
                    toggle_borderless(st, ui);
                    set_menu(st, ui);
                }
                MenuItem::Reset => {
                    if let Some(s) = st.session.as_mut() {
                        s.reset();
                    }
                    resume = true;
                }
                MenuItem::Quit => quit = true,
            },
            _ => {}
        }
    }
    if quit {
        quit_game(st, ui);
    } else if resume {
        resume_game(st, ui);
    }
}

/// The window sizes on offer for a game whose screen is `native` (pixel
/// aspect applied), in physical pixels: whole multiples of it that fit
/// the monitor, leaving room for a title bar and taskbar unless the window
/// is borderless. At least 400 pixels tall, and always at least one.
fn window_presets(
    native: (u32, u32),
    monitor: Option<(u32, u32)>,
    borderless: bool,
) -> Vec<(u32, u32)> {
    let (mw, mh) = monitor.unwrap_or((u32::MAX, u32::MAX));
    let room = if borderless { 1.0 } else { 0.9 };
    let mh = (mh as f64 * room) as u32;
    // Smaller windows leave no room for the library and the menus.
    const MIN_HEIGHT: u32 = 400;
    let mut out = Vec::new();
    for n in 1..=12 {
        let size = (native.0 * n, native.1 * n);
        if size.1 < MIN_HEIGHT {
            continue;
        }
        if !out.is_empty() && (size.0 > mw || size.1 > mh || monitor.is_none() && n > 6) {
            break;
        }
        out.push(size);
    }
    out
}

/// How many times as wide as tall the game's pixels are shown, by Settings ›
/// Video › Aspect ratio.
fn shown_aspect(st: &State, s: &Session) -> f32 {
    let fb = s.framebuffer();
    let (original, now) = (s.info().pixel_aspect, s.system().pixel_aspect());
    st.config.video.aspect.of(original, now, (fb.width, fb.height))
}

/// The window sizes on offer for the game playing, if any.
fn window_sizes(st: &State, ui: &ComponentInstance) -> Vec<(u32, u32)> {
    let Some(s) = st.session.as_ref() else {
        return Vec::new();
    };
    let fb = s.framebuffer();
    let width = (fb.width as f32 * shown_aspect(st, s)).round() as u32;
    let monitor = st.window.as_ref().and_then(|w| w.monitor_size(ui.window()));
    window_presets((width, fb.height), monitor, st.config.window.borderless)
}

/// Which of the window sizes the window is at, as a multiple.
fn window_scale(st: &State, ui: &ComponentInstance) -> Option<u32> {
    let native = st.session.as_ref()?.framebuffer().height;
    if st.config.window.fullscreen {
        return None;
    }
    let size = ui.window().size();
    window_sizes(st, ui)
        .iter()
        .find(|&&s| s == (size.width, size.height))
        .map(|s| s.1 / native)
}

/// The pause menu's Picture: step the scaling, as Settings › Video does.
/// The next disc in (or the one before), wrapping around: the lid opens,
/// and closes on it a second into the game.
fn step_disc(st: &mut State, ui: &ComponentInstance, forward: bool) {
    if let Some(s) = st.session.as_mut() {
        let n = s.system().discs().len();
        if n > 1 {
            let i = (s.system().current_disc() + if forward { 1 } else { n - 1 }) % n;
            s.change_disc(i);
            set_menu(st, ui);
        }
    }
}

fn step_picture(st: &mut State, ui: &ComponentInstance, forward: bool) {
    if let Some(entry) = settings::by_key("scaling") {
        change_setting(st, ui, entry, forward);
        set_menu(st, ui);
    }
}

/// The next window size up (or down), wrapping around.
fn step_window_size(st: &mut State, ui: &ComponentInstance, up: bool) {
    let sizes = window_sizes(st, ui);
    if sizes.is_empty() {
        return;
    }
    let height = ui.window().size().height;
    let next = if up {
        sizes.iter().find(|s| s.1 > height).unwrap_or(&sizes[0])
    } else {
        sizes
            .iter()
            .rev()
            .find(|s| s.1 < height)
            .unwrap_or(&sizes[sizes.len() - 1])
    };
    if st.config.window.fullscreen {
        st.config.window.fullscreen = false;
        ui.window().set_fullscreen(false);
    }
    ui.window()
        .set_size(slint::PhysicalSize::new(next.0, next.1));
    st.config.window.size = Some([next.0, next.1]);
    save_config(st);
}

fn toggle_fullscreen(st: &mut State, ui: &ComponentInstance) {
    st.config.window.fullscreen ^= true;
    ui.window().set_fullscreen(st.config.window.fullscreen);
    save_config(st);
}

fn toggle_borderless(st: &mut State, ui: &ComponentInstance) {
    let at_chosen = window_scale(st, ui).is_some();
    st.config.window.borderless ^= true;
    // Slint sets the window's frame from the skin's `no-frame`.
    skin::set(ui, "borderless", Value::Bool(st.config.window.borderless));
    save_config(st);
    if at_chosen {
        st.hold_size_until = Some(Instant::now() + HOLD_SIZE);
    }
}

/// How long to hold the window at its chosen size after the frame changes.
const HOLD_SIZE: Duration = Duration::from_millis(500);

/// Keep the window at its chosen size while the frame comes or goes.
fn hold_window_size(st: &mut State, ui: &ComponentInstance) {
    let Some(until) = st.hold_size_until else {
        return;
    };
    let target = st
        .config
        .window
        .size
        .filter(|_| !st.config.window.fullscreen);
    match target {
        Some([width, height]) if Instant::now() < until => {
            let size = ui.window().size();
            if (size.width, size.height) != (width, height) {
                ui.window()
                    .set_size(slint::PhysicalSize::new(width, height));
            }
        }
        _ => st.hold_size_until = None,
    }
}

/// Open the window as it was left: size, border and fullscreen. Waits for
/// the first input tick, when the window exists.
fn apply_window_settings(st: &mut State, ui: &ComponentInstance) {
    if st.window_applied {
        return;
    }
    st.window_applied = true;
    if st.window.is_none() {
        return;
    }
    let settings = &st.config.window;
    if let Some([width, height]) = settings.size {
        ui.window()
            .set_size(slint::PhysicalSize::new(width, height));
    }
    skin::set(ui, "borderless", Value::Bool(settings.borderless));
    if settings.size.is_some() {
        st.hold_size_until = Some(Instant::now() + HOLD_SIZE);
    }
    if settings.fullscreen {
        ui.window().set_fullscreen(true);
    }
}

/// A tap or click on the settings screen, or the library's Settings.
#[derive(Clone, Copy, PartialEq, Debug)]
enum SettingsEvent {
    Open,
    Back,
    Page(usize),
    /// Select entry `.0`.
    Select(usize),
    /// Change entry `.0` a step forward (or back).
    Step(usize, bool),
    /// A on entry `.0`: open its choices, or change it a step forward.
    Pick(usize),
    /// Set entry `.0` to its choice `.1` (a segmented control's tap).
    Choose(usize, usize),
    /// Set range entry `.0` to `.1` (a slider's track).
    Set(usize, f64),
}

/// A page of the settings screen: settings to step through, or bindings.
#[derive(Clone, Copy, PartialEq, Debug)]
enum SettingsPage {
    Options(settings::Page),
    /// A system's own options.
    System(SystemKind),
    /// A system's controls.
    Controls(SystemKind),
    Hotkeys,
    /// Whose names the hints give a controller's buttons, as cards.
    ButtonNames,
    /// Every system, each opening its own page.
    Systems,
    /// The Tessera folder, the game folders and RetroArch's saves.
    Folders,
    /// The BIOS folders, and which files were found in them.
    Bios,
    /// Presets from libretro/slang-shaders to download.
    GetShaders,
    /// The version, license and where the source is.
    About,
    /// The game's cheats, opened from the pause menu.
    Cheats,
    /// The game's recordings, from the pause menu too.
    Recordings,
    /// Joining another Game Boy, and the second player's game.
    Link,
    LinkGames,
    /// Who plays here.
    Players,
}

fn settings_pages() -> Vec<SettingsPage> {
    let mut pages: Vec<SettingsPage> = settings::Page::ALL
        .iter()
        .map(|p| SettingsPage::Options(*p))
        .collect();
    pages.extend([
        SettingsPage::Systems,
        SettingsPage::Folders,
        SettingsPage::Bios,
        SettingsPage::Players,
        SettingsPage::Hotkeys,
        SettingsPage::ButtonNames,
        SettingsPage::About,
    ]);
    pages
}

/// What opening row `i` of the current page leads to, if it opens a page:
/// a system from Systems (its options, or its controls if it has none), Get
/// shaders at the end of a system's options.
fn settings_sub_page(st: &State, i: usize) -> Option<SettingsPage> {
    match current_page(st) {
        SettingsPage::Systems => SystemKind::ALL.get(i).map(|&k| {
            if k.settings().is_empty() {
                SettingsPage::Controls(k)
            } else {
                SettingsPage::System(k)
            }
        }),
        SettingsPage::System(_) if system_settings_page(st).is_some_and(|p| i == p.len()) => {
            Some(SettingsPage::GetShaders)
        }
        // With places the controls are a page of their own.
        SettingsPage::System(k) if st.places && system_settings_page(st).is_some_and(|p| i == p.len() + 1) => {
            Some(SettingsPage::Controls(k))
        }
        _ => None,
    }
}

/// Whether a tap on row `i` does what A does there, rather than only
/// selecting it: on rows that open or do something. Where the row has an X
/// as well, or A goes far, the first tap selects it and another acts.
fn tap_acts(st: &State, i: usize) -> bool {
    if choices::has_control(st, i) {
        return false;
    }
    let again = i == st.settings_item;
    match current_page(st) {
        _ if settings_sub_page(st, i).is_some() => true,
        SettingsPage::Cheats => i == cheats(st).len(),
        SettingsPage::Recordings => i == 0 || again,
        SettingsPage::Link => i > 0,
        SettingsPage::LinkGames => true,
        SettingsPage::Folders | SettingsPage::Bios => match folder_page_rows(st).get(i) {
            Some(
                FolderRow::AddGames
                | FolderRow::FindNow
                | FolderRow::AddBios
                | FolderRow::ImportSaves
                | FolderRow::ExportSaves,
            ) => true,
            Some(FolderRow::Leave | FolderRow::SetUp) => true,
            Some(FolderRow::FindGames | FolderRow::Tessera | FolderRow::ToGames | FolderRow::ToDevice | FolderRow::UseThere | FolderRow::Combine | FolderRow::BringLarge | FolderRow::LeaveLarge) => again,
            _ => false,
        },
        SettingsPage::GetShaders => {
            again || !matches!(shader_get_rows(st).get(i), Some(ShaderGetRow::Preset(_)))
        }
        SettingsPage::About => again,
        _ => {
            again
                && binding_page(st)
                    .is_some_and(|p| matches!(p.rows.get(i), Some(BindRow::Bind(_))))
        }
    }
}

/// The system whose page is shown, and whether it's its controls.
fn settings_system(st: &State) -> Option<(SystemKind, bool)> {
    match current_page(st) {
        SettingsPage::System(k) => Some((k, false)),
        SettingsPage::Controls(k) => Some((k, true)),
        _ => None,
    }
}

/// A system's state in the Systems list: what's changed from the defaults.
fn system_status(st: &State, kind: SystemKind) -> String {
    let id = kind.info().id;
    let mut parts = Vec::new();
    if st.config.systems.get(id).is_some_and(|s| !s.is_empty()) {
        parts.push("Options changed".to_string());
    }
    if let Some(profile) = st.config.chosen_profile(id) {
        parts.push(profile.to_string());
    }
    if parts.is_empty() {
        "Defaults".into()
    } else {
        parts.join(" · ")
    }
}

fn page_title(page: SettingsPage) -> String {
    match page {
        SettingsPage::Options(p) => p.title().into(),
        // With one system, its controls are just "Controls".
        SettingsPage::System(k) => k.label().into(),
        SettingsPage::Controls(_) if SystemKind::ALL.len() == 1 => "Controls".into(),
        SettingsPage::Controls(k) => format!("{} controls", k.label()),
        SettingsPage::Hotkeys => "Hotkeys".into(),
        SettingsPage::ButtonNames => "Button names".into(),
        SettingsPage::Systems => "Systems".into(),
        SettingsPage::Players => "Players".into(),
        SettingsPage::Folders => "Folders".into(),
        SettingsPage::Bios => "BIOS files".into(),
        SettingsPage::GetShaders => "Get shaders".into(),
        SettingsPage::About => "About".into(),
        SettingsPage::Cheats => "Cheats".into(),
        SettingsPage::Recordings => "Recordings".into(),
        SettingsPage::Link => "Link cable".into(),
        SettingsPage::LinkGames => "Their game".into(),
    }
}

/// Whether the page is one the pause menu opens by itself, not a settings
/// page.
fn from_pause_menu(st: &State) -> bool {
    matches!(st.settings_sub.first(), Some((SettingsPage::Cheats | SettingsPage::Recordings | SettingsPage::Link, _)))
}

fn current_page(st: &State) -> SettingsPage {
    if let Some(&(page, _)) = st.settings_sub.last() {
        return page;
    }
    let pages = settings_pages();
    pages[st.settings_page.min(pages.len() - 1)]
}

/// A system's own options, for all its games or for the one being played,
/// then its shader (or upscaler) and the shader's parameters.
struct SystemPage {
    id: &'static str,
    name: &'static str,
    defs: &'static [tessera_core::SettingDef],
    /// The game being played, if it's this system's.
    game: Option<String>,
    /// Its title, as the help names it.
    title: String,
    /// The shader in effect for the scope shown, and its parameters.
    shader: String,
    params: Vec<shaders::Param>,
    /// What goes in the slot of the cartridge of the game being played,
    /// if it has one.
    slot: Option<&'static str>,
}

/// What a system page's row is.
#[derive(Clone, Copy, Debug, PartialEq)]
enum SystemRow {
    /// "Applies to": every game of the system, or the one being played.
    AppliesTo,
    Option(&'static tessera_core::SettingDef),
    /// What is in the slot of the game's cartridge: always the game's own.
    Slot,
    Shader,
    Param(usize),
}

impl SystemPage {
    /// Rows before the options: "Applies to", while one of the system's
    /// games is being played.
    fn first(&self) -> usize {
        usize::from(self.game.is_some())
    }

    fn len(&self) -> usize {
        self.first() + self.defs.len() + usize::from(self.slot.is_some()) + 1 + self.params.len()
    }

    fn row(&self, row: usize) -> Option<SystemRow> {
        let Some(i) = row.checked_sub(self.first()) else {
            return Some(SystemRow::AppliesTo);
        };
        if let Some(def) = self.defs.get(i) {
            return Some(SystemRow::Option(def));
        }
        let mut i = i - self.defs.len();
        if self.slot.is_some() {
            match i.checked_sub(1) {
                Some(rest) => i = rest,
                None => return Some(SystemRow::Slot),
            }
        }
        match i {
            0 => Some(SystemRow::Shader),
            p if p - 1 < self.params.len() => Some(SystemRow::Param(p - 1)),
            _ => None,
        }
    }

    fn scope(&self, for_game: bool) -> system_page::Scope<'_> {
        match &self.game {
            Some(game) if for_game => system_page::Scope::Game {
                system: self.id,
                game,
            },
            _ => system_page::Scope::System(self.id),
        }
    }

    /// The game whose settings change, if only one's do.
    fn game_scope(&self, for_game: bool) -> Option<&str> {
        self.game.as_deref().filter(|_| for_game)
    }
}

/// A preset's parameters, read once per visit to the settings ([] when it
/// can't be read).
fn shader_params(st: &State, rel: &str) -> Vec<shaders::Param> {
    if rel.is_empty() {
        return Vec::new();
    }
    let mut cache = st.shader_params.borrow_mut();
    cache
        .entry(rel.to_string())
        .or_insert_with(|| {
            shaders::params(&st.paths.shaders.join(rel)).unwrap_or_else(|e| {
                log::warn!("shader {rel}: {e}");
                Vec::new()
            })
        })
        .clone()
}

fn system_settings_page(st: &State) -> Option<SystemPage> {
    system_settings_page_for(st, current_page(st))
}

/// [`system_settings_page`] for `page`, shown or not.
fn system_settings_page_for(st: &State, page: SettingsPage) -> Option<SystemPage> {
    let SettingsPage::System(kind) = page else {
        return None;
    };
    let info = kind.info();
    let playing = st.session.as_ref().filter(|s| s.info().id == info.id);
    let game = playing.map(|s| s.game().to_string());
    let title = playing.map(|_| st.game_title.clone()).unwrap_or_default();
    let for_game = game.as_deref().filter(|_| st.settings_for_game);
    let shader = shaders::preset(&st.config, info.id, for_game).0;
    let params = shader_params(st, &shader);
    Some(SystemPage {
        id: info.id,
        name: kind.label(),
        defs: kind.settings(),
        game,
        title,
        shader,
        params,
        slot: playing.and_then(Session::cartridge_slot),
    })
}

/// A system page's rows and the selected one's help.
fn system_rows(st: &State, page: &SystemPage) -> (Vec<Value>, String) {
    let scope = page.scope(st.settings_for_game);
    let for_game = page.game_scope(st.settings_for_game);
    let mut rows = Vec::new();
    let mut help = String::new();
    // What the help adds for a value a game sets itself, or takes from the
    // system.
    let whose = |own: bool| {
        if own {
            " Set for this game; X or Delete goes back to the setting for all games."
        } else if st.settings_for_game {
            " As for all games until you change it."
        } else {
            ""
        }
    };
    for i in 0..page.len() {
        let selected = st.settings_item == i;
        match page.row(i) {
            Some(SystemRow::AppliesTo) => {
                let applies = if st.settings_for_game {
                    "This game only"
                } else {
                    "All games"
                };
                rows.push(skin::setting_row("Applies to", applies, true));
                if selected {
                    help = format!(
                        "Whether the settings below change every {} game, or only {}.",
                        page.name, page.title
                    );
                }
            }
            Some(SystemRow::Option(def)) => {
                let (value, own) = system_page::value(&st.config, scope, def);
                rows.push(skin::setting_row(
                    def.label,
                    &system_page::label(def, &value),
                    !matches!(def.kind, tessera_core::SettingKind::Colors(_)),
                ));
                if selected {
                    help = def.description.to_string() + whose(own);
                }
            }
            Some(SystemRow::Slot) => {
                let file = page.game.as_deref().and_then(|game| st.config.slot_file(game));
                rows.push(skin::setting_row(
                    page.slot.unwrap_or_default(),
                    file.map_or("None", slot_label),
                    true,
                ));
                if selected {
                    help = format!(
                        "What is in the slot of {}'s cartridge: one of the Satellaview games in the library, or nothing. It goes in the next time the game starts.{}",
                        page.title,
                        if slot_files(st).is_empty() { " There are no Satellaview games in the library yet." } else { "" }
                    );
                }
            }
            Some(SystemRow::Shader) => {
                let own = shaders::preset(&st.config, page.id, for_game).1;
                rows.push(skin::setting_row(
                    "Shader",
                    &shaders::label(&page.shader),
                    true,
                ));
                if selected {
                    help = if st.shader_names.is_empty() {
                        "A RetroArch shader preset (.slangp) to draw the picture with. Get presets with Get more shaders (below), or put them in the shaders folder.".to_string()
                    } else {
                        "A RetroArch shader preset (.slangp) from the shaders folder to draw the picture with; it shows at once. The edge-smoothing ones (xBRZ, ScaleFX, HQ4x) smooth the pixels away; the others show them. Get more shaders (below) has more.".to_string()
                    } + whose(own);
                }
            }
            Some(SystemRow::Param(p)) => {
                let param = &page.params[p];
                let (stored, own) = shaders::param_value(&st.config, page.id, for_game, &param.id);
                let value = stored.unwrap_or(param.default);
                let label = if param.label.is_empty() {
                    &param.id
                } else {
                    &param.label
                };
                rows.push(skin::setting_row(
                    label,
                    &shaders::shown(value, param.step),
                    true,
                ));
                if selected {
                    help = format!(
                        "A setting of the shader, from {} to {} (it starts at {}).",
                        shaders::shown(param.min, param.step),
                        shaders::shown(param.max, param.step),
                        shaders::shown(param.default, param.step)
                    ) + whose(own);
                }
            }
            None => {}
        }
    }
    (rows, help)
}

/// Left, Right or A on a system page's row.
fn change_system_row(st: &mut State, page: &SystemPage, row: usize, forward: bool) {
    let for_game = page.game_scope(st.settings_for_game);
    match page.row(row) {
        Some(SystemRow::Option(def)) => {
            system_page::step(
                &mut st.config,
                page.scope(st.settings_for_game),
                def,
                forward,
            );
            system_setting_changed(st, page, def);
        }
        Some(SystemRow::Slot) => {
            if let Some(game) = &page.game {
                let files = slot_choices(st, game);
                st.config.step_slot_file(game, &files, forward);
                save_config(st);
            }
        }
        Some(SystemRow::AppliesTo) => st.settings_for_game = !st.settings_for_game,
        Some(SystemRow::Shader) => {
            let names = st.shader_names.clone();
            shaders::step_preset(&mut st.config, page.id, for_game, &names, forward);
            save_config(st);
        }
        Some(SystemRow::Param(p)) => {
            let param = &page.params[p];
            let current = shaders::param_value(&st.config, page.id, for_game, &param.id)
                .0
                .unwrap_or(param.default);
            let next = param.step(current, forward);
            shaders::set_param(&mut st.config, page.id, for_game, &param.id, next);
            save_config(st);
        }
        None => {}
    }
}

/// X on a system page's row: put it back to the system's value (for a
/// game) or the default.
fn reset_system_row(st: &mut State, page: &SystemPage, row: usize) {
    let for_game = page.game_scope(st.settings_for_game);
    match page.row(row) {
        Some(SystemRow::Option(def)) => {
            system_page::reset(&mut st.config, page.scope(st.settings_for_game), def);
            system_setting_changed(st, page, def);
        }
        Some(SystemRow::Shader) => {
            shaders::reset_preset(&mut st.config, page.id, for_game);
            save_config(st);
        }
        Some(SystemRow::Param(p)) => {
            shaders::reset_param(&mut st.config, page.id, for_game, &page.params[p].id);
            save_config(st);
        }
        Some(SystemRow::Slot) => {
            if let Some(game) = &page.game {
                st.config.empty_slot(game);
                save_config(st);
            }
        }
        Some(SystemRow::AppliesTo) | None => {}
    }
}

/// What can go in a cartridge's slot: the library's Satellaview games,
/// each file's name and where it is, in the order of their names.
fn slot_files(st: &State) -> Vec<(String, String)> {
    let mut files: Vec<(String, String)> = st
        .entries
        .iter()
        .filter(|e| e.system.is_some_and(|s| s.id == "satellaview"))
        .map(|e| (e.name.clone(), e.location.clone()))
        .collect();
    files.sort();
    files.dedup_by(|a, b| a.0 == b.0);
    files
}

/// Their names, those most likely made for `game` first.
fn slot_choices(st: &State, game: &str) -> Vec<String> {
    let mut files: Vec<String> = slot_files(st).into_iter().map(|(name, _)| name).collect();
    slot_order(&mut files, game);
    files
}

/// Put first the files most likely made for `game`: those whose names
/// begin as its name does (*Same Game - Chara Cassette* for *Same Game*),
/// the longest such beginning first. The rest keep their order.
fn slot_order(files: &mut [String], game: &str) {
    let shared = |name: &str| {
        let same = name.chars().zip(game.chars()).take_while(|(a, b)| a.eq_ignore_ascii_case(b)).count();
        // A few letters in common say nothing.
        if same >= 6 { same } else { 0 }
    };
    files.sort_by_key(|name| std::cmp::Reverse(shared(name)));
}

/// A slot's file as its player reads it: its name without the ending.
fn slot_label(name: &str) -> &str {
    name.rfind('.').filter(|&i| i > 0).map_or(name, |i| &name[..i])
}

/// Put in the slot of a game's cartridge what its player chose for it.
/// Said and gone without, if it can't be: the game starts all the same.
fn fill_slot(st: &mut State, loaded: &mut tessera_loader::Loaded, key: &str) {
    if loaded.system.slot().is_none() {
        return;
    }
    let Some(name) = st.config.slot_file(key).map(str::to_string) else {
        return;
    };
    let location = slot_files(st).into_iter().find(|(n, _)| *n == name).map(|(_, location)| location);
    let filled = location
        .context("it isn't in the library")
        .and_then(|location| st.folders.read(&location).context("reading the file"))
        .and_then(|data| Ok(tessera_loader::fill_slot(loaded.system.as_mut(), &name, data)?));
    if filled.is_ok() {
        log::info!("in the slot: {name}");
    }
    if let Err(e) = filled {
        log::warn!("the slot stays empty: {name}: {e:#}");
        toast(st, format!("Could not put {} in the slot", slot_label(&name)));
    }
}

/// Save the change, and give the game being played its new value.
fn system_setting_changed(st: &mut State, page: &SystemPage, def: &tessera_core::SettingDef) {
    save_config(st);
    if let (Some(game), Some(s)) = (&page.game, st.session.as_mut()) {
        let scope = system_page::Scope::Game {
            system: page.id,
            game,
        };
        let (value, _) = system_page::value(&st.config, scope, def);
        if let Err(e) = s.apply_setting(def.key, &value) {
            log::warn!("{}: {e}", def.key);
        }
        // It may have plugged in something with other buttons.
        rebuild_mapper(st);
    }
}

/// What a picked folder is for.
#[derive(Clone, Copy, Debug, PartialEq)]
enum FolderFor {
    Games,
    Bios,
    Tessera,
    ImportSaves,
    ExportSaves,
}

impl FolderFor {
    fn title(self) -> &'static str {
        match self {
            FolderFor::Games => "Add a game folder",
            FolderFor::Bios => "Add a BIOS folder",
            FolderFor::Tessera => "Move the Tessera folder to",
            FolderFor::ImportSaves => "Import saves from RetroArch's saves folder",
            FolderFor::ExportSaves => "Export saves for RetroArch to",
        }
    }
}

/// A game folder on the Folders page.
#[derive(Clone, Copy, Debug, PartialEq)]
enum GameFolder {
    /// Given on the command line: stays for this run.
    CommandLine(usize),
    /// In the config's `[paths] roms`.
    Config(usize),
    /// Kept by the platform (Android).
    Platform(usize),
}

/// A row of the Folders page.
#[derive(Clone, Copy, Debug, PartialEq)]
enum FolderRow {
    Games(GameFolder),
    AddGames,
    /// Look for new games now.
    FindNow,
    /// Whether Tessera looks for them by itself.
    FindGames,
    /// A firmware collection in the config's `[paths] bios`.
    Bios(usize),
    /// Tessera's own firmware folder.
    OwnBios,
    AddBios,
    /// Whether a system's firmware file (by its index) is found.
    Firmware(SystemKind, usize),
    /// Where the Tessera folder is.
    Tessera,
    /// Move it beside the games, or back to this device.
    ToGames,
    ToDevice,
    /// There's one there already: use it, combine the two, or neither.
    UseThere,
    Combine,
    /// Its games and BIOS files are large: bring them, or not.
    BringLarge,
    LeaveLarge,
    Leave,
    /// Go through setup again.
    SetUp,
    /// Bring in RetroArch's saves.
    ImportSaves,
    /// The core exported saves are for.
    ExportCore,
    /// Write Tessera's saves for RetroArch.
    ExportSaves,
}

fn folder_rows(st: &State) -> Vec<FolderRow> {
    let mut rows = vec![FolderRow::Tessera];
    if st.move_found.is_some() {
        rows.extend([FolderRow::UseThere, FolderRow::Combine, FolderRow::Leave]);
    } else if st.move_large.is_some() {
        rows.extend([FolderRow::BringLarge, FolderRow::LeaveLarge, FolderRow::Leave]);
    } else if st.moving.is_none() {
        rows.extend(place_beside(st).map(|_| FolderRow::ToGames));
        rows.extend(st.shared.portable.as_ref().map(|_| FolderRow::ToDevice));
        if st.session.is_none() {
            rows.push(FolderRow::SetUp);
        }
    }
    match &st.cli_dirs {
        Some(cli) => {
            rows.extend((0..cli.len()).map(|i| FolderRow::Games(GameFolder::CommandLine(i))));
            rows.extend(
                (0..st.config.paths.roms.len()).map(|i| FolderRow::Games(GameFolder::Config(i))),
            );
            if st.pick_folder.is_some() {
                rows.push(FolderRow::AddGames);
            }
        }
        None => {
            let platform = (0..st.folder_names.len()).filter(|i| !platform_firmware(st, *i));
            rows.extend(platform.map(|i| FolderRow::Games(GameFolder::Platform(i))));
            let roms = st.config.paths.roms.iter().enumerate().filter(|(_, p)| !is_picked(st, p, false));
            rows.extend(roms.map(|(i, _)| FolderRow::Games(GameFolder::Config(i))));
            if st.folders.can_add() {
                rows.push(FolderRow::AddGames);
            }
        }
    }
    rows.extend([FolderRow::FindNow, FolderRow::FindGames]);
    if st.pick_folder.is_some() || st.save_picker.is_some() {
        rows.extend([FolderRow::ImportSaves, FolderRow::ExportCore, FolderRow::ExportSaves]);
    }
    rows
}

/// The BIOS files page's rows: the folders, then each system's files.
fn bios_rows(st: &State) -> Vec<FolderRow> {
    let mut rows = Vec::new();
    if st.cli_dirs.is_none() {
        let platform = (0..st.folder_names.len()).filter(|i| platform_firmware(st, *i));
        rows.extend(platform.map(|i| FolderRow::Games(GameFolder::Platform(i))));
    }
    let bios = st.config.paths.bios.iter().enumerate().filter(|(_, p)| !is_picked(st, p, true));
    rows.extend(bios.map(|(i, _)| FolderRow::Bios(i)));
    rows.push(FolderRow::OwnBios);
    if st.pick_folder.is_some() || st.folders.can_add_firmware() {
        rows.push(FolderRow::AddBios);
    }
    for kind in SystemKind::ALL {
        rows.extend((0..kind.bios_files().len()).map(|i| FolderRow::Firmware(kind, i)));
    }
    rows
}

/// What decides which folders firmware is looked for in: the config's BIOS
/// and game folders, and Tessera's own.
type BiosPlaces = (Vec<PathBuf>, Vec<PathBuf>, PathBuf, bool);

/// Where a system's firmware file is. The folders are only gone through again
/// when others are used, or the page is opened again (`bios_seen` is emptied):
/// they can be large, and on a network.
fn firmware_place(st: &State, kind: SystemKind, bios: &'static tessera_core::BiosFile) -> Option<String> {
    let (config, paths) = (&st.config, &st.paths);
    let places = (config.paths.bios.clone(), config.paths.roms.clone(), paths.bios.clone(), paths.bios_listed);
    let mut seen = st.bios_seen.borrow_mut();
    if seen.as_ref().is_none_or(|(of, _)| *of != places) {
        *seen = Some((places, tessera_session::BiosFolders::new(config, paths)));
    }
    let (_, folders) = seen.as_ref()?;
    tessera_session::find_firmware(bios, kind.info().id, folders, paths)
}

/// Whether the Folders or BIOS files page is shown.
fn on_folder_page(st: &State) -> bool {
    matches!(current_page(st), SettingsPage::Folders | SettingsPage::Bios)
}

/// The rows of whichever of them it is.
fn folder_page_rows(st: &State) -> Vec<FolderRow> {
    if current_page(st) == SettingsPage::Bios { bios_rows(st) } else { folder_rows(st) }
}

/// What A does on a row of theirs, "" for nothing, and whether X removes it.
fn folder_row_action(st: &State, row: FolderRow) -> (&'static str, bool) {
    match row {
        FolderRow::Games(g) => ("", !matches!(g, GameFolder::CommandLine(_))),
        FolderRow::Bios(_) => ("", true),
        FolderRow::OwnBios => ("", false),
        FolderRow::Firmware(kind, i) => {
            let starts = st.session.is_none() && kind.starts_alone() && tessera_loader::firmware_alone(kind, i).is_some();
            let found = starts && firmware_place(st, kind, &kind.bios_files()[i]).is_some();
            (if found { "Start" } else { "" }, false)
        }
        FolderRow::Tessera if st.session.is_some() || st.moving.is_some() => ("", false),
        FolderRow::FindNow if st.scan.is_some() => ("", false),
        FolderRow::Tessera | FolderRow::ExportCore | FolderRow::FindGames => ("Change", false),
        FolderRow::AddGames | FolderRow::AddBios => ("Add", false),
        _ => ("Choose", false),
    }
}

/// The heading over each row of the page that starts a group, "" on the
/// others. As many as there are rows, or none on a page without groups.
///
/// `folders` is [`folder_page_rows`], which asks the system about the
/// folders: too slow on Android to read again for each row.
fn settings_headings(st: &State, folders: &[FolderRow]) -> Vec<String> {
    let page = current_page(st);
    let group = |i: usize| -> &'static str {
        match page {
            SettingsPage::Folders | SettingsPage::Bios => match folders.get(i) {
                Some(FolderRow::Firmware(kind, _)) => kind.label(),
                Some(FolderRow::Games(GameFolder::Platform(i))) if platform_firmware(st, *i) => "BIOS folders",
                Some(FolderRow::Bios(_) | FolderRow::OwnBios | FolderRow::AddBios) => "BIOS folders",
                Some(FolderRow::Games(_) | FolderRow::AddGames | FolderRow::FindNow | FolderRow::FindGames) => "Game folders",
                Some(FolderRow::ImportSaves | FolderRow::ExportCore | FolderRow::ExportSaves) => "RetroArch",
                _ => "Saves and settings",
            },
            SettingsPage::Options(_) => settings_entries(st).get(i).map_or("", |e| settings::group(e.key)),
            SettingsPage::Hotkeys => binding_page(st).map_or("", |p| match &p.rows[i] {
                BindRow::Bind(row) => bindings::hotkey_group(row.action),
                _ => "",
            }),
            SettingsPage::System(_) => system_settings_page(st).map_or("", |p| match p.row(i) {
                Some(SystemRow::Shader | SystemRow::Param(_)) => "Shader",
                None if i == p.len() => "Shader",
                None => "Buttons",
                _ => "",
            }),
            _ => "",
        }
    };
    let len = if folders.is_empty() { settings_rows_len(st) } else { folders.len() };
    let groups: Vec<_> = (0..len).map(group).collect();
    first_of_each(&groups)
}

/// `groups` with only the first of each run left.
fn first_of_each(groups: &[&str]) -> Vec<String> {
    let new = |i: usize| i == 0 || groups[i] != groups[i - 1];
    groups.iter().enumerate().map(|(i, g)| if new(i) { g.to_string() } else { String::new() }).collect()
}

/// A folder's own name, and where it is.
fn name_and_place(path: &Path) -> (String, String) {
    let shown = shown_path(path);
    let shown = Path::new(&shown);
    match (shown.file_name(), shown.parent().filter(|p| !p.as_os_str().is_empty())) {
        (Some(name), Some(parent)) => (name.to_string_lossy().into_owned(), short_path(parent, 32)),
        _ => (shown.display().to_string(), "Folder".into()),
    }
}

/// A row of the Get shaders page, which shows a folder of the catalog:
/// the way back up, its folders (with how many presets are in each), and
/// its presets.
#[derive(Clone, PartialEq, Debug)]
enum ShaderGetRow {
    Up,
    Folder(String, usize),
    Preset(usize),
}

fn shader_get_rows(st: &State) -> Vec<ShaderGetRow> {
    let listing = st.shader_catalog.listing(&st.shader_folder);
    let mut rows = Vec::new();
    if !st.shader_folder.is_empty() {
        rows.push(ShaderGetRow::Up);
    }
    rows.extend(
        listing
            .folders
            .into_iter()
            .map(|(dir, n)| ShaderGetRow::Folder(dir, n)),
    );
    rows.extend(listing.presets.into_iter().map(ShaderGetRow::Preset));
    rows
}

/// A Get shaders row's label, value and help.
fn shader_get_row_shown(st: &State, row: &ShaderGetRow) -> (String, String, String) {
    use shader_get::State as Get;
    match *row {
        ShaderGetRow::Up => {
            let parent = st.shader_folder.rsplit_once('/').map_or("", |(p, _)| p);
            let to = if parent.is_empty() {
                "the top".to_string()
            } else {
                parent.to_string()
            };
            (
                "‹ Up".to_string(),
                String::new(),
                format!("In {}. A (or B) goes back to {to}.", st.shader_folder),
            )
        }
        ShaderGetRow::Folder(ref dir, n) => {
            let presets = if n == 1 {
                "1 preset".to_string()
            } else {
                format!("{n} presets")
            };
            let name = dir.rsplit('/').next().unwrap_or(dir);
            let help = if st.shader_folder.is_empty() {
                format!(
                    "RetroArch shader presets from libretro/slang-shaders that Tessera can run, by folder. A opens {name}."
                )
            } else {
                format!("In {}. A opens {name}.", st.shader_folder)
            };
            (format!("{name}/"), presets, help)
        }
        ShaderGetRow::Preset(e) => {
            let entry = &st.shader_catalog.entries[e];
            let installed = st.shader_names.iter().any(|n| n == entry.path);
            let passes = if entry.passes == 1 {
                "1 pass".to_string()
            } else {
                format!("{} passes", entry.passes)
            };
            let mut details = format!("{passes} · {}.", shader_get::size(entry.bytes));
            if entry.heavy() {
                details += " Heavy: this many passes may run slowly on handhelds.";
            }
            let (value, help) = match st.shader_downloads.state(entry.path) {
                Some(Get::Getting) => (
                    "Getting…".to_string(),
                    format!("{details} Downloading it and the files it needs…"),
                ),
                Some(Get::Failed(e)) if !installed => (
                    "Failed".to_string(),
                    format!("Couldn't get it: {e}. A tries again."),
                ),
                _ if installed => (
                    "Installed".to_string(),
                    format!(
                        "{details} It's in the shaders folder: choose it in a system's Shader setting. A gets it again."
                    ),
                ),
                _ => (
                    if entry.heavy() { "Get · heavy" } else { "Get" }.to_string(),
                    format!(
                        "{details} A downloads it and the files it needs into the shaders folder, to choose in a system's Shader setting."
                    ),
                ),
            };
            (entry.name().to_string(), value, help)
        }
    }
}

/// A on a Get shaders row: go up, open a folder, or download a preset.
fn change_shader_get_row(st: &mut State, row: ShaderGetRow) {
    match row {
        ShaderGetRow::Up => shader_get_up(st),
        ShaderGetRow::Folder(dir, _) => {
            st.shader_folder = dir;
            // On the first thing in it, past Up.
            st.settings_item = 1;
        }
        ShaderGetRow::Preset(e) => {
            let path = st.shader_catalog.entries[e].path;
            st.shader_downloads.start(path, st.paths.shaders.clone());
        }
    }
}

/// Back from a folder of the Get shaders page to the one it's in, on the
/// folder just left.
fn shader_get_up(st: &mut State) {
    let left = std::mem::take(&mut st.shader_folder);
    st.shader_folder = left.rsplit_once('/').map_or("", |(p, _)| p).to_string();
    st.settings_item = shader_get_rows(st)
        .iter()
        .position(|r| matches!(r, ShaderGetRow::Folder(d, _) if *d == left))
        .unwrap_or(0);
}

/// Downloads that finished: say so, and add their presets to the list.
fn shader_downloads_finished(st: &mut State, ui: &ComponentInstance) {
    let finished = st.shader_downloads.finished();
    if finished.is_empty() {
        return;
    }
    for (preset, result) in finished {
        let name = preset
            .rsplit('/')
            .next()
            .unwrap_or(&preset)
            .trim_end_matches(".slangp");
        match result {
            Ok(bytes) => {
                log::info!("shaders: got {preset} ({})", shader_get::size(bytes));
                toast(st, format!("Got {name}"));
            }
            Err(e) => {
                log::warn!("shaders: cannot get {preset}: {e}");
                toast(st, format!("Couldn't get {name}"));
            }
        }
    }
    st.shader_names = shaders::find(&st.paths.shaders);
    if st.screen == Screen::Settings {
        show_settings(st, ui);
    }
}

/// A path to show in `max` characters: its end, which says the most.
fn short_path(path: &Path, max: usize) -> String {
    let s = path.display().to_string();
    let n = s.chars().count();
    if n <= max {
        s
    } else {
        let tail: String = s.chars().skip(n + 1 - max).collect();
        format!("…{tail}")
    }
}

/// Whether the platform's folder `i` holds firmware, not games.
fn platform_firmware(st: &State, i: usize) -> bool {
    st.folder_firmware.get(i).copied().unwrap_or(false)
}

/// A Folders row's label, value and help.
fn folder_row_shown(st: &State, row: FolderRow, selected: bool) -> (String, String, String) {
    let confirm = selected && st.confirm_delete;
    let removable = |full: String, what: &str| {
        if confirm {
            format!("{full}. Press X again to remove it.")
        } else {
            format!("{full}. X or Delete removes it ({what} stay where they are).")
        }
    };
    match row {
        FolderRow::Games(g) => {
            let ((label, value), help) = match g {
                GameFolder::CommandLine(i) => {
                    let p = &st.cli_dirs.as_deref().unwrap_or_default()[i];
                    (
                        name_and_place(p),
                        format!("{}. Given when Tessera started.", p.display()),
                    )
                }
                GameFolder::Config(i) => {
                    let p = &st.config.paths.roms[i];
                    (name_and_place(p), removable(shown_path(p), "the games"))
                }
                GameFolder::Platform(i) if platform_firmware(st, i) => {
                    let name = st.folder_names[i].clone();
                    let (label, place) = name_and_place(Path::new(&name));
                    let help = removable(format!("{name}. Firmware is found by name, here and two levels of folders inside"), "the files");
                    return (label, place, help);
                }
                GameFolder::Platform(i) => {
                    let name = st.folder_names[i].clone();
                    (name_and_place(Path::new(&name)), removable(name, "the games"))
                }
            };
            (label, value, help)
        }
        FolderRow::AddGames => (
            "Add a game folder".into(),
            String::new(),
            "Pick a folder with games in it. Folders inside it are searched too, and firmware is found in one called bios.".into(),
        ),
        FolderRow::FindNow => (
            "Look for games now".into(),
            if st.scan.is_some() { "Looking…" } else { "" }.into(),
            "Look through the game folders for games that are new, changed or gone.".into(),
        ),
        FolderRow::FindGames => (
            "Look for new games".into(),
            FIND_GAMES[usize::from(!st.config.general.find_games)].into(),
            "At start, and when your folders change. A slow card or network folder may do better with Only when I ask. Folders you add are looked through either way.".into(),
        ),
        FolderRow::Bios(i) => {
            let p = &st.config.paths.bios[i];
            let (label, value) = name_and_place(p);
            (label, value, removable(shown_path(p), "the files"))
        }
        FolderRow::OwnBios => {
            let how = if st.window.is_some() || st.folders.can_add_firmware() {
                "Put firmware files here, or add a folder where you keep them."
            } else {
                "Put firmware files here with a file manager or adb."
            };
            (
                "Tessera's own BIOS folder".into(),
                "This device".into(),
                format!(
                    "{}. {how}",
                    st.paths.bios.display().to_string().replace("/storage/emulated/0/", "Internal storage/")
                ),
            )
        }
        FolderRow::AddBios if st.folders.can_add_firmware() => (
            "Add a BIOS folder".into(),
            String::new(),
            "Pick the folder you keep firmware in. It's used where it is: files are found by name, in it and two levels of folders inside.".into(),
        ),
        FolderRow::AddBios => (
            "Add a BIOS folder".into(),
            String::new(),
            "Use a firmware collection where it is: files are found by name, in it and two levels of folders inside.".into(),
        ),
        FolderRow::Firmware(kind, i) => {
            let bios = &kind.bios_files()[i];
            let found = firmware_place(st, kind, bios);
            let value = match (&found, bios.required) {
                (Some(_), _) => "Found",
                (None, true) => "Missing",
                (None, false) => "Optional",
            };
            let help = match &found {
                Some(p) if kind.starts_alone() => format!("{} Found at {p}. Press A to start it with no disc.", bios.description),
                Some(p) => format!("{} Found at {p}.", bios.description),
                None => format!(
                    "{} Put {} in a BIOS folder.",
                    bios.description, bios.file_name
                ),
            };
            (
                bios.file_name.to_string(),
                value.into(),
                help,
            )
        }
        FolderRow::Tessera => {
            let dir = st.shared.folder();
            let away = folder_away(st);
            let mut help = match (&st.shared.portable, st.folders.storage()) {
                _ if st.moving.is_some() => "Moving. Games can be played again when it's done.".to_string(),
                _ if away => format!("{} can't be reached: saves and settings go on this device until it's back.", shown_path(&dir)),
                (Some(_), _) => format!("Saves, settings, players and shaders are in {}, and go where it goes.", shown_path(&dir)),
                (None, library::StorageAccess::No) => "Saves, settings, players and shaders are on this device. Moving them to a card needs Android 11 or later.".into(),
                (None, _) if st.pick_folder.is_none() && place_beside(st).is_none() => "Saves, settings, players and shaders are on this device. With a game folder called ROMs on a card, they can go beside it.".into(),
                (None, _) if st.pick_folder.is_none() => "Saves, settings, players and shaders are on this device.".into(),
                (None, _) => format!("Saves, settings, players and shaders are in {}.", shown_path(&dir)),
            };
            if st.session.is_some() {
                help += " Quit the game to move it.";
            } else if st.pick_folder.is_some() && st.moving.is_none() {
                help += " A or Enter picks another place for it: a card, a drive or a share.";
            } else if st.moving.is_none() {
                help += " Choose it to pick another place.";
            }
            let value = if st.moving.is_some() {
                "Moving…".into()
            } else if away {
                "Not found".into()
            } else if st.shared.portable.is_none() {
                "This device".into()
            } else {
                short_path(Path::new(&shown_path(&dir)), 24)
            };
            ("Tessera folder".into(), value, help)
        }
        FolderRow::ToGames => {
            let place = place_beside(st).map(|p| shown_path(&p)).unwrap_or_default();
            let ask = if st.folders.storage() == library::StorageAccess::Ask { " Android asks to allow access to all files first." } else { "" };
            ("Move it beside your games".into(), String::new(), format!("Moves it to {place}, so it goes with the games to another device.{ask}"))
        }
        FolderRow::ToDevice if folder_away(st) => ("Keep it on this device".into(), String::new(), "Stops looking for the folder, and leaves it as it is.".into()),
        FolderRow::ToDevice => ("Move it to this device".into(), String::new(), format!("Moves it from {} back to this device.", shown_path(&st.shared.folder()))),
        FolderRow::UseThere => {
            let place = found_place(st);
            ("Use the one there".into(), String::new(), format!("There's a Tessera folder with saves {place}. Uses it as it is, and leaves the one you have now where it is."))
        }
        FolderRow::Combine => (
            "Combine them".into(),
            String::new(),
            format!("Moves yours to the one {place}. Where both have a file the newer is used, and the other is kept as .bak.", place = found_place(st)),
        ),
        FolderRow::BringLarge => {
            let size = st.move_large.as_ref().map_or(0, |(_, n)| *n);
            let size = if size >= 1_000_000_000 { format!("{:.1} GB", size as f64 / 1e9) } else { format!("{} MB", size.div_ceil(1_000_000)) };
            ("Bring its games and BIOS files".into(), size, "They're in the Tessera folder too. Copying them can take a while.".into())
        }
        FolderRow::LeaveLarge => ("Leave its games and BIOS files".into(), String::new(), "Moves the rest. Tessera goes on using them where they are.".into()),
        FolderRow::SetUp => ("Go through setup".into(), String::new(), "Asks where your Tessera folder, games and BIOS files are, as at the first start.".into()),
        FolderRow::Leave => ("Don't move it".into(), String::new(), "Everything stays as it is.".into()),
        FolderRow::ImportSaves => {
            let help = if st.session.is_some() {
                "Quit the game first: a save it uses could be replaced.".to_string()
            } else {
                match &st.transfer_result {
                    Some((SaveDirection::Import, result)) => result.clone(),
                    _ => "Pick RetroArch's saves folder, or one core's folder in it. Saves for games in the library come in; a newer Tessera save is kept, and one replaced is kept as .sav.bak.".into(),
                }
            };
            ("Import saves from RetroArch".into(), transfer_value(st, SaveDirection::Import), help)
        }
        FolderRow::ExportCore => (
            "RetroArch core".into(),
            st.export_core.into(),
            "The core Export writes saves for. Game Boy cores each keep a game's clock their own way, so pick the one you play with.".into(),
        ),
        FolderRow::ExportSaves => {
            let core = st.export_core;
            let help = match &st.transfer_result {
                Some((SaveDirection::Export, result)) => result.clone(),
                _ => format!("Pick the folder RetroArch keeps {core}'s saves in (saves/{core}). Each save is written there as <game>.srm, with .rtc for a clock."),
            };
            ("Export saves for RetroArch".into(), transfer_value(st, SaveDirection::Export), help)
        }
    }
}

/// A path as people know it on Android; elsewhere as it is.
fn shown_path(path: &Path) -> String {
    let path = path.display().to_string();
    if let Some(rest) = path.strip_prefix("/storage/emulated/0/") {
        return format!("Internal storage/{rest}");
    }
    match path.strip_prefix("/storage/").and_then(|p| p.split_once('/')) {
        Some((_, rest)) if cfg!(target_os = "android") => format!("SD card/{rest}"),
        _ => path,
    }
}

/// Importing saves from, or exporting them for, RetroArch.
#[derive(Clone, Copy, Debug, PartialEq)]
enum SaveDirection {
    Import,
    Export,
}

impl SaveDirection {
    fn verb(self) -> &'static str {
        match self {
            SaveDirection::Import => "Imported",
            SaveDirection::Export => "Exported",
        }
    }
}

/// A RetroArch row's value: whether it's working.
fn transfer_value(st: &State, dir: SaveDirection) -> String {
    match &st.transfer {
        Some((d, _)) if *d == dir => "Working…".into(),
        _ => String::new(),
    }
}

/// Step the core the export row writes saves for.
fn step_export_core(st: &mut State, forward: bool) {
    let cores = Core::names();
    let n = cores.len();
    let i = cores.iter().position(|c| *c == st.export_core).unwrap_or(0);
    st.export_core = cores[if forward { (i + 1) % n } else { (i + n - 1) % n }];
    if matches!(&st.transfer_result, Some((SaveDirection::Export, _))) {
        st.transfer_result = None;
    }
}

/// A on a RetroArch row: ask for the folder, with the system's dialog or
/// (Android) its picker.
fn ask_save_folder(st: &mut State, dir: SaveDirection) {
    if st.transfer.is_some() {
        toast(st, "Still moving saves".into());
    } else if st.moving.is_some() {
        toast(st, MOVING.into());
    } else if dir == SaveDirection::Import && st.session.is_some() {
        toast(st, "Quit the game first: a save it uses could be replaced".into());
    } else if st.pick_folder.is_some() {
        st.want_folder = Some(match dir {
            SaveDirection::Import => FolderFor::ImportSaves,
            SaveDirection::Export => FolderFor::ExportSaves,
        });
    } else if let Some(picker) = &st.save_picker {
        picker.ask(true);
        st.awaiting_save_folder = Some(dir);
    }
}

/// Import or export on a thread of its own: it reads games, and on
/// Android every file goes through the system's storage.
fn start_transfer(st: &mut State, dir: SaveDirection, folder: Box<dyn save_transfer::SaveFolder>) {
    log::info!("saves: {dir:?} with {}", folder.name());
    let (tx, rx) = std::sync::mpsc::channel();
    let folders = st.folders.clone();
    let paths = st.paths.clone();
    let opts = save_transfer::Options {
        core: (dir == SaveDirection::Export).then_some(st.export_core),
        ..Default::default()
    };
    let spawned = std::thread::Builder::new().name("saves".into()).spawn(move || {
        let now = SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs());
        let result = match dir {
            SaveDirection::Import => save_transfer::import(&*folders, &paths, &*folder, &opts, now),
            SaveDirection::Export => save_transfer::export(&*folders, &paths, &*folder, &opts, now),
        };
        let _ = tx.send(result.map_err(|e| format!("{e:#}")));
    });
    match spawned {
        Ok(_) => {
            st.transfer = Some((dir, rx));
            st.transfer_result = None;
        }
        Err(e) => toast(st, format!("Couldn't move saves: {e}")),
    }
}

/// A saves folder the platform's picker gave, and an import or export
/// that finished: the toast says what it did, the row's help the details.
fn poll_save_transfer(st: &mut State, ui: &ComponentInstance) {
    let mut changed = poll_move(st, ui) | poll_folder(st, ui);
    if st.awaiting_storage {
        if st.screen != Screen::Settings || current_page(st) != SettingsPage::Folders {
            // Not much later, when it would come as a surprise.
            st.awaiting_storage = false;
        } else if st.folders.storage() == library::StorageAccess::Granted {
            st.awaiting_storage = false;
            change_folder_row(st, ui, FolderRow::ToGames);
            changed = true;
        }
    }
    if st.awaiting_folder
        && let Some(folder) = st.save_picker.as_ref().and_then(|p| p.picked())
    {
        st.awaiting_folder = false;
        match folder.path() {
            Some(path) if st.screen == Screen::Setup => folder_picked(st, ui, FolderFor::Tessera, path),
            Some(_) => {}
            None => toast(st, format!("Tessera can't keep files in {}", folder.name())),
        }
    }
    if let Some(dir) = st.awaiting_save_folder
        && let Some(folder) = st.save_picker.as_ref().and_then(|p| p.picked())
    {
        st.awaiting_save_folder = None;
        start_transfer(st, dir, folder);
        changed = true;
    }
    if let Some((dir, rx)) = &st.transfer {
        let dir = *dir;
        match rx.try_recv() {
            Ok(result) => {
                st.transfer = None;
                let text = match result {
                    Ok(report) => {
                        for line in &report.lines {
                            log::info!("saves: {line}");
                        }
                        let summary = report.summary(dir.verb());
                        toast(st, summary.clone());
                        match report.lines.iter().find(|l| l.starts_with("skipped") || l.starts_with("kept") || l.starts_with("no ")) {
                            Some(first) => format!("{summary}. First: {first}."),
                            None => format!("{summary}."),
                        }
                    }
                    Err(e) => {
                        toast(st, format!("Couldn't move saves: {e}"));
                        e
                    }
                };
                st.transfer_result = Some((dir, text));
                changed = true;
            }
            Err(std::sync::mpsc::TryRecvError::Empty) => {}
            Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                st.transfer = None;
                changed = true;
            }
        }
    }
    if changed && st.screen == Screen::Settings && current_page(st) == SettingsPage::Folders {
        show_settings(st, ui);
    }
}

/// Whether the player can add a game folder from inside Tessera: Android's
/// folder picker, or the desktop's open dialog.
fn can_add_game_folder(st: &State) -> bool {
    st.folders.can_add() || st.cli_dirs.is_some() && st.pick_folder.is_some()
}

/// A or a click on a Folders row.
fn change_folder_row(st: &mut State, ui: &ComponentInstance, row: FolderRow) {
    st.confirm_delete = false;
    match row {
        FolderRow::ToGames if st.folders.storage() == library::StorageAccess::Ask => {
            log::info!("saves: asking for access to all files");
            st.awaiting_storage = true;
            st.folders.ask_storage();
        }
        FolderRow::ToGames => {
            if let Some(dir) = place_beside(st) {
                move_folder(st, ui, At::Folder(dir));
            }
        }
        FolderRow::ToDevice => move_folder(st, ui, At::Device),
        // Something may have started since it was asked.
        FolderRow::UseThere | FolderRow::Combine | FolderRow::BringLarge | FolderRow::LeaveLarge if !can_move_folder(st) => {}
        FolderRow::UseThere => {
            if let Some(at) = st.move_found.take() {
                let to = tessera_folder::paths(&st.device_paths, &PathSettings::default(), &at);
                tessera_folder::switch(&st.shared, &to);
                use_folder(st, ui, to);
                toast(st, "Using the Tessera folder there".into());
            }
        }
        FolderRow::Combine => {
            if let Some(at) = st.move_found.take() {
                ask_large(st, at);
            }
        }
        FolderRow::BringLarge | FolderRow::LeaveLarge => {
            if let Some((at, _)) = st.move_large.take() {
                start_move(st, &at, row == FolderRow::BringLarge);
            }
        }
        FolderRow::Leave => (st.move_found, st.move_large) = (None, None),
        FolderRow::SetUp if can_move_folder(st) => setup::open(st, ui, true),
        FolderRow::AddGames if st.cli_dirs.is_some() => st.want_folder = Some(FolderFor::Games),
        FolderRow::AddGames => {
            log::info!("asking for a game folder");
            st.folders.add_folder();
        }
        FolderRow::AddBios if st.folders.can_add_firmware() => {
            log::info!("asking for a BIOS folder");
            st.folders.add_firmware_folder();
        }
        FolderRow::AddBios => st.want_folder = Some(FolderFor::Bios),
        FolderRow::Tessera if st.pick_folder.is_some() && can_move_folder(st) => st.want_folder = Some(FolderFor::Tessera),
        // Setup's first page has the places there are.
        FolderRow::Tessera if can_move_folder(st) => setup::open(st, ui, true),
        FolderRow::ImportSaves => ask_save_folder(st, SaveDirection::Import),
        FolderRow::ExportSaves => ask_save_folder(st, SaveDirection::Export),
        FolderRow::FindNow if st.scan.is_none() => {
            rebuild_game_folders(st);
            st.scan_asked = true;
        }
        FolderRow::FindGames => switch_find_games(st),
        FolderRow::ExportCore => step_export_core(st, true),
        // Firmware that does something by itself starts, with no game.
        FolderRow::Firmware(kind, i) if kind.starts_alone() => {
            let found = firmware_place(st, kind, &kind.bios_files()[i]).is_some();
            match tessera_loader::firmware_alone(kind, i) {
                Some(_) if st.session.is_some() => toast(st, "Quit the game first".into()),
                Some(alone) if found => {
                    let game = link::Game { name: alone.file.name, title: alone.title, system: kind.label().to_string(), from: link::GameFrom::Firmware(kind, i) };
                    start_game(st, ui, game);
                }
                _ => {}
            }
        }
        _ => {}
    }
}

/// X on a Folders row: remove a folder (asking twice), or move the game
/// data back to the usual folder.
fn reset_folder_row(st: &mut State, ui: &ComponentInstance, row: FolderRow) {
    let removing = matches!(
        row,
        FolderRow::Games(GameFolder::Config(_) | GameFolder::Platform(_)) | FolderRow::Bios(_)
    );
    if removing && !std::mem::take(&mut st.confirm_delete) {
        st.confirm_delete = true;
        return;
    }
    match row {
        FolderRow::Games(GameFolder::Config(i)) => {
            let gone = st.config.paths.roms.remove(i);
            save_config(st);
            rebuild_game_folders(st);
            toast(st, format!("Removed {}", gone.display()));
        }
        FolderRow::Games(GameFolder::Platform(i)) => {
            let name = st.folder_names.get(i).cloned().unwrap_or_default();
            let before = std::mem::take(&mut st.folder_paths);
            st.folders.remove(i);
            note_folders(st);
            // The settings have it too ([`keep_picked`]).
            for (gone, firmware) in before.iter().filter(|p| !st.folder_paths.contains(p)) {
                let list = if *firmware { &mut st.config.paths.bios } else { &mut st.config.paths.roms };
                list.retain(|p| p != gone);
            }
            save_config(st);
            toast(st, format!("Removed {name}"));
        }
        FolderRow::Bios(i) => {
            let gone = st.config.paths.bios.remove(i);
            save_config(st);
            bios_changed(st);
            toast(st, format!("Removed {}", gone.display()));
        }
        FolderRow::Tessera if st.shared.portable.is_some() && st.moving.is_none() => move_folder(st, ui, At::Device),
        _ => {}
    }
}

/// The folder the user picked, for what they picked it for.
fn folder_picked(st: &mut State, ui: &ComponentInstance, what: FolderFor, path: PathBuf) {
    log::info!("{}: {}", what.title(), path.display());
    match what {
        FolderFor::Games => {
            if !st.config.paths.roms.contains(&path) {
                st.config.paths.roms.push(path.clone());
                save_config(st);
                rebuild_game_folders(st);
                use_saves_beside(st, ui);
            }
            toast(st, format!("Added {}", short_path(Path::new(&shown_path(&path)), 48)));
        }
        FolderFor::Bios => {
            if !st.config.paths.bios.contains(&path) {
                st.config.paths.bios.push(path.clone());
                save_config(st);
                bios_changed(st);
            }
            toast(st, format!("Added {}", short_path(Path::new(&shown_path(&path)), 48)));
        }
        FolderFor::Tessera if st.screen == Screen::Setup => setup::move_to(st, ui, At::Folder(tessera_folder::picked(&path))),
        FolderFor::Tessera => move_folder(st, ui, At::Folder(tessera_folder::picked(&path))),
        FolderFor::ImportSaves => start_transfer(st, SaveDirection::Import, Box::new(save_transfer::DirSaveFolder(path.clone()))),
        FolderFor::ExportSaves => start_transfer(st, SaveDirection::Export, Box::new(save_transfer::DirSaveFolder(path.clone()))),
    }
    // The new folder's row is the one selected.
    let added = match what {
        FolderFor::Games => st
            .config
            .paths
            .roms
            .iter()
            .position(|p| *p == path)
            .map(|i| FolderRow::Games(GameFolder::Config(i))),
        FolderFor::Bios => st
            .config
            .paths
            .bios
            .iter()
            .position(|p| *p == path)
            .map(FolderRow::Bios),
        FolderFor::Tessera | FolderFor::ImportSaves | FolderFor::ExportSaves => None,
    };
    if let Some(i) = added.and_then(|row| folder_page_rows(st).iter().position(|r| *r == row)) {
        st.settings_item = i;
    }
    if st.screen == Screen::Settings {
        show_settings(st, ui);
    }
}

/// The game folders: Android's own (`picked`) with those in the settings, or
/// the command line's (`cli`) with them.
fn game_folders(picked: &Option<Arc<dyn GameFolders>>, cli: &[PathBuf], settings: &PathSettings) -> Arc<dyn GameFolders> {
    match picked {
        Some(picked) => Arc::new(library::PickedAndPaths::new(picked.clone(), &settings.roms, &settings.bios)),
        None => Arc::new(DirFolders::new(cli.iter().chain(&settings.roms).cloned().collect())),
    }
}

/// List the folders again: the settings' have changed.
fn rebuild_game_folders(st: &mut State) {
    st.folders = game_folders(&st.picked_folders, st.cli_dirs.as_deref().unwrap_or_default(), &st.config.paths);
    note_folders(st);
    st.searched = (st.folder_names.clone(), st.folder_firmware.clone());
    let (folders, paths) = (st.folders.clone(), st.paths.clone());
    st.scan = Some(match st.scan.take() {
        Some(scan) => scan.restart(folders, paths),
        None => library::Scan::start(folders, paths, &st.entries),
    });
}

/// What Look for new games can be.
const FIND_GAMES: [&str; 2] = ["Automatically", "Only when I ask"];

/// Look for new games by itself, or only when asked. The folders may have
/// changed while it didn't.
fn switch_find_games(st: &mut State) {
    let on = !st.config.general.find_games;
    st.config.general.find_games = on;
    save_config(st);
    if on {
        rebuild_game_folders(st);
    }
}

/// Android lists the BIOS files along with the games.
fn bios_changed(st: &mut State) {
    if st.picked_folders.is_some() {
        rebuild_game_folders(st);
    }
}

/// The platform's folders, for the settings and setup to show.
fn note_folders(st: &mut State) {
    st.folder_names = st.folders.names();
    st.folder_firmware = st.folders.firmware();
    st.folder_paths = st.folders.picked();
}

/// Write the folders picked on Android in the settings too, so that the card
/// says where they are on another device.
fn keep_picked(st: &mut State) {
    note_folders(st);
    let before = st.config.paths.clone();
    for (path, firmware) in &st.folder_paths {
        let list = if *firmware { &mut st.config.paths.bios } else { &mut st.config.paths.roms };
        if !list.contains(path) && path.is_dir() {
            list.push(path.clone());
        }
    }
    if st.config.paths != before {
        save_config(st);
    }
}

/// Whether a folder in the settings is one Android's picker gave, which has
/// a row already.
fn is_picked(st: &State, path: &Path, firmware: bool) -> bool {
    st.folder_paths.iter().any(|(p, f)| *f == firmware && path.starts_with(p))
}

const MOVING: &str = "Wait: your Tessera folder is being moved";

/// Whether the Tessera folder can't be reached, and this device's is used.
fn folder_away(st: &State) -> bool {
    st.shared.portable.is_some() && st.shared.settings == st.device_paths.settings
}

/// Where it would go beside the games, if it can and isn't there.
fn place_beside(st: &State) -> Option<PathBuf> {
    let storage = st.folders.storage();
    // Without access yet it can't be told whether the card is in.
    let there = |d: &PathBuf| storage == library::StorageAccess::Ask || d.parent().is_some_and(Path::is_dir);
    let dir = tessera_folder::beside_games(&st.folders.paths()).filter(there)?;
    (storage != library::StorageAccess::No && (folder_away(st) || st.shared.portable.as_ref() != Some(&dir))).then_some(dir)
}

/// Where the other Tessera folder is ([`State::move_found`]), in words.
fn found_place(st: &State) -> String {
    match &st.move_found {
        Some(At::Folder(dir)) => format!("in {}", shown_path(dir)),
        _ => "on this device".into(),
    }
}

/// Whether nothing is using the files; says so if something is.
fn can_move_folder(st: &mut State) -> bool {
    let why = if st.session.is_some() {
        "Quit the game first: its saves are in use"
    } else if st.moving.is_some() {
        MOVING
    } else if st.transfer.is_some() {
        "Still moving saves"
    } else {
        return true;
    };
    toast(st, why.into());
    false
}

/// Move the Tessera folder to `at`, asking first if there's one already.
fn move_folder(st: &mut State, ui: &ComponentInstance, at: At) {
    if !can_move_folder(st) {
        return;
    }
    let to = tessera_folder::paths(&st.device_paths, &PathSettings::default(), &at);
    if folder_away(st) && at == At::Device {
        // Only no longer looked for.
        tessera_folder::switch(&st.shared, &to);
        use_folder(st, ui, to);
        return;
    }
    if to.settings == st.shared.settings {
        return;
    }
    if let At::Folder(dir) = &at {
        let inside = dir.starts_with(st.shared.folder()) && st.shared.portable.is_some() || dir.starts_with(st.device_paths.folder());
        let why = if inside {
            Some("Pick a folder outside the one it's in now".to_string())
        } else {
            (!tessera_folder::usable(dir)).then(|| format!("Tessera can't write in {}", shown_path(dir)))
        };
        if let Some(why) = why {
            toast_for(st, why, Duration::from_secs(6));
            return;
        }
    }
    if tessera_folder::has_saves(&to.game_data_folder()) {
        st.move_found = Some(at);
        if let Some(i) = folder_rows(st).iter().position(|r| *r == FolderRow::UseThere) {
            st.settings_item = i;
        }
    } else {
        ask_large(st, at);
    }
}

/// Move it to `at`, asking first about games and BIOS files in it.
fn ask_large(st: &mut State, at: At) {
    match tessera_folder::large(&st.shared) {
        0 => start_move(st, &at, false),
        size => {
            st.move_large = Some((at, size));
            st.settings_item = folder_rows(st).iter().position(|r| *r == FolderRow::BringLarge).unwrap_or(0);
        }
    }
}

fn start_move(st: &mut State, at: &At, large: bool) {
    let to = tessera_folder::paths(&st.device_paths, &PathSettings::default(), at);
    log::info!("moving the Tessera folder from {} to {}", st.shared.folder().display(), to.folder().display());
    let mut plan = tessera_folder::Move::new(&st.shared, &to);
    plan.large = large;
    run_move(st, plan);
}

fn run_move(st: &mut State, plan: tessera_folder::Move) {
    let (tx, rx) = std::sync::mpsc::channel();
    let work = plan.clone();
    let spawned = std::thread::Builder::new().name("folder".into()).spawn(move || {
        let _ = tx.send(work.copy());
    });
    match spawned {
        Ok(_) => st.moving = Some((plan, rx)),
        Err(e) => toast(st, format!("Couldn't move it: {e}")),
    }
    if let Some(i) = folder_rows(st).iter().position(|r| *r == FolderRow::Tessera) {
        st.settings_item = i;
    }
}

/// Use the new folder once everything is copied. Whether something changed.
fn poll_move(st: &mut State, ui: &ComponentInstance) -> bool {
    use std::sync::mpsc::TryRecvError;
    let Some((plan, rx)) = st.moving.take() else { return false };
    let (to, back) = (plan.to.clone(), plan.is_back());
    let done = match rx.try_recv() {
        Err(TryRecvError::Empty) => {
            st.moving = Some((plan, rx));
            return false;
        }
        Err(TryRecvError::Disconnected) => Err(std::io::Error::other("it stopped; see the log")),
        Ok(copied) => copied.and_then(|c| plan.finish(c)),
    };
    match done {
        Ok(n) if back => {
            log::info!("the Tessera folder is back in {}; brought {n} files to it", to.folder().display());
            use_folder(st, ui, to);
            toast_for(st, folder_back(n), Duration::from_secs(10));
        }
        // It's tried again.
        Err(e) if back => log::error!("bringing what's on the device to {}: {e}", to.folder().display()),
        Ok(n) => {
            let place = if to.portable.is_some() { shown_path(&to.folder()) } else { "this device".into() };
            log::info!("moved {n} files to {place}");
            use_folder(st, ui, to);
            // Setup goes on to its next page.
            if st.screen != Screen::Setup {
                toast_for(st, format!("Moved {n} files to {}", short_path(Path::new(&place), 32)), Duration::from_secs(6));
            }
        }
        Err(e) => {
            log::error!("moving the Tessera folder: {e}");
            toast_for(st, format!("Couldn't move it ({e}); everything stays where it was"), Duration::from_secs(10));
        }
    }
    true
}

/// How often a Tessera folder that can't be reached is looked for.
const FOLDER_LOOK_INTERVAL: Duration = Duration::from_secs(3);

/// What's said when it's back, with `n` files brought to it.
fn folder_back(n: usize) -> String {
    match n {
        0 => "Your Tessera folder is back".into(),
        1 => "Your Tessera folder is back: 1 file made meanwhile was added to it".into(),
        n => format!("Your Tessera folder is back: {n} files made meanwhile were added to it"),
    }
}

/// Notice the Tessera folder going away, and use it again when it's back
/// and no game is running. Whether something changed.
fn poll_folder(st: &mut State, ui: &ComponentInstance) -> bool {
    use std::sync::mpsc::TryRecvError;
    if st.moving.is_some() {
        return false;
    }
    if !folder_away(st) {
        // ponytail: a share that hangs holds this up, as it does saving; a
        // thread of its own if that's a problem.
        let due = st.looked.elapsed() >= FOLDER_CHECK_INTERVAL;
        if due {
            st.looked = Instant::now();
        }
        let gone = due && st.shared.gone();
        if gone && let Some(s) = &mut st.session {
            s.check_folder();
        }
        let left = gone || st.session.as_ref().is_some_and(Session::left_folder);
        if left {
            leave_folder(st, ui);
        }
        return left;
    }
    if st.session.is_some() || st.transfer.is_some() {
        return false;
    }
    match st.looking.as_ref().map(|rx| rx.try_recv()) {
        Some(Err(TryRecvError::Empty)) => {}
        Some(Ok(Some(to))) => {
            st.looking = None;
            let plan = tessera_folder::Move::back(&st.device_paths, &to);
            run_move(st, plan);
            return true;
        }
        Some(_) => st.looking = None,
        None if st.looked.elapsed() >= FOLDER_LOOK_INTERVAL => {
            st.looked = Instant::now();
            let (tx, rx) = std::sync::mpsc::channel();
            let (device, roots) = (st.device_paths.clone(), st.folders.paths());
            let spawned = std::thread::Builder::new().name("folder".into()).spawn(move || {
                let _ = tx.send(tessera_folder::look(&device, &roots));
            });
            st.looking = spawned.is_ok().then_some(rx);
        }
        None => {}
    }
    false
}

/// Go on with this device's files: the Tessera folder can't be reached any
/// more. The settings are as they were in it, of which there's a copy.
fn leave_folder(st: &mut State, ui: &ComponentInstance) {
    log::warn!("the Tessera folder in {} has gone: using the device's", st.shared.folder().display());
    let named = PathSettings { folder: st.shared.portable.clone(), ..Default::default() };
    st.shared = tessera_folder::paths(&st.device_paths, &named, &At::Missing);
    // What couldn't be written any more.
    save_config(st);
    let to = st.shared.clone();
    use_folder(st, ui, to);
    match &st.session {
        // It says so itself.
        Some(s) => st.played.started(s.game()),
        None => toast_for(st, MISSING_SAVES.into(), Duration::from_secs(10)),
    }
    if st.screen == Screen::Paused {
        set_menu(st, ui);
    }
}

/// The game folders changed: use the saves another device left beside them,
/// if nothing has been chosen and this one has none.
fn use_saves_beside(st: &mut State, ui: &ComponentInstance) {
    if st.session.is_some() || st.moving.is_some() || st.shared.portable.is_some() {
        return;
    }
    let at = tessera_folder::decide(&st.config.paths, &st.folders.paths(), &st.device_paths);
    if let At::Folder(dir) = &at {
        log::info!("saves: found in {}", dir.display());
        let to = tessera_folder::paths(&st.device_paths, &st.config.paths, &at);
        tessera_folder::adopt(&st.device_paths, &to);
        use_folder(st, ui, to);
        toast_for(st, "Using the saves and settings kept with these games".into(), Duration::from_secs(6));
    }
}

/// Read everything from the Tessera folder `to`, which is the one the
/// settings say now.
fn use_folder(st: &mut State, ui: &ComponentInstance, to: Paths) {
    st.shared = to;
    st.players = tessera_session::Players::load(&st.shared.players);
    if let Err(e) = shaders::install_bundled(&st.shared.shaders) {
        log::warn!("shaders: cannot write the bundled set: {e}");
    }
    st.skins = skin::find(&st.shared.skins);
    st.skin_names = st.skins.iter().map(|(n, _)| n.clone()).collect();
    st.shader_names = shaders::find(&st.shared.shaders);
    let roms = st.config.paths.roms.clone();
    players::load_player(st);
    tessera_folder::remember(&st.shared, &st.device_paths);
    st.looking = None;
    // The skin's file has moved, or is there again. One that's gone stays
    // in use.
    if let Some(skin) = skin_named(&st.skins, st.config.general.skin.as_deref()).filter(|s| *s != st.skin) {
        st.skin_wanted = Some(skin);
    }
    if st.config.paths.roms != roms {
        rebuild_game_folders(st);
    }
    // Setup is in a skin that has it, till it's done.
    if st.screen == Screen::Setup {
        st.skin_wanted = None;
    }
    let _ = by_system::sort(st);
    let keep = selected_location(st);
    refresh_library(st, ui, keep);
}

/// A row of a bindings page.
#[derive(Clone, Debug, PartialEq)]
enum BindRow {
    /// Which profile the system's games use.
    Profile,
    /// The controller the profile is tied to.
    Device,
    NewProfile,
    DeleteProfile,
    Bind(bindings::Row),
}

/// A bindings page: its rows, and whose bindings they show.
struct BindPage {
    rows: Vec<BindRow>,
    /// The system (with its name), or `None` for the hotkeys.
    system: Option<(&'static str, &'static str)>,
    /// The profile being shown (`None`: Default).
    profile: Option<String>,
}

impl BindPage {
    fn scope(&self) -> bindings::Scope<'_> {
        match self.system {
            Some((id, _)) => bindings::Scope::System {
                id,
                profile: self.profile.as_deref(),
            },
            None => bindings::Scope::Shared,
        }
    }

    /// The actions bound on the page, which one press mustn't share.
    fn actions(&self) -> Vec<Action> {
        self.rows
            .iter()
            .filter_map(|r| match r {
                BindRow::Bind(b) => Some(b.action),
                _ => None,
            })
            .collect()
    }
}

/// Whether the skin has a settings screen.
fn has_settings(ui: &ComponentInstance) -> bool {
    ui.get_property("settings-rows").is_ok()
}

/// Show the settings, coming back to `from` when they close.
fn open_settings(st: &mut State, ui: &ComponentInstance, from: Screen) {
    st.settings_from = from;
    st.settings_sub.clear();
    st.settings_item = first_row(st);
    st.settings_for_game = false;
    st.settings_direct = false;
    st.settings_events.clear();
    (st.move_found, st.move_large) = (None, None);
    st.still = None;
    *st.bios_seen.get_mut() = None;
    if st.places {
        set_nav_row(st, ui, ROW_TABS);
    }
    st.capture = None;
    st.confirm_delete = false;
    st.audio_devices = st.audio.devices();
    st.skins = skin::find(&st.paths.skins);
    note_folders(st);
    st.skin_names = st.skins.iter().map(|(n, _)| n.clone()).collect();
    st.shader_names = shaders::find(&st.paths.shaders);
    st.shader_params.borrow_mut().clear();
    st.screen = Screen::Settings;
    let pages: Vec<String> = settings_pages().into_iter().map(page_title).collect();
    skin::set(ui, "settings-pages", skin::strings(&pages));
    show_settings(st, ui);
}

/// The page's entries, for this platform; none on a bindings page.
fn settings_entries(st: &State) -> Vec<&'static settings::Entry> {
    match current_page(st) {
        SettingsPage::Options(page) => settings::entries(page, &settings_context(st)),
        _ => Vec::new(),
    }
}

/// The page's rows, if it's a bindings page: a system's controls, with its
/// profile first, or the hotkeys.
fn binding_page(st: &State) -> Option<BindPage> {
    binding_page_for(st, current_page(st))
}

/// [`binding_page`] for `page`, shown or not.
fn binding_page_for(st: &State, page: SettingsPage) -> Option<BindPage> {
    match page {
        SettingsPage::Controls(kind) => {
            let info = kind.info();
            let profile = st.config.chosen_profile(info.id).map(str::to_string);
            let mut rows = vec![BindRow::Profile];
            if profile.is_some() {
                rows.push(BindRow::Device);
            }
            rows.extend(bindings::control_rows(kind.all_buttons()).into_iter().map(BindRow::Bind));
            rows.push(BindRow::NewProfile);
            if profile.is_some() {
                rows.push(BindRow::DeleteProfile);
            }
            Some(BindPage {
                rows,
                system: Some((info.id, info.name)),
                profile,
            })
        }
        SettingsPage::Hotkeys => Some(BindPage {
            rows: bindings::hotkey_rows(st.window.is_some())
                .into_iter()
                .map(BindRow::Bind)
                .collect(),
            system: None,
            profile: None,
        }),
        SettingsPage::Options(_)
        | SettingsPage::System(_)
        | SettingsPage::Systems
        | SettingsPage::Players
        | SettingsPage::ButtonNames
        | SettingsPage::About
        | SettingsPage::Folders
        | SettingsPage::Bios
        | SettingsPage::GetShaders
        | SettingsPage::Recordings
        | SettingsPage::Link
        | SettingsPage::LinkGames
        | SettingsPage::Cheats => None,
    }
}

/// The row a page of the list starts on: on Systems, the one being played.
fn first_row(st: &State) -> usize {
    let playing = st.session.as_ref().filter(|_| current_page(st) == SettingsPage::Systems);
    playing.and_then(|s| SystemKind::ALL.iter().position(|k| k.info().id == s.info().id)).unwrap_or(0)
}

fn settings_rows_len(st: &State) -> usize {
    if current_page(st) == SettingsPage::ButtonNames {
        return BUTTON_NAMES.len();
    }
    if current_page(st) == SettingsPage::Systems {
        return SystemKind::ALL.len();
    }
    if current_page(st) == SettingsPage::Players {
        return players::rows(st);
    }
    if current_page(st) == SettingsPage::About {
        return about_len(st);
    }
    if on_folder_page(st) {
        return folder_page_rows(st).len();
    }
    if current_page(st) == SettingsPage::GetShaders {
        return shader_get_rows(st).len();
    }
    if current_page(st) == SettingsPage::Recordings {
        return recordings::rows_len(st);
    }
    if current_page(st) == SettingsPage::Link {
        return link::rows_len(st);
    }
    if current_page(st) == SettingsPage::LinkGames {
        return link::games_len(st);
    }
    if current_page(st) == SettingsPage::Cheats {
        // Adding one comes last.
        return cheats(st).len() + 1;
    }
    match (binding_page(st), system_settings_page(st)) {
        (Some(p), _) => p.rows.len(),
        (None, Some(p)) => p.len() + 1 + usize::from(st.places),
        (None, None) => settings_entries(st).len(),
    }
}

/// What the settings depend on besides the config.
fn settings_context(st: &State) -> settings::Context<'_> {
    settings::Context {
        desktop: st.window.is_some(),
        tv: st.window.is_none(),
        devices: &st.audio_devices,
        skins: &st.skin_names,
    }
}

/// A bindings row's value as shown, whether Left and Right step it, and its
/// help.
fn bind_row_shown(st: &State, page: &BindPage, i: usize, now: Instant) -> (String, bool, String) {
    let profile = page.profile.as_deref().unwrap_or("Default");
    let (id, system) = page.system.unwrap_or(("", ""));
    match &page.rows[i] {
        BindRow::Profile => {
            let active = st.config.profile_for(id, &st.controllers);
            let note = if active != page.profile.as_deref() {
                format!(
                    " In use now: {} (its controller is connected).",
                    active.unwrap_or("Default")
                )
            } else {
                String::new()
            };
            (
                profile.to_string(),
                true,
                format!(
                    "Which bindings {system} games use: Default, or a profile you've made. \
                     A profile tied to a controller is used instead while it's connected.{note}"
                ),
            )
        }
        BindRow::Device => {
            let device = page
                .profile
                .as_ref()
                .and_then(|p| st.config.input.profiles.get(p)?.device.clone());
            (
                device.unwrap_or_else(|| "Any controller".into()),
                true,
                "Use this profile whenever this controller is connected, whatever profile \
                 the games would use otherwise. Connected controllers are listed."
                    .into(),
            )
        }
        BindRow::NewProfile => (
            "Make".into(),
            false,
            format!("Make a new profile from the bindings shown, and use it for {system} games."),
        ),
        BindRow::DeleteProfile => (
            if st.confirm_delete {
                "Press again to delete".into()
            } else {
                "Delete".into()
            },
            false,
            format!("Delete {profile}. {system} games go back to Default."),
        ),
        BindRow::Bind(row) => {
            let value = match &st.capture {
                Some(cap) if cap.row == i => "Press…".to_string(),
                _ => {
                    let mut codes = bindings::bound(&st.config, page.scope(), row.action);
                    let mut pads_only = false;
                    // Without a desktop, keys are kept (for a keyboard plugged in)
                    // but only controller bindings are shown.
                    if st.window.is_none() {
                        codes.retain(|c| c.starts_with("Pad:"));
                        // All of them are: no need to say so.
                        pads_only = true;
                    }
                    let shown = bindings::describe(&codes);
                    if pads_only {
                        shown.replace("Pad ", "")
                    } else {
                        shown
                    }
                }
            };
            let help = match &st.capture {
                Some(cap) => format!(
                    "Press a key to change {}'s keyboard binding, or a controller button to \
                     change the controller's; the other one stays. Two together make a combo. \
                     Esc or holding a button for 2 s cancels; so does pressing nothing for {} s.",
                    row.label,
                    cap.seconds_left(now)
                ),
                None if page.system.is_some() => format!(
                    "A, Enter or a click to change it: a key changes the keyboard binding, a \
                     button the controller's, and the other stays. X or Delete puts back the \
                     default. For {system} games, in the {profile} profile."
                ),
                None => {
                    let taken = bindings::taken_note(&st.config, row.action);
                    format!(
                        "{}{}{taken} Press A, then the buttons to use, or two together for a \
                         combo. X puts back the default.",
                        bindings::hotkey_help(row.action),
                        if taken.is_empty() { "" } else { " " },
                    )
                }
            };
            (value, false, help)
        }
    }
}

fn bind_row_label(row: &BindRow) -> String {
    match row {
        BindRow::Profile => "Profile".into(),
        BindRow::Device => "Use with".into(),
        BindRow::NewProfile => "New profile".into(),
        BindRow::DeleteProfile => "Delete this profile".into(),
        BindRow::Bind(b) => b.label.clone(),
    }
}

/// Put the page, its rows and the selected one's help in the skin.
fn show_settings(st: &mut State, ui: &ComponentInstance) {
    if current_page(st) != SettingsPage::Bios {
        *st.bios_seen.get_mut() = None;
    }
    let folders = if on_folder_page(st) { folder_page_rows(st) } else { Vec::new() };
    let (mut rows, mut help): (Vec<Value>, String) = match binding_page(st) {
        Some(page) => {
            let now = Instant::now();
            let mut help = String::new();
            let values = (0..page.rows.len())
                .map(|i| {
                    let (value, steps, row_help) = bind_row_shown(st, &page, i, now);
                    if i == st.settings_item {
                        help = row_help;
                    }
                    skin::setting_row(&bind_row_label(&page.rows[i]), &value, steps)
                })
                .collect();
            (values, help)
        }
        None if on_folder_page(st) => {
            let mut help = String::new();
            let rows = folders
                .iter()
                .copied()
                .enumerate()
                .map(|(i, row)| {
                    let selected = i == st.settings_item;
                    let (label, value, row_help) = folder_row_shown(st, row, selected);
                    if selected {
                        help = row_help;
                    }
                    skin::setting_row(&label, &value, matches!(row, FolderRow::ExportCore | FolderRow::FindGames))
                })
                .collect();
            (rows, help)
        }
        None if current_page(st) == SettingsPage::GetShaders => {
            let mut help = String::new();
            let rows = shader_get_rows(st)
                .into_iter()
                .enumerate()
                .map(|(i, row)| {
                    let (label, value, row_help) = shader_get_row_shown(st, &row);
                    if i == st.settings_item {
                        help = row_help;
                    }
                    skin::setting_row(&label, &value, false)
                })
                .collect();
            (rows, help)
        }
        None if current_page(st) == SettingsPage::ButtonNames => button_names_rows(st),
        None if current_page(st) == SettingsPage::About => about_rows(st),
        None if current_page(st) == SettingsPage::Players => {
            let (rows, help, facts) = players::settings_rows(st);
            skin::set(ui, "player-facts", skin::model(facts));
            (rows, help)
        }
        None if current_page(st) == SettingsPage::Cheats => cheat_rows(st),
        None if current_page(st) == SettingsPage::Recordings => recordings::rows(st),
        None if current_page(st) == SettingsPage::Link => link::rows(st),
        None if current_page(st) == SettingsPage::LinkGames => link::game_rows(st),
        None if current_page(st) == SettingsPage::Systems => {
            let rows = SystemKind::ALL
                .iter()
                .map(|&k| skin::setting_row(k.label(), &system_status(st, k), false))
                .collect();
            let help = "The system's own options and controls. They apply to all its games; \
                        while one of them is playing, you can set them for that game only.";
            (rows, help.to_string())
        }
        None if let Some(page) = system_settings_page(st) => system_rows(st, &page),
        None => {
            let entries = settings_entries(st);
            let values = entries
                .iter()
                .map(|e| {
                    skin::setting_row(
                        e.label,
                        &settings::shown(e, &st.config, &settings_context(st)),
                        true,
                    )
                })
                .collect();
            let help = entries.get(st.settings_item).map_or("", |e| e.help);
            (values, help.to_string())
        }
    };
    // The rows that open pages, at the end of a system's options.
    let last = rows.len();
    if settings_sub_page(st, last) == Some(SettingsPage::GetShaders) {
        rows.push(skin::setting_row("Get more shaders", "", false));
        if st.settings_item == last {
            help = "Download shader presets from libretro's collection.".into();
        }
        if st.places {
            rows.push(skin::setting_row("Controls", "", false));
            if st.settings_item == last + 1 {
                help = "Which key or button does what in these games.".into();
            }
        }
    }
    let (mut kinds, choices) = settings_kinds(st, &rows);
    kinds.resize(rows.len(), String::new());
    let (chips, bind_start, bind_count) =
        bind_layout(st, binding_page(st).as_ref(), &rows, &mut kinds);
    let rows = fold_kinds(rows, &kinds, &choices, chips);
    let rows = if st.places {
        rows.into_iter().enumerate().map(|(i, row)| place_kind(st, i, row)).collect()
    } else {
        rows
    };
    let on = folders.get(st.settings_item).copied();
    let (action, removes) = on.map_or((about_action(st), false), |row| folder_row_action(st, row));
    skin::set(ui, "about-action", Value::String(action.into()));
    skin::set(ui, "settings-can-remove", Value::Bool(removes));
    // Before the rows, which show them.
    skin::set(ui, "settings-headings", skin::strings(&settings_headings(st, &folders)));
    skin::set(ui, "settings-bind-start", Value::Number(bind_start as f64));
    skin::set(ui, "settings-bind-count", Value::Number(bind_count as f64));
    // A system's page shows its options and controls side by side: the
    // column not being used comes as well, to draw.
    let (other, other_kinds, other_chips, other_start, other_count) =
        other_column(st).unwrap_or_default();
    let other = fold_kinds(other, &other_kinds, &[], other_chips);
    skin::set_rows(ui, "settings-other-rows", other);
    skin::set(
        ui,
        "settings-other-bind-start",
        Value::Number(other_start as f64),
    );
    skin::set(
        ui,
        "settings-other-bind-count",
        Value::Number(other_count as f64),
    );
    let (title, subtitle, back, section) = settings_header(st);
    skin::set(ui, "settings-title", Value::String(title.into()));
    skin::set(ui, "settings-subtitle", Value::String(subtitle.into()));
    skin::set(ui, "settings-back-label", Value::String(back.into()));
    skin::set_if_changed(ui, "settings-over-game", Value::Bool(st.settings_from == Screen::Paused));
    skin::set(ui, "settings-section", Value::Number(section as f64));
    // The pause menu's own pages aren't the settings': no tab is theirs.
    let page = if from_pause_menu(st) { -1.0 } else { st.settings_page as f64 };
    skin::set(ui, "settings-page", Value::Number(page));
    skin::set_rows(ui, "settings-rows", rows);
    skin::set(ui, "settings-item", Value::Number(st.settings_item as f64));
    skin::set(ui, "settings-help", Value::String(help.into()));
    let preview = match previewing_shader(st) {
        Some(id) => has_drawn(st, id) || load_still(st, id),
        None => false,
    };
    skin::set(ui, "settings-preview", Value::Bool(preview));
}

/// The settings screen's heading for a page opened from a row: its title
/// ("Game Boy", "Folders"), a subtitle ("Settings · playing Tetris"), what
/// the back button goes back to, and, on a system's page, whether its
/// options (0) or controls (1) show (-1 elsewhere). The tabs' own pages
/// have no title: the screen is just "Settings".
fn settings_header(st: &State) -> (String, String, String, i32) {
    if from_pause_menu(st) {
        return (page_title(current_page(st)), st.game_title.clone(), "Back".into(), -1);
    }
    let parent = match st.settings_sub.len() {
        0 => return (String::new(), String::new(), "Back".into(), -1),
        1 => page_title(settings_pages()[st.settings_page.min(settings_pages().len() - 1)]),
        n => page_title(st.settings_sub[n - 2].0),
    };
    match settings_system(st) {
        Some((kind, controls)) => {
            let playing = st
                .session
                .as_ref()
                .filter(|s| s.info().id == kind.info().id)
                .map(|_| format!("Settings · playing {}", st.game_title))
                .unwrap_or_default();
            if st.places && controls && st.settings_sub.len() > 1 {
                return ("Controls".into(), playing, parent, -1);
            }
            let section = if st.places || kind.settings().is_empty() {
                -1
            } else {
                i32::from(controls)
            };
            (kind.label().into(), playing, parent, section)
        }
        None => (page_title(current_page(st)), String::new(), parent, -1),
    }
}

/// Whether arrow `a` leaves the column in use for the other one, on a
/// system's page with options and controls side by side. From the options:
/// Down off the last row, or Right on a row with nothing to step. From the
/// controls: Left off the bindings' left column, or Left or Up from New
/// profile.
fn column_cross(
    st: &State,
    page: Option<&BindPage>,
    controls: bool,
    steps: bool,
    a: NavAction,
) -> bool {
    if !controls {
        let last = settings_rows_len(st).saturating_sub(1);
        return (a == NavAction::Down && st.settings_item == last)
            || (a == NavAction::Right && !steps);
    }
    let Some(page) = page else {
        return false;
    };
    let start = page.rows.iter().position(|r| matches!(r, BindRow::Bind(_)));
    match (page.rows.get(st.settings_item), start) {
        (Some(BindRow::Bind(_)), Some(start)) => {
            a == NavAction::Left && (st.settings_item - start).is_multiple_of(2)
        }
        (Some(BindRow::NewProfile), _) => matches!(a, NavAction::Left | NavAction::Up),
        (Some(BindRow::DeleteProfile), _) => a == NavAction::Up,
        _ => false,
    }
}

/// Moving from row `i` of a bindings page whose bindings are drawn two to a
/// row: Up and Down by a row of two, Left and Right across. `None` where the
/// grid doesn't change the usual move (rows above and below it move as a
/// list; Left and Right off the grid's edge do nothing).
fn bind_grid_move(page: &BindPage, i: usize, a: NavAction) -> Option<usize> {
    let start = page
        .rows
        .iter()
        .position(|r| matches!(r, BindRow::Bind(_)))?;
    let count = page.rows[start..]
        .iter()
        .take_while(|r| matches!(r, BindRow::Bind(_)))
        .count();
    let end = start + count;
    // The buttons by the heading sit above Profile.
    let button = page
        .rows
        .iter()
        .position(|r| matches!(r, BindRow::NewProfile | BindRow::DeleteProfile));
    let profile = page.rows.iter().position(|r| matches!(r, BindRow::Profile));
    match (page.rows.get(i), a) {
        (Some(BindRow::Profile), NavAction::Up) => return button,
        (Some(BindRow::NewProfile | BindRow::DeleteProfile), NavAction::Down) => return profile,
        (Some(BindRow::NewProfile | BindRow::DeleteProfile), NavAction::Up) => return Some(i),
        (Some(BindRow::NewProfile), NavAction::Right) if i + 1 < page.rows.len() => {
            return Some(i + 1);
        }
        (Some(BindRow::DeleteProfile), NavAction::Left) => return Some(i - 1),
        _ => {}
    }
    if i == end && a == NavAction::Up {
        return Some(start + (count - 1) / 2 * 2);
    }
    if !(start..end).contains(&i) {
        return None;
    }
    let b = i - start;
    match a {
        NavAction::Up if b >= 2 => Some(i - 2),
        NavAction::Up => start.checked_sub(1),
        NavAction::Down if b + 2 < count => Some(i + 2),
        NavAction::Down => (end < page.rows.len()).then_some(end),
        NavAction::Left => Some(if b % 2 == 1 { i - 1 } else { i }),
        NavAction::Right => Some(if b.is_multiple_of(2) && b + 1 < count {
            i + 1
        } else {
            i
        }),
        _ => None,
    }
}

/// On a bindings page, mark its bindings as "binding" rows and split each
/// one's value into chips ("X", "Pad East"). Also where the bindings start
/// (-1 if none) and how many there are, for the skin's grid of them.
fn bind_layout(
    st: &State,
    page: Option<&BindPage>,
    rows: &[Value],
    kinds: &mut [String],
) -> (Vec<Vec<Value>>, i32, i32) {
    let mut chips = vec![Vec::new(); rows.len()];
    let (mut start, mut count) = (-1, 0);
    for (i, row) in page.map_or(&[][..], |p| &p.rows).iter().enumerate() {
        // Making and deleting profiles are buttons by the Controls heading.
        if matches!(row, BindRow::NewProfile | BindRow::DeleteProfile) && i < rows.len() {
            kinds[i] = "button".into();
        }
        if matches!(row, BindRow::Bind(_)) && i < rows.len() {
            kinds[i] = "binding".into();
            if let (Some(page), BindRow::Bind(b)) = (page, row) {
                chips[i] = bind_chips(st, page, i, b);
            }
            if start < 0 {
                start = i as i32;
            }
            count += 1;
        }
    }
    (chips, start, count)
}

/// A binding's chips: each key or controller button it has, as a skin
/// `BindChip { text, pad }` (`pad` for a controller's), or "Press…" while
/// it waits for one.
fn bind_chips(st: &State, page: &BindPage, i: usize, row: &bindings::Row) -> Vec<Value> {
    // `sep`: words between chips ("+", "or", "Not set") rather than a chip.
    let item = |text: String, pad: bool, sep: bool| {
        Value::Struct(slint_interpreter::Struct::from_iter([
            ("text".to_string(), Value::String(text.into())),
            ("pad".to_string(), Value::Bool(pad)),
            ("sep".to_string(), Value::Bool(sep)),
        ]))
    };
    let chip = |text: String, pad: bool| item(text, pad, false);
    if st.capture.as_ref().is_some_and(|c| c.row == i) {
        return vec![chip("Press…".into(), false)];
    }
    let mut codes = bindings::bound(&st.config, page.scope(), row.action);
    // Without a desktop only controller bindings show, without "Pad".
    let pads_only = st.window.is_none();
    if pads_only {
        codes.retain(|c| c.starts_with("Pad:"));
    }
    if codes.is_empty() {
        return vec![item("Not set".into(), false, true)];
    }
    // The key first, then the controller's, whatever order they were bound in.
    codes.sort_by_key(|c| c.starts_with("Pad:"));
    // A combo is its buttons joined by "+"; hotkeys, which often have both a
    // key and a combo, say "or" between them.
    let mut chips = Vec::new();
    for (n, code) in codes.iter().enumerate() {
        if n > 0 && page.system.is_none() {
            chips.push(item("or".into(), false, true));
        }
        for (k, part) in code.split('+').enumerate() {
            if k > 0 {
                chips.push(item("+".into(), false, true));
            }
            let text = bindings::describe_code(part);
            let text = if pads_only {
                text.replace("Pad ", "")
            } else {
                text
            };
            chips.push(chip(text, part.trim().starts_with("Pad:")));
        }
    }
    chips
}

/// Rows with how to draw each one: its kind, choices and chips.
fn fold_kinds(
    rows: Vec<Value>,
    kinds: &[String],
    choices: &[Vec<String>],
    chips: Vec<Vec<Value>>,
) -> Vec<Value> {
    let mut chips = chips.into_iter();
    rows.into_iter()
        .enumerate()
        .map(|(i, row)| {
            let chip = chips.next().unwrap_or_default();
            // A row built with its own kind (Button names' "pad") keeps it.
            if matches!(&row, Value::Struct(s) if !matches!(s.get_field("kind"), Some(Value::String(k)) if k.is_empty())) {
                return row;
            }
            let kind = kinds.get(i).map_or("", String::as_str);
            let choices = choices.get(i).map_or(&[][..], Vec::as_slice);
            skin::with_kind(row, kind, choices, chip)
        })
        .collect()
}

/// The column of a system's page that isn't being used, to draw beside the
/// one that is: its rows, kinds, chips, and where its bindings are.
type Column = (Vec<Value>, Vec<String>, Vec<Vec<Value>>, i32, i32);
fn other_column(st: &State) -> Option<Column> {
    if st.places {
        return None;
    }
    let (kind, controls) = settings_system(st)?;
    if kind.settings().is_empty() {
        return None;
    }
    if controls {
        let page = system_settings_page_for(st, SettingsPage::System(kind))?;
        let (mut rows, _) = system_rows(st, &page);
        rows.push(skin::setting_row("Get more shaders", "", false));
        let kinds = rows
            .iter()
            .map(|r| {
                let steps = matches!(r, Value::Struct(s) if s.get_field("steps") == Some(&Value::Bool(true)));
                if steps { "step" } else { "" }.to_string()
            })
            .collect();
        let chips = vec![Vec::new(); rows.len()];
        Some((rows, kinds, chips, -1, 0))
    } else {
        let page = binding_page_for(st, SettingsPage::Controls(kind))?;
        let now = Instant::now();
        let rows: Vec<Value> = (0..page.rows.len())
            .map(|i| {
                let (value, steps, _) = bind_row_shown(st, &page, i, now);
                skin::setting_row(&bind_row_label(&page.rows[i]), &value, steps)
            })
            .collect();
        let mut kinds: Vec<String> = page
            .rows
            .iter()
            .map(|r| match r {
                BindRow::Profile | BindRow::Device => "step".to_string(),
                _ => String::new(),
            })
            .collect();
        let (chips, start, count) = bind_layout(st, Some(&page), &rows, &mut kinds);
        Some((rows, kinds, chips, start, count))
    }
}

/// How the skin should draw each row's value, and the choices of those it
/// draws as a segmented control: "toggle", "choice" (up to three choices),
/// "step" (‹ value ›) or "" (a value to open or act on).
fn settings_kinds(st: &State, rows: &[Value]) -> (Vec<String>, Vec<Vec<String>>) {
    let general = binding_page(st).is_none()
        && !matches!(
            current_page(st),
            SettingsPage::Folders | SettingsPage::Bios | SettingsPage::GetShaders | SettingsPage::About
        )
        && system_settings_page(st).is_none();
    if general {
        return settings_entries(st)
            .iter()
            .map(|e| match e.kind {
                tessera_core::SettingKind::Toggle => ("toggle".to_string(), Vec::new()),
                // A share (Volume) slides; other ranges step.
                tessera_core::SettingKind::Range { .. } if e.unit == "%" => {
                    ("slider".to_string(), Vec::new())
                }
                // Choices known only at run time (skins, audio devices) list none here.
                tessera_core::SettingKind::Choice(c) if (2..=3).contains(&c.len()) => (
                    "choice".to_string(),
                    c.iter().map(|&(_, label)| label.to_string()).collect(),
                ),
                _ => ("step".to_string(), Vec::new()),
            })
            .unzip();
    }
    rows.iter()
        .map(|r| {
            let steps =
                matches!(r, Value::Struct(s) if s.get_field("steps") == Some(&Value::Bool(true)));
            (if steps { "step" } else { "" }.to_string(), Vec::new())
        })
        .unzip()
}

/// A row with how a skin with `places` draws it ([`choices::kind`]), unless
/// it has a kind of its own.
fn place_kind(st: &State, i: usize, row: Value) -> Value {
    let Value::Struct(mut s) = row else { return row };
    let steps = matches!(s.get_field("kind"), Some(Value::String(k)) if k.is_empty() || matches!(k.as_str(), "step" | "choice" | "slider"));
    if steps {
        let (kind, choices, share) = choices::kind(st, i);
        s.set_field("kind".into(), Value::String(kind.into()));
        s.set_field("choices".into(), skin::strings(&choices));
        s.set_field("amount".into(), Value::Number(share));
    }
    Value::Struct(s)
}

/// The system whose shader, or a parameter of it, is the selected setting:
/// the skin shows a game with just that setting over it.
fn previewing_shader(st: &State) -> Option<&'static str> {
    let page = system_settings_page(st)?;
    matches!(page.row(st.settings_item)?, SystemRow::Shader | SystemRow::Param(_)).then_some(page.id)
}

/// The game being played is one of `system`'s, and has drawn a picture.
fn has_drawn(st: &State, system: &str) -> bool {
    st.session.as_ref().is_some_and(|s| s.info().id == system && !just_started(s))
}

/// The game has only blank frames so far. After ten seconds it's the game's
/// own doing, or its picture is on the GPU instead.
fn just_started(s: &Session) -> bool {
    s.frames_run() < 600 && is_blank(&s.framebuffer().pixels)
}

/// Every pixel is the same.
fn is_blank(pixels: &[u8]) -> bool {
    pixels.iter().zip(pixels.iter().skip(4)).all(|(a, b)| a == b)
}

/// Load the picture `system`'s shaders are previewed on without a game that
/// has drawn one: the newest of the game being played, of any of the
/// system's games, or of any game, that isn't blank. False if there is none.
fn load_still(st: &mut State, system: &'static str) -> bool {
    if st.still.as_ref().is_none_or(|(id, _)| *id != system) {
        let pictures = library::pictures(&st.paths);
        let playing = st.session.as_ref().filter(|s| s.info().id == system);
        let mut others: Vec<_> = st
            .entries
            .iter()
            .filter_map(|e| Some((e.system?.id == system, pictures.get(&e.files_key())?)))
            .collect();
        others.sort_by_cached_key(|(own, p)| std::cmp::Reverse((*own, std::fs::metadata(p).and_then(|m| m.modified()).ok())));
        let own = playing.and_then(|s| pictures.get(s.game()));
        // A game left on a black screen shows nothing of a shader.
        let picture = own.into_iter().chain(others.into_iter().map(|(_, p)| p)).find_map(|p| {
            // Slint doesn't give a loaded picture's pixels back on Android.
            let picture = tessera_session::storage::decode_png(&std::fs::read(p).ok()?)?;
            (!is_blank(&picture.pixels)).then_some(picture)
        });
        st.still = Some((system, picture));
    }
    matches!(st.still, Some((_, Some(_))))
}

/// The system whose still stands in for the game's picture, if it does.
fn still_shown(st: &State) -> Option<&'static str> {
    let (id, _) = st.still.as_ref().filter(|(_, picture)| picture.is_some())?;
    // Only for the preview: it can be another game's picture.
    let shown = st.screen == Screen::Settings && previewing_shader(st) == Some(*id) && !has_drawn(st, id);
    shown.then_some(*id)
}

/// The settings screen's input: Up and Down pick an entry, Left and Right
/// (or A) change it, the shoulders switch pages, B goes back. On a
/// bindings page A waits for the new key or button, and X puts back the
/// default.
fn settings_input(
    st: &mut State,
    ui: &ComponentInstance,
    actions: &[NavAction],
    frame: &InputFrame,
    now: Instant,
) {
    if st.capture.is_some() {
        capture_input(st, ui, frame, now);
        return;
    }
    let pages = settings_pages().len();
    let mut changed = false;
    let mut events = std::mem::take(&mut st.settings_events);
    if st.places && events.iter().any(|e| !matches!(e, SettingsEvent::Back | SettingsEvent::Open)) {
        set_nav_row(st, ui, ROW_CONTENT);
    }
    // One column: small screens, and skins with places.
    let single = st.compact || st.places;
    let page = binding_page(st);
    for &a in actions {
        // Left and Right only step what has values to step through.
        let steps = match &page {
            Some(p) => matches!(
                p.rows.get(st.settings_item),
                Some(BindRow::Profile | BindRow::Device)
            ),
            None => {
(                !matches!(
                    current_page(st),
                    SettingsPage::Folders
                        | SettingsPage::Bios
                        | SettingsPage::GetShaders
                        | SettingsPage::Systems
                        | SettingsPage::Players
                        | SettingsPage::Recordings
                        | SettingsPage::LinkGames
                        | SettingsPage::About
                ) && settings_sub_page(st, st.settings_item).is_none())
                    && (current_page(st) != SettingsPage::Cheats || st.settings_item < cheats(st).len())
                    && (current_page(st) != SettingsPage::Link || st.settings_item == 0)
                    || (current_page(st) == SettingsPage::Folders
                        && matches!(folder_rows(st).get(st.settings_item), Some(FolderRow::ExportCore | FolderRow::FindGames)))
                    || (current_page(st) == SettingsPage::Players && st.settings_item == players::ask_row(st))
            }
        };
        if st.places {
            // Of the Button names cards, Left leaves only from the first column.
            let steps = steps
                && (current_page(st) != SettingsPage::ButtonNames || st.settings_item % 2 == 1);
            match places::settings_input(st, ui, a, steps) {
                Some(true) => return,
                Some(false) => continue,
                None => {}
            }
        }
        // Side by side, arrows cross between a system's options and its
        // controls where they don't change a value.
        if !single
            && let Some((kind, controls)) = settings_system(st)
            && !kind.settings().is_empty()
            && column_cross(st, page.as_ref(), controls, steps, a)
            && let Some(top) = st.settings_sub.last_mut()
        {
            top.0 = if controls {
                SettingsPage::System(kind)
            } else {
                SettingsPage::Controls(kind)
            };
            st.settings_item = 0;
            st.confirm_delete = false;
            changed = true;
            // The rest of this frame's moves were meant for the other column.
            break;
        }
        // A system's controls beside its options draw the bindings two to
        // a row: move through them as a grid.
        if let Some(page) = page.as_ref().filter(|_| {
            !single
                && (settings_system(st).is_some() || current_page(st) == SettingsPage::Hotkeys)
        }) && let Some(next) = bind_grid_move(page, st.settings_item, a)
        {
            st.settings_item = next;
            st.confirm_delete = false;
            changed = true;
            continue;
        }
        // The Button names cards are a grid: one row across the page, or
        // two by two beside the list of pages.
        if current_page(st) == SettingsPage::ButtonNames {
            let cols = if st.places { 2 } else { 4 };
            let (i, n) = (st.settings_item, BUTTON_NAMES.len());
            let next = match a {
                NavAction::Left if i % cols > 0 => Some(i - 1),
                NavAction::Right if i % cols + 1 < cols && i + 1 < n => Some(i + 1),
                NavAction::Up if i >= cols => Some(i - cols),
                NavAction::Down if i + cols < n => Some(i + cols),
                NavAction::Left | NavAction::Right | NavAction::Up | NavAction::Down => Some(i),
                _ => None,
            };
            if let Some(next) = next {
                st.settings_item = next;
                changed = true;
                continue;
            }
        }
        events.push(match a {
            NavAction::Up | NavAction::Down => {
                let count = settings_rows_len(st);
                st.settings_item = nav::list_move(st.settings_item, count, a);
                st.confirm_delete = false;
                changed = true;
                continue;
            }
            NavAction::Left | NavAction::Right if !steps => continue,
            NavAction::Left => SettingsEvent::Step(st.settings_item, false),
            NavAction::Right => SettingsEvent::Step(st.settings_item, true),
            NavAction::Accept => SettingsEvent::Pick(st.settings_item),
            NavAction::PrevPage => SettingsEvent::Page((st.settings_page + pages - 1) % pages),
            NavAction::NextPage => SettingsEvent::Page((st.settings_page + 1) % pages),
            // Start leaves the settings from anywhere in them.
            NavAction::Menu if st.places && !from_pause_menu(st) => {
                st.settings_sub.clear();
                SettingsEvent::Back
            }
            NavAction::Back if st.places && st.settings_sub.is_empty() && st.nav_row == ROW_CONTENT => {
                set_nav_row(st, ui, ROW_TABS);
                continue;
            }
            NavAction::Back | NavAction::Menu => SettingsEvent::Back,
        });
    }
    // X (Delete on a keyboard) puts a binding or an option back to its
    // default.
    let fresh = |code: &str| frame.codes.iter().any(|c| c == code) && !st.held.contains(code);
    // Y (Tab on a keyboard) switches a system's page between its options
    // and its controls; so does the skin's switch.
    let section = std::mem::take(&mut st.settings_section_clicked);
    let other = std::mem::take(&mut st.settings_other_clicked);
    if let Some((kind, controls)) = settings_system(st)
        && !kind.settings().is_empty()
        && (fresh("Pad:North")
            || fresh("Key:Tab")
            || section.is_some_and(|s| s != controls)
            || other.is_some())
        && let Some(top) = st.settings_sub.last_mut()
    {
        top.0 = if controls {
            SettingsPage::System(kind)
        } else {
            SettingsPage::Controls(kind)
        };
        st.settings_item = other.unwrap_or(0);
        st.confirm_delete = false;
        changed = true;
    }
    let reset = fresh("Pad:West") || fresh("Key:Delete");
    let play = fresh("Pad:North") || fresh("Key:Tab");
    if reset
        && on_folder_page(st)
        && let Some(row) = folder_page_rows(st).get(st.settings_item).copied()
    {
        reset_folder_row(st, ui, row);
        changed = true;
    }
    if reset && current_page(st) == SettingsPage::Cheats && st.settings_item < cheats(st).len() {
        // Asks twice.
        if std::mem::take(&mut st.confirm_delete) {
            let i = st.settings_item;
            change_cheats(st, |s| s.remove_cheat(i));
        } else {
            st.confirm_delete = true;
        }
        changed = true;
    }
    if reset && current_page(st) == SettingsPage::Recordings && st.settings_item > 0 {
        // Asks twice, as for a cheat.
        if std::mem::take(&mut st.confirm_delete) {
            recordings::delete(st, st.settings_item);
        } else {
            st.confirm_delete = true;
        }
        changed = true;
    }
    if current_page(st) == SettingsPage::Players {
        if play {
            return players::play_as_row(st, ui);
        }
        if reset && let Some(id) = st.players.players.get(st.settings_item).map(|p| p.id) {
            return players::ask_remove(st, ui, id);
        }
    }
    if reset && current_page(st) == SettingsPage::ButtonNames {
        st.config.general.button_names = ButtonNames::Auto;
        save_config(st);
        changed = true;
    }
    if reset && let Some(page) = system_settings_page(st) {
        reset_system_row(st, &page, st.settings_item);
        changed = true;
    }
    // The General, Video and Audio rows go back to the config's defaults.
    if reset
        && matches!(current_page(st), SettingsPage::Options(_))
        && settings_sub_page(st, st.settings_item).is_none()
        && let Some(entry) = settings_entries(st).get(st.settings_item).copied()
    {
        reset_setting(st, ui, entry);
        changed = true;
    }
    if reset
        && let Some(page) = &page
        && let Some(BindRow::Bind(row)) = page.rows.get(st.settings_item)
    {
        bindings::reset(&mut st.config, page.scope(), row.action);
        bindings_changed(st);
        changed = true;
    }
    for e in events {
        // A long list of choices opens over the screen.
        if let SettingsEvent::Select(i) | SettingsEvent::Pick(i) = e
            && choices::open_list(st, ui, i)
        {
            return;
        }
        let e = match e {
            SettingsEvent::Pick(i) => SettingsEvent::Step(i, true),
            SettingsEvent::Select(i) if tap_acts(st, i) => SettingsEvent::Step(i, true),
            e => e,
        };
        match e {
            SettingsEvent::Open => {}
            // B in a folder of the Get shaders page goes up a folder.
            SettingsEvent::Back
                if current_page(st) == SettingsPage::GetShaders && !st.shader_folder.is_empty() =>
            {
                shader_get_up(st);
            }
            // These go back to the pause menu they opened from.
            SettingsEvent::Back if (from_pause_menu(st) || st.settings_direct) && st.settings_sub.len() == 1 => {
                st.settings_sub.clear();
                st.screen = st.settings_from;
                set_menu(st, ui);
                return;
            }
            // B in a page opened from a row goes back to that row.
            SettingsEvent::Back if !st.settings_sub.is_empty() => {
                if let Some((_, item)) = st.settings_sub.pop() {
                    st.settings_item = item;
                }
                st.confirm_delete = false;
            }
            // On an upright screen, back to the list of pages.
            SettingsEvent::Back if st.places && st.nav_row == ROW_CONTENT && !actions.contains(&NavAction::Menu) && places::upright(ui) => {
                set_nav_row(st, ui, ROW_TABS);
            }
            SettingsEvent::Back => {
                if st.places {
                    set_nav_row(st, ui, ROW_CONTENT);
                }
                st.screen = st.settings_from;
                // The library may have changed on the Folders page, and the
                // pause menu's rows with a system's settings (its Player
                // rows follow the PlayStation's multitaps).
                match st.screen {
                    Screen::TvHome => show_tv_home_screen(st, ui),
                    Screen::Systems => show_systems_screen(st, ui),
                    Screen::Paused => set_menu(st, ui),
                    _ => {}
                }
                return;
            }
            SettingsEvent::Page(_) if from_pause_menu(st) => {}
            SettingsEvent::Page(_) if st.settings_direct && !st.settings_sub.is_empty() => {}
            SettingsEvent::Page(p) => {
                st.settings_page = p.min(pages - 1);
                st.settings_sub.clear();
                st.settings_item = first_row(st);
                st.confirm_delete = false;
            }
            SettingsEvent::Step(i, _) if let Some(page) = settings_sub_page(st, i) => {
                st.settings_sub.push((page, i));
                st.settings_item = 0;
                st.confirm_delete = false;
            }
            SettingsEvent::Select(i) => {
                st.settings_item = i.min(settings_rows_len(st).saturating_sub(1));
                st.confirm_delete = false;
            }
            SettingsEvent::Step(i, forward) => match binding_page(st) {
                Some(page) => {
                    if i < page.rows.len() {
                        st.settings_item = i;
                        change_binding_row(st, &page, i, forward, frame, now);
                    }
                }
                None if current_page(st) == SettingsPage::ButtonNames => {
                    if let Some(&(choice, ..)) = BUTTON_NAMES.get(i) {
                        st.settings_item = i;
                        st.config.general.button_names = choice;
                        save_config(st);
                    }
                }
                None if on_folder_page(st) => {
                    if let Some(row) = folder_page_rows(st).get(i).copied() {
                        st.settings_item = i;
                        if row == FolderRow::ExportCore {
                            step_export_core(st, forward);
                        } else {
                            change_folder_row(st, ui, row);
                        }
                    }
                }
                None if current_page(st) == SettingsPage::GetShaders => {
                    if let Some(row) = shader_get_rows(st).get(i).cloned() {
                        st.settings_item = i;
                        change_shader_get_row(st, row);
                    }
                }
                None if current_page(st) == SettingsPage::Cheats => {
                    st.settings_item = i;
                    st.confirm_delete = false;
                    match cheats(st).get(i).map(|c| c.on) {
                        Some(on) => change_cheats(st, |s| s.set_cheat(i, !on)),
                        None => {
                            open_typing(st, ui);
                            return;
                        }
                    }
                }
                None if matches!(current_page(st), SettingsPage::Link | SettingsPage::LinkGames) => {
                    link::pick(st, ui, i, forward);
                    if st.screen != Screen::Settings {
                        return;
                    }
                }
                None if current_page(st) == SettingsPage::Recordings => {
                    recordings::pick(st, ui, i);
                    if st.screen != Screen::Settings {
                        return;
                    }
                }
                None if current_page(st) == SettingsPage::Players => {
                    players::change_row(st, ui, i);
                    if st.screen != Screen::Settings {
                        return;
                    }
                }
                // About's facts do nothing; its App menu row acts.
                None if current_page(st) == SettingsPage::About => {
                    if st.app_menu.is_some() && i == app_menu_row(st) {
                        st.settings_item = i;
                        toggle_app_menu(st);
                    }
                }
                None if let Some(page) = system_settings_page(st) => {
                    if i < page.len() {
                        st.settings_item = i;
                        change_system_row(st, &page, i, forward);
                    }
                }
                None => {
                    if let Some(entry) = settings_entries(st).get(i).copied() {
                        st.settings_item = i;
                        change_setting(st, ui, entry, forward);
                    }
                }
            },
            SettingsEvent::Set(i, v) => choices::slide(st, ui, i, v),
            SettingsEvent::Choose(i, c) => choices::choose(st, ui, i, c, frame, now),
            SettingsEvent::Pick(_) => {}
        }
        changed = true;
    }
    if changed {
        st.settings_item = st
            .settings_item
            .min(settings_rows_len(st).saturating_sub(1));
        show_settings(st, ui);
    }
}

/// The profiles a system's games can use (`None`: Default), and which they do.
fn profile_choices(st: &State, page: &BindPage) -> (Vec<Option<String>>, usize) {
    let profiles = st.config.input.profiles.keys().cloned().map(Some);
    let choices: Vec<_> = [None].into_iter().chain(profiles).collect();
    let at = choices.iter().position(|c| *c == page.profile).unwrap_or(0);
    (choices, at)
}

/// The controllers the page's profile can be for (`None`: any), and which it is.
fn device_choices(st: &State, page: &BindPage) -> (Vec<Option<String>>, usize) {
    let profile = page.profile.as_ref().and_then(|p| st.config.input.profiles.get(p));
    let current = profile.and_then(|p| p.device.clone());
    let mut choices = vec![None];
    choices.extend(st.controllers.iter().cloned().map(Some));
    if current.is_some() && !choices.contains(&current) {
        choices.push(current.clone());
    }
    let at = choices.iter().position(|c| *c == current).unwrap_or(0);
    (choices, at)
}

/// A or a click on a bindings row: wait for a key or button, step the
/// profile or its controller, or make or delete a profile.
fn change_binding_row(
    st: &mut State,
    page: &BindPage,
    i: usize,
    forward: bool,
    frame: &InputFrame,
    now: Instant,
) {
    let deleting = std::mem::take(&mut st.confirm_delete);
    let Some((id, _)) = page.system else {
        // Hotkeys: every row is a binding.
        let held = frame.codes.iter().map(String::as_str);
        st.capture = Some(bindings::Capture::new(i, held, now));
        return;
    };
    let step = |(choices, at): (Vec<Option<String>>, usize)| {
        let n = choices.len();
        choices[if forward {
            (at + 1) % n
        } else {
            (at + n - 1) % n
        }]
        .clone()
    };
    match &page.rows[i] {
        BindRow::Profile => {
            let next = step(profile_choices(st, page));
            bindings::choose_profile(&mut st.config, id, next.as_deref());
        }
        BindRow::Device => {
            let Some(name) = page.profile.clone() else {
                return;
            };
            let next = step(device_choices(st, page));
            if let Some(p) = st.config.input.profiles.get_mut(&name) {
                p.device = next;
            }
        }
        BindRow::NewProfile => {
            let name = bindings::new_profile(&mut st.config, id, page.profile.as_deref());
            toast(st, format!("Made {name}"));
            st.settings_item = 0;
        }
        BindRow::DeleteProfile => {
            let Some(name) = page.profile.clone() else {
                return;
            };
            if !deleting {
                st.confirm_delete = true;
                return;
            }
            bindings::delete_profile(&mut st.config, &name);
            toast(st, format!("Deleted {name}"));
            st.settings_item = 0;
        }
        BindRow::Bind(_) => {
            let held = frame.codes.iter().map(String::as_str);
            st.capture = Some(bindings::Capture::new(i, held, now));
            return;
        }
    }
    bindings_changed(st);
}

/// Waiting for the new key or button: nothing else acts on what's pressed.
/// A tap or click anywhere on the screen gives up.
fn capture_input(st: &mut State, ui: &ComponentInstance, frame: &InputFrame, now: Instant) {
    let Some(cap) = st.capture.as_mut() else {
        return;
    };
    let shown = cap.seconds_left(now);
    let codes = frame.codes.iter().map(String::as_str);
    let outcome = if st.settings_events.is_empty() {
        cap.update(codes, now)
    } else {
        st.settings_events.clear();
        Some(bindings::Captured::Canceled)
    };
    match outcome {
        None => {
            if st
                .capture
                .as_ref()
                .is_some_and(|c| c.seconds_left(now) != shown)
            {
                show_settings(st, ui);
            }
            return;
        }
        Some(bindings::Captured::Bound(code)) => {
            st.capture = None;
            if let Some(page) = binding_page(st)
                && let Some(BindRow::Bind(row)) = page.rows.get(st.settings_item)
            {
                let group = page.actions();
                let moved = bindings::bind(&mut st.config, page.scope(), &group, row.action, &code);
                let was = moved.and_then(|a| {
                    page.rows.iter().find_map(|r| match r {
                        BindRow::Bind(b) if b.action == a => Some(b.label.clone()),
                        _ => None,
                    })
                });
                if let Some(was) = was {
                    let name = bindings::describe(std::slice::from_ref(&code));
                    toast(st, format!("{name} moved from {was} to {}", row.label));
                }
                bindings_changed(st);
            }
        }
        Some(bindings::Captured::Canceled) => st.capture = None,
    }
    // What's still held mustn't act once the menus listen again.
    st.nav.swallow(frame.codes.iter().map(String::as_str), now);
    show_settings(st, ui);
}

/// Save changed bindings and use them from now on.
fn bindings_changed(st: &mut State) {
    save_config(st);
    rebuild_mapper(st);
}

/// Map input with the bindings for the game playing: its system's, in the
/// profile it uses (a connected controller's own, or the one chosen), over
/// the shared ones. Says so when a controller brings its profile in or out.
fn rebuild_mapper(st: &mut State) {
    let (bindings, profile) = match &st.session {
        Some(s) => {
            let info = s.info();
            let profile = st.config.profile_for(info.id, &st.controllers);
            (
                tessera_session::game_buttons_first(
                    st.config.bindings_in(info.id, profile),
                    info.buttons,
                ),
                profile.map(str::to_string),
            )
        }
        None => (st.config.input.bindings.clone(), None),
    };
    st.mapper = InputMapper::new(&bindings);
    if st.session.is_some() && profile != st.active_profile {
        let name = profile.as_deref().unwrap_or("Default");
        toast(st, format!("Controls: {name}"));
    }
    st.active_profile = profile;
}

/// Change a setting a step, save it, and put it into effect.
/// Put a General, Video or Audio setting back to its default. A choice is
/// stepped to it, so whatever a change sets off (a skin, the window) happens.
fn reset_setting(st: &mut State, ui: &ComponentInstance, entry: &settings::Entry) {
    let want = (entry.get)(&Config::default());
    let start = (entry.get)(&st.config);
    if start == want {
        return;
    }
    if matches!(entry.kind, tessera_core::SettingKind::Choice(_)) {
        // ponytail: steps at most 64 choices; enough for every list today.
        for _ in 0..64 {
            change_setting(st, ui, entry, true);
            let now = (entry.get)(&st.config);
            if now == want || now == start {
                break;
            }
        }
    } else {
        (entry.set)(&mut st.config, &want);
        setting_changed(st, ui, entry);
    }
}

fn change_setting(st: &mut State, ui: &ComponentInstance, entry: &settings::Entry, forward: bool) {
    match entry.key {
        // These have more to do than store the value.
        "fullscreen" => return toggle_fullscreen(st, ui),
        "borderless" => return toggle_borderless(st, ui),
        _ => {
            let ctx = settings::Context {
                desktop: st.window.is_some(),
                tv: st.window.is_none(),
                devices: &st.audio_devices,
                skins: &st.skin_names,
            };
            settings::step(entry, &mut st.config, forward, &ctx)
        }
    }
    setting_changed(st, ui, entry);
}

/// What changing `entry` sets off, once its value is stored.
fn setting_changed(st: &mut State, ui: &ComponentInstance, entry: &settings::Entry) {
    save_config(st);
    match entry.key {
        "library_view" => {
            let view = st.config.general.library_view as i32;
            skin::set(ui, "library-view", Value::Number(view as f64));
        }
        "skin" => match skin_named(&st.skins, st.config.general.skin.as_deref()) {
            Some(source) => st.skin_wanted = Some(source),
            None => toast(st, "That skin isn't in the skins folder any more".into()),
        },
        "volume" | "latency" | "audio_device" => {
            if entry.key == "audio_device" {
                st.audio.use_device(st.config.audio.device.as_deref());
            }
            if let Some(s) = st.session.as_mut() {
                s.set_audio(st.config.audio.clone());
            }
        }
        "pc_engine" | "sega_names" => {
            tessera_loader::use_names(st.config.general.pc_engine, st.config.general.mega_drive);
            skin::set(ui, "library-system", Value::String(st.browse.system.map_or("", |s| s.shown_name()).into()));
            refresh_library(st, ui, selected_location(st));
            show_systems(st, ui);
        }
        // Lay the gamepad out afresh, with or without them.
        "touch_speed_buttons" => st.touch_laid_out_for = None,
        _ => {}
    }
}

/// Start or stop arranging the on-screen gamepad over the paused game.
fn set_arranging(st: &mut State, ui: &ComponentInstance, on: bool) {
    st.arranging = on;
    st.drag = None;
    st.arrange_clicked = None;
    skin::set(ui, "touch-arranging", Value::Bool(on));
    ui.window().request_redraw();
}

/// Show the save slots over the pause menu, on the current slot.
fn open_slots(st: &mut State, ui: &ComponentInstance, action: SlotAction) {
    let Some(s) = st.session.as_ref() else {
        return;
    };
    st.slot_item = usize::from(s.slot().max(1) - 1);
    skin::set(ui, "can-copy", Value::Bool(copy_save::can_copy(st, ui)));
    show_slots(st, ui);
    set_slot_action(st, ui, action);
}

/// Whether slot `i` (from 0) holds a state.
fn slot_used(st: &State, i: usize) -> bool {
    st.session
        .as_ref()
        .is_some_and(|s| s.slot_info(i as u8 + 1).saved.is_some())
}

/// Save to the slots or load from them. Loading starts on a used slot if
/// the selected one is empty.
fn set_slot_action(st: &mut State, ui: &ComponentInstance, action: SlotAction) {
    st.slot_action = Some(action);
    if action == SlotAction::Load
        && !slot_used(st, st.slot_item)
        && let Some(i) = (0..SLOT_COUNT as usize).find(|&i| slot_used(st, i))
    {
        st.slot_item = i;
    }
    let name = match action {
        SlotAction::Save => "save",
        SlotAction::Load => "load",
    };
    skin::set(ui, "slot-item", Value::Number(st.slot_item as f64));
    skin::set(ui, "slot-action", Value::String(name.into()));
}

/// The slot a direction moves to. Loading skips empty slots, and stays put
/// if every slot that way is empty.
fn slot_move(st: &State, action: SlotAction, columns: usize, a: NavAction) -> usize {
    let mut i = st.slot_item;
    for _ in 0..SLOT_COUNT {
        let next = nav::grid_move(i, SLOT_COUNT as usize, columns, a);
        if next == i {
            break;
        }
        i = next;
        if action == SlotAction::Save || slot_used(st, i) {
            return i;
        }
    }
    st.slot_item
}

fn close_slots(st: &mut State, ui: &ComponentInstance) {
    copy_save::close(st, ui);
    st.slot_action = None;
    skin::set(ui, "slot-action", Value::String("".into()));
    // The pictures aren't needed until the slots are shown again.
    skin::set(ui, "slots", Value::Model(ModelRc::default()));
}

/// The skin's `slots`: each slot's picture and when it was saved.
fn show_slots(st: &State, ui: &ComponentInstance) {
    let Some(s) = st.session.as_ref() else {
        return;
    };
    let now = SystemTime::now();
    let slots: Vec<Value> = (1..=SLOT_COUNT)
        .map(|n| {
            let info = s.slot_info(n);
            let detail = match info.saved {
                Some(t) => ago(now.duration_since(t).map_or(0, |d| d.as_secs())),
                None => "Empty".into(),
            };
            let thumb = info
                .thumbnail
                .and_then(|p| slint::Image::load_from_path(&p).ok())
                .unwrap_or_default();
            skin::save_slot(&format!("Slot {n}"), &detail, thumb, info.saved.is_some())
        })
        .collect();
    skin::set(
        ui,
        "slots",
        Value::Model(ModelRc::new(VecModel::from(slots))),
    );
}

/// Save to or load from the selected slot. Saving stays on the slots, with
/// the new picture; loading carries on with the game.
fn pick_slot(st: &mut State, ui: &ComponentInstance, action: SlotAction) {
    let n = st.slot_item as u8 + 1;
    let Some(s) = st.session.as_mut() else {
        return;
    };
    match action {
        SlotAction::Save => {
            s.save_slot(n);
            show_slots(st, ui);
        }
        SlotAction::Load if s.slot_info(n).saved.is_none() => {
            toast(st, format!("Slot {n} is empty"));
        }
        SlotAction::Load => {
            if s.load_slot(n) {
                close_slots(st, ui);
                resume_game(st, ui);
            }
        }
    }
}

/// Leave the pause menu for the game.
fn resume_game(st: &mut State, ui: &ComponentInstance) {
    if let Some(s) = st.session.as_mut()
        && s.status() == Status::Paused
    {
        s.toggle_pause();
    }
    st.hold_until_release = true;
    st.screen = Screen::Playing;
    st.clock.start(ui);
    st.audio.resume();
    st.audio_fill.reset();
    ui.window().request_redraw();
}

/// End the game, and go back to where it was started from.
fn quit_game(st: &mut State, ui: &ComponentInstance) {
    if let Some(mut s) = st.session.take() {
        // Only what's about its last saves.
        s.take_notices();
        s.shutdown();
        st.toasts.extend(s.take_notices());
        st.toasts_added = true;
    }
    st.clock.stop();
    st.audio.pause();
    // It may have left a new picture.
    st.pictures = None;
    set_nav_row(st, ui, ROW_CONTENT);
    match st.came_from.clone() {
        CameFrom::Settings(page, sub, item, from) => {
            open_settings(st, ui, from);
            (st.settings_page, st.settings_sub, st.settings_item) = (page, sub, item);
            set_nav_row(st, ui, ROW_CONTENT);
            show_settings(st, ui);
        }
        CameFrom::Screen(Screen::Library) => {
            st.screen = Screen::Library;
            let keep = selected_location(st);
            refresh_library(st, ui, keep);
        }
        // Played from the search, its results can be in another order now.
        CameFrom::Screen(Screen::Search) => {
            st.screen = Screen::Search;
            let at = st.search_result.and_then(|i| st.browse.shown.get(i)).map(|&e| st.entries[e].location.clone());
            refresh_library(st, ui, at.clone());
            st.search_result = at.map(|_| st.selected);
            show_search(st, ui);
        }
        // Home, where it's now the last game played.
        CameFrom::Screen(_) => show_tv_home_screen(st, ui),
    }
}

/// The app may be killed from here on. Pause the game behind its menu, so
/// it waits when the app comes back, and save everything.
fn suspend(st: &mut State) {
    players::count_time(st, false);
    if st.screen == Screen::Playing {
        if let Some(s) = st.session.as_mut()
            && s.status() != Status::Paused
        {
            s.toggle_pause();
        }
        st.menu_item = 0;
        st.screen = Screen::Paused;
        st.clock.stop();
        log::info!("suspended: game paused");
    }
    st.audio.pause();
    st.input.set_rumble(0.0);
    if let Some(s) = st.session.as_mut() {
        s.shutdown();
    }
}

/// Work out what the library shows after the games, filter or search
/// changed, and give it to the skin. The selection stays on the game at
/// `keep` where it's still shown, else goes to the first.
fn refresh_library(st: &mut State, ui: &ComponentInstance, keep: Option<String>) {
    st.browse.refresh(&st.entries, &st.played);
    // Nothing typed yet: the games played last are the likely ones.
    if st.places && st.screen == Screen::Search && st.browse.system.is_none() && st.browse.query.trim().is_empty() && st.played.any_played() {
        st.browse.shown = recent_entries(st);
    }
    let kind = match st.browse.kind {
        _ if st.browse.kinds.len() < 2 => "",
        None => "All kinds",
        Some(k) => k.plural(),
    };
    skin::set_if_changed(ui, "library-kind", Value::String(kind.into()));
    st.selected = keep
        .and_then(|loc| {
            st.browse
                .shown
                .iter()
                .position(|&i| st.entries[i].location == loc)
        })
        .unwrap_or(0);
    // Played times are in milliseconds; 4:3 has room for the short units.
    let now = SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as u64);
    let short = st.compact;
    let pictures = st.pictures.get_or_insert_with(|| load_pictures(&st.paths));
    let games: Vec<Value> = st
        .browse
        .shown
        .iter()
        .map(|&i| {
            let e = &st.entries[i];
            let key = e.files_key();
            let thumb = pictures.get(&key).cloned().unwrap_or_default();
            skin::game(
                &e.title,
                e.system_name(),
                e.in_color(),
                thumb,
                &monogram(&e.title),
                e.region(),
                st.played.is_favorite(&key),
                &played_when(st.played.last_played(&key), now, short),
            )
        })
        .collect();
    skin::set(
        ui,
        "games",
        Value::Model(ModelRc::new(VecModel::from(games))),
    );
    let labels: Vec<String> = st.browse.shown.iter().map(|&i| st.entries[i].label.clone()).collect();
    skin::set(ui, "game-labels", skin::strings(&labels));
    // For the color mark's key in the hint bar.
    let in_color = st
        .browse
        .shown
        .iter()
        .any(|&i| st.entries[i].in_color());
    skin::set_if_changed(ui, "games-in-color", Value::Bool(in_color));
    let counts: Vec<Value> = filter_counts(st)
        .into_iter()
        .map(|n| Value::Number(n as f64))
        .collect();
    skin::set(ui, "system-counts", skin::model(counts));
    let folders = st.folders.as_ref();
    let status = if !st.browse.shown.is_empty() {
        ""
    } else if !st.entries.is_empty() {
        "No games match."
    } else if st.scan.is_some() {
        "Looking for games…"
    } else if folders.folder_count() > 0 {
        "There are no games in your game folders yet. Add games to them, or add another folder."
    } else {
        "Add the folder your games are in. Tessera looks in the folders inside it too."
    };
    skin::set(ui, "library-status", Value::String(status.into()));
    // The desktop's dialog only shows on the empty library; Android's picker
    // stays in the library's top bar and on Start.
    let can_add = folders.can_add() || st.entries.is_empty() && can_add_game_folder(st);
    skin::set(ui, "can-add-folders", Value::Bool(can_add));
    skin::set(ui, "can-open-files", Value::Bool(st.pick_file.is_some()));
    skin::set(ui, "systems", skin::strings(&st.browse.filters.iter().map(|f| f.name().to_string()).collect::<Vec<_>>()));
    // B goes back to the systems (or the TV home) only when there are some.
    skin::set(ui, "library-back", Value::Bool(!no_systems(st)));
    skin::set(ui, "system-filter", Value::Number(st.browse.filter as f64));
    skin::set(ui, "search", Value::String(st.browse.query.as_str().into()));
    skin::set(
        ui,
        "library-view",
        Value::Number(st.config.general.library_view as i32 as f64),
    );
    skin::set_number_if_changed(ui, "selected", st.selected as f64);
}

/// Show what a scan found, keeping the selection on the same game where it's
/// still there. The first one also starts the autostart game.
fn show_entries(st: &mut State, ui: &ComponentInstance, entries: Vec<Entry>) {
    // Usually nothing changed (the scan after showing the last listing):
    // leave the skin's grid alone then.
    let same = !entries.is_empty()
        && entries.len() == st.entries.len()
        && entries
            .iter()
            .zip(&st.entries)
            .all(|(a, b)| a.location == b.location && a.system == b.system && a.title == b.title && a.label == b.label);
    if !same {
        let keep = selected_location(st);
        st.entries = entries;
        refresh_library(st, ui, keep);
    }
    if let Some(want) = st.autostart.take() {
        let found = st
            .browse
            .shown
            .iter()
            .position(|&i| st.entries[i].title.to_lowercase().contains(&want));
        match found {
            // Opened by the next input tick.
            Some(i) => st.clicked = Some(i),
            None => log::warn!("autostart: no game title contains {want:?}"),
        }
    }
}

/// Start shown game `i`.
fn open_game(st: &mut State, ui: &ComponentInstance, i: usize) {
    let Some(entry) = st.browse.shown.get(i).map(|&e| st.entries[e].clone()) else {
        return;
    };
    start_game(st, ui, link::Game::entry(&entry));
}

/// Start a game from a file outside the library: one dropped on the window.
fn open_file(st: &mut State, ui: &ComponentInstance, path: &Path) {
    let name = path.file_name().map_or_else(
        || path.display().to_string(),
        |n| n.to_string_lossy().into_owned(),
    );
    let from = link::GameFrom::File(path.to_path_buf());
    start_game(st, ui, link::Game { title: String::new(), name, system: String::new(), from });
}

/// The key of an unpacked game's files ([`GameFiles::key`](tessera_session::storage::GameFiles::key)).
fn key_of(kind: SystemKind, file: &tessera_loader::GameFile) -> String {
    tessera_session::storage::GameFiles::new(kind.game_system(file).id, &file.name).key
}

/// Start a game (its title and system "" if unknown) in place of any
/// running.
fn start_game(st: &mut State, ui: &ComponentInstance, game: link::Game) {
    // A Neo Geo's tens of megabytes of chips hold the app up as they're
    // unpacked: say so first.
    if game.system == SystemKind::NeoGeo.label() {
        toast(st, format!("{STARTING}{}", game.title));
        st.starting = Some((game, 4));
        ui.window().request_redraw();
    } else {
        start_loaded(st, ui, game);
    }
}

const STARTING: &str = "Starting ";

fn start_loaded(st: &mut State, ui: &ComponentInstance, mut game: link::Game) {
    st.starting = None;
    st.toasts.retain(|t| !t.text.starts_with(STARTING));
    st.toasts_added = true;
    if st.moving.is_some() {
        toast(st, MOVING.into());
        return;
    }
    if !folder_away(st) && st.shared.gone() {
        leave_folder(st, ui);
    }
    let name = game.name.clone();
    let name = name.as_str();
    // A disc is read in pieces, never whole.
    // But a name that says nothing (`.bin`) is a cartridge's when the
    // library found one in it.
    let cartridge = tessera_loader::is_nameless(name) && GameSystem::by_id(&game.system).is_some_and(|s| !s.kind.uses_discs());
    let loaded = if let link::GameFrom::Firmware(kind, i) = game.from {
        tessera_loader::firmware_alone(kind, i).ok_or_else(|| anyhow::anyhow!("its firmware doesn't start by itself"))
    } else {
        game.from.load(st, name, tessera_loader::disc::is_disc(name) && !cartridge)
    };
    let loaded = match loaded {
        Ok(l) => l,
        Err(e) => {
            log::error!("could not start {name}: {e:#}");
            let title = if game.title.is_empty() { name } else { &game.title };
            toast(st, match e.downcast_ref() {
                Some(e @ tessera_loader::LoadError::NotPlayableYet { .. }) => e.to_string(),
                _ => format!("Could not start {title}"),
            });
            return;
        }
    };
    // Back from it, the caret is on the screen, not on the icon that led to it.
    set_nav_row(st, ui, ROW_CONTENT);
    // The library's name for the game; a file opened on its own gets the
    // one it would have there.
    if game.title.is_empty() {
        game.title = library::file_title(&loaded.file.name).unwrap_or_else(|| loaded.title.clone());
    }
    let link::Game { title, system, .. } = &game;
    let key = key_of(loaded.kind, &loaded.file);
    by_system::sort_one(st, &key);
    let mut loaded = loaded;
    fill_slot(st, &mut loaded, &key);
    let session = Session::new(loaded, st.paths.clone(), st.config.clone());
    // Not started, rather than a black screen: BIOS files says where firmware
    // goes. Nothing of the session is kept.
    if let Some(what) = session.missing_firmware() {
        log::warn!("not starting {name}: it needs {what}");
        toast(st, format!("{title} needs {what} (see BIOS files in Settings)"));
        return;
    }
    players::count_time(st, false);
    link::forget_others(st);
    // Named as its saves are: after the game inside its zip, if any.
    st.played.started(&key);
    log::info!(
        "playing {:?} on {} @ {:.4} fps",
        session.title(),
        session.info().name,
        session.info().frame_rate
    );
    st.game_title = title.clone();
    skin::set(
        ui,
        "game-title",
        Value::String(st.game_title.as_str().into()),
    );
    st.game_system = if system.is_empty() {
        session.info().name
    } else {
        system
    }
    .to_string();
    skin::set(
        ui,
        "game-system",
        Value::String(st.game_system.as_str().into()),
    );
    if let Some(mut old) = st.session.replace(session) {
        old.shutdown();
    }
    st.game = Some(game);
    // A handheld has no other.
    st.keyboard = keyboard::OnScreen::new(cfg!(target_os = "android"));
    st.touch_laid_out_for = None;
    rebuild_mapper(st);
    match st.screen {
        // One game in place of another: from where the first was.
        Screen::Playing | Screen::Paused | Screen::Typing => {}
        Screen::Settings if st.settings_from == Screen::Paused => {}
        Screen::Settings => st.came_from = CameFrom::Settings(st.settings_page, st.settings_sub.clone(), st.settings_item, st.settings_from),
        screen => st.came_from = CameFrom::Screen(screen),
    }
    st.screen = Screen::Playing;
    st.hold_until_release = true;
    st.stats.reset();
    st.clock.start(ui);
    st.audio.resume();
    st.audio_fill.reset();
    // Start the render loop; the frame hook keeps it going.
    ui.window().request_redraw();
}

/// Before Slint draws a frame: run the game up to now and draw its picture.
fn frame_hook(st: &mut State, ui: &ComponentInstance, pass: &mut GamePass) {
    let still = still_shown(st);
    sync_shader(st, pass, still);
    if still.is_some()
        && let Some((id, Some(fb))) = &st.still
    {
        if std::mem::take(&mut st.skin_needs_picture) {
            pass.new_picture();
        }
        let kind = SystemKind::ALL.iter().find(|k| k.info().id == *id);
        let original = kind.map_or(1.0, |k| k.info().pixel_aspect);
        // The PlayStation's pictures fill a 4:3 screen, whatever their size.
        let now = match *id {
            "psx" => 4.0 / 3.0 * fb.height as f32 / fb.width as f32,
            _ => original,
        };
        let aspect = st.config.video.aspect.of(original, now, (fb.width, fb.height));
        let size = ui.window().size();
        let p = pass.draw(fb, None, (size.width, size.height), st.crt, st.config.video.scaling, aspect);
        return place_picture(ui, &mut st.stats, p);
    }
    let mut others = link::other_inputs(st, st.screen == Screen::Playing);
    let Some(session) = st.session.as_mut() else {
        return;
    };
    let tick = st.clock.tick();
    st.frame_gap = Some((tick.elapsed, tick.display_hz));
    session.set_display_rate(tick.display_hz);
    let latency = st.config.audio.latency_ms;
    if st.screen == Screen::Playing {
        let primed = audio::prime(&mut st.audio, latency);
        // Measured before this frame's audio is queued, as the resampler
        // sees it.
        st.audio_fill.record(&mut st.audio, latency, primed);
    }
    let mut pad = st.pad;
    if !session.system().uses_left_stick() {
        for p in std::iter::once(&mut pad).chain(others.iter_mut().flatten()) {
            *p = p.stick_as_dpad();
        }
    }
    session.set_other_inputs(others);
    let new_frame = session.update(tick.elapsed, &pad, &mut st.audio);
    st.clock.record(new_frame);

    let window = ui.window();
    let size = window.size();
    if std::mem::take(&mut st.skin_needs_picture) {
        pass.new_picture();
    }
    // A system drawing on the GPU (its setting) leaves its picture there.
    let id = session.info().id;
    let hw = pass.hardware(id, session.hardware_video());
    let session = st.session.as_ref().unwrap();
    let aspect = shown_aspect(st, session);
    // Above the system's keyboard, while that's on the screen.
    let rows = session.system().keyboard();
    let taken = if st.keyboard.shown { keyboard::height(rows, size.height as f32 / window.scale_factor()) } else { 0.0 };
    let above = size.height - (taken * window.scale_factor()) as u32;
    let p = pass.draw(
        session.framebuffer(),
        hw.as_ref(),
        (size.width, above),
        st.crt,
        st.config.video.scaling,
        aspect,
    );
    place_picture(ui, &mut st.stats, p);
    if st.screen == Screen::Playing && st.clock.needs_redraw_requests() {
        window.request_redraw();
    }
}

/// Give the skin the picture the game pass drew, and where it goes.
fn place_picture(ui: &ComponentInstance, stats: &mut stats::Stats, placed: Option<game_pass::Placement>) {
    let Some(p) = placed else {
        return;
    };
    let sf = ui.window().scale_factor();
    stats.picture(p.w, p.h);
    if let Some(img) = p.new_image {
        log::info!("game image {}x{} at ({}, {})", p.w, p.h, p.x, p.y);
        skin::set(ui, "frame", Value::Image(img));
    }
    // The skin works in logical pixels; these convert back to whole
    // physical pixels, so the image is shown 1:1.
    skin::set_number_if_changed(ui, "frame-x", (p.x as f32 / sf) as f64);
    skin::set_number_if_changed(ui, "frame-y", (p.y as f32 / sf) as f64);
    skin::set_number_if_changed(ui, "frame-width", (p.w as f32 / sf) as f64);
    skin::set_number_if_changed(ui, "frame-height", (p.h as f32 / sf) as f64);
}

/// Give the game pass the shader the config sets for the game being played,
/// or for the system whose `still` is shown instead (loading it when it changes, or its files do) and the parameter values.
fn sync_shader(st: &mut State, pass: &mut GamePass, still: Option<&'static str>) {
    let playing = st.session.as_ref().map(|s| (s.info().id, s.game().to_string()));
    let (system, game) = match (still, playing) {
        (Some(id), playing) => (id, playing.filter(|p| p.0 == id).map(|p| p.1)),
        (None, Some((id, game))) => (id, Some(game)),
        (None, None) => return,
    };
    let game = game.as_deref();
    let rel = shaders::preset(&st.config, system, game).0;
    let now = Instant::now();
    let same = st.shader_given.as_ref().is_some_and(|(r, _)| *r == rel);
    // Someone editing the preset: look for changes once a second.
    let edited = same && now.duration_since(st.shader_checked) >= FOLDER_CHECK_INTERVAL && {
        st.shader_checked = now;
        let given = st.shader_given.as_ref().and_then(|(_, m)| *m);
        shaders::path(&st.paths.shaders, &rel).and_then(|p| shaders::modified(&p)) != given
    };
    if !same || edited {
        let path = shaders::path(&st.paths.shaders, &rel);
        let modified = path.as_deref().and_then(shaders::modified);
        let loaded = shaders::load(path.as_deref()).and_then(|p| pass.load_preset(p, &rel));
        if let Err(e) = loaded {
            log::error!("shader: {e}");
        }
        if edited {
            st.shader_params.borrow_mut().remove(&rel);
        }
        st.shader_given = Some((rel.clone(), modified));
        st.shader_values.clear();
    }
    if pass.has_preset() {
        let params = shader_params(st, &rel);
        let values = shaders::values(&st.config, system, game, &params);
        if values != st.shader_values {
            pass.set_parameters(&values);
            st.shader_values = values;
        }
    }
}

/// Every game's newest picture (see [`library::pictures`]), decoded.
fn load_pictures(paths: &Paths) -> HashMap<String, slint::Image> {
    let start = Instant::now();
    let pictures: HashMap<String, slint::Image> = library::pictures(paths)
        .into_iter()
        .filter_map(|(key, path)| match slint::Image::load_from_path(&path) {
            Ok(image) => Some((key, image)),
            Err(_) => {
                log::warn!("cannot load the picture {}", path.display());
                None
            }
        })
        .collect();
    log::info!(
        "library: {} pictures loaded in {:.2}s",
        pictures.len(),
        start.elapsed().as_secs_f64()
    );
    pictures
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_slots_files_have_the_games_own_first() {
        let mut files: Vec<String> =
            ["Actraiser (Japan).7z", "Same Game - Chara Cassette (Japan) (ROM).7z", "Same Game - Chara Data Shuu (Japan) (ROM).7z", "Sameshima (Japan).7z", "Wild Guns (Japan).7z"].map(String::from).to_vec();
        super::slot_order(&mut files, "Same Game (Japan)");
        assert_eq!(files[0], "Same Game - Chara Cassette (Japan) (ROM).7z");
        assert_eq!(files[1], "Same Game - Chara Data Shuu (Japan) (ROM).7z");
        // The rest as they were: a few letters in common say nothing.
        assert_eq!(&files[2..], ["Actraiser (Japan).7z", "Sameshima (Japan).7z", "Wild Guns (Japan).7z"]);
    }

    use super::*;

    #[test]
    fn a_blank_picture_is_one_color() {
        assert!(is_blank(&[]));
        assert!(is_blank(&[1, 2, 3, 255, 1, 2, 3, 255]));
        assert!(!is_blank(&[1, 2, 3, 255, 1, 2, 4, 255]));
    }

    #[test]
    fn notices_get_their_icons() {
        assert_eq!(toast_icon("Saved to slot 2"), "check");
        assert_eq!(toast_icon("Paused"), "pause");
        assert_eq!(toast_icon("Could not start Tetris"), "alert");
        assert_eq!(toast_icon("Save failed: disk full"), "alert");
        assert_eq!(toast_icon("SuperGrafx games can't be played yet"), "alert");
        assert_eq!(toast_icon("Xbox Controller connected"), "");
    }

    #[test]
    fn the_bar_goes_on_from_the_tabs_to_its_icons() {
        let walk = |icons: u8, right: bool, from: (usize, u8), steps: usize| {
            (0..steps).fold(from, |(tab, icon), _| bar_step(tab, icon, icons, right))
        };
        assert_eq!(walk(ICON_PLAYER, true, (0, 0), 2), (2, 0), "Home to All games");
        assert_eq!(walk(ICON_PLAYER, true, (0, 0), 3), (2, ICON_SEARCH));
        assert_eq!(walk(ICON_PLAYER, true, (0, 0), 9), (2, ICON_PLAYER), "stops at the last");
        assert_eq!(walk(ICON_SETTINGS, true, (0, 0), 9), (2, ICON_SETTINGS), "one player");
        assert_eq!(walk(0, true, (0, 0), 9), (2, 0), "a skin without them");
        assert_eq!(walk(ICON_PLAYER, false, (2, ICON_PLAYER), 3), (2, 0), "back to All games");
        assert_eq!(walk(ICON_PLAYER, false, (2, ICON_PLAYER), 9), (0, 0));
    }

    #[test]
    fn the_library_skins_caret_goes_everywhere_and_back() {
        use NavAction::*;
        let bar = |b: &[&str]| b.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        // Three filters, from the first game: the caret after `moves`.
        let walk = |own: &OwnLibrary, moves: &[NavAction]| {
            let start = LibraryCaret { row: ROW_CONTENT, icon: 0, filter: 0 };
            let c = moves.iter().fold(start, |c, &a| own.step(c, 3, (true, true), a).unwrap_or(c));
            (c.row, c.icon, c.filter)
        };
        let side = OwnLibrary { side: true, bar: bar(&["search", "view", "open-file"]) };
        assert_eq!(walk(&side, &[Left]), (ROW_TABS, 0, 0), "Left to the sidebar");
        assert_eq!(walk(&side, &[Left, Down, Down]), (ROW_TABS, 0, 2), "along its filters");
        assert_eq!(walk(&side, &[Left, Down, Down, Down, Down]), (ROW_TABS, 1, 2), "to Settings");
        assert_eq!(walk(&side, &[Left, Down, Down, Down, Up, Up]), (ROW_TABS, 0, 1));
        assert_eq!(walk(&side, &[Left, Up, Right]), (ROW_CONTENT, 0, 0));
        assert_eq!(walk(&side, &[Up]), (ROW_BAR, 1, 0), "Up to the search");
        assert_eq!(walk(&side, &[Up, Right, Right, Right]), (ROW_BAR, 3, 0), "stops at the last");
        assert_eq!(walk(&side, &[Up, Right, Left, Left]), (ROW_TABS, 0, 0));
        assert_eq!(walk(&side, &[Up, Down]), (ROW_CONTENT, 0, 0));
        assert_eq!(walk(&side, &[Up, Right, Back]), (ROW_CONTENT, 0, 0));
        let chips = OwnLibrary { side: false, bar: bar(&["search", "settings"]) };
        assert_eq!(walk(&chips, &[Left]), (ROW_CONTENT, 0, 0), "nothing on the left");
        assert_eq!(walk(&chips, &[Up, Right, Right, Right]), (ROW_TABS, 0, 2));
        assert_eq!(walk(&chips, &[Up, Up, Right, Right]), (ROW_BAR, 2, 0));
        assert_eq!(walk(&chips, &[Up, Up, Left, Down, Down]), (ROW_CONTENT, 0, 0));
        // Inside the grid, moves are the games'.
        let game = LibraryCaret { row: ROW_CONTENT, icon: 0, filter: 0 };
        assert_eq!(side.step(game, 3, (false, false), Left), None);
        assert_eq!(side.step(game, 3, (false, false), Up), None);
    }

    #[test]
    fn the_search_keyboard_moves_as_drawn() {
        use NavAction::*;
        assert_eq!(search_key_move(0, Down), 10, "1 down to q");
        assert_eq!(search_key_move(30, Down), KEY_SPACE, "z down to Space");
        assert_eq!(search_key_move(38, Down), KEY_DONE, ". down to Done");
        assert_eq!(
            search_key_move(KEY_DELETE, Up),
            34,
            "Delete up to its first column"
        );
        assert_eq!(search_key_move(KEY_SPACE, Left), KEY_SPACE);
        assert_eq!(search_key_move(KEY_CLEAR, Right), KEY_DONE);
        assert_eq!(search_key_move(5, Up), 5, "the top row stays");
        assert_eq!(search_key_move(9, Right), 9);
        assert_eq!(SEARCH_KEYS.chars().count(), KEY_SPACE);
    }

    #[test]
    fn bindings_two_to_a_row_move_as_a_grid() {
        let bind = |a| {
            BindRow::Bind(bindings::Row {
                action: a,
                label: String::new(),
            })
        };
        use tessera_session::input::Action as A;
        let page = BindPage {
            rows: vec![
                BindRow::Profile,
                bind(A::Up),
                bind(A::Down),
                bind(A::Left),
                bind(A::Right),
                bind(A::Start),
                BindRow::NewProfile,
            ],
            system: None,
            profile: None,
        };
        let mv = |i, a| bind_grid_move(&page, i, a);
        assert_eq!(
            mv(1, NavAction::Down),
            Some(3),
            "Up to the binding under it"
        );
        assert_eq!(mv(1, NavAction::Right), Some(2));
        assert_eq!(mv(2, NavAction::Right), Some(2), "the grid's edge");
        assert_eq!(mv(2, NavAction::Up), Some(0), "out of the grid, up");
        assert_eq!(
            mv(4, NavAction::Down),
            Some(6),
            "no binding under it: the button"
        );
        assert_eq!(
            mv(0, NavAction::Up),
            Some(6),
            "Profile up to the button by the heading"
        );
        assert_eq!(mv(6, NavAction::Down), Some(0), "and back down to Profile");
        assert_eq!(
            mv(0, NavAction::Down),
            None,
            "outside the grid: the usual move"
        );
    }

    #[test]
    fn hints_name_the_buttons_of_the_controllers_maker() {
        for (name, glyphs) in [
            ("PS5 Controller", "playstation"),
            ("DualSense Wireless Controller", "playstation"),
            ("Wireless Controller", "playstation"),
            ("Nintendo Switch Pro Controller", "nintendo"),
            ("Joy-Con (L/R)", "nintendo"),
            ("Xbox Wireless Controller", "xbox"),
            ("Xbox Series X Controller", "xbox"),
            ("8BitDo Ultimate", "xbox"),
        ] {
            assert_eq!(glyphs_for(name), glyphs, "{name}");
        }
    }

    #[test]
    fn monograms_are_initials_or_the_leading_number() {
        assert_eq!(monogram("Super Mario Land"), "SM");
        assert_eq!(monogram("libbet"), "L");
        assert_eq!(monogram("007 - The World is Not Enough"), "007");
        assert_eq!(monogram("10-Pin Bowling"), "10");
        assert_eq!(monogram("102 Dalmatians - Puppies to the Rescue"), "102");
        assert_eq!(monogram("1942"), "1942");
        assert_eq!(monogram("123456 Demo"), "1234");
        assert_eq!(monogram("  "), "");
    }

    #[test]
    fn screens_scale_the_design_to_fit() {
        // The Retroid Pocket 5 and a 1080p monitor: 1080p, upright or not.
        assert_eq!(screen_scale(1920, 1080), 1.5);
        assert_eq!(screen_scale(1080, 1920), 1.5);
        // A phone, and an ultrawide: the height decides, the rest is width.
        assert_eq!(screen_scale(2400, 1080), 1.5);
        assert_eq!(screen_scale(2560, 1080), 1.5);
        // 1440p and 4K.
        assert_eq!(screen_scale(2560, 1440), 2.0);
        assert_eq!(screen_scale(3840, 2160), 3.0);
        // A 4:3 screen: the width decides.
        assert_eq!(screen_scale(1600, 1200), 1.25);
        // Smaller than the design: scaled down, but never below 0.75.
        assert_eq!(screen_scale(960, 540), 0.75);
        assert_eq!(screen_scale(1024, 768), 0.8);
        assert_eq!(screen_scale(640, 360), 0.75);
        // A small 4:3 screen keeps 1 and takes the compact sizes.
        assert_eq!(screen_scale(640, 480), 1.0);
        assert_eq!(screen_scale(800, 600), 1.0);
    }

    #[test]
    fn small_four_three_screens_get_the_tighter_sizes() {
        assert!(small_four_three((640.0, 480.0)));
        assert!(small_four_three((800.0, 600.0)));
        assert!(!small_four_three((1024.0, 768.0)), "4:3 but big");
        assert!(!small_four_three((800.0, 450.0)), "a 16:9 handheld");
        assert!(!small_four_three((480.0, 640.0)), "upright");
    }

    #[test]
    fn the_window_items_follow_the_window() {
        use MenuItem::*;
        let window_items = |settings| -> Vec<MenuItem> {
            menu_for(false, false, true, settings)
                .into_iter()
                .filter(|m| matches!(m, WindowSize | Picture | Fullscreen | Borderless))
                .collect()
        };
        // A window: its size; the rest is in Settings.
        assert_eq!(window_items(true), [WindowSize]);
        assert_eq!(window_items(false), [WindowSize, Fullscreen, Borderless]);
        // Without one (Android), the picture's scaling.
        assert_eq!(menu_for(false, false, false, true), [Resume, Cheats, Recordings, Settings, Picture, Reset, Quit]);
    }

    #[test]
    fn save_states_only_with_a_slots_screen() {
        assert_eq!(
            menu_for(true, false, false, false),
            [
                MenuItem::Resume,
                MenuItem::SaveState,
                MenuItem::LoadState,
                MenuItem::Picture,
                MenuItem::Reset,
                MenuItem::Quit
            ]
        );
        assert_eq!(
            menu_for(false, false, false, false),
            [MenuItem::Resume, MenuItem::Picture, MenuItem::Reset, MenuItem::Quit]
        );
        // Arranging the on-screen gamepad, once the screen's been touched.
        assert_eq!(
            menu_for(false, true, false, false),
            [
                MenuItem::Resume,
                MenuItem::TouchControls,
                MenuItem::Picture,
                MenuItem::Reset,
                MenuItem::Quit
            ]
        );
    }

    #[test]
    fn cheats_are_typed_on_the_search_keys() {
        assert_eq!(TYPING_KEYS.len(), SEARCH_KEYS.len(), "the same keyboard");
        let mut t = Typing::new();
        for c in "00a-17b+c123=05".chars() {
            t.press(TYPING_KEYS.find(c).unwrap());
        }
        assert_eq!(t.text, "00A-17B+C123=05", "codes are in capitals");
        t.press(KEY_DELETE);
        assert_eq!(t.text, "00A-17B+C123=0");
        let mut t = Typing { code: Some(t.text), ..Typing::new() };
        for k in [17, KEY_SPACE, 17] {
            t.press(k);
        }
        assert_eq!(t.text, "I i", "names start with one");
        t.press(KEY_CLEAR);
        assert_eq!(t.text, "");
    }

    #[test]
    fn window_sizes_are_multiples_that_fit_the_monitor() {
        let gb = (160, 144);
        // 1080p: from 3x (the first at least 400 high) up to 6x (864 high)
        // with room for a title bar; 7x (1008) only when borderless.
        let sizes = window_presets(gb, Some((1920, 1080)), false);
        assert_eq!(sizes.first(), Some(&(480, 432)));
        assert_eq!(sizes.last(), Some(&(960, 864)));
        assert_eq!(window_presets(gb, Some((1920, 1080)), true).len(), 5);
        // Always one; without a monitor, up to 6x.
        assert_eq!(window_presets(gb, Some((100, 100)), false), [(480, 432)]);
        assert_eq!(window_presets(gb, None, false).len(), 4);
    }

    #[test]
    fn tv_meta_says_the_last_save_or_play() {
        let min = 60_000;
        let day = 24 * 60 * min;
        let now = 10 * day;
        assert_eq!(
            tv_meta(now - 5 * min, Some((2, now - 1000)), now),
            "Saved to slot 2 just now"
        );
        assert_eq!(
            tv_meta(now - 4 * day, Some((3, now - 3 * day)), now),
            "Saved to slot 3, 3 days ago"
        );
        assert_eq!(
            tv_meta(now - 30 * 60 * min, Some((1, now - 2 * day)), now),
            "Played yesterday"
        );
        assert_eq!(tv_meta(now - 2 * min, None, now), "Played 2 minutes ago");
    }

    #[test]
    fn a_heading_is_over_the_first_row_of_its_group() {
        assert_eq!(first_of_each(&["", "A", "A", "B", "", "A"]), ["", "A", "", "B", "", "A"]);
        assert!(first_of_each(&[]).is_empty());
    }

    #[test]
    fn slot_times_in_words() {
        assert_eq!(ago(5), "Just now");
        assert_eq!(ago(60), "1 minute ago");
        assert_eq!(ago(125), "2 minutes ago");
        assert_eq!(ago(3600), "1 hour ago");
        assert_eq!(ago(3 * 86_400 + 5), "3 days ago");
        assert_eq!(ago(30 * 3600), "Yesterday");
        assert_eq!(ago(8 * 86_400), "Last week");
        assert_eq!(ago(15 * 86_400), "2 weeks ago");
        assert_eq!(ago(70 * 86_400), "2 months ago");
        assert_eq!(ago(400 * 86_400), "1 year ago");
        assert_eq!(ago_in(12 * 60, true), "12 min ago");
        assert_eq!(ago_in(3 * 3600, true), "3 hr ago");
        assert_eq!(ago_in(3 * 86_400, true), "3 days ago");
        assert_eq!(ago_in(15 * 86_400, true), "2 wk ago");
        assert_eq!(played_when(None, 5_000, false), "—");
        assert_eq!(played_when(Some(1_000), 61_000, false), "1 minute ago");
    }
}
