# Tessera Roadmap

## Strategy

Make the Game Boy a complete, polished experience **before** starting a
second console. The GB is small enough that accuracy work is cheap, which
leaves most of the effort for the parts every later system reuses: the
app, save states, rewind, input mapping, the game library and cheats.

The rule that makes later consoles easier: **features are built against
traits in `tessera-core`, never against the Game Boy directly.** A new
system implements the core traits and gets every frontend feature for
free. Anything system-specific (palette options) plugs in
through an optional extension trait.

**One app, desktop and Android.** The UI is written once in Slint and
runs on Windows, Linux, macOS and Android. The platform shells only
start it and connect what Slint doesn't cover (gamepads, audio, storage).

Status key: `[ ]` not started · `[~]` in progress · `[x]` done

---

## Phase 0: Foundation (done)

- [x] Cargo workspace, crate layout, CI matrix (Linux x86/ARM, Windows, macOS, Android aarch64)
- [x] Core: `System` trait, scheduler, `Bus`, save-state serialization, input, framebuffer
- [x] Vulkan presenter, SDL3 desktop frontend, zip-aware loader, headless runner
- [x] GB: complete SM83 CPU, PPU (BG/window/sprites), timer, joypad, serial, OAM DMA, ROM-only + MBC1

---

## Phase 1: Emulation session & core services (done)

The plumbing the app sits on, in the portable `tessera-session` crate
shared by every frontend. Unchecked items move to the phase that needs
them.

**Core trait additions** (`tessera-core`)
- [~] System description: display size, pixel aspect ratio, controller layout with button labels. File extensions and BIOS requirements come with the first system that needs them
- [x] Memory regions: named, readable/writable regions with guest addresses. Powers cheats and RetroAchievements
- [x] Settings schema: declarative toggles/choices/ranges so the app can render per-system options without knowing the system (GB: palette)
- [x] Battery-save hooks for cartridge RAM

**Session runner**
- [x] Run loop owned by the session: pause, resume, frame advance, reset
- [x] Fast-forward: uncapped or a fixed multiplier, hold or toggle, muted
- [ ] Slow motion
- [x] Audio: dynamic rate control resampler (no crackle, no drift), volume
- [x] Rewind: ring buffer of XOR+RLE delta-compressed states, configurable length and granularity

**Persistence**
- [x] Config file (TOML) in platform folders, or one folder via `TESSERA_HOME` (portable mode). Missing options get defaults; a broken file is reported and never overwritten
- [x] Per-game overrides layered on global settings: the system's options, palette and shader (the rest is in Phase 5)
- [x] Battery saves (`.sav`) written on change and on exit, atomically
- [x] Ten save-state slots with PNG thumbnail, timestamp and system ID; auto-save on exit, resume on launch
- [x] Screenshots (PNG)

**Input**
- [x] Remappable bindings (keyboard and gamepad, several codes per action) and hotkeys
- [x] Controller and D-pad navigation for menus (`nav`: repeat, swallow-until-release)
- [x] Multiple binding profiles, per-system bindings; a profile can follow a controller
- [~] Hot-plugged controllers work; per-port assignment and turbo buttons remain

**Exit criteria (met):** the desktop app runs on the session crate, with
battery saves, state slots, rewind and fast-forward working from hotkeys.

---

## Phase 2: Game Boy audio and cartridges

Needed before the app is worth polishing: games without sound or saves
don't feel finished.

- [x] APU: 2 pulse channels with sweep and envelope, wave channel, noise channel, frame sequencer clocked from DIV, length/sweep/power-off quirks (the DMG's; the Color's are below), output capacitor high-pass
- [~] Synthesis: event-stepped channels, each sample the exact average over its time slice (box filter). A windowed-sinc band-limited synthesizer can replace it if aliasing is audible on high notes
- [x] Wave-RAM access while the wave channel plays (the DMG reaches it only as the channel reads it, the Color always), the DMG's wave-RAM corruption on a retrigger, and envelope "zombie mode" (writes to NRx2 while a channel plays), after SameBoy. `dmg_sound` passes 13 of 13 (2026-12-14)
- [x] The Color's APU differences: length counters and registers across power-off. `cgb_sound` passes 13 of 13 (2026-12-14)
- [x] MBC2, MBC3 + real-time clock (runs on emulated time; `.sav` uses the VBA-M/BGB/mGBA 48-byte clock block and catches up on real time since the save), MBC30, MBC5 + rumble (wired to gamepad motors)
- [x] MBC1 multicart detection
- [x] Any header checksum loads (only the boot ROM checks it, as on hardware), and dumps with an old copier's 512-byte header in front load too (2026-12-11)
- [x] Every licensed cartridge type: MBC6 (flash), MBC7 (tilt from the right stick, or the left; EEPROM save), MMM01 (header with the menu at the end), M161, HuC1, HuC-3 (clock), TAMA5 (clock), the Pocket Camera (a `camera.png` in the firmware folder, or a built-in picture), plus Wisdom Tree; unknown types run as MBC5, as in mGBA. HuC-3 and TAMA5 saves use mGBA's clock blocks (2026-12-11)
- [ ] Pocket Camera from a live webcam (desktop first, then Android)
- [ ] MBC7 tilt from the phone's motion sensor on Android (needs the small Java activity, see 3.7)
- [ ] TAMA5: reading the clock chip returns its time page whichever page the game asks for (alarm and free memory included), as mGBA does; probably a bug. One game uses the chip. Check it against another source before changing it
- [x] Optional user-supplied boot ROM (`bios/gb/dmg_boot.bin`, can be turned off per system)
- [ ] Verify against Blargg's `dmg_sound` (the test harness reads its cart-RAM results)
- [~] Speed: emulation dropped from ~75× to ~43× real time with the APU running. On the Android test device (Snapdragon 865) emulation plus the game pass takes 2.3–4.6 ms per frame, so there is headroom; profile again on a low-end phone

**Exit criteria:** commercial ROM-only, MBC1, MBC3 and MBC5 games boot
with sound and keep their saves across restarts. *(MBC1 confirmed with a
commercial game; MBC2/3/5 so far only with synthetic test cartridges.)*

---

## Phase 3: The Tessera app

**Decided (2026-12-06):** Slint for the UI, rendering through wgpu on a
GPU device Tessera creates, with runtime `.slint` skins. Raw Vulkan
renderers for the 360 and PS3 share that device. Prototyped on desktop
and proven on Android (Retroid Pocket 5, Adreno 650): pacing, integer
scaling, shaders, multi-touch, controllers, live skin switching and a
raw Vulkan renderer on a second queue all work. Measurements, workarounds
and open issues are in [gui-evaluation.md](research/gui-evaluation.md).

**Shape of the app**
- `crates/app` (new): the whole app. Slint UI logic, the built-in skin,
  skin loading, the game pass, frame-hook pacing, the library, menus.
  Platform-agnostic; talks to the platform through `tessera-platform`.
- `frontends/desktop`: rewritten as a thin shell. Slint's winit backend
  for the window, touch and keys; SDL3 stays for gamepads, rumble and
  audio.
- `frontends/android`: a `cdylib` on `android-activity`, built by script
  into an APK (no Gradle). Raw touch, keys and joysticks through the input
  hook; AAudio for sound.
- `crates/gpu`: becomes the owner of the Vulkan device (created with
  `ash`, handed to wgpu and Slint) and, later, home of the raw Vulkan
  renderers. The ash presenter is retired; wgpu presents.
- The prototypes stayed until the Game Boy was finished (through Phase 5),
  then were deleted (2026-12-16); their findings stay in
  [gui-evaluation.md](research/gui-evaluation.md).

Milestones run in order. Each ends with something that runs on desktop
**and** Android.

### 3.1 Foundations

The skeleton everything else is built on, ported from the spikes with
production structure.

- [x] `crates/app` skeleton; desktop and Android shells start it and show the built-in skin
- [x] GPU device owned by Tessera (`crates/gpu`): created with `ash`, wrapped by wgpu, handed to Slint; reused across Android activity restarts, never destroyed (see the exit-crash note in gui-evaluation.md)
- [x] Game pass on wgpu: framebuffer upload, integer-scale pass, image handed to Slint at 1:1 pixels
- [x] Pacing: emulation in Slint's frame hook, locked to the display; on Android driven by the display's vsync (Choreographer), not a timer, so a 59.73 Hz core stops repeating frames on a 60 Hz panel
- [x] Input layer: platform events into the session's input codes; `nav` drives menus. Desktop through the winit hook plus SDL3 gamepads; Android through `set_input_filter`
- [~] Slint's Android input hook: propose `set_input_filter` upstream; until it lands, keep the patched backend in `vendor/` (moved out of `prototypes/`)
- [x] Audio output: SDL3 on desktop, AAudio on Android, both behind `tessera-platform::AudioOutput`
- [x] Android lifecycle: background/resume keeps the game (paused), activity restarts stop what they started, battery saves and auto-state written on pause
- [x] Android basics: immersive full screen, keyboard kept hidden, 16 KB page-size support
- [x] Skin contract v1: the properties, callbacks and structs a skin gets, versioned, documented ([skins.md](guide/skins.md)), and checked when a skin loads (missing or extra names reported, not crashed on)
- [x] CI: build the Android APK (uploaded as an artifact) and the desktop app on every PR. The `--exclude` workarounds for the prototypes went with them

**Done when:** a game picked from a hard-coded folder plays with sound
and controller input on desktop and on the Android test device, through
the new crates.

### 3.2 Library and launching

- [x] ROM folders: watched folders on desktop; on Android the Storage Access Framework (pick a folder once, keep the grant) instead of "All files access"
- [x] Library views: grid and list, search, filter by system; fast with thousands of entries (2,881 games on the Retroid: only the rows on screen exist, frames stay under 8 ms, and the last scan is cached so the library shows at once)
- [x] Metadata from ROM headers; content hashing (CRC32/SHA-1) for identification (each game is read once in the background, on 4 threads: 2,881 games, 993 MB, in 28 s through SAF on the Retroid; then kept in `library-ids.tsv` until the file changes)
- [x] Optional No-Intro DAT matching for proper titles; thumbnails from save states or screenshots, box art later (Logiqx XML DATs from the game folders or the data folder's `dats`, matched by SHA-1; a tile shows the game's newest state picture or screenshot. Box art isn't scheduled yet; [box-art-research.md](research/box-art.md) covers where frontends get it and how they play video previews)
- [x] Recent games, favorites, resume where you left off ("Recently played" and "Favorites" filters; R2 or Space marks a favorite; the library opens on the last game played, which carries on from its automatic state. Kept in `played.tsv` by the name saves use, so they follow a moved folder)
- [x] Desktop: open-file dialog, drag-and-drop (plain and zipped) (O or the "Open file" button opens the system dialog, through rfd's portal backend on Linux, so no GTK; a file dropped on the window starts too. Either way the game starts in place of any running)

### 3.3 In-game experience

- [x] Pause menu: resume, save/load slots with thumbnails, reset, settings, quit to library (Save state and Load state show the 10 slots with their pictures and when they were saved; Settings opens the settings screen)
- [x] Toasts (state saved, controller connected, skin errors), optional FPS/speed counter (F3, or Select + Y on a controller: bindings can now be combos)
- [x] On-screen gamepad: multi-touch, layout per system from the controller description, shown on touch and hidden on controller input, customizable position and size (Touch controls in the pause menu; kept per system and orientation)
- [x] Rewind and fast-forward from controller hotkeys and touch (the triggers, and two held buttons on the on-screen gamepad; the counter says "Rewinding" meanwhile)
- [x] Desktop: fullscreen and borderless windows, window-size presets (F11, and Window size, Fullscreen and Borderless in the pause menu; sizes are whole multiples of the game's screen that fit the monitor, kept in the config)

### 3.4 Settings

- [x] Settings screen: pages switched with the shoulders, each setting changed a step with Left and Right, a line of help for the selected one; from the library (Back, or the Settings button) and the pause menu
- [x] Video: integer / fit / stretch scaling, aspect ratio (original, 4:3 or square pixels), the FPS counter, and fullscreen and borderless on desktop (vsync stays on: Slint's wgpu renderer always presents with it, and frame pacing relies on it)
- [x] Audio: volume (in 5% steps), latency (16 to 256 ms), and the output device on desktop (System default, or one by name; it changes at once, and a device that's gone falls back to the default)
- [x] Input: interactive rebinding ("press a button", or two together for a combo; X puts back the default), hotkeys (on controllers, Select with another button: Select + R1 saves, Select + L1 loads, Select + Left and Right pick the slot, Select + R2 turns fast-forward on or off, Select + X takes a screenshot; Android shows only controller bindings), per-system bindings (each system's Controls page binds its own buttons, by the names its controller prints; hotkeys are shared)
- [x] Input profiles: named sets of control bindings, kept per system; each system chooses one (Profile, on its Controls page), and a profile tied to a controller ("Use with") takes over while that controller is connected. Hotkeys are shared by every profile. Renaming waits for a text field (the config file meanwhile)
- [x] Per-system pages made from the options each system declares (the Game Boy's screen palette and startup animation); per-game overrides: while a game plays, "Applies to" switches its system's page between all its games and this game only (`[games."<name>"]`, over `[systems.<id>]`), changes reach the game at once, and X puts a setting back
- [x] Skins: a skins folder per platform (Android: under `Android/data`, where a file manager reaches it); Settings → General → Skin switches at once, even during a game (stepping through previews them); a skin reloads when its file changes; one that fails to load leaves the one in use
- [x] Paths: Settings → Folders lists, adds and removes game folders (Android: its own picker, named "SD card/ROMs") and BIOS folders (desktop), says whether each firmware file is found, and on desktop moves saves, states and screenshots to another folder and back (copy everything, then remove the originals only if every copy worked; not while a game runs). Android's BIOS folder moved to shared storage, beside the skins

### 3.5 Video filters and shaders

- [x] DMG palettes: Original (green), Pocket, Grayscale, Backlit (teal), Super Game Boy, Amber, Blue, Inverted (dark), and Custom, whose four colors come from `palette_colors` in the config (shown on the Game Boy page, not stepped)
- [x] Shaders: RetroArch slang presets through librashader, on its Vulkan runtime where the device is Vulkan (93% of libretro/slang-shaders loads; the wgpu runtime, 46%, is the fallback), for every system. A Shader row on each system's page (all games or just one), the preset's parameters as rows below it, and a shaders folder next to skins that reloads presets when their files change. The built-in skin shows the game behind just the selected row while a shader row is chosen (`settings-preview`)
- [x] Bundled shaders: 8 light presets, one of each look (Game Boy and Game Boy Color screens, an LCD grid, LCD subpixels, sharp scaling, flat, curved and shadow-mask CRTs; dot, lcd3x, crt-pi and gameboy-pocket went as near-copies, 2026-12-11) and the three upscalers, written into the shaders folder at start, with credits ([crates/app/shaders/CREDITS.md](../crates/app/shaders/CREDITS.md))
- [x] Get shaders: a settings page that browses the 2,481 slang-shaders presets that load, folder by folder, marks the heavy ones (more than 8 passes), and downloads a preset with just the files it needs
- [ ] LCD ghosting (blending with the previous frame), unless a preset covers it well enough
- [x] Upscaling: xBRZ, ScaleFX and HQ4x (crisp, subtle and soft; OmniScale and Super-xBR were near-copies of xBRZ and HQ4x), bundled and picked in the Shader row like any other preset (2026-12-11). They started as their own Upscaling row with the shader drawn on top, but every bundled look draws per system pixel, which an upscaler has already enlarged: sharp-shimmerless shrank the picture into a corner and CRT scanlines vanished, so they're one choice or the other (2026-12-12)
- [x] Time each upscaler on the Retroid: xBRZ, ScaleFX and HQ4x all hold full speed there (59.5-59.8 fps on a Color game, loaded in 64-147 ms on Vulkan, 2026-12-12)
- [ ] AI upscaling beyond ArtCNN (in Get shaders already), desktop first, if one runs well enough to be worth it

### 3.6 Polish and distribution

Visual identity, built from the design hand-off ([docs/design/HANDOFF.md](design/HANDOFF.md)): dark purple with an orange accent, a light whole-library view, Chakra Petch and Inter

- [x] Tokens: one Slint globals file with the hand-off's colors, type, spacing, radii and selection style, and a scale per form factor (desktop 1×, 1080p handheld and TV about 2.4× type, 4:3 handhelds their own sizes); every screen reads it. Bundle Chakra Petch and Inter (both OFL). (`tokens.slint`; `Theme.form-factor` picks the layouts, dark and light both)
- [x] Restyle what exists: library grid and list, pause menu (with the game's picture, name and system), save states (Save / Load on LB / RB, "Save here" on empty slots), settings rows with a help panel, button hints (only A in orange), toasts, the frame-rate counter as a pill (orange while fast-forwarding)
- [x] Placeholders: games without art get a mosaic with their system's console icon on it (the initials where a system has no icon); systems a mosaic in their hue with the icon, or their short code (GB, SNES) without one (mosaic everywhere, decided 2026-12-12)
- [x] Logo: the icon (`assets/icons/tessera.svg`) beside TESSERA in Chakra Petch; app icon already in `assets/icons`
- [x] Settings tabs: General, Video, Audio, Systems, Hotkeys. Systems lists every system grouped by maker (with what's changed); each opens a page with its Options and Controls side by side, replacing today's tab per system and Controls tab. Hotkeys shows combos as button chips; Volume becomes a slider; Scaling gets a preview
- [x] System picker: maker tabs on LB / RB, the selected system shown large (name, game count, recently played), a row of system cards; A opens one system's games (All / Recently played / Favorites), X all games
- [x] Whole library (light): a sidebar with All games, Recently played, Favorites and the systems with counts; list view rows with a picture, favorite star, system and last played (the Library skin, dark or light)
- [x] Search: results while typing, an on-screen keyboard for controllers, a physical keyboard types straight in; LB / RB or the scope button pick the system
- [x] New General settings: "Theme" (Dark, Light, System). "Start in" became the skin: Default opens on the systems, Library on every game (2026-12-10, docs/design/3.6-checklist.md); the empty library, error notices and window title restyled too
- [x] Scale every screen to the window: Tessera sets the scale factor that fits the design's 1280 × 720 to the window or screen, on desktop and Android alike (down to 0.75 for a smaller window; a small 4:3 screen keeps 1 and the compact sizes), so every screen looks the same at any size (2026-12-14)
- [x] The interface again, simpler: Home, Library, Search and Settings always in reach (a rail, or a bar at the bottom of an upright screen), one look for every device, charcoal or light with orange only for the caret and the main button; a menu of options for each game; the look before it is a skin in the skins repository (2026-12-28)
- [x] The Android touch controls restyled: the pressed control lights orange
- [x] Where Open file goes on handhelds and TV: nowhere, since a controller can't use the system's file dialog, and the library starts games there (decided 2026-12-12; Borderless window stays hidden there too). The 4:3 layouts and the TV home are built; the rest of TV goes with 3.7
- [x] Button hints name the controller in use: Xbox, PlayStation or Nintendo names by the connected pad, keyboard keys after the keyboard (decided 2026-12-10)
- [x] Settings › Button names: pick Xbox, PlayStation or Nintendo names when Automatic guesses wrong (a page of drawn controllers, 2026-12-10)
- [x] Settings › About: the version and the commit it was built from, when, the license, where the source is, and the fonts; the version also sits in a corner of the TV home (2026-12-12)
- [x] System icons: each system drawn as its console or its controller (General › System icons), on the systems screen, Settings › Systems and the Library skin's sidebar; one-color SVGs by ES-DE folder name in `crates/app/systems`, drawn for 12 systems so far; a folder skin can bring its own (2026-12-11)

Distribution moved to 3.7 (2026-12-10); the old SDL3 + ash frontend code and `prototypes/` are gone (2026-12-16).

### 3.7 Couch mode and TV

- [x] Fully controller-navigable everywhere (no dead ends that need touch or a mouse) (2026-12-12: Start alone opens and closes Settings outside a game, as the hints said, and S on a keyboard, where only Guide or Start + Select did; search takes Tessera's keys on Android after a button press, since a controller can't type on the system's keyboard; a skin whose home is the library opens there on TV too, which had no way back to the TV home; with search results showing, the B hint says Clear search, which is what B does first, where it said Systems. On the search screen, Up from the top row of keys moves into the results: Left and Right go along them (the row scrolls past its last card), A plays, and Down or B goes back to the keys; with the system's keyboard, Up or Down moves into them. Checked on desktop with a virtual SDL gamepad and on the Retroid. Holding one button alone for 2 s cancels a binding capture, as Esc does on a keyboard, since any button can be a binding; LT, or Shift + F, steps the library filter back where X and F step it forward. Open file stays keyboard and mouse: the system's file dialog needs them, and the library is the way to start a game with a controller)
- [x] Large-text "big picture" layout; launch straight into fullscreen: the TV design is the one layout, scaled to every screen (2026-12-13 and 14), and Settings › Video › Fullscreen is remembered, so Tessera opens straight into fullscreen (checked 2026-12-14)
- [ ] Android TV: leanback launcher entry, D-pad remote navigation (a remote's Back key is Guide now, so in the library it opens Settings instead of going back; its Menu key is Guide too). Set aside 2026-12-13: no Android TV to test on
- [x] Key-based D-pads on Android: stop the system swallowing the first arrow press in touch mode (the activity keeps a view focused, 2026-12-12; checked on the Retroid with keyboard and D-pad key presses)
- [x] The TV home's shelf per system: not doing it (decided 2026-12-13). The home keeps "Continue playing", and browsing by system stays in Systems; Favorites and Recently added rows come after Phase 6 instead
- [x] The TV home always opens ("Ready to play" before anything is played) and the systems share its top bar, so Home is a tap away (2026-12-11)
- [x] Settings › General › Layout: Automatic, TV or 4:3, until TV mode is detected (2026-12-11)
- [x] The TV layout everywhere: Automatic picks it on desktops and handhelds too (the 4:3 layout stays for small 4:3 screens, which the TV screens don't fit yet, and handheld for a phone held upright), so Home, Systems and All games are the same three screens on every device, with the bar on all of them. A controller moves by rows: LB and RB step along the bar from anywhere, Up from the top of a screen goes to its tabs (the makers, the library's filters) and then the bar, Left and Right switch them there; LT and RT step the makers or jump by letter, X marks a favorite, and B goes back a step (a system's games to the systems, the systems and every game to Home). A window still gets Window size and Borderless (2026-12-12)
- [x] The TV screens at 4:3 (640×480): the TV home, Systems and the TV bar scale by the height there (the bar drops the wordmark), and every other screen takes the 4:3 sizes (`Theme.compact`; 2026-12-13)
- [x] One layout: the TV design on every device and screen, scaled to it, so Tessera looks the same everywhere; Settings › General › Layout and the `layout` config key are gone (decided 2026-12-13)
- [x] Remove the old Desktop, Handheld and 4:3 screens from the built-in skin and the Library skin, and the code that only they used (2026-12-14)

Distribution (moved from 3.6, 2026-12-10)

- [x] Binary size: trim Slint features, LTO, strip; decide whether the skin interpreter ships in every build (measured: about 3.5 MB); keep only the font weights used. Done 2026-12-13: Slint's unused features off and `strip`, APK 57.6 → 39.0 MB; fat LTO and `panic = "abort"` not in ([binary-size.md](development/binary-size.md)). Decided 2026-12-14: the skin interpreter ships in every build, since folder skins (and a skins repo) need it; the fonts stay as they are, already only the weights used (Chakra Petch 600 and 700) or one variable file (Inter, Space Grotesk), 0.8 MB in all
- [x] Release builds from CI to GitHub Releases: Windows zip, Linux AppImage, macOS `.app`, Android APK; F-Droid / Play Store later. Done with v0.1.0-beta.1 (2026-12-14): every platform's files from a tag, with checksums and attestations; the Windows x64 installer and the APK were tested, the macOS dmg, Linux AppImage and Windows arm64 installer not yet
- [ ] Android TV banner (320×180) with the launcher entry (set aside with Android TV)

**Exit criteria:** a new user can install from GitHub Releases on desktop
or Android, point the app at a ROM folder, pick a game with a controller
or by touch, and play, save and rewind without touching a config file.
Met with v0.1.0-beta.1 (2026-12-14); Android TV is the one part left,
set aside until there's a device to test on.

**Open questions** (decide during Phase 3)
- **macOS:** our own Vulkan device means MoltenVK; or let wgpu use Metal there and keep raw Vulkan renderers off macOS. Check the winit hook too
- **Mali and other GPUs:** run the Android build on a Mali device and a low-end phone
- **Skia prebuilt:** it needs a libc++ symbol NDK r29 lacks (shimmed in the spike); align the NDK or drop the shim when a newer prebuilt lands
- **Exit-time device destruction:** report to Slint, or keep never destroying the device
- **Slint version:** the wgpu interop is marked unstable; pin `~1.19` and plan each upgrade

---

## Phase 4: Game Boy Color & accuracy

- [x] GBC: double-speed mode, VRAM/WRAM banking, color palettes, HDMA/GDMA, CGB tile attributes and priority, color-correction option (on by default). Color games run in CGB mode; original games as on a DMG (2026-12-11)
- [x] GBC: the CGB boot ROM (`cgb_boot.bin`) when installed (2026-12-14)
- [x] GBC: original games colorized the way the Color does (its per-title palettes), as a screen palette choice.
  Needs `cgb_boot.bin`, which picks the colors (2026-12-14)
- [x] GBC: HDMA and GDMA stall the CPU as on hardware (2026-12-14)
- [x] GBC: original games on a Color, in its DMG compatibility mode: its boot state and colors (with or without `cgb_boot.bin`), its locked registers, and the timing differences Mooneye's `misc` tests check (all 5 pass). The `model` setting's "Game Boy Color" runs every game on one; the test ROMs run on each model they test (2026-12-14)
- [x] Boot ROMs: the real `dmg_boot.bin` and `cgb_boot.bin` hand off on the cycle Mooneye's `boot_div` expects, and starting without one leaves the same state, down to the dot of the frame. Getting there fixed the divider's start at power-on, an M-cycle each HDMA or GDMA takes to set up, and the mode 0 STAT interrupt (a dot after STAT shows mode 0, seen late by a halted DMG) (2026-12-15)
- [x] PPU: variable mode 3 length, VRAM/OAM access blocking, LY=153 quirk, accurate OAM DMA timing,
  and mid-line register changes, drawn by catching up to the current column (2026-12-14)
- [x] PPU: a pixel FIFO, mode 3 dot by dot after SameBoy's. Mealybug Tearoom's tests (mid-line register changes, pixel by pixel) all pass, 24 on a DMG and 27 on a Color, up from 1 and 1 with drawing in spans; acid2 and every Mooneye test still pass (2026-12-15)
- [x] DMG: the OAM corruption bug (reads, writes and 16-bit increments of an address in OAM during mode 2 scramble it), with SameBoy's patterns, and a `model` setting to run any game on an original Game Boy. Blargg's `oam_bug` passes 9 of 9, one of them with its text log switched off (docs/systems/gb/test-roms.md) (2026-12-14)
- [x] CPU: memory accesses on M-cycle boundaries (`mem_timing`) (2026-12-14)
- [x] Timer: TIMA overflow reload delay (2026-12-14)
- [x] Super Game Boy: Hardware on "Super Game Boy" gives games that support it their own colors and border (the picture grows to 256x224 when one arrives; "Super Game Boy border" turns it off), and Nintendo's earlier games the palettes it picks by title. Its commands are handled directly, without emulating a Super Nintendo: palettes, attributes, masks, borders and the multiplayer adapter. Its starting state matches the real SGB2 boot ROM's, and Mooneye's Super Game Boy tests pass (66). 25 games checked, in [the Game Boy's compatibility list](systems/gb/compatibility.md). Not done: the sounds and code games send to the Super Nintendo, its built-in borders, and a second player (2026-12-15)
- [x] Test-ROM suites downloaded and run, with a published pass/fail table:
  Blargg (`cpu_instrs`, `instr_timing`, `mem_timing`, `halt_bug`), `dmg-acid2`, `cgb-acid2`, a Mooneye subset.
  Run locally, not in CI: too much CI time with many systems. `tools/fetch-gb-test-roms.sh`;
  results and known failures in [the Game Boy's test ROMs](systems/gb/test-roms.md) (2026-12-14)

**Exit criteria:** all listed test ROMs pass, and a compatibility list of
50+ popular GB/GBC titles plays without known issues, on desktop and
Android.

- [x] The listed test ROMs pass (2026-12-14)
- [x] The compatibility list: 80 games (40 original, 40 Color) and 25 as a Super Game Boy, in
  [the Game Boy's compatibility list](systems/gb/compatibility.md). Each ran for a minute from the real boot ROM with scripted presses:
  no lockups, screens that look right, and the same picture and sound in every frame on desktop and the Retroid.
  Problems later in a game would only show in real play (2026-12-15)

---

## Phase 5: Player features

What players get on top of a finished Game Boy, in this order (decided
2026-12-15). Tessera gets no debugger or graphics viewers: more than it
needs.

**1. Cheats**
- [x] Game Genie and GameShark codes for the Game Boy, and generic RAM patches through `MemoryMap`
- [x] A cheat file per game, and a screen to add cheats and turn them on and off

**2. Settings per game, buttons per system**
- [x] A game's own palette, options and shader; buttons per system; named binding profiles, chosen per system or tied to a controller (built in Phases 1 to 3)
- [ ] A button layout and picture scaling for one game: left until someone needs them, so player profiles come next

**3. Player profiles**
- [x] Separate saves, states, favorites and settings for each person: part 1 of Multiple users and players, below (2026-12-16)

**4. Input recording and playback**
- [x] Recordings of play, from the pause menu: they start anywhere, play back exactly, and leave the player's own game and save alone. Each game's are in `recordings/`, and last while the emulation stays the same; a checksum each second says when one strays (2026-12-16)
- [x] The check of determinism netplay needs: `cargo run --release -p tessera-session --example replay -- <games>` plays each with random buttons and compares memory, picture and sound between playbacks. All 206 of the Game Boy's test ROMs replay exactly, and so do 81 games, the Pokémon with a clock and Kirby's tilt cartridge among them (2026-12-16)
- [ ] Rewind or load a state while recording, cutting the recording back to there: left until someone needs it

**5. Two Game Boys linked on one device**
- [x] Two Game Boys side by side over an emulated link cable, from the pause menu's Link cable: each player has their own controller, save and game (the same or another), and the first's goes on from where it is. The second player needs no profile, only something to hold. The sound is the first's. Checked with the two-player games of Tetris and Dr. Mario (2026-12-16)
- [ ] A Pokémon trade and a battle tried by hand, and linked play on a handheld
- [ ] Recording linked play, the second player's rumble, infrared, and one picture above the other on an upright screen: left until someone needs them

**Later, not needed to finish the phase** (both need an outside service or the network)
- [ ] RetroAchievements via `MemoryMap`
- [ ] Netplay and the link cable over the network: part 3 of Multiple users and players, below

---

## Performance pass (before Phase 6)

Tessera should stay light on a handheld as it grows. Before the next
system, measure where the app stands, set budgets, and add checks that
catch regressions, so every later system starts from known numbers and
has to fit within them.

**Measure**
- [x] One repeatable run that prints frame times (library, menus, playing) and memory (macOS phys_footprint, Linux and Android PSS, Windows private bytes) for a library of 20 and of 3,000 games, kept with the results per release in `docs/development/performance.md` (`tessera bench`, `frontends/android/bench.ps1`; first results 2026-12-12)
- [x] The same on the Retroid (Snapdragon 865), 2026-12-12 and again 2026-12-17
- [ ] The same on a device with a Mali GPU and on a low-end phone: waiting for one to test on

**Budgets** (settled 2026-12-17; on the Retroid unless said)
- [x] Menus and the library: no late frames with 3,000 games, and 95% of frames drawn within 13 ms of the 16.7 ms there are. Draw time alone doesn't say much there: Android draws light screens on the slow cores (see the performance notes). Met but for one late frame, the first row scrolled in after opening the library
- [x] Playing: emulation plus the game pass within 5 ms for the usual (median) frame and 6 ms for 99% of them (4.6 and 5.3 ms, 2026-12-17). For the Game Boy; a heavier system sets its own when it's added, with no late frames
- [x] With nothing pressed, an input tick within 0.5 ms however large the library (0.2 ms)
- [x] Memory: within 130 MB (PSS) through the benchmark with 3,000 games, and no more than 5 KB a game over 20 games (115 MB, about 4 KB a game). A bug broke this once: 395 MB against 124 MB with 2,881 games, fixed in cc62ac2
- [x] Startup: the first frame within half a second with the library cached (0.3 s; 0.5 s on the desktop)
- [ ] A first scan of the 2,881-game SD card (993 MB, 12.6 s on macOS) reads only what identifying a game needs
- [ ] Binary size: see 3.6

**Guard**
- [x] A test that the built-in skins make only the rows on screen with 3,000 games, 2026-12-17
- [x] A headless emulation-speed check per system in CI, failing on a large drop: a frame of a made-up game next to a fixed piece of work, so it doesn't depend on the machine or on test ROMs (`crates/loader/tests/speed.rs`), 2026-12-17
- [x] The FPS counter shows frame time as well as fps, for checks by hand: Settings › Video › FPS counter is Off, Simple (fps) or Advanced (speed, frame time, display and late frames, picture, shader, audio, GPU), 2026-12-12

**Known now**
- [x] The redesigned library took about 60 MB more than the old skin whatever the library's size (190 MB against 125 MB on macOS). Found 2026-12-16: the skin compiler's state, the text's textures and the cards' round clips (82 MB on Home now, see the performance notes)
- [x] Scrolling a 3,000-game library: half the frames took 15 ms to draw on the desktop (49 fps) and 10 ms on the Retroid. The selected card grew by animating its size, laying out its mosaic again every frame; it now grows by a transform (1.4 ms and 59 fps on the desktop, 6.4 ms on the Retroid, 2026-12-12)
- [x] A letter jump in a large library made a screen of new rows at once, a late frame each time on the desktop and the Retroid. Rows are reused and icons shared now: none late, 2026-12-17
- [x] The systems screen on the Retroid: 9.7 ms a frame with 20 games, 3.2 ms with 3,000. Not a drawing cost: the counting below kept the app on a fast core, 2026-12-17
- [x] With 3,000 games the input tick on the systems screen reached 7.4 ms on the Retroid while nothing was pressed: it counted the library each time. 0.2 ms now, 2026-12-17
- [x] Settings on the Retroid: 8-11 late frames in 3 s, since each press rebuilt every row. None now, 2026-12-17
- [ ] The first row scrolled in after opening the library on the Retroid takes about 32 ms, one late frame

**Exit criteria:** the budgets are written down, the Game Boy meets them
on desktop and the Retroid, and CI fails when the library makes rows that
aren't on screen or a system gets much slower. (Met 2026-12-17. CI's
machines can't measure the Retroid's frame times or memory: the benchmark
is run by hand for those.)

---

## Moving saves in and out (before Phase 6)

People come to Tessera with years of saves from RetroArch and other
emulators, and may want to take them back. Make that easy before more
systems multiply the formats.

**Know where we stand**
- [x] Battery saves: Tessera's `.sav` is the cartridge's RAM plus, for clock carts, the 48-byte RTC block VBA-M, BGB and mGBA write. Check it round-trips with RetroArch's `.srm` from the Gambatte, SameBoy, mGBA and Gearboy cores, clock games (Pokémon Gold / Silver / Crystal) included, and write down what each core does with the clock ([saves.md](guide/saves.md). The block now holds the time in both register sets, since mGBA carries on from the latched ones. Each core's clock comes across; Gambatte drops the stopped and overflow flags, and Gearboy's clock stands still while Gearboy isn't running. Checked with a real Crystal save through each core in RetroArch, 2026-12-12)
- [x] Save states: Tessera's own format (`TSST` header, then its own snapshot). States don't move between emulators (RetroArch's don't between its own cores either), so say so plainly in the docs rather than promise it (said in [saves.md](guide/saves.md))

**A conversion tool**
- [x] Import: point Tessera at a RetroArch `saves` folder (or another emulator's) and copy each game's save next to its ROM's name, converting the clock data where the formats differ; never overwrite a newer Tessera save without asking (`tessera import-saves`: the core from its folder or clock file; a newer Tessera save kept unless `--replace-newer`, a replaced one kept as `.sav.bak`; RetroArch's RZIP-compressed saves read)
- [x] Export: the reverse, writing `.srm` (or what the chosen core expects) for each Tessera save (`tessera export-saves <folder> --core <core>`)
- [x] A Settings › Folders row for each, and a command-line form for scripting (`tessera import-saves <folder>`) (Import, the core, and Export rows; on Android the folder comes through the system's picker with write access, not kept. Checked on the Retroid: RAM back byte for byte, an mGBA clock carried on by the time between, 2026-12-12)
- [x] Match saves to games by ROM file name first, then by the No-Intro checksum the library already reads, so renamed ROMs still pair up (by the name Tessera gives the saves, the zip's name, or the DAT's name for the checksum)

**Exit criteria:** a RetroArch user's Game Boy saves come into Tessera
and go back out without losing progress or clock time, checked with the
cores above.

---

## ES-DE folder layout (before Phase 6)

Many handheld users already keep their games in ES-DE's folders, one per
system ([the list](https://github.com/retrogamecorps/ES-DE-Directories/tree/main/ROMs):
`gb`, `gbc`, `nes`, `snes`, `megadrive`, `psx`, `xbox360`…, with `bios`
beside them). Tessera follows those names, ES-DE's own spellings only (no
personal variants such as `x360`): people with their own names rename to
ES-DE's.

- [x] Each system in `SYSTEMS` (the loader's systems.rs) carries its ES-DE folder names (Game Boy `gb`, Game Boy Color `gbc`; Mega Drive `megadrive`, `genesis`, `megadrivejp`), added as each system lands
- [ ] A game's folder name settles its system when its header doesn't (disc images, `.bin`, ambiguous dumps); the header wins where it's reliable, as for the Game Boy, and any layout still works. Done for zips, at any depth in a system's folder; the extensions several systems share (`.bin`, discs) come with the first system that has them
- [x] A picked folder holding ES-DE system folders is one library with known systems, at first run and in Settings › Folders
- [x] A `bios` folder beside the system folders is a BIOS folder without being added: read where it is on desktop, its firmware copied to Tessera's own on Android

**Exit criteria:** an ES-DE ROMs folder (the Retroid's, after renaming to
ES-DE's names) opens as a library with every game on the right system and
its BIOS found.

---

## Portable folders (before the NES)

One layout on every device, the server included, so a handheld's SD card
moves to another handheld, or a desktop, and everything comes with it:
games, firmware, saves (decided 2026-12-19). It builds on ES-DE's
layout (above), as handhelds' cards already hold it:

```
<root>/                  an SD card's root, a desktop drive, a server's share
  ROMs/<system id>/      ES-DE's names: gb, gbc, psx, nes, snes, megadrive…
  BIOS/                  any layout inside: flat, per system, merged collections
  Tessera/               saves/, states/, screenshots/, per-game settings
```

ES-DE keeps its own data in an `ES-DE` folder the same way, which is why
it carries over on a card. What belongs to the device (controls, screen,
shaders, performance) stays on the device; what belongs to the games goes
in `Tessera/`.

Since 2026-12-30 [the folders and setup plan](development/folders.md) has
what's left of this and replaces the last paragraph: controls and screen
settings go with the folder too, files are kept by system, and a setup page
asks where things are.

- [ ] Firmware known by its checksum as well as its name and size: a good
  file found under any name; a known bad copy (the library's
  `scph5000.bin`) skipped and named in Settings › Folders; duplicates
  across merged collections don't matter
- [x] Saves, states, screenshots, cheats, recordings and play history in
  `<root>/Tessera`, beside `ROMs`: "Move it beside your games"
  (Settings › Folders), used without asking on a device with no saves of
  its own. One folder for all games, not one for each root
- [ ] Players' names on the card too: `players/2` there is whoever is
  player 2 on the device
- [ ] Per-game settings (the system's options, palette, shader, cheats) in
  `Tessera/` too, so they travel with the saves
- [ ] Paths kept relative to the root, so a card read at
  `/storage/4A21-0000`, `E:\` or `/media/…` is the same library, with the
  same play history and favorites
- [ ] `ROMs` and `roms`, `BIOS` and `bios` alike, as Linux tells them apart
- [ ] Android: "All files access" (asked for by the setting above, and used
  for `Tessera/` only so far), as ES-DE and RetroArch use, so the
  card's root is read as on desktop. The system's folder picker can't
  grant a volume's root, so without it `ROMs`, `BIOS` and `Tessera` would
  each need picking. Google Play limits that permission; Tessera ships
  from GitHub for now, and the picker stays as the fallback
- [x] Moving an existing install: saves and states from Tessera's own
  storage moved into `Tessera/` when the setting goes on, with nothing
  overwritten
- [ ] Saves made while the card was out brought to it when it's back, the
  newer one winning
- [ ] The home server laid out the same: `library/ROMs`, `library/BIOS`
  (the merged collection), so its share is a card's image

**Exit criteria:** the Retroid's card, moved to another Android handheld
and to a desktop, shows the same library with the same saves, states and
firmware found, with no setup beyond the first grant.

---

## Multiple screens (before the DS and 3DS)

Today the app is one window: the skin leaves a rectangle for the game and
`GamePass` draws one picture there, from the one `Framebuffer` a system
gives. The DS and 3DS need two screens, and a touch screen. Planned
2026-12-11 in three layers, each usable without the next:

**1. The core: a system with several screens** (decide before the next systems, build with the first two-screen one)
- [ ] One framebuffer still, with the screens in it (the DS: both stacked, 256 × 384); `SystemInfo` lists each screen's rectangle and which takes touch. Save states, rewind, screenshots and shaders work unchanged
- [ ] A touch position in the input state, for a system's touch screen

**2. All screens on one display** (the Retroid, phones, a desktop window: what most players use)
- [ ] `GamePass` draws each screen in its own rectangle: stacked, side by side, one large and one small, or one at a time with a hotkey to swap
- [ ] A setting per system for the arrangement; the skin still says where the game area is
- [ ] Touch (or the mouse) on the touch screen's rectangle becomes the game's touch position; on the on-screen gamepad, it stays clear of the buttons

**3. A screen on each display**
- [ ] Desktop: a second window, on another monitor, that draws one screen (the mouse is touch there). Upload the picture to each window; a DS screen is too small to need shared textures. Spike first: Slint's wgpu hook with two windows, which can be tried with the Game Boy
- [ ] Android dual-screen handhelds (the AYN Thor, for one): the second display through Android's own API, which needs the small Java activity (see 3.7) and a second Slint window there. Needs a device to test on
- [ ] What the second screen shows outside two-screen games: the pause menu, save states or controls while playing, a game's details in the library; laid out by the skin like its other screens

## Multiple users and players (parts 1 and 2 in Phase 5)

Today Tessera is one person with one controller: one config, one set of
saves, states and screenshots (`Paths`), and one `InputState` per frame.
Planned 2026-12-11 in three parts, each usable without the next:

**1. User profiles** (several people on one device, like a family console)
- [x] Players, each with their own saves, save states, screenshots, cheats, recent games, favorites and play time, and their own settings. The game folders, BIOS, shaders, library, window and audio device are shared. Each has a `players/<number>/` folder beside the shared ones (a number, so renaming moves nothing), picked by `Paths::for_player`; the first player's folders are today's, so with one player nothing moves (2026-12-16)
- [x] Choosing a player: "Who's playing?" at start when there's more than one (Settings › Players turns it off), and Select on Home and Systems, or the player in the top bar. A name, a color and a picture; no passwords (a lock for a child's is a separate question) (2026-12-16)
- [x] Adding, renaming and removing players in Settings › Players or from the picker. Removing asks, and says what goes with them; the first player can't be removed (2026-12-16)
- [x] Copying a save and save states to another player, from the save states screen (2026-12-16)
- [x] TV mode: the picker is its own screen, controller-first (2026-12-16)

**2. Local multiplayer** (several controllers on one device)
- [x] The core: `System::run_frame_with` takes an `InputState` per player; single-player systems are unchanged (2026-12-16)
- [x] `SystemInfo` saying how many a system takes (`players`, its controller ports: the PlayStation 2, the Game Boy 1). The pause menu's Player 2 appears for a system with two, as for a linked pair (2026-12-20)
- [x] Controllers assigned to two players: the second gets the one the first isn't using, changed from the pause menu, where the keyboard can be theirs too. Each has their own buttons and their controller's input profile (2026-12-16)
- [x] The same for more than two players, with the PlayStation's multitaps: up to eight, each past the first with a Player row in the pause menu and their own controller. `run_frame_with` takes an `Option<InputState>` per player, `None` for a place no one plays, and `players` follows the system's settings (2026-12-20)
- [x] Two Game Boys linked on one device: two cores side by side over an emulated link cable, each with its own player and save (2026-12-16)

**3. Online play**: the [network play plan](development/netplay.md) has the steps
- [ ] Netplay: rollback, which Tessera's save states and deterministic cores allow (input recording in Phase 5 tests the determinism); two players first, then the system's maximum
- [ ] Link cable over the network for the Game Boy (trades and battles between two devices); its timing needs care, as in other emulators
- [ ] Finding each other: by address, or with a code from a small server that only tells the two devices where they are. No relay server unless players ask for one (decided 2027-01-01)

## Phase 6: Next systems

Players see the order in [Which systems Tessera plays](guide/roadmap.md);
change both.

Each new system should only need its emulation code plus its descriptor,
settings schema and memory map. The app,
skins and on-screen gamepad pick it up from those.

What the GPU-heavy systems (Xbox 360, PS3, Wii U, PS2, GameCube/Wii,
Switch, Vita) will take, and the architecture changes Tessera needs first:
[the heavy-systems research](research/heavy-systems.md) (2026-12-10).

Internal resolution (2026-12-11): 3D systems (N64 and PS1 onward) draw at
1x to 4x their native resolution, picked per system on its settings page,
which is what makes 3D games sharp; pixel-art upscaling (3.5) still applies
to 2D systems. It belongs in each GPU renderer from the start, not added
later (see the research above).

The groundwork, needed whichever system comes first (2026-12-16):

- [x] Shared code free of Game Boy assumptions: systems known by id instead of by name; their folders, file types and RetroArch cores in the loader; a soft reset in the `System` trait (found by the NES experiment, PR #48)
- [x] The ES-DE folder layout (above), apart from the extensions systems share
- [x] `prototypes/` and the old SDL3 + ash frontend code deleted, with CI's `--exclude` lists for them
- [x] The default for aspect ratio, with the first system whose pixels aren't square: the original display's shape (the NES)
- [ ] Portable folders (above): one layout on every device, saves on the card, before the NES

1. **PS1** (MIPS): first system with the JIT and GPU emulation (wgpu). It goes first, ahead of the simpler ones, to find out early whether Tessera's approach holds up for a demanding system (decided 2026-12-15): [the plan](systems/psx/plan.md). Playable since 2026-12-20: 70 games checked, the recompiler on x86-64 and ARM64, the GPU renderer up to 9×, and 4× at full speed on the Retroid ([its README](systems/psx/README.md))
2. **NES** (6502): proves the multi-system library and settings UX ([its README](systems/nes/README.md), [the player's page](guide/nes.md)), a step at a time. Playable since 0.2.0 (2026-12-24), the Famicom Disk System with it:
   - [x] The experiment's core brought up to date, with the common boards (MMC1, MMC3 and the one-chip ones), two players, and interrupts and DMA on the right cycle (2026-12-22)
   - [x] The boards with sound chips of their own (MMC5, VRC6 and VRC7, Namco 163, Sunsoft FME-7), then VRC2 and VRC4, Sunsoft-4, Bandai's FCG and the rarer ones (2026-12-22), and the four left with ten games between them, the copiers' and a few bootlegs' (2026-12-23)
   - [x] The rest of the timing: sprite evaluation over its dots, sample DMA, the length counters (2026-12-23; all of AccuracyCoin's 147 tests pass)
   - [x] PAL and Dendy, by the header or a Region setting (2026-12-22)
   - [x] The light gun, with the mouse, touch or a stick (2026-12-23)
   - [x] Four players, the paddle and the Oeka Kids tablet (2026-12-23)
   - [x] The Famicom Disk System: `.fds` and `.qd` disks, sides that turn themselves, the sound channel with its filter; all 198 disks in the library start (2026-12-23), and it plays and sounds right in the app on Windows and a handheld (2026-12-24). Not compared with a console's sound
   - [ ] A sweep of the library, on desktop and the Retroid (2026-12-23: all 1,391 games run 1,500 frames without the app, with save states replaying and sound measured, and a sample plays in the app on both; sound still to be heard by ear)
3. **Game Boy Advance** (ARM7): first ARM front end; shares the GB audio and LCD ideas: [the plan](systems/gba/plan.md), [the player's page](guide/game-boy-advance.md). Playable (2026-12-25), with the handheld's BIOS or without
4. **SNES**, then **Genesis** (65C816, 68000 + Z80): [the SNES plan](systems/snes/plan.md) (2026-12-25), [the player's page](guide/super-nintendo.md). The SNES is playable (2026-12-27), with every chip a cartridge was sold with. The Genesis is playable (2026-12-29), its library [run through](systems/megadrive/compatibility.md): [its plan](systems/megadrive/plan.md) (2026-12-28), with the [Master System, Game Gear](systems/mastersystem/README.md) and [SG-1000](systems/sg-1000/README.md) as its last step, all three playable (2026-12-29)
5. The rest of the systems RetroArch plays, listed in [Which systems Tessera plays](guide/roadmap.md), in that page's order (goal set 2026-12-23), and onward toward Gen 6 and Gen 7. The 360 and PS3 render with raw Vulkan on the shared device, shown in Slint without copies (proven in the spikes). The Adreno 650 lacks `VK_EXT_fragment_shader_interlock`, which accurate 360 EDRAM emulation leans on, so Android needs a fallback path or newer GPUs

The **DS** and **3DS** wait for the multiple screens (above).

**Done, for a system:** everything in [Adding a system](systems/adding-a-system.md),
its documents included, and within the performance budgets above on desktop
and the Retroid.

## After Phase 6

- [ ] TV home: a "Favorites" row and a "Recently added" row below "Continue playing", with the same cards, the hero following focus (decided 2026-12-13, in place of a shelf per system)

**Speedrun timers** (idea, 2026-12-25; looked up, nothing built or tried)

In this order, each usable without the next. Leaderboards set their own
rules, and many take runs only from emulators they've approved
([PS1 rules](https://www.speedrun.com/posts/t0aao), for one), so until
they approve Tessera this is for practice and personal bests.

- [ ] Control LiveSplit from Tessera, on desktop first: buttons for start, split and reset, and game time counted from emulated frames, so a stutter doesn't cost the runner time. [LiveSplit](https://github.com/LiveSplit/LiveSplit) takes text commands over a named pipe, TCP or a WebSocket. [LiveSplit One](https://github.com/LiveSplit/LiveSplitOne), the web version, connects out to a WebSocket server instead, so Tessera would have to be one
- [ ] A run mode: rewind, save states, cheats and fast-forward off, with the version and the settings that matter on screen, for a leaderboard's moderators to check
- [ ] A timer in Tessera itself, for handhelds, where a second app is awkward: splits over or beside the picture, with [livesplit-core](https://github.com/LiveSplit/livesplit-core) (Rust, Apache-2.0 or MIT) for the timing and the split files
- [ ] Automatic splits: a small file per game saying which memory values start, split and reset, read with `System::read_memory`. It watches memory as RetroAchievements will (Phase 5's "Later"), so build the two on the same part. Someone has to write the rules for each game
