//! Phase 3 spike: does the Slint + wgpu stack chosen in
//! `docs/research/gui-evaluation.md` hold up on a real Android device?
//!
//! 1. Slint starts through `android-activity`, renders with wgpu (its Skia
//!    renderer on Android), and shows the desktop spike's default skin
//!    compiled at runtime by `slint-interpreter`.
//! 2. The library lists the Game Boy files in `/storage/*/ROMs/gb`; opening
//!    one runs the game in Slint's frame hook through the desktop spike's
//!    integer-scale game pass, and the log reports frame pacing. Needs "All
//!    files access" (MANAGE_EXTERNAL_STORAGE) to read the SD card. No audio.
//! 3. Input: raw Android touch, key and joystick events (through a patched
//!    Slint backend, see `vendor/`) become the desktop app's input
//!    codes, for the game, the menus and a multi-touch on-screen gamepad.
//! 4. Skins: `.slint` files in the app's `files/skins` folder are picked
//!    from the pause menu and swapped in while running.
//! 5. The GPU device is ours: created with `ash`, wrapped by wgpu, handed to
//!    Slint. The "Raw Vulkan demo" library entry runs a raw Vulkan renderer
//!    on a second queue of that device, shown by Slint without copies.
//!
//! Build and install with `prototypes/slint-android/build-apk.ps1`; read the
//! log with `adb logcat -s tessera`. Results are in `docs/research/gui-evaluation.md`.

#[cfg(target_os = "android")]
mod app;
#[cfg(target_os = "android")]
mod game_renderer;
#[cfg(target_os = "android")]
mod input;
#[cfg(target_os = "android")]
mod libcxx_shim;
/// The desktop spikes' frame statistics, included by path: the common crate
/// also carries the desktop SDL glue, which this spike doesn't build.
#[cfg(target_os = "android")]
#[path = "../../common/src/stats.rs"]
mod stats;
#[cfg(target_os = "android")]
mod vulkan;

#[cfg(target_os = "android")]
#[unsafe(no_mangle)]
fn android_main(app: slint::android::AndroidApp) {
    android_logger::init_once(
        android_logger::Config::default()
            .with_max_level(log::LevelFilter::Info)
            .with_tag("tessera"),
    );
    log_panics();
    if let Err(e) = app::run(app) {
        log::error!("{e:#}");
    }
}

/// Send panics to logcat; by default they vanish on Android.
#[cfg(target_os = "android")]
fn log_panics() {
    std::panic::set_hook(Box::new(|info| {
        log::error!("panic: {info}");
    }));
}
