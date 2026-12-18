# PlayStation saves

The formats of this system's saves. Where saves are kept, and how to move them
to and from RetroArch, is in [the guide](../../guide/saves.md).

## The save file

`<game>.sav` is the memory card in slot 1: 128 KB (131,072 bytes), as the
card holds it, with no header. Each game has its own card. DuckStation's
`.mcd` and Mednafen's and Beetle PSX's cards are the same bytes.

Loading takes the last 128 KB of a longer file, so cards with a header in
front (DexDrive's `.gme`, 3,904 bytes of it) load too; a shorter file is
refused with its size.

## RetroArch's cores

| Core | Files | What's different |
|---|---|---|
| Beetle PSX, Beetle PSX HW | `.srm`, card 1 | Nothing: the same 128 KB |
| PCSX-ReARMed | `.srm`, card 1 | Nothing: the same 128 KB |

**What doesn't carry over:** card 2, and cards a core keeps shared between
games rather than in the game's `.srm`.

**Checked:** the conversions by a unit test (`systems/psx/src/retroarch.rs`);
not yet with RetroArch's own files.
