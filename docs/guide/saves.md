# Saves, and moving them to and from RetroArch

## What Tessera keeps

Each kind of file has a folder, with one in it for each system, named as
[ES-DE](https://es-de.org) names them: `saves/gba`, `saves/snes`. So a game
that's on two systems under one name has a save on each.

**Battery saves** (`saves/<system>/<game>.sav`) are what the cartridge's battery kept
alive. That's its RAM, named after the game's file (the file inside its zip,
if it's zipped), as most emulators name them. Anything else a system keeps is
in its own page: [the Game Boy's clocks](../systems/gb/saves.md).

**Save states** (`states/<system>/<game>.slotN.state`) are Tessera's own snapshot of
the whole machine. They don't move to or from other emulators. RetroArch's
states don't even move between its own cores. To carry progress across, use
the game's own save.

**Recordings** (`recordings/<system>/<game>-001.trec`) are the machine as it was and
the buttons pressed after, so a few KB a minute past the first 50 KB. They
play only on the same game, and only exactly while Tessera's emulation is
unchanged: a later version may say one no longer plays back exactly.

**With more than one player**, the first player's files are in the folders
above, and everyone else's in `players/<number>/saves`, `states` and so on
beside them. Importing and exporting in Settings is for whoever is playing;
the command line's is for the first player.

**Copying to another player** (X on the save states screen) puts the game's
own save and the save states ticked in that player's folders. States only go
in empty slots. A save they had is kept as `<game>.sav.bak`, and where they
left off as `<game>.auto.state.bak`, since resuming that would undo the copy.

**With games linked** (the pause menu's Link cable: two Game Boys, or two
to four Game Boy Advances), each player's
save and resume state go to their own folders, as if they had played alone,
so a trade stays made. They're written together whenever either game saves,
and when the cable is unplugged or the game is quit. A
player without a profile has theirs in `players/guest`, shared by anyone who
joins that way; a second and third at once have `players/guest 2` and
`players/guest 3`.
The save states made while linked hold every game, and are the first
player's, under all the games' names. Loading one puts them all back.

**To another device:** [Moving to another device](moving.md) takes everything
along, or shares it between several.

## Saves from 0.4.0 and before

There, all systems shared one folder. Tessera moves those files to their
systems' folders by itself, along with favorites, play time and the settings
of single games.

- If two systems have a game of that name, where one of them was left off
  says whose the save is. When nothing does, each gets a copy.
- Where both the old and the new folder have a file, the newer is used. If
  that's the old folder's, the other is kept as `.bak`.
- A file whose game isn't in the library stays where it was until the game
  is added or started.

An older Tessera doesn't look in the new folders, so it won't find saves
once they're moved.

## Moving saves to and from RetroArch

Settings › Folders has three rows for it, the only way on Android:

- **Import saves from RetroArch:** pick RetroArch's saves folder, or one
  core's folder in it. A newer Tessera save is kept (the command line's
  `--replace-newer` isn't offered here).
- **RetroArch core:** the core Export writes for.
- **Export saves for RetroArch:** pick the folder to write into, such as
  `RetroArch/saves/mGBA`.

On Android the folder comes from the system's picker, which opens at
`RetroArch/saves`. Tessera gets write access to that folder for the
one import or export, and doesn't keep it or add it to the game folders.
Import is refused while a game is running, since it could replace that
game's save. The row's help says what happened, and the log has a line
per save.

On desktop there are also commands:

```
tessera import-saves <RetroArch saves folder> [--core <core>] [--replace-newer] [--dry-run]
tessera export-saves <folder> --core <core> [--dry-run]
```

The commands work on the games in the config's game folders, and on
Tessera's saves folder (or the one chosen in Settings › Folders).

### How RetroArch keeps saves

- `<game>.srm` holds the cartridge's RAM, the same as the start of
  Tessera's `.sav`.
- `<game>.rtc` holds a cartridge clock, if the core keeps one.
- Both are named after the game's file (inside its zip, if it's zipped), as
  Tessera's are.
- "Sort saves into folders by core name" is on by default, which puts each
  core's saves in its own folder: `saves/Gambatte/`, `saves/mGBA/`.

### Import

Import reads `.srm` files in the folder given, and in its folders named
after a core:

- **Matching:** each save pairs with a game by name. That's the name
  Tessera gives the game's saves, its zip's name, or its name in a DAT file.
  So a save from a No-Intro-named ROM still finds a renamed one.
- **Several games of one name:** the save goes to the system the core plays.
  If nothing says which that is, it's skipped, and the log says so.
- **Which core:** the core comes from the save's folder. For a save in no
  core's folder, it comes from the size of its clock file; a 48-byte one
  could be mGBA's or Gearboy's, so it needs `--core`. A save without a clock
  needs no core.
- **Existing saves:** a Tessera save newer than RetroArch's is kept unless
  `--replace-newer` is given. One that is replaced is kept as
  `<game>.sav.bak`.
- **Where you left off:** the game starts from the imported save, so the
  place it would have resumed from is set aside as `<game>.auto.state.bak`.
- **Compressed saves:** RetroArch's "Save file compression" (RZIP with
  zlib) is read. Its zstd form isn't yet: turn compression off in RetroArch
  and save again.

### Export

Export writes each Tessera save of the games the given core plays, as that
core keeps it, into the folder given. Point it at the core's own folder, such as `saves/Gambatte`, when
RetroArch sorts saves by core.

RetroArch has no folder for each system, so when two games of one name are for
the same core, only the first is written and the log names the other.
