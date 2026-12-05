//! Tessera desktop frontend: SDL3 for windowing/input/audio, Vulkan (via
//! `tessera-gpu`) for presentation, `tessera-session` for everything else.
//!
//! Usage: `tessera <game file>` (plain or zipped).
//!
//! Default keys (all remappable in config.toml): arrows = D-pad,
//! X / Z = A / B, Enter = Start, Right Shift = Select, P = pause,
//! . = frame advance, Tab (hold) / ` (toggle) = fast-forward,
//! Backspace (hold) = rewind, F5 / F7 = save / load state, F6 / F8 = slot,
//! F12 = screenshot, F2 = reset, Esc = quit.
//!
//! Files: config in the platform config dir (`%APPDATA%\tessera` on
//! Windows), saves/states/screenshots in the data dir. Set `TESSERA_HOME`
//! to keep everything in one folder instead (portable mode).

mod audio;
mod input;

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use anyhow::{Context, Result, bail};
use raw_window_handle::{HasDisplayHandle, HasWindowHandle};
use sdl3::event::{Event, WindowEvent};
use tessera_session::{Config, InputMapper, Paths, Session, Status};

/// How long a notice stays in the window title.
const NOTICE_DURATION: Duration = Duration::from_secs(3);

fn main() -> Result<()> {
    env_logger::Builder::from_env(env_logger::Env::default().default_filter_or("info")).init();

    let Some(rom_path) = std::env::args().nth(1) else {
        bail!("usage: tessera <game file>");
    };

    let paths = resolve_paths()?;
    log::info!("config: {}", paths.config_file.display());
    let config = match Config::load_or_create(&paths.config_file) {
        Ok(c) => c,
        Err(e) => {
            log::error!("{}: {e}; using defaults (file left untouched)", paths.config_file.display());
            Config::default()
        }
    };

    let bytes = std::fs::read(&rom_path).with_context(|| format!("reading {rom_path}"))?;
    let name = Path::new(&rom_path).file_name().and_then(|n| n.to_str()).unwrap_or(&rom_path);
    let loaded = tessera_loader::load(name, bytes).with_context(|| format!("loading {name}"))?;
    if let Some(archive) = &loaded.file.archive {
        log::info!("{archive}: using {:?}", loaded.file.name);
    }

    let mapper_bindings = config.input.bindings.clone();
    let mut session = Session::new(loaded, paths, config);
    let info = session.info().clone();
    log::info!("{:?} on {} @ {:.4} fps", session.title(), info.name, info.frame_rate);

    let sdl = sdl3::init()?;
    let video = sdl.video()?;
    let (fw, fh) = (session.framebuffer().width, session.framebuffer().height);
    let window = video
        .window("Tessera", fw * 4, fh * 4)
        .vulkan()
        .resizable()
        .high_pixel_density()
        .build()
        .context("creating window")?;

    let (pw, ph) = window.size_in_pixels();
    let mut presenter = tessera_gpu::Presenter::new(
        window.display_handle()?.as_raw(),
        window.window_handle()?.as_raw(),
        pw,
        ph,
    )?;

    let mut audio = audio::SdlAudio::new(&sdl.audio()?, info.audio_sample_rate)?;
    let mut input = input::SdlInput::new(sdl.gamepad()?);
    let mut mapper = InputMapper::new(&mapper_bindings);
    let mut event_pump = sdl.event_pump()?;

    let mut title = TitleBar::default();
    let mut last = Instant::now();

    'main: loop {
        for event in event_pump.poll_iter() {
            match event {
                Event::Quit { .. } => break 'main,
                Event::Window { win_event: WindowEvent::PixelSizeChanged(..), .. } => presenter.resize(),
                Event::GamepadAdded { which, .. } => input.gamepad_added(which),
                Event::GamepadRemoved { which, .. } => input.gamepad_removed(which),
                _ => {}
            }
        }

        let (codes, analog) = input.poll(&event_pump.keyboard_state());
        let (mut pad, hotkeys) = mapper.update(codes.iter().map(String::as_str));
        pad.left_stick = analog.left_stick;
        pad.right_stick = analog.right_stick;
        pad.triggers = analog.triggers;
        for ev in hotkeys {
            if session.hotkey(ev.action, ev.pressed) {
                break 'main;
            }
        }

        let now = Instant::now();
        session.update(now - last, &pad, &mut audio);
        let rumble = if session.status() == Status::Paused { 0.0 } else { session.system().rumble() };
        input.set_rumble(rumble);
        last = now;

        for notice in session.take_notices() {
            title.notice = Some((notice.text, notice.at));
        }
        title.apply(&window, &session);

        // Vsynced: this blocks until the next display refresh.
        presenter.present(session.framebuffer(), window.size_in_pixels())?;
    }

    session.shutdown();
    Ok(())
}

/// Platform config/data folders, or one folder in portable mode.
fn resolve_paths() -> Result<Paths> {
    if let Some(home) = std::env::var_os("TESSERA_HOME") {
        let home = PathBuf::from(home);
        return Ok(Paths::new(&home, &home));
    }
    let config = dirs::config_dir().context("no config directory on this system")?.join("tessera");
    let data = dirs::data_dir().context("no data directory on this system")?.join("tessera");
    Ok(Paths::new(&config, &data))
}

/// Until the GUI exists, status and notices are shown in the window title.
#[derive(Default)]
struct TitleBar {
    current: String,
    notice: Option<(String, Instant)>,
}

impl TitleBar {
    fn apply(&mut self, window: &sdl3::video::Window, session: &Session) {
        let mut t = format!("{} - Tessera", session.title());
        match session.status() {
            Status::Running => {}
            Status::Paused => t.push_str("  [Paused]"),
            Status::FastForward => t.push_str("  [Fast-forward]"),
            Status::Rewinding => t.push_str("  [Rewinding]"),
        }
        t.push_str(&format!("  [Slot {}]", session.slot()));
        if let Some((text, at)) = &self.notice {
            if at.elapsed() < NOTICE_DURATION {
                t.push_str("  — ");
                t.push_str(text);
            } else {
                self.notice = None;
            }
        }
        if t != self.current {
            let _ = window.set_title(&t);
            self.current = t;
        }
    }
}
