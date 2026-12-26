# Super Nintendo compatibility

Games checked against the Super Nintendo core, on 2026-12-25: the 1,596
files of one library, each started without the app, and 359 of them set
against bsnes frame for frame. Games with a chip in the cartridge aren't
played yet, and one game has been played in the app.

**How they were checked.** Each file ran for 1,500 frames (25 seconds)
without the app, with Start, A and B pressed in turn, then 300 more twice
over from a save state (`crates/loader/examples/snes_sweep.rs`).

| | Files |
|---|---|
| In the library | 1,596 |
| Turned away: a chip in the cartridge, not yet written | 91 |
| Turned away: no Super Nintendo header (BIOS files and add-on cartridges on their own) | 28 |
| Ran | 1,477 |
| Stopped with an error | 0 |
| Save state played on to a different picture, sound or memory | 0 |
| Ended on a blank, still picture | 62 |
| Made no sound in that time | 319 |
| Wrote a save, of the 405 with a battery | 276 |

The 62 that end blank are 34 public-domain demos and 28 others: copier
and adapter BIOS files, Sufami Turbo games (which need their own
cartridge slot, [not yet](plan.md)), four versions of one hack, and two
games caught at a dark moment with their music playing. bsnes ends on the
same blank picture for all 28. Most of the 319 silent ones are demos,
copier programs and games still on a silent title screen; bsnes is silent
on 318 of them.

**Against bsnes.** The 359 files marked as verified good dumps ran the
same 1,500 frames, with the same buttons on the same frames, here and in
bsnes (its libretro core, the exact picture and sound settings, no
random start-up state), and the last picture and all the sound were
compared. 338 end on the same picture to the pixel. The sound is alike
(a correlation of 0.99 or better) in 345, and the first sound of eight
games looked at starts within 0.1 ms of bsnes's.

The test ROMs were compared the same way: of 130 that draw a picture,
125 are the same to the pixel after 300 frames. The five others are
below.

**What that doesn't show:** a problem later in a game, or one only a
player would notice. No game has been played through, and only one
has been played in the app, briefly, on a handheld. A picture the same as bsnes's is right only where bsnes is.
If you find a problem, please open an issue with the game and where it
happens.

## What still differs

From bsnes, in the 21 games that don't end on its picture:

| Game | What differs |
|---|---|
| King Arthur's World, Super Tennis, Taz-Mania, Jimmy Connors Pro Tennis Tour | A row or a few pixels (under 0.2% of the picture). Super Tennis's is one row of its court, where the game rewrites a table while HDMA reads it |
| Daffy Duck: The Marvin Missions, Kirby's Avalanche, Mortal Kombat 3, Batman Returns, NHL Stanley Cup, Sunset Riders, Ultima: Runes of Virtue II | Under 1% of the picture at the end, the same as bsnes at most moments before it |
| Mario Paint | About 1% of the picture from seven seconds in. Not looked into |
| Arcade's Greatest Hits, WWF WrestleMania: The Arcade Game, Super Alfred Chicken, Izzy's Quest for the Olympic Rings | 2 to 3% at the end. Super Alfred Chicken is a step of a fade apart five seconds in, before any button |
| Shanghai II: Dragon's Eye, The Simpsons: Bart's Nightmare, Where in Time Is Carmen Sandiego?, Biker Mice from Mars, NFL Quarterback Club '96 | A different screen at the end: the game is a frame or more apart from bsnes by then. All five match bsnes for the first six seconds |

None of these has been found to be a fault a player would see: each
plays, and the pictures are both the game's own, some frames apart. They
are listed because the cause isn't known. One known cause: when a single
transfer runs through the end of a field, the buttons for the next frame
are read a frame later here than in bsnes.

From bsnes, in the test ROMs:

| ROM | What differs |
|---|---|
| Peter Lemon's `WaveHDMA` and `StarWars` | This core has the HDMA request timing bsnes gained on 2026-12-02; the libretro core compared against is older. With the older rule both are the same to the pixel |
| undisbeliever's `hdmaen_latch_test_2` | Four lines of 224, at one of the delays it tries |
| undisbeliever's `inidisp_forgot_to_force_blank` | The whole picture is darker here. Not looked into |
| Peter Lemon's `XBandKeyboard` | A few characters (0.08%): it reads a keyboard that isn't there |

Not modeled: the delay bsnes calls `irqLock` after a transfer, which
nothing seen so far needs.
