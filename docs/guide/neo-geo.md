# Neo Geo

How Neo Geo arcade, home and [CD](#neo-geo-cd) games play in Tessera, and useful
settings. This system is new. 119 cartridge games have been [started and
checked](../systems/neogeo/compatibility.md), but few have been played for long,
so some may have problems.

| | |
|---|---|
| **Plays** | MVS (arcade) and AES (home) cartridges, and Neo Geo CD discs |
| **Files** | `.zip`, as MAME names them (`mslug.zip`), and `.neo`. Not `.7z`. Discs as `.chd` or `.cue` |
| **BIOS** | [`neogeo.zip`](#bios) for cartridges, [`neocdz.zip` or `neocd.zip`](#neo-geo-cd) for discs: needed |
| **Players** | Two, or four in *Kizuna Encounter* |

## Features

- **The encrypted cartridges** of the later years, such as *Metal Slug 5* and
  *The King of Fighters 2003*.
- **The arcade or the home console,** whichever you choose, for every game.
- **Saves:** the arcade board's memory and a memory card, for each game.
- **Controllers:** pads, the mahjong panel, and the trackball and dials of the
  two games that have them.
- The features every system has: save states, rewind, fast-forward, shaders and
  [more](getting-started.md).

## BIOS

Put `neogeo.zip` in your BIOS folder. It has to be the whole archive that MAME
uses; don't unpack it. For the home console, add `aes.zip`. If your `neogeo.zip`
has a Universe BIOS in it, that works for both.

The **Region** setting picks the BIOS: Europe's and America's are in English,
and Japan's in Japanese. In some games it also changes what you see.

The screen stays black for about five seconds when a game starts, or ten the
first time, while the BIOS tests the memory as on a real machine. You can
fast-forward through it.

## Playing

| | Xbox pad | PlayStation pad |
|---|---|---|
| A | A | ✕ |
| B | B | ○ |
| C | X | □ |
| D | Y | △ |
| Coin (Select at home) | View | Create |
| Start | Menu | Options |

In the arcade, press **Coin** first, then Start. Or turn on **Free play** in
Settings › Systems › Neo Geo, and Start is enough.

| Setting | What it does |
|---|---|
| Console | **Arcade** takes coins. **Home** has an options menu and a set number of credits |
| Region | Which BIOS: see above |
| Controllers | What the players hold: see below |
| Hide the edges | Hides 8 columns on each side, which a TV hid and many games leave black |
| Free play | No coins |
| Operator's menu | Starts with the menu for the machine's owner: difficulty, lives, and what a coin buys. Turn it off again to play |

Each can be set for one game only, in the game's own settings.

## Controllers

A second player joins in Settings › Players.

- **Four players:** for *Kizuna Encounter*, choose **Four pads** in
  Controllers, with Console on Arcade. The title then says *4Way Battle
  Version*. Players one and three are on one side, two and four on the other,
  and each side chooses *Two player play*. It needs a later board's BIOS, which
  is in most copies of `neogeo.zip` (`sp-45.sp1` or `japan-j3.bin`), or the
  Universe BIOS 3.2 or later.
- **Mahjong:** the four mahjong games can be played with a pad. For the panel
  they had in the arcade, choose **Mahjong panel**: A to N on your keyboard are
  the tiles, P is Pon, U Chi, O Kan, R Reach and W Ron, 5 a coin and 1 Start.
  The pause menu's **Keyboard** shows it on the screen, for a finger or a
  controller. Most are in Japanese only, with Region on Japan.
- **The trackball and dials** of *The Irritating Maze* and *Pop 'n Bounce* work
  without any setup. Turn them with a mouse, a finger, a stick or the arrow
  keys. Neither game has been tried yet.

## Neo Geo CD

Put `neocdz.zip` or `neocd.zip` in your BIOS folder, as MAME uses them. An
unpacked BIOS file works too, as `neocd.bin`, `uni-bioscd.rom` or the names that
RetroArch uses, such as `neocd_z.rom`.

Only one game, *Flying Power Disc*, [has been
tried](../systems/neogeo/compatibility.md#neo-geo-cd), so others may have
problems. If one does, please [report
it](troubleshooting.md#reporting-a-problem).

The buttons are the same, with Select in place of Coin.

| Setting | What it does |
|---|---|
| Console | **CDZ**, the last one, reads discs twice as fast. The **Top loader** and the **Front loader** came before it, and open their menu first: press Start to play. **Universe BIOS** does too, and it has menus for cheats and more |
| Region | The language and, in some games, what's shown. The Universe BIOS has its own setting for this |
| Faster loading | Up to eight times as fast while a game loads. On at first |
| Hide the edges | Hides 8 columns on each side |

If you don't have the BIOS for the console you choose, Tessera uses another one.

With **Faster loading** on, a game loads in a few seconds. With it off, loading
takes as long as on the console: about 20 seconds for *Flying Power Disc* on a
CDZ, and twice that on the others.

Each game has its own copy of the console's 8 KB of memory to save in.

## Saves

Each game has its own arcade board memory and memory card, so they can't fill
up. The board keeps high scores and the operator's settings. Many games offer to
save to the card when you lose.

RetroArch's cores use other formats, so you can't move Neo Geo saves to or from
RetroArch.

## Files

Tessera recognizes a game's `.zip` by its contents, so its name doesn't matter,
and the library shows the game's full title. Some versions of a game need files
from the original's `.zip`, so keep both in the same folder.
