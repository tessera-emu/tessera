// Release builds on Windows are GUI programs: no console window opens with
// them. The command-line tools attach to the terminal they were run from
// (`window::attach_console`).
#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

//! Tessera desktop shell (Windows / Linux / macOS): sets up Slint's winit
//! backend with wgpu and runs the app from `crates/app`.
//!
//! Usage: `tessera [folder or game...]`. Games are listed from the folders
//! given and those under `roms` in the config file, and the list follows
//! changes to them. A game file given (as "Open with" does) starts at once.
//! `TESSERA_SKIN=file.slint` starts with that skin instead of the built-in
//! one; `TESSERA_AUTOSTART=title` starts the first game whose title
//! contains it.
//!
//! `tessera import-saves` and `tessera export-saves` move battery saves to
//! and from RetroArch, then exit (`--help` says how).
//!
//! Config and saves: the platform's config and data folders (`%APPDATA%` on
//! Windows), or one folder with `TESSERA_HOME`; the same places as the
//! previous frontend.
//!
//! Input: keys through the window, controllers through SDL3 (`input.rs`, the
//! previous frontend's glue, shared with the prototypes). Sound: SDL3
//! (`audio.rs`, also shared), at 48 kHz; SDL converts to the device.

mod audio;
mod input;
mod platform_input;
mod window;

use std::path::PathBuf;

use anyhow::{Context, Result};
use tessera_app::{AudioOutput, Folders, NullAudio, Paths, Platform, SkinSource};

fn main() -> Result<()> {
    let first = std::env::args_os().nth(1).unwrap_or_default();
    let first = first.to_string_lossy();
    if tessera_app::save_transfer::is_command(&first) || first == "bench" {
        window::attach_console();
    }
    // Before any window: the taskbar groups windows by it.
    window::set_app_user_model_id();
    env_logger::Builder::from_env(env_logger::Env::default().default_filter_or("info")).init();

    // `tessera import-saves` and `export-saves` move saves to and from
    // RetroArch, then exit.
    let args: Vec<String> = std::env::args_os().skip(1).map(|a| a.to_string_lossy().into_owned()).collect();
    if let Some(command) = args.first().filter(|a| tessera_app::save_transfer::is_command(a)) {
        return tessera_app::save_transfer::run(command, &args[1..], resolve_paths()?);
    }

    // `tessera bench [games]` measures the app on a made-up library (see
    // `tessera_app::bench`), then exits.
    let bench = (args.first().map(String::as_str) == Some("bench")).then(|| {
        args.get(1)
            .and_then(|n| n.parse().ok())
            .unwrap_or(tessera_app::bench::DEFAULT_GAMES)
    });
    // Folders are listed; the first game file starts.
    let (game_files, game_dirs): (Vec<PathBuf>, Vec<PathBuf>) = match bench {
        Some(_) => Default::default(),
        None => std::env::args_os().skip(1).map(PathBuf::from).partition(|p| p.is_file()),
    };
    let skin = match std::env::var_os("TESSERA_SKIN") {
        Some(path) => SkinSource::File(path.into()),
        None => SkinSource::BuiltIn,
    };

    // Slint renders through wgpu on Tessera's GPU device, which the app's
    // own renderers share.
    let gpu = tessera_app::gpu::slint_config().unwrap_or_default();
    slint::BackendSelector::new()
        .backend_name("winit".into())
        .require_wgpu_30(gpu)
        .with_winit_window_attributes_hook(window::with_app_identity)
        .select()
        .context("selecting Slint's winit backend with wgpu")?;

    // SDL serves controllers and sound.
    // SDL has no window of its own here, so let controllers report while
    // the Slint window has focus.
    sdl3::hint::set("SDL_JOYSTICK_ALLOW_BACKGROUND_EVENTS", "1");
    let sdl = sdl3::init().context("starting SDL")?;
    let audio: Box<dyn AudioOutput> = match open_audio(&sdl) {
        Ok(out) => Box::new(out),
        Err(e) => {
            log::warn!("no sound: {e:#}");
            Box::new(NullAudio)
        }
    };

    tessera_app::run(Platform {
        folders: Folders::Dirs(game_dirs),
        paths: resolve_paths()?,
        skin,
        autostart: std::env::var("TESSERA_AUTOSTART").ok(),
        open: game_files.into_iter().next(),
        bench,
        // Presenting waits for vsync, so continuous redraws track the display.
        vsync: None,
        input: Box::new(
            platform_input::DesktopInput::new(&sdl).context("starting SDL for controllers")?,
        ),
        audio,
        pick_file: Some(Box::new(pick_game_file)),
        pick_folder: Some(Box::new(|title: &str| rfd::FileDialog::new().set_title(title).pick_folder())),
        pick_save_folder: None,
        window: Some(Box::new(window::WinitWindow)),
    })
}

/// The system's open dialog, for one game file.
fn pick_game_file() -> Option<std::path::PathBuf> {
    rfd::FileDialog::new()
        .set_title("Open a game")
        .add_filter("Games", &tessera_app::game_extensions())
        .add_filter("All files", &["*"])
        .pick_file()
}

/// The output rate. SDL converts to whatever the device runs at.
const AUDIO_RATE: u32 = 48_000;

fn open_audio(sdl: &sdl3::Sdl) -> Result<audio::SdlAudio> {
    audio::SdlAudio::new(&sdl.audio()?, AUDIO_RATE)
}

/// `TESSERA_HOME` keeps everything in one folder (portable mode); otherwise
/// config goes in the platform's config folder and saves, states and
/// screenshots in its data folder.
fn resolve_paths() -> Result<Paths> {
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
