# Game Boy Advance saves

The formats of the Game Boy Advance's saves. Where saves are kept, and how
to move them to and from RetroArch, is in [the guide](../../guide/saves.md).

## The save file

`<game>.sav` is what the cartridge's save chip holds, as it is:

| Chip | Size |
|---|---|
| Battery-backed RAM | 32 KiB |
| Flash | 64 or 128 KiB |
| EEPROM | 512 bytes or 8 KiB |

An EEPROM's bytes are in the order its bits go down the wire, eight bytes a
block, as mGBA, VBA-M, gpSP and VBA Next keep them. Other emulators read the file as
it is.

Which chip a game has comes from the save library's name in the game
(`systems/gba/src/save.rs`). The two sizes of EEPROM share a name: the
game's first transfer says which it is. A game that names no chip gets a
file only once it writes to where battery-backed RAM would be.

A file of another length is read as far as it fits; an empty one is
refused.

## RetroArch's cores

| Core | Files | What's different |
|---|---|---|
| mGBA | `.srm` | The same bytes. 128 KiB long when mGBA hadn't worked out the chip: cut to the chip's size coming in |
| VBA-M | `.srm` | The same bytes, the chip's size |
| gpSP | `.srm` | Always 128 KiB, the save first and `0xFF` after it: cut coming in, filled out going out |
| VBA Next | `.srm` | Always 136 KiB: 128 KiB for battery-backed RAM or Flash, then 8 KiB for an EEPROM, `0xFF` where there's nothing |

A padded file from a game with an EEPROM doesn't say which size it was: it
is taken as 512 bytes if nothing was written past them, and the import
says so.

Not here: a cartridge's clock, which none of these cores keeps in this file
under RetroArch.

The layouts were checked against saves the four cores wrote under RetroArch
on Windows (2026-12-25): a game with each chip ran in each core, and the
files had these lengths and the same bytes in these places. Those files
aren't kept, so the tests (`systems/gba/src/retroarch.rs`) use files made
to each layout.
