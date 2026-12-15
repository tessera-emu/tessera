# Game Boy test ROMs

Tessera's Game Boy core is checked against the standard test-ROM suites.
They aren't included with Tessera, and they run on your machine, not in CI:
with many systems, running every system's suites on every pull request
would take too long.

## Running them

```sh
tools/fetch-gb-test-roms.sh
cargo test --release -p tessera-gb --test test_roms -- --nocapture
```

The script downloads the suites into `test-roms/gb/` (ignored by git), each
file pinned by version and SHA-256. It needs bash, curl, unzip and
`sha256sum` (or `shasum` on macOS); on Windows, Git Bash has them.

| Suite | From | License |
|---|---|---|
| Blargg's test ROMs | [retrio/gb-test-roms](https://github.com/retrio/gb-test-roms), commit c240dd7 | none stated |
| Mooneye Test Suite | [gekkio.fi](https://gekkio.fi/files/mooneye-test-suite/), mts-20260714-0944-31510e1 | MIT |
| dmg-acid2 | [mattcurrie/dmg-acid2](https://github.com/mattcurrie/dmg-acid2), v1.0 | MIT |
| cgb-acid2 | [mattcurrie/cgb-acid2](https://github.com/mattcurrie/cgb-acid2), v1.1 | MIT |

The test (`systems/gb/tests/test_roms.rs`) runs every ROM it finds, on
every core, in a few seconds. It prints PASS or FAIL for each and a table
by suite. Without the ROMs, it says so and passes.

**Which ROMs run:** all of Blargg's and both acid2 ROMs. From Mooneye, the
`acceptance` and `emulator-only` ROMs, less those for another model:
Tessera runs original games as a DMG (revisions A to C) and Color games as
a CGB. ROMs named `-GS` or `-dmgABC…` run; `-dmg0`, `-S`, `-mgb`, `-sgb`
and `-C` don't. Mooneye's `misc` (CGB and AGB), `madness`, `manual-only`
and `utils` ROMs don't run either.

## Known failures

`systems/gb/tests/known-failures.txt` lists the ROMs Tessera doesn't pass
yet. The test fails only when a ROM fails that isn't on the list, so a fix
that breaks something else shows up. When a listed ROM passes, the test says
so; take it off the list, or rewrite the list from a run:

```sh
TESSERA_GB_UPDATE=1 cargo test --release -p tessera-gb --test test_roms
```

`TESSERA_SCREENSHOT_OUT=<folder>` saves the screen of each acid2 ROM that
differs from its reference, and of each ROM that times out.

## Results

As of 2026-12-14:

| Suite | Passed | What fails |
|---|---|---|
| dmg-acid2, cgb-acid2 | 2 of 2 | |
| Blargg `cpu_instrs` | 12 of 12 | |
| Blargg `instr_timing` | 1 of 1 | |
| Blargg `halt_bug` | 1 of 1 | |
| Blargg `interrupt_time` | 1 of 1 | |
| Blargg `mem_timing`, `mem_timing-2` | 0 of 8 | Memory accesses aren't on M-cycle boundaries yet |
| Blargg `dmg_sound` | 9 of 13 | Wave channel reads and writes while it's playing |
| Blargg `cgb_sound` | 8 of 13 | The same, and the length counters and registers across power-off |
| Blargg `oam_bug` | 2 of 9 | The DMG's OAM corruption bug isn't emulated |
| Mooneye `emulator-only` (MBC1, MBC2, MBC5) | 28 of 28 | |
| Mooneye `acceptance` | 31 of 66 | Instruction timing (`call`, `ret`, `jp`, `push`, `pop`, `rst` and others), OAM DMA timing, PPU mode and LCD-on timing, TIMA reload, DIV and I/O registers after the boot ROM, unused I/O bits, and `ie_push` |

Most of what fails is listed in Phase 4 of the [roadmap](ROADMAP.md): memory
accesses on M-cycle boundaries, the pixel FIFO and PPU timing, OAM DMA
timing and the TIMA reload delay.
