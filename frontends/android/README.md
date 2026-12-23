# Android frontend

The same Slint app as on desktop (see [the roadmap](../../docs/ROADMAP.md),
Phase 3), in a thin Android shell. Proven in a prototype first;
results in [gui-evaluation.md](../../docs/research/gui-evaluation.md#android-spike).

- A `cdylib` on `android-activity`, run by `TesseraActivity` (`java/`, a
  NativeActivity that also keeps the app in immersive full screen), built
  with `cargo-ndk` for `aarch64-linux-android` and packaged into an APK by
  script (`javac`, `d8`, `aapt2`, `zipalign`, `apksigner`; no Gradle).
- UI: `crates/app` with Slint's Android backend (Skia through wgpu).
- Rendering: the Vulkan device from `tessera-gpu`, shared with wgpu and
  Slint; later also the raw Vulkan renderers.
- Input: raw touch, keys and joysticks through Slint's backend input hook
  (`set_input_filter`, patched in `vendor/` until upstream has one).
- Audio: AAudio, implementing `tessera_platform::AudioOutput`.
- Game folders: the Storage Access Framework (`src/folders.rs`). The user
  picks each folder once in the system picker and the app keeps read access;
  no storage permission. Only keeping saves beside `ROMs` (a setting) asks
  for "All files access", as the picker can't reach a card's root.
- Pacing: driven by the display's vsync (Choreographer).
- 16 KB page sizes (Android 15+): the build script checks the library's
  segment alignment (NDK r28+ links for 16 KB) and page-aligns it in the APK.
- Optional custom Turnip driver loading on Adreno (libadrenotools).
