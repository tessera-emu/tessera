//! Tessera Android shell: sets up Slint's android-activity backend and runs
//! the app from `crates/app`.
//!
//! Games are listed from `<volume>/ROMs/gb` and `<volume>/ROMs/gbc` on each
//! storage volume (the layout ES-DE and most Android frontends use); reading
//! them needs "All files access" (MANAGE_EXTERNAL_STORAGE).
//!
//! Build and install with `frontends/android/build-apk.ps1`; read the log
//! with `adb logcat -s tessera`.
//!
//! Phase 3.1 in progress: the app shows the library. Our own GPU device, the
//! raw input hook, audio and lifecycle handling move in from
//! `prototypes/slint-android` as the app grows (see `docs/ROADMAP.md`).

#[cfg(target_os = "android")]
mod libcxx_shim;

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
    slint::android::init(app).map_err(|e| anyhow::anyhow!("slint::android::init: {e}"))?;
    tessera_app::run(tessera_app::Platform {
        library_dirs: rom_dirs(),
        skin: tessera_app::SkinSource::BuiltIn,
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
