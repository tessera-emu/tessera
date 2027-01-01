# TurboGrafx-16 and PC Engine

How TurboGrafx-16 and PC Engine games play in Tessera, and useful settings. This
system is new. Over 1,000 cards and 374 discs have been [started and
checked](../systems/pcengine/compatibility.md), but few have been played for
long, so some may have problems.

| | |
|---|---|
| **Plays** | TurboGrafx-16 cards (TurboChips), PC Engine cards (HuCards), SuperGrafx cards and CD games, from America and Japan |
| **Files** | `.pce` and `.sgx`, zipped (`.zip`, `.7z`) or not; CD games as `.chd`, or `.cue` with its `.bin`, not zipped |
| **BIOS** | None for cards. CD games need a [System Card](#cd-games) |
| **Players** | Five |

## Features

- **Saves,** in the same format as RetroArch's cores, for the games that have
  them.
- **Controllers:** pads with two, three or six buttons, and the mouse.
- **Every region** works without any setup.
- The features every system has: save states, rewind, fast-forward, shaders and
  [more](getting-started.md).

To see these systems called PC Engine instead of TurboGrafx, with its own
console as the picture, change **NEC consoles** in Settings › General.

## Controllers

The pad has two buttons, **I** on the right and **II** to its left, with Run and
Select. Tessera recognizes games made for more buttons. If it doesn't, for
example with a homebrew game, choose the pad in Settings › Systems ›
TurboGrafx-16 › **Controllers**:

| Setting | How it plays |
|---|---|
| Two buttons | What nearly every game takes |
| Three buttons | III is another Select or another Run, whichever the game's third button is on. Auto has it for about thirty games, most of them shooters |
| Six buttons | Auto has it for *Street Fighter II'*. Other games may act as if a direction is held down |
| Mouse | For the few games and programs that know it. It moves as far as your mouse, finger or right stick does; I or a click is its left button |

**More than one player:** the others join in Settings › Players, and the
console then has its five-player adapter. *Bomberman: Users Battle* won't
start without a second player.

## CD games

CD games need a System Card, the BIOS of the CD add-on. Put version 3.0 in your
BIOS folder as `syscard3.pce`. Either the Japanese or the American one plays
games from both regions. Older versions work, but many games refuse them.

Press Run when the System Card's screen asks for it. There's nothing else to set
up:

- **Super CD-ROM² games** get the memory they need.
- **Arcade Card games,** such as *Sapphire* and *Garou Densetsu 2*, get that
  card.
- **Loading** takes as long as on the console, because many games time their
  speech and pictures by the drive. You can fast-forward through it.
- **The Memory Base 128,** an add-on that some games save to, is plugged in. A
  game may ask to format it the first time: choose 初期化, then YES.

All [374 discs tried](../systems/pcengine/compatibility.md#cd-games) start.

The six discs by Games Express need that company's own card instead. Put it in
the BIOS folder as `gexpress.pce` or `gecard.pce`. Tessera uses it only for
those discs.

## SuperGrafx

A later model with a second picture chip, sold in Japan and France. Five games
need it, and *Darius Plus* and *Darius Alpha* look better on it. Tessera runs
all of these as a SuperGrafx.

If a game for it shows an error or a broken picture, such as a homebrew one,
choose SuperGrafx in Settings › Systems › TurboGrafx-16 › **Console**, for that
game only. Or put `(SGX)` in its file's name, which moves it to the SuperGrafx
in the library too.

## Saves

Most cards give you a password, or don't save at all. Some save to the 2 KB of
memory in the CD add-on, which Tessera always has plugged in. On a console all
games shared that memory. In Tessera each game has its own, so it can't fill up.

*Populous* (Japan) has memory on its card but no battery, so use a save state to
keep your progress.

## Several copies in one file

Some collections put every known copy of a game in one `.7z` or `.zip`.
Tessera starts a good one: one marked `[!]` if it's there, then one with no
mark, and a bad copy (`[b1]`) only if there's nothing else. To play another,
such as a translation, unpack it.
