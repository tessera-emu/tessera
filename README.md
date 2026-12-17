<p align="center"><img src="assets/icons/tessera.svg" width="96" alt="Tessera icon"></p>

# Tessera

One emulator, many systems: a single integrated Rust codebase (not a
plugin-core host) aiming to cover consoles from the 8-bit era up through
the PS3 and Xbox 360.

> Status: early. The Game Boy and Game Boy Color play with sound, battery
> saves, save states, rewind and fast-forward, on every licensed cartridge
> type (clocks, rumble and tilt included). The Tessera app runs them on
> desktop and Android: one Slint UI for a controller, touch, mouse or
> keyboard, with a game library, shaders and skins. There are no release
> builds yet; next are those, then Game Boy and Game Boy Color accuracy.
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
| `crates/core`         | Platform-agnostic core: `System` trait, cycle scheduler, `Bus`, save states, input, framebuffer |
| `crates/platform`     | Traits frontends implement: video, audio, input, storage |
| `crates/cpu`          | CPU front ends shared across systems (SM83 started; MIPS, PPC, ARM… planned) |
| `crates/jit`          | Shared IR + Cranelift recompiler (placeholder) |
| `crates/gpu`          | The GPU device Tessera owns (`ash` + wgpu), shared with Slint and, later, raw Vulkan renderers |
| `crates/loader`       | Opens game files (plain or `.zip`), identifies the system, builds it. `--example headless` runs a game without a window |
| `crates/session`      | Everything around a running game, shared by all frontends: config, input mapping, pacing, audio sync, saves, states, rewind, firmware search |
| `systems/gb`          | Game Boy |
| `crates/app`          | The Tessera app: library, menus and skins on Slint, shared by the shells (Phase 3, in progress) |
| `frontends/desktop`   | Windows / Linux / macOS shell for `crates/app` (Slint winit backend) |
| `frontends/android`   | Android shell for `crates/app` (Slint on `android-activity`); `build-apk.ps1` builds the APK |

**Rule:** `core`, `cpu`, `jit` and `systems/*` never touch the OS. Everything
platform-specific lives in `platform` implementations inside a frontend.

Adding a system? [docs/adding-a-system.md](docs/adding-a-system.md) is the checklist:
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
[docs/gb-test-roms.md](docs/gb-test-roms.md) for the results.

Default keys (remap them in `config.toml`):

| Key | Action | Key | Action |
|---|---|---|---|
| Arrows | D-pad | P | Pause |
| X / Z | A / B | . | Frame advance |
| Enter / Right Shift | Start / Select | Tab (hold) / `` ` `` | Fast-forward / toggle |
| F5 / F7 | Save / load state | Backspace (hold) | Rewind |
| F6 / F8 | Previous / next slot | F12 | Screenshot |
| F2 | Reset | Esc | Pause menu |
| F3 | Frame-rate counter | F11 | Fullscreen |

Gamepads are hot-pluggable, with a notice when one connects or
disconnects; the left and right triggers rewind and fast-forward, and
Select + Y (North) shows the frame-rate counter. A binding can be such a
combo: `"Pad:Back+Pad:North"` acts while every part is held, and its
buttons don't also act on their own meanwhile.

On a touch screen, touching the game shows an on-screen gamepad laid out
for the system (a d-pad, the face buttons, Select and Start, and rewind
and fast-forward, held like the triggers), beside the picture in
landscape and under it in portrait; pressing a key or a
controller button hides it again. Several fingers work at once. Touch
controls in the pause menu lets you drag its controls where you want them
and make them bigger or smaller, kept per system and orientation, and
turns the rewind and fast-forward buttons off if you'd rather not have
them (the ◀◀ ▶▶ chip). On
desktop, `TESSERA_MOUSE_TOUCH=1` makes the mouse a finger, for trying it.

On desktop the pause menu also sets the window: Window size steps
through whole multiples of the game's screen that fit the monitor (A,
or Left and Right), and Fullscreen and Borderless switch those on and
off. All three are remembered for the next start.

Cheats, in the pause menu, takes Game Genie and GameShark codes, and an
address with its value (`C123=05`) on any system. Each is switched on and
off by itself. They're kept per game in the data folder's `cheats`, in
RetroArch's `.cht` format, so its files work too: name one after the game.

Config lives in `%APPDATA%\tessera` on Windows (`~/.config/tessera` on
Linux), and saves, states, screenshots and cheats go in the platform data folder. Set `TESSERA_HOME` to keep everything in one folder.

Settings → Folders lists the game folders and the BIOS folders, adds and
removes them (Android: through its own folder picker), and says whether
each system's firmware is found. On desktop it also moves saves, states
and screenshots to another folder (say, one that syncs): everything is
copied, and the originals go only once every copy has worked; X moves
them back. On Android, firmware goes in
`Android/data/io.github.tessera_emu.tessera/files/bios`, where a file
manager or `adb push` reaches it.

Firmware is found by file name in the data folder's `bios` folder and in
any collections added there, up to two folder levels deep, so an existing
collection works as it is. The same folders can be set in `config.toml`:

```toml
[paths]
bios = ['L:\library\bios']
roms = ['L:\roms']
game_data = 'D:\Sync\tessera'
```

Game folders are used alongside any given on the command line. The
library follows changes to them while the app runs. They're searched two
levels deep, and two more inside a folder named for a system as
[ES-DE](https://es-de.org) names them (`gb`, `gbc`). A `bios` folder beside
those is searched for firmware without being added.
In the library, `/` (Y on a gamepad) searches, F (X) filters by system,
V (Select) switches between grid and list, Page Up / Page Down (the
shoulder buttons) jump to the previous or next letter, and Space (R2)
marks a favorite. The library opens on the game played last.
On desktop, O opens a game file outside the library, and a file dropped on
the window starts at once, zipped or not.

For proper titles, put No-Intro DAT files (Logiqx XML) in the data
folder's `dats` folder or alongside the games: a game the DAT lists by
its SHA-1 gets the DAT's name. Each game is read once, in the
background, and what was found is kept until the file changes.

The Game Boy boot ROMs are optional. `dmg_boot.bin` (or `gb_bios.bin`)
plays the startup logo before original games, and `cgb_boot.bin` before
Color games. `cgb_boot.bin` also gives original games the colors a Game
Boy Color picks for them: choose the Game Boy Color screen palette. With Hardware set to Super Game
Boy, games made for it show their own colors and border; `sgb2_boot.bin`
plays its logo first.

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
