# Master System and Game Gear saves

The format of these systems' saves. Where saves are kept, and how to move
them to and from RetroArch, is in [the guide](../../guide/saves.md).

## The save file

`<game>.sav` is what the cartridge keeps, in one of two forms:

- **Memory on a battery:** 32,768 bytes, the most a cartridge can switch
  in. Most have 8 KB, at the start. A game has a save once it turns the
  memory on.
- **A serial memory:** its 128 bytes as they are, in five Game Gear baseball
  games (*World Series Baseball*, *World Series Baseball '95*, *The Majors:
  Pro Baseball*, *Pro Yakyuu GG League* and *'94*).

## RetroArch's cores

| Core | Files | What's different |
|---|---|---|
| Genesis Plus GX | `.srm` | The end is left off after the last byte that isn't 0xFF. Loading here fills it back in |
| PicoDrive | `.srm` | Shorter. Loading here fills it in with 0xFF |

**What doesn't carry over:** save states, and which of the other cores'
settings you had.

**Checked:** the conversion, by the unit tests in
`systems/mastersystem/src/retroarch.rs`. No save has been taken to a core and
back yet.
