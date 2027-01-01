# Game Boy and Game Boy Color

How Game Boy and Game Boy Color games play in Tessera: features, accuracy and
useful settings.

| | |
|---|---|
| **Plays** | Game Boy, Game Boy Color and Super Game Boy games |
| **Files** | `.gb`, `.gbc`, `.sgb`, zipped (`.zip`, `.7z`) or not |
| **BIOS** | Not needed |
| **Players** | One, or two with a link cable |
| **Games checked** | [80, with no known issues](../systems/gb/compatibility.md) |
| **Accuracy tests** | [All 385 pass](#accuracy) |

## Features

- **Every cartridge Nintendo licensed:** clocks that keep time while you're
  away, rumble, tilt, and the Game Boy Camera, which takes a picture you
  choose.
- **Original games in color:** pick a palette, from the first Game Boy's green
  to your own four colors. With the Color's
  [startup file](../systems/gb/README.md#firmware), games get the colors it
  chose for them.
- **Super Game Boy** colors and borders.
- **Link cable:** two games side by side on one screen, each with its own
  player and save.
- **Saves that move:** to and from RetroArch, and they work in other emulators
  without converting.
- **Cheats:** Game Genie and GameShark codes.
- The features every system has: save states, rewind, fast-forward, shaders and
  [more](getting-started.md).

## Accuracy

Emulator developers share test programs that check small details of the
hardware, which are hard to see in a game: how long each instruction takes, or
which dot of a line changes color. Tessera passes every one it runs, last run on
2026-12-22:

| Tests | What they check | Passed |
|---|---|---|
| Blargg's | The processor, its timing, and the sound of both models | 58 of 58 |
| Mooneye | Timing throughout, and the cartridges' chips, on three models | 274 of 274 |
| Mealybug Tearoom | The picture changing while it's being drawn | 51 of 51 |
| dmg-acid2, cgb-acid2 | The picture, against a reference | 2 of 2 |

![dmg-acid2 drawn by Tessera, a smiling face that matches the reference in every pixel](../images/dmg-acid2.png)

A test that runs on several models counts once for each. Tests for models
Tessera doesn't emulate, such as the Game Boy Pocket, aren't run. Passing them
all doesn't mean every game is perfect, so there's also a list of [games
checked](../systems/gb/compatibility.md). The [full
results](../systems/gb/test-roms.md) say how to run them yourself.

## Useful settings

In Settings › Systems › Game Boy, for every game or for one:

- **Screen palette:** the colors of original games.
- **Color correction:** the softer colors of the Color's own screen. Off
  gives brighter ones.
- **Hardware:** which model runs the game. "Super Game Boy" shows the borders
  of games that have them.

[All of them](../systems/gb/README.md#options), and the optional
[startup files](../systems/gb/README.md#firmware) that add the logo and the
Color's palettes.

## Not there yet

- Linking to another device: the cable is between two games in one Tessera.
  Trading in Pokémon hasn't been tried yet.
- The Game Boy Printer, and the Color's infrared port.
