# What Tessera needs

The oldest operating systems Tessera runs on, and the processor, memory
and graphics each system it plays asks for. The short of it: anything that
runs Tessera plays Game Boy and NES games, and the Game Boy Advance, the Super
Nintendo and the PlayStation want a processor with at least one fast core.

## Operating system

| | Oldest version | Processor | Graphics |
|---|---|---|---|
| **Windows** | Windows 10 | 64-bit Intel or AMD, or ARM64 | A driver with Vulkan |
| **macOS** | macOS 11 (Big Sur) | Apple silicon or Intel | Metal, which every Mac that runs macOS 11 has |
| **Linux** | One with glibc 2.35: Debian 12, Ubuntu 22.04, Mint 21, current Fedora, openSUSE Tumbleweed and Arch | x86_64 or aarch64 | A driver with Vulkan |
| **Android** | Android 10 | 64-bit ARM | Vulkan 1.1 |

There is no 32-bit build for any of them. RHEL 9 and its relatives have an
older glibc, so Tessera doesn't run there. [Installing](install.md) has the
file for each.

## For each system

"Enough" plays every game tried at full speed, at the console's own
resolution and with no shader. "Recommended" leaves room for rewind,
fast forward, shaders and a higher resolution where the system has one.

| System | Enough | Recommended |
|---|---|---|
| **Game Boy, Game Boy Color** | Any processor Tessera runs on, 2 GB of memory, any graphics Tessera runs on | The same |
| **NES, Famicom, Disk System** | Any processor Tessera runs on, 2 GB of memory, any graphics Tessera runs on | The same |
| **Game Boy Advance** | A processor with a fast core: Cortex-A75 at 2 GHz or better on ARM, any Core i3 or Ryzen 3 on a PC. 2 GB of memory | Cortex-A77 or better (Snapdragon 855 or 865 and later), any Core i5 or Ryzen 5 of the last ten years, any Apple silicon. 4 GB of memory |
| **Super Nintendo** | The Game Boy Advance's | The Game Boy Advance's |
| **32X** | The Game Boy Advance's recommended processor, and 3 GB of memory | Any Core i5 or Ryzen 5 of the last ten years, any Apple silicon. A handheld faster than a Snapdragon 865 |
| **PlayStation** | The Game Boy Advance's, and 3 GB of memory | The Game Boy Advance's recommended processor, and 4 GB of memory on Android or 8 GB on a computer. For 3D at 4 times the resolution or more: Adreno 650 or better on Android; on a computer any graphics card, or the graphics built into a processor of the last six years or so |

A phone or tablet whose cores are all small ones (Cortex-A53 or A55, as
in most budget devices) plays the Game Boy and the NES, but not every Game
Boy Advance or PlayStation game at full speed, and no Super Nintendo game:
see the slow cores below.

Tessera emulates a console on one core, so it's how fast a processor's
best core is that counts, not how many it has.

## What that's based on

Measured, in December 2026, on a handheld with a Snapdragon 865: a minute
of each game with no window, so emulation alone, first held to the chip's
fast cores (Cortex-A77, 2.4 to 2.8 GHz) and then to its slow ones
(Cortex-A55, 1.8 GHz). A console draws a frame every 16.7 ms, so that's
the most a frame may take, with the app's own drawing on top. Tessera
aims for 5 ms or less of emulation on that handheld
([the budgets](../ROADMAP.md)).

| System | Games | Fast cores | Slow cores |
|---|---|--:|--:|
| Game Boy Color | *Pokémon Crystal* | 0.8 ms | 4.0 ms |
| NES | *Mega Man 2*, *Super Mario Bros. 3* | 1.0 ms | 4.9 to 5.0 ms |
| Game Boy Advance | *Metroid Fusion*, *Pokémon Emerald* | 2.6 to 4.2 ms | 14.7 to 24.6 ms |
| Super Nintendo, no chip | *Super Metroid*, *Chrono Trigger*, *Donkey Kong Country* | 3.1 to 3.4 ms | 15.7 to 17.5 ms |
| Super Nintendo, with a chip | *Super Mario Kart*, *Kirby Super Star* | 2.9 to 5.0 ms | 15.0 to 26.5 ms |
| 32X, before its picture and sound were added | *Doom*, *Virtua Racing Deluxe*, *Knuckles' Chaotix* and three more | 8.7 to 10.1 ms | not measured |
| PlayStation, software renderer | *Rayman*, *Crash Bandicoot* | 2.0 to 4.1 ms | 10.6 to 21.5 ms |

On the slow cores *Pokémon Emerald*, *Crash Bandicoot*, *Kirby Super Star*
and one of the Super Nintendo games with no chip take longer than a frame
lasts, and the others leave too little for drawing. A few Super Nintendo
games with an SA-1 chip take up to 7.7 ms on the fast cores
([which](../systems/snes/README.md#what-it-needs)).

- **Other processors** in the table above are placed by how fast one of
  their cores is next to those two. Nothing slower than the Cortex-A55
  and nothing between it and the Cortex-A77 has been tried, so "Cortex-A75
  at 2 GHz" is an estimate: about half the Cortex-A77's speed, which
  would put the slowest game here at 8 ms or so.
- **Computers.** A desktop with a Ryzen 9 3900X runs these a little
  faster than the handheld's fast cores, and has had no trouble with
  anything. No slow PC has been tried.
- **Memory.** Tessera itself holds about 150 MB on Android and 500 MB on
  Windows with a Game Boy game running, and under 300 MB on Android with
  a PlayStation game and its rewind, which keeps at most 128 MB. The
  figures in the table are for the whole device, with the operating
  system.
- **Graphics.** The 2D systems ask almost nothing of it. The handheld's
  Adreno 650 holds full speed with the xBRZ, ScaleFX and HQ4x upscalers
  on a Game Boy Color game, and with the PlayStation's 3D at 4 times the
  resolution. Heavier RetroArch shader presets haven't been timed.
  [Performance](../development/performance.md) has the app's own
  numbers.

If a game is slow on hardware this page says is enough,
[report it](troubleshooting.md).

Next: [installing](install.md).
