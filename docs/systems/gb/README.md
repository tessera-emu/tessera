# Game Boy

The original Game Boy, the Game Boy Color and the Super Game Boy, in one core.
It's Tessera's first system, and the example for the ones after it.

| | |
|---|---|
| **Status** | Playable, with every licensed cartridge type and the standard accuracy tests passing |
| **Code** | `systems/gb`, with the CPU in `crates/cpu/src/sm83.rs` |
| **Machines** | Game Boy (DMG), Game Boy Color (CGB), Super Game Boy 2 |
| **Games** | `.gb`, `.gbc` and `.sgb`, zipped or not, in the ES-DE folders `gb` and `gbc` |
| **Firmware** | Optional; the files are below |
| **Players** | One, or two with a link cable on one device |

For players: [Game Boy](../../guide/game-boy.md).
Also here: [test ROMs](test-roms.md), [saves](saves.md),
[compatibility](compatibility.md).

## What works

- Games for all three machines, in color where they have it, with sound.
- Every cartridge type Nintendo licensed, and Wisdom Tree's: clocks, rumble,
  tilt and the Game Boy Camera (which takes a still picture) included.
- Battery saves that move to and from other emulators.
- Super Game Boy colors and borders, without emulating a Super Nintendo.
- Game Genie and GameShark codes.
- Two linked Game Boys side by side, each with their own game and save.

## Known gaps

- **Infrared:** games see no light, so features that use it find nobody.
- **Link cable:** only between two games in one Tessera, not over a network.
  There's no Game Boy Printer. A Pokémon trade hasn't been tried yet.
- **Cartridges without a known type** run as MBC5.

## Options

In Settings › Systems › Game Boy, for every game or for one.

| Option | Key | What it does |
|---|---|---|
| Screen palette | `palette` | The four shades' colors in original games. Green by default |
| Custom palette | `palette_colors` | The Custom palette's four colors, lightest first, set in `settings.toml` |
| Color correction | `color_correction` | The softer colors of the Color's own screen. On by default |
| Startup animation | `boot_rom` | Runs the boot ROM first, if it's installed. On by default |
| Hardware | `model` | Which machine runs the game. Automatic by default: Color games on a Color, the rest on the original. Changing it restarts the game |
| Super Game Boy border | `sgb_border` | Shows the border a game draws there. On by default |

## Firmware

All optional, in a `bios` folder (see
[Files and folders](../../guide/files.md#game-and-firmware-folders)).

| File | Other names | What it adds |
|---|---|---|
| `dmg_boot.bin` | `gb_bios.bin`, `dmg0_boot.bin`, `dmg_rom.bin` | The startup logo before original games |
| `cgb_boot.bin` | `gbc_bios.bin`, `cgb_bios.bin`, `cgb_rom.bin` | The logo before Color games, and the colors a Color picks for original ones (the Game Boy Color palette) |
| `sgb2_boot.bin` | `sgb2.boot.rom`, `sgb2_bios.bin` | The logo on a Super Game Boy |

`camera.png` in the same folder is the picture the Game Boy Camera takes, any
size. Without it there's a built-in one.

## How it's built

| Part | File in `systems/gb/src` |
|---|---|
| The `System`, options and models | `lib.rs` |
| Memory map, DMA, serial port | `memory.rs` |
| Picture | `ppu.rs`, and mode 3 dot by dot in `ppu/fifo.rs` |
| Sound | `apu.rs` |
| Timer | `timer.rs` |
| Cartridges | `cartridge/` |
| Super Game Boy | `sgb.rs` |
| Two linked machines | `link.rs` |
| Cheat codes | `cheats.rs` |
| RetroArch's save formats | `retroarch.rs` |

- **Timing:** the CPU's memory accesses each happen on their own M-cycle.
- **The picture catches up:** the pixel pipeline runs only when the CPU writes
  a register it reads, or when mode 3 could end. That's what keeps dot-by-dot
  drawing fast enough.
- **Sound is stepped from one event to the next,** not every cycle, and each
  sample is the exact average over its time.
- **Starting without a boot ROM** leaves the machine as the real one would, to
  the dot of the frame.
- **A linked pair** takes turns an instruction at a time, the one behind going
  first, so two machines are as repeatable as one.

## Sources

- **Hardware:** [Pan Docs](https://gbdev.io/pandocs/), and the test suites in
  [test ROMs](test-roms.md#running-them).
- **Ported in part, with credit in the files:**
  [SameBoy](https://github.com/LIJI32/SameBoy) (MIT) and
  [DocBoy](https://github.com/Docheinstein/docboy) (MIT) for the pixel
  pipeline; [mGBA](https://github.com/mgba-emu/mgba) (MPL-2.0) for TAMA5 and
  MBC7's EEPROM.
