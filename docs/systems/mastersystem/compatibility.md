# Master System and Game Gear compatibility

Games checked against the core, on 2026-12-29: 510 files of a library for
the Master System and 375 for the Game Gear, and 185 more hacks, homebrew,
prototypes and translations. None has been played through.

**How they were checked.** All on a Mac, without the app:

- Each ran for 1,500 frames (25 seconds) with Start, A and B pressed in
  turn, then 300 more twice over from a save state
  (`crates/loader/examples/snes_sweep.rs`). Every state played on to the
  same picture and sound both times.
- A picture of each game in the main folders was looked at, and those that
  were black, still or silent ran again for longer.
- The games for other controllers were aimed at: *Gangster Town*'s name was
  spelled by shooting its letters, *Woody Pop*, *Galactic Protector* and
  *Super Racing* followed the paddle, and *Great Ice Hockey* and the two
  Sports Pad games the ball.
- Charles MacDonald's test programs for the counters, the interrupts,
  scrolling and sprites show steady, sensible pictures, but there was no
  picture of a real console to set them beside.

**What that doesn't show:** later levels, whether the colors, the speed and
the sound are quite those of a real console, and how a game feels to play.
If you find a problem, please open an issue with the game and where it
happens.

## Boot ROMs

Tried on 2026-12-29, each with *Astro Warrior* and, but for Japan's, *Bubble
Bobble*: the Americas' 1.0 and 1.3, Japan's 2.1, five that go by
Europe's name, and Korea's. Each shows its logo and starts the game. So does the Game
Gear's, with *Columns*. Sega's prototype of 1986 (M404) stays on its logo; it
isn't known what it waits for. The ROM of the shops' display unit isn't a
console's, and doesn't run.

## Two Game Gears

Tried with scripted presses, both consoles playing the same game, on
2026-12-29: *Puyo Puyo* played a match with the same boards on both screens,
*Mortal Kombat II* got to its fighter select for two, *Sonic Drift 2*
offered Versus and one player's choice took both in, and *Columns* started
on both at once. *Baku Baku* and *Pete Sampras Tennis* run linked, but weren't
taken as far as their two-console games.

## Not faults

| Game | What happens |
|---|---|
| *GG Aleste 3* | The copy of its ROM taken from the *Aleste Collection* starts over and over: its call into the sound driver has been changed. It needs a patch |
| *Jornada do Mymo* `[b1]`, *Rodrigo o Resgate* `[a1][o1]`, *Super Futebol* `[b1]` | Bad copies: they stay black. The good ones of the first two run |
| *Sega BASIC Level 3*, *Sega Music Editor* | The SC-3000's, though these two files end in `.sms`. Named `.sc`, they get its keyboard |
| *Wonder Boy III: The Dragon's Trap* | No music on its password screen |

## Known oddities

| Game | What happens |
|---|---|
| *Earthworm Jim* (Brazil) | Pausing while a level loads leaves the screen black. Probably the game's own fault: it hasn't been tried on a console |

## Not opened

In the Master System folder, but not for it: the SC-3000's disks (`.sf7`) and
`.mv`. Its `.sc` files there run as the SG-1000's.
