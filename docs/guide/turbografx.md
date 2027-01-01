# TurboGrafx-16 and PC Engine

What Tessera does with TurboGrafx-16 and PC Engine games, and the settings
worth knowing. The core is new: a library of its cards has been
[run through](../systems/pcengine/compatibility.md), but few have been
played by hand, so expect one now and then that goes wrong.

| | |
|---|---|
| **Plays** | TurboGrafx-16 cards (TurboChips), PC Engine cards (HuCards), SuperGrafx cards and CD games, from America and Japan |
| **Files** | `.pce` and `.sgx`, in a `.zip` or `.7z` or not; CD games as `.chd`, or `.cue` with its `.bin`, not zipped |
| **BIOS** | None for cards. CD games need a [System Card](#cd-games) |
| **Players** | Five |

## Features

- **Saves,** as RetroArch's cores keep them, for the cards that have them.
- **Controllers:** pads with two, three or six buttons, and the mouse.
- **Nothing to set** for a game's region: every card plays.
- With everything Tessera does for every system: save states, rewind,
  fast-forward, shaders and [more](getting-started.md).

To see these systems called PC Engine instead of TurboGrafx, with its own
console as the picture, change **NEC consoles** in Settings › General.

## Controllers

The pad has two buttons, **I** on the right and **II** to its left, with Run
and Select. The games made for more are known by themselves. For another,
such as a homebrew one, choose it in Settings › Systems › TurboGrafx-16 ›
**Controllers**:

| Setting | How it plays |
|---|---|
| Two buttons | What nearly every game takes |
| Three buttons | III is another Select or another Run, whichever the game's third button is on. Auto has it for about thirty games, most of them shooters |
| Six buttons | Auto has it for *Street Fighter II'*. In a game that doesn't know it, directions seem to be held down by themselves |
| Mouse | For the few games and programs that know it. It moves as far as your mouse, finger or right stick does; I or a click is its left button |

**More than one player:** the others join in Settings › Players, and the
console then has its five-player adapter. *Bomberman: Users Battle* won't
start without a second player.

## CD games

A console with the CD add-on starts from a System Card, which has the program
that runs the drive. Put a copy of yours in your BIOS folder as `syscard3.pce`:
that's version 3.0, Japanese or American, which plays games from both. Older
cards work, but many games refuse them.

Press Run when its screen asks for it. Nothing else has to be set:

- **Super CD-ROM² games** have the memory they need.
- **Arcade Card games** have their card: *Sapphire* and *Garou Densetsu 2*, for
  two.
- **Loading** takes as long as it did. Many games time their speech and
  pictures by the drive. Fast-forward helps with the rest.

- **The Memory Base 128** is plugged in, the box that some games save to. A
  game that uses it may ask to format it the first time: choose 初期化, then YES.

All [374 discs tried](../systems/pcengine/compatibility.md#cd-games) start.

The six discs by Games Express need that company's own card instead: put yours
in the BIOS folder as `gexpress.pce` or `gecard.pce`. Tessera tells those discs
from the rest.

## SuperGrafx

A later model with a second picture chip, which Japan and France got. Five
games need it, and *Darius Plus* and *Darius Alpha* look better on it. Tessera
knows them all, and becomes a SuperGrafx for them.

If a game for it shows an error or a broken picture, such as a homebrew one,
choose SuperGrafx in Settings › Systems › TurboGrafx-16 › **Console**, for that
game only. Or put `(SGX)` in its file's name, which moves it to the SuperGrafx
in the library too.

## Saves

Cards have no memory of their own to save in. Some save to the 2 KB of memory
that came with the CD add-on, which Tessera always has plugged in; most give
you a password, or nothing. On a console all games shared that memory. Here
each has its own, so they can't fill it up.

*Populous* (Japan) has memory on its card, but no battery: a save state keeps
it, and turning the console off doesn't.

## Several copies in one file

Some collections put every known copy of a game in one `.7z` or `.zip`.
Tessera starts a good one: one marked `[!]` if it's there, then one with no
mark, and a bad copy (`[b1]`) only if there's nothing else. To play another,
such as a translation, unpack it.
