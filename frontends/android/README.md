# Android frontend (planned)

- Kotlin + Jetpack Compose shell: library, settings, touch overlay, Android TV navigation.
- Rust core as a `cdylib` built with `cargo-ndk` for `aarch64-linux-android`, bridged via `uniffi` or `jni`.
- Rendering: `SurfaceView` → `ANativeWindow` → Vulkan surface, reusing `tessera-gpu`.
- Audio: AAudio (via `cpal` or `oboe`), implementing `tessera_platform::AudioOutput`.
- Storage: Storage Access Framework, implementing `tessera_platform::Storage`.
- Must support 16 KB page sizes (Android 15+).
- Optional custom Turnip driver loading on Adreno (libadrenotools).
