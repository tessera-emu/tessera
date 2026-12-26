# Super Nintendo saves

The format of the Super Nintendo's saves. Where saves are kept, and how to
move them to and from RetroArch, is in [the guide](../../guide/saves.md).

## The save file

`<game>.sav` is the cartridge's battery-backed memory, as it is: 2 KiB to
32 KiB for most games, the size the game's header gives. Other Super
Nintendo emulators read it as it is.

## RetroArch's cores

| Core | Files | What's different |
|---|---|---|
| Snes9x | `.srm` | Nothing: the same bytes |
| bsnes | `.srm` | Nothing |
| Mesen-S | `.srm` | Nothing |

Checked against bsnes (2026-12-25): five games played the same 25 seconds
here and there left the same file, byte for byte, and each went on to the
same picture from the other's save. Snes9x and Mesen-S keep the same
bytes by their own accounts, and haven't been tried.

**What doesn't carry over:** nothing, for the games played so far. The
cartridges with a clock (S-RTC, SPC7110) aren't played yet; their time
will be its own file.
