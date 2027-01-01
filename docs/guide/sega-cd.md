# Sega CD and Mega-CD

How Sega CD and Mega-CD games play in Tessera, and useful settings. This system
is new. Close to 200 discs have run for a minute and a half each with no
problems found, but none has been played to the end, so some may have problems.
The disc's music may also be louder or quieter than on a real console.

| | |
|---|---|
| **Plays** | Sega CD and Mega-CD discs, from the Americas, Japan and Europe |
| **Files** | `.chd`, `.cue` with its `.bin`, and `.m3u` for a game's discs, not zipped |
| **BIOS** | **Needed**, one for each region: see [below](#bios) |
| **Players** | Two, or more with a tap, as on the Genesis |

## Features

- **Music from the disc,** the console's own sound and the drive's sampled
  sound together.
- **Turned and scaled pictures,** as *Sonic CD*'s special stages have.
- **Video from the disc.**
- **Saves** in the console's memory and on a memory cartridge, a set for
  each game.
- **Games on several discs** as one game in the library.
- **All three regions,** chosen by the disc or by you.
- **The Genesis's controllers:** six buttons, the mouse and the light guns.
- **The BIOS by itself,** to look at its page for saves.
- **Music CDs** in the library open the BIOS's CD player, with the BIOS for
  the Americas unless you choose another region.
- **Cartridges that play music from a disc:** see
  [Genesis](genesis.md#music-from-a-disc).
- The features every system has: save states, rewind, fast-forward, shaders and
  [more](getting-started.md).

Discs load as slowly as on the console, because music and video depend on the
drive's speed.

## BIOS

A game starts only on a console of its own region, and each region's console has
its own BIOS. Put the ones for your games in the [BIOS folder](files.md), under
any name. Tessera recognizes them by their contents.

| Region | File, as RetroArch names it |
|---|---|
| Americas | `bios_CD_U.bin` |
| Europe | `bios_CD_E.bin` |
| Japan | `bios_CD_J.bin` |

Settings › BIOS files says which are found. Pressing A on one that is starts
the console with no disc.

## Saves

The console holds 8 KB for every game's saves together, which a few games fill.
Here each game has the console's memory to itself, kept as the game's save file.
It also has a memory cartridge of its own, Sega's Backup RAM Cart, with sixteen
times the room: games and the BIOS offer it as they would on a console. To
remove it, turn off **Memory cartridge** in the settings.

The console's memory moves [to and from RetroArch](saves.md)'s PicoDrive core.
For Genesis Plus GX, copy its `.brm` file to `saves/segacd` in your Tessera
folder, and give it the game's name with `.sav` at the end. Its memory cartridge
is larger than Sega's, and doesn't load.

## Games on several discs

Keep a game's discs in one folder, with the same name except for `(Disc 1)`,
`(Disc 2)`, or list them in an `.m3u`. The library shows them as one game. When
it asks for the next disc, open the pause menu and change **Disc**.

## Settings

In Settings › Systems › Sega CD, for every game or for one.

- **Region:** Auto goes by the disc. Another region's console needs that
  region's BIOS, and most games refuse to start on it.
- **Controllers** and **Sound:** as on the [Genesis](genesis.md). *Mad Dog
  McCree* has [steps of its own](#mad-dog-mccree).
- **Memory cartridge:** in the slot unless you turn it off.

### Mad Dog McCree

This game needs the Menacer. Set **Controllers** to Menacer, and reset the game
if it's running. Its menus work only with the D-pad and Start, not with the
trigger. Press Start for the menu, and Start again to play.

The gun works without calibration. If you want to calibrate it, choose Options,
then Calibrate, aim at the target with a tap or the right stick, and press the
left button, which is the Genesis's A. *Mad Dog II* doesn't need it either. If
you do calibrate that one, shoot just above and to the left of the skull.

### Games for the mouse

Set **Controllers** to Mouse for *Dungeon Master II*, *Eye of the Beholder*,
*My Paint*, *Panic!*, *Rise of the Dragon* or *The Secret of Monkey Island*.
The controller still works as the first player's. In *My Paint* it doesn't
once the game has started: click to pass its title.

## What's missing

- The six games that need a [32X](32x.md) as well.
- Zipped discs, and `.cue` files whose music is `.mp3`, `.flac` or `.ogg`.
