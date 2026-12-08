//! Tessera desktop shell (Windows / Linux / macOS): sets up Slint's winit
//! backend with wgpu and runs the app from `crates/app`.
//!
//! Usage: `tessera [folder...]`. Games are listed from the folders given,
//! else from the current directory. `TESSERA_SKIN=file.slint` starts with
//! that skin instead of the built-in one.
//!
//! Phase 3.1 in progress: the app shows the library; playing games, SDL3
//! gamepads and audio come back as the app grows (see `docs/ROADMAP.md`).
//! `input.rs` and `audio.rs` are the previous frontend's SDL3 glue, kept for
//! that step and still used by the prototypes.

use std::path::PathBuf;

use anyhow::{Context, Result};
use tessera_app::{Platform, SkinSource};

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

    tessera_app::run(Platform { library_dirs, skin })
}
