# TurboGrafx-16 and PC Engine

NEC's PC Engine (1987), the TurboGrafx-16 in North America, with the
SuperGrafx and the CD add-on. Its games show in the library, and none plays
yet: starting one says so. The [plan](plan.md) has the steps.

| | |
|---|---|
| **Status** | Started (2026-12-31) |
| **Code** | `systems/pcengine` |
| **Games** | `.pce`, and `.sgx` for the SuperGrafx, in a `.zip` or `.7z` or not, in the ES-DE folders `pcengine`, `tg16` and `supergrafx`; CD games in `pcenginecd` and `tg-cd` |
| **Firmware** | None for cards. A CD game needs a System Card: `syscard3.pce` |
| **Players** | Five |

## How games are told apart

- **A card says nothing of itself.** It's found by its file name, and known
  by the CRC-32 of its own bytes: without the 512-byte header a copier
  wrote, and without the few stray bytes some copies end with.
- **A SuperGrafx game** is known by its name (`.sgx`, or `(SGX)`), or by its
  CRC-32 from Geargrafx's list. Many copies are in no list.
- **A CD** says "PC Engine CD-ROM SYSTEM" in the second sector of its first
  data track, whatever folder it's in. Its title there is mostly "SAMPLE
  PROGRAM", so the file's name is used.

## The library it's built against

Read on 2026-12-31: 1,296 files of cards, 1,064 of them different, and 11
CDs. All are recognized. Going by where each says it starts:

- 1,047 are the right way round, including every one in the `tg16` folder.
- 8 have their data lines swapped, as an American card's are when it's
  copied as it is.
- 9 are damaged copies that start nowhere, one of them a `.zip` with the
  wrong name.
- Seven files are SuperGrafx games, *Darius Plus* among them, which plays
  on both.
