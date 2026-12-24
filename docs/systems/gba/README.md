# Game Boy Advance

The Game Boy Advance, Phase 6's third system. It can't play games yet: the
loader and the library know its games, and the core follows
[the plan](plan.md).

| | |
|---|---|
| **Status** | Not playable. Games show in the library with their titles, and starting one says they can't be played yet (2026-12-24) |
| **Code** | `systems/gba`; the CPU will be in `crates/cpu/src/arm7tdmi.rs` |
| **Machines** | Game Boy Advance. Game Boy and Game Boy Color games stay with [the Game Boy core](../gb/README.md) |
| **Games** | `.gba`, `.agb` and `.mb` in the ES-DE folder `gba`; in a `.zip` or `.7z` or not |
| **Firmware** | `gba_bios.bin` (16 KiB), optional: the plan is a free BIOS built in for when it's missing |
| **Players** | One so far; up to four linked machines are in the plan |

## What works

- A game's header is read: its title, four-letter game code, maker and
  version, and whether the header's checksum is right. Every one of the 1,543
  games in one library gave a title and a right checksum.
- Games in a `gba` folder (or `Game Boy Advance`, `Nintendo - Game Boy
  Advance`) show in the library under Game Boy Advance, hashed whole, as
  No-Intro lists them.
- The buttons (L and R among them), the BIOS file and the frame rate
  (16,777,216 ÷ 280,896, about 59.7275 a second) are known to the app, so the
  system has its settings page.

## Gaps

Everything else: the processor, memory, picture, sound, saves and the link
cable. [The plan](plan.md) has them in order.

## Tests

`tools/fetch-gba-test-roms.sh` fetches the test ROMs into `test-roms/gba`,
each archive pinned by commit and SHA-256. Nothing runs them yet.
