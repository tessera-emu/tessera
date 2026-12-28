# Super Nintendo compatibility

Games checked against the Super Nintendo core, on 2026-12-26: the 1,596
files of one library, each started without the app, and 359 of them set
against bsnes, and eight games from a second library for the chips the
first lacked. Every chip a cartridge was sold with is played; the Super
Game Boy isn't. The Satellaview's downloads have
[a list of their own](satellaview.md#3-straight-in). A game with each chip has been
played in the app, on a handheld. On 2026-12-27 a
[larger library](#a-second-larger-library) of 2,675 files was run on a
desktop and a handheld.

**How they were checked.** Each file ran for 1,500 frames (25 seconds)
without the app, with Start, A and B pressed in turn, then 300 more twice
over from a save state (`crates/loader/examples/snes_sweep.rs`), a game
with a DSP, a Seta chip or a CX4 having its chip's file.

| | Files |
|---|---|
| In the library | 1,596 |
| Turned away: the header names a chip this core doesn't know | 34 |
| Turned away: no Super Nintendo header (BIOS files and add-on cartridges on their own) | 28 |
| Ran, 55 of them with a chip named in the header | 1,534 |
| Stopped with an error | 0 |
| Save state played on to a different picture, sound or memory | 0 |
| Ended on a blank, still picture | 69 |
| Made no sound in that time | 326 |
| Wrote a save, of the 430 with a battery | 298 |

None of the 34 turned away is a game with a chip: they are copiers'
programs, demos and hacks with nonsense where the chip is named, the
Super Game Boy and the Satellaview's BIOS. That library had no game with
an SPC7110, an ST018, a DSP-3, an ST011 or a clock; eight from another
were tried after, [below](#the-chips-that-library-lacked). *Stunt Race
FX* writes its save now: its header's way of saying it has a battery
wasn't read before 2026-12-26.

The 69 that end blank are 34 public-domain demos and 35 others: copier
and adapter BIOS files, Sufami Turbo games (which need their own
cartridge slot, [not yet](plan.md)), four versions of one hack, two
games caught at a dark moment with their music playing, one copy of an
unfinished *Star Fox 2*, and an unlicensed collection of games whose
header names a DSP. bsnes ends on the same blank picture for 29 of
them; the other six, that collection, four BIOS files and a hack whose
headers name a chip, weren't tried in it. Most of the 326 silent ones are
demos, copier
programs and games still on a silent title screen; of the 319 without a
chip, bsnes is silent on 318.

**Against bsnes.** The 359 files marked as verified good dumps ran the
same 1,500 frames, with the same buttons on the same frames, here and in
bsnes (its libretro core, the exact picture and sound settings, no
random start-up state), and the last picture and all the sound were
compared. 349 end on the same picture to the pixel. The sound is alike
(a correlation of 0.99 or better) in 351, and the first sound of eight
games looked at starts within 0.1 ms of bsnes's. For this comparison the
core was built with two of bsnes's rules in place of its own, which are
listed under [what still differs](#what-still-differs).

**The chip games, against bsnes.** The eight Super FX games and the seven
SA-1 games in the library were compared on every one of those 1,500
frames, not only the last, once left alone and once with the buttons.
All fifteen draw bsnes's picture on every frame, the Super FX games with
a third rule of bsnes's in place: its clock for the first Super FX chip.

Eleven games with a DSP or Seta's ST010 were compared the same way, each
chip running its own program in both emulators: *Super Mario Kart*,
*Pilotwings*, *Dungeon Master*, *Top Gear 3000*, *F1 ROC II*, *Ballz 3D*,
*Korean League*, *Lock On*, *Michael Andretti's Indy Car Challenge*,
*Super Bases Loaded 2* and *Suzuka 8 Hours*. Nine draw bsnes's picture
on every frame both ways. *Dungeon Master* differs on one frame of the
1,500 with the buttons. *F1 ROC II*, left alone, differs through its
demonstration race in the last column of pixels on seven lines at the
horizon; the picture is the same whatever speed the chip is given, so
it is the console's timing and not the chip's. All 21 of the library's
files whose header names one of these chips run, and their save states
play on the same: those eleven, seven changed copies of *Super Mario
Kart*, and three files that name a DSP and never use it.

Four games with the newer chips were compared the same way. *Metal
Combat: Falcon's Revenge* (OBC1) and *Mega Man X2* and *X3* (CX4, with
the chip's file in both emulators) draw bsnes's picture on every frame
both ways. *Street Fighter Alpha 2* (S-DD1) shows the same screens on
the same frames, and differs in the sparks of its opening, from 15
seconds in left alone and 12 with the buttons: see
[below](#what-still-differs).

### The chips that library lacked

Eight games from a second library were run against bsnes on 2026-12-26,
each with its chip's file where it needs one.

| Game | Chip | Against bsnes |
|---|---|---|
| Star Ocean | S-DD1 | The same on every one of 2,400 frames, left alone and with the buttons |
| Daikaijuu Monogatari II | S-RTC | The same on every one of 2,400 frames, both ways |
| SD Gundam GX | DSP-3 | The same on every one of 2,400 frames, both ways |
| Momotarou Dentetsu Happy | SPC7110 | Its check program passes; then the same on 9,000 frames of the game with the buttons |
| Super Power League 4 | SPC7110 | Its check program passes; then the same on 9,000 frames |
| Tengai Makyou Zero | SPC7110 and Epson's clock | Its check program passes, both parts; then the same on 15,000 frames, through setting the clock and into the game |
| Hayazashi Nidan Morita Shougi | ST011 | The same screens, a frame apart from 1 second in |
| Hayazashi Nidan Morita Shougi 2 | ST018 | The same on 3,000 frames with the buttons; left alone, 44 frames of its demonstration game differ |

The three SPC7110 games start, on a cartridge with nothing saved, in a
check program of the chip's maker: it tries the registers, the save
memory, the data port, the multiplier and divider, the unpacker and the
clock, and asks for the power to be cut; started again, it checks that
the memory and the clock were kept. All of it passes here, with the
save file carried across as the app carries it. bsnes was taken through
it with its reset button, since its libretro core won't take a save for
this board.

Two faults were found by that and mended. The check stops the clock at
a known time and expects that time after the power was cut; the clock
was put forward by the time away, stopped or not. bsnes's own loading
of a clock does the same, so this is one more thing done differently
from it on purpose. And the SPC7110's product or quotient could be read
on the tick its wait ended, one tick before bsnes has it: *Tengai
Makyou Zero* reads on that tick, and its title's lines turned to another
angle.

The two shogi games aren't the same as bsnes throughout. The ST011
game is a frame ahead of bsnes from its first fade, whatever speed the
chip is given, so that is the console's timing, as with the games
[below](#what-still-differs); with the two a frame apart, the chip's
own part couldn't be compared frame for frame, and its demonstration
game shows the same boards at 17, 22 and 25 seconds. The ST018 game's
demonstration differs on single frames and once for 23, where the
ARM is thinking out a move, and is the same again after: this core runs
that processor an instruction at a time, and bsnes can stop it between
two of an instruction's steps. bsnes's own notes say the chip's timings
are unverified, so neither is known to be right.

The test ROMs were compared the same way: of 130 that draw a picture,
125 are the same to the pixel after 300 frames. The five others are
below.

**What that doesn't show:** a problem later in a game, or one only a
player would notice. No game has been played through. In the app, on a
handheld, one game with no chip and one with each chip have been played
briefly: the chips' files were found in the BIOS folder, the games
looked and sounded right to the player, the two shogi games and *SD
Gundam GX* among them, and *Tengai Makyou Zero*'s check of its save
memory and clock passed across two restarts. A picture the same as bsnes's is right only where bsnes is.
If you find a problem, please open an issue with the game and where it
happens.

## A second, larger library

On 2026-12-27 the same check was run over another library, on a desktop
and on a handheld: one copy of every game sold, in `.7z` files, with
folders of hacks, homebrew, prototypes, translations and Sufami Turbo
games. Each file ran 1,500 frames with the buttons and its sound, then
300 more twice over from a save state, the chips' files in place.

| | Files |
|---|--:|
| In the library | 2,675 |
| Turned away: the header names a chip this core doesn't know | 17 |
| Turned away: no Super Nintendo header | 12 |
| Ran | 2,646 |
| Stopped with an error | 0 |
| Save state played on to a different picture, sound or memory | 0 |
| Ended on a blank, still picture | 53 |
| Made no sound in that time | 331 |
| Wrote a save, of the 1,044 with a battery | 736 |

All 1,781 files in the main folder ran, every game with a chip among
them. The 17 turned away for a chip are hacks, demos and one prototype
with nonsense where the chip is named, as before; the 12 with no header
are the Sufami Turbo's games, which need its cartridge.

**The handheld and the desktop do the same.** Each file's save state,
every sample of its sound and its last picture are folded into one
number, and the handheld (ARM) and the desktop (x86) gave the same
number for all 2,675 files.

**Seven in the main folder ended blank.** *Genghis Khan II*, *Last Bible
III* and *Street Sports: Street Hockey '95* were at a dark moment: each
draws bsnes's picture on every one of 1,800 frames. Not looked into: the
two competition cartridges (*Nintendo Campus Challenge 1992*,
*PowerFest 94*), whose boards hold several games, a timer and switches;
an unlicensed eleven-game collection; and the Super Famicom Box's own
program, which is the hotel cabinet's and not a cartridge's.

**Four games it found faults in,** each now the same as bsnes on every
one of 1,800 frames:

| Game | What was wrong |
|---|---|
| *Derby Stallion 96*, *Sound Novel Tsukuru* | A blank screen. Cartridges with a slot for a Satellaview memory pack wire their third megabyte of ROM to the upper banks, and these were wired as plain ones. *RPG Tsukuru 2* is such a cartridge too, and played before only because it is smaller |
| *Chou Aniki: Bakuretsu Rantou Hen* | A blank screen. It switches NMI on in the vertical blank with a 16-bit store, and writes its own note of the register in the next instruction. NMI came between the two, and the game's NMI routine switched it off for good from the stale note. On the console, as in bsnes, the processor's look at its interrupts finds nothing in the cycle after a write to `$4200` |
| *Desert Strike: Return to the Gulf* | 359 of 1,800 frames differed from bsnes, by the same rule |

The other games that [still differ](#what-still-differs) from bsnes are
as they were with that rule in.

## Known issues

Games that don't play, or play with a fault a player could see. The games
that only differ from bsnes by a frame or a few pixels are under
[what still differs](#what-still-differs).

| Game | What happens |
|---|---|
| *Nintendo Campus Challenge 1992*, *PowerFest 94* | A blank screen. The competition cartridges' boards hold several games, a timer and switches, and aren't emulated |
| *Super 11-in-1* (unlicensed) | A blank screen. Not looked into |
| *Super Famicom Box*'s own program | A blank screen. It's the hotel cabinet's program, not a cartridge's |
| Sufami Turbo games | Not started: they need the Sufami Turbo's own cartridge, [not yet](plan.md#not-yet) |
| The Super Game Boy | Not started: [not yet](plan.md#not-yet). Game Boy games play in their own core |
| The Satellaview's cartridge and downloads | Played since 2026-12-27: the cartridge's file starts in its town, and [285 of 300 downloads](satellaview.md#3-straight-in) show moving pictures |
| *Lethal Enforcers* | Shots land about 50 dots to the right of the aim until the game's own Adjust Aim is used |
| A game with a DSP, a CX4 or one of Seta's chips, without the chip's file | Not started, and says which file it needs ([the files](README.md)) |

## Games played in the app

Briefly, each on a handheld (2026-12-25 and 2026-12-27): a game with no
chip, and one with each chip a cartridge was sold with, the Super FX, the
SA-1, the four DSPs, the CX4, the OBC1, the S-DD1, the SPC7110, both
clocks and Seta's three chips. All started, at full speed, and looked and
sounded right to the player. Among them:

- Tengai Makyou Zero, through its check of the save memory and clock and
  across two restarts
- SD Gundam GX
- Hayazashi Nidan Morita Shougi
- Hayazashi Nidan Morita Shougi 2

Nothing has been played in the app on a desktop yet, and no game has been
played through.

## The controllers

Run on 2026-12-27 with the same presses in both, and the same movement
of the mouse:

| What's plugged in | Game | Frames that differ |
|---|---|---|
| Multitap | *Super Bomberman 2*, a battle with four players | 0 of 3,000 |
| Multitap | *Super Bomberman* | 2 of the first 1,340, then a frame apart |
| Mouse | *Vegas Stakes*, moved and clicked through its menus | 1 of 3,000, the one that differs with pads |
| Mouse | *Pieces*, clicked through to a match | 1 of the first 2,700 |
| Super Scope, held still | *Super Scope 6* | 0 of 2,400 |
| Super Scope, held still | *Yoshi's Safari* | 6 of 2,400, not looked into |
| Super Scope, held still | *T2: The Arcade Game* | 152 of 1,400 |
| Justifier, held still | *Lethal Enforcers* | 0 of 2,400 |

bsnes as built for libretro takes no aim or trigger for a gun, so one
could only be compared pointing at the middle of the picture with
nothing pressed, and the crosshair bsnes paints was left out of the
comparison. Fired here, *Super Scope 6* goes through its menus into a
game and *Lethal Enforcers* marks its shots, about 50 dots to the right
of the aim until its Adjust Aim is used.

Where frames differ it isn't what's plugged in. Each of these games
matches bsnes with two pads, and with the device its pictures are the
same ones a frame apart: the device gives the game a little more to do
each frame, and a game near the end of its frame's time then drops a
frame in one emulator and not the other. *T2*'s opening, with pads, goes
the way bsnes's does with the scope when 420 clocks a frame are taken
from the processor here, and with the scope when 12 are. So this core
and bsnes are a few clocks apart somewhere in those games, which is the
difference still to find under the plain games below. In *Pieces* the
dropped frame leaves the mouse at another of its three speeds, since
the game changes the speed eight times a frame, and the pointer then
goes a different distance.

*Mario Paint* differs from bsnes with pads too, from frame 340: Mario
walks about its title another way. The mouse moves its pointer dot for
dot.

## What still differs

Four things this core does on purpose that the bsnes it was compared
with doesn't. The comparisons above were made with the first two set
bsnes's way, and the Super FX one with the third as well; the core as
built has none of them:

- HDMA is asked for by the rule bsnes gained on 2026-12-02. The libretro
  core compared against is older.
- When a single transfer runs through the end of a field, the buttons
  for the next frame are read a frame later here.
- The first Super FX chip (*Star Fox* and two others) runs from the
  console's clock, as the cartridge does. bsnes gives it a clock of its
  own, a little slower, so those three games drift from it by a frame
  now and then.
- A clock the game has stopped or paused stays where it was while the
  game is off. bsnes puts it forward all the same when it loads one.

A fault found in the processor on the way, in the timing of one
instruction (`XBA`) when an interrupt is waiting, is why eleven games
that differed on 2026-12-25 are now the same.

From bsnes, in the ten games that don't end on its picture:

| Game | What differs |
|---|---|
| F-ZERO, Wings 2: Aces High | A few pixels at the end (under 0.01% of the picture). They first differ 22 and 6 seconds in |
| Mario Paint, Mortal Kombat 3, Batman Returns | Under 1% of the picture at the end. Mario Paint first differs 6 seconds in, Batman Returns 3 seconds in, Mortal Kombat 3 at 23 |
| Battletoads in Battlemaniacs, Natsume Championship Wrestling | 1.5 to 2% at the end, the same as bsnes for the first 17 and 20 seconds |
| Ranma ½: Hard Battle, Where in Time Is Carmen Sandiego? | A different screen at the end: the game is a frame or more apart from bsnes by then. They match bsnes for the first 20 and 24 seconds |
| The Peace Keepers | Draws 239 lines by the end, which the comparison doesn't line up with bsnes's 224. Lined up by hand, the picture is the same |

*Street Fighter Alpha 2* belongs with these. It places its opening's
sparks by a random number made from where the picture's beam is at one
moment, 8 seconds in, and by then this core is two lines of the picture
away from bsnes. The S-DD1 isn't the cause: the game's first unpacked
transfer starts and ends on the same dot in both. The two first part 6
seconds in, by one to three dots at the start of a vertical-blank
interrupt, in a frame where the game is talking to the sound processor;
that is as far as it was followed.

None of these has been found to be a fault a player would see: each
plays, and the pictures are both the game's own, some frames apart. They
are listed because the cause isn't known, and six of them matched on
2026-12-25, so the cause may be new.

From bsnes, in the test ROMs:

| ROM | What differs |
|---|---|
| Peter Lemon's `WaveHDMA` and `StarWars` | This core has the HDMA request timing bsnes gained on 2026-12-02; the libretro core compared against is older. With the older rule both are the same to the pixel |
| undisbeliever's `hdmaen_latch_test_2` | Four lines of 224, at one of the delays it tries |
| undisbeliever's `inidisp_forgot_to_force_blank` | The whole picture is darker here. Not looked into |
| Peter Lemon's `XBandKeyboard` | A few characters (0.08%): it reads a keyboard that isn't there |

The delay bsnes calls `irqLock` is in after a write to `$4200`, where
[two games](#a-second-larger-library) need it. After a transfer bsnes sets
and clears it in the same cycle, so there is nothing there to model.
