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
| Mealybug Tearoom tests | [mattcurrie/mealybug-tearoom-tests](https://github.com/mattcurrie/mealybug-tearoom-tests), commit 70e88fb (the ROMs and the reference screenshots, not the 64 MB of photos) | MIT |

The test (`systems/gb/tests/test_roms.rs`) runs every ROM it finds, on
every core, in a few seconds. It prints PASS or FAIL for each and a table
by suite. Without the ROMs, it says so and passes.

**Which ROMs run:** all of Blargg's and both acid2 ROMs. Blargg's `oam_bug`
ROMs are marked as Color games too, but the bug is the DMG's: they run with
the `model` setting on "dmg", as on an original Game Boy. Mealybug
Tearoom's ROMs are compared with the DMG's reference screenshots (DMG-CPU
B's where it differs from the earlier DMGs); the seven with only CGB
screenshots test a Color running an original game, which Tessera doesn't
do, and don't run. From Mooneye, the `acceptance` and `emulator-only`
ROMs, less those for another model: Tessera runs original games as a DMG
(revisions A to C) and Color games as a CGB. ROMs named `-GS` or
`-dmgABC…` run; `-dmg0`, `-S`, `-mgb`, `-sgb` and `-C` don't. Mooneye's `misc` (CGB and AGB), `madness`, `manual-only`
and `utils` ROMs don't run either.

## Known failures

`systems/gb/tests/known-failures.txt` lists the ROMs Tessera doesn't pass
yet. The test fails only when a ROM fails that isn't on the list, so a fix
that breaks something else shows up. When a listed ROM passes, the test says
so; take it off the list, or rewrite the list from a run:

```sh
TESSERA_GB_UPDATE=1 cargo test --release -p tessera-gb --test test_roms
```

`TESSERA_SCREENSHOT_OUT=<folder>` saves the screen of each screenshot ROM that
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
| Blargg `mem_timing`, `mem_timing-2` | 8 of 8 | |
| Blargg `dmg_sound` | 9 of 13 | Wave channel reads and writes while it's playing |
| Blargg `cgb_sound` | 8 of 13 | The same, and the length counters and registers across power-off |
| Blargg `oam_bug` | 8 of 9 | `7-timing_effect` on its own; the combined `oam_bug.gb` passes the same check (below) |
| Mealybug Tearoom | 1 of 24 | Register changes in the middle of a line show at the wrong pixel: Tessera draws a line in spans, not pixel by pixel |
| Mooneye `emulator-only` (MBC1, MBC2, MBC5) | 28 of 28 | |
| Mooneye `acceptance` | 66 of 66 | |

`oam_bug`'s `7-timing_effect` can't pass as a single ROM: it prints the
corrupted OAM for each of about 19 timings, some 10 KB of text, into 8 KB of
cartridge RAM, and the text runs on into its own code at 0xC000. The
combined ROM runs the same check and passes.

What still fails is on the [roadmap](ROADMAP.md) as open items: wave-RAM
access while the wave channel plays and the Color's APU differences (Phase
2), and a pixel-by-pixel PPU for Mealybug Tearoom's tests (Phase 4).
