# Genesis saves

The format of the Genesis's saves. Where saves are kept, and how to move
them to and from RetroArch, is in [the guide](../../guide/saves.md).

## The save file

`<game>.sav` is what the cartridge keeps, in one of two forms.

**Memory on a battery:** a byte for each address from the first the game's
header gives to the last. Most of these chips are on half of the 68000's bus, at
the odd addresses: their bytes are every second one, and the others are
0xFF. So 8 KiB of memory is a file of 16 KiB. A few headers leave the memory
out or get it wrong, and those games are listed
(`systems/megadrive/src/boards.rs`).

**A serial memory (EEPROM):** its bytes as they are, 128 to 8,192. The
header can't name one, so these games are listed too.

*Sonic & Knuckles* has no memory of its own: with *Sonic the Hedgehog 3* on
top, the save is that game's, kept under *Sonic & Knuckles*' name.

## RetroArch's cores

By their source, all three keep the same layout. None has been tried with a
game yet; Tessera's own saves have, [in every game with a battery that
wrote one](compatibility.md#saves).

| Core | Files | What's different |
|---|---|---|
| Genesis Plus GX | `.srm` | The end is left off after the last byte that isn't 0xFF. Loading here fills it back in |
| PicoDrive | `.srm` | The unused bytes are 0x00. Loading here makes them 0xFF |
| BlastEm | `.srm` | Nothing. A file with only the used bytes, as BlastEm keeps by itself, is taken as well |
