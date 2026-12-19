# PlayStation test ROMs

Tessera's PlayStation core is checked against the test suites below. They
aren't included with Tessera, and they run on your machine, not in CI:
with many systems, running every system's suites on every pull request
would take too long.

## Running them

```sh
tools/fetch-psx-test-roms.sh
cargo test --release -p tessera-cpu --test r3000 -- --nocapture
TESSERA_PSX_BIOS=path/to/scph5501.bin cargo test --release -p tessera-psx --test ps1_tests -- --nocapture
TESSERA_PSX_BIOS=path/to/bios/folder cargo test --release -p tessera-psx --test bios -- --nocapture
```

The script downloads the suites into `test-roms/psx/` (ignored by git), each
file pinned by version and SHA-256; `TESSERA_PSX_TEST_ROMS` points the test
somewhere else. It needs bash, curl, unzip and `sha256sum` (or `shasum` on
macOS); on Windows, Git Bash has them.

| Suite | From | License |
|---|---|---|
| R3000A single-step tests | [SingleStepTests/r3000](https://github.com/SingleStepTests/r3000), commit 51e2274 | MIT |
| ps1-tests | [JaCzekanski/ps1-tests](https://github.com/JaCzekanski/ps1-tests), release build-158 (built `.exe` files, each with hardware's output) | MIT |

The PlayStation's own tests need a BIOS, which isn't included either:
`TESSERA_PSX_BIOS` names a file (or, for `bios`, a folder of them). The
GPU tests don't: they run without one (below).

## The R3000A single-step tests

55 files of 1,000 tests, each one instruction: the registers and memory
before, and what they must be after. The test (`crates/cpu/tests/r3000.rs`)
runs them through the interpreter in `crates/cpu/src/mips.rs` and compares
every register, HI and LO, the PC, the branch and load delays in flight,
COP0's EPC, Cause and TAR, and every byte written. Without the files, it
says so and passes.

**Passes 55,000 of 55,000** (2026-12-17).

What to know about them:

- **Generated from ares,** not recorded from hardware: a floor, not proof.
- **Exceptions are in,** whatever their README says: unaligned loads and
  stores, overflow, `SYSCALL` and `BREAK`, with the vector at 0x80000080.
- **Bytes, not accesses:** ares splits `LWL`, `LWR`, `SWL` and `SWR` into
  byte and halfword accesses. Hardware reads only the bytes `LWL` and `LWR`
  need too (it shows in `cpu/access-time`, below), and Tessera does the
  same, but the test compares what ends up in memory and registers, not
  how it got there.
- **No GTE tests:** despite the suite's name, there are none. The GTE
  (`systems/psx/src/gte.rs`) has unit tests for now, and will be checked
  against the GTE programs in
  [ps1-tests](https://github.com/JaCzekanski/ps1-tests) once the machine
  runs them (the plan's step 2).

## Starting the BIOS

`systems/psx/tests/bios.rs` runs each BIOS until it hands over to its shell
at 0x80030000. **All 20 files in the test library do (17 versions), and
OpenBIOS** (2026-12-18).

## ps1-tests

`systems/psx/tests/ps1_tests.rs` loads a program the way emulators load
`.exe` files (the BIOS runs to its shell, then the program takes over),
collects what it prints, and compares that with hardware's `psx.log`.

| Test | Result (2026-12-18) |
|---|---|
| `cpu/access-time` | Every read within half a cycle of hardware, but one known difference |
| `timers`, system clock and clock/8 lines | Match, but the system clock's readings are 2 over (known) |

### The GPU tests

`gpu_tests_draw_what_hardware_draws` runs each GPU test that comes with a
picture of VRAM from hardware (`vram.png`) for about 3 seconds of machine
time, then compares every pixel. These run **without a BIOS**: its entry
points return at once and exceptions return past the instruction, which is
all the tests need, since they only print through the BIOS and wait for a
frame by watching timer 1 count lines. On hardware they draw every frame,
so the pictures show semi-transparent pixels drawn over themselves many
times.

| Test | Result (2026-12-18) |
|---|---|
| `clipping`, `clut-cache`, `quad`, `rectangles`, `texture-flip`, `texture-overflow`, `triangle`, `uv-interpolation`, `vram-to-vram-overlap` | Every pixel matches |
| `transparency` | Every pixel matches in the 320×240 it draws (known, below) |
| `lines` | Every pixel matches but 64 (known, below) |

What matching took, where Mednafen's arithmetic (the starting point) and
hardware disagreed:

- **Color and texture slopes cut toward zero** (DuckStation's choice):
  Mednafen's, rounded up, left 1,097 pixels of `triangle` and 947 of
  `uv-interpolation` one step off.
- **Lines start half a pixel in, a hair less for x** and for a falling y.
- **One-color lines are dithered** as shaded ones are.
- **A flipped textured rectangle starts one texel over** when u is even.
- **The CLUT cache:** a 4- or 8-bit texture's palette is reloaded only for
  another CLUT address, for an 8-bit texture after a 4-bit one, or after
  GP0(01); an 8-bit palette serves a 4-bit texture without reloading.
- **VRAM-to-VRAM copies** read 128 pixels of a row before writing them.

Not compared yet: `gp0-e1`, `mask-bit` and `bandwidth` check what they
print (`psx.log`), which needs a BIOS here; `animated-triangle`,
`benchmark` and `version-detect` have nothing to compare.

**Known differences**, listed in the test so a new one stands out:

- **The sound chip's unaligned 32-bit read** (`SPUCNT` at 0x1F801DAA) is an
  `LWL`/`LWR` pair, two 16-bit reads: 36 cycles here, 39 on hardware.
  DuckStation and Mednafen read whole words and land further off.
- **The code around `timers`' delay loops** takes 2 cycles more here than
  on hardware: ten one-cycle instructions and a timer read. Probably a
  load's wait overlapping the instructions after it, which Mednafen models
  and Tessera doesn't yet.
- **The `transparency` picture from hardware** is white outside the
  320×240 the test draws in, though the test clears all of VRAM to black
  first: what's outside is left out of the comparison.
- **`lines`' shaded polyline** closes with a segment from cyan to a black
  vertex, which ends reddish on hardware (64 pixels).
- **Not checked yet:** `timers`' dot clock, HBlank, frame and sync-mode
  lines. Timer 0 now counts the dot clock and timer 1 HBlank; sync modes
  aren't modeled. A frame measures 112,425 here and
  about 112,530 on hardware (after the 16-bit counter wraps), within 0.1%.
