# NES saves

The formats of the NES's saves. Where saves are kept, and how to move them
to and from RetroArch, is in [the guide](../../guide/saves.md).

## The save file

`<game>.sav` is the cartridge's battery-backed PRG RAM, as it is: 8 KiB for
most games. Other NES emulators read it as it is.

Some boards have memory of their own that the battery keeps, which comes
after the RAM, if there is any:

| Board | What's kept |
|---|---|
| Namco 163 | The sound chip's 128 bytes |
| Bandai FCG (16, 157, 159) | The serial memory's 256 or 128 bytes, or both for the Datach game with two |
| Taito X1-005 and X1-017 | The chip's 128 bytes or 5 KiB, in place of RAM |

## Disks

A Famicom Disk System game saves to its disk. `<game>.sav` is the whole disk
as the drive's head finds it: each side from the outside in, with the gaps,
start marks and checksums between its blocks, one side after another. The
game's own file is never changed. Other emulators keep a disk's changes their
own ways (Mesen as a patch), and those aren't read.

## RetroArch's cores

| Core | Files | What's different |
|---|---|---|
| FCEUmm | `.srm` | Nothing: the same bytes |
| Nestopia | `.srm` | Nothing |
| Mesen | `.srm` | Nothing |
| QuickNES | `.srm` | Nothing |

**What doesn't carry over:** NES cartridges have no clock, so nothing for
games that save in RAM. The boards above haven't been checked: a core may keep
their memory in another order or file.

**Checked:** with the import and export test only
(`crates/app/src/save_transfer.rs`), not with RetroArch itself.
