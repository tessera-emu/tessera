# Changelog

What changed in each version of Tessera, for the people who use it. The
betas before 0.1.0 are on the
[releases page](https://github.com/tessera-emu/tessera/releases).

## [Unreleased]

### Added

- **TurboGrafx-16 and PC Engine:** cards play, SuperGrafx ones too, with saves,
  save states and rewind, for up to five players. Use a pad with two, three or
  six buttons, or the mouse. No BIOS is needed.
- **TurboGrafx-CD and PC Engine CD:** games play from `.chd` and `.cue`, with
  CD audio, speech and the Arcade Card. They need a System Card
  (`syscard3.pce`) in the BIOS folder.
- **Neo Geo:** cartridge games play, from `.zip` archives as MAME names them or
  `.neo`, as on the arcade machine or the home console, with saves, save states
  and rewind. There's a panel for the mahjong games, and four can play *Kizuna
  Encounter*. They need a BIOS (`neogeo.zip`). This system is new, so some
  games may have problems.
- **Neo Geo CD:** discs play from `.chd` and `.cue`, with their music, on any
  of the three consoles, and load faster than they did. They need a BIOS
  (`neocdz.zip` or `neocd.zip`). Only one game has been tried.
- **Console names:** Settings › General has a choice of TurboGrafx or PC Engine
  for NEC's consoles, and of Genesis or Mega Drive for Sega's.
- **The left stick** also works as the D-pad, on consoles whose controllers had
  no stick.
- **Look for games now** in Settings › Folders. With **Look for new games** set to
  "Only when I ask", Tessera doesn't search your folders by itself, which helps
  with a slow card or network folder.

### Changed

- **Settings are easier to change by touch:** short choices show side by side,
  longer ones open in a list, and numbers have a slider. On a controller, Left
  and Right still change a setting, and A opens its list.

### Fixed

- Home and the systems stay smooth while Tessera looks for games.

## [0.5.0] - 2026-12-31

Sega's consoles, from the SG-1000 to the 32X, and one Tessera folder for
your saves and settings.

### Added

- **Genesis and Mega Drive:** games from the Americas, Japan and Europe
  play, with saves, save states, rewind and cheats (Game Genie and Pro
  Action Replay). No BIOS is needed.
- **Genesis:** *Virtua Racing* with its own processor, *Sonic & Knuckles*
  with another game on top, and Codemasters' cartridges with two more
  ports.
- **Genesis:** three-button and six-button pads, up to five players with an
  adapter, the mouse, and the Menacer and Justifier light guns, aimed with
  a mouse, a finger or the right stick.
- **Genesis:** settings for the region, the controllers, and the first or
  the later console's sound.
- The core is new, and few of its games have been played for long: expect
  one now and then that goes wrong.
- **Sega CD and Mega-CD:** games from the Americas, Japan and Europe play,
  with saves, a memory cartridge, save states and rewind. They need the BIOS
  of their region. The core is new: expect a game now and then that goes
  wrong.
- **Genesis with a Sega CD:** cartridge games that play their music from a
  disc do so, with the disc beside the game under the same name.
- **32X:** games from the Americas, Japan and Europe play, with saves, save
  states, rewind and cheats. No BIOS is needed. The core is new, and needs a
  faster device than the Genesis does.
- **Library:** when finding your games takes more than a moment, a line at
  the bottom of the screen says how far it is, and a notice says how many
  new games were added.
- **SG-1000:** games for Sega's first console play, with save states and
  rewind. No BIOS is needed.
- **SG-1000:** programs for the SC-3000 (`.sc` files), the same console with
  a keyboard. Type on your own, or on one on the screen.
- **Master System and Game Gear:** games from every region play, with saves,
  save states, rewind and cheats (Game Genie and Pro Action Replay). No BIOS
  is needed.
- **Master System:** the FM sound of Japan's console, the Light Phaser, the
  paddle and the Sports Pad, and 3-D games without the flicker.
- **Game Gear:** two of them side by side over a link cable, for the games
  with a mode for it.
- **Master System and Game Gear:** the console's boot ROM can run first, if
  you have it.

### Changed

- **Quitting a game** goes back to where you started it: Home, the library or
  your search, on the same game.
- **Library:** B (Esc) goes to the top of the list first, and to Home from
  there.
- **Button hints:** the bottom of each screen shows more of what the buttons
  do, such as jumping by letter, favorites and settings.
- **Search:** Up from the keys or the games goes to the button that picks the
  system. The shoulder buttons change it from anywhere, as before.
- **Search:** what you type is in a box of its own, with the button that
  clears it.
- **Search on Android:** with a controller, the system's keyboard no longer
  covers Tessera's letters.
- **Library:** the row of systems starts where the games do, and always shows
  the chosen system in full.
- **Settings:** Folders is a page in the list now, and BIOS files has one of
  its own. Every page has an icon, and its rows are in groups with headings.
  Opened from a game, Systems starts on the system you're playing.
- **Saves:** saves, states, screenshots, cheats and recordings are in a
  folder for each system, so games of one name on two systems no longer
  share a save, a favorite or their settings. Files you have are moved
  there. An older Tessera won't find them after that.
- **Settings:** controls, picture, shaders and each game's settings are in a
  file of their own, `settings.toml`. They're with the saves, and go along to
  another device, with players, shaders and skins. The
  window and the sound device stay on each. An older Tessera starts with
  its usual settings after that; yours are in `config.toml.bak`.
- **Setup at the first start:** asks where you want your Tessera folder, where
  your games are and where your BIOS files are. It works with a controller,
  touch, or a mouse and keyboard, and any page can be skipped. A card with a
  Tessera folder from another device is offered first, and usually needs
  nothing more. Settings › Folders › **Go through setup** asks again.
- **Android:** the game and BIOS folders on a card go with its Tessera folder,
  so another handheld finds them without picking them again. That handheld
  needs "All files access".
- **Tessera folder:** one row in Settings › Folders says where your saves and
  settings are, and moves them beside your games, to any folder on a computer,
  or back. It replaces "Keep saves with the games" and the folder for saves;
  if you used either, your folder stays where it is. Two folders can be
  combined, keeping the newer of two files and the other as `.bak`.
- **Tessera folder:** with its card taken out, even during a game, saves go
  on the device, and move to the folder when it's back. When two devices save
  the same game in one folder, both saves are kept.
- **Android:** the files in a BIOS folder are found before the games are read,
  not after, which could take minutes in a large library.
- **Library:** a game with an `.m3u` playlist shows once, whatever its discs
  are called. Its saves go by the playlist's name.
- **Game Boy Advance:** games take about a fifth less of the processor on a
  computer and a third less on Android, with the same picture.
- **Genesis and Sega CD:** a Pro Action Replay code for a byte works with
  four digits after the colon too, as many are written.
- **Android:** most games take between a tenth and a quarter less of the
  processor, which helps slower devices the most.

### Fixed

- **Search:** Enter on a keyboard starts the chosen game.
- **BIOS folders:** large ones, or ones on a network, hold up starting a game
  and the settings much less.

## [0.4.0] - 2026-12-28

Super Nintendo games, the Satellaview, and a new look.

### Added

- **Super Nintendo:** Super Nintendo and Super Famicom games play, at 60 Hz
  and 50 Hz, with saves, save states, rewind and cheats (Game Genie and
  Pro Action Replay).
- **Super Nintendo:** every chip a cartridge was sold with: the Super FX,
  the SA-1, the DSPs, the CX4, the S-DD1, the SPC7110, the OBC1, Seta's
  chips and both clocks. A few dozen games need their chip's file in the
  BIOS folder, and say which when it's missing.
- **Super Nintendo:** five players with the multitap, the mouse, and the
  Super Scope and Justifier, aimed with a mouse, a finger or the right
  stick. Five players and the light guns haven't been played by hand yet:
  expect problems.
- **Super Nintendo:** settings for the region and for cropping the
  picture of the few games that draw 239 lines.
- **Satellaview:** the Super Famicom add-on's downloads (`.bs`) play, as a
  system of their own in the library. They need the BS-X cartridge's file
  (`BS-X.bin`) in the BIOS folder. The satellite tells the time and
  nothing else: the games that waited for its voice and music play
  without them, and the ones that follow its clock find it at six in the
  evening each time they start, or *BS Zelda no Densetsu* just before
  Link can move. A Broadcast clock setting starts it at another time.
- **Super Nintendo:** a Memory pack setting for the cartridges with a slot
  for a Satellaview memory pack, such as *RPG Tsukuru 2* and *Sound Novel
  Tsukuru*.
- **Saves:** Super Nintendo saves move to and from RetroArch's bsnes,
  Snes9x and Mesen-S cores (checked against bsnes).
- **Guide:** what Tessera needs to run: the oldest operating systems, and
  the hardware each system asks for.
- **Shaders:** choosing one shows it on a picture from your saves when no
  game is running.

### Changed

- **A new look,** the same on a computer, a TV, a handheld and a phone.
  Home, Library, Search and Settings are always at the left, or along the
  bottom of an upright screen, and who's playing is beside them. Home has
  the game to resume, the ones before it and your systems. Y, or a game's
  "…", opens its options.
- **Skins:** the look before this one and the Library skin are now skins to
  install, in [tessera-emu/skins](https://github.com/tessera-emu/skins). If
  you used Library, Tessera starts with the new look.

### Fixed

- **macOS:** quitting with ⌘Q, from the menu or from the Dock saves where
  you are in the game, as closing the window does.
- **Linux:** another program on the computer could cut Tessera off from the
  desktop's services, by a flaw in a library it uses (RUSTSEC-2026-0724).

## [0.3.0] - 2026-12-25

Game Boy Advance games.

### Added

- **Game Boy Advance:** games play, with every kind of save, save states,
  rewind and cheats (GameShark, Action Replay and CodeBreaker).
- **Game Boy Advance:** no BIOS is needed. With the handheld's own
  (`gba_bios.bin`) a game starts with its startup animation, and two
  Japanese games that use its sound driver play.
- **Game Boy Advance:** cartridges with something extra: the clock, the
  sunlight sensor, rumble, and tilt and turning on a stick.
- **Game Boy Advance:** two to four players on one screen by link cable or
  Wireless Adapter, and a player with no cartridge can join a game that
  shares itself. This hasn't been played by hand yet: expect problems.
- **Game Boy Advance:** settings for the screen's own colors and for frame
  blending.
- **Saves:** Game Boy Advance saves move to and from RetroArch's mGBA,
  VBA-M, gpSP and VBA Next cores.

### Fixed

- **Game Boy:** the processor and sprite memory behave as the console's do
  while sprite memory is being copied, a Game Boy Color's unused registers
  read as they should, and memory starts uncleared as a console's does.

## [0.2.0] - 2026-12-24

NES and Famicom games, and the Famicom Disk System.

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
- **Famicom Disk System:** disks play, `.fds` and `.qd`, with the Disk
  System's BIOS. They save as they did, and the side a game asks for goes in
  by itself.
- **Library:** games in `.7z` archives open, as `.zip` ones do.
- **Android:** a BIOS folder can be picked, and its files are used where they
  are.
- **Installing:** Homebrew on macOS and Linux, and Scoop on Windows.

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

[0.5.0]: https://github.com/tessera-emu/tessera/releases/tag/v0.5.0
[0.4.0]: https://github.com/tessera-emu/tessera/releases/tag/v0.4.0
[0.3.0]: https://github.com/tessera-emu/tessera/releases/tag/v0.3.0
[0.2.0]: https://github.com/tessera-emu/tessera/releases/tag/v0.2.0
[0.1.1]: https://github.com/tessera-emu/tessera/releases/tag/v0.1.1
[0.1.0]: https://github.com/tessera-emu/tessera/releases/tag/v0.1.0
