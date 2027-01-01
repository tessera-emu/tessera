# Genesis and Mega Drive

How Genesis and Mega Drive games play in Tessera, and useful settings. This
system is new. Over 1,100 games have been [started and
checked](../systems/megadrive/compatibility.md), but few have been played for
long, so some may have problems.

| | |
|---|---|
| **Plays** | Genesis and Mega Drive cartridges, from the Americas, Japan and Europe |
| **Files** | `.md`, `.gen`, `.smd` and `.bin`, zipped (`.zip`, `.7z`) or not. A `.bin` shows only from the system's own folder (`genesis` or `megadrive`), since a disc's track is called that too |
| **BIOS** | None needed |
| **Players** | Two, or up to five with an adapter |

## Features

- **Saves** in the same format as RetroArch's cores, for every kind of cartridge
  memory.
- **Controllers:** the six-button and three-button pads, the Sega tap and
  Electronic Arts' 4 Way Play, the mouse, and the Menacer and Justifier light
  guns, aimed with a mouse, a finger or the right stick. The Micro Machines
  cartridges with two extra ports work without any setup.
- **Both sounds:** the first console's, which is a little rough and quiet, and
  the later one's.
- **All three regions,** chosen by the game or by you.
- **Cheats:** Game Genie and Pro Action Replay codes.
- The features every system has: save states, rewind, fast-forward, shaders and
  [more](getting-started.md).

## Genesis or Mega Drive

Tessera says Genesis and Sega CD. For Mega Drive and Mega-CD, change
Settings › General › **Sega consoles**. Only the names change.

## Controllers

Tessera uses a six-button pad, or a three-button one for the few games that have
trouble with six. To use anything else, choose it in Settings › Systems ›
Genesis › **Controllers**, for every game or for one. Most games check only when
they start, so reset the game if it's already running:

| Setting | For |
|---|---|
| Sega tap | Five players, in games whose box names the Team Player |
| 4 Way Play | Four players, in Electronic Arts' games |
| Mouse | Games for the Mega Mouse. B is its left button, as a click or a tap is, and C its right. A computer's mouse belongs to the game until you pause (Esc). A stick held at the picture's edge keeps the game's pointer going |
| Menacer, Justifier | Light gun games. A click, a tap or A fires. Most games start by asking you to shoot a target, to line the gun up |

## Sonic & Knuckles

*Sonic & Knuckles* has a slot on top for another game. Choose the game on its
page: *Sonic the Hedgehog 3* makes *Sonic 3 & Knuckles*. Knuckles in *Sonic the
Hedgehog 2* needs a second file from the same cartridge, `sk2chip.bin`, in the
[BIOS folder](files.md). A file that already has both games joined plays as it
is.

## Music from a disc

A few homebrew games and hacks play their music from a disc in a Sega CD
attached to the console. Put the disc beside the game under the same name
(`Game.md` with `Game.cue` or `Game.chd`), and a [Sega CD BIOS](sega-cd.md#bios)
in your BIOS folder: Tessera then starts the game with the Sega CD attached.
Without the BIOS or the disc, the game plays without that music.

- A zipped game works; its disc can't be zipped. The game's file has to end
  in `.md`, `.gen` or `.smd` (or `.zip`, `.7z`), not `.bin`.
- The music has to be `.bin` or `.wav`, not `.mp3`, `.flac` or `.ogg`.
- Only what the cartridge saves itself is kept, not what a game saves in the
  Sega CD's memory.

## The boot ROM

Later consoles showed a license screen before each game. With their boot ROM
(`bios_MD.bin`) in the [BIOS folder](files.md), **Start with the boot ROM**
shows it. As on those consoles, a few of the earliest games then don't start.
