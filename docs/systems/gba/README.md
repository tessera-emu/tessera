# Game Boy Advance

The Game Boy Advance, Phase 6's third system. Games start, save and have sound,
with or without the handheld's BIOS; the core follows
[the plan](plan.md).

| | |
|---|---|
| **Status** | Playable. Of the 1,543 games in one library, all start on the handheld's BIOS and all but three without it (2026-12-25): [compatibility](compatibility.md), [test ROMs](test-roms.md) |
| **Code** | `systems/gba`; the CPU is `crates/cpu/src/arm7tdmi.rs` |
| **Machines** | Game Boy Advance. Game Boy and Game Boy Color games stay with [the Game Boy core](../gb/README.md) |
| **Games** | `.gba`, `.agb` and `.mb` in the ES-DE folder `gba`; in a `.zip` or `.7z` or not |
| **Firmware** | `gba_bios.bin` (16 KiB), optional. With it a game starts as on the handheld, startup animation and all; without it the core answers the BIOS's calls itself |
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
- The core runs games and test programs: the processor, memory with its
  timing, interrupts, timers, DMA and the picture, drawn dot by dot.
- Saves: battery-backed RAM, Flash (64 and 128 KiB) and EEPROM (512 bytes
  and 8 KiB), the kind found from the save library's name in the game.
  The file is the chip's contents, as other emulators keep it.
- Save states.
- Settings: color correction, frame blending and skipping the BIOS's
  startup.
- Saves go to and from RetroArch's mGBA, VBA-M, gpSP and VBA Next: [saves](saves.md).
- Cheats: GameShark, Action Replay v3 and CodeBreaker codes, encrypted or
  not, and plain memory cheats. A few kinds of code aren't read: the plan
  lists them.
- Cartridge hardware: the clock (it tells this computer's time), the
  light sensor with a setting for how sunny it is, rumble, and the tilt
  sensor and gyroscope on a stick.
- The link cable: two to four games on one device, from the pause
  menu's Link cable page. Two pictures go side by side, three or four in
  a grid, and each player has their own game, save and controller.
  A player can also have no cartridge, in a game that plays from one.
- The Wireless Adapter, for the games that link with it: the same page's
  "Linked by" row puts one on each machine in place of the cable
  (`systems/gba/src/wireless.rs`).
- With no BIOS file, the BIOS's calls are answered by the core
  (`systems/gba/src/bios.rs`): written from what GBATEK says each call
  gives, with none of Nintendo's code, and held to the handheld's BIOS
  call by call: the same answers, registers and cycles. Two games need
  the real one: [compatibility](compatibility.md#known-issues).

## Gaps

The mapper in the two video cartridges past 32 MB, the BIOS's sound
driver in our own BIOS, linking across devices, and downloading a game
over the Wireless Adapter to a machine with no cartridge.
Link play, by cable and by Wireless Adapter, is tested by programs only:
no game has been played linked by hand yet.
[The plan](plan.md) has them in order, with the games that don't start
and what the tests still fail.

## Tests

`tools/fetch-gba-test-roms.sh` fetches the test ROMs into `test-roms/gba`,
each archive pinned by commit and SHA-256. They run on this computer only,
not in CI:

    cargo test --release -p tessera-gba -- --nocapture
    cargo test --release -p tessera-cpu --test arm7tdmi

`TESSERA_GBA_BIOS=file` starts them from the handheld's BIOS, which the
timing tests need; without it those are run but not judged. `TESSERA_GBA_SHOTS=folder` writes each ROM's last picture and two
sheets of them all, for the ones only a look can judge.

A library's worth of games at once, a line of results for each:

    cargo run --release -p tessera-loader --example gba_sweep -- <folder> [bios] [--out pictures]

Each line ends with a fingerprint of the run: its save state, its sound and
its last picture. A change meant only to make the core faster is checked by
running the library before and after it: every fingerprint must match.

`headless` (the same folder) runs one game and says where its processor
is, which is where to start with one that doesn't.
