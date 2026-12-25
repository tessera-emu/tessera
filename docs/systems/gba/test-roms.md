# Game Boy Advance test ROMs

Which suites the Game Boy Advance core is checked against. They aren't
included with Tessera, and they run on your machine, not in CI.

## Running them

`tools/fetch-gba-test-roms.sh` downloads them into `test-roms/gba/`, each
pinned by commit and SHA-256 (`--cpu-steps` adds the single steps, a 400 MB
download). Or point `TESSERA_GBA_TEST_ROMS` at a folder. Then:

```sh
cargo test --release -p tessera-gba -- --nocapture
cargo test --release -p tessera-cpu --test arm7tdmi
```

`TESSERA_GBA_BIOS=file` starts them from the handheld's BIOS, which the
timing tests need, and turns on the two tests that hold our own BIOS to it.

| Suite | From | License |
|---|---|---|
| ARM7TDMI single steps | [SingleStepTests/ARM7TDMI](https://github.com/SingleStepTests/ARM7TDMI) | MIT |
| gba-tests | [jsmolka/gba-tests](https://github.com/jsmolka/gba-tests) | MIT |
| ARMWrestler | [destoer/armwrestler-gba-fixed](https://github.com/destoer/armwrestler-gba-fixed) | none stated |
| FuzzARM | [DenSinH/FuzzARM](https://github.com/DenSinH/FuzzARM) | GPL-3.0 |
| Hardware tests | [nba-emu/hw-test](https://codeberg.org/nba-emu/hw-test) | BSD-3-Clause |
| The mGBA suite | [mgba-emu/suite](https://github.com/mgba-emu/suite) | MIT |

The mGBA suite isn't fetched: build it with devkitARM, or take mGBA's own
build (`suite-latest.zip`), and put it at `test-roms/gba/mgba-suite/suite.gba`.
Both builds give the same results.

## Results

Last run on 2026-12-25.

| Suite | Result |
|---|---|
| ARM7TDMI single steps | All 2,250,000, every bus access checked for kind, size and address |
| gba-tests | `arm`, `thumb`, `memory`, `nes`, `bios`, `unsafe` and the four save tests pass |
| ARMWrestler | Every line of every screen says OK, judged by eye |
| FuzzARM | All five pass |
| Hardware tests | 14 of the 16 that score themselves |
| The mGBA suite | 13 of 14 groups whole, on the handheld's BIOS and on ours: memory, register reads, timing (all 2,020), both timer groups, shifter, carry, long multiply, BIOS math, DMA, both serial groups and video |
| Our BIOS against the handheld's | Some 1,550 calls, in ARM and Thumb: the same cycles, registers and memory from both |

The hardware tests that only draw a picture were judged by eye against
their sources, not against a console.

## Known failures

| Test | What happens | Why |
|---|---|---|
| mGBA suite, "H-blank bit start" (6 checks of the edge cases' 12) | The first reads 0x4D3 where 0x4D0 is wanted | The test times its own compiled code, and the numbers it wants were set for an older compiler. In today's build, ours or mGBA's own, the second read comes three instructions after the first, so a right machine reads three more. Not confirmed on a handheld |
| `hw-test/archive/irq/cancel-irq-ie` | 7 of 8 | It clears `IE` a number of cycles after starting a timer. The handheld takes the interrupt at three cycles, not at four, and from five on; here from five on. No rule by time alone gives that, and NanoBoyAdvance's own code notes it isn't worked out. Its author has archived the test |
| `hw-test/archive/ppu/exact-timing` | 6 of 7: "DMA3 XFER" reads 0x52D5 for 0x52D3 | The check depends on how many cycles, in sevens, lie between the BIOS's last wait and the test, 2.6 million cycles of startup. Its six checks of the transfer against the line pass. Archived too |

[The plan](plan.md) has the longer account of each, and of what the tests
found on the way.
