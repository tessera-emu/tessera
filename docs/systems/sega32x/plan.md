# 32X plan

Started 2026-12-30. [Steps 0 to 6](#0-groundwork) are built, but for
*testpico*: games play in the app, at full speed on a fast device.
[The Sega CD beside it](#7-with-the-sega-cd) is next, and any of the
[decisions](#decisions) can still change.

**Goal:** the 32X, accurate first, on the
[Genesis core](../megadrive/README.md): two new processors that keep step
with the console's and with each other, every game of the library starts,
and it stays within reach of a handheld.

**Order:** eighth on the [roadmap](../../guide/roadmap.md), after the
[Sega CD](../segacd/plan.md). Its processor, the SH-2, is the Saturn's and
Capcom's CPS-3's too, so that part is written to be shared.

## What's there already

| Needed | Have |
|---|---|
| The Genesis | `systems/megadrive`: every 32X game runs on it, and uses its video, sound and controllers |
| Something else in the cartridge's place | `Cart`, which already runs *Virtua Racing*'s processor and the Sega CD beside a game, at no cost to a plain cartridge |
| Two processors in step | The Sega CD's way: catch up when one touches what the other can see |
| A recompiler to grow from | `crates/jit`, with its own middle language and ARM64 and x86-64 behind it. It had the PlayStation's processor only |
| Games to try | [65 files](#the-library) on the test card |
| An icon | Made with the Sega CD's |

## What's new

| Part | What it is |
|---|---|
| Two SH-2s | 32-bit processors at 23 MHz, three times the Genesis's own clock, one the master and one the slave. Each has a 4 KB cache that a program can use half of as memory, two DMA channels, a divider, two timers and a serial line to the other |
| The adapter's registers | Seen from both sides: who has the cartridge, 16 bytes of messages, the interrupts, and a small queue through which the Genesis hands data to an SH-2's DMA |
| Memory | 256 KB for the two SH-2s, slow enough that the cache matters |
| The picture | Two frames of 128 KB, one shown while the other is drawn. A line is 32,768 colors straight, 256 colors from a palette, or runs of one color. It has no sprites or shapes: the SH-2s draw everything. Each dot goes over or under the Genesis's picture |
| The sound | Two channels fed one sample at a time by the processors (PWM), at a rate the game picks, on top of the Genesis's own |

## What proves it

| Question | Passes when |
|---|---|
| Is the processor right? | The single-step tests made for the SH-4 (MIT) pass for the instructions the SH-2 has, with a reason for each that doesn't. They came from an emulator and not a chip, and leave out the two longest multiplies, so those are tested by hand |
| Is the hardware right? | Sega's own *Mars Check Program* passes, and *testpico* (public domain, checked by its author on a console), apart from a list of failures each with its reason |
| Do games play? | Every game in the library starts and runs for 90 seconds, with a picture of each looked at, and a list of games played is kept |
| Is it fast enough? | Emulation plus drawing under 5 ms a frame on a Snapdragon 865, the roadmap's budget. This is the part in doubt: see [Risks](#risks) |
| Does everything work? | Each row of [Features](#features) is checked with a game that uses it |
| Is it deterministic? | The session's `replay` example gives the same memory, picture and sound on every playback |

## Decisions

| # | Question | Recommended |
|---|---|---|
| 1 | Its own system, or part of the Genesis? | As the Sega CD: its own in the library, `sega32x`, shown as "32X", with the folders `sega32x`, `sega32xjp` and `sega32xna`. In the code, part of `systems/megadrive` |
| 2 | How is a game known? | By the code Sega had every game carry, which has "MARS CHECK MODE" at `$3C0`, or "SEGA 32X" in the header. Neither is enough alone: 21 files of the library say only "SEGA MEGA DRIVE" or "SEGA GENESIS", and *Star Wars Arcade* lacks the first. So a 32X game in a Genesis folder is found too, whatever its file is called |
| 3 | BIOS? | None needed. The three small boot ROMs only check the cartridge, copy the game's program to memory and start both processors, which we do ourselves from what the game's header says. The real ones are used if they're there, and the two ways are compared on every game |
| 4 | Where does the SH-2 go? | `crates/cpu`, with the parts on its chip beside it, since the Saturn has the same chip |
| 5 | How do three processors keep step? | Each runs a short stretch, and catches the others up when it touches something they can see. Exact where it matters: *Brutal* and *Chaotix* are known to hang if the two SH-2s drift, and the boundary is where jgenesis and ares both found trouble |
| 6 | The cache? | Emulated. Programs use half of it as memory, some rely on what it still holds, and without it the processors run at the wrong speed |
| 7 | An interpreter or a recompiler? | An interpreter first, which the other would be checked against in any case. Measured on the handheld in step 2: 9 to 10 ms a frame, which is full speed but twice the budget ([what it costs](#what-it-costs)). So the interpreter carries steps 3 to 5, and step 6 added the recompiler |
| 8 | Colors? | As the Genesis's at first. On a console the 32X's brightest is brighter than the Genesis's; that's a setting later, if at all |
| 9 | A faster SH-2, for games that slow down? | Not in this plan |
| 10 | Saves? | As the Genesis's: a cartridge's memory is the same chip, and only the Genesis side can write it |
| 11 | Games for the Sega CD and 32X together? | Last, as its own step. Six games, all of them video. The card's copies look by their names to be the plain Sega CD ones, so what's on the discs has to be read first |

## Features

| Feature | How it's played | Checked with |
|---|---|---|
| 32,768 colors | Nothing to set | A homebrew picture |
| 256 colors, and runs | Nothing to set | Doom, and Sega's run length sample |
| The 32X's picture over and under the Genesis's | Nothing to set | Knuckles' Chaotix, Space Harrier |
| PWM sound | Nothing to set | After Burner Complete, Primal Rage |
| Saves | As other emulators' files | Knuckles' Chaotix, NBA Jam Tournament Edition |
| Three regions | By the game, or a setting | A European game at 50 Hz |
| Six buttons, taps | As on the Genesis | Mortal Kombat II, WWF Raw |
| With every system | Save states, rewind, fast-forward, shaders, cheats, recordings | The app |

## Steps

Each step ends with something that can be checked.

### 0. Groundwork

- [x] `sega32x` in the loader and the library, by decision 2 (2026-12-30)
- [x] `tools/fetch-sega32x-test-roms.sh`: the processor's tests, only the
  files for instructions the SH-2 has, pinned (2026-12-30; 140 files,
  53 MB)
- [ ] *testpico* has no build to download, only its source, and building it
  takes compilers for the 68000 and the SH-2 that aren't here. Left for
  [step 5](#5-the-library)

**Done when:** 32X games show in the library with their titles, and starting
one says it can't be played yet.

### 1. The processor

- [x] The SH-2's instructions in `crates/cpu`, with their timing
  (2026-12-30, `sh2.rs`). All 67,500 single steps pass. Left out of them
  are the four instructions the SH-4 changed, and SLEEP, which the tests'
  emulator runs over and over; those have tests of their own, with MAC.W
  and MAC.L, which the set lacks
- [x] Its interrupts and exceptions (2026-12-30)
- [x] The parts on the chip: cache, DMA, divider, timers and serial line
  (2026-12-30, `sh7604.rs`). Compared with jgenesis, ares and Mednafen,
  whose notes settled where the other two differ. No program has run on
  them yet
- Not counted: the cycle lost when an instruction uses what the one before
  it loaded, and when a memory access and a fetch meet

**Done when:** the single-step tests pass, and the parts on the chip have
tests of their own.

### 2. Three processors

- [x] The adapter's registers and memory, on both sides (2026-12-30,
  `systems/megadrive/src/s32x`)
- [x] Starting a game with no boot ROM, and with them (2026-12-30). Ours
  takes the 137 ms the real ones do, or *Motocross Championship* and
  *Tough-Man Contest* stop at once. It leaves out what they add for the
  cartridge's sum, up to a second
- [x] Keeping step (2026-12-30): the two SH-2s take turns of 64 cycles, and
  one that touches a register first runs the other up to the same cycle.
  What they leave each other in memory can be a turn late
- [x] What it costs on the desk (2026-12-30), [below](#what-it-costs)
- [x] What it costs on the Retroid, which settles decision 7 (2026-12-30)

All 65 files run for 25 seconds with no boot ROM, and what they leave in the
frame memory was looked at as pictures: each game draws a title, a menu or
play, a few of them only after 40 seconds or more. Four small programs stay
blank: a text demo, a palette demo, one of the check programs, and a picture
"for emulators" whose twin "for hardware" does draw. With the real boot ROMs
all run too, but for the *Ecco* video demo, whose security code they turn
down. Each goes on from a save state exactly as it would have. 123 Genesis
games and three Sega CD ones give the same sound and end in the same state
as before, in the same time.

*NBA Jam* and *NFL Quarterback Club* stop at the start if their save memory
isn't there, so theirs is in the list the Genesis's games have.

**Done when:** a game's two SH-2s start, answer the Genesis and draw into
the frame memory, and the cost is written here.

#### What it costs

Emulation of the whole console, one game at a time, with the 32X's picture
not drawn yet, for 25 to 40 seconds from the start. The Mac is an M-series.
The Retroid has the Snapdragon 865, and ran a command-line build on its
fastest core, without the speed profile the app is built with. A Genesis
game takes 0.7 ms on the Mac and 1.5 to 1.8 ms on the Retroid.

| Game | Mac | Retroid | Slowest there | SH-2s waiting |
|---|---|---|---|---|
| Mortal Kombat II | 3.0 ms | 8.7 ms | 10.6 ms | 94% |
| Knuckles' Chaotix | 3.3 ms | 8.9 ms | 11.5 ms | 25% |
| Doom | 3.6 ms | 9.4 ms | 10.7 ms | 51% |
| Virtua Fighter | 3.7 ms | 9.8 ms | 11.7 ms | 1% |
| Virtua Racing Deluxe | 3.8 ms | 10.1 ms | 11.6 ms | 40% |
| Darxide | 4.2 ms | 9.6 ms | 11.8 ms | 50% |

A frame lasts 16.7 ms, so these would play at full speed there, with about
5 ms left for the picture and sound of step 3. The budget is 5 ms in all,
though, for slower handhelds and for the battery.

"Waiting" is the part of the SH-2s' time asleep or going around a short
loop that changes nothing. It's more than half for 45 of the 65 files, so
step 6's skipping of those loops should help most games, but not all:
*Virtua Fighter* has almost nothing to skip, and needs the recompiler.

### 3. Picture and sound

- [x] The three kinds of line, the palette, and the swap at the blank
  (2026-12-30)
- [x] Its picture with the Genesis's, dot by dot, in both widths
  (2026-12-30). Beside the narrow one the picture is 1,280 dots wide, so
  neither is stretched unevenly
- [x] The fill, and its time (2026-12-30)
- [x] PWM sound (2026-12-30), as loud beside the Genesis's as jgenesis has
  it. Nobody has set it beside a console's
- [x] Sega's check program (2026-12-30): set 1 passes all 161 checks and
  says it finished normally. *testpico* isn't built ([step 0](#0-groundwork))

All 65 files ran for 25 seconds, and 45 of them for 55 with buttons pressed,
with pictures of each looked at: they get to their titles, and many into
play. No sound is cut off at its loudest. Every file goes on from a save
state exactly as it would have. 123 Genesis games and three Sega CD ones
give the same picture and sound as before, in the same time. The 32X's
picture and sound add about 0.1 ms a frame on the Mac; the Retroid hasn't
been timed again.

One small text demo shows a blue screen: it swaps the frames without waiting
for the blank and never swaps again, so whether its text shows depends on
the moment it starts.

**Done when:** games get to their titles and into play, with sound.

### 4. In the app

- [x] Saves (2026-12-30), and to and from PicoDrive, the one of RetroArch's
  Genesis cores listed here that plays the 32X. Tried with our own exports,
  not with a save PicoDrive wrote
- [x] Save states, rewind, and recordings (2026-12-30): the `replay` example
  plays all 65 files back exactly, and rewinds them. Twenty seconds of rewind
  takes 1 to 91 MB
- [x] Cheats (2026-12-30), as the Genesis's. Without the boot ROMs a code in
  the cartridge doesn't trip the game's checksum; with them it does. Of the
  611 codes in libretro's 32X files all are taken but the few with digits
  left to fill in and the empty ones
- [x] Settings (2026-12-30): the Genesis's, without its boot ROM
- [x] [The guide page](../../guide/32x.md) (2026-12-30)

Checked with games, in the app or by a script that presses buttons:

| Feature | With |
|---|---|
| Colors, runs, both pictures, sound | Sega's check program, and step 3's pictures |
| Saves over a restart | *Knuckles' Chaotix*, *36 Great Holes*, *Romance of the Three Kingdoms IV*, *World Series Baseball* |
| Regions | European *Doom* at 50 Hz, *Chaotix* at 60 |
| Six buttons | *Mortal Kombat II*, once its options say so |
| Taps | *WWF Raw*: three and four players can be chosen only with one |
| Cheats | *Mortal Kombat II*'s clock, *Space Harrier*'s lives, *Virtua Fighter* |
| Save states, the pause menu, settings | *Doom*, in the app |


**Done when:** each row of Features is checked.

### 5. The library

- [x] Every file run for 90 seconds, with a picture of each looked at
  (2026-12-30), once untouched and once with buttons pressed, nine pictures
  of each run
- [x] The games [known to be hard](#known-to-be-hard), further in
  (2026-12-30)
- [ ] *testpico*, left over from [step 0](#0-groundwork): it needs compilers
  for the 68000 and the SH-2, and an assembler for the Z80

Nothing crashed in Tessera, and no fault of its own was found. The buttons
were pressed by a script, so nobody has played these games through:

| Game | How far |
|---|---|
| Brutal | Five minutes of its own demos, and fights |
| Knuckles' Chaotix | Five minutes of its demos, through several levels; the opening stage finished, the training skipped, the next stage begun, and back to the title after losing. No later stage was finished |
| Metal Head | The first mission finished, into the shop; and in another run lost, to its game over screen |
| Mortal Kombat II | Five minutes of demos, and several fights, won and lost |
| Shadow Squadron | Five minutes of demos, and three minutes of the first mission |
| Virtua Racing Deluxe | Five minutes of demos over several courses, and races until the time ran out |
| Primal Rage | Five minutes of demos, and fights until the game was over |
| NFL Quarterback Club | Through every menu to the coin toss, with the two pictures in line. No play was run |

The other games ran for over three minutes twice, with buttons pressed; some
of that was spent in a menu or paused.

What looked wrong and isn't Tessera's:

- The *X-Men* prototype can stop on its own error screen in the first level.
  With enough on screen it writes past the end of a buffer into the list
  beside it, and then follows an address that isn't one.
- Two of the homebrew pictures are scrambled. They differ from the right one
  in a single byte, the picture's mode, and show the same data in the wrong
  one.
- The homebrew picture "for Emulators" stays dark: it draws where a console
  has no frame memory. The one "for Hardware" shows.

**Done when:** none crashes, and each fault found is fixed or written down.

### 6. Fast enough

- [x] Waiting loops skipped (2026-12-30, `s32x/wait.rs`): one turn of a
  loop that only reads is written down, and where the SH-2 is at any later
  cycle is worked out from it, for as long as what it reads stays the same.
  Loops that only count down are skipped the same way
- [x] A recompiler for the SH-2 in `crates/jit` (2026-12-30, `sh2.rs`), to
  the cycle: it runs up to the same instruction as the interpreter, looks at
  the cache wherever the processor would, and leaves the hard instructions
  to the interpreter. A place is compiled once it has come up a hundred
  times, and never many at once, so that a new scene doesn't stutter

Neither changes anything a game can see. All 65 files give the same picture,
sound and saved state as before after 1,200 frames, untouched and with
buttons pressed, and random programs run the same on the recompiler and the
interpreter (`crates/jit/tests/sh2_lockstep.rs`).

The Retroid, measured as in [step 2](#what-it-costs) but with the picture and
sound, for 700 frames with buttons pressed:

| Game | Before | Now | Slowest frame before | Now |
|---|---|---|---|---|
| After Burner Complete | 11.9 ms | 9.1 ms | 13.2 ms | 12.1 ms |
| Darxide | 10.1 ms | 9.0 ms | 12.0 ms | 12.2 ms |
| Star Wars Arcade | 10.3 ms | 7.3 ms | 11.6 ms | 12.9 ms |
| Knuckles' Chaotix | 9.3 ms | 6.0 ms | 11.2 ms | 9.5 ms |
| Virtua Fighter | 10.1 ms | 5.6 ms | 12.1 ms | 7.7 ms |
| Doom | 9.6 ms | 5.0 ms | 11.0 ms | 7.4 ms |
| Metal Head | 10.2 ms | 4.9 ms | 14.1 ms | 14.6 ms |
| Virtua Racing Deluxe | 10.2 ms | 4.8 ms | 12.0 ms | 13.2 ms |

So every one of these stays under a frame's 16.7 ms. The slowest frames are
where a game comes to something new, which the interpreter runs until it's
compiled. Three of them meet the budget of 5 ms: *After Burner*
and *Darxide* keep the two SH-2s busy with registers and the frame memory,
which blocks leave to the machine.

**Done when:** the heaviest game stays at full speed on the Retroid.

### 7. With the Sega CD

- [ ] Both at once: a disc's game with the 32X there

**Done when:** one of the six gets into play.

## The library

Read on 2026-12-30: 65 files, zipped or not, all with a header that
could be read.

- **Games:** 44 files of 34 games, ten of them there twice.
- **Prototypes:** three: *Soulstar X*, *Virtua Hamster* and *X-Men*.
- **Homebrew:** eleven small ones, most of them one picture shown in each of
  the 32X's ways, which suits step 3.
- **Sega's:** the check program twice, four samples and a video demo.
- **Size:** up to 4 MB, and 5 MB for *Soulstar X*.
- **Saves:** six games name memory for them: *36 Great Holes*, *Knuckles'
  Chaotix*, *NBA Jam*, *NFL Quarterback Club*, *Romance of the Three
  Kingdoms IV* and *World Series Baseball*.
- **Names:** every one ends in `.32x` once unzipped.

## Known to be hard

From jgenesis's change log and code, and ares's. To be tried early:

| Game | What it needs |
|---|---|
| Brutal | The two SH-2s in close step: one leaves two messages in a row, and the other has to see the first |
| Knuckles' Chaotix | The same: it hangs on its opening or between levels |
| Metal Head | The frame memory says it's busy at the start of each line, or the game stops after Sega's logo |
| Mortal Kombat II | A fill takes as long as it does: finished sooner, the picture breaks |
| Shadow Squadron | The fill's time as well |
| Virtua Racing Deluxe | Words sent to the queue with no DMA going are dropped: it sends 65 for every 64 |
| Primal Rage | The Genesis can't change the sound's interrupt rate |
| NFL Quarterback Club | The Genesis's narrow picture, which doesn't line up with the 32X's |

## Risks

| Risk | What we do |
|---|---|
| Too slow for a handheld with an interpreter. A Genesis game takes 1.5 to 1.8 ms of the 5, and this adds two processors of up to 23 million instructions a second each. PicoDrive and ares both recompile, and jgenesis asks for a decent desktop | Measured in step 2, before the rest is built on it. Waiting loops first, since a processor with nothing to do spends its time in one; then the recompiler, which the Saturn will need as well |
| Games depend on how the processors line up | Decision 5, with the hard games run at every step |
| Changing the Genesis core breaks its games or the Sega CD's | Their pictures, sound and speed are compared before and after each step |
| The single-step tests are an emulator's | Where one disagrees with Sega's or Hitachi's manual, the manual wins, and it's written down |

## References

- **Hardware:** Sega's 32X hardware manual and its supplement, and
  Hitachi's SH7604 manual; not read yet
- **Code that may be ported, credited:**
  [jgenesis](https://github.com/jsgroth/jgenesis) (GPL-3.0, in Rust), whose
  notes say what was checked on a console, and
  [ares](https://github.com/ares-emulator/ares) (ISC). For the processor
  also [Mednafen](https://mednafen.github.io) (GPL-2.0 or later)
- **Code that can't:** [PicoDrive](https://github.com/irixxxx/picodrive),
  whose license forbids selling it
- **Tests:** [SingleStepTests/sh4](https://github.com/SingleStepTests/sh4)
  (MIT); [testpico](https://github.com/notaz/megadrive/tree/master/testpico)
  (public domain)
