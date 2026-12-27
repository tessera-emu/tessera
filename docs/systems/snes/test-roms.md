# Super Nintendo test ROMs

Which suites the Super Nintendo core is checked against. They aren't
included with Tessera, and they run on your machine, not in CI.

The Super Nintendo has fewer shared tests than the Game Boy or the NES:
the processors are covered instruction by instruction, the picture by
pictures to compare with, and nothing times the interrupts or the sound
chip to the cycle. For those the core is set against bsnes instead, game
by game: [compatibility](compatibility.md) has that.

## Running them

`tools/fetch-snes-test-roms.sh` downloads them into `test-roms/snes/`, each
pinned by commit or release and by SHA-256. `--cpu-steps` adds the
65C816's single steps (475 MB) and `--more` Peter Lemon's ROMs (260 MB).
Or point `TESSERA_SNES_TEST_ROMS` at a folder. Then:

```sh
cargo test --release -p tessera-cpu -p tessera-snes -- --nocapture
cargo run --release -p tessera-loader --example snes_pictures -- test-roms/snes/peterlemon
```

The first runs the single steps and the processor ROMs; a suite that isn't
there is passed over. The second draws each of Peter Lemon's ROMs and
compares it with the picture that comes with it.

| Suite | From | License |
|---|---|---|
| 65C816 single steps | [SingleStepTests/65816](https://github.com/SingleStepTests/65816) | MIT |
| SPC700 single steps | [SingleStepTests/spc700](https://github.com/SingleStepTests/spc700) | MIT |
| snes-tests | [gilyon/snes-tests](https://github.com/gilyon/snes-tests), release 1.4 | MIT |
| Peter Lemon's ROMs | [PeterLemon/SNES](https://github.com/PeterLemon/SNES) | none stated |
| Glitch tests | [undisbeliever/snes-test-roms](https://github.com/undisbeliever/snes-test-roms) | Zlib |

## Results

Last run on 2026-12-27.

| Suite | Result |
|---|---|
| 65C816 single steps | All 5,080,400, in native and emulation mode, every cycle checked: a read or a write by its address and value, an idle cycle by its place. 264 cases are set aside, [below](#known-failures) |
| SPC700 single steps | All 256,000, checked the same way |
| snes-tests | The 65C816's basic (1,107 tests) and full (1,610) and the SPC700's all end in "Success", the last through the sound unit's boot ROM and ports |
| Peter Lemon's processor ROMs | All 30 (23 for the 65C816, 7 for the SPC700) show PASS for every case |
| Peter Lemon's picture ROMs | Of 149 with a reference picture, 90 are the same to the pixel and 20 within a shade. The 39 others are [below](#known-failures) |
| Glitch tests | All 29 run and draw. They come with no picture of what a console shows, so nothing more is claimed for them |

The same test ROMs were also run in bsnes: of 130 that draw a picture, 125
are the same as bsnes's to the pixel after 300 frames
([the five that aren't](compatibility.md#what-still-differs)).

## Known failures

| Test | What happens | Why |
|---|---|---|
| 65C816 single steps, 264 cases of `(dp,X)` in emulation mode | Set aside and counted, not failed | The tests read the pointer's second byte across the page; the console reads it from the same page as the first, which gilyon's ROM checks on hardware. The console is followed |
| Peter Lemon's Super FX `PlotPixel`, 256×192, in 2, 4 and 8 bits (3 ROMs) | 0.9% of the picture differs | Not looked into. The other 55 Super FX ROMs are the same to the pixel |
| Peter Lemon's SPC700 tests and `CPUMSC` (8 ROMs) | 0.2 to 0.4% differs | They page through their results, so a still picture catches another page. All pass by their own text, which the processor ROMs' test reads |
| Six with a reference of another size | Not compared | The reference is 512 pixels shown twice as tall, or 225 lines |
| The interlaced ones (5 ROMs) | 0.2 to 49% | The references are nine rows lower, or smoothed between the two fields. `InterlaceRPG` and `InterlaceSimpsonsHDMA` differ only in the first of each line's 512 pixels, black here as in bsnes |
| `RedSpace9BitHDMA` | 8.9% | The brightness's rounding, where this core's picture is bsnes's to the pixel |
| `WaveHDMA`, `StarWars` | 87% and 13% | Both move, and this core has the HDMA request timing bsnes gained on 2026-12-02. With the older rule both are bsnes's to the pixel |
| The demos that move (`RotZoom`, both mosaics, `WindowMultiHDMA`) | 10 to 85% | A still picture of something moving |
| `LZ77WRAMGFX`, `ControllerLatency` | 2.7% and 100% | Not looked into |
| The seven MSU-1 videos | 49 to 97% | MSU-1 isn't emulated: [not yet](plan.md#not-yet) |
| `XBandKeyboard` | 4.2% | It reads a keyboard that isn't there |
| `Perspective` | Not compared | Its reference picture can't be read |

The glitch tests show faults of particular consoles: a write to `INIDISP`
caught early, HDMA latched late, and the first processor revision's DMA
fault. The ten for that fault show green squares with scan lines, as a later
revision of the processor does. Against bsnes, `hdmaen_latch_test_2`
differs on four lines of 224 and `inidisp_forgot_to_force_blank` is darker
throughout; neither has been looked into.

## What isn't tested yet

- When NMI and IRQ arrive, to the cycle: no test ROM found checks it. The
  rule added on 2026-12-27, that the processor finds no interrupt in the
  cycle after a write to `$4200`, came from a game and from bsnes's source.
- The sound chip: blargg's tests have no home of their own and aren't
  fetched. The sound is set against bsnes's instead, alike in 351 of 359
  games.
- The chips in cartridges, beyond the Super FX's ROMs above: each is
  checked by its games against bsnes, and the SPC7110 by the check program
  its three games carry.

[The plan](plan.md) has the longer account of each, and of what the tests
found on the way.
