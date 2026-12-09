//! Tessera Android shell: sets up Slint's android-activity backend and runs
//! the app from `crates/app`.
//!
//! Games are listed from `<volume>/ROMs/gb` and `<volume>/ROMs/gbc` on each
//! storage volume (the layout ES-DE and most Android frontends use); reading
//! them needs "All files access" (MANAGE_EXTERNAL_STORAGE).
//!
//! Runs under `TesseraActivity` (`java/`), which keeps the app in immersive
//! full screen. Build and install with `frontends/android/build-apk.ps1`;
//! read the log with `adb logcat -s tessera`.
//!
//! Input: keys and controllers through the patched backend's input filter
//! (`input.rs`); touches go to Slint. Sound: AAudio (`audio.rs`).
//!
//! Lifecycle: leaving the screen tears down Slint's window, and the app
//! pauses the game behind its menu, pauses sound and saves (the process may
//! be killed in the background). An activity restart runs `android_main`
//! again in the same process; the GPU device and vsync thread are reused,
//! and the previous run closes its own sound stream.

#[cfg(target_os = "android")]
mod audio;
#[cfg(target_os = "android")]
mod input;
#[cfg(target_os = "android")]
mod libcxx_shim;
#[cfg(target_os = "android")]
mod vsync;

#[cfg(target_os = "android")]
#[unsafe(no_mangle)]
fn android_main(app: slint::android::AndroidApp) {
    android_logger::init_once(
        android_logger::Config::default()
            .with_max_level(log::LevelFilter::Info)
            .with_tag("tessera"),
    );
    // Panics vanish on Android unless sent to logcat.
    std::panic::set_hook(Box::new(|info| log::error!("panic: {info}")));
    if let Err(e) = run(app) {
        log::error!("{e:#}");
    }
}

#[cfg(target_os = "android")]
fn run(app: slint::android::AndroidApp) -> anyhow::Result<()> {
    // Config, saves and states live in the app's private storage for now.
    let data = app
        .internal_data_path()
        .ok_or_else(|| anyhow::anyhow!("no internal data path"))?;
    let paths = tessera_app::Paths::new(&data.join("config"), &data.join("data"));
    // `files/autostart` under /sdcard/Android/data/<package>/, which `adb
    // push` can reach: part of a game's title to start at launch.
    let autostart = app
        .external_data_path()
        .and_then(|d| std::fs::read_to_string(d.join("autostart")).ok())
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());
    slint::android::init(app.clone()).map_err(|e| anyhow::anyhow!("slint::android::init: {e}"))?;
    let input = input::AndroidInput::install(&app)?;
    // Slint renders on Tessera's GPU device; this must happen before the
    // event loop creates the window surface.
    if let Some(gpu) = tessera_app::gpu::slint_config() {
        i_slint_backend_android_activity::set_requested_graphics_api(Some(
            i_slint_core::graphics::RequestedGraphicsAPI::WGPU30(gpu),
        ))
        .map_err(|e| anyhow::anyhow!("handing Slint the GPU device: {e}"))?;
    }
    tessera_app::run(tessera_app::Platform {
        library_dirs: rom_dirs(),
        paths,
        autostart,
        vsync: Some(vsync::Choreographer::get()),
        input: Box::new(input),
        skin: tessera_app::SkinSource::BuiltIn,
        audio: match audio::AAudioOutput::new() {
            Ok(out) => Box::new(out),
            Err(e) => {
                log::warn!("no sound: {e:#}");
                Box::new(tessera_app::NullAudio)
            }
        },
    })
}

/// `<volume>/ROMs/<system>` for every storage volume and supported system.
#[cfg(target_os = "android")]
fn rom_dirs() -> Vec<std::path::PathBuf> {
    let volumes = std::fs::read_dir("/storage")
        .map(|r| r.flatten().map(|e| e.path()).collect::<Vec<_>>())
        .unwrap_or_default();
    volumes
        .iter()
        .flat_map(|v| ["gb", "gbc"].map(|s| v.join("ROMs").join(s)))
        .collect()
}
