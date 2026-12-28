# Super Nintendo plan

Agreed 2026-12-25. Every step is done but for the items left open in it,
and the Super Nintendo is playable (2026-12-27): games play in the app,
with a chip or without.

**Goal:** a Super Nintendo and Super Famicom core that is accurate first: it
passes the test suites the best emulators are measured by, plays the whole
library, the games with a chip in the cartridge included, and has
everything the console's controllers could do.

**Order:** fourth in [Phase 6](../../ROADMAP.md#phase-6-next-systems), after
the PlayStation, the NES and the Game Boy Advance, and before the Genesis.
Its processor is the 6502's successor, so the NES's work helps.

## What proves it

| Question | Passes when |
|---|---|
| Are the processors right? | Every case of the single-step tests passes for the 65C816 and the SPC700, with every bus access checked |
| Is the timing right? | The shared test ROMs for interrupts, DMA and HDMA, the picture and the sound chip pass, apart from a short list of failures each with its reason, as [the NES's](../nes/test-roms.md#known-failures) has |
| Do games play? | Every game in a library of 1,596 starts and runs without the app, and a list of games played is kept, as the [Game Boy's](../gb/compatibility.md) is |
| Is it fast enough? | Emulation plus drawing under 5 ms a frame on a handheld with a Snapdragon 865 (the roadmap's budget), a Super FX or SA-1 game included |
| Does everything work? | Each row of [Features](#features) is checked with a game that uses it |
| Is it deterministic? | The session's `replay` example gives the same memory, picture and sound on every playback |

## Decisions

All ten decided as recommended, 2026-12-25.

| # | Question | Decided |
|---|---|---|
| 1 | The chips that need a firmware file (DSP-1 to DSP-4, ST010, ST011, ST018, CX4's data)? | Run the chip's own program from the user's file, in the [`bios` folder](../../guide/files.md), as the PlayStation's BIOS is used. A few dozen games in all, some 23 of the 1,596 files in the library read in step 0. Without the file the game says which one is missing; no stand-in written from guesses, since those are where other emulators are wrong. The chips with no firmware (Super FX, SA-1, S-DD1, SPC7110, OBC1, the clocks) need nothing |
| 2 | Interpreter or recompiler? | Interpreter only. The processor runs at 3.58 MHz at its fastest; what costs is keeping three or four chips in step, which a recompiler doesn't help |
| 3 | How exact is the picture? | Drawn up to the dot where a register changes, as the other cores catch up, not a line at a time. Games change scroll, windows and brightness mid-line |
| 4 | How exact is the sound? | The SPC700 by the cycle and the DSP by the sample (about 32,040 a second), kept in step with the main processor at every access to the four ports between them. Games hang when this is loose |
| 5 | High resolution and interlace? | The picture is 256×224 (or 239), and becomes 512 wide or 448 high only while a game uses those modes, as the Super Game Boy's border changes the Game Boy's size |
| 6 | Region? | From the cartridge's header: 60 Hz or 50 Hz, with a setting to override, as the NES has |
| 7 | Copier headers and file types? | `.sfc`, `.smc`, `.swc` and `.fig`. A 512-byte copier header is dropped, and a game is hashed without it, as No-Intro lists it. The board (LoROM, HiROM, ExHiROM and the chips) comes from the header, scored as bsnes does, with a short list of fixes for the headers that lie |
| 8 | The Super Game Boy? | Later. Tessera's Game Boy core already gives Super Game Boy colors and borders. Running the real cartridge with the Game Boy inside it is in Not yet |
| 9 | Satellaview, Sufami Turbo, MSU-1? | Later, in that order of doubt: listed in Not yet |
| 10 | Controllers beyond the pad? | The multitap (five players), the mouse, and the Super Scope and Justifier aimed with a pointer or touch. Their own step |

## Parts

| Part | Where | Notes |
|---|---|---|
| 65C816 (3.58 MHz at most) | `crates/cpu/src/wdc65816.rs` | Both modes, 8- and 16-bit registers, every addressing mode's cycles, the bus accesses of each, and the interrupts' timing. The SA-1 is a second one |
| SPC700 (about 1.025 MHz) | `crates/cpu/src/spc700.rs` | Sony's sound processor, with its three timers and the boot ROM (64 bytes, written out here: it's too short to protect and every emulator carries it) |
| Memory and the bus | `systems/snes` | The master clock at 21.477 MHz (NTSC), accesses of 6, 8 or 12 clocks by address, open bus, the mappers, WRAM |
| Interrupts, DMA, HDMA | `systems/snes` | NMI and the H/V timer to the clock, DMA's start and its cycles, HDMA per line, the multiplier and divider's delay, automatic joypad reading |
| Picture | `systems/snes` | Eight background modes, mode 7, offset-per-tile, windows, color math, mosaic, sprites with their per-line limits, 512-wide and interlaced modes, overscan |
| Sound | `systems/snes` | The S-DSP: eight voices of BRR samples, envelopes, pitch modulation, noise, echo with its filter, Gaussian interpolation |
| Cartridge chips | `systems/snes` | Super FX, SA-1, DSP-1 to 4, S-DD1, SPC7110, CX4, OBC1, ST010 and ST011, ST018 (an ARM, on [the GBA's processor](../gba/plan.md)), and two clocks |
| Saves | `systems/snes` | Battery RAM, as other emulators' `.srm`, and the clocks' time |

## Features

| Feature | How it's played | Checked with |
|---|---|---|
| Saves | As other emulators' `.srm`, so they move in and out | One game, and RetroArch's Snes9x and bsnes cores both ways |
| Super FX | Nothing to set | Star Fox, Yoshi's Island, Doom |
| SA-1 | Nothing to set | Super Mario RPG, Kirby Super Star |
| DSP chips | The chip's file in the `bios` folder | Super Mario Kart, Pilotwings |
| S-DD1 and SPC7110 | Nothing to set; the clock keeps time while you're away | Star Ocean, Tengai Makyou Zero |
| CX4 | The chip's file | Mega Man X2 and X3 |
| Two to five players | The multitap as a setting, per game | Super Bomberman |
| Mouse | A mouse, a stick or touch | Mario Paint |
| Light guns | A pointer or touch | Super Scope 6, Lethal Enforcers |
| High resolution and interlace | The picture changes size | Seiken Densetsu 3, RPM Racing |
| Both regions | By the game, or a setting | A European game at 50 Hz |
| Cheats | Game Genie and Pro Action Replay | A known code of each |
| With every system | Save states, rewind, fast-forward, shaders, RetroAchievements' memory, the on-screen gamepad | The app |

## Steps

Each step ends with something that can be checked, and is its own pull
request or a few.

### 0. Groundwork

- [x] `snes` in the loader: the system, its file types and folders, copier
  headers dropped, the title, region, wiring and chip read from the
  header, and its checksum (2026-12-25). A library of 1,596 files was
  read: [what it holds](README.md#the-library-it-was-read-against). Not
  yet: each game's wiring compared with a No-Intro list, and the fixes
  for headers that lie
- [x] What the app knows before the core exists: the buttons, the chips'
  files by name and size, both frame rates (2026-12-25)
- [x] `tools/fetch-snes-test-roms.sh`, pinned by SHA-256 like the others
  (2026-12-25), and run once from its pins. The SPC700's single steps,
  gilyon's snes-tests (both processors, run on the console) and
  undisbeliever's glitch tests, built and as source; the 65C816's single
  steps (475 MB) with `--cpu-steps`, and PeterLemon's ROMs (260 MB, no
  license stated) with `--more`. Still to find: blargg's tests of the
  sound chip, which have no home of their own

**Done when:** SNES games show in the library with their titles, and
starting one says they can't be played yet.

### 1. The processors

- [x] The 65C816, against its single-step tests: all 5,080,400 pass, in 512
  files (each instruction in native and in emulation mode), with every
  cycle checked: a read or a write by its address and value, and a cycle
  with no access by its place (`crates/cpu/src/wdc65816.rs`,
  `crates/cpu/tests/wdc65816.rs`, 2026-12-25). Three things the tests
  settle that the data sheet leaves loose: emulation mode writes nothing
  in the spare cycle of a shift in memory, the second byte of `WDM` isn't
  fetched, and the instructions the 6502 didn't have step outside the
  stack's page until they end. The tests start emulation mode with the
  stack anywhere; the runner puts it in page one first, where the chip
  keeps it. In 264 cases the tests and the console differ, and the
  console is followed: `(dp,X)` in emulation mode reads its pointer's
  second byte from the same page as the first, which gilyon's test ROM
  checks on hardware; the runner sets those cases aside and counts them
- [x] The SPC700, against its single-step tests: all 256,000 pass, in 256
  files, with every cycle checked the same way (`crates/cpu/src/spc700.rs`,
  `crates/cpu/tests/spc700.rs`, 2026-12-25)
- [x] What the single steps don't reach, by unit tests written from the
  data sheet: reset, NMI and IRQ in both modes and when each is seen,
  and `WAI` ending on an interrupt that isn't taken. These are the first
  things the test ROMs of step 2 run on the whole machine

**Done when:** every case of both passes, bus accesses included.

### 2. Memory, timing and the first picture

- [x] The bus, its speeds, the mappers with no chip, WRAM, open bus
  (`systems/snes/src/bus.rs`, `cart.rs`, 2026-12-25). A cycle is 6, 8 or
  12 ticks by its address; the clock steps two ticks at a time where
  something is due and in one go where nothing is
- [x] NMI, the H/V timer, DMA, HDMA, the multiplier and divider, the pad
  (2026-12-25), in the order and with the delays bsnes measured. Not yet
  checked against a test ROM of their own: that's the last item here
- [x] The picture (`systems/snes/src/ppu.rs`, 2026-12-25): all eight
  modes, mode 7, offset per tile, sprites with their two limits, both
  windows, color math, mosaic, the 512-pixel modes, interlace and
  overscan. It's drawn up to the processor's dot whenever a register is
  about to change, so a change in the middle of a line lands on its dot.
  The chip's own pipeline is followed where bsnes follows it: a
  background's tiles are fetched eight pixels at a time ahead of where
  they show, each background at its own tick, so a scroll written in a
  line takes hold at the next tile fetched; the next line's sprites are
  looked for one every eight ticks along the line and their tiles fetched
  after its last pixel; brightness rounds as bsnes's does
- [x] gilyon's processor test ROMs on the whole machine: the 65C816's
  basic (1,107 tests) and full (1,610) and the SPC700's all end in
  "Success", the last through the sound unit's boot ROM and ports
  (`systems/snes/tests/cpu_roms.rs`, 2026-12-25), with a state taken
  midway going on to the same picture
- [x] Nine games with no chip reach their title or first screen, drawn
  right by eye (2026-12-25): *Super Mario World*, *A Link to the Past*,
  *F-Zero*, *Super Metroid*, *Chrono Trigger*, *Donkey Kong Country*,
  *Final Fantasy III*, *Contra III* and *Super Castlevania IV*. Eight to
  ten times real speed on a desktop, without sound
- [x] Peter Lemon's processor test ROMs: all 30 (23 for the 65C816, 7 for
  the SPC700) show PASS for every case and no FAIL, `STP` after the reset
  it asks for (`systems/snes/tests/peterlemon.rs`, 2026-12-25)
- [x] Peter Lemon's picture ROMs against the reference pictures that come
  with them (`crates/loader/examples/snes_pictures.rs`, 2026-12-25). Of
  the 91 that load and have one, 35 are the same to the pixel and 20 are
  within a shade (another emulator's rounding): backgrounds in each
  depth and size, tile flips, the color-math and HDMA pictures, windows,
  mode 7 drawn a pixel and a line at a time. The 36 others, explained:
  demos that move or page through results and so don't match a still
  (the SPC700 tests, the waves, rotations and mosaics, the videos); six
  whose reference is another size (512 pixels shown twice as tall, or
  225 lines); the interlaced ones, whose references are nine rows lower
  or smoothed between fields, or (InterlaceRPG and InterlaceSimpsonsHDMA)
  differ only in the first of each line's 512 pixels, which is black
  here as in bsnes; and `RedSpace9BitHDMA`, which differs in 8.9% of its
  pixels by the brightness's rounding, where this core's picture is
  bsnes's to the pixel. They found one fault, fixed: an empty sub screen shows the
  backdrop in the 512-pixel modes, not the fixed color
- [x] undisbeliever's 29 ROMs run (2026-12-25). The ten for the first
  processor revision's DMA fault show green squares with scan lines, as a
  later revision does. The others show glitches of particular consoles
  (a write to INIDISP caught early, HDMA latched late) and come with no
  picture of what a console shows: they run and draw, and nothing more
  is claimed for them
- [ ] A test ROM for the interrupts' and the timers' timing: none of the
  above checks when NMI and IRQ arrive, to the cycle
- [x] Speed on a handheld: measured in step 5

**Done when:** the test ROMs pass or are explained, and a game with no chip
shows its title screen (silent, or hung where it waits for sound).

### 3. Sound

- [x] The SPC700's side: ports, timers, the boot ROM
  (`systems/snes/src/apu.rs`, 2026-12-25), brought forward so games get
  past their wait for it. It's brought up to the main processor's clock
  at each access to a port
- [x] The S-DSP, by the sample (`systems/snes/src/dsp.rs`, 2026-12-25):
  the eight voices, the BRR decoder and its filters, both kinds of
  envelope, pitch modulation, noise, the echo and its eight taps, the
  Gaussian interpolation; the arithmetic is blargg's, as bsnes carries
  it. A whole sample is made at once, where the chip spreads the work
  over 32 cycles: a register written between two samples is heard from
  the next. The nine games of step 2 and five of Peter Lemon's sound
  demos all make sound, at 6.7 to 9 times real speed on a desktop. Set
  against bsnes's sound in step 4: alike in 345 of 359 games
- [ ] The sound test ROMs, and `.spc` files played as a check by ear

**Done when:** the sound tests pass or are explained, and a starting list
of 20 games reaches play with sound, heard on desktop and a handheld.

### 4. First games

- [x] Saves (2026-12-25): battery memory kept and given back as other
  emulators' `.srm`. Of the 405 games with a battery that ran, 276 wrote
  to it in 25 seconds. Not yet moved to and from another emulator
- [x] A first sweep of the games with no chip
  (`crates/loader/examples/snes_sweep.rs`, 2026-12-25): of 1,596 files
  1,477 ran, none stopped with an error, and every save state replayed
  to the same picture, sound and memory.
  [Compatibility](compatibility.md) has the numbers
- [x] The same games in bsnes, frame for frame (2026-12-25): of 359
  verified dumps, 338 end on bsnes's picture to the pixel after 25
  seconds with buttons pressed, and of 130 test ROMs, 125. What the
  comparison found and fixed:
  - `WAI` left its wait a cycle late
  - the sound unit was brought up to the processor only to a whole
    instruction; now to the half cycle, a port read sampled mid-cycle
  - the sound chip's rate: 32,040 samples a second, not 32,000
  - the 512-pixel modes' mixing of neighbors, and mosaic's rules
  - a pixel's place on the line, and the timing of NMI, the H/V timer,
    DMA, HDMA, the pad's automatic reading and reset, ported from bsnes
  - sprites looked for and fetched along the line, and backgrounds'
    tiles fetched ahead of where they show
  - brightness's rounding
  - HDMA's request timing, from bsnes's change of 2026-12-02
  - the processor's read in place of an idle cycle when an interrupt is
    waiting
  - a picture counted for every field a single transfer runs through,
    and kept as it stood when its field ended
- [ ] The games and test ROMs that still differ, listed in
  [compatibility](compatibility.md#what-still-differs)

**Done when:** the sweep's failures are fixed or listed.

### 5. In the app

- [x] Settings (2026-12-25): the region, by the header or chosen, and
  cropping the 239-line picture to 224. The multitap is with the other
  controllers, in step 7
- [x] Cheats (`systems/snes/src/cheats.rs`, 2026-12-25): Game Genie and
  Pro Action Replay codes, decoded as Snes9x and bsnes do and checked
  against six codes published in both forms. A code for ROM changes the
  ROM's byte, so every mirror reads it; one for memory is rewritten each
  frame
- [x] Saves to and from RetroArch's cores (2026-12-25): the same bytes,
  checked against bsnes both ways with five games
  ([saves](saves.md)). Not tried against Snes9x
- [x] Speed (2026-12-25): eight games played for a minute each take 2.4
  to 3.6 ms a frame on a handheld with a Snapdragon 865 and 2.1 to 2.9 ms
  on a desktop, emulation alone, inside the 5 ms budget (*Super Metroid*
  and *Donkey Kong Country* fastest, *Super Mario World* slowest)
- [x] Played in the app on a handheld (2026-12-25): a game started from
  the library at full speed with sound, its settings page showed, and it
  was quit and resumed where it was left
- [ ] Played in the app on a desktop, and a battery save made in the app

**Done when:** a game is played, saved and resumed in the app on both.

### 6. Cartridge chips

- [x] Super FX (2026-12-26): the GSU, ported from bsnes
  (`systems/snes/src/superfx.rs`). It runs beside the console and catches
  up where bsnes has it catch up, stopping part way through an
  instruction when that is where the console overtakes it. Eight games
  (*Star Fox*, *Starwing*, *Star Fox 2*, *Yoshi's Island*, *Stunt Race
  FX*, *Doom*, *Vortex*, *Dirt Trax FX*) show bsnes's picture on every
  one of 1,500 frames, with buttons pressed and without
- [x] SA-1 (2026-12-26): a second 65C816 on the console's processor code
  (`systems/snes/src/sa1.rs`), with bsnes's timing: two ticks a step,
  and more steps where both processors are at the same memory. Its
  timers, arithmetic, bit reader, transfers and character conversion.
  The library's seven games (*Super Mario RPG*, *Kirby Super Star*,
  *Kirby's Dream Land 3*, *PGA Tour 96*, *PGA European Tour*, *Power
  Rangers Zeo: Battle Racers*, *Dragon Ball Z: Hyper Dimension*) show
  bsnes's picture on every one of 1,500 frames, both ways
- [ ] Speed with a chip, on a handheld with a Snapdragon 865, emulation
  alone, a minute of each (2026-12-27). The budget is 5 ms a frame;
  real time is 16.7, so every game here plays at full speed either way.
  - [x] The SA-1's games took up to 7.5 ms (*Kirby Super Star* 7.50,
    *Super Mario RPG* 7.12). In most of them the chip spends nearly all
    its time waiting for the console: in those two and *Kirby's Dream
    Land 3*, 85 to 92 of every 100 instructions go round a loop that
    changes nothing. The core now sees such a loop, and passes the time
    in it by the clock alone until something the loop reads is written,
    an interrupt comes or the chip's timer stops; a chip the console
    holds, and one asleep in `WAI`, pass time the same way. Every one
    of the 33 SA-1 games gives the same picture and sound as before on
    each of 3,600 frames. *Kirby Super Star* takes 4.98 ms now, *Super
    Mario RPG* 4.89, *Power Rangers Zeo* 4.27 and *Panic Bomber World*
    4.84; *Dragon Ball Z: Hyper Dimension*, *PGA Tour 96* and *Kakinoki
    Shougi* 3.7 to 3.9. On a desktop the 33 average 4.5 ms where they
    averaged 5.8
  - [ ] Five SA-1 games count while they wait, so their loops aren't
    seen: *Jikkyou Oshaberi Parodius* (7.09 ms), *Saikousoku Shikou
    Shougi Mahjong* (7.66), *Shin Shougi Club* (6.40), *Taikyoku Igo:
    Idaten* (6.38) and *Asahi Shinbun Rensai: Katou Hifumi Kudan Shougi*.
    A loop whose only change is a number going up could pass by the
    clock too, with the number worked out when the console reads it
  - [ ] *Marvelous* takes 5.37 ms: its chip is busy, not waiting
  - [ ] The Super FX: *Stunt Race FX* takes 5.17 ms, *Star Fox* 4.88
    and *Doom* 4.26. *Yoshi's Island* isn't measured on a handheld (4.9
    ms on a desktop, where *Stunt Race FX* takes 4.8)
  - [x] A DSP-1 game takes 2.86 ms (*Super Mario Kart*)
- [x] A Super FX game and an SA-1 game played in the app on a handheld
  (2026-12-27), with a game for each of the other chips: all started and
  sounded right. How long a frame takes there is in the item above
- [x] The DSP family and Seta's two NEC chips, from their files
  (2026-12-26): the µPD7725 and the µPD96050 as one processor
  (`systems/snes/src/necdsp.rs`), on the five boards they came on. Of
  eleven games set against bsnes on every one of 1,500 frames, once left
  alone and once with the buttons, nine show its picture throughout;
  *Dungeon Master* differs on one frame with the buttons, and *F1 ROC
  II* in one column of pixels on seven lines through its demonstration
  race, which is the console's timing and not the chip's (the picture is
  the same at any speed of the chip)
- [x] OBC1, S-DD1 and CX4 (2026-12-26). The OBC1 stands between the
  console and the save memory (`systems/snes/src/obc1.rs`). The S-DD1
  maps the ROM a megabyte at a time and unpacks graphics into a transfer
  as the console reads them (`systems/snes/src/sdd1.rs`). The CX4 is a
  Hitachi HG51B169 running the program in the game's ROM, with a table
  from the chip's file, at bsnes's timing (`systems/snes/src/cx4.rs`).
  *Metal Combat*, *Mega Man X2* and *Mega Man X3* show bsnes's picture
  on every one of 1,500 frames, with buttons pressed and without.
  *Street Fighter Alpha 2* shows the same screens at the same times, and
  its opening's random sparks land elsewhere: see
  [what still differs](compatibility.md#what-still-differs)
- [ ] The CX4's table worked out by the core, so that its games need no
  file
- [x] SPC7110, the two clocks and the ST018 (2026-12-26), each after
  bsnes's. The SPC7110 unpacks graphics, reads its data ROM through a
  stepping pointer, multiplies and divides, and gives the console the
  ROM itself (`systems/snes/src/spc7110.rs`). Sharp's S-RTC and Epson's
  RTC-4513 keep the time the game set, count on while it runs, and are
  kept after the save memory with the time of saving, so that they are
  put forward by the time away (`systems/snes/src/rtc.rs`). The ST018
  is an ARM on [the GBA's processor](../gba/plan.md), with a mailbox to
  the console (`systems/snes/src/st018.rs`)
- [x] A game with each of those run, and with a DSP-3 and an ST011
  (2026-12-26): see [compatibility](compatibility.md). Eight games,
  against bsnes. The three with an SPC7110 pass the check program they
  carry and then play as bsnes does, frame for frame; two faults were
  found on the way and mended. A clock that the game had stopped was
  put forward by the time away, which *Tengai Makyou Zero*'s check of
  its battery won't have. And a product or a quotient could be read on
  the very tick its wait ended, where bsnes has it a tick later, which
  turned that game's title by a different angle. The games with an
  S-DD1, an S-RTC and a DSP-3 match too. The two with an ST011 and an
  ST018 reach bsnes's screens and aren't the same on every frame
- [x] The sweep again, over the games with a chip: step 8's, with the
  chips' files in place (2026-12-27)

**Done when:** every game in the library with a chip starts, given its file.

### 7. Controllers

- [x] The multitap, the mouse, the Super Scope and the Justifier, as a
  Controllers setting (2026-12-27). Against bsnes: *Super Bomberman 2*'s
  battle with four players, *Vegas Stakes* and *Pieces* by mouse, and
  *Super Scope 6* and *Lethal Enforcers* with a gun held still
- [ ] Each played in the app
- [ ] A second Justifier

**Done when:** each is played with a game that needs it.

### 8. Compatibility

- [x] The whole library, with sound, on desktop and a handheld
  (2026-12-27): 2,675 files, none stopped, every save state played on
  the same, and the handheld and the desktop alike to the last sample
  and pixel. It found a blank screen in three games and 359 wrong frames
  in a fourth, all four now the same as bsnes
  ([the page](compatibility.md#a-second-larger-library))
- [ ] The two competition cartridges' boards
- [x] The games list, the test ROMs' page and the player's page
  (2026-12-27): [known issues and games played](compatibility.md#known-issues),
  [test ROMs](test-roms.md) and
  [the player's page](../../guide/super-nintendo.md), and the roadmap
  says playable

**Done when:** the pages are written and the roadmap says playable.

## Left for later

What was seen on the way and not followed, beside the open items in the
steps above.

- [ ] Three of Peter Lemon's Super FX ROMs (`PlotPixel` at 256×192, in 2,
  4 and 8 bits) differ from their reference pictures in 0.9% of the
  picture ([test ROMs](test-roms.md#known-failures))
- [ ] *Super 11-in-1*, an unlicensed collection, shows nothing
- [ ] The ST011 and ST018 games aren't bsnes's on every frame: *Hayazashi
  Nidan Morita Shougi* is a frame ahead from its first fade, and its
  sequel's demonstration differs where the ARM thinks out a move
  ([compatibility](compatibility.md#the-chips-that-library-lacked))
- [ ] *Yoshi's Safari* differs from bsnes on 6 of 2,400 frames with the
  Super Scope held still
- [ ] Saves to and from RetroArch's Snes9x core, tried with a game: only
  bsnes has been ([saves](saves.md))
- [ ] The SA-1's games timed again on a handheld. A wait with no timer
  stop ahead went round an instruction at a time in release builds until
  2026-12-27, so the numbers in step 6 may be a little high

## Not yet

- The Super Game Boy as a cartridge, with the Game Boy running inside it.
- Sufami Turbo. (The Satellaview and its downloads have
  [a plan of their own](satellaview.md), and play since 2026-12-27.)
- MSU-1, the add-on made by emulator authors for CD sound and video.
- Linking two consoles, and netplay: with the roadmap's netplay.
- A sharper mode 7, widescreen and other things the console didn't do.

## Risks

| Risk | What we do |
|---|---|
| Keeping the processor, the sound processor and the picture in step costs speed | Each catches up only when another touches it, as the other cores do. Measured in step 2 and again in step 3; the budget is the roadmap's |
| A Super FX or SA-1 game runs a second processor as fast as the first | Measured in step 6 with the heaviest game of each before the rest of the chips |
| Headers lie about the board | The library is read in step 0 and every game's board compared with a No-Intro list before a core exists |
| The chip files are named differently by every emulator | The names bsnes, Snes9x and RetroArch use are all accepted, checked by size and hash |
| Test ROMs cover less of the SNES than of the GBA | Where there's no test, bsnes and Mesen2 are run side by side on the case and their sources read |

## References

- **Hardware:** [the SNESdev wiki](https://snes.nesdev.org/wiki/), and
  [fullsnes](https://problemkaputt.de/fullsnes.htm)
- **Tests:** the single-step tests for the
  [65C816](https://github.com/SingleStepTests/65816) and the
  [SPC700](https://github.com/SingleStepTests/spc700) (MIT),
  [gilyon's snes-tests](https://github.com/gilyon/snes-tests) (MIT),
  [undisbeliever's snes-test-roms](https://github.com/undisbeliever/snes-test-roms)
  (Zlib) and [PeterLemon's SNES ROMs](https://github.com/PeterLemon/SNES)
  (no license stated)
- **Code that may be ported, credited:** [bsnes](https://github.com/bsnes-emu/bsnes)
  (GPL-3.0), [Mesen2](https://github.com/SourMesen/Mesen2) (GPL-3.0) and
  [ares](https://github.com/ares-emulator/ares) (ISC). Snes9x's license
  forbids commercial use and isn't compatible with ours: it's read for
  behavior only, and no code is taken
