# Super Nintendo

What Tessera does with Super Nintendo and Super Famicom games, how accurate
it is, and the settings worth knowing.

| | |
|---|---|
| **Plays** | Super Nintendo and Super Famicom games, 60 Hz and 50 Hz, with any chip a cartridge was sold with, and the [Satellaview](#satellaview)'s downloads |
| **Files** | `.sfc`, `.smc`, `.swc` and `.fig`, and `.bs` for the Satellaview, in a `.zip` or `.7z` or not |
| **BIOS** | None for most games. A few dozen games, with one of nine chips, need [the chip's file](#games-that-need-a-chips-file), and the Satellaview's need [its cartridge's](#satellaview) |
| **Players** | Two, or five with the multitap |
| **Games checked** | [All but 4 of the 1,781 games in one library start](../systems/snes/compatibility.md), on a desktop and a handheld; 359 were set against bsnes |
| **Accuracy tests** | [Every processor test passes](#accuracy); the timing is checked against bsnes, game by game |

## Features

- **Every chip a cartridge was sold with:** the Super FX, the SA-1, the
  DSPs, the CX4, the S-DD1, the SPC7110, the OBC1, Seta's three chips and
  both clocks, each run as the processor it is, not imitated.
- **Clocks that keep time** while you're away, in the two games that have
  one.
- **Saves** kept as other emulators keep them, so they move to and from
  RetroArch as they are.
- **Five players** with the multitap, the **mouse**, and the **Super
  Scope** and **Justifier** light guns, aimed with a mouse, a finger or
  the right stick.
- **Both regions,** by the game or chosen.
- **Cheats:** Game Genie and Pro Action Replay codes.
- With everything Tessera does for every system: save states, rewind,
  fast-forward, shaders and [more](getting-started.md).

## Accuracy

Emulator authors share test programs that check details of the hardware no
game would show plainly. Tessera's results, last run on 2026-12-27:

| Tests | What they check | Result |
|---|---|---|
| 65C816 single steps | The main processor, an instruction at a time, every cycle | All 5,080,400, but for 264 where the tests and the console disagree |
| SPC700 single steps | The sound processor, the same way | All 256,000 |
| gilyon's snes-tests | Both processors, on the whole machine | All pass |
| Peter Lemon's processor ROMs | Both processors, instruction by instruction | All 30 pass |
| Peter Lemon's picture ROMs | Backgrounds, sprites, windows, color math, mode 7, HDMA, the Super FX | 110 of 149 match their reference pictures, 20 of them within a shade; most of the others are explained |

The Super Nintendo has fewer shared tests than the Game Boy or the NES, and
none that times its interrupts to the cycle. So the timing was checked
another way: against [bsnes](https://github.com/bsnes-emu/bsnes), the most
exact Super Nintendo emulator there is, with the same buttons pressed on
the same frames in both.

- Of 359 games with no chip, 349 end on bsnes's picture to the pixel after
  25 seconds.
- 38 games with a chip were compared on every frame, and 33 are the same
  throughout.
- Of 130 test ROMs that draw a picture, 125 match bsnes.

The [full results](../systems/snes/test-roms.md) say what fails and how to
run the tests yourself, and
[compatibility](../systems/snes/compatibility.md#what-still-differs) lists
the games that differ. None of those differences has been found to be
something a player would see.

Passing tests doesn't prove every game is perfect. A library of 2,675
files, one copy of every game sold among them, was started and run for 25
seconds each, and a handheld and a desktop gave the same picture, sound
and memory for every one. Four of the 1,781 games show nothing;
[what that found](../systems/snes/compatibility.md#known-issues).

## Games that need a chip's file

A few cartridges hold a chip whose program isn't in the game's file. Tessera
runs the chip's own program, so it needs that file, in the
[`bios` folder](files.md):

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

The same files named `SNES_dsp1.rom` and so on are found too, and so is a
game's file with the chip's file already joined to its end. Without the
file, the game says which one it wants.

Games with a Super FX, an SA-1, an S-DD1, an SPC7110, an OBC1 or a clock
need nothing: *Star Fox*, *Yoshi's Island*, *Super Mario RPG*, *Kirby Super
Star*, *Star Ocean* and the rest just play.

## Satellaview

The Satellaview was a Super Famicom add-on in Japan that took games from a
satellite broadcast and kept them on memory packs. Those downloads, `.bs`
files, are a system of their own in the library, **Satellaview**, from a
`satellaview` folder.

- **They need the BS-X cartridge's file,** `BS-X.bin`, in the
  [`bios` folder](files.md): the cartridge the add-on came with, whose
  program the downloads call on. `Satellaview_BS-X.sfc` and `BS-X BIOS.sfc`
  are found too. Without it, a download says it needs it.
- **A download starts straight in,** as that cartridge left the console on
  starting it, without a walk through its town first.
- **A magazine starts in the town,** with its pack in the cartridge's
  slot: only the cartridge's own program can show one. Give the cartridge
  a name the first time, then walk up into the house the character
  stands by, choose **Load Stored Data**, and pick the magazine from the
  list.
- **The satellite tells the time and nothing else.** Nothing is
  broadcast any more, so a game that waited for the broadcast's voice or
  music (the SoundLink games) plays without it.
- **Some games follow the broadcast's clock,** which goes at the game's
  pace from the time it starts at. *BS Zelda no Densetsu* was on from 18:00
  to 19:00, for everyone at once: Link can't move before 18:07, as its story
  was being read out, some things happen at set minutes, and play ends at
  about 18:57. *BS F-Zero Grand Prix 2* takes entries for a few minutes
  after 18:00, before its first race.
- **The clock starts** at 18:00 each time a game does, and for *BS Zelda*
  at 18:06:30, so there is next to no wait. **Broadcast clock**, in
  Settings › Systems › Super Nintendo, starts it at another time, for
  every game or for one: later in the hour, or the time it is where you
  are, as some emulators do. It counts the next time a game starts anew;
  a save state keeps its own time.
- ***BS Zelda*'s *Inishie no Sekiban*** keeps a time of its own, so its
  first six minutes or so are a wait whatever the setting:
  [fast-forward](controls.md) through them. Its rooms are black. By one
  fan's account, the graphics came by satellite apart from the download
  and aren't in the files that were kept.
- **Some packs aren't games:** data for a cartridge with a slot, below.
  They show nothing when started by themselves.
- A pack that holds several downloads starts its first.

### Cartridges with a slot

A few Super Famicom cartridges have a slot on top for a memory pack,
which gave the game more to play with: *RPG Tsukuru 2*, *Sound Novel
Tsukuru*, *Same Game*, *SD Gundam G Next*, *Derby Stallion 96* and a few
more. The row shows only while one of those cartridges is running, and
not for a Satellaview download, which has no slot: start the cartridge's
game from the Super Nintendo list, pause, and open Settings › Systems ›
Super Nintendo. Its **Memory pack** row picks one of the Satellaview
games in the library, or None, with the packs named like the game
first. The pack goes in the next time the game starts, and the choice is
that game's own.

## Controllers

Settings › Systems › Super Nintendo › **Controllers** says what's plugged
in, for every game or for one:

- **Two pads,** as most games want.
- **Multitap, five players:** four pads in the second port.
- **Mouse,** for *Mario Paint* and the games that take one. It moves as far
  as whatever points at the picture does: a mouse, a finger or the right
  stick. B or a click is its left button and A its right.
  A computer's mouse belongs to the game until you pause (Esc).
- **Super Scope** and **Justifier:** aimed the same way. A click, a tap or
  R fires. On the Super Scope, L is Cursor, Select is Turbo and Start is
  Pause.

## Settings worth knowing

In Settings › Systems › Super Nintendo, for every game or for one:

- **Region:** Auto goes by the game. A game made for 60 Hz runs slow on a
  50 Hz console, and some refuse to start on the wrong one.
- **Crop overscan:** a few games draw 239 lines where most draw 224. This
  hides the extra ones, so the picture keeps one size.
- **Broadcast clock:** the time it is on the satellite when a
  [Satellaview](#satellaview) game starts.

## What it needs

A processor with a fast core: a Snapdragon 855 or later in a handheld, or
most computers of the last ten years. A device whose cores are all small
ones doesn't play the Super Nintendo at full speed.
[What Tessera needs](requirements.md) has the measurements.

## Not there yet

- The multitap and the light guns haven't been played by hand
  yet: they're checked against bsnes by programs only, so expect problems
  and please report them.
- Only one Justifier can be plugged in, not the second that chains to it.
- *Lethal Enforcers* puts its shots to the right of the aim until its own
  Adjust Aim is used.
- The Satellaview has hardly been played by hand yet: it is checked by
  programs, against the BS-X cartridge's own way of starting each
  download. Of 300 downloads in one library 285 show moving
  pictures; [the plan](../systems/snes/satellaview.md) lists the rest.
  What a game writes to a memory pack in its slot is kept with that game's
  save, whichever pack is in.
- The Super Game Boy as a cartridge (Game Boy games play in
  [their own core](game-boy.md), with Super Game Boy colors and borders),
  the Sufami Turbo and MSU-1.
- The two competition cartridges, *Nintendo Campus Challenge 1992* and
  *PowerFest 94*.
- Sound hasn't been compared with recordings of a console.
- [The rest](../systems/snes/README.md#gaps).
