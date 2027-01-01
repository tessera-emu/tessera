# PlayStation

How games for the first PlayStation play in Tessera: features, accuracy and
setup.

| | |
|---|---|
| **Plays** | PlayStation games from the USA, Japan and Europe |
| **Files** | `.chd`, `.cue` with its `.bin`, `.pbp` and [others](../systems/psx/README.md), not zipped |
| **BIOS** | [Not needed](#bios) |
| **Players** | Two, or up to eight with the multitap |
| **Games checked** | [70, with no known issues](../systems/psx/compatibility.md) |
| **Accuracy tests** | [The processor's all pass, and 10 of 11 for the picture](#accuracy) |

## Features

- **Sharper 3D:** up to 9 times the console's resolution, enough for 4K.
- **Steady polygons (PGXP),** without the shaking and bending the console
  had.
- **Fast:** games are recompiled for your device's processor. A Retroid
  Pocket 5 plays at full speed at 4 times the resolution.
- **The DualShock,** with both sticks and rumble, and drawn on a touch
  screen.
- **A memory card for each game,** which moves to and from RetroArch.
- **Games on several discs** as one game in the library.
- **Up to eight players** with Sony's multitap.
- The features every system has: save states, rewind, fast-forward, cheats,
  shaders and [more](getting-started.md).

## Accuracy

Emulator developers share test programs that check small details of the
hardware, which are hard to see in a game. Tessera's results:

| Tests | What they check | Result |
|---|---|---|
| R3000A single-step | The processor: 1,000 cases for each of 55 instructions, against another emulator's results | 55,000 of 55,000 pass |
| ps1-tests, picture | Drawing, against pictures from a real console | 10 of 11 match in every pixel; `lines` is 64 pixels off |
| ps1-tests, timing | Memory, timers, and how fast it draws | Most match; a few are [slightly off](../systems/psx/test-roms.md#ps1-tests) |
| Starting a real BIOS | 17 versions of Sony's, and OpenBIOS | All start |

The first two were last run on 2026-12-22, the others on 2026-12-18 and
2026-12-19. The [full results](../systems/psx/test-roms.md) list every
difference, and how to run them yourself.

## BIOS

You don't need one. Tessera comes with
[OpenBIOS](https://github.com/pcsx-redux/nugget/tree/main/openbios), a free
replacement, and starts games on it. Two games are known not to run on it:
Azure Dreams and Wipeout (both USA).

With a BIOS from your own console, Tessera uses that instead, and shows Sony's
startup. Put it in the [BIOS folder](files.md) under one of [these
names](../systems/psx/README.md#firmware), such as `scph5501.bin` for the USA.
Settings › BIOS files says whether it was found.

## A sharper picture

At first, games look as they did on the console. In Settings › Systems ›
PlayStation:

1. **Resolution** draws 3D at up to 9 times the console's: 3× fills a 720p
   screen, 5× 1080p, 6× 1440p and 9× 4K. If a game slows down, choose less.
2. **Precise geometry (PGXP)** stops polygons shaking. In a few games a thin
   gap can show now and then; turn it off for a game that looks wrong.
3. **Dithering** off smooths the speckled colors.

The last two need a Resolution other than Software.

All three can be set for every game or for one. See [all the
options](../systems/psx/README.md#options).

## Analog sticks

The controller starts with its sticks off, as Sony's did, and many games turn
them on by themselves. If they do nothing, press Analog: 3 on a keyboard, or
Select and the left stick pressed in.

## Games on several discs

Keep a game's discs in one folder, with the same name except for `(Disc 1)`,
`(Disc 2)`. The library shows them as one game. When it asks for the next disc,
open the pause menu and change **Disc**.

## European games with copy protection

Some European games stop unless there's an `.sbi` file, which holds the copy
protection that disc images leave out. Put it next to the disc, with the same
name. More about [LibCrypt](../systems/psx/README.md#libcrypt).

## More than two players

Turn on **Multitap** in the PlayStation's settings, in port 1 for most
games, then give each player a controller in the pause menu.

## Not there yet

- Zipped discs, and `.cue` files whose music is `.mp3`, `.flac` or `.ogg`.
- Pressing a stick in (L3 and R3) on the on-screen gamepad.
- [The rest](../systems/psx/README.md#known-gaps).
