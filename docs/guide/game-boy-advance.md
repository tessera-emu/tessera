# Game Boy Advance

What Tessera does with Game Boy Advance games, how accurate it is, and the
settings worth knowing.

| | |
|---|---|
| **Plays** | Game Boy Advance games. Game Boy and Game Boy Color games play in [their own core](game-boy.md) |
| **Files** | `.gba`, `.agb` and `.mb`, in a `.zip` or `.7z` or not |
| **BIOS** | Not needed. [With it](#the-bios), games start as on the handheld |
| **Players** | One, or up to four with a link cable or the Wireless Adapter |
| **Games checked** | [Every game in a library of 1,543 starts](../systems/gba/compatibility.md); a short list has been played |
| **Accuracy tests** | [Nearly all pass](#accuracy), with each one that doesn't explained |

## Features

- **Every kind of save:** battery RAM, Flash and EEPROM, kept as other
  emulators keep them, so saves move to and from RetroArch as they are.
- **Cartridges with something extra:** the clock that keeps time while
  you're away, the sunlight sensor (a setting says how sunny it is), rumble,
  and tilt and turning on a stick.
- **Link cable:** two to four games on one screen, each with its own player
  and save. A player with no cartridge can join a game that plays from one.
- **The Wireless Adapter,** for the games that link without a cable.
- **Cheats:** GameShark, Action Replay and CodeBreaker codes.
- **The screen's own colors,** or bright ones, and blending for games that
  flicker a sprite to make it see-through.
- With everything Tessera does for every system: save states, rewind,
  fast-forward, shaders and [more](getting-started.md).

## Accuracy

Emulator authors share test programs that check details of the hardware no
game would show plainly: which cycle an interrupt arrives on, or how long a
copy takes. Tessera's results, last run on 2026-12-25:

| Tests | What they check | Result |
|---|---|---|
| ARM7TDMI single steps | The processor, an instruction at a time | All 2,250,000 |
| jsmolka's gba-tests, ARMWrestler, FuzzARM | The processor, memory and the BIOS | All pass |
| The mGBA suite | Timing, timers, DMA, interrupts, serial and video | 13 of its 14 groups whole |
| NanoBoyAdvance's hardware tests | The picture's timing, interrupts, timers, DMA | 14 of 16 |

What fails: six checks in one group of the mGBA suite, whose expected
numbers can't come from the suite as it's built today, and two hardware
tests their author has since put away as unfit. The
[full results](../systems/gba/test-roms.md) give the reasons and say how to
run them yourself.

Passing tests doesn't prove every game is perfect. Every game in a library
of 1,543 was started and run for 25 seconds, on the handheld's BIOS and
without it; [what that found](../systems/gba/compatibility.md).

## The BIOS

Games play without the handheld's BIOS: Tessera answers what a game asks of
it, and takes the same time over each answer as the handheld's, measured
against it cycle for cycle. Two games in the library checked want the real
one ([which](../systems/gba/compatibility.md#known-issues)).

With the BIOS, a game starts with the handheld's startup animation. Put it in
the [`bios` folder](files.md) as `gba_bios.bin`. Settings › BIOS files says
whether it was found, and switching off **Startup animation** in Settings ›
Systems › Game Boy Advance goes straight to the game.

## Playing together

Open the pause menu's **Link cable** page to add players: each gets a game,
a save and a controller, and the pictures share the screen.
[Saves](saves.md) says where each player's save is kept. **Linked by**
chooses the cable or the Wireless Adapter, for games that came with one. A
player can have no cartridge in a game that shares itself down the cable.

## Settings worth knowing

In Settings › Systems › Game Boy Advance, for every game or for one:

- **Color correction:** the handheld's screen was dim and washed out, and
  games were drawn brighter to make up for it. On shows them as the screen
  did; off shows the colors as they're stored.
- **Frame blending:** mixes each picture with the one before, for games
  that flicker something to make it see-through.
- **Sunlight:** how sunny it is, for the games with a light sensor.

## Not there yet

- Link play hasn't been played by hand yet, by cable or Wireless Adapter:
  it's tested by programs only, so expect problems and please report them.
- Linking across devices: players share one screen for now.
- The e-Reader and its cards, and the cable to a GameCube.
- Downloading a game over the Wireless Adapter to a player with no
  cartridge.
- Two video cartridges larger than 32 MB.
- Sound hasn't been compared with recordings of a handheld.
- [The rest](../systems/gba/README.md#gaps).
