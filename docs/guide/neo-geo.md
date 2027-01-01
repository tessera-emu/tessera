# Neo Geo

What Tessera does with Neo Geo games, in the arcade, at home and on
[CD](#neo-geo-cd), and the settings worth knowing. The core is new: a library of its games has
been [run through](../systems/neogeo/compatibility.md), but few have been
played by hand, so expect one now and then that goes wrong.

| | |
|---|---|
| **Plays** | MVS (arcade) and AES (home) cartridges, and Neo Geo CD discs |
| **Files** | `.zip`, as MAME names them (`mslug.zip`), and `.neo`. Not `.7z`. Discs as `.chd` or `.cue` |
| **BIOS** | [`neogeo.zip`](#bios) for cartridges, [`neocdz.zip` or `neocd.zip`](#neo-geo-cd) for discs: needed |
| **Players** | Two, or four in *Kizuna Encounter* |

## Features

- **Every scrambled cartridge** of the later years, such as *Metal Slug 5*
  and *The King of Fighters 2003*.
- **The arcade or the home console,** whichever you choose, for every game.
- **Saves:** the arcade board's memory and a memory card, for each game.
- **Controllers:** pads, the mahjong panel, and the trackball and dials of the
  two games that have them.
- With everything Tessera does for every system: save states, rewind,
  fast-forward, shaders and [more](getting-started.md).

## BIOS

Put a copy of your `neogeo.zip` in your BIOS folder, whole, as MAME has it.
For the home console, put `aes.zip` beside it. A Universe BIOS inside
`neogeo.zip` does for both.

The **Region** setting picks the BIOS: Europe's and America's are in English,
and Japan's in Japanese. In some games it changes what's shown too.

A game starts with some five seconds of black, or ten the first time. That's
the board testing its memory, as a real one does. Fast-forward helps.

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
| Console | **Home** has options and a number of credits in place of coins |
| Region | Which BIOS: see above |
| Controllers | What the players hold: see below |
| Hide the edges | Leaves out 8 columns on each side, which a TV hid and many games leave black |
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
- **The trackball and dials** of *The Irritating Maze* and *Pop 'n Bounce* are
  there by themselves, and turn with your mouse, a finger, a stick or the
  arrows. Neither game has been tried yet.

## Neo Geo CD

Put `neocdz.zip` in your BIOS folder, or `neocd.zip`, whole, as MAME has them.
The BIOS by itself works too, as `neocd.bin`, `uni-bioscd.rom` or the names
that RetroArch uses, such as `neocd_z.rom`.

Only one game, *Flying Power Disc*, [has been tried](../systems/neogeo/compatibility.md#neo-geo-cd),
since it's the only one at hand. Others should play. If one doesn't, please open
an issue.

The buttons are the same, with Select in place of Coin.

| Setting | What it does |
|---|---|
| Console | **CDZ**, the last one, reads discs twice as fast. The **Top loader** and the **Front loader** came before it, and open their menu first: press Start to play. **Universe BIOS** does too, and it has menus for cheats and more |
| Region | The language and, in some games, what's shown. The Universe BIOS has its own setting for this |
| Faster loading | Up to eight times as fast while a game loads. On at first |
| Hide the edges | Leaves out 8 columns on each side |

If a BIOS isn't there, another is used.

A game loads in a few seconds, with the animations on its loading screen going by
as fast. With **Faster loading** off it takes as long as on the console: about 20
seconds for *Flying Power Disc* on a CDZ, and twice that on the others.

Each game has the console's own 8 KB of memory to itself, and saves there if it
can.

## Saves

Each game has an arcade board and a memory card of its own, so they can't fill
each other's up. The board keeps high scores and the operator's settings. Many
games offer to save to the card when you lose.

RetroArch's cores keep these in other ways, so its saves don't carry over.

## Files

A game's `.zip` is known by the chips in it, so its name doesn't matter, and the
library shows its full title. If it's a variant that leaves chips to the
original's archive, keep both in the same folder.
