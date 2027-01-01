# NES and Famicom

How NES, Famicom and Famicom Disk System games play in Tessera: features,
accuracy and useful settings.

| | |
|---|---|
| **Plays** | NES and Famicom games from the USA, Japan and Europe, and Famicom Disk System disks |
| **Files** | `.nes`, and disks as `.fds` or `.qd`, zipped (`.zip`, `.7z`) or not |
| **BIOS** | Not needed for cartridges; [disks need the Disk System's](#famicom-disk-system) |
| **Players** | Two, or four with an adapter |
| **Games checked** | [1,391 cartridge games and 198 disks start](#accuracy); no list of games played through yet |
| **Accuracy tests** | [All 147 of AccuracyCoin's pass](#accuracy) |

## Features

- **Nearly every cartridge:** Nintendo's own chips, Konami's, Namco's,
  Sunsoft's and the rest, with the extra sound some Famicom games have, and
  the unlicensed and homebrew boards other emulators play.
- **The Famicom Disk System:** games save to their disks, and Tessera turns the
  disk when a game asks for the other side.
- **American, European and Dendy consoles,** each at its own speed.
- **The picture's real shape:** as wide as a TV showed it, not squeezed into
  square pixels.
- **The Zapper, Arkanoid's paddle and the Power Pad,** with a mouse, a finger,
  a stick or keys: [how](controls.md#light-gun-and-paddle).
- **Four players,** with the Four Score or the Famicom's adapter.
- **Saves that move:** battery saves move to and from RetroArch without
  converting.
- **Nintendo's VS. System** arcade games.
- The features every system has: save states, rewind, fast-forward, shaders and
  [more](getting-started.md).

## Accuracy

Emulator developers share test programs that check small details of the
hardware, which are hard to see in a game: which cycle an interrupt arrives on,
or what a register reads back a moment too early. Tessera's results, last run on
2026-12-23:

| Tests | What they check | Result |
|---|---|---|
| nestest | The processor, against a log from a real console | All 8,991 instructions match |
| AccuracyCoin | The processor, picture and sound chips, and how they meet | 147 of 147 |
| The community's collection | Timing, sprites, sound, and the cartridges' chips | 176 of 180 |

Of the four that fail, three test a rare version of one cartridge chip, which a
game's file can't ask for. The fourth expects the colors that one particular
console showed when it was switched on. The [full
results](../systems/nes/test-roms.md) say how to run them yourself.

Passing these tests doesn't mean every game is perfect. Every game in a library
of 1,391 was started and run for 15 seconds or more, and all 198 Disk System
disks in it start; there's no list of games played through yet.

## Famicom Disk System

Disks need the BIOS from the Disk System's RAM adapter. Put it in the [BIOS
folder](files.md) as `disksys.rom` ([other
names](../systems/nes/README.md#firmware) work too). Settings › BIOS files says
whether it was found. Cartridge games need nothing.

A disk has two sides, and some games come on two disks. When a game says
"Please set side B", Tessera turns the disk for it. If a game waits at that
screen, press the button it asks for; if it still waits, open the pause menu
and change **Disc**. To turn disks yourself every time, switch off **Turn
disks automatically** in Settings › Systems › NES.

A game saves to its disk, and Tessera keeps the changed disk as the game's
save. Your disk file is never written to.

## Useful settings

In Settings › Systems › NES, for every game or for one:

- **Region:** the console the game runs on. Older files of European games
  often don't say they're European, and run too fast until this is PAL.
- **Controllers:** what's plugged in. Choose the light gun, the paddle, four
  controllers or the Power Pad for a game whose file is too old to say.
- **Sprite limit:** off stops the flicker the console had when more than
  eight sprites shared a line.
- **Crop overscan** and **Crop sides:** hide the edges a TV cut off, where
  some games leave stray scenery.

The picture's shape is in Settings › Video › Aspect ratio.
[All of them](../systems/nes/README.md#options).

## Not there yet

- Cheats: Game Genie codes aren't taken yet.
- The Disk System's sound, and many cartridges', haven't been checked by ear
  against a console.
- Saves on a disk from another emulator.
- The Datach's barcode reader, the Famicom's keyboard and a few rarer
  controllers.
- [The rest](../systems/nes/README.md#known-gaps).
