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
| BullyGB | [Ashiepaws/BullyGB](https://github.com/Ashiepaws/BullyGB), v1.2 | MIT |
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
hyphen: `-GS` on a DMG (revisions A to C) and a Super Game Boy 2,
`-dmgABC…` on a DMG, `-C`, `-cgb` and `-cgbABCDE` on a Color (revision C and
later), `-S` and `-sgb2` on a Super Game Boy 2; untagged ones on all three.
`-dmg0`, `-cgb0`, `-mgb`, `-sgb` and `-A` are other models and don't run,
nor do the `madness`, `manual-only` and `utils` ROMs. A ROM run on several
shows " [cgb]" or " [sgb]" after its name for those.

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

As of 2026-12-24:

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
| Blargg `oam_bug` | 9 of 9 (`7-timing_effect` patched, below) | |
| Mealybug Tearoom | 51 of 51 (24 on a DMG, 27 on a Color) | |
| BullyGB | 2 of 2 (a DMG and a Color) | Not run on a Super Game Boy: it stops at the starting DIV, where it expects 0xD9 (marked unconfirmed in its source) and the real boot ROM leaves 0xDA here. Mooneye's `boot_div-S` and `boot_div2-S` pass |
| Mooneye `emulator-only` (MBC1, MBC2, MBC5) | 84 of 84 (28 on each) | |
| Mooneye `acceptance` | 185 of 185 (66 on a DMG, 53 on a Color, 66 on a Super Game Boy) | |
| Mooneye `misc` (the Color's boot state and registers) | 5 of 5 | |

`oam_bug`'s `7-timing_effect` can't finish as a single ROM: it logs the
corrupted OAM for each of about 19 timings, some 10 KB of text, to 8 KB of
cartridge RAM, and the text runs on into its own code at 0xC000. So the test
changes one byte of it in memory, which switches that log off; the check
itself is untouched. The combined ROM runs the same check unpatched, and
passes.

The runs start each game as its model's boot ROM leaves it, without the
boot ROM. Put the real ones (`dmg_boot.bin`, `cgb_boot.bin`, `sgb2_boot.bin`) in
`test-roms/gb/boot/`, or point `TESSERA_GB_BOOT_ROMS` at a folder with them,
and two more tests run: Mooneye's `boot_*` ROMs pass through them too (11
of 11), and a game starts with the same registers, I/O, video RAM and place in
the frame either way. Without the files both tests pass without checking
anything.
