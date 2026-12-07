# Tessera Roadmap

## Strategy

Make the Game Boy a complete, polished experience **before** starting a
second console. The GB is small enough that accuracy work is cheap, which
leaves most of the effort for the parts every later system reuses: the
GUI, save states, rewind, input mapping, the game library, cheats, the
debugger and the Android app.

The rule that makes later consoles easier: **features are built against
traits in `tessera-core`, never against the Game Boy directly.** A new
system implements the core traits and gets every frontend feature for
free. Anything system-specific (a VRAM viewer, palette options) plugs in
through an optional extension trait.

Status key: `[ ]` not started · `[~]` in progress · `[x]` done

---

## Phase 0: Foundation (done)

- [x] Cargo workspace, crate layout, CI matrix (Linux x86/ARM, Windows, macOS, Android aarch64)
- [x] Core: `System` trait, scheduler, `Bus`, save-state serialization, input, framebuffer
- [x] Vulkan presenter, SDL3 desktop frontend, zip-aware loader, headless runner
- [x] GB: complete SM83 CPU, PPU (BG/window/sprites), timer, joypad, serial, OAM DMA, ROM-only + MBC1

---

## Phase 1: Emulation session & core services (done)

The plumbing the GUI sits on, in the portable `tessera-session` crate
shared by the desktop and (later) Android frontends. Unchecked items move
to the phase that needs them.

**Core trait additions** (`tessera-core`)
- [~] System description: display size, pixel aspect ratio, controller layout with button labels. File extensions and BIOS requirements come with the first system that needs them
- [x] Memory regions: named, readable/writable regions with guest addresses. Powers cheats, the debugger, the memory viewer and RetroAchievements
- [x] Settings schema: declarative toggles/choices/ranges so the GUI can render per-system options without knowing the system (GB: palette)
- [x] Battery-save hooks for cartridge RAM (RTC comes with MBC3 in Phase 2)

**Session runner**
- [x] Run loop owned by the session: pause, resume, frame advance, reset
- [x] Fast-forward: uncapped or a fixed multiplier, hold or toggle, muted
- [ ] Slow motion
- [x] Audio: dynamic rate control resampler (no crackle, no drift), volume
- [x] Rewind: ring buffer of XOR+RLE delta-compressed states, configurable length and granularity

**Persistence**
- [x] Config file (TOML) in platform folders, or one folder via `TESSERA_HOME` (portable mode). Missing options get defaults; a broken file is reported and never overwritten
- [ ] Per-game overrides layered on global settings
- [x] Battery saves (`.sav`) written on change and on exit, atomically
- [x] Ten save-state slots with PNG thumbnail, timestamp and system ID; auto-save on exit, resume on launch
- [x] Screenshots (PNG)

**Input**
- [x] Remappable bindings (keyboard and gamepad, several codes per action) and hotkeys
- [ ] Multiple binding profiles, per-system bindings
- [~] Hot-plugged controllers work; per-port assignment and turbo buttons remain

Until the GUI exists, status and notices show in the window title.

**Exit criteria (met):** the desktop app runs on the session crate, with
battery saves, state slots, rewind and fast-forward working from hotkeys.

---

## Phase 2: Game Boy audio and cartridges

Needed before the GUI is worth polishing: games without sound or saves
don't feel finished.

- [x] APU: 2 pulse channels with sweep and envelope, wave channel, noise channel, frame sequencer clocked from DIV, length/sweep/power-off quirks, output capacitor high-pass
- [~] Synthesis: event-stepped channels, each sample the exact average over its time slice (box filter). A windowed-sinc band-limited synthesizer can replace it if aliasing is audible on high notes
- [ ] Wave-RAM access glitches and envelope "zombie mode" (needed for full `dmg_sound` passes)
- [x] MBC2, MBC3 + real-time clock (runs on emulated time; `.sav` uses the VBA-M/BGB/mGBA 48-byte clock block and catches up on real time since the save), MBC30, MBC5 + rumble (wired to gamepad motors)
- [x] MBC1 multicart detection
- [x] Optional user-supplied boot ROM (`bios/gb/dmg_boot.bin`, can be turned off per system)
- [ ] Verify against Blargg's `dmg_sound` (the test harness reads its cart-RAM results)
- [ ] Speed: emulation dropped from ~75× to ~43× real time with the APU running. Fine on desktop; profile before Android

**Exit criteria:** commercial ROM-only, MBC1, MBC3 and MBC5 games boot
with sound and keep their saves across restarts. *(MBC1 confirmed with a
commercial game; MBC2/3/5 so far only with synthetic test cartridges.)*

---

## Phase 3: Desktop GUI

**Toolkit decision (first task).** Evaluate the candidates below, build a
small prototype in the top two (library grid + in-game pause overlay on a
running game + controller navigation), then record the decision here.

**Decision: Slint** (2026-12-06), rendering through wgpu on a device
Tessera owns, with runtime `.slint` skins. Raw Vulkan renderers for the
360 and PS3 share that device. egui and Slint were prototyped and
measured, then a Slint spike (wgpu game rendering, touch, skins) and a
raw Vulkan spike settled it. First milestone: prove the stack on a real
Android device. Details in [gui-evaluation.md](gui-evaluation.md).

| Candidate | Notes going in |
|---|---|
| **egui** | Immediate-mode; renders through the existing Vulkan presenter (`egui-ash-renderer`), so overlays and debug tools share one renderer. Fastest to build tooling with; default look needs theming work. Front-runner going in. |
| **Slint** | Declarative `.slint` markup, polished widgets, has an Android backend. Overlaying a live Vulkan game view is harder. |
| **GPUI** | Zed's GPU-accelerated Rust framework; strong look and performance. Owns its own renderer, so the game view would be a texture handed to it (fine for software-rendered systems; needs a GPU texture-sharing path for later consoles). Check platform maturity (especially Windows and Linux) and confirm it has no Android story, so Android stays on Compose. |
| **NSH** ([Native Shell](https://github.com/longbridge/nsh)) | One codebase (Rust or TSX) rendered with each platform's native views: Win32/Direct2D, AppKit, GTK 4, **Android views**, iOS, plus a GPUI backend. The only candidate that could share one UI between desktop and Android, replacing the separate Compose shell planned in Phase 6. Apps own their visual design (theme, Tailwind-style classes). Apache-2.0. Very young (first public in Oct 2026), so API stability is the main risk. To check: hosting our Vulkan game surface as a native child view (`nshm` native components), gamepad focus navigation, and whether a pure-Rust app avoids the JS runtime as the docs say. |

Evaluation criteria:
- Can it composite UI over a running game rendered by our Vulkan code, without a CPU round-trip?
- Windows, Linux and macOS support today, and how much could be reused on Android (or whether Android stays a separate Compose shell)
- Controller-only navigation and focus handling (couch mode)
- How good it looks out of the box, and how far theming goes
- Maturity: documentation, release cadence, API stability, licence compatibility with GPL-3.0
- Build impact: compile time, binary size, native dependencies

**Library and launching**
- [ ] Game library: watched folders, grid and list views, search and filter by system
- [ ] Metadata from ROM headers; content hashing (CRC32/SHA-1) for identification
- [ ] Optional No-Intro DAT matching for proper titles; box art later
- [ ] Recent games, favourites, open-file dialog, drag-and-drop (plain and zipped)

**In-game experience**
- [ ] Quick menu overlay on pause: resume, save/load slots with thumbnails, reset, settings, quit
- [ ] Toast notifications (state saved, controller connected), optional FPS/speed counter
- [ ] Fullscreen and borderless windows, window-size presets

**Settings screens**
- [ ] Video: integer / fit / stretch scaling, aspect correction, vsync, filters
- [ ] Audio: device, volume, latency
- [ ] Input: interactive rebinding ("press a button"), profiles, hotkeys
- [ ] Paths, plus per-system pages generated from `SystemSettings`

**Video filters and shaders**
- [ ] DMG palettes (classic green, greyscale, custom), LCD grid / pixel ghosting
- [ ] Vulkan post-processing pipeline (scanlines, CRT-style) that later systems reuse

**Couch / mini-PC mode**
- [ ] Fully controller-navigable UI, large-text "big picture" layout, launch straight into fullscreen

**Polish and distribution**
- [ ] Visual identity: theme, app icon, logo
- [ ] Release builds from CI to GitHub Releases: Windows zip, Linux AppImage, macOS `.app`

**Exit criteria:** a new user can install from GitHub Releases, point the
app at a ROM folder, pick a game with a controller, and play, save and
rewind without touching a config file or the keyboard.

---

## Phase 4: Game Boy Color & accuracy

- [ ] GBC: double-speed mode, VRAM/WRAM banking, colour palettes, HDMA/GDMA, CGB tile attributes and priority, colour-correction option
- [ ] PPU: pixel FIFO with variable mode 3 length, VRAM/OAM access blocking, LY=153 quirk, accurate OAM DMA timing
- [ ] CPU: memory accesses on M-cycle boundaries (`mem_timing`)
- [ ] Timer: TIMA overflow reload delay
- [ ] Super Game Boy borders and palettes (stretch)
- [ ] Test-ROM suites downloaded and run in CI, with a published pass/fail table:
  Blargg (`cpu_instrs`, `instr_timing`, `mem_timing`, `halt_bug`), `dmg-acid2`, `cgb-acid2`, a Mooneye subset

**Exit criteria:** all listed test ROMs pass, and a compatibility list of
50+ popular GB/GBC titles plays without known issues.

---

## Phase 5: Power-user features

- [ ] Cheats: Game Genie and GameShark codes for GB, generic RAM patches through `MemoryMap`, per-game cheat files
- [ ] Debugger: CPU registers, disassembly, breakpoints and watchpoints, step / step-over, memory editor
- [ ] GB-specific viewers via the extension trait: tiles, tile maps, OAM, palettes, I/O registers
- [ ] Input recording and playback (deterministic movies), useful for regression tests too
- [ ] RetroAchievements (stretch) via `MemoryMap`
- [ ] Link cable / netplay (stretch)

---

## Phase 6: Android

- [ ] App shell: Kotlin + Jetpack Compose, or the desktop UI itself if the Phase 3 toolkit choice (e.g. NSH) supports Android. Rust session crate as a `cdylib` built with `cargo-ndk`
- [ ] Vulkan rendering on a `SurfaceView`, AAudio output, Storage Access Framework for ROM folders
- [ ] Library, settings and save states sharing the desktop config schema and file formats
- [ ] Customisable touch overlay, physical controller support, Android TV navigation
- [ ] 16 KB page-size support; optional custom Adreno driver loading
- [ ] APK on GitHub Releases; F-Droid / Play Store later

**Exit criteria:** feature parity with desktop for everything in Phases 1–3.

---

## Phase 7: Next systems

Each new system should only need its emulation code plus its descriptor,
settings schema, memory map and (optionally) debugger panels.

1. **NES** (6502): proves the multi-system library and settings UX
2. **Game Boy Advance** (ARM7): first ARM front end; shares the GB audio and LCD ideas
3. **SNES** and **Genesis** (65C816, 68000 + Z80)
4. **PS1** (MIPS): first system with the JIT and GPU emulation
5. Onward toward Gen 6 and Gen 7 (see README)

**Per-system definition of done**
- [ ] Core traits implemented (`System`, `SystemDescriptor`, `MemoryMap`, `SystemSettings`, battery saves)
- [ ] Save states and rewind verified deterministic
- [ ] Headless test-ROM suite in CI
- [ ] Appears correctly in the library, settings and input-mapping UIs on desktop and Android
