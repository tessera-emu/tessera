//! Tessera desktop shell (Windows / Linux / macOS): sets up Slint's winit
//! backend with wgpu and runs the app from `crates/app`.
//!
//! Usage: `tessera [folder...]`. Games are listed from the folders given,
//! else from the current directory. `TESSERA_SKIN=file.slint` starts with
//! that skin instead of the built-in one; `TESSERA_AUTOSTART=title` starts
//! the first game whose title contains it.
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

use std::path::PathBuf;

use anyhow::{Context, Result};
use tessera_app::{AudioOutput, NullAudio, Paths, Platform, SkinSource};

fn main() -> Result<()> {
    env_logger::Builder::from_env(env_logger::Env::default().default_filter_or("info")).init();

    let mut library_dirs: Vec<PathBuf> = std::env::args_os().skip(1).map(PathBuf::from).collect();
    if library_dirs.is_empty() {
        library_dirs.push(PathBuf::from("."));
    }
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
        library_dirs,
        paths: resolve_paths()?,
        skin,
        autostart: std::env::var("TESSERA_AUTOSTART").ok(),
        // Presenting waits for vsync, so continuous redraws track the display.
        vsync: None,
        input: Box::new(
            platform_input::DesktopInput::new(&sdl).context("starting SDL for controllers")?,
        ),
        audio,
    })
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
