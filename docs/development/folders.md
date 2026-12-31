# Folders and setup plan

Started 2026-12-30. All six [steps](#steps) are built. What hasn't been tried
is at the end of each.

**Goal:** everything of a player's in one `Tessera` folder that's easy to
find your way around. It can sit on the device, a card or a network share.
Put it in another handheld and the games, saves, controls and screen
settings are there. No two games share a save. A setup page asks where
things are, once.

It takes over from the roadmap's first idea of
[portable folders](../ROADMAP.md#portable-folders-before-the-nes), where
settings stayed on the device.

## The layout

```text
Tessera/
  settings.toml             controls, screen, sound, each system's and game's
  players.toml
  played.tsv                favorites, play time, last played
  saves/<system>/
  states/<system>/
  screenshots/<system>/
  cheats/<system>/
  recordings/<system>/
  shaders/  skins/  dats/
  players/<number>/         the same for each player after the first
  roms/<system>/            only if you keep your games here
  bios/                     only if you keep your BIOS files here
```

`<system>` is the ES-DE name ROM folders already use: `gba`, `snes`,
`segacd`. It comes from what Tessera finds the game to be, not from the
folder the game is in.

**`roms` and `bios` are optional.** Each can be any folder, or several, and
Tessera uses them where they are. It never moves them unless asked.

## What goes along, and what stays

| Goes with the folder | Stays on the device |
|---|---|
| Saves, states, screenshots, cheats, recordings | Where the Tessera folder is |
| Players, favorites, play time | The library's cache |
| Controls and their profiles, touch layouts | The window's size, fullscreen, borderless |
| Picture, shader, theme, skin | The sound device, and how much sound is queued |
| Each system's and each game's settings | Whether to check for updates |
| Where the games and BIOS files are | Firmware copied from a picked folder (Android) |

What stays describes the one device: its screen, its speakers, its disk.

**Where the games and BIOS files are** is written from the Tessera folder
(`../ROMs`) when they're on the same card or drive, so it still holds when
the card is `/storage/4A21-0000` on one device and `E:\` on another. A
folder somewhere else is written in full and kept on the device.

## Names that clashed

Until step 1 a game's files went by its file name alone, for every system at
once. On the test card 322 names are on more than one system (counted by file name,
2026-12-30): *Aero the Acro-Bat (USA)* is a GBA, a Genesis and a SNES game,
which had one save between them. None is there twice within one system.

It wasn't only saves. These went by the same name, and each has the system
now:

- states, screenshots, cheats and recordings
- favorites and play time (`played.tsv`)
- one game's own settings (`[games."..."]` in the config)
- RetroArch import and export, which match by name

## Setup

Shown at the first start, and again from Settings › Folders. It works with a
controller, touch, or a mouse and keyboard, and each page can be skipped.

1. **Where do you want your Tessera folder?** This device, a card if there's
   one, or a folder you pick. If a Tessera folder is already on a card, it's
   offered first: "Use the one on your SD card".
2. **Where are your games?** Pick one or more folders, or have
   `roms/<system>` folders made in the Tessera folder. A `ROMs` folder
   beside it is offered.
3. **Where are your BIOS files?** The same, with a list of the systems whose
   files were found. It says which systems need none.
4. **Ready:** the folders, and how many games were found so far.

**A Tessera folder with settings in it ends setup after page 1,** unless its
games or BIOS folder isn't there: then only that page follows. That's the
card moved to another handheld.

Setup isn't shown when:

- this device already has settings, so nobody updating sees it
- `TESSERA_HOME` names the folder
- a game was given to start with, as launchers do. It's shown at the next
  start without one

The device's own settings keep a mark (`setup_pending`) from the first start
until setup ends, so closing it halfway shows it again.

## Moving it later

Settings › Folders › **Tessera folder** replaces "Keep saves with the games"
and the desktop's folder for saves. For the new place:

- **Nothing there:** everything is copied, each copy is checked, and only
  then are the originals removed. A failure leaves the originals.
- **A Tessera folder there:** use that one, or combine them. Combining keeps
  the newer of two files, and the other as `.bak`.

`roms` or `bios` inside the folder can be large: it asks whether they come
too, and says how big they are.

## When the folder is away or shared

- **It can't be reached at the start:** play goes on with files on the
  device. When the folder is back, what was made meanwhile is combined
  with it.
- **It goes away while playing:** the save goes on the device, and the
  player is told.
- **Two devices use it at once:** before writing a save, Tessera checks
  whether it changed since it was read. If so, the other one is kept as
  `.bak`, and the player is told.
- **Settings from two devices, or two versions of Tessera:** only what was
  changed here is written, into the file as it is now (built in step 2).

## Existing files

Moved the first time the new version starts:

| File | Goes to |
|---|---|
| The name is on one system in the library | That system's folder |
| A state or recording | The folder of the system it says it's of. A state's picture goes with it |
| A battery save whose name is on several systems | The system the game's automatic state is of, as the two are written together. Without one, each system gets a copy |
| Screenshots and cheats whose name is on several | A copy to each |
| The name isn't in the library, or one of its files hasn't been read | It stays, until the game is known or started |
| Favorites | Every system with that name |
| When and how long it was played | The one that has a save or state |
| One game's own settings | Every system with that name |

The first idea was to ask the player whose a save was. It isn't needed: where
nothing says, each game has the save it had before, and from then on its own.
Of two files the newer is used and the other kept as `.bak`.

An older Tessera won't find files once they've moved: the release notes have
to say so.

## Android

- A folder outside the app's own needs "All files access" (Android 11 and
  later). Setup asks for it on page 1, with the reason.
- Without it the Tessera folder is the app's own
  (`Android/data/io.github.tessera_emu.tessera/files`), and games and BIOS
  files come through the system's folder picker, as today. Setup has to say
  that **uninstalling Tessera deletes that folder**.
- Apps can't open a network share as a folder. A share works on desktop once
  it's connected; for a handheld the guide would suggest an app that syncs
  the folder.

## Decisions

| # | Question | Recommended |
|---|---|---|
| 1 | By kind then system (`saves/gba`), or by system then kind (`gba/saves`)? | By kind: all saves can be synced or backed up alone, and RetroArch does the same |
| 2 | Which settings go along? | All but those that describe the device, as [above](#what-goes-along-and-what-stays) |
| 3 | A card from a fast device in a slow one? | Its settings come as they are, so 4× PlayStation may be too much there. Nothing is lowered without asking; [Troubleshooting](../guide/troubleshooting.md) already says what to lower |
| 4 | Where does the folder go if nobody chooses? | Desktop: where it is today. Android: the card if there's one and access is given, else the app's own folder |
| 5 | Numbers or names for players' folders? | Numbers, as now: a name can change. `players.toml` says who is who |
| 6 | Does Tessera sort the player's ROMs? | No. It only makes empty system folders, if asked |

## Steps

Each is usable without the next.

### 1. A folder for each system

The system becomes part of every name listed under
[Names that clashed](#names-that-clashed), and existing files are
moved.

**Done when:** three games of one name on three systems keep their own save,
state, cheats, favorite and settings, and a copy of the Retroid's real
Tessera folder is moved with no file lost.

**Built 2026-12-30** (`crates/app/src/by_system.rs`). The system is part of the
name everything is kept by (`gba/Aero the Acro-Bat (USA)`), so files, favorites
and settings followed from one change. On the Retroid, 77 of its 92
files moved and every one kept its contents. The other 15 are of seven Genesis
games whose files have since been replaced by ones of another name, so they
had no game before either. Not tried yet: two players, and
linked games, with real files.

### 2. Settings in the folder

The config is split in two: `settings.toml` in the folder and a small file on
the device. Only changes are written. Games and BIOS folders on the same card
are written from the folder.

**Done when:** a folder copied to another path opens with the same controls,
shaders, games and BIOS files, and two copies of Tessera changing different
settings both keep theirs.

**Built 2026-12-30** (`crates/session/src/stored.rs`). The folder is the one
"Keep saves with the games" made; without it both files are on the device.
Players, shaders, skins and DATs go along too. The device keeps a copy of the
settings, so that a card taken out doesn't mean default controls. What's
changed on that copy isn't brought back yet: that's step 5.

Tried with the Mac app: a config from before, the folder copied for a second
device, and the card out and back. Two copies changing different settings,
and turning it off again, are tests. On the Retroid the settings and all 46
shader files went to the card and every save stayed as it was; the first start
took 5 seconds longer, once. Not tried yet: two real devices.

On Android the games are picked in the system's folder picker, which gives no
path to write in `settings.toml`. Another handheld still has to be shown its
games, and then finds the rest: that's for setup, step 4.

### 3. One Tessera folder setting

It replaces the two there are, with moving and combining. Whoever used either
keeps their folder.

**Done when:** a move works both ways between a device, a card and a share, a
copy stopped halfway loses nothing, and combining keeps the newer file and a
backup.

**Built 2026-12-30** (`crates/app/src/tessera_folder.rs`). The large part is
copied on a thread of its own while the app stays usable, except that no game
starts. Copies are checked byte for byte. Players in two combined folders are
matched by name, as the same number can be two people.

Moves between a device, a card and a share in turn, a copy killed halfway, one
that fails, combining, and both old settings are tests, on folders of one disk.
Tried with the Mac app on test folders: to a card and back, to a picked folder,
combining, and the card out. Not tried yet: Android, a real card, and a real
network share.

On Android there's no picker that gives a path, so the folder goes beside the
games or on the device. Games moved along with it have to be shown to Tessera
again there.

### 4. Setup

The pages, in the built-in skin. A skin without them gets the built-in
skin's.

**Done when:** a new install on macOS, Windows, Linux and Android gets to a
playing game with only a controller, and a card from another device needs only
page 1.

**Built 2026-12-30** (`crates/app/src/setup.rs`). Tried on a Mac, with the
keyboard's version of a controller's moves: a new install with a card, the same
card on two more "devices", one of them without its games folder, and a skin
without the pages. On an Android handheld: a new install with its folder on
the card, and one with a picked folder in the internal storage, all four pages
with the controller's buttons. Not tried yet: a new install on Windows or Linux.

On Android a picked folder only counts on the device it was picked on. So its
path is written in the settings too, and folders in the settings that weren't
picked are read by path, which needs "All files access".

### 5. Away and shared

The device's files combined when the folder is back, and the check before a
save is written.

**Done when:** the card taken out, played without and put back has the new
save, and two devices saving the same game leave both saves.

**Built 2026-12-30** (`Left` and `Move::back` in
`crates/app/src/tessera_folder.rs`; `Session::keep` and `Shared` in
`crates/session`). Whenever the folder is in use, the device notes which files
of its own it has. Once the folder is back, only what isn't in that note is
brought to it: saves someone left on the device on purpose stay there. It's
looked for every 3 seconds while no game runs, and at the start. Settings,
players and play history are brought by what changed in them.

Tried with the Mac app and a disk image as the card: taken out during a game and
in the library, put back, and not there at the start; and two copies of Tessera
playing one game on it. On an Android handheld with its real card: taken out
during a game and put back. Not tried yet: a battery save with a real card, a
real network share, and two real devices.

Two devices are checked for a game's save and where it was left. The numbered
save states, cheats and play history are the last one written.

### 6. The guide

[Files and folders](../guide/files.md), [Saves](../guide/saves.md) and
[Getting started](../guide/getting-started.md) follow each step; this step is
pictures of setup and a page on moving to another device.

**Built 2026-12-30:** [Moving to another device](../guide/moving.md), and
setup's pages in Getting started.

## Risks

- **Moving people's saves** is the part that can do harm. Every move is tried
  first on copies of real folders, and nothing is removed before its copy is
  checked.
- **Slow shares:** saves are written while a game plays. If a share holds a
  frame up, the write has to happen beside the game. Not measured yet.
- **Two devices are only partly covered:** the check catches a save that
  changed, not two written at the same moment.
