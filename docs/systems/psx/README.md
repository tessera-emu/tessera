# PlayStation

Sony's first PlayStation (PS1). Its games show in the library; the core that
runs them is being built, step by step, as [the plan](plan.md) lays out.

| | |
|---|---|
| **Status** | In progress since 2026-12-17: games play from the library, early (the plan's steps 2 to 5) |
| **Code** | `systems/psx`; the CPU in `crates/cpu/src/mips.rs`; the recompiler in `crates/jit`; disc images in `crates/loader/src/disc`, behind the `Disc` trait in `crates/core/src/disc.rs` |
| **Machines** | PlayStation, NTSC (USA, Japan) and PAL (Europe), once it runs |
| **Games** | `.chd`, and `.cue` with its `.bin` files, in the ES-DE folder `psx` |
| **Firmware** | Optional: without a BIOS, the bundled OpenBIOS runs games; the files are below |
| **Players** | Two, a pad in each port; up to eight with the `multitap` setting |

Also here: [plan](plan.md), [test ROMs](test-roms.md), [saves](saves.md).

## What works

- **The library:** discs show with their title and the region they were
  sold in, read a few sectors at a time: about 100 KB of a disc, never all
  of it. Each disc of a multi-disc game keeps its number ("Disc 2").
- **Identifying discs:** by the serial in `SYSTEM.CNF` (`SLUS-01272`), not by
  hashing. The region is the license text's, else the serial's prefix.
- **Disc formats:** CHD files, and cue sheets in Redump's layout (a file for
  each track) or with every track in one file.
- **Playing in the app:** a game starts from the library (or a file
  dropped on the window) with the BIOS of its disc's region, else any
  found. Port 1 has a DualShock (below); the memory card in slot 1 is the
  game's save file (`saves/<game>.sav`, 128 KB, as Beetle PSX's; see
  [saves](saves.md)). Main RAM and the scratchpad are open to cheats. A
  controller's triggers are L2 and R2 (rewind is Select + LT there), and
  the on-screen gamepad has them too. 442 fps (7.5× real time) on an
  M-series Mac, headless, in Blade.
  Save states, resume and rewind work: a state is the whole machine but
  the BIOS and the disc, 3.8 MB, its RAM, VRAM, sound RAM and cards first
  so that rewind finds them in the same place when a queue's length
  changes.
- **The CPU:** an R3000A interpreter with the load and branch delays and
  exceptions, passing all 55,000 single-step tests ([test ROMs](test-roms.md)).
  Cycles are counted with the instruction cache and access times, as
  hardware measures them (step 2).
- **The GTE:** every command, exact to the bit by psx-spx, with unit tests;
  not yet checked against hardware tests.
- **Starting the BIOS:** every BIOS version tried reaches its shell,
  headless (`systems/psx/tests/bios.rs`, with `TESSERA_PSX_BIOS` pointing
  at the files).
- **Timing:** cycles counted for every instruction, read, cache miss,
  multiply, divide and GTE command, checked against ps1-tests'
  measurements on hardware ([test ROMs](test-roms.md)).
- **Test programs:** `.exe` files load after the BIOS starts, and what they
  print is kept.
- **The GPU:** drawing into VRAM with the software rasterizer: polygons,
  lines and rectangles, flat or shaded, textured, semi-transparent,
  dithered and masked, matching hardware's pictures in ps1-tests
  ([test ROMs](test-roms.md)). The BIOS shows the Sony logo, headless,
  then waits for the CD-ROM.
- **Sound:** the sound chip's 24 voices with reverb, XA audio and CD
  audio. `TESSERA_WAV=<file>` with the `psx_picture` example below
  saves what's played.
- **Movies:** the MDEC decodes them, in color and in gray.
- **Discs, pad and memory card:** a disc boots through the BIOS to its
  PlayStation logo and on into the game; the pad's buttons reach it, and a
  memory card reads and writes.
  `cargo run --release -p tessera-loader --example psx_picture -- <bios> <out.png> [frames] [disc] [presses]`
  saves what's on the TV, with buttons pressed by script.

## Known gaps

- **Games are early:** Blade, Armored Core, 007: The World Is Not Enough
  and Castlevania: Symphony of the Night play; ten more reach their
  intros or demos, and their play isn't tried yet (the plan's step 3).
- **OpenBIOS isn't every game's:** its list names two that don't run on it,
  Azure Dreams and Wipeout (both USA). A Sony BIOS, when found, is always
  used instead.
- **Disc formats not read yet:** `.cue` tracks of `MODE2/2336`, and CHD
  files that need a parent. A disc that can't be read
  stays in the library and is tried again on the next scan.
- **No game names from a database:** titles come from file names. Redump's
  DAT files can't be matched by hash, since discs aren't hashed; matching by
  serial is still to come.

## Options

| Setting | What it does |
|---|---|
| Start the pad in analog (`analog`, off) | The DualShock's sticks are on from the start, as if Analog were pressed. A few early games want a digital pad |
| Multitap (`multitap`, off) | Sony's adapter for four controllers in a port: in port 1, port 2 or both, for up to eight players, each past the first given a controller from the pause menu's Player rows. Most games want it in port 1. It can change while a game runs, as a tap plugged in |
| Recompiler (`recompiler`, on) | The game's code runs compiled for the device's processor (x86-64 or ARM64), with the same results as an instruction at a time, which off does. It can change while a game runs |

## The DualShock

Port 1's pad starts digital, as most games of its time expect, with L3
and R3 added. Its Analog button (3 on the keyboard, Select + L3 on a
controller) turns the sticks on and off, unless the game has locked the
mode; a game can also switch it itself. None of the four games tried does
so at the start, so analog play needs the button or the setting. The
sticks come from a controller's; the on-screen gamepad has none yet. Its
two motors rumble the controller once the game maps them, as DualShock
games do: the small one at full strength, the large one at its speed. Tried on the Retroid Pocket 5 in 007: The World Is
Not Enough, with its own sticks (2026-12-18). Its rumble doesn't reach
Android controllers yet.

## Games on several discs

A game's discs are found when it starts: those an `.m3u` playlist lists
(a name a line, beside it or in a folder below it), or without one, the
files beside it named alike but for `(Disc N)`. The library shows the
game once: as its playlist, which hides its discs, or as its first disc
without the number. The pause menu's Disc steps through them: the lid
opens, and closes on the next disc a second into the game. Save states
keep which disc is in. Tried with stand-in sets only: no game on several
discs is on hand.

## The picture

The FPS counter shows the game's own rate beside the console's: "59.3
fps · game 23" for a game that draws 23 new pictures a second while the
console runs at 60, as most 3D games of its time did.

Shown at 4:3 whatever size the game draws (256 to 640 pixels wide, 240
or 480 lines), as a TV showed it, with or without aspect correction.

## Firmware

A game plays with the BIOS of its own region, else any found. Each file
below can also be another model's BIOS for the same region, named as that
model's. None is needed: without one, the bundled
[OpenBIOS](https://github.com/pcsx-redux/nugget/tree/main/openbios) (MIT;
Libreboot 20241206's build, `systems/psx/openbios.bin`) stands in. It shows
its own short animation instead of Sony's logo, then starts the game.
Where firmware is found:
[Using Tessera](../../guide/using-tessera.md#game-and-firmware-folders).

| File | Needed? | What it adds |
|---|---|---|
| `scph5501.bin` (or `scph7003.bin`, `scph1001.bin`, `scph7001.bin`, `scph7501.bin`, `scph101.bin`) | Optional | The USA BIOS, 512 KB |
| `scph5502.bin` (or `scph5552.bin`, `scph1002.bin`, `scph7002.bin`, `scph7502.bin`, `scph102.bin`) | Optional | The European BIOS, 512 KB |
| `scph5500.bin` (or `scph1000.bin`, `scph3000.bin`, `scph3500.bin`, `scph7000.bin`, `scph100.bin`) | Optional | The Japanese BIOS, 512 KB |

## How it's built

- **The `Disc` trait** (`crates/core/src/disc.rs`) hands out 2,352-byte
  sectors by their place on the disc, sector 0 being 00:02:00. A pregap the
  image doesn't hold reads as silence. The core will ask it for sectors and
  never open files, so `systems/psx` stays free of the OS.
- **Cue sheets** (`crates/loader/src/disc/cue.rs`): a track ends where the
  next one in the same file starts, or with its file. A 2,048-byte track gets
  a sector header made for it.
- **CHD** (`crates/loader/src/disc/chd.rs`): the tracks come from the file's
  `CHT2` metadata, laid out as MAME's `cdrom_file` does: each track padded to
  4 frames, a pregap in the file only when its type starts with `V`. The
  last hunk read is kept. Audio is stored big-endian and swapped on the way
  out.
- **The PlayStation check** (`crates/loader/src/disc/mod.rs`): the license
  text in sector 4, the ISO 9660 root folder from sector 16, then
  `SYSTEM.CNF`'s `BOOT` line. A disc with neither that file nor `PSX.EXE`
  nor the license isn't a PlayStation game's.
- **`systems/psx`** holds what the app needs before the core exists: the
  buttons (Cross is South, Circle East, Square West, Triangle North), the
  BIOS files and the NTSC frame rate.

To check disc images:
`cargo run --release -p tessera-loader --example discs -- <file or folder> [--tracks] [--check]`.
`--check` reads every sector and checks the time in each data sector's
header.

## Sources

- [chd-rs](https://github.com/SnowflakePowered/chd-rs) (BSD-3-Clause), the
  `chd` crate, which reads CHD files.
- [MAME](https://github.com/mamedev/mame)'s `src/lib/util/cdrom.cpp`, for
  how a CHD lays out a CD's tracks. No code was copied.
- [psx-spx](https://psx-spx.consoledev.net/), the hardware reference the
  plan's later steps build on.
