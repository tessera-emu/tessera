# Master System and Game Gear

Sega's Mark III (1985), the Master System (1986) and the Game Gear (1990),
which is the same console with more colors and a smaller screen. One core
runs them all. Of a library of 885 games, all but
[six files](compatibility.md#not-faults) run; none has been played through.

| | |
|---|---|
| **Status** | Playable (2026-12-29) |
| **Code** | `systems/mastersystem`, with the CPU in `crates/cpu/src/z80.rs`, the sound chips in `crates/chips` (`sn76489.rs`, `opll.rs`), and the older picture modes in `systems/sg-1000/src/vdp.rs` |
| **Machines** | Master System, first and II, from the Americas, Japan and Europe; Game Gear |
| **Games** | `.sms` in the ES-DE folder `mastersystem` and `.gg` in `gamegear`, in a `.zip` or `.7z` or not |
| **Firmware** | None: games start as the console's own ROM leaves it |
| **Players** | Two (Game Gear: one) |

For players: [its page in the guide](../../guide/master-system.md). The
Genesis [plan](../megadrive/plan.md#9-the-master-system-game-gear-and-sg-1000)
has its place among Sega's consoles.

## What works

- The video chip: its own mode and the four older ones, scrolling and its
  locks, line interrupts, eight sprites to a line, collisions, and the two
  taller pictures of the Master System II's chip.
- The Game Gear's 4,096 colors, its window on the picture, stereo, Start,
  and the Master System games sold on its cartridges.
- Both sound chips: the SN76489, and the FM chip (YM2413) of Japan's
  console, with its drums.
- Cartridges: Sega's banks, Codemasters', three Korean boards and *4 PAK All
  Action*, memory on a battery, and the baseball games' serial memory.
- The pad, the Light Phaser, the paddle, both Sports Pads, and the 3-D
  glasses' two pictures. Japan's Sports Pad times itself: *Sports Pad
  Soccer* takes a Japanese console with no FM chip for a Mark III, which had
  that one.
- Two Game Gears joined by the Gear-to-Gear cable.
- The consoles' boot ROMs, if you have them (`bios_U.sms`, `bios_E.sms`,
  `bios_J.sms` and `bios.gg`).
- 60 Hz and 50 Hz, and the ports as Japanese consoles have them.
- Game Genie and Pro Action Replay codes, save states and rewind.
- [Saves](saves.md) to and from RetroArch's cores.

## Known gaps

- **The boot ROMs** haven't been tried with a real one, only with test
  programs: none was at hand. A game built into one can't be started
  without a cartridge.
- **The Japanese Sports Pad**'s own speed isn't known, nor by MAME, whose
  20,000 numbers a second this uses.
- **The SC-3000's** `.sc` files run as the [SG-1000](../sg-1000/README.md)'s;
  its `.sf7` disks don't open.

## Options

In Settings › Systems › Master System, for every game or for one. The Game
Gear has only `region`, without Europe, and `boot_rom`.

| Option | Key | What it does |
|---|---|---|
| Region | `region` | Auto: Japan if the header says so, Europe for a short list of games that go wrong at 60 Hz, and the Americas for the rest. A game with no header is Japanese on the Master System and from overseas on the Game Gear |
| Controllers | `controllers` | What's in the first port. Auto goes by a list of games |
| FM sound | `fm` | Auto: in a Japanese console only |
| 3-D games | `glasses` | One eye's picture (the default), or both in turn |
| Video chip | `chip` | Auto: the Master System II's, and the first console's for sixteen Brazilian games |
| Start with the boot ROM | `boot_rom` | Off by default. That region's boot ROM runs first, if it's in the firmware folder; the Americas' and Europe's stand in for each other |

## How it's built

- `lib.rs`: the clocks, the buttons and the settings.
- `console.rs`: the Z80's bus, the ports and what is plugged into them.
  Every machine cycle moves the other chips on by its length, so there is no
  scheduler. A line is 228 of the Z80's clocks, and a sound sample 72.
- `vdp.rs`: the video chip. A line is drawn up to the beam before anything
  that would change it, so changes show from the dot they land on. The older
  modes' lines are drawn whole.
- `ext.rs`: the Game Gear's socket for the cable: its lines, its serial
  port and its interrupt. A byte crosses whole, when its last bit would
  have.
- `link.rs`: two Game Gears as one system, an instruction at a time, the one
  behind first. The second comes on a part of a frame late: two real ones
  are never in step, and *Mortal Kombat II* waits for good if they are.
- `cart.rs`: the boards. Sega's needs nothing said; Codemasters' is known by
  its own header, and the rest by CRC-32 (`games.rs`).
- `opll.rs`, in `crates/chips`, is the FM chip, shared with the NES core:
  Konami's VRC7 is a cut-down one.
- **The light gun** sees the beam 32 dots late, which the games take off
  again. Measured with *Gangster Town*, whose name screen has letters to
  shoot.

## Sources

- SMS Power!'s documents: Charles MacDonald's *Sega Master System VDP
  documentation* and *Game Gear hardware notes*, Richard Talbot-Watkins'
  notes, and the pages on boards, controllers and FM.
- MAME (BSD-3-Clause for these files), for how the Game Gear's socket and
  Japan's Sports Pad behave. Which of the cable's lines cross comes from the
  games: each holds two and listens to the other two.
- Mitsutaka Okazaki's [emu2413](https://github.com/digital-sound-antiques/emu2413)
  (MIT), for the FM chip.
- Genesis Plus GX, read for behavior only: which games need what. No code is
  taken from it.
- BlastEm's `psg.c` (GPL-3.0-or-later), which the shared sound chip is
  ported from.
