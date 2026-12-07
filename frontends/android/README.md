# Android frontend (planned)

The same Slint app as on desktop (see [the roadmap](../../docs/ROADMAP.md),
Phase 3), in a thin Android shell. Proven in `prototypes/slint-android`;
results in [gui-evaluation.md](../../docs/gui-evaluation.md#android-spike).

- A `cdylib` on `android-activity` (NativeActivity), built with `cargo-ndk`
  for `aarch64-linux-android` and packaged into an APK by script (`aapt2`,
  `zipalign`, `apksigner`; no Gradle).
- UI: `crates/app` with Slint's Android backend (Skia through wgpu).
- Rendering: the Vulkan device from `tessera-gpu`, shared with wgpu and
  Slint; later also the raw Vulkan renderers.
- Input: raw touch, keys and joysticks through Slint's backend input hook
  (`set_input_filter`, patched in `vendor/` until upstream has one).
- Audio: AAudio, implementing `tessera_platform::AudioOutput`.
- Storage: Storage Access Framework, implementing `tessera_platform::Storage`.
- Pacing: driven by the display's vsync (Choreographer).
- Must support 16 KB page sizes (Android 15+).
- Optional custom Turnip driver loading on Adreno (libadrenotools).
