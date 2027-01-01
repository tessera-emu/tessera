# Genesis plan

Agreed 2026-12-28.

**Goal:** a Genesis and Mega Drive core that is accurate first: its
processors pass the single-step tests with every bus access checked, its
video chip passes the tests the best emulators are measured by, it plays
the whole library, and it has everything the console's controllers and
cartridges could do. Then the Master System, Game Gear and SG-1000 on
the same parts, to the same standard.

**Order:** fourth in [Phase 6](../../ROADMAP.md#phase-6-next-systems), right
after the Super Nintendo it shares that place with. Its Z80, its second sound chip and one of its video
chip's modes are the Master System's, so this work is most of that
console's too.

## What proves it

| Question | Passes when |
|---|---|
| Are the processors right? | Every case of the single-step tests passes for the 68000 and the Z80, with every bus access checked, apart from cases known to be wrong in the tests, set aside and counted |
| Is the timing right? | The shared test ROMs for the video chip's queue, DMA, the counters and interrupts pass, apart from a short list of failures each with its reason, as [the NES's](../nes/test-roms.md#known-failures) has. Both of Titan's Overdrive demos play through, which few emulators manage |
| Is the sound right? | The FM chip is Nuked-OPN2's, made from pictures of the chip itself, and gives the same samples as the original on the same register writes |
| Do games play? | Every game in a library of 1,096 starts and runs without the app, and a list of games played is kept, as the [Game Boy's](../gb/compatibility.md) is |
| Is it fast enough? | Emulation plus drawing under 5 ms a frame on a handheld with a Snapdragon 865 (the roadmap's budget), with the exact FM chip |
| Does everything work? | Each row of [Features](#features) is checked with a game that uses it |
| Is it deterministic? | The session's `replay` example gives the same memory, picture and sound on every playback |

## Decisions

All thirteen decided 2026-12-28: the first three by choice, the rest as
recommended.

| # | Question | Decided |
|---|---|---|
| 1 | How much is in this plan? | The Genesis and Mega Drive first, then the Master System, Game Gear and SG-1000 as [step 9](#9-the-master-system-game-gear-and-sg-1000) . The Z80, the PSG and the video chip's Master System mode are written from the start so those need only their own memory, ports and older video modes. The Sega CD and 32X come after, with a plan of their own |
| 2 | What is it called? | One system, `megadrive` (the crate and the id, as [Adding a system](../adding-a-system.md) has it), shown as "Genesis", or "Mega Drive" if the player says so in Settings › General. Its folders are `genesis`, `megadrive` and `megadrivejp` |
| 3 | The FM chip: written here, or ported? | Ported from Nuked-OPN2 (LGPL-2.1-or-later, which the GPL allows), credited. It follows the chip gate by gate, and nothing written from the documents matches it. Both chips it knows: the YM2612 of the first model, with the step in its output that gives the console its sound, and the cleaner YM3438 of later ones, as a setting |
| 4 | Interpreter or recompiler? | Interpreter only. The 68000 runs at 7.67 MHz; what costs is keeping it, the Z80, the video chip and the FM chip in step |
| 5 | How exact are the processors? | By the cycle, with each read and write on the cycle the chip makes it. The single-step tests give those for both |
| 6 | How exact is the picture? | By the video chip's slots: its four-entry queue, DMA's speed in and out of the picture, and a register change drawn from the dot it lands on. Games change the palette, scroll and width mid-line, and the demos that test emulators lean on the queue |
| 7 | The boot ROM (TMSS)? | Not needed. Games start without it, as on the first consoles, which had none. If the file is in the [`bios` folder](../../guide/files.md) a setting runs it first |
| 8 | Region? | From the cartridge's header: Americas, Japan or Europe, at 60 Hz or 50 Hz, with a setting to override. A game for several starts as Americas |
| 9 | Which pad? | The six-button pad, with a setting per game for the three-button one, which a few early games need. The tap for four players, the mouse and the light guns get their own step |
| 10 | File types? | `.md`, `.gen`, `.smd` and `.bin`. A copier's `.smd` is put back in order and hashed as No-Intro lists it. `.bin` is a disc's too, so it counts only in the system's folders |
| 11 | Sonic & Knuckles' second cartridge? | The slot the Super Nintendo's memory pack uses (`System::slot`): a "Locked-on game" row while Sonic & Knuckles runs |
| 12 | Cartridges with a chip? | Battery RAM and the bank switching Sega's large games use in the first games. The serial memory (EEPROM) of some forty games from a list, since the header doesn't say. Virtua Racing's processor (the SVP) in the cartridge step: one game, and it needs no file. Unlicensed boards after the licensed library plays |
| 13 | Picture size and sound rate? | The picture is 320×224 or 256×224 as the game sets it, 240 high at 50 Hz, and twice as high only in the interlaced mode two games use. Sound leaves at the FM chip's own rate (53,267 Hz at 60 Hz), the PSG mixed in at the console's balance, through the first model's filter |

## Parts

| Part | Where | Notes |
|---|---|---|
| 68000 (7.67 MHz) | `crates/cpu/src/m68k.rs` | Every instruction and addressing mode with its cycles and bus accesses, the prefetch, exceptions (address error included, which games hit), interrupts by level. The Sega CD, Neo Geo and Saturn use it later |
| Z80 (3.58 MHz) | `crates/cpu/src/z80.rs` | The whole chip, the undocumented instructions and flags included. The Master System's main processor later. The Game Boy's `sm83` is a cousin, not this |
| Memory and the bus | `systems/megadrive` | The master clock at 53.693 MHz (60 Hz) or 53.203 MHz (50 Hz), the 68000's 64 KB and the Z80's 8 KB, the Z80's window into the cartridge, bus request and reset between the two, open bus, the version register |
| Picture | `systems/megadrive` | The 315-5313: two scrolling planes and a window, 80 sprites with their limits per line, shadow and highlight, both widths, interlace, the counters, three interrupts, the queue, DMA (copy in, fill, copy within), the Master System's mode |
| Sound | `systems/megadrive` | The YM2612 (six FM voices, the sixth also a sample player, two timers, its busy flag) and the SN76489 PSG (three tones and noise) |
| Cartridges | `systems/megadrive` | Plain ROM to 4 MB, Sega's bank switching, battery RAM, EEPROMs, lock-on, the SVP, Codemasters' J-Cart with its two extra ports |
| Controllers | `systems/megadrive` | Three ports of seven lines each; what's plugged in answers on them |
| Saves | `systems/megadrive` | Battery RAM and EEPROM, as other emulators' `.srm` |

## Features

| Feature | How it's played | Checked with |
|---|---|---|
| Saves | As other emulators' `.srm`, so they move in and out | One game, and RetroArch's Genesis Plus GX, PicoDrive and BlastEm cores both ways |
| Large cartridges | Nothing to set | Super Street Fighter II |
| EEPROM saves | Nothing to set | NBA Jam, Wonder Boy in Monster World |
| Lock-on | The "Locked-on game" row | Sonic 3 & Knuckles, Knuckles in Sonic 2 |
| SVP | Nothing to set | Virtua Racing |
| Six buttons | The default; three as a setting | Street Fighter II' Special Champion Edition |
| Four players | The tap as a setting, per game; J-Cart games need nothing | Mega Bomberman, Micro Machines 2 |
| Mouse | A mouse, a stick or touch | Fun 'n Games |
| Light guns | A pointer or touch | Menacer 6-Game Cartridge, Lethal Enforcers |
| Shadow and highlight | Nothing to set | Ecco the Dolphin, Vectorman |
| Interlace | The picture changes size | Sonic 2's two-player mode |
| All three regions | By the game, or a setting | A European game at 50 Hz, a Japanese-only game |
| Both FM chips | A setting | A game with a sampled voice, heard both ways |
| Cheats | Game Genie and Action Replay codes | A known code of each |
| With every system | Save states, rewind, fast-forward, shaders, RetroAchievements' memory, the on-screen gamepad | The app |

## Steps

Each step ends with something that can be checked, and is its own pull
request or a few.

### 0. Groundwork

- [x] `megadrive` in the loader: the system, its file types and folders,
  `.smd` files put back in order, and the title, region, serial, RAM and
  checksum read from the header (2026-12-28). A `.bin` is a Genesis game
  by what it holds, and the library takes one only inside the system's
  folders: all but 51 of the library's games are named that way
- [x] The library read (2026-12-28): 1,177 files at first, 1,141 of them
  Genesis games; then, set in order around a No-Intro set, 1,097 files
  and 1,096 games. [What it holds](README.md#the-library-it-was-read-against):
  a quarter of the checksums are wrong, 47 games give no region, and one
  is over 4 MB
- [x] The list of games with an EEPROM, with each one's wiring, from
  BlastEm's `rom.db` (2026-12-28): 29 rows, which 52 files in the
  library match. Not yet: the boards a header can't name (the unlicensed
  ones), which wait for step 6
- [x] What the app knows before the core exists: the buttons, the boot
  ROM by name and size, both frame rates (59.92 and 49.70), its icons
  (2026-12-28)
- [x] `tools/fetch-megadrive-test-roms.sh`, pinned by SHA-256 like the
  others, and run once from its pins (2026-12-28): the single-step tests
  for the 68000 (125 files, gzipped; no license stated) and the Z80
  (1,604 files, MIT). Still to find, with a home that can be pinned and a
  license: Nemesis's test ROM for the video chip's queue, built ROMs of
  the 240p Test Suite and MDFourier (their GitHub releases hold the
  sources and the analysis program, not the ROMs), both Overdrive demos,
  and `zexdoc` and `zexall`

**Done when:** Genesis games show in the library with their titles, and
starting one says they can't be played yet.

### 1. The processors

- [x] The 68000, against its single-step tests: 1,000,060 cases in 124
  files, none failing, with every register, both words read ahead,
  memory, each bus cycle (its kind, length, function code, address, size
  and value), the idle cycles between and the case's length checked
  (`crates/cpu/src/m68k.rs`, `crates/cpu/tests/m68k.rs`, 2026-12-28).
  The address error's long frame is among them, with what each
  instruction had already done when it struck. A second test holds the
  decoder to the tests' own list of which opcodes are instructions.
  The tests were made with another emulator, and 10,692 cases are set
  aside as wrong, by rule, in the runner. All but three are run all the
  same, against what the chip does, and match: 3,736 of `ASR` by more
  than the operand's size on a negative number, where the tests clear C
  and X; 731 of `ADDQ` and `SUBQ` of a long to an address register,
  which take 8 cycles (6 in the tests); and 6,222 divisions that
  overflow, which set N and clear Z (left alone in the tests), 1,265 of
  them `DIVS` that only find it out at the end (always early in the
  tests). The manual and BlastEm agree on each, and Jorge Cwik's
  measurements of the chip on the last. The three not run: two of
  `ASL.b` that expect all 32 bits to change, and the one division by
  zero, which stacks the address of the division where the manual and
  BlastEm stack the next instruction's. What the tests settle is in the
  module's first lines
- [x] The Z80, against its single-step tests: all 1,604,000 pass, in 1,604
  files (every instruction, the undocumented ones and both index
  prefixes included), with the pins checked at every T-state: the
  address, the data and which of read, write, memory and port request is
  low (`crates/cpu/src/z80.rs`, `crates/cpu/tests/z80.rs`, 2026-12-28).
  Three things the tests settle that the manuals leave out: an index
  prefix counts as an instruction that left the flags alone, for the two
  undocumented flags of `SCF` and `CCF`; a block instruction that
  repeats takes those two flags from its own address, and the port ones
  spoil parity and half-carry too; and the last byte of an indexed bit
  instruction is read as data, not fetched, so the refresh counter
  doesn't move. Not yet: `zexdoc` and `zexall` as a second opinion,
  which have no home that can be pinned
- [x] What the single steps don't reach, by unit tests from the manuals
  (2026-12-28). The 68000, 16 tests: reset, interrupts by level and mask
  with their frame and 44 cycles, an autovector or the device's own,
  `STOP`, the illegal instruction and both unused lines, trace, an
  address error inside an address error's frame, which halts it, and
  what a division costs and leaves when it overflows. The
  Z80, 9 tests: reset, the three interrupt modes and their lengths, the
  other interrupt, `HALT`, and the instruction `EI` waits. Not here: a
  bus error, which no system on this processor raises, and the idle
  cycles before a reset's first read
- [ ] `CHK`'s flags follow the tests, where BlastEm has them otherwise
  and the manual leaves them undefined; and BlastEm doesn't count a
  `DIVU` whose quotient is exactly 0x10000 as an overflow, where the
  tests and this do. Both to settle against a test made on the console

**Done when:** every case of both passes, bus accesses included.

### 2. Memory, timing and the first picture

- [x] The bus: the 68000's map, the Z80's, the window between them, bus
  request and reset, the version register, open bus, and the waits
  BlastEm measured: memory refresh, the Z80's side, the window
  (`systems/megadrive/src/bus.rs`, 2026-12-28). The sound chips' places
  are empty until step 3. Looser than BlastEm still: the Z80 isn't kept
  off the bus while the 68000 waits on the video chip. (The Z80 lets go
  of its bus within six of its clocks since 2026-12-29; it used to finish
  its instruction, and *Lillehammer '94* waits for less)
- [x] The video chip's registers, counters and interrupts to the master
  clock, in both widths and both frame rates (`vdp.rs`, with its slot
  tables, queue and DMA ported from BlastEm's `vdp.c`, 2026-12-28)
- [x] The picture: planes, window, sprites and their limits, priority,
  shadow and highlight, drawn slot by slot, so a change shows from the
  dot it was made at. Not here: the borders, the chip's debug register,
  the extra line of an interlaced field, and the Master System's mode,
  which is step 9
- [x] The queue and DMA, slot by slot, and the 68000 held while DMA runs
- [x] The test ROMs, run headless ([results](test-roms.md)): Nemesis's
  port test 122 of 122, his sprite masking test 9 of 9 at each width,
  jsgroth's fifteen basic tests all passing. Pinned in the fetch script
  with the rest that were found, the two Overdrive demos and `zexdoc`
  and `zexall` among them
- [ ] The tests that are read by eye, against pictures from a console;
  (the speed is under step 3)

**Done when:** the video test ROMs pass apart from a short list with
reasons, and a test ROM's picture matches its reference.

### 3. Sound

- [x] Nuked-OPN2 1.0.12 ported to Rust (`ym2612.rs`, 2026-12-28) and
  set beside the original, built from its C, on fourteen scripts of
  register writes: every algorithm and feedback, every operator
  setting, SSG-EG, the LFO, the third channel's modes, both timers, the
  sample player, the busy flag, the test registers, and a million
  random writes. 134 million steps for each of the two chips, and every
  one's output and every read the same. It runs a little faster than
  the C: a twentieth of a desktop's core
- [x] The PSG, ported from BlastEm's, with the noise the Sega version
  of the chip makes: 57,337 bits before it comes round (`psg.rs`)
- [x] The Z80 running sound drivers, with the FM chip run up to the
  clock of whichever processor touches it, so its timers and busy flag
  read as they would. Sonic the Hedgehog, Streets of Rage 2 and Gunstar
  Heroes all play music headless; nobody has listened to it yet
- [x] Mixing at the FM chip's own rate, with the other chip averaged
  over each sample and the first model's filter (one pole at 3.4 kHz)
- [ ] A sound test set beside a recording of a console
- [x] The speed, begun 2026-12-28 and measured on a handheld 2026-12-29
  ([the numbers](compatibility.md#on-a-handheld)). A frame was 3.5 ms
  on a desktop: 1.8 the video chip, 1.0 the FM chip, 0.7 the rest. The
  video chip now draws a line at a time where nothing reaches it
  mid-line and skips through blanked lines (0.41 ms a shown frame,
  0.07 a blanked one, by its `speed` test), and the FM chip's step is
  1.6 times as fast. Both give what they gave before: per-frame sums of
  the picture and memory and the whole of the sound for thirteen runs
  (the port test's every page, both sprite tests, Overdrive, three
  games) are the same, and the FM chip is still the original C's equal
  on all 28 comparisons (both checks are scripts now:
  `tools/megadrive-frame-sums.sh` and `tools/compare-megadrive-fm.sh`). The mixer now runs the
  FM chip a whole sample at a time where nothing touches it in between
  (`clock_sample`, 2026-12-29), which a test holds to the single steps.
  Still to do: the work on both chips was stopped partway, so each
  wants reading through; Overdrive, which writes mid-line all the time,
  gained least (3.2 ms a frame then; 1.2 ms on an M-series Mac,
  2026-12-29, as Overdrive 2 takes too)

**Done when:** a sound test ROM's output matches its reference, and a
game's music plays without the app at full speed on a handheld.

### 4. First games

- [x] Plain cartridges, Sega's bank switching, battery RAM (`cart.rs`,
  2026-12-29), by unit tests, and since then by games
- [x] Both pads, read the way games read them, the six-button pad's
  timeout included (`io.rs`)
- [x] Region from the header, and the setting (2026-12-29)
- [x] Save states, versioned: a state from before the cartridge was in it
  is refused (2026-12-29)
- [x] The determinism test, on both demos (2026-12-29)
- [x] A state played on twice, the same both times, in every game of the
  library (2026-12-29)
- [x] The first sweep of the library without the app (2026-12-29)

**Done when:** a dozen well-known games play from start to a save and
back, and the sweep's failures are listed.

### 5. In the app

- [x] Everything in [Adding a system](../adding-a-system.md)'s wiring: the
  loader, the library's folders, icons, skins' tokens, saves in and out,
  the settings, cheats (2026-12-29)
- [x] The speed check's made-up game (2026-12-29)
- [x] The numbers on desktop and a handheld, without the app (2026-12-29)
- [x] The documents: this folder's README, [saves](saves.md), test ROMs,
  and [the player's page](../../guide/genesis.md) (2026-12-29)
- [x] [Compatibility](compatibility.md), with the sweep (2026-12-29)
- [ ] A dozen games played in the app, on a desktop and a handheld: eight
  so far, seven of them on the handheld ([which](compatibility.md#played-in-the-app),
  2026-12-29), and none on Windows

**Done when:** games play in the app on Windows and a handheld, wide and
upright.

### 6. Cartridges with a chip

All written 2026-12-29, and run with their games the same day.

- [x] EEPROMs, by the list (`i2c.rs`)
- [x] Lock-on, through the slot, with the second ROM *Sonic the Hedgehog
  2* needs as an optional firmware file
- [x] The SVP (`svp.rs`), from notaz's description of it
- [x] J-Cart, for the five files BlastEm lists. *Super Skidmarks* has one
  too and isn't listed yet
- [x] Fourteen unlicensed cartridges that answer at addresses past the ROM
- [x] Other unlicensed boards, as the library needs them: the two Play TV
  ROMs, which switch banks on a read
- [ ] A game played to a save on each: all do but
  [*Wonder Boy in Monster World*](compatibility.md#saves) and its Brazilian
  version, which weren't played as far as an inn

**Done when:** each has a game played to a save.

### 7. Controllers

All written 2026-12-29, and tried with their games the same day
([what each did](compatibility.md#controllers)).

- [x] Sega's tap and EA's
- [x] The mouse
- [x] The Menacer and the Justifier
- [x] A game run with each

**Done when:** each row of Features that names one is checked.

### 8. Compatibility

- [x] The whole library swept, and every failure fixed or listed
  (2026-12-29)
- [x] Both Overdrive demos play to their ends (2026-12-29)
- [x] The hard cases: the games another emulator lists as needing exact
  timing, run and looked at (2026-12-29), but for
  [some spots deep in them](compatibility.md#the-hard-cases)
- [ ] Saves to and from each RetroArch core, tried with a game: Genesis Plus
  GX and PicoDrive do (2026-12-29); BlastEm is left
- [x] The roadmap says playable (2026-12-29)
- [x] The player's roadmap says so too (2026-12-29), with eight games
  played in the app

**Done when:** the pages are written and the roadmap says playable.

### 9. The Master System, Game Gear and SG-1000

Three systems in the library (`mastersystem`, `gamegear`, `sg-1000`; 811,
324 and 101 files), on the Z80 and PSG of steps 1 and 3. Its details are
written out when step 8 is done, from what the Genesis taught; the
questions below are settled then.

- [x] The SG-1000's [core](../sg-1000/README.md), on its own chips, in the
  loader and the app (2026-12-29)
- [x] Its library [run through](../sg-1000/compatibility.md) (2026-12-29)
- [x] The [Master System and Game Gear](../mastersystem/README.md), one core
  for both (2026-12-29):
  - The loader: `.sms` and `.gg`, and the header where a game has one
  - The video chip, first and later, with the older modes from the SG-1000's
  - Sega's bank switching, Codemasters' and the Korean boards', battery RAM
    and the baseball games' serial memory
  - The Game Gear's window, colors, stereo and Start, and Master System
    games on its cartridges
  - The FM chip (YM2413). Not from Nuked-OPLL, as planned: the NES core had
    most of one for Konami's VRC7, after emu2413 (MIT), so that one was
    finished and is shared
  - The pad, the Light Phaser, the paddle, the Sports Pad and the 3-D
    glasses' two pictures
- [x] In the app, the documents, and each library
  [run through](../mastersystem/compatibility.md) (2026-12-29)
- [ ] A Master System cartridge in the Genesis core, as the Power Base
  Converter played it, if anything is gained by it

Settled: the consoles' boot ROMs aren't used. A game with no region in its
header starts as Japanese on the Master System and as from overseas on the
Game Gear. A 3-D game shows one eye's picture, or both in turn by a setting.

**Done when:** each of the three is playable in the app, with its library
swept and its pages written.

## Not yet

- The Sega CD and the 32X: after step 9, with a plan of their own.
- The Game Genie and Action Replay as cartridges with their own ROM;
  their codes work through the app's cheats.
- Linking two consoles, and netplay: with the roadmap's netplay.
- Widescreen, more sprites per line and other things the console didn't do.

## Risks

| Risk | What we do |
|---|---|
| The exact FM chip is slow: it steps the chip's every clock | Measured in step 3 on a handheld before anything is built on it. If it doesn't fit the budget, the plan comes back for a decision; nothing faster is swapped in quietly |
| Four chips kept in step by the cycle costs speed | Each catches up only when another touches it, as the other cores do. Measured in step 2 and again in step 3 |
| The single-step tests for the 68000 have cases known to be wrong | They're set aside by name, counted, and the reason written beside each, as the 65C816's were |
| The header doesn't say which games have an EEPROM or an odd board | A list, by serial and checksum, read in step 0 and checked against the library |
| Test ROMs cover less of the video chip than games use | Where there's no test, BlastEm is run side by side on the case and its source read |

## References

- **Hardware:** Sega's Genesis software and technical manuals, the
  [Plutiedev](https://plutiedev.com/) pages, and the SpritesMind forum's
  threads on the video chip's timing
- **Tests:** the single-step tests for the
  [68000](https://github.com/SingleStepTests/680x0) and the
  [Z80](https://github.com/SingleStepTests/z80) (MIT); Nemesis's test
  ROM for the video chip's queue; the
  [240p Test Suite](https://github.com/ArtemioUrbina/240pTestSuite) and
  [MDFourier](https://github.com/ArtemioUrbina/MDFourier) (GPL); Titan's
  two Overdrive demos. Each one's license is checked in step 0 before it
  goes in the fetch script
- **Code that may be ported, credited:**
  [Nuked-OPN2](https://github.com/nukeykt/Nuked-OPN2) (LGPL-2.1-or-later),
  [BlastEm](https://www.retrodev.com/blastem/) (GPL-3.0) and
  [ares](https://github.com/ares-emulator/ares) (ISC). Genesis Plus GX
  and PicoDrive forbid commercial use and aren't compatible with our
  license: they're read for behavior only, and no code is taken
