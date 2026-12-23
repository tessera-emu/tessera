# Adding a system

What a new system (an emulator core, in RetroArch's terms) needs before it
can be added to Tessera. Copy the checklists into your pull request and tick
them off. Something you can't do yet is fine if the pull request says so.

Tessera is one Rust codebase, not a host for plugin cores. A system is a
crate in `systems/<id>` that implements the `System` trait in
`crates/core`. The app builds every feature (the library, settings, save
states, rewind, shaders, the on-screen gamepad) against that trait. A
system that implements it well gets all of them, and almost nothing in the
app needs to know about it.

The Game Boy (`systems/gb`) is the worked example throughout.

## Before you start

- [ ] **Order:** check the order in [the roadmap](../ROADMAP.md#phase-6-next-systems)
  (PS1, NES, Game Boy Advance, SNES and Genesis, onward), and open an issue
  saying what you're starting. Two people shouldn't build the same system.
- [ ] **What the app supports:** your system shouldn't need something the
  app doesn't have yet. If it does, raise it before building around it:
  - two screens or a touch screen ([Multiple screens](../ROADMAP.md#multiple-screens-before-the-ds-and-3ds))
  - more than one player ([Multiple users and players](../ROADMAP.md#multiple-users-and-players-parts-1-and-2-in-phase-5))
  - discs: the loader reads `.cue`/`.bin`, `.chd`, `.pbp` and other disc
    images a sector at a time (`crates/loader/src/disc`), and a game's other
    discs from an `.m3u` or their `(Disc N)` names (`System::discs`, `change_disc`)
  - a keyboard or a mouse (a light gun, or anything else that points at the
    picture, is there: `System::light_gun`)
  - 3D drawn on the GPU ([the heavy-systems research](../research/heavy-systems.md))
- [ ] **A plan:** for a core that takes more than a pull request or two,
  `docs/systems/<id>/plan.md`, like [the PlayStation's](psx/plan.md), agreed
  before the code.
- [ ] **License:** Tessera is GPL-3.0-or-later. Write the code yourself, or
  port code whose license is GPL-compatible, and credit where it came from.
  Code under a non-commercial or otherwise GPL-incompatible license can't
  come in, however it's rewritten.
- [ ] **Nothing copyrighted:** no BIOS, firmware, keys or games in the
  repository, nor in tests or screenshots. Test ROMs aren't committed either
  (see Testing below). Screenshots in the pull request show test ROMs or
  freely licensed homebrew, never commercial games.

## The system crate

- [ ] **`systems/<id>`:** `<id>` is the system's ES-DE folder name (`nes`,
  `gba`, `snes`, `megadrive`, `psx`; see [the systems list](README.md)). It depends
  on `tessera-core`, plus `tessera-cpu` or `tessera-jit` where those are
  shared.
- [ ] **No OS:** no files, threads, windows, sockets, clocks or randomness
  from outside. Input comes in, and pictures, sound and saves go out, as
  plain data. That's what lets every frontend and the headless tests run it.
  The one exception so far is a cartridge clock reading the time of day when
  a save loads, so it can catch up.
- [ ] **Deterministic:** the same game, the same saves and the same input
  give the same frames and sound, every run and after any save state. Save
  states, rewind, input recording and netplay depend on it. Keep any
  pseudo-random state inside the machine and in its save states, and don't
  depend on hash map order.
- [ ] **Portable:** it builds and runs on Windows, Linux and macOS (x86-64
  and ARM64) and on Android (aarch64). No `unsafe` unless a JIT needs it,
  with a comment saying why.
- [ ] **Fast enough:** within the [performance budgets](../ROADMAP.md#performance-pass-before-phase-6)
  (proposed: emulation plus drawing under 5 ms a frame on the Retroid
  Pocket 5's Snapdragon 865) for every system the device class is meant to
  run.

## The `System` trait

Everything here is in `crates/core/src/lib.rs`. The methods with defaults
can be left out only where the system has nothing to offer.

- [ ] **`info()`:**
  - `id`: the ES-DE folder name; `name`: the full name ("Nintendo
    Entertainment System").
  - `frame_rate`: exact, not rounded (the Game Boy's is 59.7275). Pacing and
    the audio's rate control depend on it.
  - `audio_sample_rate` and `pixel_aspect`. The app uses `pixel_aspect`
    only while Settings › Video › Aspect correction is on, and that's one
    switch for every system, off by default. A system whose pixels aren't
    square (the NES's are 8:7) shows too narrow until it's turned on, so
    check it both ways and say so in the pull request.
  - `buttons`: each button the controller has, placed by **position**, with
    the label printed on it. Nintendo's A is on the right, so it's
    `Button::East` labeled "A". The controls page and the on-screen gamepad
    come from this list. Default bindings go by position, so a button placed
    right is bound right.
- [ ] **`run_frame`, `framebuffer`:** one emulated frame per call; the
  picture as RGBA, at the system's own resolution.
- [ ] **`drain_audio`:** interleaved stereo `f32` in -1 to 1, at
  `audio_sample_rate`. The app resamples to the device, so don't.
- [ ] **`save_state`, `load_state`:**
  - **Whole machine:** everything, so a loaded state runs on exactly as the
    saved one would have.
  - **Versioned:** a state from an older Tessera loads, or fails with a
    `StateError`. It never panics.
  - **Seen from outside:** no host pointers in it, and nothing tied to the
    build.
  - **The picture:** say whether a loaded state brings back the picture.
    The Game Boy's leaves it out, and the next frame draws it again. Leaving
    it out keeps states small, which matters because rewind keeps many: the
    NES experiment's state was 260 KB, 240 KB of it the picture.
- [ ] **`run_frame_with`:** only if more than one can play: the same frame,
  with an `InputState` for each player. `machine` and `machine_mut` are for
  two machines joined by a cable (`systems/gb/src/link.rs`).
- [ ] **`reset`, `soft_reset`:** `reset` is as if the power were switched
  off and on. `soft_reset` is the console's Reset button, where it has one
  that keeps memory (the NES's does); without one, leave it out and it's
  `reset`. The pause menu's Reset calls `soft_reset`.
- [ ] **`battery_save`, `load_battery_save`:** what the cartridge or memory
  card keeps.
  - **Format:** use the layout other emulators use for that system, so saves
    move in and out (see [the Game Boy's](gb/saves.md)).
  - **Loading:** accept files a little longer than expected (other
    emulators append data), and say clearly when one is too short.
- [ ] **`memory_regions`, `read_memory`, `write_memory`:** the system's
  memory, named, with reads that change nothing.
  - **Who uses them:** cheats and RetroAchievements.
  - **Naming:** follow how the system's cheat formats and RetroAchievements
    address memory.
- [ ] **`settings`, `apply_setting`:** the system's own options. Settings
  pages are made from this list, for the system and for each game.
  - **When they apply:** changes take effect at once, even mid-game.
  - **Saved values:** they're strings, kept in the config file as they are.
- [ ] **`bios_files`, `load_bios`:** each firmware file the system can use.
  - **Name:** the one RetroArch and ES-DE expect (`scph5501.bin`), with the
    other names common sets use in `alt_names`.
  - **Size:** given, so a wrong file is caught.
  - **Required or not:** say whether games can run without it. Where the
    hardware allows, games should run without it.
  - **Never** bundled.
- [ ] **`rumble`:** if the system's controllers or cartridges had it.
- [ ] **`diagnostics`:** a few lines on the machine for a developer (its
  cartridge, whether its CPU has locked up, what it wrote to a serial port).
  The `headless` example prints them.

## Wiring it into the app

These are the few places that list systems. Most are one line each.

- [ ] **`crates/loader/src/systems.rs`:** a `GameSystem` for each system the
  library sorts games under, and its place in `SYSTEMS`. One `SystemKind`
  can have several: the Game Boy crate plays Game Boy and Game Boy Color.
  - `id`: its ES-DE folder name, which the app and its files know it by
  - `name`: what people see (for the Game Boy, No-Intro's "Game Boy"
    without "Nintendo - "), the short `code` on badges, and the `maker`
  - `folders`: its ES-DE folder names (`genesis` beside `megadrive`) and
    common spellings, as `folder_key` has them
- [ ] **`crates/loader/src/lib.rs`:**
  - a `SystemKind` variant, with its `info`, `label`, `main_system`,
    `bios_files` and `settings`
  - its file extensions in `extensions`. The library and the desktop's Open
    dialog take them from there.
  - `identify`: the header's title, which of its systems a game is for
    (Game Boy or Game Boy Color), and hashes of exactly the bytes No-Intro
    or Redump hash. For the NES, that means without the iNES header. That's
    what matches games to DAT files. Leave `header_title` empty where the
    header has no title; `also` is for a game made for a newer system too,
    as many Game Boy games are for the Game Boy Color.
  - `load`: build the system from the game. Where its header has no title
    (the NES's), leave it empty and the file's name is used.
  - **A disc system:** `uses_discs`, and the disc formats from
    `disc::DISC_EXTENSIONS`. Its games aren't hashed: `identify_file` opens
    the disc and reads only what tells the game apart, as
    `disc::playstation` reads the PlayStation's serial and region. Until the
    core runs, `is_playable` is false: its games show in the library, and
    starting one says it can't be played yet.
- [ ] **`crates/app/src/library.rs`:** its folder names taken out of
  `OTHER_SYSTEMS`, the folders the library skips. A test checks the two
  lists don't overlap.
- [ ] **Icons:**
  - **Files:** `crates/app/systems/consoles/<id>.svg` and
    `controllers/<id>.svg`. Several are already there.
  - **Order:** added to `SYSTEM_ICONS` in `crates/app/src/lib.rs`, in
    `SYSTEMS` order.
- [ ] **`crates/app/skins/tokens.slint`:** the same system in
  `system-code`, `system-maker`, `system-icon` and `system-hue`, so skins
  show it. A test checks them against `SYSTEMS`.
- [ ] **Saves:** each of the system's RetroArch cores, in
  `crates/loader/src/saves.rs`, which import and export use. The conversions
  are the system crate's (the Game Boy's are in `systems/gb/src/retroarch.rs`).
  Where a core's files differ from Tessera's, say in the system's `saves.md`
  what carries over.
- [ ] **Docs,** to [the standard](../README.md):
  - its folder, `docs/systems/<id>/`, copied from
    [the templates](_template/): a README, and the others as they apply.
    [The Game Boy's](gb/README.md) is the example
  - its page for players, `docs/guide/<system>.md`, like
    [the Game Boy's](../guide/game-boy.md)
  - both in [the docs' contents](../README.md#contents)
  - the Tessera column in [the systems list](README.md)
  - its roadmap section, ticked
  - the README's table of what it plays, and the layout table in
    [Building](../development/building.md)

## What it gets without more work

Check each of these on desktop and on Android, and in the default skin and
the Library skin:

- [ ] **The library:**
  - its games found in its folders and named from DAT files
  - its system's tab and icon
  - recent games, favorites and search
- [ ] **Settings:**
  - its page, with its options, for all its games and for one game. From
    the pause menu, Settings opens at General, not at the playing
    system's page; that's known.
  - its controls page, showing the printed labels
  - input profiles
  - its firmware files in Settings › Folders, found or not
- [ ] **Playing:**
  - the pause menu
  - ten save-state slots with pictures, and the automatic state on exit
  - rewind and fast-forward
  - screenshots
  - shaders, and the screen's scaling and aspect
- [ ] **The on-screen gamepad:** laid out from `buttons`. It has a d-pad,
  up to four face buttons, Select and Start, and L1 and R1. If the
  controller has more (L2 and R2, a stick, a keypad), say so; the layout
  is in `crates/app/src/touch.rs`.
- [ ] **Battery saves:** written when the game saves, and still there after
  the app is closed and opened again.

## Testing

- [ ] **Unit tests** in the crate, for the parts that are easy to get wrong:
  CPU instructions, timers, mappers, save formats.
- [ ] **Test-ROM suite:** run headless by a test like
  `systems/gb/tests/test_roms.rs`.
  - **Where ROMs come from:** `test-roms/<id>/` (ignored by git) or a
    `TESSERA_<ID>_TEST_ROMS` folder. With none present, the test says so and
    passes. A script like `tools/fetch-gb-test-roms.sh`
    downloads them, pinned by SHA-256.
  - **Not in CI:** suites run locally; with many systems, CI would take too
    long.
  - **Results:** read from where each suite reports them (the serial port,
    memory, or a screenshot compared with its reference picture).
  - **In the PR:** a table of what passes and fails, and what's known to be
    missing; the same table goes in its `test-roms.md`. Known failures go in a list the test reads, like
    `systems/gb/tests/known-failures.txt`, so a new failure stands out.
- [ ] **Determinism test:**
  - **Save states:** run, save a state, run on and note the frame and sound;
    load the state, run the same frames again, and get the same frame and
    sound.
  - **Rewind** and **recordings:**
    `cargo run --release -p tessera-session --example replay -- <games>`
    records random play of each game and compares two playbacks, frame by
    frame; then it rewinds about two seconds and plays the same buttons on
    from there, comparing memory frame by frame. If the system has a clock that catches up when a state loads,
    implement `load_state_as_saved` too, which must not.
- [ ] **Headless run:**
  `cargo run --release -p tessera-loader --example headless -- <game> 3000`
  reports the speed and whether the CPU locked up, once the example knows
  the system (see Wiring it into the app).
- [ ] **Speed:** frames per second on desktop and on the Retroid (or the
  slowest device you have), in the pull request.
- [ ] **Speed check:** the system's made-up game and its limit in
  `crates/loader/tests/speed.rs`, which fails in CI when the system gets
  much slower.
- [ ] **Saves:** a battery save from each RetroArch core for the system
  comes in, and goes back out, without losing progress.
- [ ] **CI:** the checks CI runs pass:
  - `cargo clippy --workspace --all-targets -- -D warnings` and `cargo test`
    on Windows, Linux (x86-64 and ARM64) and macOS
  - the Android APK build

## The pull request

- [ ] **Reviewable:** a large system can come in parts: the crate with its
  tests first, then the app wiring. Each part should build and pass CI on
  its own.
- [ ] **Description:**
  - what works and what doesn't
  - the test-ROM table
  - speed numbers
  - which checklist items are left, and why
- [ ] **House style:**
  - US spelling in code, docs and the app's text
  - `cargo fmt -p` on a new crate only; the existing code isn't
    rustfmt-formatted, so don't reformat it
