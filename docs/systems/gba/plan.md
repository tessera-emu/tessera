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
| 1 | BIOS: the user's own, or a free one? | Both, as the PlayStation does. The user's `gba_bios.bin` is preferred and shows Nintendo's startup. A free replacement is bundled as the fallback, so games run with no setup: [Cult-of-GBA's](https://github.com/Cult-of-GBA/BIOS) is the candidate, its license to be confirmed before it comes in. The test suites that check BIOS behavior run against the real one |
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
- [ ] Speed on a handheld. On a desktop the picture takes about a
  millisecond a frame; a handheld can't be measured until the app starts
  games (step 5)
- [x] jsmolka's `arm`, `thumb`, `memory`, `nes` and `bios` pass on the whole
  machine, `bios` from the handheld's BIOS (2026-12-24). `unsafe` fails at
  its first test, which wants save memory: step 3
- [x] NanoBoyAdvance's hardware tests, started from the handheld's BIOS as
  they need: 12 of the 15 that score themselves pass. The known failures,
  listed in `systems/gba/tests/test_roms.rs`: a DMA that writes the
  register that halts the CPU (three cycles out), the video capture
  channel's first transfer (two cycles out), and an interrupt taken back
  through `IE` just as the CPU takes it
- [ ] The mGBA suite's memory, timing, timer, interrupt, DMA and video
  tests. It has to be built from source first, with devkitARM

Without the handheld's BIOS a game starts as the BIOS would leave it, on a
few instructions that pass interrupts on. The BIOS's calls do nothing until
the free BIOS of step 3.

**Done when:** the suites pass apart from a list of known failures, and
test programs and free homebrew draw correctly without the app.

### 3. First games

- [ ] The buttons, the save types, and how each game's is found
- [ ] The bundled BIOS, and the user's own
- [ ] A first sweep: every game in the library started and run, pictures
  looked over, save states replaying

**Done when:** a starting list of 20 games reaches play, saves and loads.

### 4. Sound

- [ ] The four channels and the two FIFOs, mixed as the hardware does
- [ ] The mGBA suite's sound tests, and levels checked against recordings
  of a handheld where they can be found

**Done when:** the starting list sounds right, heard by ear on desktop and
a handheld.

### 5. In the app

- [ ] Settings: color correction, frame blending, the BIOS's startup, the
  solar level
- [ ] Saves to and from RetroArch, both ways
- [ ] Cheats
- [ ] The on-screen gamepad, and speed on a handheld within the budget
- [ ] [Adding a system](../adding-a-system.md)'s checklist, documents
  included

**Done when:** games play from the library on desktop and Android.

### 6. Cartridge hardware

- [ ] The clock, solar sensor, tilt, gyro and rumble
- [ ] The video cartridges' mapper, and the NES Classics

**Done when:** each one's game in [Features](#features) plays.

### 7. Link cable

- [ ] Multi-Player and Normal modes between two machines, taking turns so
  neither runs ahead of the other by more than the cable allows, as the Game
  Boy's pair does
- [ ] Three and four machines, tiled, each with its own player and save
- [ ] Single-cartridge play through the BIOS's multiboot
- [ ] In the app: picking the games and players, which today is for two
  machines only

**Done when:** the link games in [Features](#features) play with every
number of players they allow, and a Pokémon trade completes and both saves
keep it.

### 8. Wireless Adapter

- [ ] The adapter's protocol, between the same tiled machines

**Done when:** FireRed and LeafGreen trade without a cable and meet in the
Union Room.

### 9. Compatibility

- [ ] The whole library again, with sound, on desktop and a handheld
- [ ] A list of games played, and the player's page
- [ ] Whatever the sweeps turned up

**Done when:** the roadmap's check mark.

## Not yet

- Linking across devices: with the roadmap's netplay.
- The GameCube cable: with the GameCube.
- The e-Reader and its cards.
- Game Boy and Game Boy Color games: they play in Tessera's Game Boy core,
  not through this one.

## Risks

| Risk | What we do |
|---|---|
| Timing is where GBA emulators differ, and a game or two depends on each detail | The suites from step 2 on, and every access counted from the start, not added later |
| Catching the picture up mid-line costs speed | Measured on a desktop in step 2: about a millisecond a frame. A handheld is measured in step 5, once the app starts games. The picture is only caught up when the game touches it, each part over a whole stretch of cycles |
| Four machines at once | Each is a quarter of the processor's work of a PlayStation. Measured in step 7; if it's short, the machines that aren't seen draw nothing |
| The bundled BIOS behaves differently from Nintendo's | Tests run on both, and the differences are listed. Single-cartridge play may need the real one |
| Link timing: games time out if the other side answers late | The machines take turns by cycles, never by frames, and the order is always the same |
| Shared sound code breaks the Game Boy | Fingerprints of the Game Boy's library before and after, or no sharing |

## References

- **Hardware:** [GBATEK](https://problemkaputt.de/gbatek.htm), and
  [Tonc](https://gbadev.net/tonc/) for how games use it
- **Tests:** [jsmolka's gba-tests](https://github.com/jsmolka/gba-tests),
  the [mGBA suite](https://github.com/mgba-emu/suite),
  [the ARM7TDMI single-step tests](https://github.com/SingleStepTests/ARM7TDMI),
  [NanoBoyAdvance's hardware tests](https://github.com/nba-emu/hw-test),
  ARMWrestler and FuzzARM
- **Code we can port from, with credit:**
  [mGBA](https://github.com/mgba-emu/mgba) (MPL-2.0);
  [NanoBoyAdvance](https://github.com/nba-emu/NanoBoyAdvance) (GPL-3.0), the
  most exact on timing; [SkyEmu](https://github.com/skylersaleh/SkyEmu) (MIT).
  Check each file's header before porting
- **Don't port from:** anything without a license, and no$gba, which is
  closed
