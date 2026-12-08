//! The Tessera app: library, menus and skins on Slint.
//!
//! Platform shells (`frontends/desktop`, `frontends/android`) set up Slint's
//! backend for their platform, then call [`run`] with what only they know
//! (where games, settings and skins live). Everything the user sees is
//! decided here and drawn by the skin.
//!
//! Phase 3.1, in progress: the library is shown; picking a game runs it in
//! Slint's frame hook, paced to the display, and draws it through the game
//! pass. Input and audio move in from the prototypes in the following steps
//! (see `docs/ROADMAP.md`).

use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;

use anyhow::{Context, Result, anyhow};
use slint::{ComponentHandle, Image, ModelRc, VecModel};
use slint_interpreter::{ComponentInstance, Struct, Value};
use tessera_core::InputState;
use tessera_session::{Config, Session};

mod audio;
mod game_pass;
pub mod gpu;
pub mod library;
mod pacing;
pub mod skin;

pub use pacing::VsyncSource;
pub use skin::SkinSource;
pub use tessera_session::Paths;

use game_pass::GamePass;
use library::Entry;
use pacing::FrameClock;

/// What the platform shell tells the app.
#[derive(Clone)]
pub struct Platform {
    /// Folders scanned for games.
    pub library_dirs: Vec<PathBuf>,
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
}

/// The skin's `screen` property.
#[derive(Clone, Copy, PartialEq)]
enum Screen {
    Library = 0,
    Playing = 1,
}

struct State {
    entries: Vec<Entry>,
    paths: Paths,
    config: Config,
    session: Option<Session>,
    audio: audio::NullAudio,
    screen: Screen,
    /// Controller state for the next emulated frame. Nothing sets it until
    /// the input layer arrives.
    pad: InputState,
    /// Drives frames while a game runs, and measures the display.
    clock: FrameClock,
    /// The game pass's CRT effect (scanlines and an aperture grille).
    crt: bool,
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
    let entries = library::scan(&platform.library_dirs);

    let ui = match skin::load(&platform.skin) {
        Ok(ui) => ui,
        Err(e) if !matches!(platform.skin, SkinSource::BuiltIn) => {
            log::error!("{e:#}; using the built-in skin");
            skin::load(&SkinSource::BuiltIn)?
        }
        Err(e) => return Err(e),
    };

    let games: Vec<Value> = entries
        .iter()
        .map(|e| {
            Value::Struct(Struct::from_iter([
                ("title".to_string(), Value::String(e.title.as_str().into())),
                ("system".to_string(), Value::String(e.system.into())),
                ("thumb".to_string(), Value::Image(Image::default())),
            ]))
        })
        .collect();
    skin::set(
        &ui,
        "games",
        Value::Model(ModelRc::new(VecModel::from(games))),
    );
    skin::set(&ui, "selected", Value::Number(0.0));
    skin::set(&ui, "screen", Value::Number(Screen::Library as i32 as f64));

    let state = Rc::new(RefCell::new(State {
        entries,
        paths: platform.paths,
        config,
        session: None,
        audio: audio::NullAudio,
        screen: Screen::Library,
        pad: InputState::default(),
        clock: FrameClock::new(platform.vsync),
        crt: false,
    }));

    {
        let st = state.clone();
        let weak = ui.as_weak();
        ui.set_callback("tile-clicked", move |args| {
            if let (Some(Value::Number(i)), Some(ui)) = (args.first(), weak.upgrade()) {
                open_game(&mut st.borrow_mut(), &ui, *i as usize);
            }
            Value::Void
        })
        .map_err(|e| anyhow!("skin: {e}"))?;
    }
    ui.set_callback("menu-clicked", |_| Value::Void)
        .map_err(|e| anyhow!("skin: {e}"))?;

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
                (slint::RenderingState::RenderingTeardown, _) => pass = None,
                _ => {}
            })
            .map_err(|e| anyhow!("rendering notifier: {e:?}"))?;
    }

    if let Some(want) = platform.autostart.map(|s| s.to_lowercase()) {
        let found = state
            .borrow()
            .entries
            .iter()
            .position(|e| e.title.to_lowercase().contains(&want));
        match found {
            Some(i) => {
                // Once the event loop runs and the window exists.
                let st = state.clone();
                let weak = ui.as_weak();
                slint::Timer::single_shot(std::time::Duration::ZERO, move || {
                    if let Some(ui) = weak.upgrade() {
                        open_game(&mut st.borrow_mut(), &ui, i);
                    }
                });
            }
            None => log::warn!("autostart: no game title contains {want:?}"),
        }
    }

    ui.run()?;
    let mut st = state.borrow_mut();
    st.clock.stop();
    if let Some(s) = st.session.as_mut() {
        s.shutdown();
    }
    Ok(())
}

/// Start library entry `i`.
fn open_game(st: &mut State, ui: &ComponentInstance, i: usize) {
    let Some(entry) = st.entries.get(i) else {
        return;
    };
    let session = match load(entry, &st.paths, &st.config) {
        Ok(s) => s,
        Err(e) => {
            log::error!("could not start {}: {e:#}", entry.path.display());
            return;
        }
    };
    log::info!(
        "playing {:?} on {} @ {:.4} fps",
        session.title(),
        session.info().name,
        session.info().frame_rate
    );
    skin::set(ui, "selected", Value::Number(i as f64));
    skin::set(ui, "game-title", Value::String(session.title().into()));
    skin::set(ui, "screen", Value::Number(Screen::Playing as i32 as f64));
    if let Some(mut old) = st.session.replace(session) {
        old.shutdown();
    }
    st.screen = Screen::Playing;
    st.clock.start(ui);
    // Start the render loop; the frame hook keeps it going.
    ui.window().request_redraw();
}

fn load(entry: &Entry, paths: &Paths, config: &Config) -> Result<Session> {
    let name = entry
        .path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or_default();
    let data = std::fs::read(&entry.path).context("reading the file")?;
    let loaded = tessera_loader::load(name, data)?;
    Ok(Session::new(loaded, paths.clone(), config.clone()))
}

/// Before Slint draws a frame: run the game up to now and draw its picture.
fn frame_hook(st: &mut State, ui: &ComponentInstance, pass: &mut GamePass) {
    let Some(session) = st.session.as_mut() else {
        return;
    };
    let tick = st.clock.tick();
    session.set_display_rate(tick.display_hz);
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
