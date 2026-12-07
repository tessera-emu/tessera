//! Phase 3 spike: can Slint meet the requirements the first Slint prototype
//! missed? Four things are tested here:
//!
//! 1. **Pacing.** Emulation steps inside Slint's per-frame rendering hook and
//!    asks for the next frame, so it is locked to the display like the egui
//!    path, instead of running on a timer.
//! 2. **Game rendering.** The game is drawn by our own wgpu code on Slint's
//!    device: the core's frame is uploaded to a texture, a shader pass
//!    (integer scale, optional CRT effect) renders it into a second texture,
//!    and that texture is shown by Slint as an image at 1:1 pixels.
//! 3. **Touch.** Raw winit touches (every finger, with ids) are read through
//!    Slint's winit hook and hit-tested against an on-screen gamepad, so
//!    several buttons can be held at once. Physical key codes come through
//!    the same hook.
//! 4. **Skins.** The whole UI is a `.slint` file compiled at startup by
//!    `slint-interpreter`; `TESSERA_SKIN=file.slint` swaps it.
//!
//! Usage: `proto-slint-spike [folder...]`. `TESSERA_PROTO_DEMO=1` runs the
//! scripted walk-through; `TESSERA_TOUCH=1` shows the touch controls from
//! the start.

use std::cell::RefCell;
use std::collections::HashMap;
use std::path::PathBuf;
use std::rc::Rc;
use std::time::{Duration, Instant};

use anyhow::{Context, Result, anyhow};
use slint::wgpu_30::wgpu;
use slint::winit_030::{EventResult, WinitWindowAccessor, winit};
use slint::{
    ComponentHandle, Image, Model, ModelRc, Rgba8Pixel, SharedPixelBuffer, SharedString, VecModel,
};
use slint_interpreter::{ComponentInstance, Struct, Value};
use tessera_core::Framebuffer;
use tessera_proto_common::{
    self as common, Demo, Entry, FrameStats, Pacing, audio::SdlAudio, input::SdlInput,
};
use tessera_session::input::Action;
use tessera_session::nav::{self, NavAction, NavInput};
use tessera_session::{Config, InputMapper, Paths, Session, Status};

const DEFAULT_SKIN: &str = include_str!("../skins/default.slint");
const TOAST_TIME: Duration = Duration::from_secs(3);

#[derive(Clone, Copy, PartialEq)]
enum Screen {
    Library,
    Playing,
    Paused,
}

#[derive(Clone, Copy, PartialEq)]
enum MenuItem {
    Resume,
    Save,
    Load,
    Shader,
    Reset,
    Quit,
}
const MENU: [MenuItem; 6] = [
    MenuItem::Resume,
    MenuItem::Save,
    MenuItem::Load,
    MenuItem::Shader,
    MenuItem::Reset,
    MenuItem::Quit,
];

/// An on-screen gamepad button, in logical pixels from the window's
/// top-left (negative values count from the right/bottom edge).
struct TouchButton {
    x: f32,
    y: f32,
    size: f32,
    label: &'static str,
    code: &'static str,
}

const TOUCH_BUTTONS: [TouchButton; 8] = [
    TouchButton {
        x: 130.0,
        y: -250.0,
        size: 70.0,
        label: "▲",
        code: "Pad:DPadUp",
    },
    TouchButton {
        x: 130.0,
        y: -110.0,
        size: 70.0,
        label: "▼",
        code: "Pad:DPadDown",
    },
    TouchButton {
        x: 60.0,
        y: -180.0,
        size: 70.0,
        label: "◀",
        code: "Pad:DPadLeft",
    },
    TouchButton {
        x: 200.0,
        y: -180.0,
        size: 70.0,
        label: "▶",
        code: "Pad:DPadRight",
    },
    TouchButton {
        x: -90.0,
        y: -210.0,
        size: 90.0,
        label: "A",
        code: "Pad:South",
    },
    TouchButton {
        x: -200.0,
        y: -150.0,
        size: 90.0,
        label: "B",
        code: "Pad:East",
    },
    TouchButton {
        x: 0.5,
        y: -50.0,
        size: 60.0,
        label: "Start",
        code: "Pad:Start",
    },
    TouchButton {
        x: -0.5,
        y: -50.0,
        size: 60.0,
        label: "Sel",
        code: "Pad:Back",
    },
];

impl TouchButton {
    /// Centre in logical pixels for a window of `w` x `h`. Start/Select use
    /// x = ±0.5 to mean "just right/left of the middle".
    fn centre(&self, w: f32, h: f32) -> (f32, f32) {
        let x = match self.x {
            0.5 => w / 2.0 + 50.0,
            -0.5 => w / 2.0 - 50.0,
            x if x < 0.0 => w + x,
            x => x,
        };
        let y = if self.y < 0.0 { h + self.y } else { self.y };
        (x, y)
    }
}

struct State {
    entries: Vec<Entry>,
    paths: Paths,
    config: Config,
    session: Option<Session>,
    audio: Option<SdlAudio>,
    audio_sys: sdl3::AudioSubsystem,
    input: SdlInput,
    events: sdl3::EventPump,
    mapper: InputMapper,
    nav: NavInput,
    demo: Option<Demo>,
    screen: Screen,
    selected: usize,
    menu_item: usize,
    crt: bool,
    /// Keys held, as SDL scancode names, from winit's physical key codes.
    keys: HashMap<winit::keyboard::KeyCode, String>,
    /// Fingers down: winit touch id -> position in logical pixels.
    fingers: HashMap<u64, (f32, f32)>,
    touch_visible: bool,
    touch_held: Vec<bool>,
    clicked: Option<usize>,
    menu_clicked: Option<usize>,
    hold_until_release: bool,
    toasts: Vec<(String, Instant)>,
    /// Pad state for the next emulated frame, computed by the input tick.
    pad: tessera_core::InputState,
    last_emulated: Instant,
    pacing: Pacing,
}

fn main() -> Result<()> {
    env_logger::Builder::from_env(env_logger::Env::default().default_filter_or("info")).init();
    let started = Instant::now();

    let paths = common::resolve_paths()?;
    let config = common::load_config(&paths);
    let entries = common::scan(&common::library_dirs());

    sdl3::hint::set("SDL_JOYSTICK_ALLOW_BACKGROUND_EVENTS", "1");
    let sdl = sdl3::init()?;

    // Slint must render with wgpu so we can share its device.
    slint::BackendSelector::new()
        .backend_name("winit".into())
        .require_wgpu_30(slint::wgpu_30::WGPUConfiguration::default())
        .select()
        .context("selecting Slint's wgpu renderer")?;

    let ui = load_skin()?;
    let games: Vec<Value> = entries
        .iter()
        .map(|e| {
            Value::Struct(Struct::from_iter([
                ("title".to_string(), Value::String(e.title.as_str().into())),
                ("system".to_string(), Value::String(e.system.into())),
                ("thumb".to_string(), Value::Image(to_image(&e.thumbnail))),
            ]))
        })
        .collect();
    set(
        &ui,
        "games",
        Value::Model(ModelRc::new(VecModel::from(games))),
    );
    set(&ui, "menu", strings(&menu_labels(0, true)));

    let state = Rc::new(RefCell::new(State {
        mapper: InputMapper::new(&config.input.bindings),
        entries,
        paths,
        config,
        session: None,
        audio: None,
        audio_sys: sdl.audio()?,
        input: SdlInput::new(sdl.gamepad()?),
        events: sdl.event_pump()?,
        nav: NavInput::new(),
        demo: Demo::from_env(),
        screen: Screen::Library,
        selected: 0,
        menu_item: 0,
        crt: true,
        keys: HashMap::new(),
        fingers: HashMap::new(),
        touch_visible: std::env::var_os("TESSERA_TOUCH").is_some(),
        touch_held: vec![false; TOUCH_BUTTONS.len()],
        clicked: None,
        menu_clicked: None,
        hold_until_release: false,
        toasts: Vec::new(),
        pad: Default::default(),
        last_emulated: Instant::now(),
        pacing: Pacing::new(),
    }));

    {
        let st = state.clone();
        ui.set_callback("tile-clicked", move |args| {
            if let Some(Value::Number(i)) = args.first() {
                st.borrow_mut().clicked = Some(*i as usize);
            }
            Value::Void
        })
        .map_err(|e| anyhow!("skin: {e}"))?;
        let st = state.clone();
        ui.set_callback("menu-clicked", move |args| {
            if let Some(Value::Number(i)) = args.first() {
                st.borrow_mut().menu_clicked = Some(*i as usize);
            }
            Value::Void
        })
        .map_err(|e| anyhow!("skin: {e}"))?;
    }

    // Raw winit events: physical keys and every touch point.
    {
        let st = state.clone();
        ui.window().on_winit_window_event(move |window, event| {
            let Ok(mut st) = st.try_borrow_mut() else {
                return EventResult::Propagate;
            };
            match event {
                winit::event::WindowEvent::KeyboardInput { event, .. } => {
                    if let winit::keyboard::PhysicalKey::Code(code) = event.physical_key {
                        if event.state.is_pressed() {
                            if let Some(name) = sdl_key_name(code) {
                                st.keys.insert(code, format!("Key:{name}"));
                            }
                        } else {
                            st.keys.remove(&code);
                        }
                    }
                }
                winit::event::WindowEvent::Touch(t) => {
                    let sf = window.scale_factor();
                    let pos = (t.location.x as f32 / sf, t.location.y as f32 / sf);
                    match t.phase {
                        winit::event::TouchPhase::Started | winit::event::TouchPhase::Moved => {
                            st.fingers.insert(t.id, pos);
                            st.touch_visible = true;
                        }
                        _ => {
                            st.fingers.remove(&t.id);
                        }
                    }
                }
                winit::event::WindowEvent::Focused(false) => {
                    st.keys.clear();
                    st.fingers.clear();
                }
                _ => {}
            }
            EventResult::Propagate
        });
    }

    // Input and menus run on a short timer (cheap, and keeps working while
    // the library screen is idle and Slint isn't redrawing).
    let timer = slint::Timer::default();
    {
        let weak = ui.as_weak();
        let st = state.clone();
        timer.start(
            slint::TimerMode::Repeated,
            Duration::from_millis(4),
            move || {
                let Some(ui) = weak.upgrade() else { return };
                if let Err(e) = input_tick(&mut st.borrow_mut(), &ui) {
                    log::error!("{e:#}");
                    let _ = slint::quit_event_loop();
                }
            },
        );
    }

    // Emulation and game rendering run in Slint's frame hook.
    {
        let weak = ui.as_weak();
        let st = state.clone();
        let mut gpu: Option<GameRenderer> = None;
        let mut stats = FrameStats::new("slint-spike");
        let mut began = Instant::now();
        let mut first = true;
        ui.window()
            .set_rendering_notifier(move |rs, api| {
                let Some(ui) = weak.upgrade() else { return };
                match (rs, api) {
                    (
                        slint::RenderingState::RenderingSetup,
                        slint::GraphicsAPI::WGPU30 { device, queue, .. },
                    ) => {
                        gpu = Some(GameRenderer::new(device.clone(), queue.clone()));
                    }
                    (slint::RenderingState::BeforeRendering, _) => {
                        began = Instant::now();
                        if let Some(gpu) = gpu.as_mut() {
                            frame_hook(&mut st.borrow_mut(), &ui, gpu);
                        }
                        stats.add("emulate + game pass", began.elapsed());
                        began = Instant::now();
                    }
                    (slint::RenderingState::AfterRendering, _) => {
                        stats.add("slint render", began.elapsed());
                        stats.end_frame();
                        if std::mem::take(&mut first) {
                            log::info!(
                                "first frame after {:.0} ms",
                                started.elapsed().as_secs_f64() * 1000.0
                            );
                        }
                    }
                    (slint::RenderingState::RenderingTeardown, _) => gpu = None,
                    _ => {}
                }
            })
            .map_err(|e| anyhow!("rendering notifier: {e:?}"))?;
    }

    ui.run()?;
    if let Some(s) = state.borrow_mut().session.as_mut() {
        s.shutdown();
    }
    Ok(())
}

/// Compile the skin: `TESSERA_SKIN`, else the built-in default.
fn load_skin() -> Result<ComponentInstance> {
    let t = Instant::now();
    let mut compiler = slint_interpreter::Compiler::new();
    // Skins are written against a fixed language edition, so newer Slint
    // releases keep loading them the same way.
    compiler.set_edition((1, 19));
    let result = match std::env::var_os("TESSERA_SKIN") {
        Some(path) => spin_on::spin_on(compiler.build_from_path(PathBuf::from(path))),
        None => spin_on::spin_on(
            compiler.build_from_source(DEFAULT_SKIN.into(), "skins/default.slint".into()),
        ),
    };
    for d in result.diagnostics() {
        log::warn!("skin: {d}");
    }
    let def = result
        .component("App")
        .context("the skin has no exported `App` component")?;
    let ui = def.create()?;
    log::info!(
        "skin compiled and created in {:.0} ms",
        t.elapsed().as_secs_f64() * 1000.0
    );
    Ok(ui)
}

fn set(ui: &ComponentInstance, name: &str, value: Value) {
    if let Err(e) = ui.set_property(name, value) {
        log::warn!("skin property {name}: {e}");
    }
}

fn get_number(ui: &ComponentInstance, name: &str) -> f64 {
    match ui.get_property(name) {
        Ok(Value::Number(n)) => n,
        _ => 0.0,
    }
}

fn strings(items: &[String]) -> Value {
    let v: Vec<Value> = items
        .iter()
        .map(|s| Value::String(s.as_str().into()))
        .collect();
    Value::Model(ModelRc::new(VecModel::from(v)))
}

fn menu_labels(slot: u8, crt: bool) -> Vec<String> {
    MENU.iter()
        .map(|m| match m {
            MenuItem::Resume => "Resume".into(),
            MenuItem::Save => format!("Save state    ◀ Slot {slot} ▶"),
            MenuItem::Load => "Load state".into(),
            MenuItem::Shader => format!("Shader    ◀ {} ▶", if crt { "CRT" } else { "Sharp" }),
            MenuItem::Reset => "Reset".into(),
            MenuItem::Quit => "Quit to library".into(),
        })
        .collect()
}

/// Input, menus and screen changes. Runs every few milliseconds.
fn input_tick(st: &mut State, ui: &ComponentInstance) -> Result<()> {
    for event in st.events.poll_iter() {
        match event {
            sdl3::event::Event::GamepadAdded { which, .. } => st.input.gamepad_added(which),
            sdl3::event::Event::GamepadRemoved { which, .. } => st.input.gamepad_removed(which),
            _ => {}
        }
    }
    let now = Instant::now();
    let (pad_codes, analog) = st.input.poll(&st.events.keyboard_state());

    // Touch gamepad: a finger anywhere inside a button (with some slack)
    // holds it. Several fingers hold several buttons.
    let size = ui.window().size().to_logical(ui.window().scale_factor());
    let mut touch_codes = Vec::new();
    for (i, b) in TOUCH_BUTTONS.iter().enumerate() {
        let (cx, cy) = b.centre(size.width, size.height);
        let r = b.size * 0.6;
        let held = st.screen == Screen::Playing
            && st
                .fingers
                .values()
                .any(|&(x, y)| (x - cx).powi(2) + (y - cy).powi(2) <= r * r);
        if held != st.touch_held[i] {
            log::info!(
                "touch: {} {} ({} fingers down)",
                b.label,
                if held { "down" } else { "up" },
                st.fingers.len()
            );
        }
        st.touch_held[i] = held;
        if held {
            touch_codes.push(b.code.to_string());
        }
    }

    let codes: Vec<String> = pad_codes
        .into_iter()
        .filter(|c| !c.starts_with("Key:"))
        .chain(st.keys.values().cloned())
        .chain(touch_codes)
        .collect();
    let code_strs = || codes.iter().map(String::as_str);

    let mut actions = st.nav.update(code_strs(), analog.left_stick, now);
    if let Some(d) = &mut st.demo {
        match d.poll() {
            Some(a) => actions.extend(a),
            None => {
                let _ = slint::quit_event_loop();
                return Ok(());
            }
        }
    }

    let (mut pad, hotkeys) = st.mapper.update(code_strs());
    pad.left_stick = analog.left_stick;
    pad.right_stick = analog.right_stick;
    pad.triggers = analog.triggers;
    if st.hold_until_release {
        st.hold_until_release = !codes.is_empty();
        pad = Default::default();
    }

    let mut open = st.clicked.take();
    if let Some(i) = st.menu_clicked.take() {
        st.menu_item = i;
        actions.push(NavAction::Accept);
    }
    match st.screen {
        Screen::Library => {
            let columns = get_number(ui, "columns").max(1.0) as usize;
            for a in &actions {
                match a {
                    NavAction::Accept => open = Some(st.selected),
                    dir => {
                        st.selected = nav::grid_move(st.selected, st.entries.len(), columns, *dir)
                    }
                }
            }
        }
        Screen::Playing => {
            let s = st.session.as_mut().unwrap();
            let mut open_menu = actions.contains(&NavAction::Menu);
            for ev in hotkeys {
                if ev.action == Action::Quit {
                    open_menu |= ev.pressed;
                } else {
                    s.hotkey(ev.action, ev.pressed);
                }
            }
            if open_menu {
                if s.status() != Status::Paused {
                    s.toggle_pause();
                }
                st.nav.swallow(code_strs(), now);
                st.menu_item = 0;
                st.screen = Screen::Paused;
            }
        }
        Screen::Paused => {
            let s = st.session.as_mut().unwrap();
            let (mut resume, mut quit) = (false, false);
            for a in &actions {
                let item = MENU[st.menu_item];
                match a {
                    NavAction::Up | NavAction::Down => {
                        st.menu_item = nav::list_move(st.menu_item, MENU.len(), *a)
                    }
                    NavAction::Left | NavAction::Right if item == MenuItem::Save => {
                        let step = if *a == NavAction::Left { 9 } else { 1 };
                        s.select_slot((s.slot() + step) % 10);
                    }
                    NavAction::Left | NavAction::Right if item == MenuItem::Shader => {
                        st.crt = !st.crt
                    }
                    NavAction::Back | NavAction::Menu => resume = true,
                    NavAction::Accept => match item {
                        MenuItem::Resume => resume = true,
                        MenuItem::Save => s.save_slot(s.slot()),
                        MenuItem::Load => {
                            s.load_slot(s.slot());
                            resume = true;
                        }
                        MenuItem::Shader => st.crt = !st.crt,
                        MenuItem::Reset => {
                            s.reset();
                            resume = true;
                        }
                        MenuItem::Quit => quit = true,
                    },
                    _ => {}
                }
            }
            if quit {
                st.session.take().unwrap().shutdown();
                st.audio = None;
                st.screen = Screen::Library;
            } else if resume {
                if s.status() == Status::Paused {
                    s.toggle_pause();
                }
                st.hold_until_release = true;
                st.screen = Screen::Playing;
            }
        }
    }

    if let Some(i) = open.filter(|_| st.screen == Screen::Library) {
        st.selected = i;
        match common::open(&st.entries[i], &st.paths, &st.config) {
            Ok(s) => {
                st.audio = Some(SdlAudio::new(&st.audio_sys, s.info().audio_sample_rate)?);
                set(ui, "game-title", Value::String(s.title().into()));
                st.session = Some(s);
                st.screen = Screen::Playing;
                st.hold_until_release = true;
                st.nav.swallow(code_strs(), now);
                st.last_emulated = now;
                st.pacing.reset();
                // Start the render loop; the frame hook keeps it going.
                ui.window().request_redraw();
            }
            Err(e) => st.toasts.push((format!("Could not start: {e:#}"), now)),
        }
    }
    let was_playing = matches!(ui.get_property("screen"), Ok(Value::Number(n)) if n == 1.0);
    st.pad = if st.screen == Screen::Playing {
        pad
    } else {
        Default::default()
    };

    if let Some(s) = st.session.as_mut() {
        st.input.set_rumble(if s.status() == Status::Paused {
            0.0
        } else {
            s.system().rumble()
        });
        st.toasts
            .extend(s.take_notices().into_iter().map(|n| (n.text, n.at)));
    } else {
        st.input.set_rumble(0.0);
    }

    // Push changed state to the skin.
    let n = st.toasts.len();
    st.toasts.retain(|(_, at)| at.elapsed() < TOAST_TIME);
    let toast_count = match ui.get_property("toasts") {
        Ok(Value::Model(m)) => m.row_count(),
        _ => 0,
    };
    if n != st.toasts.len() || toast_count != st.toasts.len() {
        let t: Vec<String> = st.toasts.iter().map(|(s, _)| s.clone()).collect();
        set(ui, "toasts", strings(&t));
    }
    let screen = match st.screen {
        Screen::Library => 0,
        Screen::Playing => 1,
        Screen::Paused => 2,
    };
    set_if_changed(ui, "screen", screen as f64);
    set_if_changed(ui, "selected", st.selected as f64);
    set_if_changed(ui, "menu-item", st.menu_item as f64);
    if st.screen == Screen::Paused {
        let slot = st.session.as_ref().map_or(0, |s| s.slot());
        let labels = menu_labels(slot, st.crt);
        let current: Vec<String> = match ui.get_property("menu") {
            Ok(Value::Model(m)) => m
                .iter()
                .map(|v| {
                    if let Value::String(s) = v {
                        s.to_string()
                    } else {
                        String::new()
                    }
                })
                .collect(),
            _ => Vec::new(),
        };
        if current != labels {
            set(ui, "menu", strings(&labels));
            // Redraw the game so a shader change shows behind the menu.
            ui.window().request_redraw();
        }
    }
    if st.screen == Screen::Playing && !was_playing {
        ui.window().request_redraw();
    }
    update_touch_buttons(st, ui, size.width, size.height);
    Ok(())
}

fn set_if_changed(ui: &ComponentInstance, name: &str, n: f64) {
    if get_number(ui, name) != n {
        set(ui, name, Value::Number(n));
    }
}

fn update_touch_buttons(st: &State, ui: &ComponentInstance, w: f32, h: f32) {
    let show = st.touch_visible && st.screen == Screen::Playing;
    let buttons: Vec<Value> = if show {
        TOUCH_BUTTONS
            .iter()
            .enumerate()
            .map(|(i, b)| {
                let (x, y) = b.centre(w, h);
                Value::Struct(Struct::from_iter([
                    ("x".to_string(), Value::Number(x as f64)),
                    ("y".to_string(), Value::Number(y as f64)),
                    ("size".to_string(), Value::Number(b.size as f64)),
                    (
                        "label".to_string(),
                        Value::String(SharedString::from(b.label)),
                    ),
                    ("pressed".to_string(), Value::Bool(st.touch_held[i])),
                ]))
            })
            .collect()
    } else {
        Vec::new()
    };
    let same = match ui.get_property("touch-buttons") {
        Ok(Value::Model(m)) => {
            m.row_count() == buttons.len() && m.iter().zip(&buttons).all(|(a, b)| &a == b)
        }
        _ => false,
    };
    if !same {
        set(
            ui,
            "touch-buttons",
            Value::Model(ModelRc::new(VecModel::from(buttons))),
        );
    }
}

/// Runs just before Slint draws each frame: emulate up to now, draw the game
/// texture, and ask for another frame while a game is running.
fn frame_hook(st: &mut State, ui: &ComponentInstance, gpu: &mut GameRenderer) {
    let Some(session) = st.session.as_mut() else {
        return;
    };
    let Some(audio) = st.audio.as_mut() else {
        return;
    };
    let now = Instant::now();
    let new_frame = session.update(now - st.last_emulated, &st.pad, audio);
    st.last_emulated = now;

    if st.screen == Screen::Playing {
        st.pacing.record(now, new_frame);
    }

    let window = ui.window();
    let size = window.size();
    let sf = window.scale_factor();
    if let Some(p) = gpu.draw(session.framebuffer(), (size.width, size.height), st.crt) {
        if let Some(img) = p.new_image {
            set(ui, "frame", Value::Image(img));
        }
        set_if_changed(ui, "frame-x", (p.x as f32 / sf) as f64);
        set_if_changed(ui, "frame-y", (p.y as f32 / sf) as f64);
        set_if_changed(ui, "frame-width", (p.w as f32 / sf) as f64);
        set_if_changed(ui, "frame-height", (p.h as f32 / sf) as f64);
    }
    if st.screen == Screen::Playing {
        window.request_redraw();
    }
}

// ----- Game rendering on Slint's wgpu device ---------------------------------

const SHADER: &str = r#"
struct U { src: vec2<f32>, scale: f32, crt: f32 };
@group(0) @binding(0) var t: texture_2d<f32>;
@group(0) @binding(1) var s: sampler;
@group(0) @binding(2) var<uniform> u: U;

struct VOut { @builtin(position) pos: vec4<f32>, @location(0) uv: vec2<f32> };

@vertex fn vs(@builtin(vertex_index) i: u32) -> VOut {
    var p = array<vec2<f32>, 3>(vec2(-1.0, -1.0), vec2(3.0, -1.0), vec2(-1.0, 3.0));
    var o: VOut;
    o.pos = vec4(p[i], 0.0, 1.0);
    o.uv = vec2(p[i].x * 0.5 + 0.5, 0.5 - p[i].y * 0.5);
    return o;
}

@fragment fn fs(in: VOut) -> @location(0) vec4<f32> {
    let c = textureSample(t, s, in.uv).rgb;
    if (u.crt < 0.5) {
        return vec4(c, 1.0);
    }
    // Scanlines: darken the edges of each source row.
    let row = fract(in.pos.y / u.scale);
    let scan = mix(0.55, 1.0, smoothstep(0.0, 0.3, row) * (1.0 - smoothstep(0.7, 1.0, row)));
    // Aperture-grille mask across output columns.
    let m = u32(in.pos.x) % 3u;
    var mask = vec3(0.8);
    if (m == 0u) { mask.r = 1.0; } else if (m == 1u) { mask.g = 1.0; } else { mask.b = 1.0; }
    return vec4(min(c * scan * mask * 1.25, vec3(1.0)), 1.0);
}
"#;

struct Placement {
    x: u32,
    y: u32,
    w: u32,
    h: u32,
    /// Set when the output texture was (re)created.
    new_image: Option<Image>,
}

struct GameRenderer {
    device: wgpu::Device,
    queue: wgpu::Queue,
    pipeline: wgpu::RenderPipeline,
    layout: wgpu::BindGroupLayout,
    sampler: wgpu::Sampler,
    uniforms: wgpu::Buffer,
    src: Option<(wgpu::Texture, (u32, u32))>,
    out: Option<(wgpu::Texture, (u32, u32))>,
    bind_group: Option<wgpu::BindGroup>,
}

impl GameRenderer {
    fn new(device: wgpu::Device, queue: wgpu::Queue) -> Self {
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("game"),
            source: wgpu::ShaderSource::Wgsl(SHADER.into()),
        });
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("game"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: true },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 2,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
            ],
        });
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("game"),
            bind_group_layouts: &[Some(&layout)],
            immediate_size: 0,
        });
        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("game"),
            layout: Some(&pipeline_layout),
            vertex: wgpu::VertexState {
                module: &module,
                entry_point: Some("vs"),
                compilation_options: Default::default(),
                buffers: &[],
            },
            primitive: Default::default(),
            depth_stencil: None,
            multisample: Default::default(),
            fragment: Some(wgpu::FragmentState {
                module: &module,
                entry_point: Some("fs"),
                compilation_options: Default::default(),
                targets: &[Some(wgpu::ColorTargetState {
                    format: wgpu::TextureFormat::Rgba8Unorm,
                    blend: None,
                    write_mask: wgpu::ColorWrites::ALL,
                })],
            }),
            multiview_mask: None,
            cache: None,
        });
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("game"),
            mag_filter: wgpu::FilterMode::Nearest,
            min_filter: wgpu::FilterMode::Nearest,
            ..Default::default()
        });
        let uniforms = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("game"),
            size: 16,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        Self {
            device,
            queue,
            pipeline,
            layout,
            sampler,
            uniforms,
            src: None,
            out: None,
            bind_group: None,
        }
    }

    fn texture(&self, (w, h): (u32, u32), usage: wgpu::TextureUsages) -> wgpu::Texture {
        self.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("game"),
            size: wgpu::Extent3d {
                width: w,
                height: h,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8Unorm,
            usage,
            view_formats: &[],
        })
    }

    /// Upload `fb`, render it at the largest integer scale that fits
    /// `window` (physical pixels), and say where it goes.
    fn draw(&mut self, fb: &Framebuffer, window: (u32, u32), crt: bool) -> Option<Placement> {
        let src_size = (fb.width, fb.height);
        if src_size.0 == 0 || window.0 == 0 || window.1 == 0 {
            return None;
        }
        let scale = (window.0 / src_size.0).min(window.1 / src_size.1).max(1);
        let out_size = (src_size.0 * scale, src_size.1 * scale);

        if self.src.as_ref().map(|s| s.1) != Some(src_size) {
            let t = self.texture(
                src_size,
                wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            );
            self.src = Some((t, src_size));
            self.bind_group = None;
        }
        let mut new_image = None;
        if self.out.as_ref().map(|o| o.1) != Some(out_size) {
            let t = self.texture(
                out_size,
                wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
            );
            new_image = Image::try_from(t.clone())
                .map_err(|e| log::error!("importing texture: {e:?}"))
                .ok();
            self.out = Some((t, out_size));
        }
        let (src, _) = self.src.as_ref().unwrap();
        let (out, _) = self.out.as_ref().unwrap();

        self.queue.write_texture(
            wgpu::TexelCopyTextureInfo {
                texture: src,
                mip_level: 0,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            &fb.pixels,
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(4 * src_size.0),
                rows_per_image: None,
            },
            wgpu::Extent3d {
                width: src_size.0,
                height: src_size.1,
                depth_or_array_layers: 1,
            },
        );
        let u: [f32; 4] = [
            src_size.0 as f32,
            src_size.1 as f32,
            scale as f32,
            if crt { 1.0 } else { 0.0 },
        ];
        let bytes: Vec<u8> = u.iter().flat_map(|f| f.to_ne_bytes()).collect();
        self.queue.write_buffer(&self.uniforms, 0, &bytes);

        if self.bind_group.is_none() {
            let view = src.create_view(&Default::default());
            self.bind_group = Some(self.device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("game"),
                layout: &self.layout,
                entries: &[
                    wgpu::BindGroupEntry {
                        binding: 0,
                        resource: wgpu::BindingResource::TextureView(&view),
                    },
                    wgpu::BindGroupEntry {
                        binding: 1,
                        resource: wgpu::BindingResource::Sampler(&self.sampler),
                    },
                    wgpu::BindGroupEntry {
                        binding: 2,
                        resource: self.uniforms.as_entire_binding(),
                    },
                ],
            }));
        }

        let target = out.create_view(&Default::default());
        let mut enc = self.device.create_command_encoder(&Default::default());
        {
            let mut pass = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("game"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &target,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                ..Default::default()
            });
            pass.set_pipeline(&self.pipeline);
            pass.set_bind_group(0, self.bind_group.as_ref(), &[]);
            pass.draw(0..3, 0..1);
        }
        self.queue.submit([enc.finish()]);

        Some(Placement {
            x: (window.0 - out_size.0) / 2,
            y: (window.1 - out_size.1) / 2,
            w: out_size.0,
            h: out_size.1,
            new_image,
        })
    }
}

fn to_image(fb: &Framebuffer) -> Image {
    Image::from_rgba8(SharedPixelBuffer::<Rgba8Pixel>::clone_from_slice(
        &fb.pixels, fb.width, fb.height,
    ))
}

/// winit physical key → SDL scancode name, as used in the input bindings.
fn sdl_key_name(code: winit::keyboard::KeyCode) -> Option<String> {
    use winit::keyboard::KeyCode as K;
    let name = match code {
        K::ArrowUp => "Up",
        K::ArrowDown => "Down",
        K::ArrowLeft => "Left",
        K::ArrowRight => "Right",
        K::Enter => "Return",
        K::NumpadEnter => "Keypad Enter",
        K::Escape => "Escape",
        K::Backspace => "Backspace",
        K::Tab => "Tab",
        K::Space => "Space",
        K::ShiftLeft => "Left Shift",
        K::ShiftRight => "Right Shift",
        K::ControlLeft => "Left Ctrl",
        K::ControlRight => "Right Ctrl",
        K::Period => ".",
        K::Comma => ",",
        K::Backquote => "`",
        K::F1 => "F1",
        K::F2 => "F2",
        K::F3 => "F3",
        K::F4 => "F4",
        K::F5 => "F5",
        K::F6 => "F6",
        K::F7 => "F7",
        K::F8 => "F8",
        K::F9 => "F9",
        K::F10 => "F10",
        K::F11 => "F11",
        K::F12 => "F12",
        other => {
            // KeyA..KeyZ, Digit0..Digit9
            let dbg = format!("{other:?}");
            let rest = dbg
                .strip_prefix("Key")
                .or_else(|| dbg.strip_prefix("Digit"))?;
            return (rest.len() == 1).then(|| rest.to_string());
        }
    };
    Some(name.to_string())
}
