# Building Tessera

How to build and test Tessera, the platforms it's built for, and what's
where in the code. To only use it, [install it](../guide/install.md) instead.

Requirements: Rust (stable), a C toolchain and CMake (SDL3 is built from
source and linked statically), and a Vulkan driver (Metal on macOS).

```sh
cargo run -- path/to/games  # the library: games in the folder and below it
cargo test --workspace --exclude tessera-desktop
```

Test ROMs (Blargg's, Mooneye's and the acid2 tests) are not included.
`tools/fetch-gb-test-roms.sh` downloads them into `test-roms/gb/`; then run
`cargo test --release -p tessera-gb --test test_roms -- --nocapture`. See
[docs/systems/gb/test-roms.md](../systems/gb/test-roms.md) for the results.
The PlayStation's are fetched by `tools/fetch-psx-test-roms.sh`; see
[docs/systems/psx/test-roms.md](../systems/psx/test-roms.md).

## Targets

`x86_64` and `aarch64` on Windows, Linux and macOS (drawing with Metal there),
and `aarch64-linux-android`. iOS is out of scope (no JIT allowed).

## Layout

| Path                  | Purpose |
|-----------------------|---------|
| `crates/core`         | Platform-agnostic core: `System` trait, cycle scheduler, `Bus`, save states, input, framebuffer, the `Disc` trait |
| `crates/platform`     | Traits frontends implement: video, audio, input, storage |
| `crates/cpu`          | CPU front ends shared across systems: SM83 (Game Boy) and MIPS R3000A (PlayStation); PPC, ARM… planned |
| `crates/chips`        | Sound and video chips shared across systems: the SN76489 (all of Sega's so far) and the YM2413 (Master System, and the NES's VRC7) |
| `crates/jit`          | Shared IR and recompiler: executable memory, dynasm-rs for x86-64 and ARM64; the PlayStation's MIPS and the 32X's SH-2 |
| `crates/gpu`          | The GPU device Tessera owns (`ash` + wgpu), shared with Slint and, later, raw Vulkan renderers |
| `crates/loader`       | Opens game files (plain, `.zip`, or discs, `.chd`, `.cue`/`.bin`, `.pbp` and others, read a sector at a time), identifies the system, builds it. `--example headless` runs a game without a window; `--example discs` says what's on disc images |
| `crates/session`      | Everything around a running game, shared by all frontends: config, input mapping, pacing, audio sync, saves, states, rewind, firmware search |
| `systems/gb`          | Game Boy |
| `systems/psx`         | PlayStation, with its software GPU and the wgpu renderer for higher resolutions |
| `crates/app`          | The Tessera app: library, menus and skins on Slint, shared by the shells |
| `frontends/desktop`   | Windows / Linux / macOS shell for `crates/app` (Slint winit backend) |
| `frontends/android`   | Android shell for `crates/app` (Slint on `android-activity`); `build-apk.ps1` builds the APK |

**Rule:** `core`, `cpu`, `chips` and `systems/*` never touch the OS; `jit` only for executable memory. Everything
platform-specific lives in `platform` implementations inside a frontend.
