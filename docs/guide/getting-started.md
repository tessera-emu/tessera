# Getting started

From a fresh [install](install.md) to a game: adding your games, finding
your way around, and saving. Tessera comes with no games; use ones you own.

## Add your games

The first time it starts, Tessera asks three things. Each can be skipped:

1. **Where you want your Tessera folder,** which keeps your saves, controls
   and settings: on this device, or on a card, drive or share to take them
   to another device. If a card has one already, it's the first choice, and
   there's usually nothing more to ask.

   ![Setup's first page, with this device, a drive called GAMES and a folder to pick](../images/ui/13-setup-folder.png)

2. **Where your games are.** Pick the folder, or have Tessera make one with a
   folder for each system. A `ROMs` folder on a card or drive is offered.

   ![Setup's second page, offering the ROMs folder on the drive](../images/ui/14-setup-games.png)

3. **Where your BIOS files are.** Only Neo Geo, Sega CD, TurboGrafx-CD and Famicom Disk
   System games need them.

Then it says what it found, and **Start** goes to your games.

![Setup's last page, with the Tessera folder, 16 games and BIOS files for one system](../images/ui/15-setup-ready.png)

All of it can be changed later in Settings (S on a keyboard, Start on a
controller) › Folders: **Add a game folder** adds one, and **Go through
setup** asks again. BIOS files have a page of their own there. [Moving to another device](moving.md) has the rest about
cards and shared folders.

Tessera looks through your game folders and shows what it finds. Games can stay as they
are:

| System | Files |
|---|---|
| [Game Boy, Game Boy Color](game-boy.md) | `.gb`, `.gbc`, `.sgb`, in a `.zip` or `.7z` or not |
| [NES, Famicom](nes.md) | `.nes`, and Famicom Disk System disks as `.fds` or `.qd`, in a `.zip` or `.7z` or not |
| [Game Boy Advance](game-boy-advance.md) | `.gba`, `.agb`, `.mb`, in a `.zip` or `.7z` or not |
| [Super Nintendo, Super Famicom](super-nintendo.md) | `.sfc`, `.smc`, `.swc`, `.fig`, in a `.zip` or `.7z` or not |
| [Genesis, Mega Drive](genesis.md) | `.md`, `.gen`, `.smd`, and `.bin` in the system's own folder, in a `.zip` or `.7z` or not |
| [SG-1000](sg-1000.md) | `.sg`, `.sc` (SC-3000), in a `.zip` or `.7z` or not |
| [Master System, Game Gear](master-system.md) | `.sms`, `.gg`, in a `.zip` or `.7z` or not |
| [TurboGrafx-16, PC Engine, SuperGrafx](turbografx.md) | `.pce`, `.sgx`, in a `.zip` or `.7z` or not |
| [TurboGrafx-CD, PC Engine CD](turbografx.md#cd-games) | `.chd`, `.cue` with its `.bin`, `.m3u`, not zipped |
| [Sega CD, Mega-CD](sega-cd.md) | `.chd`, `.cue` with its `.bin`, `.m3u`, not zipped |
| [Neo Geo](neo-geo.md) | `.zip` with the cartridge's chips, as MAME names them, or `.neo`. Discs as `.chd` or `.cue` |
| [32X](32x.md) | `.32x`, in a `.zip` or `.7z` or not |
| [PlayStation](playstation.md) | `.chd`, `.cue` with its `.bin`, `.pbp` and others, not zipped ([all of them](../systems/psx/README.md)) |

Folders for each system, named as [ES-DE](https://es-de.org) names them
(`gb`, `gbc`, `gba`, `nes`, `fds`, `snes`, `genesis`, `sg-1000`,
`mastersystem`, `gamegear`, `segacd`, `sega32x`, `pcengine`, `tg16`, `supergrafx`,
`pcenginecd`, `tg-cd`, `neogeo`, `psx`), are best: a PlayStation `.bin` or `.iso` with no `.cue`
beside it only shows from a `psx` folder.

No BIOS is needed, except for the [Neo Geo](neo-geo.md#bios), the
[Sega CD](sega-cd.md), the [TurboGrafx-CD](turbografx.md) and
[Famicom Disk System](nes.md#famicom-disk-system) disks. Some add a console's
own startup screen, and a few PlayStation games want Sony's: see
[PlayStation](playstation.md#bios) and
[the Game Boy's files](../systems/gb/README.md#firmware).

## Play

Pick a game and press Enter, or A on a controller. Esc, or Start and Select
together, opens the pause menu: save states, cheats, settings and quitting
are there. [Controls](controls.md) has every key and button.

**Your progress is kept.** Saving inside a game works as it did on the
console, and Tessera also resumes a game where you left it. Save states are
ten extra slots for each game. [Saves](saves.md) has the details, and how to
bring saves over from RetroArch.

## The library

Home, Library, Search and Settings are always at the left, or along the
bottom of an upright screen, with who's playing after them. Left from the
edge of a screen goes there, and B goes back to Home. Quitting a game goes back
to where you started it.

**Home** has the game played last, ready to resume, the ones before it, and
your systems. **Library** has every game, or one system's: F, or the
shoulder buttons, step through the systems, and a button beside them narrows
the games to originals, hacks, translations or homebrew when there's more
than one kind.

| | Keyboard | Controller |
|---|---|---|
| Search | `/` | |
| A game's options | Tab | Y |
| Favorite | Space | X |
| Grid or list, in the library | V | Select |
| Another system, in search | Page Up and Page Down | Shoulder buttons |
| Another letter | `[` and `]` | Triggers |
| The top of the library (again for Home) | Esc | B |
| Another player, on Home | V | Select |

A tap or click on a game's "…" opens its options too.

Hacks, translations, homebrew, prototypes and demos have a label. Tessera
knows them by the tags in the file's name, such as `(Hack)`, `[T+Eng]`, `(PD)`
or `(Proto)`, or by a folder called `Hacks`, `Translations` or `Homebrew`.
Games with the same title say what differs, such as "Japan" or "Rev 1".

On desktop, O opens a game file outside the library, and a file dropped on
the window starts at once, zipped or not.

For proper titles, put No-Intro DAT files (Logiqx XML) in the data
folder's `dats` folder or alongside the games: a game the DAT lists by
its SHA-1 gets the DAT's name. Each game is read once, in the
background, and what was found is kept until the file changes.

## The window

On desktop the pause menu also sets the window: Window size steps
through whole multiples of the game's screen that fit the monitor (A,
or Left and Right), and Fullscreen and Borderless switch those on and
off. All three are remembered for the next start.

## Shaders and skins

Settings › Video has shaders that make the picture look like an old screen,
or smooth it. [Skins](skins.md) change how Tessera itself looks.

## Cheats

Cheats, in the pause menu, takes Game Genie and GameShark codes, and an
address with its value (`C123=05`) on any system. Each is switched on and
off by itself. They're kept per game in the data folder's `cheats`, in
RetroArch's `.cht` format, so its files work too: name one after the game.
