<p align="center"><img src="assets/icons/tessera.svg" width="96" alt="Tessera icon"></p>

# Tessera

One app for the games of many consoles. Tessera plays **Game Boy**, **Game Boy
Color**, **Game Boy Advance**, **NES**, **Super Nintendo**, **PlayStation**,
**Genesis**, **Sega CD**, **32X**, **Master System**, **Game Gear**,
**SG-1000**, **TurboGrafx-16** and **Neo Geo** games on Windows, macOS, Linux
and Android, with more systems to come.

**[Download](https://github.com/tessera-emu/tessera/releases/latest)** ·
**[Install](docs/guide/install.md)** ·
**[Getting started](docs/guide/getting-started.md)** ·
**[Requirements](docs/guide/requirements.md)** ·
[Changelog](CHANGELOG.md)

![Tessera's Home screen, with the last game played and the ones to continue](docs/images/ui/01-home.png)

## What it does

- **Made to be accurate:** Tessera aims to play games the way the real console
  did, with the same picture, sound and timing. That takes a [faster
  processor](docs/guide/requirements.md) than some other emulators need.
- **One library** for every system, made for a controller, a keyboard, a
  mouse or a touch screen.
- **PlayStation games drawn sharper,** at up to 9 times the console's
  resolution, without the shaking polygons. No BIOS needed.
- **Pick up where you left off:** games resume where you stopped them, and have
  ten save states each, rewind and fast-forward.
- **Your saves move with you,** to and from RetroArch, or on a card beside
  your games.
- **Play together:** player profiles, two linked Game Boys side by side, and
  up to eight controllers on the PlayStation.
- **Make it yours:** shaders, skins, cheats, and every button can be changed.

| | |
|---|---|
| ![The library as a grid of games](docs/images/ui/02-library.png) | ![The pause menu over a game](docs/images/ui/06-pause-menu.png) |

<sub>The games shown are [dmg-acid2](https://github.com/mattcurrie/dmg-acid2)
by Matt Currie (MIT) and [Libbet and the Magic
Floor](https://github.com/pinobatch/libbet) by Damian Yerrick (zlib). Neither
is included.</sub>

## What it plays

| System | Status | |
|---|---|---|
| [Game Boy, Game Boy Color](docs/guide/game-boy.md) | Playable: passes every accuracy test it runs | [80 games checked](docs/systems/gb/compatibility.md) |
| [PlayStation](docs/guide/playstation.md) | Playable: 3D at up to 9× the resolution | [70 games checked](docs/systems/psx/compatibility.md) |
| [NES, Famicom, Famicom Disk System](docs/guide/nes.md) | Playable: passes all of AccuracyCoin's tests | [1,391 games start](docs/systems/nes/test-roms.md#games) |
| [Game Boy Advance](docs/guide/game-boy-advance.md) | Playable: with the handheld's BIOS or without | [1,543 games start](docs/systems/gba/compatibility.md) |
| [Super Nintendo, Super Famicom](docs/guide/super-nintendo.md) | Playable: with every chip a cartridge was sold with | [All but 4 of 1,781 games start](docs/systems/snes/compatibility.md) |
| [Genesis, Mega Drive](docs/guide/genesis.md) | Playable, and new: three and six buttons, the mouse and light guns | [1,141 files run](docs/systems/megadrive/compatibility.md) |
| [Sega CD, Mega-CD](docs/guide/sega-cd.md) | Playable, and new: needs the console's BIOS | |
| [32X](docs/guide/32x.md) | Playable, and new: needs a faster device | |
| [Master System, Game Gear](docs/guide/master-system.md) | Playable, and new: with FM sound and 3-D games | [885 files run](docs/systems/mastersystem/compatibility.md) |
| [TurboGrafx-16, PC Engine, SuperGrafx and CD](docs/guide/turbografx.md) | Playable, and new: with five players and the six-button pad; CD games need a System Card | [1,296 cards and 374 discs run](docs/systems/pcengine/compatibility.md) |
| [Neo Geo, Neo Geo CD](docs/guide/neo-geo.md) | Playable, and new: in the arcade, at home or on CD; needs the BIOS | [119 games start](docs/systems/neogeo/compatibility.md) |
| [SG-1000, SC-3000](docs/guide/sg-1000.md) | Playable, and new: with the SC-3000's keyboard | [90 games run](docs/systems/sg-1000/compatibility.md) |

The goal is every major console from the 8-bit era up to the PS3 and Xbox 360:
see [which systems are next](docs/guide/roadmap.md).

## Help

- [Controls](docs/guide/controls.md), [saves](docs/guide/saves.md) and
  [troubleshooting](docs/guide/troubleshooting.md)
- [What Tessera needs](docs/guide/requirements.md): operating systems, hardware
  and BIOS files for each system
- [Report a problem](https://github.com/tessera-emu/tessera/issues)

## Working on Tessera

It's written in Rust, as one codebase. It doesn't run other emulators' cores.
[Building](docs/development/building.md) has the requirements and the layout,
[adding a system](docs/systems/adding-a-system.md) is the checklist for a new
one, and [docs](docs/README.md) lists everything else.

## Support

If you'd like to support Tessera's development, you can do so on
[Patreon](https://www.patreon.com/packetthrower).

## Legal

Tessera is free software: you can redistribute it and change it under the
terms of the GNU General Public License, version 3 or (at your option) any
later version; see [LICENSE](LICENSE). Every release package also carries
`THIRD-PARTY-LICENSES.txt`, the licenses of the crates and other code
built into it (`packaging/stage.sh licenses`, from `about.toml`).

Tessera comes with no games, keys or console makers' firmware: use dumps of
hardware and software you own. For the PlayStation it includes
[OpenBIOS](https://github.com/pcsx-redux/nugget/tree/main/openbios), a free
replacement BIOS under the MIT license.

The shaders that come with Tessera are RetroArch presets by their
authors, from [libretro/slang-shaders](https://github.com/libretro/slang-shaders);
see [crates/app/shaders/CREDITS.md](crates/app/shaders/CREDITS.md) for who
wrote each and under which license.

The app's fonts are [Chakra Petch](https://github.com/m4rc1e/Chakra-Petch),
[Inter](https://github.com/rsms/inter) and
[Space Grotesk](https://github.com/floriankarsten/space-grotesk), all under
the SIL Open Font License 1.1; the licenses are in
[crates/app/fonts](crates/app/fonts).
