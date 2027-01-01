# TurboGrafx-16 and PC Engine saves

The format of this system's saves. Where saves are kept, and how to move them
to and from RetroArch, is in [the guide](../../guide/saves.md).

## The save file

`<game>.sav` is the console's 2,048 bytes of save memory as they are, one file
for each game. It came with the CD add-on, and cards that save use it too.

It starts with `HUBM` and the addresses where the memory ends and where the
next save goes, as a System Card leaves it when it's empty. Each game's entry
follows, with its name in it. Tessera starts a new one like that, and writes a
file only once a game has changed it.

A CD game that saves to the Memory Base 128 has that box's 131,072 bytes after
the first 2,048, from the first time something is written there. Each game has
a box of its own.

## RetroArch's cores

| Core | Files | What's different |
|---|---|---|
| Beetle PCE Fast, Beetle PCE, Beetle SuperGrafx | `.srm` | The same. For *Populous* (Japan), the 32 KB on its card instead, which isn't taken: the card had no battery |
| Geargrafx | `.srm` | The same |

**What doesn't carry over:** save states, the Memory Base 128's part, and the saves of other games in the
same file, which another emulator may keep together: they come along unseen.

**Checked:** the conversion, by the unit tests in
`systems/pcengine/src/retroarch.rs`, and the sizes in each core's source. No
save has been taken to a core and back yet.
