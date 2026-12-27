# Super Nintendo compatibility

Games checked against the Super Nintendo core, on 2026-12-26: the 1,596
files of one library, each started without the app, and 359 of them set
against bsnes. Of the chips in cartridges, the Super FX, the SA-1, the
DSPs and Seta's ST010 and ST011 are played and the others aren't yet.
One game has been played in the app, and none with a chip.

**How they were checked.** Each file ran for 1,500 frames (25 seconds)
without the app, with Start, A and B pressed in turn, then 300 more twice
over from a save state (`crates/loader/examples/snes_sweep.rs`), a game
with a DSP or a Seta chip having its chip's file.

| | Files |
|---|---|
| In the library | 1,596 |
| Turned away: a chip in the cartridge, not yet written | 45 |
| Turned away: no Super Nintendo header (BIOS files and add-on cartridges on their own) | 28 |
| Ran, 46 of them with a chip | 1,523 |
| Stopped with an error | 0 |
| Save state played on to a different picture, sound or memory | 0 |
| Ended on a blank, still picture | 65 |
| Made no sound in that time | 323 |
| Wrote a save, of the 427 with a battery | 296 |

The 65 that end blank are 34 public-domain demos and 31 others: copier
and adapter BIOS files, Sufami Turbo games (which need their own
cartridge slot, [not yet](plan.md)), four versions of one hack, two
games caught at a dark moment with their music playing, one copy of an
unfinished *Star Fox 2*, and an unlicensed collection of games whose
header names a DSP. bsnes ends on the same blank picture for 29 of
them; the other two, that collection and a copier's BIOS whose header
names a Super FX, weren't tried in it. Most of the 323 silent ones are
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
Kart*, and three files that name a DSP and never use it. No game with a
DSP-3 or an ST011 was there to try.

The test ROMs were compared the same way: of 130 that draw a picture,
125 are the same to the pixel after 300 frames. The five others are
below.

**What that doesn't show:** a problem later in a game, or one only a
player would notice. No game has been played through, and only one
has been played in the app, briefly, on a handheld. A picture the same as bsnes's is right only where bsnes is.
If you find a problem, please open an issue with the game and where it
happens.

## What still differs

Three things this core does on purpose that the bsnes it was compared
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

Not modeled: the delay bsnes calls `irqLock` after a transfer, which
nothing seen so far needs.
