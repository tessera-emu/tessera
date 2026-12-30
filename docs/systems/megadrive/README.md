# Genesis and Mega Drive

The Sega Genesis, the Mega Drive outside North America, Phase 6's fourth
system with the Super Nintendo. Games start, play and save, and a library
of 1,177 files [has been run](compatibility.md). It follows [the plan](plan.md); what a player needs
is in [the guide](../../guide/genesis.md).

| | |
|---|---|
| **Status** | Playable (2026-12-29): the console, its cartridges and its controllers are written, and each has been tried with its games, without the app. Eight games have been [played in it](compatibility.md#played-in-the-app) |
| **Code** | `systems/megadrive`; the processors are `crates/cpu/src/m68k.rs` and `z80.rs` |
| **Machines** | Genesis and Mega Drive, 60 Hz and 50 Hz |
| **Games** | `.md`, `.gen`, `.smd` and `.bin` in the ES-DE folder `genesis`, `megadrive` or `megadrivejp`; in a `.zip` or `.7z` or not |
| **Firmware** | None needed. Two files are optional, [below](#firmware) |
| **Players** | Two; five with Sega's tap, four with Electronic Arts' or a J-Cart |

## What works

- A game's header is read: the title, the product code, the regions it's
  for, the memory beside its ROM, the devices it names, and whether its
  checksum is right (`header.rs`).
- A copier's `.smd` file is put back in order, and hashed that way, so it
  matches the same game in a DAT file.
- A `.bin` is a Genesis game by what it holds, since a disc's track has
  that name too: Sega's name where the boot ROM looks for it, or a start
  a 68000 could take, for the games sold before consoles looked. The
  library takes one only in the system's own folders, loose or in an
  archive.
- Both processors, each passing its single-step tests with every bus
  cycle checked: the 68000 on 1,000,060 cases (10,692 of them where the
  tests are wrong, checked against what the chip does) and the Z80 on
  1,604,000.
- The bus and the video chip, timed to the chip's slots. Nemesis's
  test of its ports passes 122 of 122 and his sprite masking test 9 of
  9; [the results](test-roms.md) have the rest.
- Both sound chips: the FM chip is Nuked-OPN2, ported and giving the
  same output as the original on 134 million steps of each model.
- [Saves](saves.md), on a battery or in a serial memory, with a list of
  the games whose header leaves the memory out.
- Cartridges over 4 MB; *Virtua Racing*'s processor; *Sonic & Knuckles*
  with a game on top; Codemasters' cartridges with two more ports;
  fourteen unlicensed ones that check for a chip of their own; and two
  Play TV consoles' ROMs.
- Both pads, Sega's tap, Electronic Arts' 4 Way Play, the mouse, the
  Menacer and the Justifier.
- Game Genie and Pro Action Replay codes, and work RAM for the app's own
  cheats.

## Known gaps

- The library was run without the app, for under a minute a game. Eight
  have been played in it, on a Mac and a handheld, none of them through,
  and none on Windows or Linux.
- *Wonder Boy in Monster World* and its Brazilian version read their serial
  memory and haven't been seen [writing it](compatibility.md#saves).
- Some [hard spots deep in a game](compatibility.md#the-hard-cases) haven't
  been reached.
- Both Overdrive demos play from start to finish, but their pictures
  haven't been set beside a console's.
- The first picture after loading a state in an interlaced game lacks
  its other half until the next frame.
- Nobody has set the sound beside a console's.
- A light gun's delay is set to what its games take off, not measured from
  a gun. *Lethal Enforcers* reads the beam as it moves, so its shots fall
  up to eight dots either side of the aim.
- *Super Skidmarks*' two extra ports, and unlicensed boards the library
  didn't have.
- The Master System's games, and the video chip's mode for them.
- A 32X game in a Genesis folder shows as a 32X game, and plays as one
  ([its plan](../sega32x/plan.md)).

## The library it was read against

A collection of 1,097 files, read with
`cargo run --release -p tessera-loader --example megadrive_library -- <folder>`
(2026-12-28): a No-Intro set of one file a game, and 145 older files it
doesn't have. 1,096 are Genesis games; one isn't known (an unlicensed
cartridge that starts like nothing else). An older collection of 1,177
files was read first, which is where the 32X games and most of the
`.bin` files below came from.

| | Games |
|---|---|
| Named `.md` | 956 |
| Named `.bin` inside its archive, or loose | 140 |
| Up to 512 KB | 354 |
| Up to 1 MB | 370 |
| Up to 2 MB | 293 |
| Up to 4 MB | 78 |
| Over 4 MB | 1 |
| For the Americas alone | 425 |
| For every region | 289 |
| For Japan alone | 142 |
| For Europe alone | 77 |
| For two regions | 116 |
| With no region the header gives | 47 |
| Battery memory, by the header | 212 |
| Serial memory, by the list | 52 |
| Of those, called battery memory by the header | 40 |
| Checksum right | 837 |
| Checksum wrong | 259 |
| Without Sega's name | 11 |
| Naming a six-button pad | 105 |
| Naming a tap | 58 |
| Naming a mouse | 15 |
| Naming a light gun | 4 |
| With no title in plain letters | 63 |

What it says for the plan:

- The older collection named nearly every game `.bin` (1,090 of 1,141),
  so telling one from a disc's track had to come first. 34 of its files
  were 32X games, which aren't taken for Genesis ones.
- A quarter of the checksums are wrong, in a set of verified copies:
  games shipped that way. A checksum can warn; it can't refuse a game.
- The header calls most serial memories battery memory and misses the
  rest, and 47 games give no region: both need the list and a setting.
- One game is over 4 MB, and needs Sega's bank switching to be read at
  all.

## Options

| Setting | Choices | What it does |
|---|---|---|
| Region | Auto, Americas, Japan, Europe | The console the game runs on. Auto goes by the header |
| Controllers | Auto, six-button, three-button, Sega tap, 4 Way Play, mouse, Menacer, Justifier | Auto is six-button pads, or three-button for ten games the later pad confuses |
| Sound | First console, later console | The YM2612 with the first console's filter, or the YM3438 without one |
| Start with the boot ROM | Off, on | Runs `bios_MD.bin` first, when it's there |

## Firmware

| File | Needed? | What it adds |
|---|---|---|
| `bios_MD.bin` (or `tmss.md`, `tmss.bin`, `GEN_boot.md`), 2 KB | Optional | The license screen later consoles showed before a game, with its setting on |
| `sk2chip.bin`, 256 KB | Optional | *Sonic & Knuckles*' second ROM, which puts Knuckles in *Sonic the Hedgehog 2* |

## How it's built

| File | What it is |
|---|---|
| `console.rs` | The console as the app sees it: settings, input, cheats, states |
| `bus.rs` | The 68000's bus and the Z80's, and the time each cycle takes |
| `vdp.rs` | The video chip, ported from BlastEm |
| `ym2612.rs`, `psg.rs`, `sound.rs` | The two sound chips, and the mix |
| `cart.rs`, `i2c.rs`, `svp.rs`, `boards.rs` | The cartridge: its memory, serial memory, *Virtua Racing*'s processor, and the lists of games |
| `io.rs` | The controller ports and what plugs into them |
| `header.rs`, `cheats.rs`, `retroarch.rs` | Headers, codes, and other emulators' saves |

The tests come with `tools/fetch-megadrive-test-roms.sh`, into
`test-roms/megadrive/`: the single-step tests for the 68000 (125 files)
and the Z80 (1,604), about 1.5 GB unpacked, and the ROMs
[the results](test-roms.md) name.

## Sources

- The header: Sega's Genesis Software Manual, and
  [Plutiedev](https://plutiedev.com/rom-header)
- The serial memories: [BlastEm](https://www.retrodev.com/blastem/)'s
  `rom.db` (GPL-3.0-or-later), set out as a table
- *Virtua Racing*'s processor: Grazvydas Ignotas's SVP documentation,
  and [ares](https://github.com/ares-emulator/ares) (ISC) where that
  leaves a question open
- The controllers and the odd cartridges: BlastEm's `rom.db`, ares, and
  how Genesis Plus GX behaves (none of its code)
- The tests: SingleStepTests'
  [680x0](https://github.com/SingleStepTests/680x0) (no license stated)
  and [z80](https://github.com/SingleStepTests/z80) (MIT)
