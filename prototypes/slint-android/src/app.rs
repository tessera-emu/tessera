use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};

use anyhow::{Context, Result, anyhow};
use slint::{
    ComponentHandle, Image, Model, ModelRc, Rgba8Pixel, SharedPixelBuffer, SharedString, VecModel,
};
use slint_interpreter::{ComponentInstance, Struct, Value};
use tessera_session::input::Action;
use tessera_session::nav::{self, NavAction, NavInput};
use tessera_session::{Config, InputMapper, Paths, Session, Status};

use crate::game_renderer::GameRenderer;
use crate::input::RawInput;
use crate::stats::{FrameStats, Pacing};
use crate::vulkan::{OwnDevice, RawDemo};

/// The desktop spike's default skin, so both platforms load the same file.
const DEFAULT_SKIN: &str = include_str!("../../slint-spike/skins/default.slint");

/// Where ROM folders are looked for: `<volume>/ROMs/<system>` on each storage
/// volume (the layout ES-DE and most Android frontends use).
const STORAGE: &str = "/storage";

#[derive(Clone, Copy, PartialEq)]
enum Screen {
    Library,
    Playing,
    Paused,
}

#[derive(Clone, Copy, PartialEq)]
enum MenuItem {
    Resume,
    Shader,
    Skin,
    Reset,
    Quit,
}
const MENU: [MenuItem; 5] = [
    MenuItem::Resume,
    MenuItem::Shader,
    MenuItem::Skin,
    MenuItem::Reset,
    MenuItem::Quit,
];

/// An on-screen gamepad button, in logical pixels from the window's top-left
/// (negative values count from the right/bottom edge). Same layout as the
/// desktop spike.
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
    /// Centre for a window of `w` x `h` logical pixels. Start/Select use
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

struct Game {
    path: PathBuf,
    title: String,
    /// The raw Vulkan demo rather than a ROM.
    demo: bool,
}

/// A skin the user can pick: the built-in one, or a `.slint` file in the
/// app's `files/skins` folder on shared storage.
struct SkinSource {
    name: String,
    path: Option<PathBuf>,
}

struct State {
    games: Vec<Game>,
    /// The library model, shared by every skin instance.
    games_model: Value,
    paths: Paths,
    config: Config,
    session: Option<Session>,
    /// The GPU device Tessera created and Slint renders with, if that worked.
    own_device: Option<Arc<OwnDevice>>,
    /// The raw Vulkan demo, while it is open.
    demo: Option<RawDemo>,
    audio: NullAudio,
    raw: Rc<RefCell<RawInput>>,
    mapper: InputMapper,
    nav: NavInput,
    screen: Screen,
    selected: usize,
    menu_item: usize,
    crt: bool,
    skins: Vec<SkinSource>,
    skin: usize,
    /// Where the chosen skin's name is saved for the next launch.
    skin_file: Option<PathBuf>,
    /// Skin switch asked for from the menu, applied after the input tick.
    want_skin: Option<usize>,
    /// The game image last handed to the skin, for a newly loaded skin.
    frame: Option<Image>,
    game_title: String,
    toast_until: Option<Instant>,
    /// The on-screen gamepad shows once the screen is touched during play.
    touch_visible: bool,
    touch_held: Vec<bool>,
    clicked: Option<usize>,
    menu_clicked: Option<usize>,
    hold_until_release: bool,
    pad: tessera_core::InputState,
    last_emulated: Instant,
    pacing: Pacing,
    last_input_log: Instant,
}

/// The skin instance on screen. Every skin shares Slint's one Android window,
/// so switching skins swaps the component inside it; the timer and the
/// rendering notifier always go through this cell.
type CurrentUi = Rc<RefCell<ComponentInstance>>;

pub fn run(app: slint::android::AndroidApp) -> Result<()> {
    let started = Instant::now();
    let data_dir = app.internal_data_path().context("no internal data path")?;
    // Files under /sdcard/Android/data/<package>/files/, which `adb push`
    // and file managers can reach:
    // - `autostart`: part of a game's title, opened at launch (for hands-off runs)
    // - `skins/*.slint`: user skins, picked from the pause menu
    // - `skin`: the name of the skin chosen last
    let ext_dir = app.external_data_path();
    let autostart = ext_dir
        .as_ref()
        .and_then(|d| std::fs::read_to_string(d.join("autostart")).ok())
        .map(|s| s.trim().to_lowercase())
        .filter(|s| !s.is_empty());
    slint::android::init(app.clone()).map_err(|e| anyhow!("slint::android::init: {e}"))?;
    let raw = crate::input::install(&app)?;

    // Our own GPU device, handed to Slint before it creates its window
    // surface. Without it the app still runs on a device Slint makes.
    let own_device = match OwnDevice::get() {
        Ok(own) => {
            i_slint_backend_android_activity::set_requested_graphics_api(Some(
                i_slint_core::graphics::RequestedGraphicsAPI::WGPU30(own.slint_config()),
            ))
            .map_err(|e| anyhow!("handing Slint our device: {e}"))?;
            Some(own)
        }
        Err(e) => {
            log::error!("creating our own Vulkan device: {e:#}; Slint makes its own");
            None
        }
    };

    let mut games = scan_gb_folders();
    if own_device.is_some() {
        games.insert(
            0,
            Game {
                path: PathBuf::new(),
                title: "Raw Vulkan demo".into(),
                demo: true,
            },
        );
    }
    let skins = scan_skins(ext_dir.as_deref());
    let skin_file = ext_dir.as_ref().map(|d| d.join("skin"));
    let saved = skin_file
        .as_ref()
        .and_then(|f| std::fs::read_to_string(f).ok())
        .map(|s| s.trim().to_string());
    let mut skin = saved
        .and_then(|name| skins.iter().position(|s| s.name == name))
        .unwrap_or(0);
    let mut toast = None;
    let ui = match load_skin(&skins[skin]) {
        Ok(ui) => ui,
        Err(e) => {
            log::error!("skin {}: {e:#}", skins[skin].name);
            toast = Some(format!(
                "Skin \"{}\" failed to load, using the built-in skin",
                skins[skin].name
            ));
            skin = 0;
            load_skin(&skins[0])?
        }
    };

    let clicked = autostart.and_then(|want| {
        let i = games
            .iter()
            .position(|g| g.title.to_lowercase().contains(&want));
        if i.is_none() {
            log::warn!("autostart: no game matching {want:?}");
        }
        i
    });
    let config = Config::default();
    let state = Rc::new(RefCell::new(State {
        games_model: game_model(&games),
        games,
        mapper: InputMapper::new(&config.input.bindings),
        config,
        paths: Paths::new(&data_dir.join("config"), &data_dir.join("data")),
        session: None,
        own_device,
        demo: None,
        audio: NullAudio,
        raw,
        nav: NavInput::new(),
        screen: Screen::Library,
        selected: 0,
        menu_item: 0,
        crt: false,
        skins,
        skin,
        skin_file,
        want_skin: None,
        frame: None,
        game_title: String::new(),
        toast_until: None,
        touch_visible: false,
        touch_held: vec![false; TOUCH_BUTTONS.len()],
        clicked,
        menu_clicked: None,
        hold_until_release: false,
        pad: Default::default(),
        last_emulated: Instant::now(),
        pacing: Pacing::new(),
        last_input_log: Instant::now(),
    }));
    prepare_skin(&ui, &state)?;
    if let Some(msg) = toast {
        show_toast(&mut state.borrow_mut(), &ui, &msg);
    }
    let current: CurrentUi = Rc::new(RefCell::new(ui));

    // Input, menus and screen changes on a short timer, as on desktop.
    let timer = slint::Timer::default();
    {
        let current = current.clone();
        let st = state.clone();
        timer.start(
            slint::TimerMode::Repeated,
            Duration::from_millis(4),
            move || {
                let ui = current.borrow().clone_strong();
                input_tick(&mut st.borrow_mut(), &ui);
                let want = st.borrow_mut().want_skin.take();
                if let Some(i) = want {
                    switch_skin(&current, &st, i);
                }
            },
        );
    }

    // Emulation and the game pass run in Slint's frame hook, as on desktop.
    // The notifier belongs to the window, so it outlives skin switches.
    {
        let current = current.clone();
        let st = state.clone();
        let mut gpu: Option<GameRenderer> = None;
        let mut stats = FrameStats::new("android");
        let mut began = Instant::now();
        let mut first = true;
        let ui = current.borrow().clone_strong();
        ui.window()
            .set_rendering_notifier(move |rs, api| {
                let ui = current.borrow().clone_strong();
                match (rs, api) {
                    (
                        slint::RenderingState::RenderingSetup,
                        slint::GraphicsAPI::WGPU30 { device, queue, .. },
                    ) => {
                        let info = device.adapter_info();
                        let ours = st
                            .borrow()
                            .own_device
                            .as_ref()
                            .is_some_and(|o| &o.device == device);
                        log::info!(
                            "rendering on wgpu 30: {} ({:?}), {}",
                            info.name,
                            info.backend,
                            if ours {
                                "on our own device"
                            } else {
                                "on a device Slint created"
                            }
                        );
                        gpu = Some(GameRenderer::new(device.clone(), queue.clone()));
                    }
                    (slint::RenderingState::RenderingSetup, other) => {
                        log::error!("Slint is not rendering with wgpu: {other:?}");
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
                        if let Some(demo) = st.borrow().demo.as_ref() {
                            demo.after_render();
                        }
                        if st.borrow().screen == Screen::Playing {
                            stats.end_frame();
                        }
                        if std::mem::take(&mut first) {
                            log::info!(
                                "first frame {:.0} ms after android_main",
                                started.elapsed().as_secs_f64() * 1000.0
                            );
                        }
                    }
                    (slint::RenderingState::RenderingTeardown, _) => {
                        log::info!("rendering torn down");
                        gpu = None;
                    }
                    _ => {}
                }
            })
            .map_err(|e| anyhow!("rendering notifier: {e:?}"))?;
        ui.show()?;
    }

    let result = slint::run_event_loop();
    // The activity is gone. Android may start a new one in this process, so
    // stop what this one started: the window's callbacks and the state
    // reference each other, so `State` itself is never dropped.
    log::info!("event loop ended: {result:?}");
    let mut st = state.borrow_mut();
    st.demo = None;
    if let Some(mut s) = st.session.take() {
        s.shutdown();
    }
    drop(st);
    timer.stop();
    Ok(result?)
}

/// The built-in skin, then every `.slint` file in `<ext>/skins`.
fn scan_skins(ext_dir: Option<&Path>) -> Vec<SkinSource> {
    let mut skins = vec![SkinSource {
        name: "built-in".into(),
        path: None,
    }];
    let Some(dir) = ext_dir.map(|d| d.join("skins")) else {
        return skins;
    };
    let mut found: Vec<SkinSource> = std::fs::read_dir(&dir)
        .map(|r| r.flatten().map(|e| e.path()).collect::<Vec<_>>())
        .unwrap_or_default()
        .into_iter()
        .filter(|p| p.extension().is_some_and(|e| e == "slint"))
        .filter_map(|p| {
            let name = p.file_stem()?.to_str()?.to_string();
            Some(SkinSource {
                name,
                path: Some(p),
            })
        })
        .collect();
    found.sort_by(|a, b| a.name.cmp(&b.name));
    log::info!(
        "skins: built-in + {} in {}: {:?}",
        found.len(),
        dir.display(),
        found.iter().map(|s| &s.name).collect::<Vec<_>>()
    );
    skins.extend(found);
    skins
}

/// Hook a freshly created skin up to the app and give it the current state.
/// Properties the input tick keeps in sync (screen, selection, touch buttons,
/// game placement) catch up on the next tick and frame.
fn prepare_skin(ui: &ComponentInstance, state: &Rc<RefCell<State>>) -> Result<()> {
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
    let st = state.borrow();
    set(ui, "games", st.games_model.clone());
    set(
        ui,
        "menu",
        strings(&menu_labels(st.crt, &st.skins[st.skin].name)),
    );
    set(
        ui,
        "game-title",
        Value::String(st.game_title.as_str().into()),
    );
    if let Some(frame) = &st.frame {
        set(ui, "frame", Value::Image(frame.clone()));
    }
    Ok(())
}

/// Load skin `i` and put it on screen in place of the current one. On a
/// compile error the current skin stays and shows why.
fn switch_skin(current: &CurrentUi, state: &Rc<RefCell<State>>, i: usize) {
    let t = Instant::now();
    let name = state.borrow().skins[i].name.clone();
    let loaded = {
        let st = state.borrow();
        load_skin(&st.skins[i])
    };
    let ui = match loaded.and_then(|ui| prepare_skin(&ui, state).map(|_| ui)) {
        Ok(ui) => ui,
        Err(e) => {
            log::error!("skin {name}: {e:#}");
            let old = current.borrow().clone_strong();
            let msg = format!("{e:#}");
            let first_line = msg.lines().next().unwrap_or_default();
            show_toast(
                &mut state.borrow_mut(),
                &old,
                &format!("Skin \"{name}\": {first_line}"),
            );
            return;
        }
    };
    {
        let mut st = state.borrow_mut();
        st.skin = i;
        if let Some(f) = &st.skin_file
            && let Err(e) = std::fs::write(f, &name)
        {
            log::warn!("{}: {e}", f.display());
        }
        // Push screen, selection and menu state now, so the new skin's first
        // frame is already right.
        input_tick(&mut st, &ui);
    }
    if let Err(e) = ui.show() {
        log::error!("showing skin {name}: {e}");
        return;
    }
    // The old instance is dropped without `hide()`: hiding it would hide the
    // window both skins share.
    *current.borrow_mut() = ui.clone_strong();
    ui.window().request_redraw();
    log::info!(
        "switched to skin {name} in {:.0} ms",
        t.elapsed().as_secs_f64() * 1000.0
    );
}

fn show_toast(st: &mut State, ui: &ComponentInstance, msg: &str) {
    set(ui, "toasts", strings(&[msg.to_string()]));
    st.toast_until = Some(Instant::now() + Duration::from_secs(5));
    ui.window().request_redraw();
}

fn menu_labels(crt: bool, skin: &str) -> Vec<String> {
    MENU.iter()
        .map(|m| match m {
            MenuItem::Resume => "Resume".into(),
            MenuItem::Shader => format!("Shader    ◀ {} ▶", if crt { "CRT" } else { "Sharp" }),
            MenuItem::Skin => format!("Skin    ◀ {skin} ▶"),
            MenuItem::Reset => "Reset".into(),
            MenuItem::Quit => "Quit to library".into(),
        })
        .collect()
}

/// Input, menus and screen changes. Runs every few milliseconds.
fn input_tick(st: &mut State, ui: &ComponentInstance) {
    let now = Instant::now();
    let window = ui.window();
    let sf = window.scale_factor();
    let size = window.size().to_logical(sf);

    let (mut codes, fingers, analog) = {
        let mut raw = st.raw.borrow_mut();
        let fingers: Vec<(f32, f32)> = raw
            .fingers
            .values()
            .map(|&(x, y)| (x / sf, y / sf))
            .collect();
        if now - st.last_input_log >= Duration::from_secs(5) && !raw.seen.is_empty() {
            log::info!("input events in the last 5 s: {:?}", raw.seen);
            raw.seen.clear();
            st.last_input_log = now;
        }
        let analog = (raw.left_stick, raw.right_stick, raw.triggers);
        (raw.take_codes(), fingers, analog)
    };

    // Touch gamepad: a finger anywhere inside a button (with some slack)
    // holds it. Several fingers hold several buttons.
    if st.screen == Screen::Playing && !fingers.is_empty() {
        st.touch_visible = true;
    }
    for (i, b) in TOUCH_BUTTONS.iter().enumerate() {
        let (cx, cy) = b.centre(size.width, size.height);
        let r = b.size * 0.6;
        let held = st.screen == Screen::Playing
            && st.touch_visible
            && fingers
                .iter()
                .any(|&(x, y)| (x - cx).powi(2) + (y - cy).powi(2) <= r * r);
        if held != st.touch_held[i] {
            log::info!(
                "touch: {} {} ({} fingers down)",
                b.label,
                if held { "down" } else { "up" },
                fingers.len()
            );
        }
        st.touch_held[i] = held;
        if held {
            codes.push(b.code.to_string());
        }
    }
    let code_strs = || codes.iter().map(String::as_str);

    let mut actions = st.nav.update(code_strs(), analog.0, now);
    let (mut pad, hotkeys) = st.mapper.update(code_strs());
    pad.left_stick = analog.0;
    pad.right_stick = analog.1;
    pad.triggers = analog.2;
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
                    NavAction::Back | NavAction::Menu => {}
                    dir => st.selected = nav::grid_move(st.selected, st.games.len(), columns, *dir),
                }
            }
        }
        Screen::Playing => {
            // No session while the raw Vulkan demo runs.
            let mut s = st.session.as_mut();
            let mut open_menu = actions.contains(&NavAction::Menu);
            for ev in hotkeys {
                if ev.action == Action::Quit {
                    open_menu |= ev.pressed;
                } else if let Some(s) = s.as_deref_mut() {
                    s.hotkey(ev.action, ev.pressed);
                }
            }
            if open_menu {
                if let Some(s) = s
                    && s.status() != Status::Paused
                {
                    s.toggle_pause();
                }
                st.nav.swallow(code_strs(), now);
                st.menu_item = 0;
                st.screen = Screen::Paused;
            }
        }
        Screen::Paused => {
            let mut s = st.session.as_mut();
            let (mut resume, mut quit) = (false, false);
            for a in &actions {
                let item = MENU[st.menu_item];
                match a {
                    NavAction::Up | NavAction::Down => {
                        st.menu_item = nav::list_move(st.menu_item, MENU.len(), *a)
                    }
                    NavAction::Left | NavAction::Right if item == MenuItem::Shader => {
                        st.crt = !st.crt
                    }
                    NavAction::Left if item == MenuItem::Skin => {
                        st.want_skin = Some((st.skin + st.skins.len() - 1) % st.skins.len())
                    }
                    NavAction::Right if item == MenuItem::Skin => {
                        st.want_skin = Some((st.skin + 1) % st.skins.len())
                    }
                    NavAction::Back | NavAction::Menu => resume = true,
                    NavAction::Accept => match item {
                        MenuItem::Resume => resume = true,
                        MenuItem::Shader => st.crt = !st.crt,
                        MenuItem::Skin => st.want_skin = Some((st.skin + 1) % st.skins.len()),
                        MenuItem::Reset => {
                            if let Some(s) = s.as_deref_mut() {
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
                if let Some(mut s) = st.session.take() {
                    s.shutdown();
                }
                // Stops the renderer thread.
                st.demo = None;
                st.screen = Screen::Library;
                st.touch_visible = false;
            } else if resume {
                if let Some(s) = s
                    && s.status() == Status::Paused
                {
                    s.toggle_pause();
                }
                st.hold_until_release = true;
                st.screen = Screen::Playing;
            }
        }
    }

    if let Some(i) = open.filter(|_| st.screen == Screen::Library) {
        st.selected = i;
        open_game(st, ui, i);
        st.nav.swallow(code_strs(), now);
    }
    st.pad = if st.screen == Screen::Playing {
        pad
    } else {
        Default::default()
    };

    // Push changed state to the skin.
    let was_playing = get_number(ui, "screen") == 1.0;
    let screen = match st.screen {
        Screen::Library => 0,
        Screen::Playing => 1,
        Screen::Paused => 2,
    };
    set_if_changed(ui, "screen", screen as f64);
    set_if_changed(ui, "selected", st.selected as f64);
    set_if_changed(ui, "menu-item", st.menu_item as f64);
    if st.screen == Screen::Paused {
        let labels = menu_labels(st.crt, &st.skins[st.skin].name);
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
            window.request_redraw();
        }
    }
    if st.screen == Screen::Playing && !was_playing {
        window.request_redraw();
    }
    update_touch_buttons(st, ui, size.width, size.height);
    if st.toast_until.is_some_and(|t| now >= t) {
        st.toast_until = None;
        set(ui, "toasts", strings(&[]));
        window.request_redraw();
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

/// Every Game Boy file in `/storage/*/ROMs/gb` and `.../gbc`, by name only.
fn scan_gb_folders() -> Vec<Game> {
    let t = Instant::now();
    let mut games = Vec::new();
    let volumes = std::fs::read_dir(STORAGE)
        .map(|r| r.flatten().map(|e| e.path()).collect::<Vec<_>>())
        .unwrap_or_default();
    for volume in volumes {
        for system in ["gb", "gbc"] {
            let dir = volume.join("ROMs").join(system);
            let read = match std::fs::read_dir(&dir) {
                Ok(r) => r,
                Err(e) => {
                    if dir.parent().is_some_and(Path::exists) {
                        log::warn!("cannot read {}: {e}", dir.display());
                    }
                    continue;
                }
            };
            for path in read.flatten().map(|e| e.path()) {
                let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
                    continue;
                };
                if name.to_lowercase().ends_with(".zip")
                    || tessera_loader::SystemKind::from_file_name(name).is_some()
                {
                    games.push(Game {
                        title: clean_title(name),
                        path,
                        demo: false,
                    });
                }
            }
        }
    }
    games.sort_by_key(|g| g.title.to_lowercase());
    log::info!(
        "library: {} Game Boy files in {:.2} s",
        games.len(),
        t.elapsed().as_secs_f64()
    );
    games
}

/// "Aladdin (U) [S][!].zip" → "Aladdin".
fn clean_title(file_name: &str) -> String {
    let stem = Path::new(file_name)
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or(file_name);
    let cut = stem.find(['(', '[']).unwrap_or(stem.len());
    let t = stem[..cut].trim();
    if t.is_empty() {
        stem.to_string()
    } else {
        t.to_string()
    }
}

fn open_game(st: &mut State, ui: &ComponentInstance, i: usize) {
    let Some(game) = st.games.get(i) else { return };
    if game.demo {
        let Some(own) = st.own_device.clone() else {
            return;
        };
        match RawDemo::start(&own) {
            Ok(demo) => {
                st.demo = Some(demo);
                st.game_title = game.title.clone();
                set(
                    ui,
                    "game-title",
                    Value::String(st.game_title.as_str().into()),
                );
                // A Slint overlay on top of the raw Vulkan frames.
                show_toast(st, ui, &own.info);
                st.screen = Screen::Playing;
                st.hold_until_release = true;
                ui.window().request_redraw();
            }
            Err(e) => {
                log::error!("raw Vulkan demo: {e:#}");
                show_toast(st, ui, &format!("Raw Vulkan demo: {e:#}"));
            }
        }
        return;
    }
    let t = Instant::now();
    let result = std::fs::read(&game.path)
        .map_err(anyhow::Error::from)
        .and_then(|bytes| {
            let name = game
                .path
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or_default();
            Ok(tessera_loader::load(name, bytes)?)
        });
    match result {
        Ok(loaded) => {
            let s = Session::new(loaded, st.paths.clone(), st.config.clone());
            log::info!(
                "opened {} ({}) in {:.0} ms",
                game.title,
                s.info().name,
                t.elapsed().as_secs_f64() * 1000.0
            );
            st.game_title = s.title().to_string();
            set(ui, "game-title", Value::String(s.title().into()));
            st.session = Some(s);
            st.screen = Screen::Playing;
            st.hold_until_release = true;
            st.last_emulated = Instant::now();
            st.pacing.reset();
            ui.window().request_redraw();
        }
        Err(e) => log::error!("{}: {e:#}", game.path.display()),
    }
}

/// Runs just before Slint draws each frame: emulate up to now, draw the game
/// texture, and ask for another frame while a game is running.
fn frame_hook(st: &mut State, ui: &ComponentInstance, gpu: &mut GameRenderer) {
    if st.demo.is_some() {
        demo_frame_hook(st, ui);
        return;
    }
    let State {
        session,
        audio,
        pad,
        frame,
        ..
    } = st;
    let Some(session) = session.as_mut() else {
        return;
    };
    let now = Instant::now();
    let new_frame = session.update(now - st.last_emulated, pad, audio);
    st.last_emulated = now;
    if st.screen == Screen::Playing {
        st.pacing.record(now, new_frame);
    }

    let window = ui.window();
    let size = window.size();
    let sf = window.scale_factor();
    if let Some(p) = gpu.draw(session.framebuffer(), (size.width, size.height), st.crt) {
        if let Some(img) = p.new_image {
            log::info!("game image {}x{} at ({}, {})", p.w, p.h, p.x, p.y);
            *frame = Some(img.clone());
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

/// The frame hook while the raw Vulkan demo runs: show its newest finished
/// frame, scaled to fit, and keep redrawing.
fn demo_frame_hook(st: &mut State, ui: &ComponentInstance) {
    let Some(demo) = st.demo.as_mut() else { return };
    let window = ui.window();
    if let Some(img) = demo.before_render() {
        st.frame = Some(img.clone());
        set(ui, "frame", Value::Image(img));
    }
    let size = window.size().to_logical(window.scale_factor());
    let (w, h) = RawDemo::SIZE;
    let scale = (size.width / w as f32).min(size.height / h as f32);
    let (fw, fh) = (w as f32 * scale, h as f32 * scale);
    set_if_changed(ui, "frame-x", ((size.width - fw) / 2.0) as f64);
    set_if_changed(ui, "frame-y", ((size.height - fh) / 2.0) as f64);
    set_if_changed(ui, "frame-width", fw as f64);
    set_if_changed(ui, "frame-height", fh as f64);
    window.request_redraw();
}

/// Discards audio. Android audio output (AAudio) is not part of this spike.
struct NullAudio;

impl tessera_platform::AudioOutput for NullAudio {
    fn queue(&mut self, _samples: &[f32]) {}
    fn buffered_frames(&self) -> usize {
        // Report the buffer as exactly on target so the resampler keeps the
        // nominal rate.
        48_000 * Config::default().audio.latency_ms as usize / 1000
    }
    fn sample_rate(&self) -> u32 {
        48_000
    }
}

/// Compile a skin with the interpreter, as the desktop spike does. A file skin
/// is read from storage each time, so edits show up on the next switch.
fn load_skin(source: &SkinSource) -> Result<ComponentInstance> {
    let t = Instant::now();
    let mut compiler = slint_interpreter::Compiler::new();
    // Skins are written against a fixed language edition, so newer Slint
    // releases keep loading them the same way.
    compiler.set_edition((1, 19));
    let result = match &source.path {
        Some(path) => spin_on::spin_on(compiler.build_from_path(path.clone())),
        None => spin_on::spin_on(
            compiler.build_from_source(DEFAULT_SKIN.into(), "skins/default.slint".into()),
        ),
    };
    for d in result.diagnostics() {
        log::warn!("skin {}: {d}", source.name);
    }
    if result.has_errors() {
        let first = result
            .diagnostics()
            .find(|d| d.level() == slint_interpreter::DiagnosticLevel::Error)
            .map(|d| {
                let (line, _) = d.line_column();
                format!("line {line}: {}", d.message())
            })
            .unwrap_or_default();
        return Err(anyhow!("{first}"));
    }
    let def = result
        .component("App")
        .context("the skin has no exported `App` component")?;
    let ui = def.create()?;
    log::info!(
        "skin {} compiled and created in {:.0} ms",
        source.name,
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

fn set_if_changed(ui: &ComponentInstance, name: &str, n: f64) {
    if get_number(ui, name) != n {
        set(ui, name, Value::Number(n));
    }
}

fn strings(items: &[String]) -> Value {
    let v: Vec<Value> = items
        .iter()
        .map(|s| Value::String(s.as_str().into()))
        .collect();
    Value::Model(ModelRc::new(VecModel::from(v)))
}

/// Tiles for the library grid. One shared placeholder thumbnail: running
/// every game for a few seconds to grab one (as the desktop spike does) would
/// take minutes for a full SD card.
fn game_model(games: &[Game]) -> Value {
    let thumb = Image::from_rgba8(SharedPixelBuffer::<Rgba8Pixel>::clone_from_slice(
        &[0x30, 0x38, 0x48, 0xff].repeat(160 * 144),
        160,
        144,
    ));
    let tiles: Vec<Value> = games
        .iter()
        .map(|g| {
            Value::Struct(Struct::from_iter([
                ("title".to_string(), Value::String(g.title.as_str().into())),
                (
                    "system".to_string(),
                    Value::String(if g.demo { "Vulkan" } else { "Game Boy" }.into()),
                ),
                ("thumb".to_string(), Value::Image(thumb.clone())),
            ]))
        })
        .collect();
    Value::Model(ModelRc::new(VecModel::from(tiles)))
}
