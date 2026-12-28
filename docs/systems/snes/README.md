# Super Nintendo

The Super Nintendo and Super Famicom, Phase 6's fourth system. Games with no
chip in the cartridge play in the app, save and have sound, and so do
those with any chip a cartridge was sold with, given the chip's file
where it has one. The core follows
[the plan](plan.md), and players have
[a page of their own](../../guide/super-nintendo.md).

| | |
|---|---|
| **Status** | Playable (2026-12-27). The core runs the games with no chip and those with any chip a cartridge was sold with: [compatibility](compatibility.md) has what a library of them did and how they compare with bsnes (2026-12-26). Played in the app on a handheld, at 2.4 to 3.6 ms a frame, and a game with each chip played there on 2026-12-27; the Super Game Boy says it can't be played yet. The Satellaview's downloads and the cartridges with a slot for its memory packs play (2026-12-27), by [a plan of its own](satellaview.md); not yet played by hand |
| **Code** | `systems/snes`; the processors are `crates/cpu/src/wdc65816.rs` and `spc700.rs` |
| **Machines** | Super Nintendo and Super Famicom, 60 Hz and 50 Hz |
| **Games** | `.sfc`, `.smc`, `.swc` and `.fig` in the ES-DE folder `snes` or `sfc`; in a `.zip` or `.7z` or not |
| **Firmware** | None for most games. A game with a DSP, one of Seta's chips or a CX4 needs the chip's file, which the game's file doesn't hold: `dsp1.rom`, `dsp1b.rom`, `dsp2.rom`, `dsp3.rom`, `dsp4.rom`, `st010.rom`, `st011.rom` or `st018.rom` (also found as `SNES_dsp1.rom` and so on), each the chip's program and data in one file, and `cx4.rom` (`SNES_cx4.rom`), the CX4's table of 3,072 bytes. A DSP-1 game takes either of `dsp1.rom` and `dsp1b.rom`. A file with the chip's file after the game needs nothing more. |
| **Players** | Two; five with the multitap |

## What works

- A game's header is found wherever it is in the file and read: the title
  (Japanese ones in katakana), how the ROM is wired (LoROM, HiROM,
  ExHiROM), the chip beside it, the save memory and whether a battery keeps
  it, where it was sold, and whether the checksum is right
  (`systems/snes/src/header.rs`).
- A copier's 512-byte header is stepped over, and the game is hashed
  without it, as No-Intro lists it.
- Games in a `snes` or `sfc` folder (or `Super Nintendo`, `Super Famicom`,
  `Nintendo - Super Nintendo Entertainment System`) show in the library
  under Super Nintendo.
- The buttons, the chips' files and both frame rates are known to the app,
  so the system has its settings page.
- The core: both processors by the cycle, memory with its speeds, NMI, the
  H/V timer, DMA and HDMA at the clock ticks bsnes has them, the picture
  drawn dot by dot with tiles and sprites fetched when the chip fetches
  them, and the sound chip by the sample.
- The Super FX (both kinds, and the first on the console's clock as the
  Mario Chip was) and the SA-1, each a processor of its own beside the
  console's, kept in step with it tick for tick as bsnes keeps them.
- The NEC signal processors: DSP-1, DSP-1B, DSP-2, DSP-3, DSP-4, ST010
  and ST011, each running its own program from the player's file at its
  own crystal's rate. Which of them a game has isn't in its header: the
  few that aren't a DSP-1B are known by name, as bsnes knows them.
- Saves: battery-backed memory, kept and given back as other emulators'
  `.srm`: [saves](saves.md).
- Settings: the region (by the game's header, or NTSC or PAL chosen), and
  cropping the 15 extra lines of the few games that draw 239.
- Controllers, as a setting: two pads; the multitap in the second port,
  for five players; the mouse in the first port, which moves as far as
  whatever points at the picture does (a mouse, a finger, the right
  stick); and the Super Scope or one Justifier in the second port, aimed
  the same way. B or a click is the mouse's left button and A its right.
  A click, a tap or R fires a gun; L is the Super Scope's Cursor, Select
  its Turbo switch, and Start its Pause or the Justifier's Start.
- Cheats: Game Genie codes (`DD62-6DAD`) and Pro Action Replay codes
  (`7E0DBE63`), beside the memory cheats every system has.
- Save states, which replay to the same picture, sound and memory.

## The library it was read against

A library of 1,596 files, most of them not clean dumps (hacks, translations,
demos and copier programs are in it), 2026-12-25, with the `snes_library`
example:

| | |
|---|---|
| Header found | 1,568. The 28 without are Sufami Turbo mini-cartridges and copiers' own programs, neither of which has one |
| Wiring | 1,387 LoROM, 180 HiROM, 1 ExHiROM |
| Checksum right | 804. Of the 391 marked as verified dumps, 374; the other 17 are unlicensed games and copiers' programs |
| A chip | 20 DSP, 18 Super FX, 7 SA-1, 2 CX4, 2 OBC1, and one or two each of S-DD1, SPC7110, S-RTC and the Seta chips |
| Made for 50 Hz | 128 |
| Copier header | 98 |

The header doesn't say which DSP or which Seta chip a game has: the core
goes by the game's name. A copier's program can have nonsense where the
chip is named.

## Gaps

- The app has had games played in it on a handheld only; nothing on a
  desktop yet.
- One game each has been run with an S-RTC, a DSP-3, an ST011 and an
  ST018, and three with an SPC7110:
  [compatibility](compatibility.md#the-chips-that-library-lacked). The
  ST011 and ST018 games aren't the same as bsnes on every frame.
- A game with each chip was played in the app on a handheld on
  2026-12-27, briefly, and looked and sounded right to the player. The
  app saying which chip's file is missing is untried.
- All of them play at full speed on a handheld with a Snapdragon 865,
  but not all inside the 5 ms a frame the roadmap asks for: five SA-1
  games whose chip counts while it waits take 6.4 to 7.7 ms, and
  *Marvelous* and *Stunt Race FX* a little over 5. The
  [plan](plan.md) has the numbers.
- The multitap, the mouse and the light guns have been run against
  bsnes and with no window, but not yet played in the app. Only one
  Justifier can be plugged in, not the second that chains to it. A gun
  gives the counters the dot and line it points at, as bsnes does, and a
  game makes of that what it will: *Lethal Enforcers* puts its shots
  about 50 dots to the right until its own Adjust Aim is used.
- What still differs from bsnes is listed in
  [compatibility](compatibility.md#what-still-differs).

## What it needs

A processor with a fast core, as the Game Boy Advance does: the console's
own processor, its sound processor and its picture are each run by the
cycle, and a chip in the cartridge is one more processor beside them.

Measured on a handheld with a Snapdragon 865 (2026-12-27), a minute of
each game with no window, held first to the chip's fast cores (Cortex-A77,
2.4 to 2.8 GHz) and then to its slow ones (Cortex-A55, 1.8 GHz). A frame
lasts 16.7 ms.

| Games | Fast cores | Slow cores |
|---|--:|--:|
| No chip: *Super Metroid*, *Chrono Trigger*, *Donkey Kong Country* | 3.1 to 3.4 ms | 15.7 to 17.5 ms |
| DSP-1: *Super Mario Kart* | 2.9 ms | 15.0 ms |
| Super FX: *Doom*, *Star Fox*, *Stunt Race FX* | 4.3 to 5.2 ms | not measured |
| SA-1: *Kirby Super Star*, *Super Mario RPG* | 4.9 to 5.0 ms | 26.5 ms (*Kirby Super Star*) |
| SA-1, counting while it waits: *Jikkyou Oshaberi Parodius* and four more | 6.4 to 7.7 ms | not measured |

- **Enough:** a core as fast as a Cortex-A75 at 2 GHz, or any Core i3 or
  Ryzen 3; 2 GB of memory. The Cortex-A75 is an estimate, at about half
  the Cortex-A77's speed: nothing between the two kinds of core here has
  been tried.
- **Recommended:** a Cortex-A77 or better (Snapdragon 855 or 865 and
  later), any Core i5 or Ryzen 5 of the last ten years, or any Apple
  silicon; 4 GB of memory.
- A device whose cores are all small ones (Cortex-A53 or A55) doesn't
  play the Super Nintendo at full speed: a game with no chip takes about
  as long as a frame lasts, before anything is drawn.
- The graphics matter little: the picture is drawn by the processor.

## Tests

`tools/fetch-snes-test-roms.sh` fetches the test ROMs into `test-roms/snes`,
each archive pinned by commit or release and by SHA-256. They are run on a
developer's machine, not in CI:

- `cargo test --release -p tessera-cpu -p tessera-snes`: the processors'
  single-step tests, and gilyon's and Peter Lemon's processor ROMs on the
  whole machine.
- `cargo run --release -p tessera-loader --example snes_pictures -- test-roms/snes/peterlemon`:
  the picture ROMs against the reference pictures that come with them.
- `cargo run --release -p tessera-loader --example snes_sweep -- <folder>`:
  every game in a folder, started and checked.

[Test ROMs](test-roms.md) has the results and what fails.

## Sources

- [bsnes](https://github.com/bsnes-emu/bsnes) (GPL-3.0 or later), by Near
  and its other authors: the Super FX and the SA-1 are ported from it,
  and its timing of the processor, DMA, HDMA and interrupts is what this
  core was checked against, source and running. The multitap, the
  mouse and the light guns follow its controllers.
- [nocash's fullsnes](https://problemkaputt.de/fullsnes.htm) and the
  [SNESdev Wiki](https://snes.nesdev.org/wiki/): the registers and the
  cartridge header.
- The test ROMs' authors, named with their ROMs in
  [the fetch script](../../../tools/fetch-snes-test-roms.sh).
