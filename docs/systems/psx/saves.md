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

**Checked:** the conversions by a unit test (`systems/psx/src/retroarch.rs`),
and with Beetle PSX in RetroArch 1.8.2 (the core's build of 2026-12-19),
2026-12-20, with Castlevania: Symphony of the Night (USA):

- **Tessera to RetroArch:** `export-saves` wrote the card Tessera had
  formatted, and the game in Beetle PSX showed it formatted, 15 blocks free.
  (A card of zeros, for comparison, it offered to format.)
- **RetroArch to Tessera:** the game formatted a blank card in Beetle PSX,
  `import-saves` brought it in byte for byte, and the game in Tessera showed
  it formatted, 15 blocks free.

The two formatted cards match but for frame 63, the one the BIOS writes to
test a card. PCSX-ReARMed and Beetle PSX HW weren't run, since they keep the
same 128 KB. (RetroArch 1.8.2 logs "Skipping SRAM load" when it does load
the `.srm`.)
