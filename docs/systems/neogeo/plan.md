# Neo Geo and Neo Geo CD plan

Begun 2026-12-31, on the [decisions](#decisions) as recommended; any can
still change. All the cartridge games can be played, and the one disc there is.

**Goal:** SNK's Neo Geo, in the arcade (MVS, 1990) and at home (AES), and the
Neo Geo CD and CDZ: accurate first, every game of the library starts, and
light on a handheld.

**Order:** eleventh on the [roadmap](../../guide/roadmap.md), and next, since
everything before it plays. Cartridges come first, then the CD.

It's also Tessera's first arcade system: a game is a set of chips in an
archive, known by a short name such as `mslug`, and not one file. Capcom's
boards, which come after it, need the same.

## What's there already

| Needed | Have |
|---|---|
| The main processor, a 68000 at 12 MHz | `crates/cpu/src/m68k.rs`, from the Genesis and checked against the single-step tests |
| The sound processor, a Z80 at 4 MHz | `crates/cpu/src/z80.rs`, from the Master System and checked the same way |
| FM sound | The Genesis's YM2612, the sound chip's close cousin, to compare with |
| Disc images, CD audio, a drive that takes its time | `crates/loader/src/disc`, and the drives of the Sega CD and the TurboGrafx-CD to learn from. The Neo Geo CD's disc controller is of the same family as the Sega CD's |
| Games to try | 119 archives on the test card, and one disc, *Flying Power Disc*. Every archive has every chip that MAME's list asks for |
| BIOS files | `neogeo.zip` (arcade, and the Universe BIOS 1.0 to 4.0) and `neocdz.zip`, on the same card. No `aes.zip`, the home console's |

## What's new

| Part | What it is |
|---|---|
| Games made of chips | An archive holds the program, the text tiles, the sound program, the samples and the sprites, each in several files. A list says which goes where |
| The picture chips (LSPC and friends) | No backgrounds: 381 strips of sprites, each one tile wide and up to 32 high, that shrink and join together, 96 to a line. One layer of text in front. 4,096 colors at once from 65,536 |
| The sound chip (YM2610) | Four FM voices, three square waves, six channels of samples and one more at any pitch |
| Cartridge boards | Banks for the program and the text. Late games scrambled their sprites, samples, text and program, each year another way, and some have a chip that answers questions |
| The arcade's own parts | Coins, switches for the operator, a clock (uPD4990A), 64 KB of memory for settings and scores, and a memory card |
| The CD machine | 7 MB of memory where the cartridge was, filled from the disc while a game loads. Its BIOS does the loading |

## What proves it

Nobody seems to have published a set of test programs for this console with
answers measured on a real one, as Turbo Tests is for the PC Engine. So more
rests on the games than for the last few systems.

| Question | Passes when |
|---|---|
| Are the processors right? | Done already: both pass the single-step tests |
| Is the sound chip right? | It gives the same samples as [ymfm](https://github.com/aaronsgiles/ymfm), step for step, for the same register writes |
| Is the hardware right? | The [diagnostics BIOS](https://github.com/jwestfall69/neogeo-diag-bios), which repairers use on real boards, finds no fault, and [ngdevkit's examples](https://github.com/dciabrin/ngdevkit-examples) (GPL-3.0) show what they should |
| Are the scrambled games put right? | Each is checked against MAME's or Geolith's result for the same chips |
| Do games play? | Every game in the library runs without the app, with a picture of each looked at, and a list of games played is kept |
| Is it fast enough? | Emulation plus drawing under 5 ms a frame on a Snapdragon 865, the roadmap's budget |
| Is it deterministic? | The session's `replay` example gives the same memory, picture and sound on every playback |

## Decisions

| # | Question | Recommended |
|---|---|---|
| 1 | How many systems in the library? | Two, as ES-DE has them: `neogeo` and `neogeocd` (with the folder `neogeocdjp`). In the code, one core: `systems/neogeo` |
| 2 | How is a game known? | By its chips' CRC-32s, which an archive lists without being unpacked, so a renamed one is still found. The list comes from MAME's `neogeo.xml`, which is CC0: anyone may use it. It gives the full title too, so `mslug.zip` shows as *Metal Slug* |
| 3 | Which files? | MAME's archives, and `.neo`, the single file that flash cartridges and Geolith use. A variant that keeps some of its chips in the original's archive finds them if it's beside it |
| 4 | Arcade or home console? | Arcade, which is what these archives and most people's `neogeo.zip` are. Home as a setting for each game: it takes `aes.zip` or the Universe BIOS |
| 5 | Which BIOS? | The player's own `neogeo.zip` in the BIOS folder, or the one inside the game's archive, which many have. The region is a setting. The Universe BIOS is used only if chosen |
| 6 | Coins? | Select puts one in, Start starts. A setting for free play |
| 7 | Buttons? | A, B, C and D by where they're printed on the CD's pad. Mahjong and trackball controllers for the few games that have them |
| 8 | How close is the timing? | The picture catches up with the processor on every write it can see, and the two processors on every message between them. Geolith plays every game with less |
| 9 | The sound chip? | Ported from ymfm (BSD-3), a sample at a time. Nuked-OPNB, which would go deeper, is unfinished |
| 10 | Copies and hacks? | The games SNK and its partners released first. Bootlegs with boards of their own come later, if anyone asks |
| 11 | How fast is the CD drive? | As the real one, which was slow: games stopped for half a minute. So a setting to load faster, on at first (decided 2027-01-01) |
| 12 | Saves? | The arcade's memory and the memory card together in one file for each game, so scores and settings aren't shared between them |

## Features

| Feature | How it's played | Checked with |
|---|---|---|
| Arcade games | Coins on Select | Metal Slug, NAM-1975 |
| Scrambled games | Nothing to set | KOF '99, Garou, Metal Slug 5, KOF 2003 |
| Home console mode | A setting, with a BIOS that has it | Samurai Shodown II |
| Two players, and four | Players in Settings | Windjammers, and Kizuna Encounter |
| The memory card | Always in | Metal Slug |
| Languages and regions | A setting | Any game with Japanese text |
| CD games, with their music | A BIOS in the BIOS folder | Flying Power Disc |
| With every system | Save states, rewind, fast-forward, shaders, cheats, recordings | The app |

## Steps

Each step ends with something that can be checked. Steps 0 to 5 are the
first pull request, and 6 and 7 the second.

### 0. Groundwork

- [x] The list of games, made from `neogeo.xml` by `tools/make-neogeo-list.py`,
  pinned: 278 of its 307. The rest are copies with boards of their own, and
  what MAME doesn't run either
- [x] `neogeo` and `neogeocd` in the loader and the library: archives known by
  their chips, `.neo` files, and discs by what's on them. All 119 archives are
  told apart without unpacking any. Zip only for now, not 7z
- [x] `tools/fetch-neogeo-test-roms.sh` fetches the diagnostics BIOS, pinned.
  ngdevkit's examples
  aren't offered built, so they wait until something needs them
- [x] The icons and the pads, from photos of the front or the top

**Done when:** all 119 games show in the library with their full titles, and
starting one says it can't be played yet.

### 1. The machine

- [x] The memory map, the two processors and how they talk, the interrupts,
  the clock, the watchdog, the arcade's memory
- [x] Games that aren't scrambled, put together from their chips

**Done when:** the BIOS runs its own checks to the end.

**Done** 2026-12-31: the diagnostics BIOS passes all its tests, the sound
side's too. All ten arcade BIOSes and the Universe BIOS 4.0 start, and the
100 games on the test card that aren't scrambled run 30 seconds of their
openings. 16 of them start over once, as they should: on a board they haven't
seen, they set its memory up and wait for the watchdog, to catch copies.

### 2. The picture

- [x] The text layer, the sprites, how they shrink and join, their limits,
  the tiles that move by themselves, the colors and the shadows

**Done when:** the diagnostics BIOS finds no fault in video memory, and a
handful of games that aren't scrambled show their openings right.

**Done** 2026-12-31: it finds none, and all 100 games that aren't scrambled
show their openings and a first level right, by eye. The sprites come out the
same as Geolith's, dot for dot, for 40 random video memories. But for one
thing, which no game is known to use: a strip said to be 34 tiles high or more
is drawn as one of 33, as in MAME. A color or a shadow that changes in the
middle of a line shows from that line's start.

### 3. The sound and the buttons

- [x] The sound chip, compared with ymfm
- [x] Coins, the operator's switches, two players, the memory card
- [x] Save states, saves, cheats and settings

**Done when:** `replay` agrees with itself and a game plays through a level
by hand.

**Done** 2027-01-01, and played by hand on the Mac. `replay` agrees with
itself, rewind too. The sound chip gives the same as ymfm for 24 scripts of
register writes, every sample and every read
(`tools/compare-neogeo-sound.sh`). All 100 games that aren't scrambled have
sound in their first 40 seconds, and none is so loud that it's cut off.

Of the switches, the two that matter for one machine are settings: free play
and the operator's menu. So are the region and the home console, which ran
with the Universe BIOS: there was no `aes.zip` to try. A save state brings the
BIOS it was made with back. Cheats are addresses and values, as with every
system, since the Neo Geo had no code format of its own. NAM-1975 saves to the
memory card, and finds it again.

### 4. The scrambled games

- [x] The program's banks and the chips that guard it
- [x] Sprites, text, samples and sound programs put right as a game loads

**Done when:** every game in the library starts, or has its reason on a list.

**Done** 2027-01-01: all 119 start, with sound. What's put right is the same as
MAME's own code makes of random chips, for all 32 kinds of board
(`tools/compare-neogeo-boards.sh`), so for the variants that aren't on the test
card too. The 19 on it run four minutes of play with buttons pressed, and a
picture of each was looked at. *Fatal Fury 2* and *Super Sidekicks* asked their
chip 187,084 questions, and every answer was the one Geolith has. The largest
takes a third of a second to load on a Mac. The Retroid is measured in step 5.

### 5. Cartridges in the app

- [x] The options, controls, the guide's page and the rest of
  [the checklist](../adding-a-system.md)
- [x] Mahjong, trackball and four players
- [x] Speed on the Retroid Pocket 5, and how long the largest game takes to
  load there

**Done when:** it can be released without the CD.

**Done** 2027-01-01: the mahjong panel was tried in three games and four pads
in *Kizuna Encounter*, with scripted buttons. The trackball and the dials have
only their own tests: neither game is at hand.

On the Retroid, emulation takes 1.4 ms a frame on average, measured in four
games without the app, and *The King of Fighters 2003* keeps to 59.2 frames a
second in it. That game, an 86 MB archive, takes 1.9 seconds to load: about 1.1 to
read it from the card, and 0.7 to unpack it on all the processor's cores. The
app says it's starting meanwhile.

### 6. The CD

- [x] The disc controller, the memory it fills and the CD audio
- [x] The CD and the CDZ, with the BIOS of each

**Done when:** *Flying Power Disc* plays with its music.

**Done** 2027-01-01: it plays into a match on the CDZ, the top loader, the front
loader and the Universe BIOS, all unpatched, and the music is the same as the
disc's tracks. `replay` agrees with itself, rewind too. It runs at 2,300 frames a
second on a Mac; on the Retroid it was played by hand, and not measured.

### 7. Every disc

- [x] Every disc at hand run, and the problems looked into
- [x] Loading faster, as a setting

**Done when:** every disc starts, or has its reason on a list.

**Done** 2027-01-01, but there was only the one disc, so this should be run again
with more.

## Risks

| Risk | What we do |
|---|---|
| No tests with a real console's answers | Two emulators to compare with, the diagnostics BIOS, and Geolith's list of faults that real machines have too |
| A large game is 92 MB unpacked, and putting one right takes work at every start | An eighth of a second on a Mac and 0.7 on the Retroid, by all of its cores at once, after reading it from the card |
| The CD's 7 MB of memory in every save state | Most of it changes only while a game loads, so rewind keeps little. The Arcade Card's 2 MB showed the case to look for |
| One disc to test with | More discs before step 7, or the guide says how few were tried |
| Code that looks free and isn't | FinalBurn Neo's license forbids commercial use, so nothing comes from it, not even to read beside |

## References

- **Hardware:** the [NeoGeo Development Wiki](https://wiki.neogeodev.org)
- **Code that may be ported, credited:**
  [Geolith](https://github.com/libretro/geolith-libretro) (BSD-3), cartridges
  and both CD machines; [ymfm](https://github.com/aaronsgiles/ymfm) (BSD-3);
  [MAME](https://github.com/mamedev/mame)'s Neo Geo files that are BSD-3, each
  file's license checked;
  [NeoCD](https://github.com/libretro/neocd_libretro) (LGPL-3.0);
  [the MiSTer core](https://github.com/MiSTer-devel/NeoGeo_MiSTer) (GPL-2.0;
  only to read, unless its files say "or later")
- **The list of games:** MAME's `hash/neogeo.xml` and `neocd.xml`
