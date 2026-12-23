# NES saves

The formats of the NES's saves. Where saves are kept, and how to move them
to and from RetroArch, is in [the guide](../../guide/saves.md).

## The save file

`<game>.sav` is the cartridge's battery-backed PRG RAM, as it is: 8 KiB for
most games. Other NES emulators read it as it is.

## RetroArch's cores

| Core | Files | What's different |
|---|---|---|
| FCEUmm | `.srm` | Nothing: the same bytes |
| Nestopia | `.srm` | Nothing |
| Mesen | `.srm` | Nothing |
| QuickNES | `.srm` | Nothing |

**What doesn't carry over:** nothing; NES cartridges have no clock.

**Checked:** with the import and export test only
(`crates/app/src/save_transfer.rs`), not with RetroArch itself.
