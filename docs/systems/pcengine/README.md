# TurboGrafx-16 and PC Engine

NEC's PC Engine (1987), the TurboGrafx-16 in North America, with the
SuperGrafx and the CD add-on. Cards play, the SuperGrafx's too. CD games show in
the library, and starting one says it can't be played yet.

| | |
|---|---|
| **Status** | Cards playable (2026-12-31) |
| **Code** | `systems/pcengine`, with the CPU in `crates/cpu/src/huc6280.rs` |
| **Games** | `.pce`, and `.sgx` for the SuperGrafx, in a `.zip` or `.7z` or not, in the ES-DE folders `pcengine`, `tg16` and `supergrafx`; CD games in `pcenginecd` and `tg-cd` |
| **Firmware** | None for cards. A CD game needs a System Card: `syscard3.pce` |
| **Players** | Five |

For players: [its page in the guide](../../guide/turbografx.md). Also here: the
[plan](plan.md), with the steps still to come, [saves](saves.md) and
[compatibility](compatibility.md).

## What works

- The HuC6280 with both its speeds, its timer and its interrupts: every
  single-step test but for one flag of two instructions, where three other
  emulators agree with it.
- The picture, to the dot: all 228 tests of
  [Turbo Tests](https://github.com/drhelius/turbo-tests) for the processor
  and the picture, whose numbers were measured on consoles.
- The six sound channels, with noise, pitch bending and fed samples.
- Pads of two, three and six buttons, the five-player adapter and the mouse.
- *Street Fighter II'*'s large card, *Populous*'s memory, and American cards
  copied with their data lines swapped.
- The SuperGrafx: its second picture chip, the chip that chooses between the
  two, and its 32 KB. Turbo Tests' 30 tests for it pass, and its picture
  matches.
- Save states, rewind, saves, and cheats as patches of memory.

## Known gaps

- **CD games** don't play yet.
- **The TurboLink cable and the Memory Base 128** aren't there.
- **The sound** hasn't been set beside a console's.

## Options

In Settings › Systems › TurboGrafx-16, for every game or for one.

| Option | Key | What it does |
|---|---|---|
| Console | `console` | Auto: a SuperGrafx for its own games, and for *Darius Plus* and *Darius Alpha*, which use it if it's there. Or `turbografx`, `supergrafx`. The game starts again when it changes |
| Controllers | `controllers` | Auto: six buttons for *Street Fighter II'*, three for a list of about thirty games by CRC-32, and two for the rest. Or `two`, `select` and `run` (three buttons, by what the third is), `six`, `mouse` |

## How it's built

- `lib.rs`: the clocks, the buttons, the settings, and what a file's card is.
- `console.rs`: the processor's bus. Everything is counted in the 21.47727
  MHz clock, and the picture catches up at each of the processor's cycles.
- `vdc.rs`, `dots.rs`: the picture chip, which runs by events: when one of its
  counters is done, when it takes a register, when its memory has room for the
  processor. `video.rs`: the color chip, which counts the lines and frames, and the
  SuperGrafx's chooser, which takes a line's rules as the line starts.
- `psg.rs`: the sound. Each channel is added up over a sample's 64 clocks, so
  no filter is needed for the highest notes. Waves go up and down from the
  middle, as on the later of the two sound chips.
- `pads.rs`: what's in the port. `card.rs`: the boards. `state.rs`: the fields
  of a save state, named once for saving and loading.
- The console always says it's American and has a CD unit: every game takes the
  first, and the cards that save look for the second.

## Sources

- The [guide to the hardware](https://github.com/drhelius/turbo-tests/wiki)
  of Turbo Tests (MIT), by Ignacio Sanchez.
- [Geargrafx](https://github.com/drhelius/Geargrafx) (GPL-3.0-or-later) and
  [Mesen](https://github.com/SourMesen/Mesen2) (GPL-3.0), for the sound, the
  controllers, and the list of games for the three-button pad.
- SingleStepTests (MIT), for the processor.

## How games are told apart

- **A card says nothing of itself.** It's found by its file name, and known
  by the CRC-32 of its own bytes: without the 512-byte header a copier
  wrote, and without the few stray bytes some copies end with.
- **A SuperGrafx game** is known by its name (`.sgx`, or `(SGX)`), or by its
  CRC-32 from Geargrafx's list. Many copies are in no list.
- **A CD** says "PC Engine CD-ROM SYSTEM" in the second sector of its first
  data track, whatever folder it's in. Its title there is mostly "SAMPLE
  PROGRAM", so the file's name is used.

## The library it's built against

Read on 2026-12-31: 1,296 files of cards, 1,064 of them different, and 11
CDs. All are recognized. Going by where each says it starts:

- 1,047 are the right way round, including every one in the `tg16` folder.
- 8 have their data lines swapped, as an American card's are when it's
  copied as it is.
- 9 are damaged copies that start nowhere, one of them a `.zip` with the
  wrong name.
- Seven files are SuperGrafx games, *Darius Plus* among them, which plays
  on both.
