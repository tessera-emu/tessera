# SG-1000

Sega's first console (1983), the SG-1000 II, and the SC-3000, the same
machine as a computer. Every game of a library of 90, and ten programs for
the SC-3000, [run](compatibility.md); none has been played through.

| | |
|---|---|
| **Status** | Playable (2026-12-29) |
| **Code** | `systems/sg-1000`, with the CPU in `crates/cpu/src/z80.rs` and the sound chip in `crates/chips/src/sn76489.rs` |
| **Machines** | SG-1000, SG-1000 II and SC-3000, 60 Hz and 50 Hz |
| **Games** | `.sg`, and `.sc` for the SC-3000, in the ES-DE folder `sg-1000`, in a `.zip` or `.7z` or not |
| **Firmware** | None: the console had none |
| **Players** | Two |

For players: [its page in the guide](../../guide/sg-1000.md). The Genesis
[plan](../megadrive/plan.md#9-the-master-system-game-gear-and-sg-1000)
has its place among Sega's 8-bit consoles.

## What works

- The Z80 with its undocumented instructions, checked for the Genesis
  against SingleStepTests.
- The TMS9918A video chip: its four modes, its sprites with the limit of
  four to a line, and what the data manual says of its status.
- The sound chip, Texas Instruments' own: its noise and its longest tone
  differ from the copy in Sega's later consoles.
- The Pause button, and two controllers.
- Cartridges of up to 48 KB, those with memory of their own (*Othello*,
  *The Castle*), the two adapters sold in Taiwan, and *Terebi Oekaki*'s
  drawing tablet, with a mouse, a finger or a stick.
- Homebrew longer than 48 KB, in banks as Sega's later cartridges have them.
- The SC-3000: its keyboard, typed on the player's own or on the screen, its
  2 KB of memory, and its cartridges with memory (*BASIC*, *Home BASIC*, *Music*).
- Save states, rewind and memory cheats.

## Known gaps

- **The SC-3000's extras:** no cassette recorder, so BASIC's SAVE and LOAD
  do nothing (a save state keeps a program); no printer; and no SF-7000 disk
  drive, whose `.sf7` files don't open.
- **A keyboard plugged into an Android device** only works the arrows and
  Enter; the one on the screen has every key.
- **Changes in the middle of a line** show on the next one, and memory
  written faster than the video chip can take it is kept, where a real one
  would lose some.

## Options

In Settings › Systems › SG-1000, for every game or for one.

| Option | Key | What it does |
|---|---|---|
| TV | `tv` | 60 Hz, as in Japan and Taiwan (the default), or 50 Hz, as in Australia, New Zealand and Europe, where games run a sixth slower |
| Memory in the cartridge | `ram` | Auto knows the games that were sold with more. Homebrew may need adapter A (8 KB at `$2000`), adapter B (8 KB at `$C000`) or 8 KB at `$8000`. The game starts again when it changes |
| SC-3000 keyboard | `keyboard` | Auto is on for `.sc` files. On makes any game run on an SC-3000. The game starts again when it changes |

## Saves

No cartridge keeps anything, so there are no save files to move. Save
states work.

## How it's built

- `lib.rs`: the clocks, the buttons and the settings.
- `console.rs`: the Z80's bus. Every machine cycle moves the video and
  sound chips on by its length, so there is no scheduler. The processor
  and the sound chip run at a third of the video chip's 10.738635 MHz, in
  50 Hz consoles too, and a line is 228 of its clocks.
- `vdp.rs`: the video chip. A line is drawn whole as it starts. Bars show
  when both the text and the multicolor bits are set, as on the chip.
- `keyboard.rs`: the SC-3000's keys and the 8255 they and the controllers
  are read through, a row at a time. The app gets the keys' names and rows
  from `System::keyboard`, types them from the player's own, and draws them
  on the screen as it does the touch controls
  (`crates/app/src/keyboard.rs`). Recordings keep them.
- `cart.rs`: the boards. A ROM says nothing of its own, so those with more
  than ROM are known by their CRC-32.
- Writing to the sound chip holds the processor for 32 clocks, as its
  READY pin does.
- The sound chip is shared with the Genesis core, in `crates/chips`.

## Sources

- Texas Instruments' *TMS9918A/TMS9928A/TMS9929A Video Display Processors*
  data manual, and its data sheet for the SN76489AN.
- Charles MacDonald's
  [SC-3000H notes](https://nakardo.github.io/emu-docs/Master%20System/General/sc3000h.txt),
  for the clocks, the ports, the sound chip's hold on the processor and the
  keyboard's wires.
- MAME's list of SG-1000 cartridges, `hash/sg1000.xml` (CC0-1.0), for which
  games have which board, and its cartridge code (BSD-3-Clause), read for
  where the memory and the tablet are; and its `sk1100.cpp`, to check the
  keyboard.
- BlastEm's `psg.c` (GPL-3.0-or-later), which the shared sound chip is
  ported from.
