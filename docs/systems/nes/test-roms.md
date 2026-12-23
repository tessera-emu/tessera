# NES test ROMs

Which suites the NES core is checked against. They aren't included with
Tessera, and they run on your machine, not in CI.

## Running them

Put the ROMs under `test-roms/nes/` (any nesting), or point
`TESSERA_NES_TEST_ROMS` at a folder, then:

```sh
cargo test --release -p tessera-nes --test test_roms -- --nocapture
```

| Suite | From | License |
|---|---|---|
| nestest, with its log | [christopherpow/nes-test-roms](https://github.com/christopherpow/nes-test-roms) | none stated |
| Blargg's test ROMs | the same collection | none stated |

nestest runs from 0xC000 and is compared with its log, registers and cycle
counts included. The others say how they went in cartridge RAM or, the older
ones, on the screen, which the test reads as text. ROMs that only draw or
play something are skipped. `pal_apu_tests` runs with the region set to PAL,
which its headers don't say.

## Known failures

The test fails if a ROM that isn't in `KNOWN_FAILURES`
(`systems/nes/tests/test_roms.rs`) does. Those that are:

| ROMs | Why |
|---|---|
| `mmc3_irq_tests` 5, `mmc3_test` 6, `mmc3_test_2` 6 | They test the MMC3's other revision and the MMC6, which disagree with the usual chip on when it repeats an interrupt. The core does both, but an old header can't say which a game has, and it gets the usual one |
| `sprdma_and_dmc_dma`, `dma_4016_read` | A sample byte fetched during sprite DMA or a controller read is a cycle or two off |
| `blargg_apu_2005.07.30` 9 to 11, `pal_apu_tests` 10 and 11 | The length counters' halt and reload, and the sound chip's reset, to the exact cycle |
| `sprite_overflow_tests` 3 and 4 | The overflow flag is set all at once, without the hardware's bug |
| `power_up_palette` | It wants the colors one console happened to start with |

## Results

As of 2026-12-22, on Windows:

| Suite | Passed | What fails |
|---|---|---|
| nestest | All 8,991 instructions match the log | |
| The collection's others | 163 of 177 that say how they went (114 skipped) | The list above. All of `cpu_interrupts_v2`, `ppu_vbl_nmi`, `ppu_open_bus`, `oam_read`, `oam_stress`, `sprite_hit_tests`, `instr_test-v5`, `instr_misc`, `instr_timing`, `apu_test`, `apu_reset` and `cpu_reset` pass, as do MMC3's counting and scanline timing |

## Games

On 2026-12-22 a library of 1,391 games ran for 15 seconds or more each, with
Start and A pressed now and then, and the pictures were looked over. 1,381 load; the other ten are
on the four boards that aren't done. None locks the CPU up. One draws
nothing without the program it was sold in: the Castlevania Anniversary
Collection's Kid Dracula, whose text that program puts in cartridge RAM.
Sound wasn't checked by ear.
