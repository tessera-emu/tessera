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
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};

use anyhow::{Context, Result, anyhow};
use slint::{ComponentHandle, ModelRc, VecModel};
use slint_interpreter::{ComponentInstance, Value};
use tessera_core::InputState;
use tessera_session::input::Action;
use tessera_session::nav::{self, NavAction, NavInput};
use tessera_session::{Config, InputMapper, Notice, Session, Status};

mod audio;
mod game_pass;
pub mod gpu;
pub mod input;
pub mod library;
mod pacing;
pub mod skin;

pub use audio::NullAudio;
pub use input::{InputFrame, InputSource};
pub use library::{DirFolders, FoundFile, GameFolders};
pub use pacing::VsyncSource;
pub use skin::SkinSource;
pub use tessera_platform::AudioOutput;
pub use tessera_session::Paths;

use game_pass::GamePass;
use library::Entry;
use pacing::FrameClock;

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
    /// Display vsync timestamps, where the platform has them (Android).
    /// Without one, frames are driven by continuous redraws.
    pub vsync: Option<std::sync::Arc<dyn VsyncSource>>,
    /// Keyboards and controllers.
    pub input: Box<dyn InputSource>,
    /// Where sound goes: one stream, open for the app's lifetime. The
    /// session resamples each game's audio to its rate. [`NullAudio`] if
    /// the platform's output can't be opened.
    pub audio: Box<dyn AudioOutput>,
}

/// The skin's `screen` property.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Screen {
    Library = 0,
    Playing = 1,
    Paused = 2,
}

/// The pause menu. The full in-game menu (save slots, settings) is
/// milestone 3.3.
#[derive(Clone, Copy, PartialEq)]
enum MenuItem {
    Resume,
    Reset,
    Quit,
}

const MENU: [MenuItem; 3] = [MenuItem::Resume, MenuItem::Reset, MenuItem::Quit];

fn menu_labels() -> Vec<String> {
    MENU.iter()
        .map(|m| match m {
            MenuItem::Resume => "Resume",
            MenuItem::Reset => "Reset",
            MenuItem::Quit => "Quit to library",
        })
        .map(String::from)
        .collect()
}

struct State {
    folders: Arc<dyn GameFolders>,
    entries: Vec<Entry>,
    /// The library being listed again, if it is.
    scan: Option<library::Scan>,
    /// When the library last checked its folders for changes.
    folders_checked: Instant,
    /// Part of a title to start once the first scan is done (lower case).
    autostart: Option<String>,
    /// Start was held at the last input tick (it adds a folder on the
    /// library screen).
    start_held: bool,
    /// The skin's add-folder button was tapped or clicked.
    add_folder_clicked: bool,
    paths: Paths,
    config: Config,
    session: Option<Session>,
    audio: audio::Metered,
    audio_fill: audio::FillMonitor,
    screen: Screen,
    /// The selected library entry.
    selected: usize,
    /// The selected pause-menu item.
    menu_item: usize,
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
    /// A notice was added outside the session since the skin was told.
    toasts_added: bool,
}

/// Run the app until its window closes. Slint's backend must already be set
/// up by the shell.
pub fn run(platform: Platform) -> Result<()> {
    let config = Config::load_or_create(&platform.paths.config_file).unwrap_or_else(|e| {
        log::error!(
            "{}: {e}; using defaults (file left untouched)",
            platform.paths.config_file.display()
        );
        Config::default()
    });
    let folders: Arc<dyn GameFolders> = match platform.folders {
        Folders::Dirs(mut dirs) => {
            dirs.extend(config.paths.roms.iter().cloned());
            Arc::new(DirFolders::new(dirs))
        }
        Folders::Platform(f) => Arc::from(f),
    };
    // The window comes up while the games are listed.
    let scan = library::Scan::start(folders.clone());

    let ui = match skin::load(&platform.skin) {
        Ok(ui) => ui,
        Err(e) if !matches!(platform.skin, SkinSource::BuiltIn) => {
            log::error!("{e:#}; using the built-in skin");
            skin::load(&SkinSource::BuiltIn)?
        }
        Err(e) => return Err(e),
    };

    show_library(&ui, &[], folders.as_ref(), true);
    skin::set(&ui, "selected", Value::Number(0.0));
    skin::set(&ui, "screen", Value::Number(Screen::Library as i32 as f64));
    skin::set(&ui, "menu", skin::strings(&menu_labels()));

    let mut input = platform.input;
    input.attach(ui.window());
    let state = Rc::new(RefCell::new(State {
        mapper: InputMapper::new(&config.input.bindings),
        folders,
        entries: Vec::new(),
        scan: Some(scan),
        folders_checked: Instant::now(),
        autostart: platform.autostart.map(|s| s.to_lowercase()),
        start_held: false,
        add_folder_clicked: false,
        paths: platform.paths,
        config,
        session: None,
        audio: audio::Metered::new(platform.audio),
        audio_fill: audio::FillMonitor::new(),
        screen: Screen::Library,
        selected: 0,
        menu_item: 0,
        input,
        nav: NavInput::new(),
        hold_until_release: false,
        clicked: None,
        menu_clicked: None,
        pad: InputState::default(),
        clock: FrameClock::new(platform.vsync),
        crt: false,
        toasts: Vec::new(),
        toasts_added: false,
    }));
    // Silent until a game plays.
    state.borrow_mut().audio.pause();

    // Optional in the skin contract (touch and mouse); the load check has
    // already reported a skin without them.
    {
        let st = state.clone();
        let _ = ui.set_callback("tile-clicked", move |args| {
            if let Some(Value::Number(i)) = args.first() {
                st.borrow_mut().clicked = Some(*i as usize);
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
        let st = state.clone();
        let _ = ui.set_callback("add-folder-clicked", move |_| {
            st.borrow_mut().add_folder_clicked = true;
            Value::Void
        });
    }

    let input_timer = slint::Timer::default();
    {
        let st = state.clone();
        let weak = ui.as_weak();
        input_timer.start(slint::TimerMode::Repeated, INPUT_INTERVAL, move || {
            if let Some(ui) = weak.upgrade() {
                input_tick(&mut st.borrow_mut(), &ui);
            }
        });
    }

    // Emulation and the game pass run in Slint's per-frame rendering hook,
    // on the device Slint renders with.
    {
        let st = state.clone();
        let weak = ui.as_weak();
        let mut pass: Option<GamePass> = None;
        ui.window()
            .set_rendering_notifier(move |rs, api| match (rs, api) {
                (
                    slint::RenderingState::RenderingSetup,
                    slint::GraphicsAPI::WGPU30 { device, queue, .. },
                ) => {
                    pass = Some(GamePass::new(device.clone(), queue.clone()));
                }
                (slint::RenderingState::RenderingSetup, other) => {
                    log::error!("Slint is not rendering with wgpu: {other:?}");
                }
                (slint::RenderingState::BeforeRendering, _) => {
                    if let (Some(pass), Some(ui)) = (pass.as_mut(), weak.upgrade()) {
                        frame_hook(&mut st.borrow_mut(), &ui, pass);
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
    }

    ui.run()?;
    input_timer.stop();
    let mut st = state.borrow_mut();
    st.clock.stop();
    st.input.set_rumble(0.0);
    if let Some(mut s) = st.session.take() {
        s.shutdown();
    }
    // Close the sound stream now. The skin's callbacks and rendering
    // notifier hold this state and can outlive the run: on an Android
    // activity restart, the next run starts in the same process.
    st.audio = audio::Metered::new(Box::new(NullAudio));
    log::info!("app closed");
    Ok(())
}

/// Input, menus and screen changes. Runs every few milliseconds.
fn input_tick(st: &mut State, ui: &ComponentInstance) {
    let was = st.screen;
    let now = Instant::now();
    let frame = st.input.poll();
    let codes = || frame.codes.iter().map(String::as_str);

    let mut actions = st.nav.update(codes(), frame.left_stick, now);
    let (mut pad, hotkeys) = st.mapper.update(codes());
    pad.left_stick = frame.left_stick;
    pad.right_stick = frame.right_stick;
    pad.triggers = frame.triggers;
    if st.hold_until_release {
        st.hold_until_release = !frame.codes.is_empty();
        pad = InputState::default();
    }

    let mut open = st.clicked.take();
    if let Some(i) = st.menu_clicked.take() {
        st.menu_item = i.min(MENU.len() - 1);
        actions.push(NavAction::Accept);
    }

    match st.screen {
        Screen::Library => {
            // Start adds a folder; so does A in an empty library.
            let start = frame.codes.iter().any(|c| c == "Pad:Start");
            let add_folder = std::mem::take(&mut st.add_folder_clicked)
                || (start && !st.start_held)
                || (st.entries.is_empty()
                    && st.scan.is_none()
                    && actions.contains(&NavAction::Accept));
            st.start_held = start;
            if add_folder && st.folders.can_add() {
                log::info!("asking for a game folder");
                st.folders.add_folder();
            }
            if let Some(entries) = st.scan.as_ref().and_then(|s| s.result()) {
                st.scan = None;
                show_entries(st, ui, entries);
            } else if st.scan.is_none()
                && now.duration_since(st.folders_checked) >= FOLDER_CHECK_INTERVAL
            {
                st.folders_checked = now;
                if st.folders.changed() {
                    st.scan = Some(library::Scan::start(st.folders.clone()));
                }
            }
            let columns = skin::get_number(ui, "columns").max(1.0) as usize;
            for a in &actions {
                match a {
                    NavAction::Accept => open = Some(st.selected),
                    NavAction::Back | NavAction::Menu => {}
                    dir => {
                        st.selected = nav::grid_move(st.selected, st.entries.len(), columns, *dir)
                    }
                }
            }
        }
        Screen::Playing => {
            let mut open_menu = actions.contains(&NavAction::Menu);
            if let Some(s) = st.session.as_mut() {
                for ev in hotkeys {
                    if ev.action == Action::Quit {
                        open_menu |= ev.pressed;
                    } else {
                        s.hotkey(ev.action, ev.pressed);
                    }
                }
            }
            if open_menu {
                pause(st, ui, now, &frame);
            }
        }
        Screen::Paused => {
            let (mut resume, mut quit) = (false, false);
            for a in &actions {
                match a {
                    NavAction::Up | NavAction::Down => {
                        st.menu_item = nav::list_move(st.menu_item, MENU.len(), *a)
                    }
                    NavAction::Back | NavAction::Menu => resume = true,
                    NavAction::Accept => match MENU[st.menu_item] {
                        MenuItem::Resume => resume = true,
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
                quit_to_library(st);
            } else if resume {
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
        }
    }

    if let Some(i) = open.filter(|_| st.screen == Screen::Library) {
        st.selected = i;
        open_game(st, ui, i);
        st.nav.swallow(codes(), now);
    }

    st.pad = if st.screen == Screen::Playing {
        pad
    } else {
        InputState::default()
    };
    let rumble = match (&st.session, st.screen) {
        (Some(s), Screen::Playing) => s.system().rumble(),
        _ => 0.0,
    };
    st.input.set_rumble(rumble);

    if st.screen != was {
        log::info!("screen: {was:?} -> {:?}", st.screen);
    }

    // Push changed state to the skin.
    skin::set_number_if_changed(ui, "screen", st.screen as i32 as f64);
    skin::set_number_if_changed(ui, "selected", st.selected as f64);
    skin::set_number_if_changed(ui, "menu-item", st.menu_item as f64);
    update_toasts(st, ui, now);
}

/// How long a notice stays on screen.
const TOAST_TIME: Duration = Duration::from_secs(3);

/// Show the session's notices ("Paused", "Resumed where you left off") for
/// a few seconds each.
fn update_toasts(st: &mut State, ui: &ComponentInstance, now: Instant) {
    let before = st.toasts.len();
    st.toasts.retain(|t| now.duration_since(t.at) < TOAST_TIME);
    let mut changed = st.toasts.len() != before || std::mem::take(&mut st.toasts_added);
    if let Some(s) = st.session.as_mut() {
        let new = s.take_notices();
        changed |= !new.is_empty();
        st.toasts.extend(new);
    }
    if changed {
        let texts: Vec<String> = st.toasts.iter().map(|t| t.text.clone()).collect();
        skin::set(ui, "toasts", skin::strings(&texts));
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
    st.screen = Screen::Paused;
    st.clock.stop();
    st.audio.pause();
    ui.window().request_redraw();
}

fn quit_to_library(st: &mut State) {
    if let Some(mut s) = st.session.take() {
        s.shutdown();
    }
    st.clock.stop();
    st.screen = Screen::Library;
    st.audio.pause();
}

/// The app may be killed from here on. Pause the game behind its menu, so
/// it waits when the app comes back, and save everything.
fn suspend(st: &mut State) {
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

/// Give the skin the library: its games, and a line on what to do when
/// there are none.
fn show_library(
    ui: &ComponentInstance,
    entries: &[Entry],
    folders: &dyn GameFolders,
    scanning: bool,
) {
    let games: Vec<Value> = entries
        .iter()
        .map(|e| skin::game(&e.title, e.system))
        .collect();
    skin::set(
        ui,
        "games",
        Value::Model(ModelRc::new(VecModel::from(games))),
    );
    let status = if !entries.is_empty() {
        ""
    } else if scanning {
        "Looking for games…"
    } else if folders.folder_count() > 0 {
        "No games in the game folders yet."
    } else if folders.can_add() {
        "Choose the folder your games are in."
    } else {
        "No game folders. List them under roms in config.toml, or pass them on the command line."
    };
    skin::set(ui, "library-status", Value::String(status.into()));
    skin::set(ui, "can-add-folders", Value::Bool(folders.can_add()));
}

/// Show a finished scan, keeping the selection on the same game where it's
/// still there. The first one also starts the autostart game.
fn show_entries(st: &mut State, ui: &ComponentInstance, entries: Vec<Entry>) {
    let selected = st.entries.get(st.selected).map(|e| e.location.clone());
    st.entries = entries;
    st.selected = selected
        .and_then(|loc| st.entries.iter().position(|e| e.location == loc))
        .unwrap_or(st.selected)
        .min(st.entries.len().saturating_sub(1));
    show_library(ui, &st.entries, st.folders.as_ref(), false);
    if let Some(want) = st.autostart.take() {
        match st
            .entries
            .iter()
            .position(|e| e.title.to_lowercase().contains(&want))
        {
            // Opened by the next input tick.
            Some(i) => st.clicked = Some(i),
            None => log::warn!("autostart: no game title contains {want:?}"),
        }
    }
}

/// Start library entry `i`.
fn open_game(st: &mut State, ui: &ComponentInstance, i: usize) {
    let Some(entry) = st.entries.get(i).cloned() else {
        return;
    };
    let session = match load(st.folders.as_ref(), &entry, &st.paths, &st.config) {
        Ok(s) => s,
        Err(e) => {
            log::error!("could not start {}: {e:#}", entry.location);
            toast(st, format!("Could not start {}", entry.title));
            return;
        }
    };
    log::info!(
        "playing {:?} on {} @ {:.4} fps",
        session.title(),
        session.info().name,
        session.info().frame_rate
    );
    skin::set(ui, "game-title", Value::String(session.title().into()));
    if let Some(mut old) = st.session.replace(session) {
        old.shutdown();
    }
    st.screen = Screen::Playing;
    st.hold_until_release = true;
    st.clock.start(ui);
    st.audio.resume();
    st.audio_fill.reset();
    // Start the render loop; the frame hook keeps it going.
    ui.window().request_redraw();
}

fn load(
    folders: &dyn GameFolders,
    entry: &Entry,
    paths: &Paths,
    config: &Config,
) -> Result<Session> {
    let data = folders.read(&entry.location).context("reading the file")?;
    let loaded = tessera_loader::load(&entry.name, data)?;
    Ok(Session::new(loaded, paths.clone(), config.clone()))
}

/// Before Slint draws a frame: run the game up to now and draw its picture.
fn frame_hook(st: &mut State, ui: &ComponentInstance, pass: &mut GamePass) {
    let Some(session) = st.session.as_mut() else {
        return;
    };
    let tick = st.clock.tick();
    session.set_display_rate(tick.display_hz);
    let latency = st.config.audio.latency_ms;
    if st.screen == Screen::Playing {
        let primed = audio::prime(&mut st.audio, latency);
        // Measured before this frame's audio is queued, as the resampler
        // sees it.
        st.audio_fill.record(&mut st.audio, latency, primed);
    }
    let new_frame = session.update(tick.elapsed, &st.pad, &mut st.audio);
    st.clock.record(new_frame);

    let window = ui.window();
    let size = window.size();
    let sf = window.scale_factor();
    if let Some(p) = pass.draw(session.framebuffer(), (size.width, size.height), st.crt) {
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
    if st.screen == Screen::Playing && st.clock.needs_redraw_requests() {
        window.request_redraw();
    }
}
