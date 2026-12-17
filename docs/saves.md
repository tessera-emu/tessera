# Saves, and moving them to and from RetroArch

## What Tessera keeps

**Battery saves** (`saves/<game>.sav`) are what the cartridge's battery kept
alive. That's its RAM, named after the game's file (the file inside its zip,
if it's zipped), as most emulators name them. Carts with a clock add their
clock after the RAM:

- **MBC3** (Pokémon Gold, Silver and Crystal): the 48 bytes VBA-M, BGB and
  mGBA write. That's the clock's registers twice, as 32-bit values, then the
  64-bit UNIX time they held. Tessera writes the time now into both sets,
  because VBA-M and BGB carry on from the first set and mGBA from the
  second. On loading, the clock catches up on the time since the save.
- **HuC-3 and TAMA5:** the blocks mGBA writes.

So a Tessera `.sav` loads in VBA-M, BGB and standalone mGBA as it is, and
theirs load in Tessera.

**Save states** (`states/<game>.slotN.state`) are Tessera's own snapshot of
the whole machine. They don't move to or from other emulators. RetroArch's
states don't even move between its own cores. To carry progress across, use
the game's own save.

**Recordings** (`recordings/<game>-001.trec`) are the machine as it was and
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

**With two Game Boys linked** (the pause menu's Link cable), each player's
save and resume state go to their own folders, as if they had played alone,
so a trade stays made. They're written together whenever either game saves,
and when the cable is unplugged or the game is quit. A second
player without a profile has theirs in `players/guest`, shared by anyone who
joins that way.
The save states made while linked hold both games, and are the first
player's, under both games' names. Loading one puts both games back.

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

## What each core does with the clock

The RAM is the same in every core. The clock isn't:

| Core | `.rtc` | What it holds | Carries on from the time since |
|---|---|---|---|
| Gambatte | 8 bytes | The UNIX time when the clock read zero | Yes, always |
| SameBoy | 32 bytes | Current and latched registers, then the UNIX time they held | Yes, in its default "sync to system clock" mode |
| mGBA | 48 bytes | The VBA-M block, but it carries on from the latched registers | Yes |
| Gearboy | 48 bytes | Current and latched registers as 32-bit values, with the whole day count, then a 32-bit UNIX time that Gearboy never updates | No: its clock runs only while Gearboy does. Import takes the registers as the time when the `.rtc` file was written |

What doesn't carry over:

- **Gambatte** keeps no stopped flag and no day-overflow flag. A stopped
  clock runs again there, and the overflow flag is lost. The time itself
  comes across.
- **HuC-3 clocks** (Robopon) go to and from Gambatte only. SameBoy, mGBA and
  Gearboy don't hand theirs to RetroArch, or keep them in a form Tessera
  doesn't read yet.
- **TAMA5's clock** and **MBC6's flash** stay behind; their RAM comes
  across.
- **SameBoy** writes a 32-byte `.rtc` for every game with a battery, clock
  or not. Import ignores it for games without a clock.
- **Gearboy** stops the clock while it isn't running, and doesn't catch up
  when it loads a save. Time between exporting and starting the game in
  Gearboy doesn't count there. Import goes by when Gearboy wrote the `.rtc`
  file, so copy it in a way that keeps the file's time, or import it soon.

These were checked with a real Pokémon Crystal save, played and saved in
Tessera on Android and exported from Settings › Folders. Each core then ran
it in RetroArch for 30 seconds, and its files came back into Tessera
(2026-12-12):

- **All four** kept the save RAM byte for byte. Crystal accepted it and
  didn't reset its clock, which it does at boot without a save of its own.
- **Gambatte, SameBoy and mGBA:** the clock came back to the second.
- **Gearboy:** its clock ran only while it did, so it came back behind by
  the time between the export and the start in Gearboy. Import first
  counted Gearboy's 30 seconds twice, by trusting its time field; it now
  goes by the file's time.
