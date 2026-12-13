# The NES as a second system: what it took

Notes from adding the NES (`systems/nes`), the first system after the Game
Boy, to see how much of the app is really system-neutral. Kept on the
experiment's branch; what's worth keeping moves into
[adding-a-system.md](adding-a-system.md) and the roadmap.

## Changes outside `systems/nes`

| Where | Change | Why |
|---|---|---|
| `Cargo.toml` | `systems/nes` member, `tessera-nes` dependency | |
| `crates/cpu/src/mos6502.rs`, `lib.rs` | The 6502, as a shared CPU (the table there planned it) | Later 6502 systems (Atari 2600, C64, the 7800) reuse it; the SNES's 65C816 won't |
| `crates/loader/src/lib.rs` | `SystemKind::Nes`: `info`, `label`, `bios_files`, `settings`, its extension, `identify` (hashes without the iNES header), `load` | As the checklist says |
| `crates/loader/src/lib.rs` | `SystemKind::extensions()` and `tessera_loader::extensions()`; `from_file_name` goes through them | The desktop's open dialog had its own list (`gb`, `gbc`, `zip`; `.sgb` was missing) |
| `crates/loader/examples/headless.rs` | Split into a part for every system and a part per system | It built a `GameBoy` directly and printed its serial port |
| `crates/app/src/library.rs` | A `SYSTEMS` row; `nes`, `famicom` and No-Intro's name in `folder_system`; `nes` and `famicom` out of `OTHER_SYSTEMS`; two tests used `nes` as their example of another system's folder | As the checklist says |
| `crates/app/src/lib.rs` | `nes` in `SYSTEM_ICONS` (the SVGs were already there); `game_extensions` re-exported for the frontends | |
| `crates/app/skins/tokens.slint` | `NES` in `system-maker` and `system-icon` (`system-code` passes an unknown name through, and `system-hue` already had `NES`) | |
| `crates/app/src/save_transfer.rs` | NES saves copied as they are, both ways | Every save went through the Game Boy's conversions |
| `frontends/desktop/src/main.rs` | The open dialog's filter from `game_extensions()` | |

## Game Boy assumptions found in shared code

- **A system is known by its display name.** The library's `Entry.system`,
  `Identity.system`, `SystemKind::label()`, the first column of `SYSTEMS`
  and the skin's `system-code`/`system-maker`/`system-icon` are all the
  same string, matched by equality. For the Game Boy, "the short name
  players know" (`label`) and "No-Intro's name" (`SYSTEMS`) happen to be
  the same, "Game Boy"; for the NES they aren't ("NES" against "Nintendo
  Entertainment System"), so one had to give. The branch uses "NES" in all
  of them. An id (`nes`) would be a sturdier key, with names looked up.
- **`System::reset` is a power cycle.** The NES (and the SNES, Genesis,
  PS1...) has a Reset button that keeps RAM, which some games and test ROMs
  use. The NES core has `Nes::soft_reset`, but nothing in the app can
  reach it.
- **No downcasting.** The headless example wanted system-specific details
  after a run (`serial_output`, `cpu_error`), but a `Box<dyn System>` can't
  give back its concrete type; the example now builds each system itself.
- **The open dialog's extensions** were a list in the desktop frontend.
- **Save transfer** (`save_transfer.rs`) knows only the Game Boy's cores;
  `retroarch::Core` is a Game Boy enum, and an NES save would have been read
  as a Game Boy cartridge.
- **`Loaded.title` comes from the header.** The NES has no title in its
  header; the loader takes the file name, without its tags.

(More below as the app is tried.)
