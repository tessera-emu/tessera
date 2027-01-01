# Systems

Every system Tessera may cover, keyed by its ES-DE folder name.

**Folders follow ES-DE.** The ROM folder for a system is the folder name ES-DE
creates for it (`ROMs/<folder>`), even for systems Tessera doesn't run yet. The
library already reads ES-DE folders (`crates/loader/src/systems.rs`), so one ROM
tree serves both apps. A system's ID in Tessera (config keys, `bios/<id>/`)
uses the same name: `gb` today, which runs `gbc` games too.

**The emulation list starts from RetroArch.** The first table holds the
154 systems ES-DE launches with at least one RetroArch core; that's the pool
Tessera's own cores are picked from. The second table holds the 41 folders
ES-DE creates with no RetroArch core (standalone emulators, game engines, PC
launchers); the folder names still apply if Tessera ever covers one.

Source: ES-DE's `resources/systems/linux/es_systems.xml` (master, fetched
2026-12-09). The Windows and macOS files list the same systems and cores.
Cores are libretro core names (`gambatte` is `gambatte_libretro`).

Systems with documents of their own: the [Game Boy](gb/README.md) and the
[PlayStation](psx/README.md). To build one, see
[Adding a system](adding-a-system.md).

The Tessera column follows `docs/ROADMAP.md`; blank means it has no phase
yet. [Which systems Tessera plays](../guide/roadmap.md) has the order for those
meant to come.

## With a RetroArch core (154)

| Folder | System | RetroArch cores | Tessera |
|---|---|---|---|
| `3do` | 3DO Interactive Multiplayer | opera |  |
| `amiga` | Commodore Amiga | puae, puae2021, fsuae, amiberry |  |
| `amiga1200` | Commodore Amiga 1200 | puae, puae2021, fsuae, amiberry |  |
| `amiga600` | Commodore Amiga 600 | puae, puae2021, fsuae, amiberry |  |
| `amigacd32` | Commodore Amiga CD32 | puae, puae2021, amiberry |  |
| `amstradcpc` | Amstrad CPC | cap32, crocods |  |
| `apple2` | Apple II | applewin, mame |  |
| `apple2gs` | Apple IIGS | mame |  |
| `arcade` | Arcade | mame, mame2010, mame2003_plus, mame2003, mame2000, hbmame, fbneo, fbalpha2012, geolith, flycast, kronos, dice, supermodel |  |
| `arcadia` | Emerson Arcadia 2001 | amiarcadia, mame |  |
| `arduboy` | Arduboy Miniature Game System | arduous, ardens |  |
| `astrocde` | Bally Astrocade | mame |  |
| `atari2600` | Atari 2600 | stella, stella2014, stella2023, tia |  |
| `atari5200` | Atari 5200 | a5200, atari800 |  |
| `atari7800` | Atari 7800 ProSystem | prosystem, mame |  |
| `atari800` | Atari 800 | atari800 |  |
| `atarijaguar` | Atari Jaguar | virtualjaguar |  |
| `atarijaguarcd` | Atari Jaguar CD | virtualjaguar |  |
| `atarilynx` | Atari Lynx | handy, mednafen_lynx, gearlynx, holani |  |
| `atarist` | Atari ST | hatari, hatari2014 |  |
| `atarixe` | Atari XE | atari800 |  |
| `atomiswave` | Sammy Corporation Atomiswave | flycast |  |
| `bbcmicro` | Acorn Computers BBC Micro | b2 |  |
| `c64` | Commodore 64 | vice_x64sc, vice_x64, vice_xscpu64, vice_x128, frodo |  |
| `cdimono1` | Philips CD-i | same_cdi, cdi2015 |  |
| `cdtv` | Commodore CDTV | puae, puae2021, amiberry |  |
| `chailove` | ChaiLove Game Engine | chailove |  |
| `channelf` | Fairchild Channel F | freechaf, mame |  |
| `colecovision` | Coleco ColecoVision | bluemsx, gearcoleco, jollycv, blastem |  |
| `consolearcade` | Console Arcade Systems | mame, flycast, kronos, dolphin |  |
| `cps` | Capcom Play System | mame, mame2010, mame2003_plus, mame2003, mame2000, fbneo, fbalpha2012, fbalpha2012_cps1, fbalpha2012_cps2, fbalpha2012_cps3 |  |
| `cps1` | Capcom Play System I | mame, mame2010, mame2003_plus, mame2003, mame2000, fbneo, fbalpha2012, fbalpha2012_cps1 |  |
| `cps2` | Capcom Play System II | mame, mame2010, mame2003_plus, mame2003, mame2000, fbneo, fbalpha2012, fbalpha2012_cps2 |  |
| `cps3` | Capcom Play System III | mame, mame2010, mame2003_plus, mame2003, mame2000, fbneo, fbalpha2012, fbalpha2012_cps3 |  |
| `crvision` | VTech CreatiVision | jollycv, mame |  |
| `daphne` | Daphne Arcade LaserDisc Emulator | mame, dirksimple |  |
| `doom` | Doom | prboom, boom3, boom3_xp |  |
| `dos` | DOS (PC) | dosbox_pure, dosbox_core, dosbox_svn, virtualxt |  |
| `dreamcast` | Sega Dreamcast | flycast |  |
| `easyrpg` | EasyRPG Game Engine | easyrpg |  |
| `famicom` | Nintendo Family Computer | mesen, mesen2, nestopia, fceumm, quicknes, rustynes | Playable ([the NES](nes/README.md), Phase 6, second) |
| `fba` | FinalBurn Alpha | fbalpha2012, fbalpha2012_neogeo, fbalpha2012_cps1, fbalpha2012_cps2, fbalpha2012_cps3 |  |
| `fbneo` | FinalBurn Neo | fbneo |  |
| `fds` | Nintendo Famicom Disk System | mesen, mesen2, nestopia, fceumm, rustynes | Playable ([the NES](nes/README.md), Phase 6, second) |
| `fmtowns` | Fujitsu FM Towns | mame |  |
| `gamate` | Bit Corporation Gamate | mame |  |
| `gameandwatch` | Nintendo Game and Watch | mame, gw |  |
| `gamecom` | Tiger Electronics Game.com | mame |  |
| `gamegear` | Sega Game Gear | genesis_plus_gx, genesis_plus_gx_wide, gearsystem, smsplus, picodrive, blastem, mesen2 | Phase 6, fifth: playable (2026-12-29) ([its README](mastersystem/README.md)) |
| `gb` | Nintendo Game Boy | gambatte, sameboy, gearboy, tgbdual, DoubleCherryGB, irogb, mesen-s, mesen2, bsnes, mgba, vbam, skyemu | In progress (the Game Boy, Phases 1–5) |
| `gba` | Nintendo Game Boy Advance | mgba, vbam, vba_next, gpsp, noods, skyemu, mesen2 | Phase 6, third: playable, with the handheld's BIOS or without ([its README](gba/README.md)) |
| `gbc` | Nintendo Game Boy Color | gambatte, sameboy, gearboy, tgbdual, DoubleCherryGB, irogb, mesen-s, mesen2, bsnes, mgba, vbam, skyemu | Phase 4 (Game Boy Color) |
| `gc` | Nintendo GameCube | dolphin |  |
| `genesis` | Sega Genesis | genesis_plus_gx, genesis_plus_gx_wide, picodrive, blastem, clownmdemu | Phase 6, fourth: playable (2026-12-29) ([its README](megadrive/README.md)) |
| `gmaster` | Hartung Game Master | mame |  |
| `gx4000` | Amstrad GX4000 | cap32, crocods |  |
| `intellivision` | Mattel Electronics Intellivision | freeintv, mame |  |
| `j2me` | Java 2 Micro Edition (J2ME) | squirreljme |  |
| `laserdisc` | LaserDisc Games | mame, dirksimple |  |
| `lcdgames` | LCD Handheld Games | mame, gw |  |
| `lowresnx` | LowRes NX Fantasy Console | lowresnx |  |
| `lutro` | Lutro Game Engine | lutro |  |
| `macintosh` | Apple Macintosh | minivmac |  |
| `mame` | Multiple Arcade Machine Emulator | mame, mame2010, mame2003_plus, mame2003, mame2000, hbmame, fbneo, fbalpha2012, geolith, flycast, kronos, dice, supermodel |  |
| `mark3` | Sega Mark III | genesis_plus_gx, genesis_plus_gx_wide, smsplus, gearsystem, picodrive, blastem, mesen2 | Phase 6, fifth: with `mastersystem` |
| `mastersystem` | Sega Master System | genesis_plus_gx, genesis_plus_gx_wide, smsplus, gearsystem, picodrive, blastem, mesen2 | Phase 6, fifth: playable (2026-12-29) ([its README](mastersystem/README.md)) |
| `megacd` | Sega Mega-CD | genesis_plus_gx, genesis_plus_gx_wide, picodrive, blastem, clownmdemu | Phase 6, eighth: with `segacd` |
| `megacdjp` | Sega Mega-CD | genesis_plus_gx, genesis_plus_gx_wide, picodrive, blastem, clownmdemu | Phase 6, eighth: with `segacd` |
| `megadrive` | Sega Mega Drive | genesis_plus_gx, genesis_plus_gx_wide, picodrive, blastem, clownmdemu | Phase 6, fourth: playable (2026-12-29) ([its README](megadrive/README.md)) |
| `megadrivejp` | Sega Mega Drive | genesis_plus_gx, genesis_plus_gx_wide, picodrive, blastem, clownmdemu | Phase 6, fourth: with `megadrive` |
| `megaduck` | Creatronic Mega Duck | sameduck, mame |  |
| `mess` | Multi Emulator Super System | mess2015 |  |
| `model2` | Sega Model 2 | mame |  |
| `model3` | Sega Model 3 | supermodel, mame |  |
| `moto` | Thomson MO/TO Series | theodore |  |
| `msx` | MSX | bluemsx, fmsx |  |
| `msx1` | MSX1 | bluemsx, fmsx |  |
| `msx2` | MSX2 | bluemsx, fmsx |  |
| `msxturbor` | MSX Turbo R | bluemsx |  |
| `multivision` | Othello Multivision | gearsystem |  |
| `n3ds` | Nintendo 3DS | azahar, citra, citra2018 |  |
| `n64` | Nintendo 64 | mupen64plus_next, parallel_n64 |  |
| `n64dd` | Nintendo 64DD | parallel_n64, mupen64plus_next |  |
| `naomi` | Sega NAOMI | flycast |  |
| `naomi2` | Sega NAOMI 2 | flycast |  |
| `naomigd` | Sega NAOMI GD-ROM | flycast |  |
| `nds` | Nintendo DS | melondsds, melonds, desmume, desmume2015, noods, skyemu |  |
| `neogeo` | SNK Neo Geo | fbneo, geolith, mame | Phase 6, eleventh: playable (2027-01-01) ([its README](neogeo/README.md), [plan](neogeo/plan.md)) |
| `neogeocd` | SNK Neo Geo CD | neocd, fbneo, geolith | Phase 6, eleventh: playable with a BIOS, one game tried ([compatibility](neogeo/compatibility.md)) |
| `neogeocdjp` | SNK Neo Geo CD | neocd, fbneo, geolith | Phase 6, eleventh: playable with a BIOS, one game tried ([compatibility](neogeo/compatibility.md)) |
| `nes` | Nintendo Entertainment System | mesen, mesen2, nestopia, fceumm, quicknes, rustynes | Playable ([the NES](nes/README.md), Phase 6, second) |
| `ngp` | SNK Neo Geo Pocket | mednafen_ngp, race |  |
| `ngpc` | SNK Neo Geo Pocket Color | mednafen_ngp, race |  |
| `odyssey2` | Magnavox Odyssey 2 | o2em, mame |  |
| `palm` | Palm OS | mu |  |
| `pc` | IBM PC | dosbox_pure, dosbox_core, dosbox_svn, virtualxt |  |
| `pc88` | NEC PC-8800 Series | quasi88 |  |
| `pc98` | NEC PC-9800 Series | np2kai, nekop2 |  |
| `pcengine` | NEC PC Engine | mednafen_pce, mednafen_pce_fast, mednafen_supergrafx, geargrafx, mesen2 | Phase 6, tenth: cards playable (2026-12-31) ([its README](pcengine/README.md), [plan](pcengine/plan.md)) |
| `pcenginecd` | NEC PC Engine CD | mednafen_pce, mednafen_pce_fast, mednafen_supergrafx, geargrafx, mesen2 | Phase 6, tenth: playable (2026-12-31), with `pcengine` |
| `pcfx` | NEC PC-FX | mednafen_pcfx |  |
| `pico8` | PICO-8 Fantasy Console | retro8 |  |
| `plus4` | Commodore Plus/4 | vice_xplus4 |  |
| `pokemini` | Nintendo Pokémon Mini | pokemini |  |
| `ports` | Ports | ecwolf, cannonball, craft, mrboom, nxengine, doukutsu_rs, openlara, superbroswar |  |
| `ps2` | Sony PlayStation 2 | pcee2, pcsx2 |  |
| `psp` | Sony PlayStation Portable | ppsspp |  |
| `psx` | Sony PlayStation | mednafen_psx, mednafen_psx_hw, pcsx_rearmed, swanstation | Playable (Phase 6, first) |
| `pv1000` | Casio PV-1000 | mame |  |
| `quake` | Quake | tyrquake, vitaquake2, vitaquake2-rogue, vitaquake2-xatrix, vitaquake2-zaero, vitaquake3 |  |
| `satellaview` | Nintendo Satellaview | snes9x, snes9x2010, snes9x2005_plus, bsnes, bsnes_hd_beta, bsnes-jg, bsnes_mercury_accuracy, mesen-s, mesen2 | With the Super Nintendo: downloads play, with the BS-X cartridge's file in the BIOS folder ([the plan](snes/satellaview.md)) |
| `saturn` | Sega Saturn | mednafen_saturn, kronos, yabasanshiro, yabause |  |
| `saturnjp` | Sega Saturn | mednafen_saturn, kronos, yabasanshiro, yabause |  |
| `scummvm` | ScummVM Game Engine | scummvm |  |
| `scv` | Epoch Super Cassette Vision | mame |  |
| `sega32x` | Sega Mega Drive 32X | picodrive, blastem | Phase 6, eighth: plays, not finished ([its plan](sega32x/plan.md)) |
| `sega32xjp` | Sega Super 32X | picodrive, blastem | Phase 6, eighth: with `sega32x` |
| `sega32xna` | Sega Genesis 32X | picodrive, blastem | Phase 6, eighth: with `sega32x` |
| `segacd` | Sega CD | genesis_plus_gx, genesis_plus_gx_wide, picodrive, blastem, clownmdemu | Phase 6, eighth: playable (2026-12-29), and new ([its plan](segacd/plan.md)) |
| `sfc` | Nintendo SFC (Super Famicom) | snes9x, snes9x2010, snes9x2005_plus, bsnes, bsnes_hd_beta, bsnes-jg, bsnes_mercury_accuracy, mednafen_supafaust, mesen-s, mesen2 |  |
| `sg-1000` | Sega SG-1000 | genesis_plus_gx, genesis_plus_gx_wide, gearsystem, blastem, bluemsx | Phase 6, fifth: playable (2026-12-29) ([its README](sg-1000/README.md)) |
| `sgb` | Nintendo Super Game Boy | mesen-s, mesen2, sameboy, mgba |  |
| `snes` | Nintendo SNES (Super Nintendo) | snes9x, snes9x2010, snes9x2005_plus, bsnes, bsnes_hd_beta, bsnes-jg, bsnes_mercury_accuracy, mednafen_supafaust, mesen-s, mesen2 | Phase 6, fourth: playable, with every chip a cartridge was sold with ([its README](snes/README.md)) |
| `snesna` | Nintendo SNES (Super Nintendo) | snes9x, snes9x2010, snes9x2005_plus, bsnes, bsnes_hd_beta, bsnes-jg, bsnes_mercury_accuracy, mednafen_supafaust, mesen-s, mesen2 |  |
| `spectravideo` | Spectravideo | bluemsx |  |
| `stv` | Sega Titan Video Game System | kronos, mame |  |
| `sufami` | Bandai SuFami Turbo | snes9x, snes9x2010, snes9x2005_plus, bsnes, bsnes_hd_beta, bsnes-jg, bsnes_mercury_accuracy |  |
| `supergrafx` | NEC SuperGrafx | mednafen_supergrafx, mednafen_pce, geargrafx, mesen2 | Phase 6, tenth: playable (2026-12-31), with `pcengine` |
| `supervision` | Watara Supervision | potator, mame |  |
| `supracan` | Funtech Super A'Can | mame |  |
| `tg16` | NEC TurboGrafx-16 | mednafen_pce, mednafen_pce_fast, mednafen_supergrafx, geargrafx, mesen2 | Phase 6, tenth: with `pcengine` |
| `tg-cd` | NEC TurboGrafx-CD | mednafen_pce, mednafen_pce_fast, mednafen_supergrafx, geargrafx, mesen2 | Phase 6, tenth: playable (2026-12-31), with `pcengine` |
| `tic80` | TIC-80 Fantasy Computer | tic80 |  |
| `to8` | Thomson TO8 | theodore |  |
| `triforce` | Namco-Sega-Nintendo Triforce | dolphin |  |
| `uzebox` | Uzebox Open Source Console | uzem |  |
| `vectrex` | GCE Vectrex | vecx, mame |  |
| `vic20` | Commodore VIC-20 | vice_xvic |  |
| `videopac` | Philips Videopac G7000 | o2em, mame |  |
| `vircon32` | Vircon32 Virtual Console | vircon32 |  |
| `virtualboy` | Nintendo Virtual Boy | mednafen_vb |  |
| `vsmile` | VTech V.Smile | mame |  |
| `wasm4` | WASM-4 Fantasy Console | wasm4 |  |
| `wii` | Nintendo Wii | dolphin |  |
| `wiiu` | Nintendo Wii U | cemu |  |
| `windows3x` | Microsoft Windows 3.x | dosbox_pure |  |
| `windows9x` | Microsoft Windows 9x | dosbox_pure |  |
| `wonderswan` | Bandai WonderSwan | mednafen_wswan, mesen2 |  |
| `wonderswancolor` | Bandai WonderSwan Color | mednafen_wswan, mesen2 |  |
| `x1` | Sharp X1 | x1 |  |
| `x68000` | Sharp X68000 | px68k |  |
| `zmachine` | Infocom Z-machine | mojozork |  |
| `zx81` | Sinclair ZX81 | 81 |  |
| `zxspectrum` | Sinclair ZX Spectrum | fuse |  |

## Without a RetroArch core (41)

| Folder | System | Tessera |
|---|---|---|
| `adam` | Coleco Adam |  |
| `ags` | Adventure Game Studio Game Engine |  |
| `android` | Google Android |  |
| `androidapps` | Android Apps |  |
| `androidgames` | Android Games |  |
| `archimedes` | Acorn Archimedes |  |
| `coco` | Tandy Color Computer |  |
| `desktop` | Desktop Applications |  |
| `dragon32` | Dragon Data Dragon 32 |  |
| `electron` | Acorn Electron |  |
| `emulators` | Emulators |  |
| `epic` | Epic Games Store |  |
| `flash` | Adobe Flash |  |
| `fm7` | Fujitsu FM-7 |  |
| `fpinball` | Future Pinball |  |
| `kodi` | Kodi Home Theater Software |  |
| `lutris` | Lutris Open Gaming Platform |  |
| `mame-advmame` | AdvanceMAME |  |
| `mugen` | M.U.G.E.N Game Engine |  |
| `ngage` | Nokia N-Gage |  |
| `openbor` | OpenBOR Game Engine |  |
| `oric` | Tangerine Computer Systems Oric |  |
| `pcarcade` | PC Arcade Systems |  |
| `ps3` | Sony PlayStation 3 | Roadmap goal (Gen 7) |
| `ps4` | Sony PlayStation 4 |  |
| `psvita` | Sony PlayStation Vita |  |
| `samcoupe` | MGT SAM Coupé |  |
| `solarus` | Solarus Game Engine |  |
| `steam` | Valve Steam |  |
| `switch` | Nintendo Switch |  |
| `symbian` | Symbian |  |
| `tanodragon` | Tano Dragon |  |
| `ti99` | Texas Instruments TI-99 |  |
| `trs-80` | Tandy TRS-80 |  |
| `type-x` | Taito Type X |  |
| `vpinball` | Visual Pinball |  |
| `windows` | Microsoft Windows |  |
| `xbox` | Microsoft Xbox |  |
| `xbox360` | Microsoft Xbox 360 | Roadmap goal (Gen 7) |
| `xboxone` | Microsoft Xbox One |  |
| `zxnext` | Sinclair ZX Spectrum Next |  |
