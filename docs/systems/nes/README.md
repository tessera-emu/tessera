# NES

The Nintendo Entertainment System, NTSC. A first core, built as an experiment
to see how much of Tessera is system-neutral: it plays NROM, MMC1, UxROM and
CNROM games, and stays on a draft branch (PR #48) until the NES's turn in
Phase 6.

| | |
|---|---|
| **Status** | Experiment, 2026-12-12: plays the boards below; not merged |
| **Code** | `systems/nes`, with the CPU in `crates/cpu/src/mos6502.rs` |
| **Machines** | NES and Famicom, NTSC timing only |
| **Games** | `.nes` (iNES and NES 2.0), zipped or not, in the ES-DE folder `nes` (or `famicom`) |
| **Firmware** | None |
| **Players** | One |

Also here: [test ROMs](test-roms.md), [saves](saves.md). What the
experiment found about shared code is in
[the NES experiment](../../research/nes-experiment.md).

## What works

- The 6502 with its unofficial opcodes, the PPU (background, sprites,
  scrolling, sprite 0 hit, NMI) and the APU's five channels.
- NROM, MMC1, UxROM and CNROM cartridges, about half of all NES games.
- Battery saves, save states, rewind, and the Reset button (the pause
  menu's Reset keeps RAM, as the console's does).
- Freeware games play from the library on desktop and Android, at full speed
  on a handheld.

## Known gaps

- **Boards:** no MMC3, which most later games use, nor any other board.
- **PAL:** PAL games run at NTSC speed.
- **Player 2:** not wired up.
- **Famicom Disk System:** not emulated.
- **Timing:** not cycle-exact. Interrupt polling, the vblank flag to the dot,
  DMC DMA and open-bus decay are simplified ([test ROMs](test-roms.md)).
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
  the PPU three dots and the APU one cycle (`bus.rs`). So there's no
  scheduler; a frame runs until the PPU enters vblank.
- **Picture:** the PPU draws a 256×240 frame in the 2C02's palette
  (`palette.rs`); cropping copies out the middle 224 lines.
- **Cartridges:** `cartridge.rs` reads iNES and NES 2.0 headers and holds
  the four boards. The library hashes games without the 16-byte header, as
  No-Intro does.
- **Save states** keep the framebuffer, which is most of their 260 KB.

## Sources

- [NESdev Wiki](https://www.nesdev.org/wiki/): the CPU, PPU, APU and
  boards.
- [christopherpow/nes-test-roms](https://github.com/christopherpow/nes-test-roms):
  nestest and Blargg's ROMs ([test ROMs](test-roms.md)).
