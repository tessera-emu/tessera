# Changelog

What changed in each version of Tessera, for the people who use it. The
betas before 0.1.0 are on the
[releases page](https://github.com/tessera-emu/tessera/releases).

## [Unreleased]

### Added

- **NES:** NES and Famicom games play, NTSC and PAL, with up to four
  players, save states, rewind and battery saves.
- **NES:** light-gun games such as Duck Hunt. Aim and fire with the mouse, by
  tapping the picture, or with a controller's right stick and R1.
- **NES:** Arkanoid's paddle and the Oeka Kids drawing tablet work the same way.
- **NES:** Power Pad and Family Trainer games, with keys or by touch.
- **NES:** nearly every cartridge type other emulators play, with bootlegs,
  collections and homebrew that saves in its own cartridge. VS. System arcade
  games play too: Select drops a coin.
- **Library:** hacks, translations, homebrew, prototypes and demos are
  labeled, and games with the same title say what differs, such as "Japan" or
  "Rev 1". It goes by the tags in a game's file name and by folders called
  `Hacks`, `Translations` or `Homebrew`.
- **Library:** a system's games can be filtered to originals, hacks,
  translations or homebrew, and a search lists originals first.

### Changed

- **Video:** Aspect correction is now Aspect ratio: Original (the default), 4:3
  or Square. It matters to the NES; Game Boy and PlayStation games look the
  same on all three.
- **Video:** pixels come out even in width when the picture isn't a whole
  multiple of the game's.
- **Library:** a name too long for its card scrolls when the game is selected, and
  the home screen shows long names in full.

## [0.1.1] - 2026-12-22

### Fixed

- **Windows:** Tessera starts on PCs without Microsoft's Visual C++ files,
  such as a fresh install of Windows. 0.1.0 stopped there with an error about
  a missing `VCRUNTIME140.dll` or `MSVCP140.dll`.

## [0.1.0] - 2026-12-22

The first release: Game Boy, Game Boy Color and PlayStation games on
Windows, macOS, Linux and Android.

### Systems

- **Game Boy and Game Boy Color:** every licensed cartridge type, with
  clocks, rumble, tilt and the camera; Super Game Boy colors and borders; and
  two linked Game Boys side by side.
- **PlayStation:** 70 games checked. It starts games without a BIOS, draws
  3D at up to 9 times the console's resolution with steady polygons (PGXP),
  and has the DualShock's sticks and rumble, memory cards, games on several
  discs and up to eight players.

### Playing

- Save states, resuming where you left off, rewind and fast-forward.
- Cheats, recordings, and a profile with its own saves for each player.
- Shaders, and an on-screen gamepad you can arrange.
- Saves to and from RetroArch, or kept in a folder beside your games.

### The app

- One library for a controller, a keyboard, a mouse or a touch screen, with
  search, favorites and skins.
- Packages for each system: an installer, `.msi` and zip for Windows; a
  universal app for macOS; `.deb`, `.rpm`, Arch, AppImage and `.tar.gz` for
  Linux; an APK for Android.

### Known gaps

- Windows and macOS warn the first time, as the app isn't signed yet:
  [Installing](docs/guide/install.md) says what to do.
- With PGXP, a thin gap can show now and then in a few PlayStation games.

[0.1.1]: https://github.com/tessera-emu/tessera/releases/tag/v0.1.1
[0.1.0]: https://github.com/tessera-emu/tessera/releases/tag/v0.1.0
