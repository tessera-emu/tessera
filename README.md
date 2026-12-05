# Tessera

One emulator, many systems: a single integrated Rust codebase (not a
plugin-core host) aiming to cover consoles from the 8-bit era up through
the PS3 and Xbox 360.

> Status: early. Game Boy is playable without sound: complete SM83 CPU,
> PPU (background, window, sprites), timer, joypad, ROM-only + MBC1 carts.
> Next: APU, MBC3/5, Game Boy Color. See the [roadmap](docs/ROADMAP.md).

## Layout

| Path                  | Purpose |
|-----------------------|---------|
| `crates/core`         | Platform-agnostic core: `System` trait, cycle scheduler, `Bus`, save states, input, framebuffer |
| `crates/platform`     | Traits frontends implement: video, audio, input, storage |
| `crates/cpu`          | CPU front ends shared across systems (SM83 started; MIPS, PPC, ARM… planned) |
| `crates/jit`          | Shared IR + Cranelift recompiler (placeholder) |
| `crates/gpu`          | Vulkan renderer (`ash`) |
| `crates/loader`       | Opens game files (plain or `.zip`), identifies the system, builds it. `--example headless` runs a game without a window |
| `systems/gb`          | Game Boy |
| `frontends/desktop`   | Windows / Linux / macOS app (SDL3 + Vulkan) |
| `frontends/android`   | Android app (planned: Kotlin shell + Rust via JNI) |

**Rule:** `core`, `cpu`, `jit` and `systems/*` never touch the OS. Everything
platform-specific lives in `platform` implementations inside a frontend.

## Building

Requirements: Rust (stable), a C toolchain and CMake (SDL3 is built from
source and linked statically), and a Vulkan driver.

```sh
cargo run                    # Game Boy stub, no cartridge
cargo run -- path/to/game.gb # with a ROM (.gb/.gbc/.sgb, or a .zip containing one)
cargo test --workspace --exclude tessera-desktop
```

Test ROMs (e.g. Blargg's `cpu_instrs`) are not included. Drop `.gb` files
anywhere under `test-roms/gb/` and run
`cargo test -p tessera-gb --test test_roms -- --nocapture`.

Keys: arrows = D-pad, Z/X/A/S = face buttons, Enter = Start,
Right Shift = Select, F5/F7 = save/load state, F2 = reset, Esc = quit.

## Targets

`x86_64` and `aarch64` on Windows and Linux, `aarch64` macOS (via MoltenVK),
and `aarch64-linux-android`. iOS is out of scope (no JIT allowed).

## Legal

Tessera ships no BIOS, firmware, keys or games. Users supply dumps of
hardware and software they own.
