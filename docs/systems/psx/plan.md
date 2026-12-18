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
| 2 | JIT backend: Cranelift or dynasm-rs? | Decide by measuring both on one real code block (step 1). The README assumes Cranelift; [the research](../../research/heavy-systems.md) leans to dynasm-rs. Cranelift is one backend for both CPU types; dynasm-rs means writing x86-64 and ARM64 by hand |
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
  crate is pure Rust, BSD-3-Clause. Not yet: `.cue` tracks of
  `MODE2/2336`, and CHD files that need a parent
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
- [ ] The interpreter and the GTE
- [ ] `tools/fetch-psx-test-roms.sh`, pinned by SHA-256 like the Game Boy's
- [ ] **Spike, the riskiest part, so it comes first:** allocate executable
  memory, then emit, run and patch one block on macOS ARM64, Windows, Linux
  and the Retroid, with both backends. Compare compile time and speed.
  macOS needs `MAP_JIT`, which doesn't appear in `cranelift-jit` 0.138.1's
  own memory code, so expect to supply our own

**Done when:** the [r3000/GTE single-step tests](https://github.com/SingleStepTests/r3000)
(MIT; generated from ares, so a floor, not proof) pass, and decision 2 is made.

### 2. First picture
- [ ] Bus, DMA, timers, interrupts
- [ ] Software rasterizer, checked against the GPU programs in
  [ps1-tests](https://github.com/JaCzekanski/ps1-tests) (MIT)
- [ ] `.exe` loading, for tests and homebrew

**Done when:** OpenBIOS and a real BIOS reach their shell, headless.

### 3. First game
- [ ] CD-ROM, pad, memory card
- [ ] A disc boots through the BIOS

**Done when:** one 3D and one 2D game are playable, silent, and save to the card.

### 4. Sound and video
- [ ] SPU with reverb, XA and CD audio, MDEC

**Done when:** intros play in sync, and music and effects sound right by ear.

### 5. In the app
- [ ] Everything in [adding-a-system.md](../adding-a-system.md): library,
  settings, icons, on-screen gamepad (needs L2/R2 and sticks), RetroArch saves
- [ ] Save states, rewind and the determinism test. A state is about 3.6 MB
  (RAM, VRAM, sound RAM), and today's rewind copies and compares a whole one
  every two frames: measure it on the Retroid, and take them less often if needed
- [ ] Emulation moved off the UI thread, if the Retroid's frame times need it
- [ ] Disc change from the pause menu
- [ ] **Measure the interpreter on the Retroid:** frame time, how it splits
  between the CPU, GPU and sound, and battery draw. The split says how much a
  JIT can save, since it only speeds up the CPU part

**Done when:** games play from the library on desktop and the Retroid.
This is the first version worth releasing, with no JIT and at native resolution.

### 6. JIT
- [ ] Block cache, with invalidation when code memory is written
- [ ] Guest registers kept in host registers; cycles counted per block
- [ ] A lockstep mode that runs the interpreter beside it and stops at the
  first difference
- [ ] A setting to turn it off

**Done when:** the table at the top is answered.

### 7. Hardware renderer
- [ ] Drawing on the GPU with wgpu at 1x to 4x resolution, the picture handed
  to `GamePass` without a copy through the CPU
- [ ] VRAM read back for save states, screenshots and games that read it
- [ ] Optional: PGXP, which steadies the PS1's wobbly polygons

**Done when:** it matches the software renderer closely at 1x on the GPU tests,
and the 20 games look right at 4x.

### 8. Compatibility
- [ ] The list grown from 20 to 50 games, NTSC and PAL
- [ ] LibCrypt-protected PAL games (`.sbi` files), multitap and a second player
  (needs [local multiplayer](../../ROADMAP.md#multiple-users-and-players-parts-1-and-2-in-phase-5))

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
