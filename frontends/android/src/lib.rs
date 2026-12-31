//! Tessera Android shell: sets up Slint's android-activity backend and runs
//! the app from `crates/app`.
//!
//! Games are listed from folders the user picks in the system's folder
//! picker (Start in the library, or A when it's empty). The app keeps read
//! access to each through the Storage Access Framework, so it needs no
//! storage permission (`folders.rs`).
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
mod folders;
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
    let mut paths = tessera_app::Paths::new(&data.join("config"), &data.join("data"));
    // Skins and shaders go where a file manager or `adb push` can put them:
    // /sdcard/Android/data/<package>/files/skins.
    // So do firmware files.
    paths.bios_listed = true;
    if let Some(external) = app.external_data_path() {
        paths.skins = external.join("skins");
        paths.shaders = external.join("shaders");
        paths.bios = external.join("bios");
        paths.settings = external.join("settings.toml");
    }
    // `files/autostart` under /sdcard/Android/data/<package>/, which `adb
    // push` can reach: part of a game's title to start at launch.
    let autostart = app
        .external_data_path()
        .and_then(|d| std::fs::read_to_string(d.join("autostart")).ok())
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());
    // `files/bench` there, with a number of games, runs the benchmark once
    // (see `tessera_app::bench`): the file is used up.
    let bench = app.external_data_path().and_then(|d| {
        let file = d.join("bench");
        let text = std::fs::read_to_string(&file).ok()?;
        let _ = std::fs::remove_file(&file);
        Some(text.trim().parse().unwrap_or(tessera_app::bench::DEFAULT_GAMES))
    });
    slint::android::init(app.clone()).map_err(|e| anyhow::anyhow!("slint::android::init: {e}"))?;
    let input = input::AndroidInput::install(&app)?;
    // The design's 1280×720 scaled to fill the screen, as on desktop.
    i_slint_backend_android_activity::set_scale_policy(Some(|_, w, h| tessera_app::screen_scale(w, h)))
        .map_err(|e| anyhow::anyhow!("set_scale_policy: {e}"))?;
    // Slint renders on Tessera's GPU device; this must happen before the
    // event loop creates the window surface.
    if let Some(gpu) = tessera_app::gpu::slint_config() {
        i_slint_backend_android_activity::set_requested_graphics_api(Some(
            i_slint_core::graphics::RequestedGraphicsAPI::WGPU30(gpu),
        ))
        .map_err(|e| anyhow::anyhow!("handing Slint the GPU device: {e}"))?;
    }
    tessera_app::run(tessera_app::Platform {
        folders: tessera_app::Folders::Platform(Box::new(folders::SafFolders::new(
            app.clone(),
        ))),
        paths,
        autostart,
        open: None,
        bench,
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
        // Games come from the picked folders.
        pick_file: None,
        pick_folder: None,
        pick_save_folder: Some(Box::new(folders::SafSavePicker::new(app.clone()))),
        window: None,
    })
}

