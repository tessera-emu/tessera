# TurboGrafx-16 and PC Engine plan

Draft, 2026-12-31. Done, but for the Games Express card, which
no disc here needs.

**Goal:** NEC's PC Engine (1987) and its American TurboGrafx-16, the
SuperGrafx, and the CD add-on with all its cards: accurate first, every
game of the library starts, and light on a handheld.

**Order:** tenth on the [roadmap](../../guide/roadmap.md), and next, since
everything before it plays. Cards come first, then the SuperGrafx, then the
CD, and each can be released on its own.

## What's there already

| Needed | Have |
|---|---|
| A processor to start from | `crates/cpu/src/mos6502.rs` and `wdc65816.rs`: the HuC6280 is their cousin. It gets a file of its own, since its cycles, its memory map and its block moves are different |
| Tile and sprite chips drawn up to the beam | The Master System's and the Genesis's, for the way of working. The chip itself is new |
| Disc images | `crates/loader/src/disc`: `.chd`, `.cue`, `.ccd`, `.iso` and `.m3u`, audio tracks included |
| CD audio and a drive that takes its time | The Sega CD's, to learn from: the drives have little else in common |
| A cable between two machines | `System::machine`, from the Game Boy and the Game Gear |
| Five players, the mouse, and controllers chosen by a list of games | From the Genesis and the Super Nintendo |

## What's new

| Part | What it is |
|---|---|
| The HuC6280 | A 65C02 with more instructions, at 7.16 or 1.79 MHz. Eight page registers give it 2 MB, and its block moves run up to 65,536 bytes in one instruction. It has a timer and the interrupt controller on the chip |
| The picture chip (HuC6270) | One background and 64 sprites from 64 KB of its own memory, sixteen to a line, up to 32 by 64 dots. It shares that memory with the processor, which waits its turn |
| The color chip (HuC6260) | 512 colors, 482 of them at once. It sets the width of a dot, so a picture is about 256, 341 or 512 dots wide, and a game can change that partway down the screen |
| The sound | Six channels, each a wave of 32 steps or samples fed by the processor. Two can make noise, and one can bend another's pitch. On the processor's chip |
| The SuperGrafx | A second picture chip, a chip that decides which of the two is in front (HuC6202), and 32 KB of memory instead of 8 |
| The CD | A drive spoken to by SCSI commands, 64 KB for programs, 64 KB for speech with a chip to play it (MSM5205), a fader, and 2 KB for saves |
| The CD's cards | System Card 3.0 adds 192 KB. The Arcade Card adds 2 MB that reads and writes itself forward |

## What proves it

| Question | Passes when |
|---|---|
| Is the processor right? | The single-step tests for it (MIT) pass, bus accesses included. They came from an emulator, Mesen, and not a chip, and their author says so: where one disagrees with Hudson's manual or a console, that wins and it's written down |
| Is the picture's timing right? | [Turbo Tests](https://github.com/drhelius/turbo-tests), whose right answers were measured on three consoles: `systems/pcengine/tests/turbo.rs` runs its 14 programs for cards. John Brandwood's test cards measure the same things, but show numbers and don't judge them |
| Do games play? | Every game in the library runs without the app, with a picture of each looked at, and a list of games played is kept |
| Is it fast enough? | Emulation plus drawing under 5 ms a frame on a Snapdragon 865, the roadmap's budget. This should need well under half of it |
| Does everything work? | Each row of [Features](#features) is checked with a game that uses it |
| Is it deterministic? | The session's `replay` example gives the same memory, picture and sound on every playback |

## Decisions

| # | Question | Recommended |
|---|---|---|
| 1 | How many systems in the library? | Three, as ES-DE has them: `pcengine` ("TurboGrafx-16", with the folders `pcengine` and `tg16`), `pcenginecd` ("TurboGrafx-CD", with `pcenginecd` and `tg-cd`) and `supergrafx`. In the code, one core: `systems/pcengine` |
| 2 | Which name? | TurboGrafx-16, as we say Genesis, or PC Engine, if the player says so in Settings › General › NEC consoles: the names and the consoles drawn. Most of the games are Japanese |
| 3 | BIOS? | None for cards. A CD game needs a System Card, which holds the drive's program: `syscard3.pce` runs nearly all of them, with `syscard2.pce`, `syscard1.pce` and `gexpress.pce` for a few. RetroArch's names |
| 4 | How close is the timing? | The picture chip catches up on every access the processor makes to it, and a line is drawn up to the beam before anything changes it. The processor's waits for its memory are counted. As the Master System's core |
| 5 | Region? | None to set. An American card has its data lines the other way round, which is found from the card, and the consoles differ in one bit that a few games read |
| 6 | Controllers? | Two buttons, Run and Select. Six buttons and three buttons by a list of games, with a setting to override. *Street Fighter II'* is the reason. Up to five players, and the mouse |
| 7 | How wide is the picture? | As wide as the game draws it. The width of a dot goes along, so the shape is right at each. A picture that changes width partway is drawn at the width both fit in |
| 8 | Which card for CD games? | System Card 3.0 with the Arcade Card in it, for every game: nearly all run the same with it. Settings for the few that don't |
| 9 | Where do saves go? | A file for each game with the console's 2 KB as it is, which other emulators can take, though a console shared it between all games. A few cards wrote there too. The Memory Base 128, a box some CD games save to, comes last |
| 10 | How fast is the drive? | As the real one, loading times included. The openings of many games are timed by it |
| 11 | The LaserActive? | Not planned, as for the Sega CD |

## Features

| Feature | How it's played | Checked with |
|---|---|---|
| Cards, American and Japanese | Nothing to set | Bonk's Adventure, R-Type |
| The largest card, with banks of its own | Nothing to set | Street Fighter II' |
| Cards with memory on them | Nothing to set | Populous (Japan) |
| Five players | Players 2 to 5 in Settings › Players | Bomberman '94, Dungeon Explorer |
| Six buttons, three buttons, the mouse | By the game, or a setting | Street Fighter II', Forgotten Worlds, Lemmings |
| SuperGrafx games | By the card, or its name | 1941: Counter Attack, Daimakaimura |
| CD games, with speech and CD audio | A System Card in the BIOS folder | Ys Book I & II, Castlevania: Rondo of Blood |
| Arcade Card games | The same | Garou Densetsu Special, Sapphire |
| Saves, in the console | As other emulators' files | Neutopia II, and RetroArch's cores both ways |
| With every system | Save states, rewind, fast-forward, shaders, cheats, recordings | The app |

## Steps

Each step ends with something that can be checked. Steps 0 to 4 are the
first pull request, 5 the second, and 6 to 8 the third.

### 0. Groundwork

- [x] `tools/fetch-pcengine-test-roms.sh`: the processor's tests, 2,500 for
  each of its 256 opcodes, pinned
- [x] The test cards, from the same script. HuC's release has them built, so
  nothing of it has to run. `clktest`, for the processor's speeds, isn't in it
- [x] `pcengine`, `supergrafx` and `pcenginecd` in the loader and the library
- [x] The library read: [what's in it](README.md#the-library-its-built-against)
- [x] Three icons, from the front or the top, and two pads.
  The PC Engine has its own, with its CD
- [x] A switch between the names, in Settings › General › NEC consoles

**Done when:** the games show in the library, and starting one says it can't
be played yet.

### 1. The processor

- [x] The HuC6280 in `crates/cpu`: every instruction, its cycles, the page
  registers, both speeds, the block moves. All 640,000 single-step tests
  pass, but for one flag of TSB and TRB, where three emulators agree against
  them
- [x] Its timer and interrupts, to the cycles that
  [Turbo Tests](https://github.com/drhelius/turbo-tests) measured on
  consoles. Its programs show their results on the screen, so they run from
  step 2 on; until then `src/huc6280.rs` checks its numbers

**Done when:** the single-step tests pass, or each that doesn't has its
reason.

### 2. The picture

- [x] The picture chip: background, sprites, their limits, collisions, the
  copies within its memory, its interrupts
- [x] The color chip, the three widths, and a picture that changes width
- [x] The processor's waits
- [x] The headless example runs a card
- [x] Turbo Tests: all 228 tests in its 12 programs for the processor and
  the picture pass, and the two whose picture is compared match its own,
  pixel for pixel. HuC's test cards run; they have no numbers of a console's
  to compare with
- [x] The library's 391 clean cards, 22 seconds each: all show a picture.
  352 of them had more than 224 lines then, so the picture is 240 lines high
  while a game draws more than 224, and 224 otherwise

**Done when:** Turbo Tests agrees, and a handful of games show their openings
right.

### 3. The sound and the buttons

- [x] The six channels, noise, pitch bending and fed samples
- [x] The controllers, the five-player adapter and the mouse
- [x] Save states, saves, cheats and settings. Cheats are the patches of
  memory every system takes; the console had no codes of its own
- [x] `replay` over 23 cards, a minute each: all go on exactly after a state
  and a rewind
- [x] A game played through a level by hand

**Done when:** `replay` agrees with itself and a game plays through a level
by hand.

### 4. Cards in the app

- [x] The options, controls, saves to and from RetroArch's cores, the
  guide's page and the rest of [the checklist](../adding-a-system.md)
- [x] Every card in the library run, and [the problems looked
  into](compatibility.md)
- [x] An archive with several copies of a game starts a good one. It was the
  first by name, and `[b1]`, a bad copy, sorts before the plain name
- [x] The speed check in `speed.rs`
- [x] Speed on the Retroid Pocket 5: eleven cards run at 634 to 766 frames a
  second without the app, about 1.5 ms each, where the budget is 5

**Done when:** every card starts, or has its reason on a list.

### 5. The SuperGrafx

- [x] The second picture chip and the chip that mixes them. All 30 of Turbo
  Tests' tests for them pass, and its picture matches
- [x] Its games known by their contents or their name, with a setting for any
  other
- [x] Speed on the Retroid Pocket 5: 536 to 673 frames a second

**Done when:** all of its games play. There are only five, and a few cards
that use it if it's there.

### 6. The drive

- [x] Discs known by what's on them. They have no titles worth showing, so the
  file's name is used
- [x] The drive's commands, its timing, and the card's memory
- [x] CD audio, and the fader
- [x] Turbo Tests' disc: 60 of its 62 tests pass. The other two ask for what
  disc images don't keep

**Done when:** the System Card shows its opening, plays an audio disc, and
starts a game.

### 7. Speech and the Arcade Card

- [x] The speech chip, its memory and how it's filled from the disc
- [x] The Arcade Card

**Done when:** *Ys Book I & II*'s opening keeps speech, music and picture
together, and an Arcade Card game plays.

### 8. Every disc

- [x] Every CD game in the library run, all 374 of them, and
  [the problems looked into](compatibility.md)
- [x] The older System Cards, used if the newer isn't there, and the Memory
  Base 128. Five games don't start without that box
- [ ] The Games Express card: no disc that needs it was at hand
- [x] Speed on the Retroid Pocket 5: eight discs run at 462 to 513 frames a
  second
- [x] The guide's page

**Done when:** every disc starts, or has its reason on a list.

## Risks

| Risk | What we do |
|---|---|
| The processor's waits for the picture chip's memory depend on the width, the sprites on the line and the moment | The test cards measure exactly this. Games come first: most don't notice |
| The test cards say nothing about what a console shows | Turbo Tests does the same jobs with the numbers from three consoles beside them. The cards come second |
| The single-step tests are an emulator's | As for the 32X: manual and console win |
| CD games time their openings by the drive, and a few hang when it's too quick or too slow | The commands take the time they did, from what Mednafen, Mesen and Geargrafx worked out. The hard games run at every step |
| A picture that changes width partway | Few games do it. It has a test card of its own in step 2 |

## References

Some of the figures above are from general knowledge of the console and
aren't in these yet. Each is checked in the step that uses it.

- **Hardware:** Hudson's HuC6270 manual, and the
  [VDC reference](https://datacrystal.tcrf.net/wiki/VDC_Reference_Manual)
  taken from Archaic Pixels, whose own site wasn't answering on 2026-12-31;
  the [clocks](https://pce.nesdev.org/wiki/Timing) on the PCEdev wiki;
  Charles MacDonald's notes on the console and the SuperGrafx
- **Code that may be ported, credited:**
  [ares](https://github.com/ares-emulator/ares) (ISC),
  [Geargrafx](https://github.com/drhelius/Geargrafx) and
  [Mesen](https://github.com/SourMesen/Mesen2) (GPL-3.0),
  [Mednafen](https://mednafen.github.io) (GPL-2.0 or later). Geargrafx also
  has lists of which games want which card and controller
- **Tests:** [SingleStepTests/huc6280](https://github.com/SingleStepTests/huc6280)
  (MIT); the test cards in
  [HuC's examples](https://github.com/pce-devel/huc/tree/master/examples/asm/elmer)
  (Boost); [Turbo Tests](https://github.com/drhelius/turbo-tests) (MIT), by
  Geargrafx's author, measured on a CoreGrafx, a SuperGrafx and a Duo, with a
  [guide to the hardware](https://github.com/drhelius/turbo-tests/wiki)
