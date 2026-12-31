# PlayStation

Sony's first PlayStation (PS1): games from the library on desktop and
Android, with a recompiler and a GPU renderer up to 9×. Playable since
2026-12-20; the rest of [the plan](plan.md) is optional.

| | |
|---|---|
| **Status** | Playable: 70 games checked ([compatibility](compatibility.md)), the CPU and GPU test suites passing |
| **Code** | `systems/psx`; the CPU in `crates/cpu/src/mips.rs`; the recompiler in `crates/jit`; disc images in `crates/loader/src/disc`, behind the `Disc` trait in `crates/core/src/disc.rs` |
| **Machines** | PlayStation, NTSC (USA, Japan) and PAL (Europe) |
| **Games** | `.chd`, `.cue` with its `.bin` (or `.wav`) files, `.pbp`, `.ccd` with its `.img`, `.mds` with its `.mdf`, a `.bin`, `.img` or `.iso` alone, any of those three packed as `.ecm`, and `.m3u` playlists; in the ES-DE folder `psx` |
| **Firmware** | Optional: without a BIOS, the bundled OpenBIOS runs games; the files are below |
| **Players** | Two, a pad in each port; up to eight with the `multitap` setting |

For players: [PlayStation](../../guide/playstation.md).
Also here: [plan](plan.md), [test ROMs](test-roms.md), [saves](saves.md),
[compatibility](compatibility.md).

## What works

- **Games, with sound and movies,** NTSC and PAL, from the library or a
  file dropped on the window. Each plays with its region's BIOS, else any
  found, else OpenBIOS.
- **The DualShock,** with both sticks, rumble, and the on-screen gamepad
  drawn as one (below).
- **Memory cards:** slot 1's card is the game's save file
  (`saves/psx/<game>.sav`, 128 KB). It converts to and from RetroArch's
  Beetle PSX, Beetle PSX HW and PCSX-ReARMed, checked both ways with
  Beetle PSX in RetroArch ([saves](saves.md)).
- **Save states, resume, rewind and fast-forward.** A state is the whole
  machine but the BIOS and the disc, 3.7 MB.
- **Games on several discs:** one library entry, and Disc in the pause
  menu to change them.
- **LibCrypt-protected PAL games,** with their `.sbi` file beside the disc.
- **A second player,** and up to eight with Sony's multitap.
- **Sharper 3D:** the GPU renderer draws at 1× to 9×, with the dithering
  as the console, finer, or off (true color), and PGXP to steady the
  polygons.
- **Cheats** in main RAM and the scratchpad.

**Speed.** Headless with the software renderer, on the Retroid Pocket 5
(Snapdragon 865): 007: The World Is Not Enough at 443 fps, Armored Core at
400 and Spyro the Dragon at 250 (4 ms a frame, within the roadmap's 5 ms).
In the app, 4× holds full speed there, with PGXP too. The recompiler
takes a third less power above the device's own than the interpreter
(Rayman: 0.60 W against 0.91, [the plan](plan.md#6-jit)).

## Known gaps

- **OpenBIOS isn't every game's:** its list names two that don't run on it,
  Azure Dreams and Wipeout (both USA). A Sony BIOS, when found, is always
  used instead.
- **Disc formats not read yet:** discs in a `.zip` or `.7z`, `.cue`
  sheets with compressed sound (`.mp3`, `.flac`, `.ogg`), and CHD files
  that need a parent. The `.pbp` files Sony sold are encrypted, and won't
  be read. A disc that can't be read stays in the library and is tried
  again on the next scan.
- **A `.bin`, `.img` or `.iso` alone has no CD music:** nothing in it says
  where the music's tracks are, so the whole file is one data track. A
  `.cue` sheet beside it fixes that. These show only from a PlayStation
  folder, as a `.bin` can be anything, and not when a sheet beside them is
  theirs.
- **An `.ecm` file is read through once when its game starts,** to find
  where everything is, which takes longer the slower the storage.
- **No game names from a database:** titles come from file names. Redump's
  DAT files can't be matched by hash, since discs aren't hashed; matching by
  serial is still to come.

- **The on-screen gamepad has no L3 or R3** (pressing a stick in); few
  games use them.
- **The multitap's memory card slots** past the first are empty, and
  recordings keep only the first player's buttons.
- **PGXP** leaves rectangles at whole pixels, and works only on corners the
  GTE projected. They're followed as the CPU copies them about, and back
  into the GTE, but not through its sums: 3D a game places with those, as
  the ground nearest the camera in Ape Escape, keeps whole pixels away
  from its projected neighbors and draws its textures without
  perspective. Other emulators' "CPU mode" follows the finer values
  through the sums too, at a cost in speed.
- **With PGXP, a thin gap can still open** now and then in Spyro the
  Dragon's ground, or a pixel wide at the screen's left edge, and a faint
  crease shows in Ape Escape's nearest grass (`plan.md`, "PGXP in Spyro"
  and "PGXP in Ape Escape").
- **The GPU renderer reads the CLUT as it is,** where the console can draw
  with a stale copy (ps1-tests' clut-cache); no game is known to rely on it.

## Options

In Settings › Systems › PlayStation, for every game or for one.

| Option | Key | What it does |
|---|---|---|
| Start the pad in analog | `analog` | The sticks are on from the start, as if Analog were pressed. A few early games want a digital pad. Off by default |
| Multitap | `multitap` | Sony's adapter for four controllers in a port: in port 1, port 2 or both, for up to eight players, each past the first given a controller from the pause menu's Player rows. Most games want it in port 1. It can change while a game runs, as a tap plugged in. Off by default |
| Recompiler | `recompiler` | The game's code runs compiled for the device's processor (x86-64 or ARM64), with the same results as an instruction at a time, which off does. It can change while a game runs. On by default |
| Resolution | `resolution` | Software (the default) draws on the processor, as the console did. 1× to 9× draw on the GPU, at that multiple: 3× fills 720p, 5× 1080p, 6× 1440p and 9× 4K. A GPU that can't hold VRAM at the scale draws at the largest it can |
| Dithering | `dithering` | How the GPU resolutions draw the console's dithering: as the console (by its pixel, the default), fine (by the picture's), or off, with the colors kept whole (true color) |
| Precise geometry (PGXP) | `pgxp` | The GPU resolutions draw 3D where the game worked out its corners, finer than whole pixels, so polygons stop shaking and their seams close. The game runs the same. Off by default |
| Textures in perspective | `perspective` | With PGXP, textures are drawn in perspective instead of sliding across their polygons. Off keeps the console's flat mapping. On by default |

## The DualShock

Port 1's pad starts digital, as most games of its time expect, with L3
and R3 added. Its Analog button (3 on the keyboard, Select + L3 on a
controller, and on the on-screen gamepad) turns the sticks on and off,
unless the game has locked the mode; a game can also switch it itself.
The sticks come from a controller's, or the on-screen gamepad's. Its two
motors rumble the controller once the game maps them: the small one at
full strength, the large one at its speed. On Android that's the
controllers' motors, or the device's own when none has one (a handheld's
built-in controls, a phone's touch screen), so long as Android's vibration
setting is on.

On a touch screen the gamepad looks like a DualShock: the face buttons'
shapes in their colors, the d-pad as four arrows, two sticks, L2 and R2.
A controller's triggers are L2 and R2 (rewind is Select + LT there).

## Games on several discs

A game's discs are found when it starts: those an `.m3u` playlist lists
(a name a line, beside it or in a folder below it), or without one, the
files beside it named alike but for `(Disc N)`. The library shows the
game once: as its playlist, which hides its discs, or as its first disc
without the number. The pause menu's Disc steps through them: the lid
opens, and closes on the next disc a second into the game. Save states
keep which disc is in. Tried in Final Fantasy VII's three discs.

## LibCrypt

Some PAL games check for marks on the disc that images don't keep, and
stop or misbehave without them. A `.sbi` file lists the marks: put it
beside the disc, named as the disc (`Dino Crisis (Europe).sbi`) or as
redump names it (`SLES_022.07.sbi`, so each disc of a set finds its own).
Each release has its own. Tried with Dino Crisis, Final Fantasy IX, Spyro
2 and Wip3out (Europe).

## The picture

The FPS counter shows the game's own rate beside the console's: "59.3
fps · game 23" for a game that draws 23 new pictures a second while the
console runs at 60, as most 3D games of its time did.

Shown at 4:3 whatever size the game draws (256 to 640 pixels wide, 240
or 480 lines), as a TV showed it, whatever the Aspect ratio setting: the
lines a TV shows, 16 to 256 in NTSC and 20 to 308 in PAL. In 480i, as the
BIOS intros draw, a field that moved is filled in from the newer one, as
a TV shows one at a time; where nothing moved both are kept.

## Firmware

A game plays with the BIOS of its own region, else any found. Each file
below can also be another model's BIOS for the same region, named as that
model's. None is needed: without one, the bundled
[OpenBIOS](https://github.com/pcsx-redux/nugget/tree/main/openbios) (MIT;
Libreboot 20241206's build, `systems/psx/openbios.bin`) stands in. It shows
its own short animation instead of Sony's logo, then starts the game.
Where firmware is found:
[Files and folders](../../guide/files.md#game-and-firmware-folders).

| File | Needed? | What it adds |
|---|---|---|
| `scph5501.bin` (or `scph7003.bin`, `scph1001.bin`, `scph7001.bin`, `scph7501.bin`, `scph101.bin`) | Optional | The USA BIOS, 512 KB |
| `scph5502.bin` (or `scph5552.bin`, `scph1002.bin`, `scph7002.bin`, `scph7502.bin`, `scph102.bin`) | Optional | The European BIOS, 512 KB |
| `scph5500.bin` (or `scph1000.bin`, `scph3000.bin`, `scph3500.bin`, `scph7000.bin`, `scph100.bin`) | Optional | The Japanese BIOS, 512 KB |

## How it's built

`systems/psx` never touches the OS: it gets sectors from a `Disc` and
gives back pictures, sound and a list of what it drew.

| Part | Files | What to know |
|---|---|---|
| CPU | `crates/cpu/src/mips.rs` | The R3000A interpreter: load and branch delays, exceptions, the instruction cache, and each access's cycles as hardware measures them |
| Recompiler | `crates/jit` (`mips.rs`, `x64.rs`, `aarch64.rs`) | dynasm-rs, for x86-64 and ARM64. Blocks of MIPS compile to the shared IR and on to the device's code, with the cache check and the jumps between blocks inline. It gives the same results as the interpreter, checked in lockstep (`psx_lockstep`) |
| Bus, DMA, timers | `bus.rs`, `machine.rs` | Devices are owed their cycles and run every 64, or at once when the CPU reaches their registers |
| GTE | `gte.rs` | Every command, exact to the bit by psx-spx. With PGXP it also keeps where each corner lands in 1/65536 of a pixel |
| GPU | `gpu.rs`, `draws.rs` | The software rasterizer is the machine: its VRAM is what the CPU, DMA, states and rewind see, and its drawing time is the timing. With a GPU resolution it also records what it draws |
| GPU renderer | `hw.rs` | wgpu: replays that list into its own VRAM at N× for the picture. Nothing is read back from the GPU, so states and determinism don't depend on it |
| Sound | `spu.rs` | 24 voices with reverb, XA audio and CD audio |
| Movies | `mdec.rs` | The MDEC, in color and in gray |
| CD-ROM | `cdrom.rs` | Commands, single and double speed, position reports, the lid, and LibCrypt's marks from a `.sbi` |
| Pads and cards | `sio.rs` | Digital pad and DualShock, 128 KB cards, the multitap; the link port answers with nothing plugged in |
| Save states | `state.rs` | One field list per part, so saving and loading can't drift apart. The big memories come first, so rewind's deltas line up |
| RetroArch saves | `retroarch.rs` | The card as Beetle PSX and PCSX-ReARMed keep it |
| Discs | `crates/loader/src/disc` | Cue sheets in either layout, CHD (as MAME's `cdrom_file` lays them out), PBP (`pbp.rs`), lone images, CloneCD and Alcohol 120% (`image.rs`), and ECM (`ecm.rs`); the PlayStation check by the license text and `SYSTEM.CNF` |

To check a disc image:
`cargo run --release -p tessera-loader --example discs -- <file or folder> [--tracks] [--check]`.
`--example convert` writes a disc in another format (`.pbp`, `.ccd`, `.mds`,
`.bin`, `.iso`, `.ecm`) and checks it against the original.
`psx_picture` saves what's on the TV with buttons pressed by script,
`psx_sweep` runs many discs, and `psx_hw_check` compares the two
renderers' VRAM.

## Sources

- [psx-spx](https://psx-spx.consoledev.net/), the hardware reference.
- [chd-rs](https://github.com/SnowflakePowered/chd-rs) (BSD-3-Clause), the
  `chd` crate, which reads CHD files.
- [MAME](https://github.com/mamedev/mame)'s `src/lib/util/cdrom.cpp`, for
  how a CHD lays out a CD's tracks. No code was copied.
- [OpenBIOS](https://github.com/pcsx-redux/nugget/tree/main/openbios) (MIT),
  bundled.
- [ps1-tests](https://github.com/JaCzekanski/ps1-tests) and the R3000
  single-step tests, run as [test ROMs](test-roms.md).
- [dynasm-rs](https://github.com/CensoredUsername/dynasm-rs) (MPL-2.0), the
  recompiler's assembler.
