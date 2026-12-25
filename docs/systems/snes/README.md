# Super Nintendo

The Super Nintendo and Super Famicom, Phase 6's fourth system. It can't play
games yet: the loader and the library know its games, and the core follows
[the plan](plan.md).

| | |
|---|---|
| **Status** | Not playable. Games show in the library with their titles, and starting one says they can't be played yet (2026-12-25) |
| **Code** | `systems/snes`; the processors will be in `crates/cpu` |
| **Machines** | Super Nintendo and Super Famicom, 60 Hz and 50 Hz |
| **Games** | `.sfc`, `.smc`, `.swc` and `.fig` in the ES-DE folder `snes` or `sfc`; in a `.zip` or `.7z` or not |
| **Firmware** | None for most games. A game with a DSP, Seta or CX4 chip will need the chip's file: `dsp1.rom` to `dsp4.rom`, `dsp1b.rom`, `st010.rom`, `st011.rom`, `st018.rom`, `cx4.rom` |
| **Players** | Two; five with the multitap, in the plan |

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

The header doesn't say which DSP or which Seta chip a game has, and a
copier's program can have nonsense where the chip is named: both are for
step 6 of the plan.

## Gaps

Everything else: the processors, memory, picture, sound, saves and the
chips. [The plan](plan.md) has them in order.

## Tests

`tools/fetch-snes-test-roms.sh` fetches the test ROMs into `test-roms/snes`,
each archive pinned by commit or release and by SHA-256. Nothing runs them
yet.
