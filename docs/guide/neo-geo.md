# Neo Geo

What Tessera does with Neo Geo cartridge games, in the arcade and at home,
and the settings worth knowing. The core is new: a library of its games has
been [run through](../systems/neogeo/compatibility.md), but few have been
played by hand, so expect one now and then that goes wrong.

| | |
|---|---|
| **Plays** | MVS (arcade) and AES (home) cartridges. Neo Geo CD games show in the library, but can't be played yet |
| **Files** | `.zip`, as MAME names them (`mslug.zip`), and `.neo`. Not `.7z` |
| **BIOS** | [`neogeo.zip`](#bios), needed |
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

## Saves

Each game has an arcade board and a memory card of its own, so they can't fill
each other's up. The board keeps high scores and the operator's settings. Many
games offer to save to the card when you lose.

RetroArch's cores keep these in other ways, so its saves don't carry over.

## Files

A game's `.zip` is known by the chips in it, so its name doesn't matter, and the
library shows its full title. If it's a variant that leaves chips to the
original's archive, keep both in the same folder.
