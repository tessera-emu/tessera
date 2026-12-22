# PlayStation (PS1) plan

Draft, 2026-12-15. Nothing here is built yet.

**Goal:** a PS1 core that plays commercial games on desktop and on the
Retroid Pocket 5, and an answer to whether Tessera's Rust approach holds up
for a system that needs a recompiler (JIT) and a GPU renderer.

**Order:** the PS1 goes ahead of the NES, GBA, SNES and Genesis in
[the roadmap](../../ROADMAP.md#phase-6-next-systems). The cost: the PS1 also has to
find the Game-Boy-shaped spots in the shared code, which the NES was meant to
do cheaply. The NES experiment
([PR #48](https://github.com/tessera-emu/tessera/pull/48)) has already listed
most of them.

## What proves it

| Question | Passes when |
|---|---|
| Can it be correct? | The CPU and GTE test suites pass, and a starting list of 20 games reaches gameplay |
| Is it fast enough? | Emulation plus drawing under 5 ms a frame on the Retroid (the roadmap's proposed budget) |
| Does the JIT earn its place? | At least twice the interpreter's CPU speed on the Retroid, with identical results. If not, keep the interpreter and drop the JIT |
| Does it save battery? | Measurably lower power draw on the Retroid than the interpreter, in the same game at the same brightness and normal speed. This is the main reason for the JIT: the PS1 can be emulated without one |
| Is `unsafe` contained? | Only in `crates/jit`; none in `systems/psx` |

## Decisions needed

| # | Question | Recommendation |
|---|---|---|
| 1 | BIOS: the user's own, or a free one? | Support both. The user's `scph5501.bin` (and other regions') is preferred. [OpenBIOS](https://github.com/pcsx-redux/nugget/tree/main/openbios) (MIT) is bundled as the fallback, so games run with no setup. PCSX-Redux, Beetle PSX and SwanStation already ship it, and its list names two incompatible games (Azure Dreams and Wipeout, both US) |
| 2 | JIT backend: Cranelift or dynasm-rs? | **Decided (2026-12-17): dynasm-rs, the one backend for every system that needs a JIT**, from the spike's numbers (step 1). Compiles 15 to 30 times faster and adds about 20 KB to the binary, against Cranelift's 5.3 MB on Windows and 2.1 MB on Android. The cost: our own register allocator and optimization passes on the shared IR, and one lowering each for x86-64 and ARM64, written once for all systems. Its instruction sets reach the heaviest systems (SSE to AVX2, ARMv8.4 with NEON) |
| 3 | Where does executable memory live? The README says `jit` never touches the OS | Exempt `crates/jit` only. `systems/psx` stays OS-free |
| 4 | Hardware renderer: wgpu or raw Vulkan? | wgpu. Tessera's own Vulkan device isn't available on macOS, and the PS1 doesn't need what wgpu lacks |
| 5 | First disc formats | `.cue`/`.bin` and `.chd`, then `.m3u` for multi-disc games. No `.pbp` at first |

## Parts

| Part | Where | Notes |
|---|---|---|
| R3000A CPU (33.87 MHz) | `crates/cpu/src/mips.rs` | Interpreter first. Load delay and branch delay slots, exceptions, instruction cache |
| GTE (3D math) | `systems/psx` | Exact integer math, flags and overflow included |
| Memory, DMA, timers, interrupts | `systems/psx` | 2 MB RAM, 1 KB scratchpad, 7 DMA channels. Driven by `Scheduler`, not ticked every cycle |
| GPU | `systems/psx` | 1 MB VRAM. The software rasterizer comes first and stays as the reference |
| SPU (sound) | `systems/psx` | 512 KB RAM, 24 ADPCM voices, reverb, 44.1 kHz |
| CD-ROM | `systems/psx` | Commands, seek and read timing, XA and CD audio |
| MDEC (video) | `systems/psx` | Needed for most games' cutscenes |
| Pads and memory cards | `systems/psx` | Digital pad and DualShock; 128 KB card images |
| Disc images | `crates/loader` | The core asks a trait for a 2,352-byte sector, so it never opens files |
| JIT | `crates/jit` | Replaces the placeholder |

## Steps

Each step ends with something that can be checked, and is its own pull
request or a few.

### 0. Groundwork
- [x] [PR #66](https://github.com/tessera-emu/tessera/pull/66) merged
- [x] The shared-code fixes from PR #48 brought over without the NES itself
  ([PR #74](https://github.com/tessera-emu/tessera/pull/74)):
  systems keyed by id, the Open dialog's extensions from the loader, save
  transfer and `headless` no longer Game Boy only
- [x] `Identity` without Game Boy fields (PR #74)
- [x] Random-access file reading in the loader and the library
  (`GameFolders::open`), Android's picked folders included. Discs are read a
  sector at a time; cartridges and zips are still read whole
- [x] `.cue`/`.bin` and `.chd` readers (`crates/loader/src/disc`), behind the
  `Disc` trait in `tessera-core`. The [`chd`](https://github.com/SnowflakePowered/chd-rs)
  crate is pure Rust, BSD-3-Clause. Not yet: CHD files that need a parent
- [x] `.pbp` files, with one disc or several, and every kind of `.cue`
  track: `MODE2/2336`, `MODE2/2048`, `CDI`, `.wav` and big-endian audio,
  sizes mixed in a file (2026-12-21). An `EBOOT.PBP` goes by the title and
  serial inside, for its saves too, as they're all named that. WipEout
  packed as a `.pbp` and as two `.cue` sheets has every sector of the
  `.chd` they were made from, and gives the same picture and sound after a
  minute. No `.pbp` made by another program was at hand to try
- [x] `.ccd`, `.mds`, a `.bin`, `.img` or `.iso` alone, and `.ecm`
  (2026-12-21). WipEout as a `.ccd`, an `.mds` with subcode and a `.cue`
  whose `.bin` is packed as `.ecm`, and Air Hockey as a `.bin`, an `.iso`
  and an `.iso.ecm`, have every sector (an `.iso`, every sector's data) of
  the `.chd` they were made from, and give the same picture and sound after
  a minute. `--example convert` made them all: none from another program was
  at hand to try
- [x] Disc games identified by the serial in `SYSTEM.CNF`, not by hashing;
  the region from the license text in sector 4, else the serial's prefix.
  `systems/psx` holds what the app knows before the core exists: the
  buttons, the BIOS files and the frame rate

**Done when:** a disc image shows in the library with its title and region,
without being read whole. **Done** (2026-12-17): all 2,112 discs in a real
library identified, none failing, in about 60 ms and 100 KB each; every
sector of three of them read back with the right header. On the Retroid the
same, through its picked folder. Starting one says PlayStation games can't
be played yet.

### 1. CPU, GTE and the JIT spike
- [x] The interpreter (`crates/cpu/src/mips.rs`): load and branch delays,
  a branch in a delay slot, exceptions and `RFE`, interrupts, COP0, and
  COP2 handed to the system through `MipsBus`
- [x] The GTE (`systems/psx/src/gte.rs`): every command, with the flag
  register, the hardware's division table and its quirks. Unit tests only:
  the single-step suite has no GTE tests after all
- [x] `tools/fetch-psx-test-roms.sh`, pinned by SHA-256 like the Game Boy's
  ([test ROMs](test-roms.md))
- [x] **Spike, the riskiest part, so it comes first:** allocate executable
  memory, then emit, run and patch one block on macOS ARM64, Windows, Linux
  and the Retroid, with both backends. Compare compile time and speed.
  Our own `ExecMemory` (`crates/jit/src/exec.rs`) does `MAP_JIT` on macOS,
  `VirtualProtect` on Windows and `mprotect` elsewhere, never writable and
  executable at once, and flushes ARM64's instruction cache by hand.
  Cranelift was tested without `cranelift-jit`, its bytes put into
  `ExecMemory`. `crates/jit/tests/spike.rs` checks compiled blocks against
  the interpreter on 199 random blocks and links two blocks by patching
  one; CI runs it on Linux (x86-64 and ARM64), Windows and macOS ARM64,
  and it passes on the Retroid

**Spike results** (`cargo run --release -p tessera-jit --example spike`):
2,000 blocks of straight-line ALU code, 17.5 instructions on average.
dynasm-rs keeps guest registers in memory (no register allocator);
Cranelift keeps them in host registers.

| | Compile a block | Host bytes per instruction | Run, per instruction | Against the interpreter |
|---|---|---|---|---|
| **Windows x86-64** (desktop) | | | | interpreter 10.5 ns |
| dynasm-rs | 4.7 µs | 21.1 | 1.05 ns | 10× |
| Cranelift | 144 µs | 13.8 | 0.70 ns | 15× |
| Cranelift, optimizer off | 106 µs | 15.0 | 0.75 ns | 15× |
| **Retroid Pocket 5** (Android, ARM64) | | | | interpreter 11.6 ns |
| dynasm-rs | 9.5–10 µs | 18.3 | 1.15 ns | 10× |
| Cranelift | 155 µs | 11.0 | 0.50–0.62 ns | 19–23× |

So: Cranelift compiles 15 to 30 times slower and runs 1.5 to 2.3 times
faster. At the PS1's 33.9 MHz both run the CPU in under 4% of a core, so
code speed hardly matters here; compile time is what a player feels. A game
loading new code from the disc can need hundreds of blocks at once, which
is tens of milliseconds with Cranelift (200 blocks, 31 ms: two dropped
frames) and a few with dynasm-rs (2 ms).

What each adds to a release build (programs that compile one block, built
with the app's release settings):

| | Windows | Android |
|---|---|---|
| dynasm-rs | 20 KB | 17 KB |
| Cranelift | 5.3 MB | 2.1 MB |

Cranelift's faster code comes from keeping guest registers in host
registers, which the dynasm-rs spike doesn't; a register allocator of our
own closes most of that gap, as in Dolphin, PCSX2, DuckStation and
dynarmic, which all emit code this way. With one backend for every system,
size and compile time decided it (decision 2).

**Done when:** the [r3000/GTE single-step tests](https://github.com/SingleStepTests/r3000)
(MIT; generated from ares, so a floor, not proof) pass, and decision 2 is made.
**Done** (2026-12-17): all 55,000 pass (the suite has no GTE tests after
all), and decision 2 is made: dynasm-rs.

### 2. First picture
- [x] Bus, DMA, timers, interrupts (timing done 2026-12-19, below)
- [x] Software rasterizer (`systems/psx/src/gpu.rs`), checked against the
  GPU programs in [ps1-tests](https://github.com/JaCzekanski/ps1-tests)
  (MIT): 9 of the 11 with pictures from hardware match every pixel, the
  other two but known differences ([test ROMs](test-roms.md)). GP0 and
  GP1, VRAM transfers and copies, the CLUT cache, DMA to and from the GPU
  (2026-12-18)
- [x] The GPU's leftovers (2026-12-19):
  - **Drawing time**: a command still draws at once, but the GPU stays
    busy as long as hardware takes, from psx-spx's "Drawing Timings" for
    the v2 GPU (every console but the first Japanese one): each kind of
    primitive's setup, rows and pixels, fills, copies by the VRAM pages
    they open, transfers in and out. GPUSTAT's bit 26 waits for it, and
    bit 28 for a whole command waiting behind the one being drawn; GPU
    DMA waits for room, a linked list's nodes too, the CPU running
    meanwhile. Uploads take 0.62 cycles a pixel, `dma/chopping`'s big
    blocks (psx-spx's 0.87 is the DMA's speed in blocks of 16)
  - **The texture cache**: 256 lines of four halfwords, laid out by depth
    as Mednafen has it, which textures are read through. A miss costs 9
    cycles. Cleared by GP0(01), transfers and copies, and another texture
    page; drawing into a texture without one leaves the old texels
  - **Drawing in 480i** leaves out the lines of the field on the TV,
    unless GP0(E1) allows drawing to the display (Mednafen), fills too.
    The BIOS's logo is 480i: its two fields are now drawn a frame apart,
    as on hardware. A TV shows one field at a time; the picture shows
    both, filling in the older field where the newer one moved (see
    step 7's first results)
  - `gpu/bandwidth` is within 4% of hardware in 11 of its 14 rows
    ([test ROMs](test-roms.md)); `gp0-e1` and `mask-bit` pass
- [x] The picture on the TV (`Gpu::display`): the BIOS shows the Sony
  logo, then waits for the CD-ROM in its event loop, which is step 3's.
  `tessera-loader`'s `--example psx_picture` saves it (2026-12-18)
- [x] `.exe` loading, for tests and homebrew: `Psx::boot_exe` runs the
  BIOS to its shell, then the program; what it prints through the BIOS
  (`putchar`, A(3Ch) and B(3Dh)) is kept in `Psx::tty`

**First pass** (2026-12-17): `systems/psx/src/bus.rs` and `machine.rs`.
The memory map, the interrupt controller, VBlank, timers counting CPU
cycles, DMA finishing at once (OTC fills its table; the GPU's linked list
is walked and dropped), and registers that only answer for the GPU,
CD-ROM, sound and controller ports.
`systems/psx/tests/bios.rs` runs each BIOS it finds until it hands over to
its shell at 0x80030000: all 20 files in the library do (17 versions),
in 0.1 s each. Still to do here:
- [x] Timing (2026-12-18): the CPU counts cycles; reads cost what
  ps1-tests' `cpu/access-time` measures on hardware, the BIOS and
  expansion 1 by the memory control registers; the 4 KB instruction cache
  (fills from the missed word, isolated stores clear it); `MFHI`/`MFLO`
  wait for multiplies (6, 9 or 13 cycles) and divides (36); reading the
  GTE or starting a command waits for the one before (psx-spx's cycle
  counts); a GTE command about to run when an interrupt comes runs first.
  `LWL`/`LWR` read only the bytes they need. Every read in `access-time`
  is within half a cycle of hardware but one, and `timers` matches to 2
  cycles ([test ROMs](test-roms.md)). The frame is 571,212 CPU cycles (the
  GPU at the CPU's 11/7), so the frame rate is 59.29 Hz, not 59.83
- [x] ~~A load's wait overlapping the independent instructions after it
  (Mednafen's model)~~: tried and taken out (2026-12-19). In
  `access-time` on hardware, a RAM read followed by independent
  instructions still takes its whole 5 cycles (I/O 3); overlapping them
  made it 1. `timers`' 2 cycles over are something else
- [x] The write queue (2026-12-19): four stores deep, a RAM store taking 8
  cycles (`dma/chain-looping`'s work loop measures it: 16,040 ticks on
  hardware, 11,000 without the queue). Reads wait for it to empty, but
  from the scratchpad and the cache control register; so do writes to
  KSEG1 and cache misses; a fifth store waits for room
- [x] DMA that takes time (2026-12-19): the CD-ROM at its memory control
  register's speed a word, the SPU 33/8 cycles, the others 17/16, and 10
  more a block for blocks; the CPU waits out a transfer when it next
  reads RAM or I/O, but for the MDEC's, and a chopped one runs beside it.
  A GPU linked list takes the CPU 37.5% of the time for empty nodes
  (37.4% on hardware) and ends when that's over; its nodes go to the GPU
  as it starts, as walking them as time passed let the BIOS rewrite the
  end of its last list first, and no game started. One over 4,096 nodes
  goes a node at a time, and one that loops runs until stopped; MADR
  follows the nodes. A channel starts only with its DPCR
  bit set, or when it's set later; a write to a busy channel's control is
  ignored; the control registers' fixed bits are as `dma/otc-test` reads
  them. `dma/otc-test`, `dma/dpcr` and `dma/chain-looping` match hardware
  ([test ROMs](test-roms.md))
- [x] Timer sources: the dot clock, HBlank and the system clock / 8
  (2026-12-18)
- [x] Timer sync modes (2026-12-19): timers 0 and 1 pause in, reset at,
  count only in, or wait for their blank (HBlank from GP1(06)'s range,
  VBlank from GP1(07)'s); timer 2 stops in modes 0 and 3. Writing the
  counter or mode holds the count a cycle, and a reset at the target two,
  as hardware's readings show. `timers`' sync-mode lines match hardware's
  in shape (the exact readings depend on where in a line the test starts)
- [x] `scph5000.bin` reaching 0x80030000 after 66,456 instructions,
  where the others take 2.7 million, with a black picture: a bad copy of
  the file. A good one (SHA-1 `ffa7f9a7…`) takes 2.7 million and shows the
  logo (2026-12-18)

**Done when:** OpenBIOS and a real BIOS reach their shell, headless.
OpenBIOS does after 928,493 instructions, and every real BIOS tried
(2026-12-18); OpenBIOS's picture stays black, as it draws no logo. The
timing items above are done (2026-12-19).

### 3. First game
- [x] CD-ROM (`systems/psx/src/cdrom.rs`): the registers and FIFOs, the
  commands a BIOS and games use, sectors at single and double speed, DMA.
  Round-figure timing; XA sectors skipped, no CD audio (2026-12-18)
- [x] Pad and memory card (`systems/psx/src/sio.rs`): a digital pad on
  port 1, 128 KB cards that read, write and give their ID (2026-12-18)
- [x] A disc boots through the BIOS: the PlayStation logo, then the game
  (2026-12-18)
- [x] Gameplay. Headless, with buttons pressed by script
  (`--example psx_picture`), on the four discs on the SD card:
  - Blade (USA, 3D): **played in the app** on an M-series Mac with the
    keyboard, at 60 fps (2026-12-18): the first PlayStation game played
    in Tessera. Before that, headless: its logos, menus, Activision movie
    and attract-mode demo. Saving to its memory card isn't tried yet
  - Armored Core (Europe, 3D): its language menu, intro movie, title and
    3D attract-mode demo. **Played** headless (2026-12-19): Start on the
    title, Scenario Mode, New Game, a pilot's name, and the first mission,
    on the Europe disc and the USA v1.1, and in the app on the Retroid
    (the USA disc, on OpenBIOS, at 60 fps). Start had done nothing because
    Sony's pad library resets the port between exchanges, and that reset
    wiped the pad's state (fixed with the DualShock, 2026-12-18)
  - Army Men: Green Rogue (USA, 3D): its logos and story movie
  - Quake II (USA, 3D): its logos and opening movie

  Found on the way: the CD-ROM's data FIFO keeps its bytes when a game
  asks for data again (games read a sector in pieces) and empties when a
  read starts; DMA ends after its transfer time, with the CPU waiting
  through bursts and linked lists; enabling a DMA channel whose flag is
  already up raises the interrupt (Quake II and Army Men were stuck
  loading without it). Movies came with step 4's MDEC

  The game sweep (2026-12-19), eight more discs headless, on the
  Retroid's card too:
  - Castlevania: Symphony of the Night (USA, 2D): **played**: its title,
    formatting the blank card, New Game, the prologue and Richter on the
    castle stairs. It had stopped black after the PlayStation logo: it
    polls GetStat while the head seeks, and every command had cleared the
    CD-ROM's pending answers, the read's start among them. The start is
    now apart from the answers, and only stopping or moving the head
    calls it off
  - Rayman (USA, 2D): stuck on the Ubi Soft logo, waiting for Play's
    position reports (mode bit 2), which weren't made. Now every ten
    sectors, absolute and in-track by turns as Mednafen has them, and
    auto pause (bit 1) ends a track with interrupt 4. Its intro plays
  - Gran Turismo (Europe, PAL, 3D): stopped black after its notice, the
    seek again; its intro movie and logo play. Two more fixes it showed:
    - PAL ran at 59.29 Hz: a frame was always NTSC's 263 lines of 3,413
      GPU cycles. The GPU's PAL bit now makes it 314 lines of 3,406, 49.76
      Hz (psx-spx), and the session paces to the rate the system has once
      the BIOS or the game sets it
    - Its movie sat low, black above it (against DuckStation): the picture
      was only the game's display range, 240 lines from line 19. It's now
      the lines a TV shows, 16 to 256 in NTSC and 20 to 308 in PAL as
      DuckStation crops them, with the range on its own lines: the movie
      sits in the middle of 288. Played on the Retroid at 49.7 fps
  - Mega Man X4 (USA, 2D): its intro movie. Street Fighter Alpha 3 (USA,
    2D): its attract mode. Spyro the Dragon (USA, 3D): its demo. Ape
    Escape (USA, 3D): its title and load screen, and **played** by hand
    on the Retroid with the sticks. Final Fantasy VII (USA, 3 discs): its
    opening
  - Final Fantasy VII in the app on the Retroid: one library entry for the
    three discs, "Disc 1 of 3" in the pause menu, and Disc 2 put in from
    there
  - Two said to be among the hardest, added to the checks (2026-12-19):
    Tenchu: Stealth Assassins (USA, 3D) and Driver 2 (USA, disc 1, 3D).
    Driver 2 plays its intro movie as it was. Tenchu stopped black at
    its intro movie until DICR's bit 31 was fixed (step 4). On the
    Retroid's card too: the recompiler the same as the interpreter for
    1,800 frames in both, and 3,600 frames at 484 fps (Tenchu) and 409
    fps (Driver 2)
- [x] Memory cards kept between runs (2026-12-19): Castlevania's card,
  formatted in one run (`TESSERA_CARD` in `psx_picture`), opens in the
  next as a formatted card with 15 free blocks. The app keeps the card as
  the game's save file (step 5), and a game saved to it on the Retroid

**Done when:** one 3D and one 2D game are playable, silent, and save to the card.

### 4. Sound and video
- [x] SPU (`systems/psx/src/spu.rs`): sound RAM and its transfers (FIFO
  and DMA), 24 ADPCM voices with pitch, volume and ADSR, noise, pitch
  modulation, end flags and the SPU interrupt (2026-12-18)
- [x] XA audio and CD audio (`cdrom.rs`): XA sectors decoded (4- and
  8-bit, mono and stereo, 37.8 and 18.9 kHz, the file/channel filter) and
  Play's audio tracks, both to the SPU at 44.1 kHz (2026-12-18). Blade's
  BIOS chime, intro, menu music and demo play, headless
- [x] Reverb: psx-spx's algorithm at 22.05 kHz, in the work area from
  mBASE, written only while it's on (2026-12-18). The BIOS chime has its
  tail
- [x] The rest of the sound (2026-12-19), from psx-spx:
  - One envelope unit, its "Envelope Operation", for ADSR and volume
    sweeps: the step scaled by shifts under 11, the counter's increment
    by those over, an exponential rise slowed above 6000h, a rate of all
    ones never moving. The voices' and main volumes sweep (they had
    played at full), and read back where they've swept to
  - Gaussian interpolation through Sony's table (512 entries, each four
    summing to 7F7Fh..7F81h, checked), from a voice's last four samples
  - The capture buffers: CD left and right and voices 1 and 3 at the
    start of sound RAM, the interrupt there when transfers are set up
    for it, and SPUSTAT bit 11
  - The drive's volume matrix (ATV0-3, applied by ADPCTL) and XA's own
    mute. Castlevania sets E0h, 1.75 times, for its opening
  - Found on the way: the reverb's output volume is plain 16-bit, not
    halved, so reverb had been twice as loud; CD audio goes into reverb
    when SPUCNT bit 2 says; pitch modulation keeps psx-spx's sign glitch

  Headless, Castlevania, Spyro, Rayman and Gran Turismo sound without
  clipping; on the Retroid, they sound right by ear
- [x] MDEC (`systems/psx/src/mdec.rs`): quantization and scale tables,
  run-length blocks through the IDCT, color (24- and 15-bit) and gray
  (8- and 4-bit), in by DMA 0 and out by DMA 1, which waits for its
  pixels. Armored Core's intro and Blade's Activision logo play
  (2026-12-18)
- [x] DICR: a byte written to the enables no longer clears pending
  flags, which had stopped Blade's movie halfway through a frame
- [x] DICR bit 31 (2026-12-19): up with the master enable and any flag
  up, whatever the channels' enables, as Mednafen and DuckStation have
  it (psx-spx's "flags AND enables" isn't it). The enables decide only
  whether a transfer's end raises its flag. Tenchu: Stealth Assassins
  had stopped black at its intro movie: its startup turns the enables
  off with flags still up, and when it enabled the CD-ROM channel again
  the old flag raised the interrupt, its handler marked a stream sector
  read that never came, and the movie decoder got a file table. Its
  intro plays now; Quake II and Army Men's pictures are unchanged

**Done when:** intros play in sync, and music and effects sound right by ear.

### 5. In the app
- [x] Playing from the library, early (pulled forward from here, to judge
  step 3): `tessera_psx::PlayStation` is the `System`, with the disc's
  region's BIOS, the pad on port 1 and the memory card as the game's save
  file. A disc opens a sector at a time, a cue sheet's files found beside
  it, on Android too (2026-12-18)
- [x] Bundle OpenBIOS, for players without a BIOS (2026-12-18): Libreboot
  20241206's build (its SHA-512 checked), used when no BIOS is found. Its
  boot animation waits for GPUSTAT bits 13 and 31 to tell the interlaced
  fields apart, which they now do. Blade, Armored Core, Quake II and Army
  Men start on it
- [x] From [adding-a-system.md](../adding-a-system.md) (2026-12-18):
  memory regions for cheats (main RAM, scratchpad); memory cards with a
  header load (their last 128 KB); RetroArch's Beetle PSX, Beetle PSX HW
  and PCSX-ReARMed saves convert ([saves](saves.md)); L2 and R2 on the
  on-screen gamepad; the `headless` example runs discs
- [x] The DualShock (2026-12-18): digital at the start, analog by its
  Analog button (bindable; 3, Select + L3), the `analog` setting, or the
  game's config commands, which can lock the mode; both sticks, L3 and R3
- [x] The speed check in `crates/loader/tests/speed.rs` (2026-12-18): a
  blank disc, so OpenBIOS plays its boot animation; 26 times the fixed
  work a frame in a debug build (16 once the devices were ticked in
  batches, limit 32)
- [x] Still from that list: sticks on the on-screen gamepad, and trying
  all of it on Android (2026-12-20). Rumble is in (2026-12-18): the motors
  as config command 0x4D maps them. On Android too (2026-12-20), for every
  system: the controllers' motors, or the device's own when none has one,
  renewed every 200 ms in 16 steps of strength (`TesseraActivity.rumble`).
  On the Retroid, whose built-in controls have no motor, Missile Command
  (GBC, rumble version) ran the device's motor: each request ran its 200
  ms until the next took over, at the game's strength, and the last was
  cancelled when the rumble stopped. Android ignores any app's while its
  vibration setting is off, as it was at first. The gamepad looks like a DualShock
  for the PlayStation: the face buttons' shapes in their colors (each lit
  in its own), the d-pad as four arrow keys, two sticks inward of and below
  the d-pad and the face buttons, and the Analog button between them
  (`touch.rs`; any controller with L3 and R3 gets the sticks). Where the
  controls go over the picture on a screen wider than tall (the Retroid,
  4:3 on 16:9), every system's are 15% smaller and out at the edges,
  where games have least, the sticks straight under the d-pad and the face
  buttons; the frame-rate counter moves to the top middle, between the
  shoulder buttons. A finger
  that lands on a stick keeps it until it's lifted, wherever it goes (over
  the d-pad, off the edge), so the platforms now give each finger an id;
  it's pushed all the way at three quarters of its radius, within a circle.
  On the Retroid, Ape Escape asked for a DualShock until Analog was tapped,
  and the left stick moved its title menu. Pressing the sticks in (L3, R3)
  isn't on the screen; few games use it. Also fixed on the way: four face
  buttons beside the picture could reach off a 915-wide screen, and on an
  upright phone L2 and R2, and Select and rewind, overlapped
- [x] Save states (`systems/psx/src/state.rs`): one field list per part,
  so saving and loading can't drift apart; everything but the BIOS and the
  disc. 3.7 MB, saved or loaded in under 1 ms on an M-series Mac. Saved
  in Blade's movie and its demo, the next 300 frames' pictures and sound
  come out the same after loading (2026-12-18)
- [x] Rewind measured on the Retroid (2026-12-18): saving a state and its
  delta take about 3 ms a frame, but during Armored Core's intro movie
  every delta was a full copy, as the state's length changed with the
  CD-ROM's queues: 2.2 GB in 20 seconds. Now the big memories come first
  in a state, deltas compare states of different lengths over the part
  they share, and rewind keeps at most 128 MB: the app holds 277 MB
- [x] **The app's "4× slowdown" on the Retroid wasn't one** (2026-12-18):
  the counter's 14 fps (and its 66 ms frame time) counted pictures drawn,
  not frames run, and Armored Core's intro movie draws few. The release
  APK measured then ran the movie at about 59 fps: 15.2 ms a frame
  emulating, 1.2 ms for rewind (3 ms before the state was written into the
  last one's buffer). With so little to spare the app catches up 4 frames
  per picture, so the movie shows about 18 pictures a second; play is
  smooth. The counter now shows the game's own picture rate beside the
  frame rate. Judge speed on release builds only: headless on the
  Retroid's fastest core, a debug build is 1.7× slower (54 against 90 fps
  over Armored Core's first 1,800 frames)
- [x] The determinism test, with games (2026-12-18): the `replay`
  example, which now opens discs, records 1,800 frames of random play in
  each of five games (on OpenBIOS) and plays them back exactly; rewound
  118 frames, each plays the same buttons on to the same memory
- [ ] Emulation moved off the UI thread, if the Retroid's frame times need
  it. Not yet (2026-12-18): play holds 60 fps in a release build; only the
  heaviest movies fall behind (15.2 ms of 16.7 emulating), and fewer device
  ticks (below) would cure those first
- [x] Disc change from the pause menu (2026-12-18): sets from `.m3u`
  playlists or `(Disc N)` names, one library entry each, Disc in the
  pause menu opening the lid for a second; in save states. Tried in Final
  Fantasy VII (USA, three `.chd` named `(Disc N)`) on the Retroid
  (2026-12-20): one library entry, Disc reading "1 of 3"; with Disc 2 in
  at the title, New Game asked "Please insert DISC 1", and once Disc 1 was
  back in, the opening movie played
- [x] **The game's own frame rate in the FPS counter** (2026-12-18), as
  DuckStation's G beside its V: "59.3 fps · game 23", and a Game line in
  the advanced panel. A new picture is the display moving to other VRAM, or
  a draw, fill, copy or load where it's shown (a movie decoded straight
  into it). Headless reports it too: Armored Core's intro movie shows about
  30 a second, its opening averages 46 with the logos
- [x] **Measure the interpreter on the Retroid** (2026-12-18): 007: The
  World Is Not Enough in play, headless, release, on the fastest core
  (2.84 GHz): 72 fps flat out, 33 of its own pictures a second.
  simpleperf, 10 s twice, the same both times:

  | Part | Share | What |
  |---|---|---|
  | CPU | 48% | `Psx::step` 25%, `fetch` 18%, memory 5% |
  | Device ticks | 29% | `Bus::tick`: timers, DMA and IRQs, every instruction |
  | CD-ROM | 8% | `Cdrom::tick`, also every instruction |
  | Sound | 6% | `Spu::tick` |
  | GPU | 8% | pixels 4%, the picture 2%, triangles 2% |
  | GTE | under 1% | |

  So a JIT can save at most about half; the other big half is ticking every
  device after every instruction, which an event scheduler (each device
  run only when something of its is due) would cut.
  **Done in part** (2026-12-18): the devices are owed their cycles and
  ticked every 64, or at once when the CPU reaches their registers
  (`Bus::tick`, `catch_up`). 007 runs at 123 fps on the Retroid instead of
  72 (and about 455 on an M-series Mac instead of 250); ticking is down to
  about 4%, the CPU now 77%. ps1-tests, the BIOS boots, five games' picture
  counts and their replays and rewinds come out as before. Power: running flat
  out adds about 0.9 W to the 1.45 W the handheld draws over USB on the
  library (its battery full, so the USB input is what it uses); at 60 fps
  about 0.75 W. Unplugged, over wireless adb (step 6), the recompiler's
  emulation takes a third less than the interpreter's

**Done when:** games play from the library on desktop and the Retroid.
This is the first version worth releasing, with no JIT and at native resolution.

### 6. JIT

**Where it starts (2026-12-19).** The interpreter on the Retroid (cores 4
to 7, 3,600 frames from power-on, `headless`): 007 The World Is Not Enough
140 fps, Spyro the Dragon 113, Armored Core 132. In Spyro's profile the CPU
takes about 62% of the time (`Psx::step` 32%, `Bus::fetch` 23%, loads and
stores the rest), the GPU about 15%, and `Bus::advance` 13.6% (it was about
4% before the timers' sync modes; worth its own look, apart from the JIT).
So a CPU that cost nothing would make the whole about 2.6 times faster, and
a JIT four times the interpreter's speed about 1.9 times.

**Design.**
- **Where the code lives.** All of it in `crates/jit`: the IR, the MIPS
  front end (`jit::mips`), the x86-64 and ARM64 lowerings and the block
  cache. `tessera-cpu` stays the interpreter, unchanged, and the JIT works
  on the interpreter's own `Cpu`, so either can run any instruction.
  `systems/psx` holds a `Jit` and calls it in place of `Cpu::step`, with no
  `unsafe`. Compiled code reaches the bus through `extern "C"` functions
  generic over the bus, so each system gets its own, with no dynamic calls.
  The bus implements a small trait (`JitBus`) for what the JIT asks of it:
  the cycles until the devices are next paid, an instruction cache line,
  and paying an instruction's cycles (`Bus::tick`).
- **Identical results.** The interpreter is the reference: the JIT does
  what it would, cycle for cycle, and hands it whatever is hard:
  - A block starts only with no load or branch in flight and no interrupt
    waiting, at an address the instruction cache serves (RAM through KUSEG
    or KSEG0, the cache on), or in the BIOS ROM through KSEG1, which can't
    change. Anything else uncached stays on the interpreter.
  - A block ends after a jump or branch and its delay slot, a `SYSCALL`,
    `BREAK`, `RFE` or move to coprocessor 0, or before an instruction it
    doesn't compile. It doesn't run on past the BIOS's call addresses (A0h,
    B0h, C0h), where the console catches what programs print.
  - **The instruction cache, checked as the CPU would read it.** For each
    cache line a block covers, it checks at run time the line's tag, its
    valid bits and its words against the ones compiled. That is what the
    CPU would fetch, so self-modifying code needs no tracking of writes:
    the cache decides, as on hardware. When a check fails, the block stops
    there and the interpreter runs the instruction, which fills the line. A
    block whose words have changed is compiled again.
  - **Device time.** The bus pays the devices at their next event, and the
    interrupt lines change only then or at an I/O access. A block is given
    the cycles left before it, counts each instruction down from them, and
    pays when they run out. What it doesn't do itself is a call that does
    what the interpreter does around it (pay the cycles so far, run the
    instruction) and says whether to stop: when an interrupt is due, or
    the CPU didn't go on to the next instruction.
  - Load delay slots are worked out while compiling; a load still landing
    at the end is left in `Cpu::load`, as the interpreter leaves it.
  - An instruction that may raise an exception (overflow, a misaligned or
    kernel address from user mode) stops the block before it if it would,
    and the interpreter takes the exception.
  - Multiply and divide set `hilo_ready` from the cycle count, kept current
    where it is needed; `MFHI` and `MFLO` wait for it. GTE moves and
    commands are calls.
- **Lockstep.** Two consoles from the same BIOS and disc, one on the JIT
  and one on the interpreter: after each block the interpreter runs to the
  same point, and the CPUs are compared (registers, PC, delays, coprocessor
  0, cycles), RAM every frame. It stops at the first difference and names
  the block. In `crates/jit`, random blocks over a flat memory are checked
  against the interpreter the same way.
- **Speed, step by step**, measured after each: first, guest registers kept
  in `Cpu` and every access a call; then RAM and scratchpad accesses inline
  when nothing waits on them, blocks linked to each other, and guest
  registers in host registers (an allocator over the IR, shared with later
  systems).
- x86-64 first, checked in lockstep on desktop; then ARM64 for the Retroid.

- [x] The MIPS front end and the IR; x86-64 lowering; the block cache
  (`crates/jit/src/{ir,mips,x64}.rs`). In `psx_picture` and the
  ps1-tests, on by `TESSERA_PSX_JIT`
- [x] Lockstep against the interpreter, random blocks and real games:
  `crates/jit/tests/mips_lockstep.rs` (200 random programs in CI,
  `TESSERA_JIT_SEEDS` for more) and the `psx_lockstep` example
- [x] ARM64 lowering
- [x] Inline RAM accesses, block linking
- [x] The BIOS ROM compiled
- [x] Profile and power on the Retroid
- [x] Going between blocks inline: cache checks, jumps
- [x] Less for the interpreter: write-queue waits, overflow traps,
  multiply and divide
- [x] The picture converted a line at a time; blocks stop when the
  cache turns on or off
- [x] No second fetch for instructions blocks hand the interpreter
- [x] Waiting loops skipped, exactly: polling a register until it changes
- [x] GTE measured in play (2026-12-19): too little to compile yet
- [x] Guest registers in host registers (2026-12-20), and the countdown
- [x] A setting to turn it off (2026-12-19): `recompiler`, on by default,
  in the app and `headless` (`--setting recompiler=false` for the
  interpreter). It can change while a game runs, since the machine is the
  same either way; the diagnostics say which CPU runs. The PlayStation's
  options are on its settings page now, `analog` too, which the page
  never showed; with them it gets the shader rows other systems have.
  Turned off and on while Rayman ran on the Retroid, without a stall

**First version (2026-12-19): identical, not yet faster.** Six games
(Spyro, 007 The World Is Not Enough, Armored Core, Gran Turismo, Final
Fantasy VII, Crash Bandicoot) ran 1,800 frames each in lockstep: the CPUs
the same after every block, about 330 million of them, and RAM and VRAM
every frame. The ps1-tests pass on it, their timing tests included, and
20,000 random programs match the interpreter's bus accesses to the cycle.
On desktop it's about 15% faster than the interpreter overall (Spyro,
1,500 frames: 6.1 s against 7.1 s). Why not more yet:
- Every load and store is still the interpreter's (a call that decodes and
  runs the one instruction), and they're about a third of the code.
- Blocks are short: about 21 cycles each, 30,000 a frame, and each goes
  back to the driver, which looks the next one up in a hash map.
- About 10% of instructions stay on the interpreter: the BIOS's routines in
  ROM, which the cache doesn't serve (slow on hardware too), and delay slots
  after a block stopped at a branch.

So next, measured after each: loads and stores of RAM and the scratchpad
inline, with the write queue's and DMA's waits as the bus has them; blocks
linked straight to the next; the cache checks inline.

**Loads and stores inline (2026-12-19).** Byte, halfword and word loads
and stores of RAM and the scratchpad are compiled, with the bus's timing:
a load of RAM costs 4 cycles more and goes fast only once the write queue
has emptied and no DMA transfer is under way; a store goes into the queue
unless it's full. The queue's count is kept against the block's own
countdown, and DMA can only start in a call to the bus, so a flag set
after each call is exact. Anything else (a misaligned address, I/O, KSEG1
stores, a wait) runs on the interpreter as before. `LWL`, `LWR`, `SWL`
and `SWR` still do. Eight games in lockstep for 1,800 frames, the
ps1-tests and 20,000 random programs, now with a scratchpad, the write
queue and DMA in their bus, are all the same. Speed, desktop, 1,500
frames: Spyro 5.0 s against the interpreter's 7.0, 007 5.3 against 7.3,
about 28% faster overall.

**Blocks linked (2026-12-19).** A block that ends with cycles left goes
straight on to the next compiled one, without returning to the machine:
the interrupt lines, the status register and the clock's limit change
only when the block pays or calls into the bus, and those decide whether
to stop. The block it goes on to checks its words against the cache as
any block does. 90–98% of blocks are now reached that way. The cache
check also now fails with the cache off, which a block could have missed
before. Same checks as above, plus pictures from Rayman and Castlevania
through the machine's own loop. Speed: Spyro 4.6 s, 007 4.9, Crash 5.1,
against 7.2–7.5 on the interpreter, about 36% faster. What's left is
mostly the rest of the machine and the instructions still interpreted;
a profile decides what comes next.

**Profile (2026-12-19).** samply, Spyro on the recompiler, 1,500 frames,
about 5,000 samples, by where each sample was:

| Where | Share |
|---|---|
| The rest of the machine | 44% |
| — catching the devices up every 64 cycles (`Bus::advance`: timers, blanks, DMA, the dot clock's divisions) | 24% |
| — sound (`Spu::tick`, making samples) | 8% |
| — drawing (`Gpu::pixel`, `triangle`) | 9% |
| — the CD drive | 3% |
| The recompiler's own work | 24% |
| — finding the next block (`link`, a hash lookup) | 7% |
| — cache checks (`check`, a call per line) | 7% |
| — calls for interpreted instructions, settling | 8% |
| Interpreted instructions (fetch, decode, run) | 15% |
| Compiled code itself | 11% |
| Reading the disc | 3% |

So, in order of what they'd save:
1. **Catching the devices up when something happens, not every 64
   cycles.** Each device says how far off its next event is (a timer
   reaching its target, a blank's edge, a sector, a DMA finishing), and
   the machine runs to the nearest. Interrupts then land on their cycle,
   not up to a batch late, so it's more accurate as well as faster.
2. **Compiling the BIOS ROM.** Of the 6.5M instructions interpreted,
   5.1M are the BIOS's own code, run uncached from ROM. ROM can't change,
   so its blocks need no cache checks, only an uncached fetch's cost per
   instruction. The other 1.4M are blocks starting in a delay slot.
3. **Cache checks inline and blocks jumping straight to each other**:
   a compare of the line's tag and valid bits in the block, and each exit
   remembering the block it last went to.
4. Then GTE, multiply and divide in compiled code; drawing waits for the
   hardware renderer (step 7).

**Devices run to their next event.** The machine pays the devices what
the CPU owes them when one of them could next do something the CPU
would see, and stops there to work out the one after: a timer's
interrupt (from its count, target and source), a blank's edge, a DMA
transfer's end or a GPU list's next node, an answer or sector from the
CD drive, a pad's or card's byte, the SPU's next sample when its
interrupt is armed. A write to a device's registers works it out again;
a read catches the devices up first. A wait inside an instruction short
of the next event (most are the write queue's, a few cycles) is paid
with the instruction's cycles. So each interrupt comes up at the end of
the instruction it happens in.

What changed with it:
- The timers' "Counter reset AFTER reaching target" now passes; the
  64-cycle batches made it fail.
- The CD drive's first sector after a seek counted the time of the seek
  too, by up to a batch: its time now starts when the seek ends. The
  same pictures come out whether waits are paid at once or with the
  instruction (80 checked, five games), which is how this one showed.
- While DMA has the bus, the write queue doesn't drain (`hold_bus`).
  `dma/chain-looping` gives 25,664 against hardware's 25,632; it was
  24,048 once the queue drained during the waits.
- A BIOS call taken again after an interrupt prints its character once.
- The recompiler takes the machine's waits into its countdown, and gives
  them back when the next instruction is interpreted, so it stays
  identical (`mips_lockstep`, 20,000 programs; eight games, 1,800
  frames).

1,500 frames, desktop:

| Game | Recompiler before | Recompiler now | Interpreter now |
|---|---|---|---|
| Spyro | 4.6 s | 3.5 s | 5.9 s |
| 007 | 4.9 s | 3.9 s | 6.3 s |
| Crash | 5.1 s | 3.8 s | 6.0 s |

The interpreter took 7.2–7.5 s before. The first version was slower
than the batches (5.4 s for Spyro): every wait for the write queue or a
DMA transfer, 17 million in those frames, ran the devices and worked
out the next event. Paying the short ones with the instruction fixed it.

**The BIOS ROM compiled (2026-12-19).** Code in the BIOS ROM through
KSEG1 is fetched uncached, and ROM can't change, so its blocks check
nothing. Each instruction fetches as `Bus::read` does: it waits for the
write queue to empty, then pays the ROM's read time, which the bus gives
again after every call into it (a write to the memory-control register
changes it). While DMA has the bus, or for a load or store the bus must
do itself, the interpreter runs the instruction, fetch and all. A third
of the random programs now run from a ROM in the test bus, with a
register that sets its read time; a machine whose ROM is replaced
forgets its blocks (`Jit::clear`). Instructions still interpreted, in
1,800 frames: Spyro 16,026, where 1,500 frames had 6.5 million. All the
checks above are the same.

Speed, recompiler, 1,500 frames, the best of four: Spyro 3.2 s (3.5
before), 007 3.65 (3.9), Crash 3.55 (3.8), about 7% faster. That's
about what the 6.5 million interpreted instructions cost: each BIOS
instruction waits for the ROM, so it runs few of them for its time.

**ARM64 (2026-12-19).** The same IR lowered for ARM64
(`crates/jit/src/aarch64.rs`): the state in x19, the context in x20,
w9 to w13 scratch, calls through x16, x18 left alone for Apple and
Windows. On the Retroid, built with cargo-ndk and run over adb: 20,000
random programs and eight games for 1,800 frames each in lockstep, all
the same, with the same counts as on the desktop. CI's Linux and macOS
ARM64 runners now run the random programs on it too.

The Retroid, cores 4 to 7, 3,600 frames from power-on, `headless`:

| Game | Interpreter | Recompiler | |
|---|---|---|---|
| 007 The World Is Not Enough | 154 fps | 286 fps | 1.86× |
| Spyro the Dragon | 130 fps | 164 fps | 1.26× |
| Armored Core (USA v1.1) | 146 fps | 228 fps | 1.56× |

The interpreter is faster than where this step started (007 140, Spyro
113) for device events. These are the whole machine's speeds: Spyro
draws more, which the recompiler doesn't touch. Against the budget of
5 ms a frame, 007 takes 3.5 ms and Armored Core 4.4, but Spyro 6.1.
**Profile and power on the Retroid (2026-12-19).** simpleperf on the
same runs, by part of the machine (compiled code is the samples outside
the binary, which the function list spreads too thin to show):

| Share of time | Spyro, recompiler | Spyro, interpreter | 007, recompiler | 007, interpreter |
|---|---|---|---|---|
| Compiled code | 10% | | 16% | |
| Between blocks: `link`, `check`, `must_stop`, `settle` | 24% | | 29% | |
| Instructions blocks hand the interpreter (`step`) | 26% | | 15% | |
| Interpreter, with its bus accesses | | 56% | | 63% |
| Bus, timers, DMA, scheduling | 10% | 21% | 11% | 22% |
| GPU | 24% | 19% | 17% | 10% |
| SPU, MDEC, CD-ROM, CHD | 5% | 4% | 10% | 6% |

The GPU's time is the same in both (5.4 s of Spyro's run, 2.2 s of
007's), as it should be. The CPU with the bus: 007 2.4 times as fast
(8.3 s against 19.8), Spyro 1.4 (15.5 s against 21.4). Spyro is a 3D
game, and blocks hand the interpreter its GTE, multiply and divide one
instruction at a time; the interpreter fetches each again through the
cache, so `Cpu::step` and `fetch` alone take 16% of its run. And going
from block to block costs a quarter of the time on the Retroid, twice
its share on the desktop. `Gpu::display`, the picture converted for the
screen every frame, takes 6 to 10%.

Power in the app, Rayman from Reset, 3 minutes each, the battery's
current read on the device every second, over wireless adb so the cable
didn't charge it, brightness fixed: recompiler 1.77 W, interpreter
2.07 W, recompiler again 1.76 W. The Retroid takes 1.16 W on its home
screen, so the recompiler's emulation takes a third less power above
that (0.60 W against 0.91), and the whole device lasts about 17% longer.
Rayman is a 2D game; a 3D one should save more.

So the order for the rest of the step: going between blocks inline
(the cache check, the jump to the next block, the countdown's checks
without a call), then GTE, multiply and divide compiled. `display`
converting only a new picture is a small separate win.

**Going between blocks inline (2026-12-19).** Each line's cache check is
now compiled into the block: whether the cache is on (kept in the
context, set again after every call into the bus), the line's tag, its
valid bits and its words, read straight from the bus's lines, which are
`#[repr(C)]` with the layout the recompiler checks at compile time. And
each block keeps a cell of where it last went on to, with the PC and
load delay it went on at and a count of blocks gone; while all three
match, it jumps there without a call, and else asks `link`, which fills
the cell in. Removing a block, or all of them, changes the count, so no
cell leads to code that's gone. Lockstep against the interpreter: the
same on all eight games for 1,800 frames, on the desktop and the
Retroid, with the same counts on both; 20,000 random programs; the
ps1-tests.

| Retroid, 3,600 frames | Before | Inline | |
|---|---|---|---|
| 007 The World Is Not Enough | 286 fps | 326 fps | +14% |
| Spyro the Dragon | 164 fps | 175 fps | +7% |
| Armored Core (USA v1.1) | 228 fps | 252 fps | +11% |

On the desktop Spyro went from 361 to 398 fps. Compiled code is now 17%
of Spyro's run and 30% of 007's, `link` and `check` have left the
profile, and `must_stop` and `settle` take 12% of Spyro's and 7% of
007's: they run after every instruction a block hands the interpreter,
and when the countdown runs out. Spyro's gain is smallest because most
of its time between blocks was those, for its GTE, multiply and divide.
Compiling those is the larger win, and takes most of the calls with it.

**Less for the interpreter (2026-12-19).** Counting what blocks hand the
interpreter, by kind, over Spyro's and 007's first 1,500 frames, put the
last paragraph right: GTE, multiply and divide were under a tenth of it.
Loads of RAM made while stores were still in the write queue were most
(14 million in Spyro, 12 million in 007): blocks went to the interpreter
just to wait. Then reads and writes of I/O registers (3 and 5 million),
ADD, ADDI and SUB, which trap on overflow (5.4 and 2.4 million), loads
while DMA has the bus, stores into a full queue, and multiply, divide,
MFHI and MFLO (1.5 million each). The first 1,500 frames are mostly the
BIOS and the games' intros, so the GTE shows little there.

Now blocks wait for the write queue themselves, loads for it to empty
and stores for room in it: the wait costs only time, unless it reaches
where the machine is next caught up (the countdown's end), when the bus
would run the devices in the middle of the instruction, so the
interpreter still does. ADD, ADDI and SUB are compiled, going to the
interpreter only when they overflow, before anything changes. Multiply,
divide, MFHI and MFLO call small helpers that run the interpreter's own
(`Cpu::multiply_divide`) at the time the instruction starts, without its
fetch or the checks for stopping. What's left for the interpreter is
I/O registers, loads during DMA, stores through KSEG1, and the
instructions after a cache miss, which it fetches. Three planted
off-by-ones (the load's wait, the store's, a multiply's start) each made
the random programs fail.

| 3,600 frames on the Retroid | Before | Now | |
|---|---|---|---|
| 007 The World Is Not Enough | 326 fps | 383 fps | +17% |
| Spyro the Dragon | 175 fps | 225 fps | +29% |
| Armored Core (USA v1.1) | 252 fps | 326 fps | +29% |

On the desktop (1,500 frames): Spyro 398 to 506 fps, 007 369 to 422,
Armored Core 354 to 438. Lockstep the same on all eight games for 1,800
frames on both machines, 20,000 random programs, and the ps1-tests.

**The picture, and the cache turned off (2026-12-19).** Profiled again on
the Retroid, `Gpu::display` was the largest function left: 8.7% of
Spyro's run and 12.8% of 007's. It converted VRAM a pixel at a time,
through a bounds-checked `set_pixel`. Now it goes a line at a time, each
VRAM row a whole array, so wrapping past its end needs no other check; a
test checks it against the old one, kept beside it, on random VRAM in
all 128 display modes and areas that wrap. Instructions blocks hand the
interpreter, with stopping after them, were 22% of Spyro's run and 9% of
007's.

| 3,600 frames on the Retroid | Before | Now |
|---|---|---|
| 007 The World Is Not Enough | 383 fps | 409 fps |
| Spyro the Dragon | 225 fps | 237 fps |
| Armored Core (USA v1.1) | 326 fps | 343 fps |

On the desktop: Spyro 506 to 583 fps, 007 422 to 477, Armored Core 438
to 477.

And a gap closed: blocks check the cache a line at a time, so an
instruction the interpreter ran for a block that turned the cache off or
on (a write to the cache control) left the rest of its line running as
if it hadn't. Such a block now stops after it. The random programs'
bus has a register for it now, and without the fix the 372nd program
failed.

**Around the interpreter (2026-12-19).** The interpreter fetched again,
through the cache, each instruction a block handed it: 6.5% of Spyro's
run on the Retroid. In RAM a block only runs into a line it has checked
the cache holds, and only stopping changes the cache, so the fetch was
always a free hit of the word the block already had. Blocks now give it
the word (`Cpu::step_cached`); ROM code, fetched at a cost, and misses,
which fill the cache, still fetch. Retroid: 007 409 to 422 fps, Spyro
237 to 247, Armored Core 343 to 352.

What's left around the interpreter (Spyro: 19%, with `interpret`,
`must_stop`, `settle` and `execute`) is mostly I/O reads, and counting
them by address shows nearly all are loops waiting on hardware: GPU
status until its line bit flips (PsyQ's VSync, at the same address in
Spyro and 007), DMA channel 2's control until a transfer ends, the
controller port's status until a byte arrives, and timer 1. A read's
cost is paying the machine and catching the devices up first, which is
what keeps it exact, so a cheaper path for I/O reads would gain little.
Skipping the waits would: a block that only polls (ALU work on the
value, no stores, the same result each time round) could jump ahead by
whole turns of the loop to just before the value can next change. That
needs each register to say how long its value surely stays: GPU status
bit 31 changes only at a line's edge and DMA's busy bit at a transfer's
end, both events already, but GPU status's ready bits follow the GPU's
drawing time, which isn't. The waits are the games' idle time, so
skipping them saves power at 60 fps as much as it raises the fps here.

**Waiting loops skipped (2026-12-19).** A block that goes back to its
own start and only loads and computes (no stores, coprocessors,
multiply or divide) is a waiting loop. At the end of each turn it
compares: the registers it left with the last turn's, and whether the
turn came straight after the last with nothing else run between. Once
two such turns in a row took the same time, the next ones would too, as
long as each load reads what it just did. The bus answers how long that
holds (`JitBus::steady`): for RAM and the scratchpad, interrupt status
and mask, the DMA registers and the controller port's status, until the
next event, since only events and the CPU's own stores change them; for
GPU status, until the GPU's drawing time ends its busy or ready bits
(`Gpu::status_after`), with bit 31 changing at a line's edge, an event.
Other registers (timers, the CD-ROM, sound, GPUREAD) aren't skipped:
they change with time or a read changes them. The turns that fit
before the first of those, and before the next event, pass as time
alone; nothing happens in them but the time. Never while a DMA transfer
is under way, since loads wait for it. Running the CPU outside the
recompiler, or loading a state, forgets the last turns.

Checked as before: the nine games against the interpreter for 1,800
frames on the desktop and eight on the Retroid, the same with 1.2 to
8.9 million turns skipped in each; 20,000 random programs, whose bus
has a register now that changes only at its catch-ups, as GPU and
controller status do; and a test of loops waiting on it from RAM and
ROM. Planted errors fail them: ignoring a change in the value read,
skipping before two turns agree, and skipping past the event. A test
checks GPU status ahead against the drawing time really passing, and
catches being a cycle late.

| 3,600 frames on the Retroid | Before | Now |
|---|---|---|
| 007 The World Is Not Enough | 422 fps | 427 fps |
| Spyro the Dragon | 247 fps | 250 fps |
| Armored Core (USA v1.1) | 352 fps | 389 fps |

On the desktop, best of three runs of 1,500 frames: 007 507 to 527 fps,
Spyro 620 to 666, Armored Core 523 to 545. Spyro and 007 gain little:
of their waits, the one on DMA channel 2 runs beside a GPU linked-list
transfer, which isn't skipped, and Spyro's reads of timer 1 change with
time. Skipping beside a linked list would need the list's progress, and
the CPU's turns between its nodes, worked out ahead.

**The GTE measured in play (2026-12-19).** The recompiler hands GTE
instructions to the interpreter. Timed there with the CPU's time-stamp
counter, over 3,600 frames from the BIOS on (commands, register moves,
and LWC2/SWC2 together, as a share of all the time):

| Game | GTE instructions | Their time | Inside the commands |
|---|---|---|---|
| Crash Bandicoot | 26 million | 6.1% | 1.4% |
| Spyro the Dragon | 31 million | 5.6% | 1.1% |
| Ape Escape | 13 million | 3.3% | 0.3% |
| Gran Turismo (its intro and menus) | 21 million | 2.8% | 0.0% |
| Driver 2, Tenchu, Final Fantasy VII | 0.4 to 2.9 million | under 1% | 0.0% |

Compiled, the commands would still do their arithmetic, so at most about
5% would come back, in the busiest 3D game. Not worth a second code path
for both CPUs yet. The rest of what's handed over (about half of all
the time, cache misses included) is mostly the hardware behind it: loads and stores
to I/O (drawing behind writes to the GPU, the CD-ROM, sound) and cache
misses that run the events due. That's for the hardware renderer and
the parts themselves, not the recompiler.

**Guest registers in host registers (2026-12-20).** Each block keeps the
slots it reads at least twice in host registers (`ir::cached`, shared by
both lowerings): ten on x86-64 (rsi, rdi, rbp, r8 to r11, r13 to r15),
seventeen on ARM64 (x21 to x28, x2 to x8, x14, x15). They're loaded where
the block's body starts and again after every call, and every write goes
to memory as well as the register. So memory is always right, and
nothing else changes: leaving, going on to the next block and the
interpreter all read `Cpu` as before. The countdown is one of them. It
was a load, a subtraction and a store in the context for every
instruction, each waiting on the last one's store; in a register the
chain is one subtraction per instruction (still stored, for the calls).
Every block's entry saves the callee-saved registers it may use, since
blocks go on in each other's frame. A test checks what the allocator
takes; leaving out the reload after a call fails the first random
program.

Checked as before: 20,000 random programs on both machines, and nine
games for 1,800 frames in lockstep on the desktop and eight on the
Retroid, all the same.

| 3,600 frames on the Retroid | Before | Now |
|---|---|---|
| 007 The World Is Not Enough | 418 fps | 443 fps |
| Spyro the Dragon | 249 fps | 250 fps |
| Armored Core (USA v1.1) | 381 fps | 400 fps |

On the desktop it's within the runs' noise (Spyro 622 to 621 fps, best
of three): there an instruction reads memory as fast as a register, and
the compiled code was already a small share of the time. Spyro gains
least on the Retroid for the same reason: its time is the GPU and the
instructions handed to the interpreter. Keeping registers across blocks,
and writing them to memory only when leaving, would save the loads at
each block's start and the stores, but every way out of a block would
then have to write them back, so that waits for a profile showing it's
worth it.


**Done when:** the table at the top is answered.

### 7. Hardware renderer
How (decided 2026-12-19): **the software GPU stays the machine**, and the
hardware renderer draws the same things again, on the GPU, for the
picture.
- The software GPU's VRAM is still what the CPU, DMA, save states and
  rewind see, and its drawing time is still the timing. With the hardware
  renderer on, it also records what it draws: each triangle as it
  rasterizes it (vertices with the offset applied, colors, texture
  coordinates, and the state that colors it), each rectangle and line,
  and for fills, uploads and copies the pixels they left.
- The renderer (`systems/psx/src/hw.rs`, wgpu from `tessera-gpu`) replays
  that list each frame into its own VRAM, a texture at N×, and takes the
  picture from there, handed to `GamePass` as a texture.
- Nothing is read back from the GPU, which stalls (mobile GPUs worst). A
  game reading VRAM reads the software copy; save states, rewind and
  determinism don't depend on the GPU. A state load, a reset or turning
  the renderer on fills its VRAM from the software one. What an upload
  puts in is at 1× (pixels repeated); copies keep the detail.
- It costs the CPU what it does now (games run at 400 fps on the Retroid
  with the software renderer); what it adds is the resolution, and later
  PGXP and true color.
- The system's own setting picks software or 1× to 9×. The app asks the
  system for its list (`System::hardware_video`) and the loader for the
  system's renderer, so neither the core nor the app knows about the PS1.

- [x] The list recorded by the software GPU (`draws.rs`)
- [x] Replayed at 1×: fills, uploads and copies; triangles and rectangles
  flat, shaded and textured (4-, 8- and 15-bit, CLUTs, texture windows);
  semi-transparency, the mask bit, dithering; lines; 480i (`hw.rs`)
- [x] A headless check: the GPU's VRAM against the software one, on the GPU
  tests and game frames (`psx_hw_check`)
- [x] In the app: the `resolution` setting, and `GamePass` drawing from the
  renderer's texture; 24-bit movies drawn by its display pass
- [x] 2× to 4×, each sub-pixel sampled at its own corner; the `dithering`
  setting: as the console (by the PS1's pixel), fine (by the picture's), or
  off with 8-bit colors (true color)
- [x] Optional: PGXP, which steadies the PS1's wobbly polygons (the `pgxp`
  setting, off by default; see below)

**Done when:** it matches the software renderer closely at 1x on the GPU tests,
and the 20 games look right at 4x.

### First results (2026-12-19)

At 1×, VRAM after every 100th frame matches the software GPU's halfword for
halfword: in 16 of the 17 ps1-tests GPU programs (checked again 2026-12-20,
every 5th frame over 300, at 1×, 2× and 4×), and in 9 games over 1,500 to
1,800 frames (Spyro, Crash, Tenchu, Final Fantasy VII, Gran Turismo, Driver
2, Castlevania, Ape Escape, Rayman). gp0-e1's darker triangle went with the
later GPU fixes. The one that differs, clut-cache, does so by design: the
software GPU keeps the PS1's stale CLUT cache, and the renderer reads the
CLUT as it is, as hardware renderers elsewhere do.

Getting there took one fix: a color is kept as c/31 in 8 bits, and blending
B/2 + F/2 leaves halves, so it's read back as `floor(c * 31 + 0.25)`, which
cuts the half off as the PS1 does (rounding had made some a step brighter).

In the app, 4× runs at full speed on the desktop (GTX 1070) and on the
Retroid: Tenchu at 59.3 fps, 9.2 ms a frame. Loading a state starts the
renderer over from the state's VRAM.

Above 1× (2026-12-19): sub-pixels were first sampled around each native
pixel's middle, while rectangles took their texel from the native pixel
they're in; a rectangle then lost its first sub-column and drew one past
its right edge from the texel beyond, which showed as seams between Crash's
sky tiles at 2×. Each sub-pixel is now sampled at its corner, as the PS1
samples a pixel, so the corner one of each native pixel gets exactly the
PS1's value: with dithering as the console, the 4× VRAM read there matches
the software GPU's in all 9 games over 1,800 frames, which checks every
scale as 1× was checked.

That check reads only the corners, so it can't see what's between them:
Rayman's sprites had lines along their bottom and right edges at 4× (under
the counters, beside the blue balls), seen on the Retroid. Between native
pixels a texture coordinate goes on toward the next pixel's, and at a
sprite's last pixel that's a texel the PS1 never samples there: a flipped
sprite's last pixel samples u0 + 1, and its sub-pixels went on to u0, the
texel beside the sprite in the page. A triangle's texture coordinates now
stay within what its native pixels can sample: its corners' range, and the
values at the corners of its box less the right and bottom edges (which
the PS1 never draws). Rayman's demo (from frame 12,000, with no input) is
the frame to look at.

Up to 9× (2026-12-20): the setting goes on to 9×, the key steps named by
the screen most games' 240 lines fill: 3× (720p), 5× (1080p), 6× (1440p),
9× (4K). A GPU whose largest texture can't hold
VRAM at the scale asked (1024 × 9 = 9,216 wide) draws at the largest that
fits. 5×, 6× and 9× match the software GPU's VRAM at the corners in
Tenchu over 1,800 frames, and 9× in Crash and Rayman; the desktop runs 9×
at three times full speed. The Retroid's screen is 1080p, but its GPU
holds 5× just short of full speed (98% on Judge Dredd's menu, against
100% with no late frames at 4×), so 4× stays its best. At 9× there
(Armored Core, 2026-12-20) the game still runs at full speed, with no
gaps in the sound, but only about 18 pictures a second reach the screen
(35 ms a frame): the app runs the frames it's behind on between them. The
counter's Speed line says "100%" then, since it counts frames emulated,
not pictures shown.

Lines through the BIOS intros (2026-12-20): both BIOSes draw their intros
in 480i, where the GPU leaves out the field the TV shows, so the two
fields in VRAM are a frame apart, and showing both at once drew lines
through everything that moved or faded: OpenBIOS's turning diamond, the
Sony BIOS's fade between its screens. A TV shows one field at a time.
The picture (`Gpu::display`, and the same in `hw.rs`'s display pass) now
fills in the older field's lines from the newer lines above and below
wherever those changed since the last frame, and keeps both where nothing
moved, at full detail: a motion-adaptive deinterlacer, in the picture only
(VRAM is as the console leaves it; a movie uploaded to the screen has no
older field and is left alone). Finding the newer field showed a second
problem: `run_frame` ran a frame's length of cycles from wherever the last
one stopped, which drifted from vblank, so OpenBIOS had already begun the
next picture (cleared half the screen) when it was taken. A frame now
ends at vblank. The two renderers' pictures match pixel for pixel at 1×
through both BIOS intros, which `psx_hw_check` now also counts.

### PGXP (2026-12-20)

The GTE works out where a corner goes with more precision than it keeps:
SXY is whole pixels, so 3D shakes as it moves and polygons part at their
seams. With the `pgxp` setting on (and a GPU resolution), the GTE also
keeps where each corner it projects lands in 1/65536 of a pixel, from the
same sums (and only near the whole pixel it gave the game). That has to
get to the GPU beside the game's own word:

- `SWC2` stores it in a shadow of RAM (`MipsBus::store_cop2`, which the
  recompiler reaches too), and DMA hands it to the GPU with a word read
  from there that's still the one stored.
- Games that take corners through the CPU's registers (`MFC2`) and store
  them themselves are found by the word: a table of the corners projected
  in the last 8 frames. With 2 frames, Spyro's demo found half its
  triangles' corners: it projects some scenery only every few frames. With
  8, nearly all, the same as with no limit.

The GPU records the finer corners with a triangle (`FineCorners`), and the
renderer fits its planes to them. Texture coordinates stay within those
the console samples at the whole corners: Crash Bandicoot's logo is
polygons side by side whose right edges the console never draws, and the
finer edge reached past them, a dark line through the logo, until it
used the same limits as the whole-pixel triangles.

Nothing of it is the machine's: save states leave it out, the software
renderer draws as the console, and the game runs the same. The hardware
VRAM differs from the software one where there's 3D, by design.

Triangles drawn at finer corners in `psx_hw_check` (3,000 frames into the
demos): Crash Bandicoot all but 20 of 881,684, Spyro 99% (998,342 of
1,006,855), Ape Escape 88% (168,297 of 191,440). Rayman's pictures are
byte for byte the same with it on. On the Retroid, Spyro's demo at 4×
with it on runs at full speed.

Then the rest (2026-12-20):

- **Textures in perspective.** The GTE keeps each corner's depth with its
  position, and where a textured triangle has all three the renderer
  fits planes for 1/z and for u/z and v/z (in doubles, stored as floats)
  and divides at each pixel, instead of the console's straight-line
  texture across the screen. The texel is still clamped to those the
  console would sample. Colors stay straight-line, as the console's.
  Crash Bandicoot's demo draws all but 16 of its 148,744 textured
  triangles this way, Spyro 92% (338,344 of 366,055), Ape Escape 60%.
- **The table of recent corners** grew from 2^13 slots to 2^16 (1.3 MB,
  only with PGXP on). With 2^13, a third of Spyro's textured triangles
  had lost a corner to another landing in the same slot, and drew without
  perspective; 2^18 would gain only 3% more. Most of the 8% left are
  corners the GTE gave no finer position (behind the camera, or with the
  quotient saturated).
- **Ape Escape's** missing corners were put down here to the CPU's own
  sums. Most were lost on their way back into the GTE instead: see "PGXP
  in Ape Escape" below.
- **Lines.** A line with an end the GTE projected is drawn as the band a
  pixel across that its pixels fill, between its finer ends, with its
  ends' colors. Vib-Ribbon draws 426,688 such lines in its first 3,000
  frames; its picture at 4× is the console's shapes with finer steps.
- **Rectangles keep whole pixels,** as in other emulators. No game tried
  stores a sprite's corner with `SWC2`; found by its word among the GTE's
  recent corners instead, Crash's title letters moved where they belong,
  but a 2D tile matched by chance would move a fraction of a pixel and
  open a seam at higher resolutions.

With PGXP off the GPU renderer's VRAM is still the software one's, halfword
for halfword (Crash and Vib-Ribbon, 3,000 frames at 1×). On the Retroid at
4×, Spyro in play keeps full speed with PGXP on, about 3% slower than off;
there the screen is redrawn about 41 times a second either way (the game
makes 30 new pictures a second).

**macOS (2026-12-21).** Without Vulkan, Slint made its own Metal device
with wgpu's default limits, which allow no storage buffers in fragment
shaders: the renderer's build panicked on its thread and games drew in
software, silently. The app now makes the Metal device itself, asking for
what the GPU supports as the Vulkan one does (`tessera_gpu::native_device`),
and a renderer a GPU can't make is logged and left out instead. On an M5 Pro
(Metal), Spyro's VRAM and picture match the software GPU for 1,500 frames
at 1×, and 4× draws it sharp. The recompiler on macOS ARM64: 20,000 random
programs and nine games for 1,800 frames in lockstep, all the same.

**PGXP in Spyro (2026-12-21).** In play, Spyro the Dragon's
walls swelled and jumped and gaps opened between polygons. The console has
no picture to compare with here: the game's data only has to look right on
whole pixels with flat textures, and finer corners show what those hid.
What was found, and what the renderer does about it (`hw.rs`):

- **Corners through the CPU.** Spyro builds its draw lists from registers
  and the scratchpad. A corner is now followed through `MFC2`, `LW` and
  `SW`, by register and then by word.
- **Neighbors agree** (`settle`). A triangle with fewer than two followed
  corners is finer only beside one that has them, so 2D stays put (the
  memory card screen's "LOAD" shifted) and clipped fans don't part (the
  portals' skies).
- **Split edges** (`settle`). Where one side of an edge has a corner
  partway along and the other doesn't, the gap is filled with a sliver
  from the edge's own triangle: 10 to 20% more triangles.
- **Scales** (`level_depths`). The nearest corners are projected 4 or 16
  times finer, so their depths don't compare with their neighbors'. The
  scale is found from the neighbors and taken out.
- **The swelling itself** (`Bus::nudged`). The game swaps a distant patch
  of wall or ground for a detailed one at a depth of 2048. With flat
  textures the two don't line up, so it hides the swap: it projects the
  detailed patch's middle corner, then slides it toward where the coarse
  one's flat texture has that point, all the way at the swap and less as
  it nears (`0x80027B24`, and `0x80028DE0` for the nearest patches). In
  perspective there's nothing to hide, and the slide, 5 pixels in the
  middle distance and up to 40 by the camera, swelled every patch's
  texture. A corner in the scratchpad that's stored back a few pixels away
  now stays where the GTE projected it. Only with textures in perspective,
  as the slide is right for flat ones, and only in the scratchpad, as a 2D
  corner written over a 3D one in RAM's polygon lists would be taken for
  it. A jewel on the first level's wall hopped 3 to 4 pixels at the swap
  and goes through it without a step now. What's left is the game's own:
  the coarse patch's texture is a blurrier picture than the detailed one's.
- **Tiles by their edges** (`texel_edges`). Coordinates are bytes, so a
  tile of 32 texels is given as 0 to 31 and drawn stretched by 1/31. One
  coarse tile and the four that replace it stretched differently, up to a
  pixel at 1×, six at 6×. In perspective, a tile now runs from edge to edge.
- **Tears in the ground** had two causes. A triangle with no area at its
  whole corners was left out before the renderer saw it, where at its
  finer ones it's up to a pixel across (`Gpu::triangle`). And Spyro keeps
  its distant corners shifted up five bits with flags below, where they
  were lost and found again by their word alone: of two on one pixel, a
  triangle could get the wrong one's place, and a wedge opened
  (`Bus::packed`).
- **Corners still without a depth** get one from their neighbors
  (`fill_depths`).

Still open:

- **A few gaps.** Counted as pixels of the game's background color in
  finished pictures at 4×, over four recordings and five places walked in
  four directions, gaps fell from 11,857 pixels to 2,384 with the two
  fixes above, some of them texels of that color. Some of the rest are
  patches the game drops itself, by their whole pixels: ones that wind the
  wrong way there, and ones a pixel off the left edge. Winding them by the
  finer corners (`NCLIP`, as DuckStation's PGXP culling) closed another
  220, but the game would run differently with PGXP on, so it's left out.

On the Retroid Pocket 5, Spyro standing in the first level still runs at
full speed in the app with all of this (58.6 fps, redrawn 39 times a
second). Timed over two recordings of play at 4×, a frame of the machine
takes 11.1 ms on average, 1.5 more than with PGXP off, and preparing a
picture 3.0 ms of the processor. The frame took 13.2 while the recompiler
left word loads and stores to the interpreter with PGXP on: it compiles
them now, and tells the bus of each (`JitBus::word_loaded`,
`word_stored`), checked in lockstep like the rest. Nearly every word
stored is no corner, and looking each up in the table of recent ones
missed the cache; a filter of 16 KB answers first (`Bus::held_slots`).

**PGXP in Ape Escape (2026-12-21).** Thin lines ran through the whole
game: cliffs, trunks, grass, curtains.

- **Corners back into the GTE.** The game projects its corners, keeps
  them in RAM and the scratchpad, loads them into the GTE again for
  `NCLIP`, and stores its polygons from there. The finer corner was lost
  on that way back, so a triangle had some corners finer and some not.
  `MTC2` and `LWC2` carry it now (`MipsBus::set_cop2_data_from`,
  `load_cop2`).
- **The slide rule misfired.** `Bus::nudged`, made for Spyro, also took
  the next corner written over the last for a slide. The address must now
  be one a corner was loaded from since the last word stored
  (`corners_from`). It fires at Spyro's two slides, and no longer here.
- **Tiles the CPU splits.** The nearest tiles are cut in four with sums,
  so their middle corners are never projected, and they lie beside whole
  tiles whose edges don't have that corner. `settle` now joins such a
  tile to the finer corners it touches, splits the sure edge beside it
  (`split_edges`), and draws its texture flat, as guessed depths warped it.

Of 152,842 triangles in 500 frames of the opening, 147,032 are finer. In
the first level the lines are gone, on the PC and on the Retroid. It costs
about a tenth more time a frame there on the PC, checking tool and all.

Still open: a faint crease in the nearest grass, where two split tiles
round the corner they share a pixel apart. Drawing both at one place
didn't close it and opened lines in the curtains, so it's left out.

`psx_hw_check` can start from a save state (`PSX_STATE`), hold buttons
(`PSX_PAD`), tap Cross and Start by turns between two frames to get
through menus (`PSX_TAP`), or play back a recording made in the app (`PSX_REC`), list the
triangles drawn flat (`PSX_DUMP`) or over a pixel (`PSX_AT`), and leave
perspective out (`PSX_AFFINE`). With PGXP off, Spyro's VRAM is still the
software GPU's for 2,700 frames.

### 8. Compatibility
- [x] The list grown from 20 to 50 games, NTSC and PAL (2026-12-19): 52
  more discs, all run headless by `psx_sweep` for 90 seconds each, on
  their region's BIOS, with Start and Cross pressed every two seconds
  after the logos. 50 get to their menus, demos or play: Ace Combat 3,
  Breath of Fire III, Bushido Blade, Chrono Cross, Colin McRae Rally,
  Crash Bandicoot 2 and 3, Crash Team Racing, Croc, Driver, Einhänder,
  Final Fantasy Tactics and VIII, Gran Turismo 2, Jet Moto, Jumping
  Flash!, Legacy of Kain: Soul Reaver, The Legend of Dragoon, Medal of
  Honor, MediEvil, Mega Man Legends, Metal Gear Solid (Europe), Metal
  Slug X, Need for Speed III, Oddworld: Abe's Oddysee (Europe),
  Pandemonium!, PaRappa the Rapper, Parasite Eve, Ridge Racer, R4,
  Resident Evil 1 to 3, Silent Hill, Soul Blade (Europe), Spyro 2
  (Europe) and 3, Strider 2, Suikoden II, Syphon Filter (Europe), Tekken
  3, Tony Hawk's Pro Skater 2, Twisted Metal 2, Vagrant Story, Valkyrie
  Profile, Vib-Ribbon (Europe), Wild Arms, Wip3out (Europe), WipEout and
  Xenogears. Those that stop at a memory card prompt (Final Fantasy VIII,
  Resident Evil 2 and 3, Suikoden II) do so as on a console with a blank
  card. The sweep prints, for each disc, the pictures it showed, the
  different screens in its last third (1 is stuck) and where the CPU
  ended; `TESSERA_CD_TRACE` in `psx_picture` prints the CD-ROM's
  commands, for finding out what a stuck game waits for. Found on the
  way:
  - WipEout stopped on its notice once Start skipped the intro: its
    serial library reads back the link port's baud (SIO1, 1F80105Eh) and
    divides by it, and the port read 0 (the compiler's divide-by-zero
    `break`). The port now keeps its mode, control and baud with nothing
    plugged in, and says it's ready to send
  - The other two are LibCrypt discs, below: Dino Crisis (Europe) loops
    on a checksum, and Final Fantasy IX (Europe) stays black. Both ask
    for the head's position (GetlocP) sector by sector before stopping
- [x] LibCrypt-protected PAL games (2026-12-20). Their discs have damaged
  subchannel Q (where the head is) at a few dozen sectors, which images
  don't keep; a `.sbi` file lists them. The drive can't read a damaged
  Q, so GetlocP goes on giving the last position it could: what the
  games test. A `.sbi` is found beside the disc named as it
  (`Dino Crisis (Europe).sbi`, as DuckStation finds them) or as redump
  names them (`SLES_022.07.sbi`, so each of a set's discs finds its
  own), not inside a `.7z`. Dino Crisis (Europe) now plays past its check
  into the game, and Final Fantasy IX (Europe, discs 1 and 2 tried) gets
  to its memory card menu instead of staying black. Spyro 2 (Europe)
  checks at the start and Wip3out (Europe) once past its menus, and each
  plays the same either way as far as tried (Spyro's demo, 4,000 frames;
  a Wip3out race, 7,500), so what a copy loses comes later. With their
  `.sbi`, all 16 marks each reads (minute 3, of the 32 listed; the other
  16 are LibCrypt's spare copy of the key) give the position before, and
  the game reads one more sector at each; without it, none do. Each release
  has its own marks: the Italian FF IX's (SLES-02968) didn't start the
  English one
- [x] A second player (2026-12-20), on a pad in port 2: the pause menu's
  Player 2 gives them a controller (or the keyboard on the
  desktop), as for linked Game Boys. Port 2 has a pad only while someone
  holds one, since games can act differently when they see a second pad;
  it starts as a new pad, analog if the `analog` setting says. No
  recordings while they play, which keep only the first player's
  buttons. Tried in Tekken 3 headless (`Start@2` in `psx_picture`): the
  second player's Start brought "A new challenger enters!!", their
  character select and the fight
- [x] The multitap (SCPH-1070, 2026-12-20): the `multitap` setting puts
  one in port 1, port 2 or both, for up to eight players; each past the
  first gets a controller from the pause menu's Player 2 to Player 8
  ([local multiplayer](../../ROADMAP.md#multiple-users-and-players-parts-1-and-2-in-phase-5)).
  Players go in port 1's slots, then port 2's. A game addresses a slot
  (01h to 04h), or asks with the request byte's bit 0 for all four at
  once next time: 80h and 5Ah, then 8 bytes from each slot, which get
  what the game sent there the time before (DuckStation's `pad.cpp`, as
  psx-spx describes it). An empty slot answers FFh. The SIO's reset
  leaves the multitap alone: Crash Bash resets between reads and saw only
  one player until it did. Its memory card slots past the first are
  empty. Tried in Crash Bash headless (`TESSERA_MULTITAP=1` in
  `psx_picture`): four players each moved their own cursor on the
  character select. With the tap in port 2, the game reads it but offers
  one player, as its manual asks for the tap in port 1. DuckStation
  (2026-12-20, scph5501, four pads on the tap) agrees: Battle Mode's
  "Select number of players" offers 1 to 4 with the tap in port 1, and
  only 1 with it in port 2, where Start on the tap's pads does nothing;
  Tessera's screens are the same

## Risks

| Risk | What we do |
|---|---|
| CD-ROM and DMA timing: where most broken games come from | Follow psx-spx, test with real games from step 3 on, keep a list of failures |
| The JIT and interpreter drift apart | Lockstep mode, in the test suite |
| Executable memory differs on each OS | The spike in step 1, before anything depends on it |
| Semi-transparency and the mask bit don't map directly onto GPU blending | The software renderer is the reference and the fallback |
| A hardware renderer varies between GPUs, which breaks exact determinism | Determinism tests run on the software renderer |

## References

- **Hardware:** [psx-spx](https://psx-spx.consoledev.net)
- **Code we can port from, with credit:**
  [SwanStation](https://github.com/libretro/swanstation) (GPL-3.0, the fork of
  DuckStation from before its license change);
  [Beetle PSX](https://github.com/libretro/beetle-psx-libretro) (its CPU file
  is GPL-2.0 or later; check each file's header);
  [CoffeePSX](https://codeberg.org/jsgroth/CoffeePSX) (Rust, GPL-3.0)
- **Don't port from:** current DuckStation, which is CC-BY-NC-ND
- **Precedent:** CoffeePSX plays some games fully with a plain interpreter and
  a wgpu renderer, which supports decision 4. Its recompiler isn't written yet,
  so the JIT is where Tessera would be on newer ground
