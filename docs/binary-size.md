# Binary size: what Tessera's desktop build carries, and how to shrink it

Four build settings shrink the macOS desktop binary from 46.7 MiB to 31.5 MiB, a third smaller. The trimmed build runs a Game Boy Color game and the library normally. The settings are `strip`, fat LTO, `panic = "abort"`, and Slint without the renderers and tray it pulls in by default. Most of the remaining 31 MiB pays for features: the C++ shader compilers for RetroArch presets (about 6 MB) and Slint's compiler for runtime skins (about 3.5 MB). The roadmap's figure of about 12 MB for the skin interpreter is too high; measured, it is about 3.5 MB. Android was not measured, because this Mac has no NDK. CI's APK artifact is 23 MB. Android draws with its own Skia renderer, so the Slint change should not affect it, but CI's APK build is the check.

Measured 2026-12-11 on macOS (Apple silicon), at `main` `e9c1d2f`, building `cargo build --release -p tessera-desktop`. The profile settings were tried through `CARGO_PROFILE_RELEASE_*` environment variables.

## What's in, as of 2026-12-13

Two of the four settings are in, and the Android shell got the same Slint trim:

- `strip = true` in `[profile.release]`.
- Slint and the skin interpreter without default features, in `crates/app`, `frontends/desktop` and `frontends/android`. Android no longer builds the winit backend, the software renderer or the tray.
- `frontends/android/build-apk.ps1` strips the NDK's `libc++_shared.so` as it goes into the APK: 8.9 MB to 1.3 MB.

| Build | Before | After |
|---|---|---|
| Android APK (release, built locally) | 57.6 MB | 39.0 MB |
| `libtessera_android.so` | 48.7 MB | 37.6 MB |
| Windows `tessera.exe` | 47.2 MB | 45.0 MB (strip changes nothing there: the symbols are in the `.pdb`) |

The APK ran on the Retroid: the library found 2,907 games on the SD card and a Game Boy Color game ran at full speed with sound. The APK the release workflow built on 2026-12-13 was 57.7 MB, so the 23 MB above is probably the compressed artifact download, not the APK.

Not in:

- **Fat LTO.** On Windows (MSVC, x86-64) the link ran over an hour on one thread, peaked at 17 GB of memory, and was stopped before it finished. GitHub's standard runners have 16 GB. The macOS figure above (153 s) shows the cost depends heavily on the target; it could be tried again on the macOS or Linux jobs alone.
- **`panic = "abort"`.** About 4 MB on macOS. It needs the check described under it below: with `abort`, a panic in a background thread ends the whole app.

## The four settings, one at a time

Each row adds to the one above it.

| Build | Size | Saved | Release build | Cost |
|---|---|---|---|---|
| Today: `lto = "thin"`, `codegen-units = 1` | 46.7 MiB | | 79 s | |
| + `strip = true` | 39.3 MiB | 7.4 | 76 s | Crash backtraces show addresses, not function names |
| + `lto = "fat"` | 36.8 MiB | 2.5 | 153 s | About 75 s more per release build |
| + `panic = "abort"` | 32.6 MiB | 4.2 | 129 s | A panic ends the process at once instead of unwinding |
| + Slint without unused renderers and tray | 31.5 MiB | 1.1 | 110 s | None on desktop |

Build times are from a warm cache and vary by a few seconds between runs.

**`strip`** removes the symbol table (`__LINKEDIT` drops from 9.0 to 5.8 MB). Rust still prints panic messages and locations; only symbolized backtraces go. If symbolized crash reports matter later, keep a separate debug-symbols file (`split-debuginfo`) next to each release instead of shipping the symbols.

**Fat LTO** optimizes across all crates at once. It costs build time, not run time; CI's release job pays it, everyday `cargo build` does not.

**`panic = "abort"`** drops the unwinding tables and landing pads (`__eh_frame` falls from 1.9 MB to 44 KB, `__gcc_except_tab` from 983 KB to 152 KB). Nothing in Tessera depends on unwinding: no `catch_unwind` outside the `slang_compat` example, and no save is written from a `Drop` (the only `Drop` is Android's audio stream). Battery saves and the auto-save state are written by the session, not on the way out of a panic, so a crash loses nothing it would not lose today. Android's panic hook (`frontends/android/src/lib.rs`) still logs the panic before the process ends. One thing to keep in mind: with `abort`, a panic in a background thread ends the whole app, where today only that thread dies. Check Tessera's background threads (library scan, shader downloads) for `unwrap` or `expect` that could fire before switching.

**Slint's default features** bring in an OpenGL femtovg renderer, a software renderer and the system tray. The desktop never uses them: `frontends/desktop/src/main.rs` requires the winit backend on wgpu (`require_wgpu_30`), drawn with `renderer-femtovg-wgpu`. The change on branch `binary-size`:

- `crates/app/Cargo.toml`: `slint` with `default-features = false` and `std`, `compat-1-2`, `accessibility`, plus the two `unstable-*` features it had; `slint-interpreter` with `default-features = false` and `std`, `compat-1-2`.
- `frontends/desktop/Cargo.toml`: `slint` with `default-features = false` and `std`, `compat-1-2`, `accessibility`, `backend-winit`, plus its existing features.

`accessibility` stays on (screen readers). `muda`, a native-menu crate, stays because the winit backend depends on it outright. Android's `slint` line (`frontends/android/Cargo.toml`) was left alone; it gets `std` and `accessibility` through `tessera-app` either way.

## Where the remaining 31 MiB goes

Code is about 22.6 MB (`__text`) and constant data 7.5 MB (`__const`); the rest is strings, relocation and symbol tables. Shares below come from the symbol table of the thin-LTO build, so they are approximate: generic code from `core`, `alloc` and `hashbrown` (about 4.8 MB together) is counted where it was instantiated, not to the crate that used it.

| Part | About | What it is | Can it go? |
|---|---|---|---|
| glslang and SPIRV-Cross (C++) | 5.9 MB | Compile and reflect RetroArch's slang shaders, for both runtimes | No: shaders need them. librashader's Vulkan runtime needs SPIRV-Cross (`reflect-cross`); dropping the Vulkan runtime would drop shader support from 93% of presets to 46% |
| Slint's compiler and interpreter | 3.5 MB | `i-slint-compiler` (2.8 MB), `slint-interpreter` (0.4 MB), and `pulldown-cmark` and friends | Only by compiling the built-in skin ahead of time and making runtime skins optional; folder skins are a feature, so not recommended |
| naga | 1.4 MB | wgpu's shader translator, also librashader's wgpu runtime | No |
| Slint runtime | 1.6 MB | `i-slint-core`, winit backend, femtovg-wgpu renderer | No |
| wgpu | 1.2 MB | `wgpu-core`, `wgpu-hal` | No |
| Text shaping and fonts | about 1.5 MB | harfrust, skrifa, read-fonts, zeno, parley, fontique | No |
| Unicode data | about 3 MB | Mostly in `__const`; looks like ICU4X data (line breaking, properties) pulled in by Slint's text stack | Not checked: find which crate brings it and whether a smaller data set exists |
| Images and SVG | about 1 MB | `image`, `zune-*`, `png`, `usvg`, `resvg`, `tiny-skia` | Partly: check which `image` formats are enabled; Tessera needs PNG, and SVG for icons |
| HTTPS | about 0.5 MB | `rustls`, `ring`, `ureq` (Get shaders) | No |
| persy | 0.3 MB | `librashader-cache`, a shader cache database | Maybe: librashader can be built without its cache |
| Tessera itself | 0.6 MB | All Tessera crates | |
| Embedded assets | 2 MB | Fonts 812 KB, bundled shaders 868 KB, shader catalog 186 KB, icons | Fonts: keep only the weights used (about 0.5 MB) |

## Still to check

- On desktop: a game with an upscaler and a shader, Get shaders (HTTPS), and a folder skin, the parts near what changed.
- On the Retroid: a game with a shader on, which goes through the Skia renderer and librashader's Vulkan runtime.
- Linux and macOS packages built with these settings (the release workflow does both).

## Smaller follow-ups

- Fonts: list the weights the skins use and drop the rest. `SpaceGrotesk-Variable` and `Inter-Variable` are full variable fonts; subsetting them to the weights and characters used would save most of their size.
- The Unicode data: find the crate (`cargo tree -i icu_segmenter` and the like) and see whether Slint offers a lighter option.
- `image` crate features: enable only the formats Tessera reads.
- `librashader` without `librashader-cache` (persy), if the shader cache isn't worth 0.3 MB plus its files on disk.
- Built-in skin compiled ahead of time with `slint-build`, keeping the interpreter only for folder skins. Worth it only if size becomes pressing on Android; it would also cut start-up time.

**Decided 2026-12-14:** the interpreter ships in every build, since folder skins and the planned skins repo need it, and the fonts stay whole: Chakra Petch is already only its 600 and 700 weights, and Inter and Space Grotesk are one variable file each (a static file per weight would be larger). Subsetting them to the characters used isn't safe, since game titles can hold any character.

## How the numbers were taken

Sizes are of `target/release/tessera` after each build. Sections from `size -m`. Code per crate from `nm -n --defined-only`, taking each symbol's size as the distance to the next one, and the crate from the Rust v0 mangled name. The trimmed binary was run with a sandboxed `HOME` on Link's Awakening DX and the library screen.

While testing, an old Link's Awakening DX auto-save from before Game Boy Color support resumed into the game's new Color mode as a white screen. That is a save-state bug, not a size one; a fix was proposed in its own session.
