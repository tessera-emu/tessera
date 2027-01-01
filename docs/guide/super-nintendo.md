# Super Nintendo

How Super Nintendo and Super Famicom games play in Tessera: features, accuracy
and useful settings.

| | |
|---|---|
| **Plays** | Super Nintendo and Super Famicom games, 60 Hz and 50 Hz, with any chip a cartridge was sold with, and the [Satellaview](#satellaview)'s downloads |
| **Files** | `.sfc`, `.smc`, `.swc` and `.fig`, and `.bs` for the Satellaview, zipped (`.zip`, `.7z`) or not |
| **BIOS** | None for most games. A few dozen games, with one of nine chips, need [the chip's file](#games-that-need-a-chips-file), and the Satellaview's need [its cartridge's](#satellaview) |
| **Players** | Two, or five with the multitap |
| **Games checked** | [All but 4 of the 1,781 games in one library start](../systems/snes/compatibility.md), on a desktop and a handheld; 359 were compared with bsnes |
| **Accuracy tests** | [Every processor test passes](#accuracy); the timing is checked against bsnes, game by game |

## Features

- **Every chip a cartridge was sold with:** the Super FX, the SA-1, the DSPs,
  the CX4, the S-DD1, the SPC7110, the OBC1, Seta's three chips and both clocks,
  each emulated as a real processor.
- **Clocks that keep time** while you're away, in the two games that have
  one.
- **Saves** in the same format as other emulators, so they move to and from
  RetroArch without converting.
- **Five players** with the multitap, the **mouse**, and the **Super
  Scope** and **Justifier** light guns, aimed with a mouse, a finger or
  the right stick.
- **Both regions,** chosen by the game or by you.
- **Cheats:** Game Genie and Pro Action Replay codes.
- The features every system has: save states, rewind, fast-forward, shaders and
  [more](getting-started.md).

## Accuracy

Emulator developers share test programs that check small details of the
hardware, which are hard to see in a game. Tessera's results, last run on
2026-12-27:

| Tests | What they check | Result |
|---|---|---|
| 65C816 single steps | The main processor, an instruction at a time, every cycle | All 5,080,400, but for 264 where the tests and the console disagree |
| SPC700 single steps | The sound processor, the same way | All 256,000 |
| gilyon's snes-tests | Both processors, on the whole machine | All pass |
| Peter Lemon's processor ROMs | Both processors, instruction by instruction | All 30 pass |
| Peter Lemon's picture ROMs | Backgrounds, sprites, windows, color math, mode 7, HDMA, the Super FX | 110 of 149 match their reference pictures, 20 of them within a shade; most of the others are explained |

The Super Nintendo has fewer shared tests than the Game Boy or the NES, and none
that times its interrupts to the cycle. So the timing was checked another way,
by comparing with [bsnes](https://github.com/bsnes-emu/bsnes), a very accurate
Super Nintendo emulator, with the same buttons pressed at the same moments in
both.

- Of 359 games with no chip, 349 end on bsnes's picture to the pixel after
  25 seconds.
- 38 games with a chip were compared on every frame, and 33 are the same
  throughout.
- Of 130 test ROMs that draw a picture, 125 match bsnes.

The [full results](../systems/snes/test-roms.md) say what fails and how to run
the tests yourself, and
[compatibility](../systems/snes/compatibility.md#what-still-differs) lists the
games that differ. As far as we know, a player wouldn't notice any of the
differences.

Passing these tests doesn't mean every game is perfect. 2,675 files, including a
copy of every game sold, were started and run for 25 seconds each, with the same
result on a handheld and a desktop. Four of the 1,781 games show nothing
([details](../systems/snes/compatibility.md#known-issues)).

## Games that need a chip's file

A few cartridges hold a chip whose program isn't in the game's file. Tessera
runs the chip's own program, so it needs that file, in the [BIOS
folder](files.md):

| Chip | File | Games |
|---|---|---|
| DSP-1, DSP-1B | `dsp1.rom` or `dsp1b.rom` (either will do) | *Super Mario Kart*, *Pilotwings* and most others with a DSP |
| DSP-2 | `dsp2.rom` | *Dungeon Master* |
| DSP-3 | `dsp3.rom` | *SD Gundam GX* |
| DSP-4 | `dsp4.rom` | *Top Gear 3000* |
| CX4 | `cx4.rom` | *Mega Man X2*, *Mega Man X3* |
| ST010 | `st010.rom` | *F1 ROC II: Race of Champions* |
| ST011 | `st011.rom` | *Hayazashi Nidan Morita Shougi* |
| ST018 | `st018.rom` | *Hayazashi Nidan Morita Shougi 2* |

The same files named `SNES_dsp1.rom` and so on are found too, and so is a game's
file with the chip's file already joined to its end. Without the file, Tessera
tells you which one the game needs.

Games with a Super FX, an SA-1, an S-DD1, an SPC7110, an OBC1 or a clock need no
extra file: *Star Fox*, *Yoshi's Island*, *Super Mario RPG*, *Kirby Super Star*,
*Star Ocean* and the rest work as they are.

## Satellaview

The Satellaview was a Super Famicom add-on in Japan that took games from a
satellite broadcast and kept them on memory packs. Those downloads, `.bs`
files, are a system of their own in the library, **Satellaview**, from a
`satellaview` folder.

- **They need the BS-X cartridge's file,** `BS-X.bin`, in the [BIOS
  folder](files.md): the cartridge the add-on came with, whose program the
  downloads use. `Satellaview_BS-X.sfc` and `BS-X BIOS.sfc` are found too.
  Without it, a download says it needs it.
- **A download starts straight in,** without walking through that cartridge's
  town first.
- **A magazine starts in the town,** with its pack in the cartridge's
  slot: only the cartridge's own program can show one. Give the cartridge
  a name the first time, then walk up into the house the character
  stands by, choose **Load Stored Data**, and pick the magazine from the
  list.
- **There's no broadcast any more,** so games that used its voice or music (the
  SoundLink games) play without them.
- **Some games follow the broadcast's clock,** because everyone played at the
  same time. *BS Zelda no Densetsu* was broadcast from 18:00 to 19:00: Link
  can't move before 18:07, while the story was read out, and play ends at about
  18:57. *BS F-Zero Grand Prix 2* takes entries for a few minutes after 18:00,
  before its first race.
- **The clock starts** at 18:00 each time a game does, or at 18:06:30 for *BS
  Zelda*, to skip most of the wait. To start it at another time, change
  **Broadcast clock** in Settings › Systems › Super Nintendo, then restart the
  game. A save state keeps its own time.
- ***BS Zelda*'s *Inishie no Sekiban*** has its own clock, so you always wait
  about six minutes at the start. You can [fast-forward](controls.md) through
  it. Its rooms are black, probably because their graphics were broadcast
  separately and weren't preserved.
- **Some packs aren't games:** data for a cartridge with a slot, below.
  They show nothing when started by themselves.
- A pack that holds several downloads starts its first.

### Cartridges with a slot

A few Super Famicom cartridges have a slot on top for a memory pack, which gave
the game more to play with: *RPG Tsukuru 2*, *Sound Novel Tsukuru*, *Same Game*,
*SD Gundam G Next*, *Derby Stallion 96* and a few more. To put a pack in:

1. Start the cartridge's game from the Super Nintendo list, and pause it.
2. Open Settings › Systems › Super Nintendo.
3. In **Memory pack**, pick one of the Satellaview games in your library, or
   None. The row shows only while a cartridge with a slot is running.
4. Restart the game.

Each game remembers its own pack.

## Controllers

Settings › Systems › Super Nintendo › **Controllers** says what's plugged
in, for every game or for one:

- **Two pads,** as most games want.
- **Multitap, five players:** four pads in the second port.
- **Mouse,** for *Mario Paint* and the games that take one. Move it with a
  mouse, a finger or the right stick. B or a click is its left button and A its
  right. A computer's mouse belongs to the game until you pause (Esc).
- **Super Scope** and **Justifier:** aimed the same way. A click, a tap or
  R fires. On the Super Scope, L is Cursor, Select is Turbo and Start is
  Pause.

## Useful settings

In Settings › Systems › Super Nintendo, for every game or for one:

- **Region:** Auto goes by the game. A game made for 60 Hz runs slow on a
  50 Hz console, and some refuse to start on the wrong one.
- **Crop overscan:** a few games draw 239 lines where most draw 224. This
  hides the extra ones, so the picture keeps one size.
- **Broadcast clock:** the time it is on the satellite when a
  [Satellaview](#satellaview) game starts.

## What it needs

A Snapdragon 845 or Unisoc T618 in a handheld (a Snapdragon 855 is better), or
most computers from the last ten years. Budget phones with only small cores are
too slow. See [What Tessera needs](requirements.md).

## Not there yet

- The multitap and the light guns have only been tested automatically, not by a
  player. Please report any problems.
- Only one Justifier can be plugged in, not the second that chains to it.
- *Lethal Enforcers* puts its shots to the right of the aim until its own
  Adjust Aim is used.
- The Satellaview has mostly been tested automatically. Of 300 downloads in one
  library 285 show moving pictures; [the plan](../systems/snes/satellaview.md)
  lists the rest. What a game writes to a memory pack in its slot is kept with
  that game's save, whichever pack is in.
- The Super Game Boy as a cartridge (Game Boy games play in
  [their own core](game-boy.md), with Super Game Boy colors and borders),
  the Sufami Turbo and MSU-1.
- The two competition cartridges, *Nintendo Campus Challenge 1992* and
  *PowerFest 94*.
- Sound hasn't been compared with recordings of a console.
- [The rest](../systems/snes/README.md#gaps).
