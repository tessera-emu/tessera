# Super Nintendo

The Super Nintendo and Super Famicom, Phase 6's fourth system. Games with no
chip in the cartridge play in the app, save and have sound; the cartridge
chips are still to come, and the core follows [the plan](plan.md).

| | |
|---|---|
| **Status** | The core runs the games with no chip: [compatibility](compatibility.md) has what a library of them did and how they compare with bsnes (2026-12-25). Played in the app on a handheld, at 2.4 to 3.6 ms a frame; a game with a chip says it can't be played yet |
| **Code** | `systems/snes`; the processors are `crates/cpu/src/wdc65816.rs` and `spc700.rs` |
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
- The core: both processors by the cycle, memory with its speeds, NMI, the
  H/V timer, DMA and HDMA at the clock ticks bsnes has them, the picture
  drawn dot by dot with tiles and sprites fetched when the chip fetches
  them, and the sound chip by the sample.
- Saves: battery-backed memory, kept and given back as other emulators'
  `.srm`: [saves](saves.md).
- Settings: the region (by the game's header, or NTSC or PAL chosen), and
  cropping the 15 extra lines of the few games that draw 239.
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

The header doesn't say which DSP or which Seta chip a game has, and a
copier's program can have nonsense where the chip is named: both are for
step 6 of the plan.

## Gaps

- The app has had one game played in it, on a handheld; nothing on a
  desktop yet.
- Games with a chip in the cartridge (Super FX, SA-1, the DSPs and the
  rest): step 6. The loader turns them away by name.
- The multitap, the mouse and the light guns: step 7.
- What still differs from bsnes is listed in
  [compatibility](compatibility.md#what-still-differs).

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
