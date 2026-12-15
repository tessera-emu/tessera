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

**Which ROMs run:** all of Blargg's and both acid2 ROMs, on the hardware
their header asks for: original games on an original Game Boy (a DMG),
Color games on a Color. Blargg's `oam_bug` ROMs are marked as Color games
too, but the bug is the DMG's: they run with the `model` setting on "dmg".
Mealybug Tearoom's ROMs run on both, each against that model's reference
screenshots: the DMG's (DMG-CPU B's where it differs from the earlier
DMGs) and CPU CGB C's, which show a Color running an original game in its
DMG compatibility mode (the `model` setting on "cgb"); a ROM with no
screenshot for a model doesn't run on it. The fetch script leaves out four
CGB C references that are a "not currently available" placeholder
(`m3_lcdc_win_en_change_multiple_wx` and `m3_wx_4/5/6_change`). From Mooneye, the `acceptance`,
`emulator-only` and `misc` ROMs, on the models they name after the last
hyphen: `-GS` and `-dmgABC…` on a DMG (revisions A to C), `-C`, `-cgb` and
`-cgbABCDE` on a Color (revision C and later); untagged ones on both.
`-dmg0`, `-cgb0`, `-S`, `-mgb`, `-sgb` and `-A` are other models and don't
run, nor do the `madness`, `manual-only` and `utils` ROMs. A ROM run on
both shows " [cgb]" after its name for its Color run.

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

As of 2026-12-15:

| Suite | Passed | What fails |
|---|---|---|
| dmg-acid2, cgb-acid2 | 2 of 2 | |
| Blargg `cpu_instrs` | 12 of 12 | |
| Blargg `instr_timing` | 1 of 1 | |
| Blargg `halt_bug` | 1 of 1 | |
| Blargg `interrupt_time` | 1 of 1 | |
| Blargg `mem_timing`, `mem_timing-2` | 8 of 8 | |
| Blargg `dmg_sound` | 13 of 13 | |
| Blargg `cgb_sound` | 13 of 13 | |
| Blargg `oam_bug` | 8 of 9 | `7-timing_effect` on its own; the combined `oam_bug.gb` passes the same check (below) |
| Mealybug Tearoom | 22 of 24 on a DMG, 21 of 27 on a Color | On a DMG, the background and window turned off and on mid-line (`m3_lcdc_bg_en_change` by 4 pixels, `m3_lcdc_win_en_change_multiple_wx`). On a Color, what the fetcher reads as LCDC bit 4 changes (the four `tile_sel` tests), and `m3_lcdc_obj_size_change_scx` and `m3_wx_4_change_sprites` by 15 and 10 pixels |
| Mooneye `emulator-only` (MBC1, MBC2, MBC5) | 56 of 56 (28 on each) | |
| Mooneye `acceptance` | 119 of 119 (66 on a DMG, 53 on a Color) | |
| Mooneye `misc` (the Color's boot state and registers) | 5 of 5 | |

`oam_bug`'s `7-timing_effect` can't pass as a single ROM: it prints the
corrupted OAM for each of about 19 timings, some 10 KB of text, into 8 KB of
cartridge RAM, and the text runs on into its own code at 0xC000. The
combined ROM runs the same check and passes.

What still fails is on the [roadmap](ROADMAP.md) as an open item: the
rest of Mealybug Tearoom's tests (Phase 4).

The runs start each game as its model's boot ROM leaves it, without the
boot ROM. Running the real boot ROMs (`dmg_boot.bin`, `cgb_boot.bin`) hands
off a cycle or two away from those states, which `boot_div` notices; that
is on the roadmap too.
