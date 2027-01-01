# Saves, and moving them to and from RetroArch

What Tessera saves and where, and how to move saves to and from RetroArch.

## What Tessera keeps

The folders below are in your [Tessera folder](files.md). Each has a folder for
every system, such as `saves/gba` and `saves/snes`, with the names
[ES-DE](https://es-de.org) uses.

**Battery saves** (`saves/<system>/<game>.sav`) are what the game itself saves,
as it did to the cartridge's battery. They're named after the game's file (the
one inside the zip, if it's zipped), as in most emulators. The Game Boy keeps a
little more: [its clocks](../systems/gb/saves.md).

**Save states** (`states/<system>/<game>.slotN.state`) are a snapshot of the
whole console. They work only in Tessera. To move your progress to or from
another emulator, use the battery save.

**Recordings** (`recordings/<system>/<game>-001.trec`) hold a snapshot of the
console and every button pressed after it, so they're small. A recording plays
only with the same game. After an update, Tessera may say that an old one no
longer plays back exactly.

**With more than one player**, the first player's files are in the folders
above, and everyone else's in `players/<number>/saves`, `states` and so on
beside them. Importing and exporting in Settings is for whoever is playing;
the command line's is for the first player.

**Copying to another player** (X on the save states screen) puts the game's own
save and the save states ticked in that player's folders. States go only in
empty slots. If that player had a save, it's kept as `<game>.sav.bak`, and the
place they left off as `<game>.auto.state.bak`.

**With games linked** (the pause menu's Link cable: two Game Boys, or two to
four Game Boy Advances), each player's save goes to their own folder, so a
trade is kept. A player without a profile uses `players/guest`, and a second
and third one `players/guest 2` and `players/guest 3`. A save state made while
linked holds every game. It belongs to the first player, and loading it
restores all the games.

**To another device:** [Moving to another device](moving.md) explains how to
take everything along, or share it between several devices.

## Saves from 0.4.0 and before

In those versions, all systems shared one folder. Tessera moves those files to
their systems' folders by itself, along with favorites, play time and the
settings of single games.

- If two systems have a game with the same name, Tessera works out which one the
  save belongs to. If it can't, each gets a copy.
- Where both the old and the new folder have a file, the newer is used. If
  that's the old folder's, the other is kept as `.bak`.
- A file whose game isn't in the library stays where it was until the game
  is added or started.

An older Tessera doesn't look in the new folders, so it won't find saves
once they're moved.

## Moving saves to and from RetroArch

Use these three rows in Settings › Folders:

- **Import saves from RetroArch:** pick RetroArch's saves folder, or one core's
  folder in it. If Tessera's save is newer, it's kept.
- **RetroArch core:** the core Export writes for.
- **Export saves for RetroArch:** pick the folder to write into, such as
  `RetroArch/saves/mGBA`.

On Android, you pick the folder each time, and Tessera doesn't keep access to
it. You can't import while a game is running. The text under the row says what
happened.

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
