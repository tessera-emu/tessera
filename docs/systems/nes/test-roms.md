# NES test ROMs

Which suites the NES core is checked against. They aren't included with
Tessera, and they run on your machine, not in CI.

## Running them

`tools/fetch-nes-test-roms.sh` downloads them into `test-roms/nes/`. Or put
them there yourself (any nesting), or point `TESSERA_NES_TEST_ROMS` at a
folder. Then:

```sh
cargo test --release -p tessera-nes --test test_roms -- --nocapture
```

| Suite | From | License |
|---|---|---|
| nestest, with its log | [christopherpow/nes-test-roms](https://github.com/christopherpow/nes-test-roms) | none stated |
| Blargg's test ROMs | the same collection | none stated |
| AccuracyCoin | [100thCoin/AccuracyCoin](https://github.com/100thCoin/AccuracyCoin) | MIT |

nestest runs from 0xC000 and is compared with its log, registers and cycle
counts included. The others say how they went in cartridge RAM or, the older
ones, on the screen, which the test reads as text. Two write a checksum there,
which has to be one of those a console gives. ROMs that only draw or play
something are skipped. `pal_apu_tests` runs with the region set to PAL,
which its headers don't say. AccuracyCoin is one ROM with 147 tests: the test
presses Start, which runs them all, and reads each one's result from RAM.

Most of the skipped ones are demos. On 2026-12-23 the 30 most like tests were
run and their screens looked at. Both `scanline` tests and blargg's
`cpu_test5` show no errors, and `nrom368` shows its text. `test28` says "Fail!
2", which is its own mistake: the collection has its first release, and the
next one "fixed bus conflict detection". A unit test checks that board (28)
against its published bank table instead. NEStress gave 12 of 14 on the page seen, not looked into.
`dmc_tests` only beeps, and nothing with it says what for; the others show
nothing to judge by, or need someone to press the buttons they ask for.

## Known failures

The test fails if a ROM that isn't in `KNOWN_FAILURES`
(`systems/nes/tests/test_roms.rs`) does, or one of AccuracyCoin's tests that
isn't in `KNOWN_COIN_FAILURES`, which is empty. The ROMs that are:

| ROMs | Why |
|---|---|
| `mmc3_irq_tests` 5, `mmc3_test` 6, `mmc3_test_2` 6 | They test the MMC3's other revision and the MMC6, which disagree with the usual chip on when it repeats an interrupt. The core does both, but an old header can't say which a game has, and it gets the usual one |
| `power_up_palette` | It wants the colors one console happened to start with |

## Results

As of 2026-12-23, on macOS:

| Suite | Passed | What fails |
|---|---|---|
| nestest | All 8,991 instructions match the log | |
| AccuracyCoin | All 147 | |
| The collection's others | 176 of 180 that say how they went (109 skipped) | The list above. All of `cpu_interrupts_v2`, `ppu_vbl_nmi`, `ppu_open_bus`, `oam_read`, `oam_stress`, `sprite_hit_tests`, `instr_test-v5`, `instr_misc`, `instr_timing`, `apu_test`, `apu_reset`, `cpu_reset`, `sprite_overflow_tests`, `sprdma_and_dmc_dma` and `dmc_dma_during_read4` pass, as do MMC3's counting and scanline timing |

## Games

On 2026-12-22 a library of 1,391 games ran for 15 seconds or more each, with
Start and A pressed now and then, and the pictures were looked over. 1,381 loaded; the other ten were
on four boards that came the day after, and start with them. None locks the CPU up. One draws
nothing without the program it was sold in: the Castlevania Anniversary
Collection's Kid Dracula, whose text that program puts in cartridge RAM.
Sound wasn't checked by ear.

On 2026-12-23, after the changes that got AccuracyCoin to pass, 51 of those
games ran again for 70 seconds each, before and after them, and the pictures
were compared. None locks up or looks worse, a broken line in Mega Man 3's
menu is gone, and a save state taken in the middle of each plays on the same.

The same day, the 30 games whose headers ask for four controllers ran with a
third and a fourth pressing buttons for 90 seconds. Both change what happens
in 15 and one of them in six more; the others want more players picked in a
menu first, and weren't tried further. Arkanoid's paddle, Arkanoid II's
and the Oeka Kids games' pen go where they're pointed.

## Boards with no games to test

139 mapper numbers came in one go on 2026-12-23, nearly all for unlicensed games and
collections that aren't in the test library. All but one were run beside the code of an
emulator that has it, both given the same random writes, reads, PPU addresses
and CPU cycles, 80 to 450 times over with ROMs of several sizes. After every
step the two had to show the same PRG, CHR and nametables and agree on the
interrupt. Our side was saved and loaded along the way.

- 135 went against Mesen's boards. They agree except where Mesen simplifies:
  165 never interrupts there, 163's switch halfway down the picture goes by the
  scanline and not the PPU's address, and 158 differs after a counter value of
  255.
- 90, 209 and 211 went against FCEUmm's, which is newer. They agree.
- The VS. System (99) was tried with three changed copies of VS. Super Mario
  Bros., which take a coin, start and play.

That shows the boards do what those emulators do, not that a game works.
