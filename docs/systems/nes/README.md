# NES

The Nintendo Entertainment System and Famicom. It began as an experiment to see how
much of Tessera is system-neutral, and became the second system of Phase 6.

| | |
|---|---|
| **Status** | Playable since 0.2.0 (2026-12-24): loads every game in the test library, NTSC and PAL, and passes all of AccuracyCoin |
| **Code** | `systems/nes`, with the CPU in `crates/cpu/src/mos6502.rs` |
| **Machines** | NES and Famicom, NTSC and PAL, the Dendy, and the Famicom Disk System |
| **Games** | `.nes` (iNES and NES 2.0) in the ES-DE folder `nes` (or `famicom`); disks as `.fds` or `.qd` in `fds`; in a `.zip` or `.7z` or not |
| **Firmware** | None for cartridges; disks need [the Disk System's BIOS](#firmware) |
| **Players** | Two, or four with an adapter |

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
- The boards with more to them: MMC5 (split screen, a palette per tile), Konami's
  VRC2, 3, 4, 6 and 7, Namco's 163, 175 and 340, Sunsoft-3, Sunsoft-4 and FME-7,
  Bandai's FCG with its serial memories, Jaleco's SS 88006, Taito's TC0690,
  X1-005 and X1-017, Irem's G-101 and H3001, and a few one-game boards.
- The rest a library runs into: Tengen's RAMBO-1, the flash boards of
  Retro-Bit's and Pixel Heart's reissues (268, and 446 as an H3001), Konami's
  VRC5 with its kanji ROM, Front Fareast's copiers (6 and 17), and bootlegs'
  15, 120, 193, 224, 244 and 250.
- The Famicom Disk System: `.fds` and `.qd` disks, with their timer, drive and
  sound channel, which is heard through the RAM adapter's low-pass filter.
  Games write to the disk, and it's kept as a save. The side a game asks for
  goes in by itself, so "Please set side B" passes without a press; the Disc
  menu turns the disk or changes it too. It needs [its BIOS](#firmware).
- Homebrew's Action 53 (28), NROM-368 (0 with 48 KiB of ROM, or 474), UNROM 512
  (30) and GTROM (111), which save in their own ROM, and 29, 31 and 218.
- Every iNES mapper number that Mesen, FCEUmm, FCEUX and Nestopia all have:
  the bootleg MMC3s, collections of games, and unlicensed boards by J.Y.
  Company, Sachen, Waixing, TXC, Kaiser and others.
- The VS. System (99), Nintendo's arcade machine. Select drops a coin and Start
  is the player's start button. Its switches are all off.
- Their sound: VRC6, VRC7's FM, MMC5, Namco 163 and Sunsoft 5B, mixed with the
  console's.
- PAL and Dendy timing, picked by the game's header or by hand.
- Interrupts on the cycle the console takes them, and sprite and sample DMA
  that stop the CPU, with their quirks when they meet.
- The hardware's oddities that tests look for: the sprite search with its
  overflow bug, registers that take hold a few dots late, sprite memory going
  bad when drawing starts at the wrong time. All 147 of AccuracyCoin's tests
  pass ([test ROMs](test-roms.md)).
- Four players, with the NES's Four Score or the Famicom's adapter, each past
  the first with a controller from the pause menu's Player rows.
- The Zapper, Arkanoid's paddle (the NES's and the Famicom's) and the Oeka Kids
  tablet, with the mouse, a finger or a stick
  ([controls](../../guide/controls.md#light-gun-and-paddle)).
- The Power Pad and the Famicom's Family Trainer mat, both sides, with keys or
  by touch ([controls](../../guide/controls.md#power-pad)).
- Battery saves, save states, rewind, and the Reset button (the pause
  menu's Reset keeps RAM, as the console's does).
- Freeware games play from the library on desktop and Android, at full speed
  on a handheld.

## Known gaps

- **Boards:** 446 is only an H3001; its other forms aren't in the test
  library. Most of the unlicensed boards and collections were checked only
  against other emulators' code, not with games
  ([how](test-roms.md#boards-with-no-games-to-test)). MMC3 clones by Acclaim count lines as Nintendo's chip does.
  Most games changed to run on a copier start, but Famicom Jump II, Dragon
  Ball: Dai Maou Fukkatsu and a few others don't. The originals do.
- **VS. System:** games for two consoles in one cabinet don't start, and the
  switches (price, difficulty) can't be set. Old headers don't say which colors
  a game was made for, so those get Super Mario Bros.'s; NES 2.0 headers do.
- **Extras in cartridges:** the Datach's barcode reader, Karaoke Studio's
  microphone and Jaleco's speech chips aren't emulated, nor the 5B's noise and
  envelope, which its one game doesn't use.
- **Sound levels:** how loud a cartridge's sound is next to the console's
  follows measurements of a Famicom, which differ a little from one console
  to the next. Namco 163 boards differ more, and old headers don't say which
  a game has, so those get a middling level.
- **Light gun:** one Zapper, in the second port. Tried with Duck Hunt; the
  other gun games are known only to start with it plugged in.
- **Other controllers:** keyboards, Party Tap, pachinko and
  mahjong controllers and R.O.B. aren't emulated.
- **Collections:** Kid Dracula from the Castlevania Anniversary Collection
  shows a gray screen without the save file the collection ships beside it;
  that file isn't looked for.
- **Famicom Disk System:** a disk's save is Tessera's own
  ([the save file](saves.md#disks)); other emulators' aren't read. A `.qd`
  file's checksums are kept but a wrong one isn't reported to the game. A
  few games wait for a button at their own "set side B" screen, and the
  second disk of a two-disk story won't start by itself, as on the console.

## Picture shape

The NES's pixels weren't square on a TV: 8:7 for NTSC, and about 1.39:1 for
PAL and the Dendy. Games show that way by default. Settings › Video › Aspect
ratio has 4:3, which makes the whole picture an old TV's shape, and Square.

## Options

In Settings › Systems › NES, for every game or for one.

| Option | Key | What it does |
|---|---|---|
| Region | `region` | The console the game runs on: Auto (by the game's header), NTSC, PAL or Dendy. Old headers often don't say PAL, and those games run too fast until it's set |
| Crop overscan | `crop_overscan` | Hides the top and bottom eight lines, which TVs cut off: 256×224. Off by default |
| Crop sides | `crop_sides` | Hides the left and right eight columns. Many games that scroll sideways leave a strip of the wrong scenery there: Super Mario Bros. 3 has one screen's width of scenery in memory, so up to four columns at the right edge show the left edge's until it redraws them, on the console too. Off by default |
| Sprite limit | `sprite_limit` | At most eight sprites on a line, as the console does; off stops the flicker. On by default |
| Turn disks automatically | `disk_sides` | Famicom Disk System: the side a game asks for goes in by itself. Off, sides are turned from the Disc menu. On by default |
| Controllers | `controllers` | What's plugged in: Auto (by the game's header), two controllers, four (the Four Score, or a Famicom's adapter), a light gun, a paddle or the Power Pad. Only NES 2.0 headers say, as No-Intro's files have |

## Firmware

None for cartridges: the NES has no BIOS.

The Famicom Disk System needs the BIOS in its RAM adapter, 8 KiB, which starts
every disk. It's looked for in the [BIOS folders](../../guide/files.md) under
these names:

| File | What |
|---|---|
| `disksys.rom`, `fdsbios.nes`, `fdsbios.bin`, `FDS_disksys.rom` | The RAM adapter's BIOS |
| `FDS_disksys-twinfc.rom`, `disksys-twinfc.rom` | The Twin Famicom's, which starts disks the same |

## How it's built

- **Timing:** the 6502 makes one bus access per cycle, and each access is worth
  three PPU dots and one APU cycle (`bus.rs`), two of the dots before it. PAL's
  PPU runs 3.2 dots a cycle, so every fifth has a fourth. The interrupt lines
  are sampled at the end of each cycle, and the 6502 goes by what they were in
  an instruction's cycle before the last. A frame runs until the PPU enters
  vblank.
- **Catching up:** the PPU and APU run late, many dots or cycles at a time, and
  nothing can tell. They catch up before the game touches them or changes the
  cartridge's banks, and each says how long it can be left (`quiet_dots`,
  `quiet_until`) before it could raise an interrupt, or the APU want a sample
  byte. A board that asks for interrupts by the PPU's reads (MMC3, MMC5) says so
  too. A cartridge with sound of its own says how long its level holds
  (`sound_steady`), and the APU mixes that many cycles at once.
- **Disks:** the Disk System is a board (`board/fds.rs`) with the BIOS as its
  ROM and 32 KiB of RAM. A side is kept as the head finds it, with the gaps,
  start marks and checksums a `.fds` file leaves out (a `.qd` has the
  checksums), and goes by a byte every 149 cycles. Save states hold only what
  differs from the file. Sides turn themselves as in Mesen: a game waiting for
  another side reads the drive's status over and over, so the disk comes out
  and one goes in a moment later, and which side is settled when the BIOS
  checks the disk's label against what the game asked for (its routine at
  0xE445). Where several sides fit, the one after the side that came out is
  tried. The sound goes through a one-pole low-pass at about 2 kHz.
- **Picture:** the PPU draws a 256×240 frame in the 2C02's palette
  (`palette.rs`); cropping copies out the part that shows. It does a tile's
  eight dots in one go where it has them all to do (`Ppu::run`), a line's
  sprite search too, and otherwise goes dot by dot (`Ppu::tick`). The two have
  to match exactly, and unit tests compare them.
- **Cartridges:** `cartridge.rs` reads iNES and NES 2.0 headers. The boards are
  in `board.rs` and `board/`: each fills in a table of where its banks point,
  nametables included, and the cartridge reads through that. The larger chips
  are a trait (`board/chip.rs`), with calls for the few that count CPU cycles,
  make sound, or answer the PPU's reads themselves (MMC5). MMC3 watches the PPU's address bus, as the
  chip does, so it counts lines right whatever a game does with its sprites. The library hashes games without the 16-byte header, as
  No-Intro does.
- **Light gun:** it sees light when something bright within three pixels of
  where it points was drawn in the last 20 lines (`Ppu::lit`), as Mesen has
  it. The paddle and the tablet go by the same aim. The app gives the first player's input an aim and a trigger
  (`InputState::gun`), for any system that says it has one
  (`System::light_gun`).
- **Save states** leave the picture out, which keeps them (and so rewind) small.

## Sources

- [NESdev Wiki](https://www.nesdev.org/wiki/): the CPU, PPU, APU and
  boards.
- [Mesen](https://github.com/SourMesen/Mesen2) (GPL-3.0): the larger boards,
  their sound, and PAL's figures; the Disk System's drive and sound channel.
- [FCEUmm](https://github.com/libretro/libretro-fceumm) and
  [FCEUX](https://github.com/TASVideos/fceux) (GPL-2.0 or later): boards 446, 268
  and J.Y. Company's, and VRC5's kanji table.
- [emu2413](https://github.com/digital-sound-antiques/emu2413) (MIT): how
  VRC7's envelopes and rounding work.
- [christopherpow/nes-test-roms](https://github.com/christopherpow/nes-test-roms):
  nestest and Blargg's ROMs ([test ROMs](test-roms.md)).
- [AccuracyCoin](https://github.com/100thCoin/AccuracyCoin) (MIT): its tests, and
  what its source says of the hardware they check.
