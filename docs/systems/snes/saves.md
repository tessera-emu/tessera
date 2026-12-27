# Super Nintendo saves

The format of the Super Nintendo's saves. Where saves are kept, and how to
move them to and from RetroArch, is in [the guide](../../guide/saves.md).

## The save file

`<game>.sav` is the cartridge's battery-backed memory, as it is: 2 KiB to
32 KiB for most games, the size the game's header gives. Other Super
Nintendo emulators read it as it is.

A cartridge with a clock (*Daikaijuu Monogatari II*'s S-RTC, *Tengai
Makyou Zero*'s beside its SPC7110) has 16 bytes more after the memory:
eight of the clock's registers, as bsnes keeps them, and the time of
saving in seconds since 1970, low byte first. When the save is loaded
the clock is put forward by the time since, unless the game had stopped
or paused it, as *Tengai Makyou Zero*'s check of its battery does. A
save without those bytes is taken too, and the clock left as it was.

## RetroArch's cores

| Core | Files | What's different |
|---|---|---|
| Snes9x | `.srm` | Nothing: the same bytes |
| bsnes | `.srm`, `.rtc` | Nothing in the memory. A clock's 16 bytes are bsnes's `.rtc` file |
| Mesen-S | `.srm` | Nothing |

Checked against bsnes (2026-12-25): five games played the same 25 seconds
here and there left the same file, byte for byte, and each went on to the
same picture from the other's save. Snes9x and Mesen-S keep the same
bytes by their own accounts, and haven't been tried.

**What doesn't carry over:** a clock's time to and from Snes9x and
Mesen-S, whose clock files are in forms of their own: the memory goes
across and the game asks for the time again. *Tengai Makyou Zero*'s
clock has been kept and loaded here, and its own check passes; the
bytes haven't been given to bsnes or taken from it.
