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
counts included. Blargg's ROMs that report through cartridge RAM are run;
the ones that only report on screen, or need a board the core lacks (mostly
MMC3), are skipped.

## Known failures

The test fails only if a ROM in `MUST_PASS` (`systems/nes/tests/test_roms.rs`)
stops passing; the others are reported. What fails is cycle-exact timing,
which this core doesn't attempt: when the 6502 polls for interrupts
(`cpu_interrupts_v2`: the instruction after CLI, NMI hijacking BRK), the
PPU's vblank flag and NMI to the exact dot (`ppu_vbl_nmi` 02, 04–08, 10),
DMC DMA stealing cycles (`sprdma_and_dmc_dma`), OAM decay (`oam_stress`) and
open-bus decay (`ppu_open_bus`).

## Results

As of 2026-12-22, on Windows:

| Suite | Passed | What fails |
|---|---|---|
| nestest | All 8,991 instructions match the log | |
| Blargg's | 84 of 102 that run (189 skipped) | Cycle-exact timing, above. All of `instr_test-v5`, `instr_misc`, `instr_timing`, `apu_test`, `apu_reset`, `cpu_reset`, `cpu_dummy_writes` and `cpu_exec_space` pass |
