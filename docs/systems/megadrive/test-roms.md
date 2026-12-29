# Genesis / Mega Drive: test results

What each test says about the core, and how to run it again. The tests
aren't in the repository: `tools/fetch-megadrive-test-roms.sh` downloads
them into `test-roms/megadrive/`, each pinned by SHA-256. They run on a
developer's machine, not in CI.

Last run: 2026-12-29, but for the port test, last run 2026-12-28: its
home was refusing downloads.

## The processors

| Test | Result | How |
|---|---|---|
| SingleStepTests' 68000 set | 1,000,060 cases in 124 files, none failing. 10,692 are wrong in the tests and set aside by rule; all but 3 of those still run, against what the chip does | `cargo test --release -p tessera-cpu --test m68k -- --nocapture` |
| SingleStepTests' Z80 set | 1,604,000 cases in 1,604 files, none failing, with the pins checked at every T-state | `cargo test --release -p tessera-cpu --test z80 -- --nocapture` |
| flamewing's BCD verifier | No errors in `ABCD`, `SBCD` or `NBCD` | By eye, after 3,000 frames |
| Charles MacDonald's illegal opcodes | Passes (a green screen) | By eye |
| r57shell's opcode sizes | Runs to its end; its boxes haven't been read against a console's yet | By eye |

The rules for the cases set aside are in `crates/cpu/tests/m68k.rs`,
each with its evidence.

## The video chip

These run with the loader's `headless` example, which presses buttons
at given frames and saves the last picture:

    cargo run --release -p tessera-loader --example headless -- <rom> <frames> [--press start@500]... --png out.png

| Test | Result | Notes |
|---|---|---|
| Nemesis's VDP Port Access Test (`VDPFIFOTesting`) | 122 of 122 | The ports, the queue, DMA to all three memories, fill and copy in every form. Start turns its 22 pages; the last has the total |
| Nemesis's Sprite Masking Test | 9 of 9 at each width | C switches the width: the ROM never sets the port's direction, so Start is read as C, on a console as here |
| jsgroth's `vdp-basic-tests` | 15 of 15 | Thirteen say PASS themselves; the two for writes during blanking are read by eye (both lines span the screen) |
| 240p Test Suite 1.21 | Its menu draws right | The patterns are still to be gone through |

## Sound

| Test | Result | How |
|---|---|---|
| The FM chip against Nuked-OPN2's C | The same on every step and every read: 134,124,062 steps, 1,417,437 writes and 228,548 reads for each of the YM2612 and the YM3438 | `tools/compare-megadrive-fm.sh`: fourteen scripts from a generator with a fixed seed, run through the original built from its C and through the port, a step at a time and again in whole samples. It fetches Nuked-OPN2's two files, which aren't kept here |
| The PSG's noise | Comes round after 57,337 bits, as Sega's chip does | A unit test |

No sound test has been set beside a recording of a console yet.

## After a change that should change nothing

Work on speed has two checks, neither run in CI:

- `tools/compare-megadrive-fm.sh` for the FM chip, as above: 56
  comparisons, all of which must say SAME. `bench` gives both speeds.
- `tools/megadrive-frame-sums.sh` for everything else. It runs ten of the
  tests above headless and sets a sum of each run's every frame (picture
  and memory) and of its sound beside the ones kept in
  `tools/megadrive-frame-sums.txt`. With `TESSERA_GENESIS_GAMES` naming a
  folder of games it runs three of those too, whose sums stay on the
  machine. `record` keeps new sums after a change that was meant. The
  kept sums were made on a Mac (2026-12-29); the ones before them, made
  on Windows, came out the same there. The port test's isn't among them
  yet.

## What they settled

- The 68000 isn't held for memory refresh during a bus cycle on the
  Z80's side, the controller ports or the video chip, though the count
  toward the next refresh runs on; and only a DMA from the 68000's side
  starts that count again. The wait-state check of the port test passes
  only with both.
- The 68000 looks at its interrupt lines a bus cycle before an
  instruction's last one begins. An interrupt switched on by a write to
  the video chip is taken an instruction late, and one acknowledged in
  that gap clears the vertical interrupt if it has come up meanwhile:
  the horizontal one is then handled twice and the vertical one not at
  all, as on a console.
- The sound chips may never be run past the Z80's clock. A DMA holds the
  68000 while the Z80 plays on, and what the Z80 reads through its window
  moves the 68000's clock further. Run to that clock, the FM chip takes
  the Z80's next address and its data in one step, and the data goes to
  the register before: Overdrive's music stopped its own timer that way.
- The level the 68000 saw a bus cycle ago is part of a saved state.
  Without it, a frame's interrupt came an instruction late after a load.
- A six-button pad left as an input reads its select line high.

## Not passing, or not yet judged

| Test | What happens | Why |
|---|---|---|
| Titan's Overdrive | Plays from its loading screen to its last (18,000 frames) | Looked at in twenty places, not set beside a console's pictures |
| Titan's Overdrive 2 | Plays from its first screen to its last (24,000 frames), over its bank switch | As above |
| The tests read by eye against a console (CRAM flicker, 1,536 colors, shadow and highlight, both window tests, Direct Color DMA, the line counter) | Not gone through | No reference pictures yet |
| `zexdoc`, `zexall` | Not run | They are CP/M programs and need a small runner |
