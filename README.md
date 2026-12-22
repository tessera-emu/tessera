<p align="center"><img src="assets/icons/tessera.svg" width="96" alt="Tessera icon"></p>

# Tessera

One emulator, many systems: a single integrated Rust codebase (not a
plugin-core host) aiming to cover consoles from the 8-bit era up through
the PS3 and Xbox 360.

> Status: early. The Game Boy and Game Boy Color play with sound, battery
> saves, save states, rewind and fast-forward, on every licensed cartridge
> type (clocks, rumble and tilt included), and pass the standard accuracy tests. The Tessera app runs them on
> desktop and Android: one Slint UI for a controller, touch, mouse or
> keyboard, with a game library, shaders and skins. The PlayStation, the
> first of the bigger systems, plays too: with a recompiler for x86-64 and
> ARM64, and 3D drawn on the GPU at up to 9× its resolution. Early builds
> are on the [releases page](https://github.com/tessera-emu/tessera/releases).
> See the [roadmap](docs/ROADMAP.md).

![Tessera's Systems screen: the Game Boy and Game Boy Color, with the Home, Systems and All games bar along the top](docs/images/ui/02-systems.png)

| dmg-acid2 (pixel-perfect against the reference) | Libbet and the Magic Floor |
|---|---|
| ![dmg-acid2 test ROM rendered by Tessera](docs/images/dmg-acid2.png) | ![Libbet and the Magic Floor running in Tessera](docs/images/libbet.png) |

<sub>[dmg-acid2](https://github.com/mattcurrie/dmg-acid2) by Matt Currie
(MIT). [Libbet and the Magic Floor](https://github.com/pinobatch/libbet) by
Damian Yerrick (zlib). Neither ROM is included in this repository.</sub>

## Layout

| Path                  | Purpose |
|-----------------------|---------|
| `crates/core`         | Platform-agnostic core: `System` trait, cycle scheduler, `Bus`, save states, input, framebuffer, the `Disc` trait |
| `crates/platform`     | Traits frontends implement: video, audio, input, storage |
| `crates/cpu`          | CPU front ends shared across systems: SM83 (Game Boy) and MIPS R3000A (PlayStation); PPC, ARM… planned |
| `crates/jit`          | Shared IR and recompiler: executable memory, dynasm-rs for x86-64 and ARM64; the PlayStation's MIPS so far |
| `crates/gpu`          | The GPU device Tessera owns (`ash` + wgpu), shared with Slint and, later, raw Vulkan renderers |
| `crates/loader`       | Opens game files (plain, `.zip`, or discs, `.chd`, `.cue`/`.bin`, `.pbp` and others, read a sector at a time), identifies the system, builds it. `--example headless` runs a game without a window; `--example discs` says what's on disc images |
| `crates/session`      | Everything around a running game, shared by all frontends: config, input mapping, pacing, audio sync, saves, states, rewind, firmware search |
| `systems/gb`          | Game Boy |
| `systems/psx`         | PlayStation, with its software GPU and the wgpu renderer for higher resolutions |
| `crates/app`          | The Tessera app: library, menus and skins on Slint, shared by the shells (Phase 3, in progress) |
| `frontends/desktop`   | Windows / Linux / macOS shell for `crates/app` (Slint winit backend) |
| `frontends/android`   | Android shell for `crates/app` (Slint on `android-activity`); `build-apk.ps1` builds the APK |

**Rule:** `core`, `cpu` and `systems/*` never touch the OS; `jit` only for executable memory. Everything
platform-specific lives in `platform` implementations inside a frontend.

The docs are listed in [docs/README.md](docs/README.md), with the standard new
ones follow.

Adding a system? [docs/systems/adding-a-system.md](docs/systems/adding-a-system.md) is the checklist:
what a system crate implements, where it plugs into the app, and how it's
tested.

## Building

Requirements: Rust (stable), a C toolchain and CMake (SDL3 is built from
source and linked statically), and a Vulkan driver.

```sh
cargo run -- path/to/games  # the library: games in the folder and below it
cargo test --workspace --exclude tessera-desktop
```

Test ROMs (Blargg's, Mooneye's and the acid2 tests) are not included.
`tools/fetch-gb-test-roms.sh` downloads them into `test-roms/gb/`; then run
`cargo test --release -p tessera-gb --test test_roms -- --nocapture`. See
[docs/systems/gb/test-roms.md](docs/systems/gb/test-roms.md) for the results.
The PlayStation's are fetched by `tools/fetch-psx-test-roms.sh`; see
[docs/systems/psx/test-roms.md](docs/systems/psx/test-roms.md).

How to use it (keys, touch controls, folders, firmware, the config file) is in
[Using Tessera](docs/guide/using-tessera.md).

## Targets

`x86_64` and `aarch64` on Windows and Linux, `aarch64` macOS (via MoltenVK),
and `aarch64-linux-android`. iOS is out of scope (no JIT allowed).

## Support

If you'd like to support Tessera's development, you can do so on
[Patreon](https://www.patreon.com/packetthrower).

## Legal

Tessera is free software: you can redistribute it and change it under the
terms of the GNU General Public License, version 3 or (at your option) any
later version; see [LICENSE](LICENSE). Every release package also carries
`THIRD-PARTY-LICENSES.txt`, the licenses of the crates and other code
built into it (`packaging/stage.sh licenses`, from `about.toml`).

Tessera ships no BIOS, firmware, keys or games. Users supply dumps of
hardware and software they own.

The shaders that come with Tessera are RetroArch presets by their
authors, from [libretro/slang-shaders](https://github.com/libretro/slang-shaders);
see [crates/app/shaders/CREDITS.md](crates/app/shaders/CREDITS.md) for who
wrote each and under which license.

The app's fonts are [Chakra Petch](https://github.com/m4rc1e/Chakra-Petch),
[Inter](https://github.com/rsms/inter) and
[Space Grotesk](https://github.com/floriankarsten/space-grotesk), all under
the SIL Open Font License 1.1; the licenses are in
[crates/app/fonts](crates/app/fonts).
