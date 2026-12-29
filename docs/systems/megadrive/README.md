# Genesis and Mega Drive

The Sega Genesis, the Mega Drive outside North America, Phase 6's fourth
system with the Super Nintendo. The core is being written: games are found, named and shown in the
library, and they start, draw and play their music, without their saves
yet. It follows [the plan](plan.md), and is four steps in.

| | |
|---|---|
| **Status** | In progress (2026-12-28): steps 0 to 3 of [the plan](plan.md): both processors, the bus, the picture and sound. Games start and play, without their saves |
| **Code** | `systems/megadrive`; the processors are `crates/cpu/src/m68k.rs` and `z80.rs` |
| **Machines** | Genesis and Mega Drive, 60 Hz and 50 Hz |
| **Games** | `.md`, `.gen`, `.smd` and `.bin` in the ES-DE folder `genesis`, `megadrive` or `megadrivejp`; in a `.zip` or `.7z` or not |
| **Firmware** | None needed. The boot ROM of later consoles is optional |
| **Players** | Two; more with a tap, in the plan's step 7 |

## What works

- A game's header is read: the title, the product code, the regions it's
  for, the memory beside its ROM, the devices it names, and whether its
  checksum is right (`systems/megadrive/src/header.rs`).
- A copier's `.smd` file is put back in order, and hashed that way, so it
  matches the same game in a DAT file.
- A `.bin` is a Genesis game by what it holds, since a disc's track has
  that name too: Sega's name where the boot ROM looks for it, or a start
  a 68000 could take, for the games sold before consoles looked. The
  library takes one only in the system's own folders, loose or in an
  archive.
- The games that save to a serial memory are listed, with each one's
  wiring (`systems/megadrive/src/boards.rs`).
- Both processors, each passing its single-step tests with every bus
  cycle checked: the 68000 on 1,000,060 cases (10,692 of them where the
  tests are wrong, checked against what the chip does) and the Z80 on
  1,604,000.
- The bus and the video chip, timed to the chip's slots. Nemesis's
  test of its ports passes 122 of 122 and his sprite masking test 9 of
  9; [the results](test-roms.md) have the rest.
- Both sound chips: the FM chip is Nuked-OPN2, ported and giving the
  same output as the original on 134 million steps of each model.
- The app knows the six-button pad, the boot ROM by name and size, and
  both frame rates (59.92 and 49.70).

## Known gaps

Everything else: no game plays. A 32X game in a Genesis folder isn't
taken for a Genesis one, and isn't shown.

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

None yet.

## Firmware

| File | Needed? | What it adds |
|---|---|---|
| `bios_MD.bin` (or `tmss.md`, `tmss.bin`, `GEN_boot.md`), 2 KB | Optional | The license screen later consoles showed before a game. Not used yet |

## How it's built

So far `systems/megadrive` is the header reader, the list of cartridges
with a serial memory, and the constants the app needs: the buttons, the
boot ROM, the clocks. The loader's part is in `crates/loader/src/lib.rs`
(`SystemKind::Megadrive`, and `SystemKind::of` for a `.bin`).

The tests come with `tools/fetch-megadrive-test-roms.sh`, into
`test-roms/megadrive/`: the single-step tests for the 68000 (125 files)
and the Z80 (1,604), about 1.5 GB unpacked.

## Sources

- The header: Sega's Genesis Software Manual, and
  [Plutiedev](https://plutiedev.com/rom-header)
- The serial memories: [BlastEm](https://www.retrodev.com/blastem/)'s
  `rom.db` (GPL-3.0-or-later), set out as a table
- The tests: SingleStepTests'
  [680x0](https://github.com/SingleStepTests/680x0) (no license stated)
  and [z80](https://github.com/SingleStepTests/z80) (MIT)
