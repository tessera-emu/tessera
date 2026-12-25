# Game Boy Advance plan

Agreed 2026-12-24. Nothing here is built yet.

**Goal:** a Game Boy Advance core that is accurate first: it passes the test
suites the best emulators are measured by, plays the whole library, and has
everything the handheld and its cartridges could do, the link cable
included.

**Order:** third in [Phase 6](../../ROADMAP.md#phase-6-next-systems), after
the PlayStation and the NES. It's the first ARM processor, which the Nintendo
DS and 3DS need too.

## What proves it

| Question | Passes when |
|---|---|
| Is the processor right? | Every ARM and Thumb case of the ARM7TDMI single-step tests passes, with ARMWrestler and FuzzARM |
| Is the timing right? | jsmolka's gba-tests and the mGBA suite pass, apart from a short list of failures each with its reason, as [the NES's](../nes/test-roms.md#known-failures) has. The mGBA suite's timing, DMA, timer and interrupt tests are the ones most emulators fail |
| Do games play? | Every game in a library of 1,543 starts and runs without the app, and a list of games played is kept, as the [Game Boy's](../gb/compatibility.md) is |
| Is it fast enough? | Emulation plus drawing under 5 ms a frame on a handheld with a Snapdragon 865 (the roadmap's budget), and four linked machines inside one frame's time |
| Does everything work? | Each row of [Features](#features) is checked with a game that uses it |
| Is it deterministic? | The session's `replay` example gives the same memory, picture and sound on every playback, linked machines included |

## Decisions

All seven decided as recommended, 2026-12-24.

| # | Question | Decided |
|---|---|---|
| 1 | BIOS: the user's own, or a free one? | Both, as the PlayStation does. The user's `gba_bios.bin` is preferred and shows Nintendo's startup. Without it the core answers the BIOS's calls itself, in Rust, so games run with no setup (decided 2026-12-24, in place of bundling [Cult-of-GBA's](https://github.com/Cult-of-GBA/BIOS): it is MIT-licensed, but its sound file says it was decompiled from Nintendo's). The test suites that check BIOS behavior run against the real one |
| 2 | Interpreter or recompiler? | Interpreter only. The GBA's processor runs at 16.8 MHz, a quarter of the PlayStation's, and accuracy here means counting every bus access, which a recompiler makes hard. If the handheld's power draw turns out poor, measure first, then decide |
| 3 | How exact is the picture? | Drawn up to the dot where a register changes, the way the Game Boy and NES cores catch up, not a line at a time. Games change scroll, blending and windows mid-line, and a line renderer can't show that |
| 4 | Share the Game Boy's sound channels? | Share the code only if the Game Boy stays bit-for-bit the same, proven by fingerprints. The GBA's four channels are the Game Boy Color's with small differences (two banks of wave memory, its own volume steps). If sharing bends either core, the GBA gets its own copy |
| 5 | How many linked machines, and where? | Up to four on one device, their pictures tiled (two side by side, three or four as a 2×2 grid), each with its own game, save and player. Across devices comes with the roadmap's netplay work, not here |
| 6 | The Wireless Adapter? | Yes, after the cable. Pokémon FireRed, LeafGreen and Emerald use it for trades and the Union Room, and other games use it too. It's its own step because it's a different protocol |
| 7 | The GameCube cable, e-Reader and Game Boy Player? | Later. The GameCube cable waits for the GameCube. The e-Reader needs card scans and its own save, so it's listed in Not yet. The Game Boy Player's rumble is small and can ride with the cartridge rumble |

## Parts

| Part | Where | Notes |
|---|---|---|
| ARM7TDMI (16.78 MHz) | `crates/cpu/src/arm7tdmi.rs` | ARM and Thumb, the three-stage pipeline with its prefetch, every mode and banked register, the exact count of sequential, non-sequential and internal cycles. Written so the DS's ARM9 can extend it |
| Memory and the bus | `systems/gba` | Wait states per region and per the game's `WAITCNT`, the cartridge's prefetch buffer, open bus (what a read of nothing returns, which games and tests rely on), BIOS read protection, mirrors |
| Interrupts, timers, DMA | `systems/gba` | On the shared `Scheduler`. Timers that cascade, DMA's start delays and its priority, the two-cycle delay on interrupts, `HALT` and `STOP` |
| Picture | `systems/gba` | 240×160, six background modes, affine backgrounds and sprites, windows, blending, mosaic, the sprite time limit per line, the green swap bit |
| Sound | `systems/gba` | The four Game Boy channels and two Direct Sound FIFOs fed by DMA on a timer, mixed at the rate and depth `SOUNDBIAS` sets (32,768 Hz by default) |
| Saves | `systems/gba` | SRAM, Flash (64 and 128 KiB, by maker's id), EEPROM (512 bytes and 8 KiB) |
| Cartridge hardware | `systems/gba` | The clock, solar sensor, tilt, gyro and rumble, on the cartridge's GPIO pins or mapped in memory |
| Serial port | `systems/gba` | Normal 8 and 32-bit, Multi-Player, UART, and the BIOS's multiboot. JOY Bus only answers "nothing there" until the GameCube |
| Linked machines | `systems/gba/src/link.rs` | Two to four, as `systems/gb/src/link.rs` does two |
| Game files | `crates/loader` | `.gba`, `.agb`, and `.mb` multiboot images, in a `.zip` or `.7z` or not; the save type found from the game's code and a table of exceptions |

## Features

Everything the handheld and its cartridges did, each checked with a game.

| Feature | How it's played | Checked with |
|---|---|---|
| Saves of every kind | As other emulators' `.sav`, so they move in and out | One game of each type, and RetroArch's mGBA and VBA cores both ways |
| The clock | Keeps time while you're away, as the Game Boy's does | Pokémon Ruby, Emerald |
| Solar sensor | A setting for how bright the sun is, and two buttons to raise and lower it | Boktai, Boktai 2 |
| Tilt | The right stick, or the left, as MBC7 games use; a device's own sensor where it has one | Yoshi Topsy-Turvy |
| Gyro and rumble | A stick or the device's sensor; rumble on the controller | WarioWare: Twisted! |
| Rumble | On the controller | Drill Dozer |
| Link cable, two to four players | Machines tiled on one screen | Mario Kart: Super Circuit, Zelda: Four Swords, Advance Wars |
| Single-cartridge play | The other machines start with no cartridge and get the game over the cable | Mario Kart: Super Circuit |
| Trades and battles | Two machines, two saves | Pokémon Ruby with Sapphire or Emerald |
| Wireless Adapter | The same tiled machines | Pokémon FireRed with LeafGreen, the Union Room |
| Cheats | GameShark and Action Replay (both encrypted kinds), CodeBreaker, and raw patches | A known code of each kind |
| Color correction | The washed-out colors of the handheld's screen, or bright ones | By eye, against the Game Boy Color's setting |
| Frame blending | For games that flicker a sprite to make it see-through, which only works on a slow screen | By eye, in a game found to do it during the sweeps |
| NES Classics and Famicom Mini | They check for an emulator in several ways, and need the mirroring and open bus exact | Classic NES Series: The Legend of Zelda |
| Video cartridges | The mapper for cartridges past 32 MiB | A Game Boy Advance Video cartridge |
| With every system | Save states, rewind, fast-forward, shaders, RetroAchievements' memory, the on-screen gamepad with L and R | The app |

## Steps

Each step ends with something that can be checked, and is its own pull
request or a few.

### 0. Groundwork

- [x] `gba` in the loader: the system, its file types and folder, the title,
  game code and maker read from the header, and the header's checksum. All
  1,543 games of one library were read: every title there, no checksum
  wrong (2026-12-24)
- [x] What the app knows before the core exists: the buttons (L and R among
  them), the BIOS file and its size, 59.7275 frames a second
- [x] `tools/fetch-gba-test-roms.sh`, pinned by SHA-256 like the others.
  Nothing is downloaded until asked. Four sets, fetched once to pin them
  (2026-12-24); the CPU's single steps, 900 MB unpacked, only with
  `--cpu-steps`, pinned the same way (2026-12-24). mGBA's suite comes only as source, so it isn't
  in the script. The AGS aging cartridge is Nintendo's
  own and isn't fetched; it's used only if it's already in a library

**Done when:** GBA games show in the library with their titles, and
starting one says they can't be played yet.

### 1. The processor

- [x] The interpreter: every ARM and Thumb instruction, the pipeline and
  its prefetch, mode changes, exceptions, and the cycle kinds each one takes
  (`crates/cpu/src/arm7tdmi.rs`, 2026-12-24)
- [x] jsmolka's `arm.gba` and `thumb.gba` and the five FuzzARM ROMs pass, run
  without a picture by `systems/gba/tests/cpu_roms.rs` (2026-12-24)
- [x] The single-step tests: all 2,250,000 pass, in 45 files, with every bus
  access checked for kind, size, address and whether it's sequential
  (`crates/cpu/tests/arm7tdmi.rs`, 2026-12-24). They come from
  NanoBoyAdvance, not a console, so where the manual calls a case
  unpredictable they say what that emulator does
- [x] ARMWrestler: every line of every screen says OK, picked from its menu
  with the buttons by `systems/gba/tests/test_roms.rs` and judged by eye
  (2026-12-24)

**Done when:** all three pass.

### 2. Memory, timing and the first picture

- [x] The bus with its wait states and prefetch buffer, open bus, the BIOS
  with its protection, and the cartridge's own address counter
  (`systems/gba/src/bus.rs`, 2026-12-24)
- [x] Interrupts, timers, DMA, `HALT`, each with the cycles it lags by
  (2026-12-24)
- [x] The picture, dot by dot: modes 0 to 5, sprites, windows, blending,
  mosaic and green swap, each read of video memory on its own cycle of the
  line and the picture caught up before the game touches a register or
  video memory (`systems/gba/src/ppu.rs`, 2026-12-24). Sprites are drawn a
  line ahead and stop when the line's time runs out, a layer turned on in
  `DISPCNT` shows two lines later, and the CPU waits a cycle when it wants
  video memory the picture is reading. NanoBoyAdvance's picture tests now
  show what they mean to: colors changing mid-line in the bitmap and
  rotated modes, sprite mosaic, the `DISPCNT` delay
- [ ] Not checked against a console or another emulator's picture: those
  tests score nothing, so they were judged by eye against their sources.
  The one that maps which cycles video memory makes the CPU wait
  (`ram-access-timing`) needs its menus worked and hasn't been run
- [x] Speed on a handheld: measured in step 5, once games had sound
- [x] jsmolka's `arm`, `thumb`, `memory`, `nes` and `bios` pass on the whole
  machine, `bios` from the handheld's BIOS (2026-12-24). `unsafe` fails at
  its first test, which wants save memory: step 3
- [x] NanoBoyAdvance's hardware tests, started from the handheld's BIOS as
  they need: 14 of the 16 that score themselves pass. The sixteenth is
  `tick-before-reload`, added where the collection lives now, on
  Codeberg: a timer started takes a cycle to load what it counts from,
  and if it was stopped at 0xFFFF it counts in that cycle and
  overflows, interrupt and all. It failed here; passing since
  2026-12-25, with NanoBoyAdvance's rule for it. The two known
  failures, listed in `systems/gba/tests/test_roms.rs`, are both in
  tests their author has put away in the collection's `archive`
  ("replaced or deemed unfit for purpose"); every test still in the
  collection passes. Looked at again 2026-12-25:
  - `cancel-irq-ie` clears `IE` zero to seven cycles after starting a
    timer that asks for an interrupt, and says whether the game's
    handler ran. The handler runs when the interrupt is taken before
    the write, since after it the dispatcher finds `IE` empty. Here
    that's from five cycles on. The handheld's handler ran at three,
    didn't at four, and ran from five. No rule that goes by when the
    write comes can give ran, didn't, ran for writes a cycle apart
    each: the same instructions sit at those cycles each time.
    NanoBoyAdvance's interrupt code, which ours agrees with cycle for
    cycle, has a note that this isn't worked out
  - `exact-timing` wants the video capture channel's first transfer at
    a timer count of 0x52D3 and gets 0x52D5. Not the transfer: its
    other six checks time transfers against the line and pass. This
    one times it from a loop of seven cycles, and a line is 176 sevens,
    so the count says how many cycles, in sevens, there were between
    the BIOS's last wait for an interrupt and the test. That stretch is
    2.6 million cycles, of the BIOS finishing and the game's start, and
    it comes out the same three ways: the handheld's BIOS run from
    power on, the same with its startup skipped, and our BIOS. Counted
    by kind, every access in it is one the timing tests cover, with no
    DMA, no interrupt and no wait for video memory. Finding two cycles
    in it wants another machine's count to set against ours, cycle by
    cycle, and there's none to hand
  - Passing since 2026-12-25: a DMA that writes the register that halts
    the CPU. The machine stops at that write; the DMA's last cycle and
    the rest of the instruction it came in come after what wakes it.
    That fits the handheld's count, and isn't known from anything else
- [ ] The mGBA suite, built from its source with devkitARM or as mGBA
  publishes it (`suite-latest.zip`: both give the same results), and
  run a group at a time by the `mgba_suite` test,
  which reads what failed from the cartridge's save memory. From the
  handheld's BIOS (2026-12-25) thirteen of its fourteen groups pass
  whole: memory, register reads, timing (all 2,020), both timer groups,
  shifter, carry, long multiply, BIOS math, DMA, both serial groups and
  video. What it found on the way:
  - What the cartridge's prefetch had read ahead was kept when a read
    of the cartridge's data stopped it, so the next instruction came
    for a cycle where it takes a whole new access
  - Three addresses among serial's registers keep nothing and read zero
  - A serial transfer ends six cycles after its bits alone would: all
    eight of the suite's serial timings were that much short
  - Serial's registers by mode: the words that come in can't be
    written, the 32 bits to send only in the mode that sends them, JOY
    Bus keeps one bit, and the pins read high where nothing drives them
  Still failing, from either BIOS:
  - Six of the edge cases' twelve, all in "H-blank bit start". They
    aren't held against the core, because the numbers the suite wants
    can't come from the suite as it's built today, on a handheld or
    anywhere. The test times its own compiled C with a timer, so what
    it reads depends on the instructions the compiler chose, and its
    numbers were last changed "with modern gcc values" (2026-06-01).
    In today's build (the test's code is the same, byte for byte, in
    ours and in mGBA's of 2026-07-09):
    - The time between two halts ended by the horizontal blank's
      interrupt is wanted as 1,232 cycles, a line. The code reads the
      timer three instructions later after the second halt than after
      the first, so a line apart reads 1,235, which is what comes out
    - Each of the six times that follow is from one timer read to the
      next through a loop of eight cycles in work RAM, with interrupts
      off: whatever the picture does, it can only be a fixed number
      for that loop plus eights. Four of the six wanted are not their
      loop's number plus eights
    The moments themselves are as NanoBoyAdvance has them from the
    handheld: the flag up 1,007 cycles into a line, the interrupt a
    cycle after, the flag down at the line's end
  From our BIOS the same thirteen groups pass whole, and the same six
  checks fail (2026-12-25)

Without the handheld's BIOS a game starts as the BIOS would leave it, on a
few instructions that pass interrupts on, and the core answers the BIOS's
calls itself (step 3).

**Done when:** the suites pass apart from a list of known failures, and
test programs and free homebrew draw correctly without the app.

### 3. First games

- [x] The buttons, the save types, and how each game's is found
  (`systems/gba/src/save.rs`, 2026-12-24): battery-backed RAM, Flash of
  64 and 128 KiB, and the serial EEPROM in both sizes. A game's kind is
  read from the name its save library left in it; an EEPROM's size from
  the length of the game's first transfer. jsmolka's save tests pass,
  and `unsafe.gba` with them. The chips answer at once: the time a real
  one takes to erase or write isn't counted
- [x] The user's own BIOS: the app starts games with it when it's there
- [x] Our own BIOS, for when the file is missing
  (`systems/gba/src/bios.rs`, 2026-12-24): the core answers the BIOS's
  calls itself, written from GBATEK's account of what each gives. The
  arithmetic, the memory copies, the five ways of unpacking, the numbers
  for rotated backgrounds and sprites, the resets and the waits. A game
  starts at the point in the frame, and with the registers, that the
  handheld's BIOS leaves, measured by running that BIOS here. jsmolka's
  `bios` test passes on it
- [x] It's checked against the handheld's BIOS call by call
  (2026-12-25): the test `our_bios_answers_as_the_handhelds_does` makes
  some 150 calls from work RAM on each, in ARM and in Thumb, and wants
  the same from both: the cycles the call took, R0, R1 and R3, the
  memory written, and when the machine went to sleep. It runs when
  `TESSERA_GBA_BIOS` names the handheld's BIOS. In it are division, the
  square root, both arctangents, both memory copies, the checksum,
  `Halt` and the two waits. What it found:
  - No call took any time. Each of those now takes the handheld's,
    cycle for cycle: division's and the square root's by their loops,
    the arctangent's by the size of what it multiplies, the copies' by
    the unit
  - The arctangent had two of its eight constants wrong, so some angles
    came one too small
  - The copies leave R0, R1 and R3 as the BIOS's loops do, copy
    halfwords from an odd address as the CPU loads them, and refuse to
    copy from the BIOS's own memory
  - A call's number is the byte the BIOS reads, whatever follows it
  - `Halt` is code in the BIOS's memory now, as the waits are: the
    interrupt that ends it is taken inside the call
  - A call's time goes by in code in the BIOS's memory too (`BURN`), a
    count down with interrupts as the game had them, because the
    handheld's BIOS takes interrupts while it works. With the time
    spent where none could be taken, *CT Special Forces* never left a
    black screen: it clears memory with one call that lasts over a
    frame. The call's work is still done the moment it's made, so an
    interrupt's handler sees a copy finished that the handheld would
    have part done
- [x] The rest of the calls held to the handheld's BIOS the same way
  (2026-12-25): the test `our_bios_unpacks_as_the_handhelds_does` makes
  some 1,400 made-up calls, in ARM and Thumb, from and to both work RAMs
  and from the cartridge, and wants the same cycles, registers and
  memory from both. In it are the five ways of unpacking (both LZ77s,
  Huffman, both run-lengths, the three difference filters, `BitUnPack`),
  the numbers for rotated backgrounds and sprites, and
  `RegisterRamReset`. Each reads and writes memory in the BIOS's own
  order and sizes, so a call takes its time whatever memory it's given.
  What it found:
  - None of them took any time beyond their reads and writes. Unpacking
    a screen is tens of thousands of cycles on the handheld, and
    clearing work RAM most of half a million
  - The sine table was rounded where the handheld's is cut short: 176
    of its 256 angles were one out
  - Unpacking to video memory writes two bytes at a time and drops an
    odd one at the end; a run in LZ77 is read back from memory, so
    there it can read a byte that hasn't been written yet; a run goes
    on past the length the header gives
  - `BitUnPack` takes any widths, writes a word only when it fills, and
    drops what's left in one that didn't
  - Huffman data narrower than a byte had its symbols' top bits left in
  - What each call does with a source that isn't memory: which address
    it looks at, and what it has read by then
- [ ] What it doesn't do:
  - The BIOS's sound driver. Two games in the library use it and don't
    start without the handheld's BIOS: *Cyberdrive Zoids* and *Saibara
    Rieko no Dendou Mahjong*. They don't only call it: they ask the BIOS
    for a table of its routines (call 0x2A) and jump into them, so
    answering calls isn't enough. It wants the whole of Nintendo's music
    player written again as code in the BIOS's memory. Not planned;
    those two say so in the games list
  - The startup animation: a game starts where the animation would
    have left it
- [x] The two waits for an interrupt run as code in the BIOS's memory,
  written by hand in ARM (`WAIT` in `systems/gba/src/lib.rs`), where the
  other calls are answered from outside the machine. A game's interrupt
  handler runs in the middle of a wait and can see where it interrupted:
  *Bubble Bobble: Old & New* and *Elevator Action: Old & New* didn't
  start until the wait was the BIOS's own code
- [x] The sweep again on our own BIOS: 1,537 of the 1,543 reach a
  picture, the 1,539 of that day less the two that want the sound driver. Every save
  state replayed. Pictures weren't looked over a second time. The sweep
  presses buttons by the clock, so a game can be on a different screen
  on the two BIOSes, which start 270 frames apart: two casino games
  looked blank on ours until both were given the same presses at the
  same moments in the game, and then matched
- [x] A first sweep (`gba_sweep`, 2026-12-24): all 1,543 games of one
  library run for 35 seconds on the handheld's BIOS, Start and A pressed
  in turn. 1,539 reach a picture. Every one's save state replayed to the
  same picture, 300 frames on. About 45 pictures were looked over, the
  twenty named games among them, and all were right; the rest were only
  checked for not being blank
- [x] *Dragon Ball Z: The Legacy of Goku II* and *Buu's Fury* waited for
  an interrupt from sound's DMA, and start now that sound is in (step 4)
- [x] The two games that didn't start, do (2026-12-24), on both BIOSes:
  - *BattleBots: Beyond the BattleBox* formats its save as it starts,
    and its vertical-blank routine uses something set up only
    afterwards. An EEPROM's write was done at once here; it takes just
    under 7 ms (mGBA's figure), and the chip says it's busy meanwhile.
    With that, the game is where it is on a handheld when the blank comes
  - *Hello Kitty Collection: Miracle Fashion Maker* goes round a list
    through memory that isn't there, until it reads a zero. What's read
    from nothing is the instruction fetched last, except right after a
    DMA, which leaves the last thing it moved: one of sound's leaves
    the zero. This is the bug mGBA's author wrote up as the "infinite
    loop holy grail"
  - A save state made before this isn't read (states are at version 9)
- [ ] No game has been played to a save and back by hand: the sweep
  shows save files being written (727 of the 1,180 games with a save
  chip wrote one in their first 35 seconds) and states replaying, not a
  player saving and loading
- [x] The cartridge's clock: Pokémon Emerald started, and said its clock
  events wouldn't happen. The clock came with step 6

**Done when:** a starting list of 20 games reaches play, saves and loads.

### 4. Sound

- [x] The four channels and the two FIFOs, mixed as the hardware does
  (`systems/gba/src/apu.rs`, 2026-12-24). The FIFOs, the levels and what
  the registers read back follow NanoBoyAdvance; the channels' length and
  sweep corner cases are the Game Boy's, as mGBA has them. The Game Boy's
  code isn't shared: the channels here sit around zero and count in the
  GBA's cycles, so the GBA has its own copy, as decision 4 allows
- [x] The library again with sound in (2026-12-24): 1,541 of the 1,543
  reach a picture on the handheld's BIOS and 1,539 on ours, every save
  state replays, and the sweep runs about a tenth slower. Four games
  recorded for 30 seconds on each BIOS all have sound, none of it
  clipped
- [x] Heard on desktop in the app, in one game on our BIOS
  (*Kirby: Nightmare in Dream Land*, 2026-12-24), and it sounded right
- [x] Heard on a handheld too: the same game on the handheld's BIOS, at
  full speed, and it sounded right (2026-12-24)
- [ ] The rest of the starting list hasn't been listened to on either
- [ ] The low bits the output drops at its faster rates, and whatever
  the handheld's amplifier does after the mixer, aren't modeled
- [ ] Levels checked against recordings of a handheld where they can be
  found. (The mGBA suite has no sound tests: its fourteen groups are
  all in step 2.)

**Done when:** the starting list sounds right, heard by ear on desktop and
a handheld.

### 5. In the app

- [x] Settings (2026-12-24): color correction (on by default; higan's
  model of the screen), frame blending, and the BIOS's startup, which can
  be skipped with the handheld's BIOS installed. Checked in one game by
  picture. The solar level waits for the sensor (step 6)
- [x] Saves to and from RetroArch's mGBA, VBA-M, gpSP and VBA Next
  ([saves](saves.md)), tested against files made to each core's layout,
  and checked against saves the four cores wrote under RetroArch
  (2026-12-25): a game with each chip, in each core
- [x] A save file's length no longer decides which EEPROM a game has: a
  file written before the game's first transfer was 8 KiB, and loading
  it back would have made a 512-byte game's chip the large one
- [x] Memory for cheats and achievements: both work RAMs, video memory,
  sprites, palettes and the save chip, so a plain memory cheat
  (`02000000=05`) works
- [x] GameShark (v1 and v2), Action Replay v3 and CodeBreaker codes
  (2026-12-24), encrypted or not, and `address:value` lines
  (`systems/gba/src/cheats.rs`, written from mGBA's decoding). A cheat in
  these is several lines that belong together, each cheat with its own
  encryption, so the app now hands a core a cheat's lines together; the
  other systems are as they were. A code's halves may be split, as
  RetroArch's cheat files have them. Checked with a published cheat for
  *Pokémon Emerald*: its master code decrypts to the game's own code,
  and its item code puts the item in the game's memory
- [ ] Not read, as in mGBA: GameShark's types 4, 5, 7, 9 and A to C,
  Action Replay's slowdown and the conditions that turn codes off,
  CodeBreaker's list of values. A master code is read and does nothing:
  cheats are written at the end of every frame, not where the game is
  hooked, which a cheat that depends on the moment may show. Codes that
  wait for the cheat device's own button never fire
- [ ] Cheats not tried in the app yet: entered from the pause menu, or
  read from a RetroArch cheat file
- [x] The on-screen gamepad: laid out from the buttons, L and R included
- [x] Speed on a handheld (2026-12-24): four games take 1.8 to 4.3 ms a
  frame on a Snapdragon 865, emulation alone, inside the 5 ms budget
  (*Golden Sun* 1.8, *Mario Kart: Super Circuit* 3.0, *Pokémon Emerald*
  3.9, *Kirby: Nightmare in Dream Land* 4.3). The slowest two took about
  6 ms before the bus and the picture were gone over with a profiler:
  memory read a word at a time, the clock's seldom-run parts kept out of
  every access, and less done per cycle and per dot of the picture.
  Nothing a game sees changed: all 1,543 games ran the same before and
  after on both BIOSes, by save state, sound and picture, and the test
  ROMs gave the same results. On a desktop the library runs a third
  faster
- [ ] The picture is now the largest part, about two fifths of a frame.
  Drawing with the app's own frame on top hasn't been measured on a
  handheld, only emulation
- [x] The speed check has a made-up game for it, with a limit
- [ ] [Adding a system](../adding-a-system.md)'s checklist, documents
  included

**Done when:** games play from the library on desktop and Android. One
game has been, on Android, from the library (2026-12-24); on desktop it
was started by its file.

### 6. Cartridge hardware

- [x] The clock, solar sensor, tilt, gyro and rumble (2026-12-24,
  `systems/gba/src/hardware.rs`, written from mGBA's). A cartridge
  doesn't say what it has: the games that have something are known by
  their codes, and a game not listed has a clock if the clock library's
  name is in it. Each one's game was run and seen to use its part:
  *Pokémon Ruby* and *Emerald* read the time, *Boktai* shows this
  computer's date and time on its clock screen and reads the light
  sensor, *Drill Dozer* runs its motor, *WarioWare: Twisted!* reads the
  gyroscope and *Yoshi Topsy-Turvy* the tilt sensor
  - The clock tells this computer's time and can't be set, as in mGBA:
    a game that sets it reads the real time back
  - Sunlight is a setting, shown only for a cartridge with the sensor.
    Buttons to raise and lower it while playing aren't there yet
  - Tilt and the gyroscope follow the right stick, or the left while the
    right is centered, as the Game Boy's tilt cartridges do. How far a
    full push tilts was taken from mGBA and not yet judged by playing; a
    device's own sensors aren't read yet
  - A save state made before this isn't read (states are at version 5)
- [ ] Played by hand: sunlight filling *Boktai*'s gauge, *Twisted!* and
  *Topsy-Turvy* with a stick, rumble felt on a controller
- [x] The NES Classics start as they are: *The Legend of Zelda* reaches
  its file select and *Super Mario Bros.* plays its demo. Saving in them
  isn't tried
- [ ] The mapper in the two 64 MB video cartridges. No video cartridge
  is in the library to try one with, and mGBA's code for it, the only
  account there is, maps the first 8 KB and says of the rest that it
  doesn't know. Moved to [Not yet](#not-yet). The other video
  cartridges are 32 MB and plain

**Done when:** each one's game in [Features](#features) plays.

### 7. Link cable

- [x] The serial port's Multi-Player and Normal modes (2026-12-24,
  `systems/gba/src/serial.rs`, its registers and timing from mGBA's), and
  two to four machines joined (`systems/gba/src/link.rs`): they take
  turns an instruction at a time, the one furthest behind first, as the
  Game Boy's pair does. Two pictures go side by side, three or four in a
  grid. Two copies of *Mario Kart: Super Circuit* find each other over
  Multi-Pak Link and reach the two-player character select, one as
  player 1 and one as player 2
  - A machine with no cable now finishes the transfers it starts, hearing
    itself and a high line, where before the port only kept what was
    written. Eight games compared before and after are the same
  - Normal mode sends one way down the cable, as the real cable does and
    as mGBA has it. No game has been tried in it
  - A save state made before this isn't read (states are at version 6)
- [ ] A race played to its end, a Pokémon trade with both saves keeping
  it, and a game of each kind in [Features](#features)
- [x] Three and four machines in the app (2026-12-24): the Link cable
  page has a Players row (two to four) where the system's cable joins
  more than two, and a player and a game for each. Each plays with their
  own save; those without a profile each get a guest's folder of their
  own (`players/guest`, `players/guest 2`, ...). Four copies of *Mario
  Kart: Super Circuit* reach the four-player character select. On a
  Snapdragon 865, emulation alone, two machines run at 178 frames a
  second, three at 118 and four at 87
- [x] Single-cartridge play, with the handheld's BIOS (2026-12-24): a
  player's game on the Link cable page can be No cartridge. That machine
  starts in the BIOS, which waits for a game on the cable, and the
  game's own menu sends it (the BIOS's Multiboot call on the sending
  end). One copy of *Mario Kart: Super Circuit* races on two machines
  and on four. Nothing is kept for a machine with no cartridge: no save,
  no resume state, no time played
- [x] A transfer ends at one moment for every machine. It was timed from
  each machine's own clock, so one that had run a little ahead (a halted
  one skips to its next event) ended late, and lost a word when the next
  came at once, as the BIOS sends a game
- [x] Single-cartridge play on our own BIOS (2026-12-24;
  `systems/gba/src/multiboot.rs`): its Multiboot call sends the game,
  and with no cartridge it waits for one, takes it and starts it.
  Written from GBATEK's account of the protocol, and checked against the
  handheld's BIOS on the other end of the cable, each way round: that
  BIOS starts a game ours sent, and ours starts one it sent. *Mario
  Kart: Super Circuit* races on four machines with no BIOS file at all
- [ ] What that leaves: a game is taken in Multi-Player mode only (the
  call can send in Normal mode, but this cable carries Normal mode one
  way, as the handheld's own does, so nothing answers); the taking end
  doesn't check the header's logo; and while it waits or takes, the
  screen is blank where the handheld shows its logo
- [ ] The Link cable page tried by hand with Game Boy Advance games, and
  with three and four controllers

**Done when:** the link games in [Features](#features) play with every
number of players they allow, and a Pokémon trade completes and both saves
keep it.

### 8. Wireless Adapter

- [x] The adapter's protocol, between the same tiled machines
  (2026-12-24; `systems/gba/src/wireless.rs`, and the air between
  adapters in `link.rs`). The Link cable page has a "Linked by" row:
  Link cable or Wireless Adapter, two to four machines either way.
  Written from the Wireless Adapter notes in *gba-link-connection* and
  GBATEK's pages, with no code of either. What's there: the login, the
  commands games send (rooms hosted, found, joined and left; data to and
  from a room; the waits where the adapter has the clock, and their
  timeout), and all of it in save states
  - A save state made before this isn't read (states are at version 8)
- [x] *Digimon Racing*'s Wireless Multiplayer, start to finish: one
  machine hosts a race, the others find it by name and join, each picks
  a racer (one taken shows as taken on the others), and two machines and
  three race on the same track with the same clock
- [ ] FireRed with LeafGreen: a trade, and the Union Room. Both need a
  save that has the Pokédex, and there was none to try with. The games
  find the adapter as they start
- [ ] What it leaves out: a machine with no cartridge can't download a
  game over the air (what the adapter sends it first is a program of the
  adapter's own, which is Nintendo's); everyone hears everyone perfectly,
  so nothing is ever lost or out of range; and the commands no account
  explains (0x31 to 0x35, 0x38, 0x39) are acknowledged and do nothing
- [x] *bit Generations: Boundish* seemed to go back to its title when
  Start was pressed. It's the game: its first title screen, at Start or
  after a minute, leads to the logo and a second title, and Start there
  opens the menu (VS CPU, VS 2P, Download). The same on both BIOSes; not
  compared with a handheld

**Done when:** FireRed and LeafGreen trade without a cable and meet in the
Union Room.

### 9. Compatibility

- [x] The whole library again, with sound, on desktop (2026-12-25), on
  both BIOSes, after our BIOS's calls were given their time: every save
  state replays; all 1,543 show a picture on the handheld's BIOS and
  1,540 on ours ([compatibility](compatibility.md))
- [x] A long call's time is in save states (2026-12-25). Our BIOS
  keeps the time a call has left in a word of its own memory for the
  three instructions before its count down reads it, and that word
  wasn't saved: a state made just there came back with another
  call's time. A save state made before this isn't read (states are
  at version 10)
- [x] The same on a handheld: games played there, and a save state
  made and loaded (2026-12-25)
- [ ] Link play is untested by hand (2026-12-25): the cable, the
  Wireless Adapter and single-cartridge play have only been run by
  tests and the `link` example. The by-hand items of steps 7 and 8
  stay open
- [x] A list of games, and [the player's page](../../guide/game-boy-advance.md);
  [the tests' results](test-roms.md) have their own page too
- [x] What the sweep turned up: *Robot Wars: Advanced Destruction*
  crashed once clearing memory took its real time. It asks for both
  work RAMs cleared, its interrupt handler is in one of them, and an
  interrupt came after the memory was gone but before the call was
  over. On the handheld the memory goes part by part through the
  call, so `RegisterRamReset` now clears a part, spends that part's
  time, and comes back for the next

**Done when:** the roadmap's check mark.

## Not yet

- Linking across devices: with the roadmap's netplay.
- The GameCube cable: with the GameCube.
- The e-Reader and its cards.
- The mapper in the two 64 MB video cartridges, until there's one to try.
- The BIOS's sound driver in our own BIOS: two games want it, and play
  with the handheld's BIOS.
- Game Boy and Game Boy Color games: they play in Tessera's Game Boy core,
  not through this one.

## Risks

| Risk | What we do |
|---|---|
| Timing is where GBA emulators differ, and a game or two depends on each detail | The suites from step 2 on, and every access counted from the start, not added later |
| Catching the picture up mid-line costs speed | Measured on a desktop in step 2: about a millisecond a frame. A handheld is measured in step 5, once the app starts games. The picture is only caught up when the game touches it, each part over a whole stretch of cycles |
| Four machines at once | Each is a quarter of the processor's work of a PlayStation. Measured in step 7; if it's short, the machines that aren't seen draw nothing |
| Our own BIOS calls behave differently from Nintendo's | Tests and the library sweep run on both, and the differences are listed in step 3. Games that use the BIOS's sound driver need the real one |
| Link timing: games time out if the other side answers late | The machines take turns by cycles, never by frames, and the order is always the same |
| Shared sound code breaks the Game Boy | Fingerprints of the Game Boy's library before and after, or no sharing |

## References

- **Hardware:** [GBATEK](https://problemkaputt.de/gbatek.htm), and
  [Tonc](https://gbadev.net/tonc/) for how games use it
- **Tests:** [jsmolka's gba-tests](https://github.com/jsmolka/gba-tests),
  the [mGBA suite](https://github.com/mgba-emu/suite),
  [the ARM7TDMI single-step tests](https://github.com/SingleStepTests/ARM7TDMI),
  [NanoBoyAdvance's hardware tests](https://codeberg.org/nba-emu/hw-test),
  ARMWrestler and FuzzARM
- **Code we can port from, with credit:**
  [mGBA](https://github.com/mgba-emu/mgba) (MPL-2.0);
  [NanoBoyAdvance](https://github.com/nba-emu/NanoBoyAdvance) (GPL-3.0), the
  most exact on timing; [SkyEmu](https://github.com/skylersaleh/SkyEmu) (MIT).
  Check each file's header before porting
- **Don't port from:** anything without a license, and no$gba, which is
  closed
