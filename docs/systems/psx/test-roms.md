# PlayStation test ROMs

Tessera's PlayStation core is checked against the test suites below. They
aren't included with Tessera, and they run on your machine, not in CI:
with many systems, running every system's suites on every pull request
would take too long.

## Running them

```sh
tools/fetch-psx-test-roms.sh
cargo test --release -p tessera-cpu --test r3000 -- --nocapture
```

The script downloads the suites into `test-roms/psx/` (ignored by git), each
file pinned by version and SHA-256; `TESSERA_PSX_TEST_ROMS` points the test
somewhere else. It needs bash, curl, unzip and `sha256sum` (or `shasum` on
macOS); on Windows, Git Bash has them.

| Suite | From | License |
|---|---|---|
| R3000A single-step tests | [SingleStepTests/r3000](https://github.com/SingleStepTests/r3000), commit 51e2274 | MIT |

## The R3000A single-step tests

55 files of 1,000 tests, each one instruction: the registers and memory
before, and what they must be after. The test (`crates/cpu/tests/r3000.rs`)
runs them through the interpreter in `crates/cpu/src/mips.rs` and compares
every register, HI and LO, the PC, the branch and load delays in flight,
COP0's EPC, Cause and TAR, and every byte written. Without the files, it
says so and passes.

**Passes 55,000 of 55,000** (2026-12-17).

What to know about them:

- **Generated from ares,** not recorded from hardware: a floor, not proof.
- **Exceptions are in,** whatever their README says: unaligned loads and
  stores, overflow, `SYSCALL` and `BREAK`, with the vector at 0x80000080.
- **Bytes, not accesses:** ares splits `LWL`, `LWR`, `SWL` and `SWR` into
  byte and halfword accesses, which the hardware doesn't. The test compares
  what ends up in memory, not how it got there.
- **No GTE tests:** despite the suite's name, there are none. The GTE
  (`systems/psx/src/gte.rs`) has unit tests for now, and will be checked
  against the GTE programs in
  [ps1-tests](https://github.com/JaCzekanski/ps1-tests) once the machine
  runs them (the plan's step 2).
