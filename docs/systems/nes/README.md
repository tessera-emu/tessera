# NES

The Nintendo Entertainment System, NTSC. It began as an experiment to see how
much of Tessera is system-neutral, and became the second system of Phase 6.

| | |
|---|---|
| **Status** | In progress, 2026-12-22: plays the common boards |
| **Code** | `systems/nes`, with the CPU in `crates/cpu/src/mos6502.rs` |
| **Machines** | NES and Famicom, NTSC timing only |
| **Games** | `.nes` (iNES and NES 2.0), zipped or not, in the ES-DE folder `nes` (or `famicom`) |
| **Firmware** | None |
| **Players** | Two |

Also here: [test ROMs](test-roms.md), [saves](saves.md). What the
experiment found about shared code is in
[the NES experiment](../../research/nes-experiment.md).

## What works

- The 6502 with its unofficial opcodes, the PPU (background, sprites,
  scrolling, sprite 0 hit, NMI) and the APU's five channels.
- The common cartridge boards: NROM, MMC1, UxROM, CNROM, MMC3 with its scanline
  counter, MMC6, AxROM, MMC2 and MMC4, TxSROM, TQROM, Namco 108, and the
  one-chip boards from Color Dreams, Camerica, Bandai, Irem, Jaleco, Sunsoft,
  Taito and AVE.
- Interrupts on the cycle the console takes them, and sprite and sample DMA
  that stop the CPU.
- Battery saves, save states, rewind, and the Reset button (the pause
  menu's Reset keeps RAM, as the console's does).
- Freeware games play from the library on desktop and Android, at full speed
  on a handheld.

## Known gaps

- **Boards:** none with a sound chip of its own (MMC5, VRC6 and VRC7, Namco
  163, Sunsoft FME-7), nor VRC2 and VRC4, Bandai's FCG, Sunsoft-3 and 4 and
  the rarer ones.
- **PAL:** PAL games run at NTSC speed.
- **Light gun and paddles:** not emulated.
- **Famicom Disk System:** not emulated.
- **Timing:** a sample byte fetched during sprite DMA is a cycle or two off, and
  sprites are found all at once instead of over 192 dots ([test ROMs](test-roms.md)).
- **Aspect:** the NES's pixels are 8:7, but Video › Aspect correction is off
  by default, so pictures are a little narrow until it's turned on.

## Options

In Settings › Systems › NES, for every game or for one.

| Option | Key | What it does |
|---|---|---|
| Crop overscan | `crop_overscan` | Hides the top and bottom eight lines, which TVs cut off: 256×224. Off by default |
| Sprite limit | `sprite_limit` | At most eight sprites on a line, as the console does; off stops the flicker. On by default |

## Firmware

None: the NES has no BIOS.

## How it's built

- **Timing:** the 6502 makes one bus access per cycle, and each access steps
  the PPU three dots and the APU one cycle (`bus.rs`), two of the dots before
  it. The interrupt lines are sampled at the end of each cycle, and the 6502
  goes by what they were in an instruction's cycle before the last. So there's no
  scheduler; a frame runs until the PPU enters vblank.
- **Picture:** the PPU draws a 256×240 frame in the 2C02's palette
  (`palette.rs`); cropping copies out the middle 224 lines.
- **Cartridges:** `cartridge.rs` reads iNES and NES 2.0 headers. The boards are
  in `board.rs`: each fills in a table of where its banks point, and the
  cartridge reads through that. MMC3 watches the PPU's address bus, as the
  chip does, so it counts lines right whatever a game does with its sprites. The library hashes games without the 16-byte header, as
  No-Intro does.
- **Save states** leave the picture out, which keeps them (and so rewind) small.

## Sources

- [NESdev Wiki](https://www.nesdev.org/wiki/): the CPU, PPU, APU and
  boards.
- [christopherpow/nes-test-roms](https://github.com/christopherpow/nes-test-roms):
  nestest and Blargg's ROMs ([test ROMs](test-roms.md)).
