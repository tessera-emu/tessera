# Genesis and Mega Drive

The Sega Genesis, the Mega Drive outside North America, Phase 6's fourth
system with the Super Nintendo. There is no core yet: its games are found,
named and shown in the library, and starting one says it can't be played
yet. The core follows [the plan](plan.md), whose step 0 this is.

| | |
|---|---|
| **Status** | In progress (2026-12-28): step 0 of [the plan](plan.md), the groundwork. Not playable |
| **Code** | `systems/megadrive`; the processors will be `crates/cpu/src/m68k.rs` and `z80.rs` |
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
- The app knows the six-button pad, the boot ROM by name and size, and
  both frame rates (59.92 and 49.70).

## Known gaps

Everything else: no game plays. A 32X game in a Genesis folder isn't
taken for a Genesis one, and isn't shown.

## The library it was read against

A collection of 1,177 files, read with
`cargo run --release -p tessera-loader --example megadrive_library -- <folder>`
(2026-12-28). 1,141 are Genesis games; 34 are 32X games; 2 aren't known
(a bad copy, and an unlicensed cartridge that starts like nothing else).

| | Games |
|---|---|
| Named `.bin` inside its archive, or loose | 1,090 |
| Named `.md` | 51 |
| Up to 512 KB | 374 |
| Up to 1 MB | 376 |
| Up to 2 MB | 310 |
| Up to 4 MB | 80 |
| Over 4 MB | 1 |
| For the Americas alone | 430 |
| For every region | 449 |
| For Europe alone | 87 |
| For Japan alone | 18 |
| For two regions | 100 |
| With no region the header gives | 57 |
| Battery memory, by the header | 137 |
| Serial memory, by the list | 25 |
| Of those, called battery memory by the header | 12 |
| Checksum right | 759 |
| Checksum wrong | 382 |
| Without Sega's name | 14 |
| Naming a six-button pad | 93 |
| Naming a tap | 53 |
| Naming a mouse | 18 |
| Naming a light gun | 5 |
| With no title in plain letters | 36 |

What it says for the plan:

- Nearly every file is a `.bin`, so telling one from a disc's track had to
  come first.
- A third of the checksums are wrong: the collection has patched and
  altered copies, and games shipped with wrong ones. A checksum can warn;
  it can't refuse a game.
- The header misses the serial memory of half the games that have it, and
  57 games give no region: both need the list and a setting.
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
