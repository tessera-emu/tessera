# Getting started

How to add your games, find your way around and save, once Tessera is
[installed](install.md). Tessera comes with no games; use ones you own.

## Add your games

The first time it starts, Tessera asks three things. Each can be skipped:

1. **Where you want your Tessera folder,** which holds your saves, controls and
   settings. Keep it on this device, or on a card, drive or network share if you
   want to use it on another device too. If a card already has one, setup offers
   it first and usually has nothing more to ask.

   ![Setup's first page, with this device, a drive called GAMES and a folder to pick](../images/ui/13-setup-folder.png)

2. **Where your games are.** Pick the folder, or have Tessera make one with a
   folder for each system. A `ROMs` folder on a card or drive is offered.

   ![Setup's second page, offering the ROMs folder on the drive](../images/ui/14-setup-games.png)

3. **Where your BIOS files are.** Only Neo Geo, Sega CD, TurboGrafx-CD and Famicom Disk
   System games need them.

The last page shows what Tessera found. Choose **Start** to go to your games.

![Setup's last page, with the Tessera folder, 16 games and BIOS files for one system](../images/ui/15-setup-ready.png)

All of it can be changed later in Settings (S on a keyboard, Start on a
controller) › Folders: **Add a game folder** adds one, and **Go through setup**
asks again. BIOS files have their own page in Settings. For cards and shared
folders, see [Moving to another device](moving.md).

Tessera finds the games in your folders by itself. You don't need to rename or
unpack them, except where the table says so:

| System | Files |
|---|---|
| [Game Boy, Game Boy Color](game-boy.md) | `.gb`, `.gbc`, `.sgb`, zipped (`.zip`, `.7z`) or not |
| [NES, Famicom](nes.md) | `.nes`, and Famicom Disk System disks as `.fds` or `.qd`, zipped (`.zip`, `.7z`) or not |
| [Game Boy Advance](game-boy-advance.md) | `.gba`, `.agb`, `.mb`, zipped (`.zip`, `.7z`) or not |
| [Super Nintendo, Super Famicom](super-nintendo.md) | `.sfc`, `.smc`, `.swc`, `.fig`, zipped (`.zip`, `.7z`) or not |
| [Genesis, Mega Drive](genesis.md) | `.md`, `.gen`, `.smd`, and `.bin` in the system's own folder, zipped (`.zip`, `.7z`) or not |
| [SG-1000](sg-1000.md) | `.sg`, `.sc` (SC-3000), zipped (`.zip`, `.7z`) or not |
| [Master System, Game Gear](master-system.md) | `.sms`, `.gg`, zipped (`.zip`, `.7z`) or not |
| [TurboGrafx-16, PC Engine, SuperGrafx](turbografx.md) | `.pce`, `.sgx`, zipped (`.zip`, `.7z`) or not |
| [TurboGrafx-CD, PC Engine CD](turbografx.md#cd-games) | `.chd`, `.cue` with its `.bin`, `.m3u`, not zipped |
| [Sega CD, Mega-CD](sega-cd.md) | `.chd`, `.cue` with its `.bin`, `.m3u`, not zipped |
| [Neo Geo](neo-geo.md) | `.zip` with the cartridge's chips, as MAME names them, or `.neo`. Discs as `.chd` or `.cue` |
| [32X](32x.md) | `.32x`, zipped (`.zip`, `.7z`) or not |
| [PlayStation](playstation.md) | `.chd`, `.cue` with its `.bin`, `.pbp` and others, not zipped ([full list](../systems/psx/README.md)) |

It's best to have a folder for each system, with the names
[ES-DE](https://es-de.org) uses (`gb`, `gbc`, `gba`, `nes`, `fds`, `snes`,
`genesis`, `sg-1000`, `mastersystem`, `gamegear`, `segacd`, `sega32x`,
`pcengine`, `tg16`, `supergrafx`, `pcenginecd`, `tg-cd`, `neogeo`, `psx`). Some
files need it: a PlayStation `.bin` or `.iso` with no `.cue` beside it shows
only if it's in a `psx` folder.

Most systems don't need a BIOS. These do: the [Neo Geo](neo-geo.md#bios), the
[Sega CD](sega-cd.md), the [TurboGrafx-CD](turbografx.md) and [Famicom Disk
System](nes.md#famicom-disk-system) disks. For other systems a BIOS is optional
and shows the console's startup screen, and two PlayStation games need Sony's:
see [PlayStation](playstation.md#bios) and [the Game Boy's
files](../systems/gb/README.md#firmware).

## Play

Pick a game and press Enter, or A on a controller. Esc, or Start and Select
together, opens the pause menu, with save states, cheats, settings and Quit.
[Controls](controls.md) lists every key and button.

**Your progress is kept.** Saving inside a game works as it did on the console.
Tessera also picks up each game where you left it, and gives it ten save state
slots. [Saves](saves.md) has the details, and how to bring saves over from
RetroArch.

## The library

Home, Library, Search and Settings are always on the left, or along the bottom
if the screen is upright. The current player is shown after them. With a
controller, press Left at the edge of a screen to get there, and B to go back to
Home. When you quit a game, you're back where you started it.

**Home** shows the last game you played, ready to resume, then other recent
games and your systems. **Library** shows every game, or one system's. Press F
or the shoulder buttons to change the system. If you have hacks, translations
or homebrew, a button next to the systems shows only one kind.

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
recognizes them by the tags in the file's name, such as `(Hack)`, `[T+Eng]`,
`(PD)` or `(Proto)`, or by a folder called `Hacks`, `Translations` or
`Homebrew`. Games with the same title say what differs, such as "Japan" or "Rev
1".

On a computer, press O to open a game that isn't in the library, or drop its
file on the window.

To show games by their official titles, put No-Intro DAT files (Logiqx XML) in
the `dats` folder of your Tessera folder, or next to the games.

## The window

On a computer, the pause menu also has Window size, Fullscreen and Borderless.
Window size goes up in whole multiples of the game's screen. Tessera remembers
all three.

## Shaders and skins

Settings › Video has shaders that make the picture look like an old screen,
or smooth it. [Skins](skins.md) change how Tessera itself looks.

## Cheats

Cheats, in the pause menu, takes Game Genie and GameShark codes, or an address
with its value (`C123=05`), which works on any system. You can turn each one on
or off. To use a RetroArch `.cht` file, name it after the game and put it in the
system's folder in `cheats`, in your Tessera folder.
