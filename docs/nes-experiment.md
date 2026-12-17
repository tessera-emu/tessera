# The NES as a second system: what it took

Notes from adding the NES (`systems/nes`), the first system after the Game
Boy, to see how much of the app is really system-neutral. Kept on the
experiment's branch; what's worth keeping moves into
[adding-a-system.md](adding-a-system.md) and the roadmap.

Main has since taken up most of what's under "Game Boy assumptions" (#74),
and the branch is merged up to that: the table is what the NES needs now,
and each finding says what became of it.

## Changes outside `systems/nes`

| Where | Change | Why |
|---|---|---|
| `Cargo.toml` | `systems/nes` member, `tessera-nes` dependency | |
| `crates/cpu/src/mos6502.rs`, `lib.rs` | The 6502, as a shared CPU (the table there planned it) | Later 6502 systems (Atari 2600, C64, the 7800) reuse it; the SNES's 65C816 won't |
| `crates/loader/src/lib.rs` | `SystemKind::Nes`: `info`, `label`, `bios_files`, `settings`, its extension, `identify` (hashes without the iNES header), `load`; linking two NES games is an error | As the checklist says |
| `crates/loader/src/systems.rs` | `NES`, with its folder names, and its place in `SYSTEMS` | As the checklist says |
| `crates/loader/src/saves.rs` | The NES's RetroArch cores; their saves are copied as they are (`systems/nes/src/retroarch.rs`) | As the checklist says |
| `crates/app/src/library.rs` | `nes` and `famicom` out of `OTHER_SYSTEMS`; two tests used `nes` as their example of another system's folder; the skin table's test takes a system whose code is its name | As the checklist says |
| `crates/app/src/lib.rs` | `nes` in `SYSTEM_ICONS` (the SVGs were already there) | |
| `crates/app/skins/tokens.slint` | `NES` in `system-code`, `system-maker` and `system-icon` (`system-hue` already had it) | |
| `crates/app/src/save_transfer.rs` | The NES's cores in the command's help, and a test | |

## Game Boy assumptions found in shared code

- **A system is known by its display name.** The library's `Entry.system`,
  `Identity.system`, `SystemKind::label()`, the first column of `SYSTEMS`
  and the skin's `system-code`/`system-maker`/`system-icon` are all the
  same string, matched by equality. For the Game Boy, "the short name
  players know" (`label`) and "No-Intro's name" (`SYSTEMS`) happen to be
  the same, "Game Boy"; for the NES they aren't ("NES" against "Nintendo
  Entertainment System"), so one had to give. The branch uses "NES" in all
  of them. An id (`nes`) would be a sturdier key, with names looked up.
  *Done: `GameSystem` has an id, and names are looked up.*
- **`System::reset` is a power cycle.** The NES (and the SNES, Genesis,
  PS1...) has a Reset button that keeps RAM, which some games and test ROMs
  use. *Done: the trait has `soft_reset`, which the pause menu calls.*
- **No downcasting.** The headless example wanted system-specific details
  after a run (`serial_output`, `cpu_error`), but a `Box<dyn System>` can't
  give back its concrete type. *Done: the trait has `diagnostics`.*
- **The open dialog's extensions** were a list in the desktop frontend.
  *Done: they come from the loader.*
- **Save transfer** (`save_transfer.rs`) knows only the Game Boy's cores;
  `retroarch::Core` is a Game Boy enum, and an NES save would have been read
  as a Game Boy cartridge. *Done: each system has its own cores.*
- **`Loaded.title` comes from the header.** The NES has no title in its
  header; the loader takes the file name, without its tags. *Done: it does that
  for any system whose header has none.*

- **Aspect correction is one global switch, off by default.** Video ›
  Aspect correction (`SystemInfo::pixel_aspect`) costs the Game Boy
  nothing, its pixels being square; the NES's are 8:7, so by default every
  NES game shows a little too narrow. The default probably wants to be on,
  or the setting per system.
- **Does `load_state` bring back the picture?** The trait doesn't say. The
  Game Boy's PPU doesn't save its framebuffer, so until the next frame a
  loaded state (or a rewind step while paused) shows the picture from
  before. The NES saves its 240 KB of pixels, which makes up most of its
  260 KB state and makes the rewind buffer's XOR deltas larger whenever
  the screen scrolls. Either way the trait should say which.
  *Done: the trait says it may be left out. The NES still saves it.*
- **The header-less, title-less hash.** `Identity` has a Game Boy `color`
  field and `header_title`; the NES fills them with `false` and `""`. No
  harm, but they're Game Boy words in a shared type. *Done for `color`:
  it's `also`, any newer system the game was made for.*
- **Settings from the pause menu open at General**, not at the playing
  system's page, where its options (Crop overscan, Sprite limit) and its
  shader are. With one system that didn't matter.

Things that just worked, unchanged: the library's tabs and icons, zipped
games, the ES-DE folder, the Systems page (it lists the NES with its two
options and the four buttons to map), save states, rewind, battery saves
(`.sav`, written when the game writes its RAM), the pause menu, frame pacing
at the NES's 60.0988 Hz (the pacing log shows 60.00 frames/s against a
60 Hz display, as it should), 48 kHz sound, and the picture changing size
mid-game (Crop overscan switches 256×240 to 256×224, and the window's
picture follows).

A real NROM game, Shiru's freeware [Alter Ego](https://shiru.untergrund.net/software.shtml),
plays from the library the same way: title screens, music, its own pause
menu, save and load.

On the Retroid (release APK), with nothing Android-specific changed: the
library found 3,668 NES games in the ES-DE `ROMs/nes` folder on the SD
card (its Hacks, Homebrew and Translations subfolders included), the
Systems page shows the NES beside the Game Boy and Game Boy Color, and
Alter Ego plays at 60 frames/s with sound, saving and loading with Select
+ R1 and Select + L1 as a Game Boy game does.

## Test ROMs

From [christopherpow/nes-test-roms](https://github.com/christopherpow/nes-test-roms),
run by `systems/nes/tests/test_roms.rs` (put them under `test-roms/nes/`):

- **nestest** matches its log for all 8,991 instructions, official and
  unofficial, cycle counts included.
- **Blargg's ROMs that report through cartridge RAM:** 84 pass, 18 fail,
  and 187 others are skipped (they report on screen only, or need a board
  the core lacks, mostly MMC3). The 84 are `MUST_PASS`. All of
  `instr_test-v5`, `instr_misc`, `instr_timing`, `apu_test`, `apu_reset`,
  `cpu_reset`, `cpu_dummy_writes` and `cpu_exec_space` pass.
- **What fails is cycle-exact timing**, which this first core doesn't
  attempt: when the 6502 polls for interrupts (`cpu_interrupts_v2`: the
  instruction after CLI, NMI hijacking BRK), the PPU's vblank flag and NMI
  to the exact dot (`ppu_vbl_nmi` 02, 04–08, 10), DMC DMA stealing cycles
  (`sprdma_and_dmc_dma`), OAM decay (`oam_stress`) and open-bus decay
  (`ppu_open_bus`).

## Speed

A debug build of the headless example runs the demo cartridge at about
420 frames/s on the desktop (7× real time); the release build is far
faster. The core steps the PPU and APU on every CPU bus access, so it
needs no scheduler, and nothing in it is clever yet.
