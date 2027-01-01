# What Tessera needs

The operating systems Tessera runs on, and the hardware each game system needs.

- **Game Boy, NES, Master System, Game Gear and SG-1000** games run on any
  device that can run Tessera.
- **The other systems** need a faster processor. Find yours in the
  [Android](#android-phones-and-handhelds) or [computer](#computers) table.
- **Some systems also need a BIOS file**: [which ones](#bios-files).

> **These are estimates.** They're based on the few devices Tessera has been
> tested on, so a slower device than the one listed may be enough. [How these
> were worked out](#how-these-were-worked-out) says what was measured.

## Why some systems need a fast processor

Tessera is made to be accurate: it aims to play games the way the real console
did, with the same picture, sound and timing. That takes more work than getting
close, so some systems need a faster processor here than in other emulators.

Each system is checked with real games, and with test programs where they
exist. Most systems' pages show the results, such as the [Game
Boy's](game-boy.md#accuracy).

## Operating system

Tessera is 64-bit only.

| | Oldest version | Processor | Graphics |
|---|---|---|---|
| **Windows** | Windows 10 | Intel, AMD or ARM | A driver with Vulkan |
| **macOS** | macOS 11 (Big Sur) | Apple silicon or Intel | Any Mac that runs macOS 11 |
| **Linux** | Debian 12, Ubuntu 22.04, Mint 21, or a current Fedora, openSUSE Tumbleweed or Arch | Intel, AMD or ARM | A driver with Vulkan |
| **Android** | Android 10 | ARM | Vulkan 1.1 |

Other Linux systems need glibc 2.35 or later. RHEL 9 and systems based on it
have an older one, so Tessera doesn't run there. [Installing](install.md) says
which file to download.

## Android phones and handhelds

- **Minimum:** games should run at full speed, at the console's own resolution
  and with no shader.
- **Recommended:** also leaves room for rewind, fast-forward and shaders.

Memory is the device's total.

| System | Minimum processor | Recommended processor | Memory |
|---|---|---|---|
| **Game Boy, Game Boy Color** | Any | Any | 2 GB |
| **NES, Famicom, Disk System** | Any | Any | 2 GB |
| **SG-1000** | Any | Any | 2 GB |
| **Master System, Game Gear** | Any | Any | 2 GB |
| **Genesis, Mega Drive** | Snapdragon 845 or Unisoc T618 | Snapdragon 855 | 2 GB |
| **TurboGrafx-16, PC Engine, SuperGrafx** | Snapdragon 845 or Unisoc T618 | Snapdragon 855 | 2 GB |
| **TurboGrafx-CD, PC Engine CD** | Snapdragon 845 or Unisoc T618 | Snapdragon 855 | 3 GB |
| **Neo Geo, Neo Geo CD** | Snapdragon 845 or Unisoc T618 | Snapdragon 855 | 3 GB, 4 GB recommended |
| **Game Boy Advance** | Snapdragon 845 or Unisoc T618 | Snapdragon 855 | 2 GB, 4 GB recommended |
| **Super Nintendo** | Snapdragon 845 or Unisoc T618 | Snapdragon 855 | 2 GB, 4 GB recommended |
| **PlayStation** | Snapdragon 845 or Unisoc T618 | Snapdragon 855 | 3 GB, 4 GB recommended |
| **Sega CD, Mega-CD** | Snapdragon 855 | Snapdragon 865 | 3 GB, 4 GB recommended |
| **32X** | Snapdragon 865 | Faster than a Snapdragon 865 | 3 GB, 4 GB recommended |

For **PlayStation games at 4 times the resolution**, use a Snapdragon 865 or
better.

**If your processor isn't listed,** look up its fastest core. A Cortex-A75 at 2
GHz matches the Snapdragon 845 and T618 rows, a Cortex-A76 the Snapdragon 855,
and a Cortex-A77 the Snapdragon 865. The number of cores matters little,
because a game runs mostly on one.

**Budget devices** often have only small cores (Cortex-A53 or A55). They run the
systems marked "Any". The rest may be too slow, and the Super Nintendo is.

## Computers

Any Mac with Apple silicon runs every system. For an Intel Mac, use this table.

| System | Minimum processor | Recommended processor | Memory |
|---|---|---|---|
| **Game Boy, Game Boy Color** | Any | Any | 2 GB |
| **NES, Famicom, Disk System** | Any | Any | 2 GB |
| **SG-1000** | Any | Any | 2 GB |
| **Master System, Game Gear** | Any | Any | 2 GB |
| **Genesis, Mega Drive** | Core i3 or Ryzen 3 | Core i5 or Ryzen 5 | 2 GB |
| **TurboGrafx-16, PC Engine, SuperGrafx** | Core i3 or Ryzen 3 | Core i5 or Ryzen 5 | 2 GB |
| **TurboGrafx-CD, PC Engine CD** | Core i3 or Ryzen 3 | Core i5 or Ryzen 5 | 3 GB |
| **Neo Geo, Neo Geo CD** | Core i3 or Ryzen 3 | Core i5 or Ryzen 5 | 3 GB, 4 GB recommended |
| **Game Boy Advance** | Core i3 or Ryzen 3 | Core i5 or Ryzen 5 | 2 GB, 4 GB recommended |
| **Super Nintendo** | Core i3 or Ryzen 3 | Core i5 or Ryzen 5 | 2 GB, 4 GB recommended |
| **PlayStation** | Core i3 or Ryzen 3 | Core i5 or Ryzen 5 | 3 GB, 8 GB recommended |
| **Sega CD, Mega-CD** | Core i5 or Ryzen 5 | Core i5 or Ryzen 5 | 3 GB, 4 GB recommended |
| **32X** | Core i5 or Ryzen 5 | Core i5 or Ryzen 5 | 3 GB, 4 GB recommended |

Core i5 and Ryzen 5 mean one from the last ten years.

For **PlayStation games at 4 times the resolution or more**, use any graphics
card, or a processor from the last six years or so with graphics built in.

## BIOS files

These need files that Tessera can't include:

| System | What it needs |
|---|---|
| **Neo Geo** | [`neogeo.zip`](neo-geo.md#bios) |
| **Neo Geo CD** | [`neocdz.zip` or `neocd.zip`](neo-geo.md#neo-geo-cd) |
| **Sega CD, Mega-CD** | [The BIOS for the game's region](sega-cd.md#bios) |
| **TurboGrafx-CD, PC Engine CD** | [`syscard3.pce`](turbografx.md#cd-games) |
| **Famicom Disk System** | [`disksys.rom`](nes.md#famicom-disk-system) |
| **Satellaview** | [`BS-X.bin`](super-nintendo.md#satellaview) |
| **A few dozen Super Nintendo games** | [The file for the chip in the cartridge](super-nintendo.md#games-that-need-a-chips-file) |

No other system needs one. Two PlayStation games are known to need [Sony's
BIOS](playstation.md#bios).

## How these were worked out

Speed was measured in December 2026 and January 2027 on a handheld with a
Snapdragon 865. A console draws a new picture about every 16.7 ms, so emulation
has to take less than that. The goal is 5 ms, which leaves time to draw the app
and the shaders.

| System | Time per picture, Snapdragon 865 | On its small cores |
|---|--:|--:|
| Game Boy Color | 0.8 ms | 4.0 ms |
| NES | 1.0 ms | 4.9 to 5.0 ms |
| Neo Geo | 1.4 ms | |
| TurboGrafx-16 | 1.5 ms | |
| Genesis | 1.5 to 2.7 ms | |
| Game Boy Advance | 2.6 to 4.2 ms | 14.7 to 24.6 ms |
| Super Nintendo | 2.9 to 7.7 ms | 15.0 to 26.5 ms |
| PlayStation, at its own resolution | 2.0 to 4.1 ms | 10.6 to 21.5 ms |
| Sega CD | 4.5 ms, 8.8 ms at most | |
| 32X | 4.8 to 9.1 ms, 14.6 ms at most | |

An empty space means it wasn't measured. The small cores are Cortex-A55 at 1.8
GHz.

**These are estimates:**

- **Every processor but the Snapdragon 865.** The others are placed by how fast
  their cores are next to it. A Cortex-A75 is taken to be half as fast.
- **The Genesis, TurboGrafx-16 and Neo Geo minimums.** A slower device may be
  enough.
- **The Master System, Game Gear and SG-1000.** Their speed wasn't measured.
  They're simpler machines than the Genesis, which uses the same kind of
  processor as a helper.
- **Computers.** A Ryzen 9 3900X runs games a little faster than the handheld.
  No slow PC has been tried.
- **Memory for the systems added in 0.5.0 and later.** For the others: Tessera
  uses about 150 MB on Android and 500 MB on Windows with a Game Boy game, and
  under 300 MB on Android with a PlayStation game.

The handheld also runs Game Boy Color games at full speed with the xBRZ, ScaleFX
and HQ4x shaders. Heavier RetroArch shaders haven't been timed. Developers can
find more in [Performance](../development/performance.md).

If a game is slow on hardware this page says is enough, [please report
it](troubleshooting.md#reporting-a-problem).

Next: [installing](install.md).
