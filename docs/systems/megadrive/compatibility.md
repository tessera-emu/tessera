# Genesis / Mega Drive compatibility

Games checked against the Genesis core, on 2026-12-29: the 1,177 files of
one library, each started without the app, and the ones that went wrong
looked into one at a time. Eight have been [played in the
app](#played-in-the-app); none has been played through.

**How they were checked.** Each file ran for 1,500 frames (25 seconds)
without the app, with Start, A and B pressed in turn, then 300 more twice
over from a save state (`crates/loader/examples/snes_sweep.rs`).

| | Files |
|---|---|
| In the library | 1,177 |
| 32X games, which this core isn't for | 34 |
| Turned away otherwise: an empty file, and a copy whose header is garbage | 2 |
| Ran | 1,141 |
| Stopped with an error | 0 |
| Save state played on to a different picture, sound or memory | 0 |
| Ended on a still picture of one or two colors | 54 |

## Played in the app

By hand, for a minute to a quarter of an hour each, on 2026-12-29:

| | On | |
|---|---|---|
| *Sonic the Hedgehog 2* | Retroid | Plays well |
| *Sonic the Hedgehog 3* | Retroid | Plays well; its save is there after a restart |
| *Virtua Racing* | Retroid | Plays well |
| *Spider-Man: The Animated Series* | Retroid | Plays well |
| *Lethal Enforcers* | Retroid | Shot left of the aim; fixed, and right since |
| *Lethal Enforcers II* | Retroid | Hits where it's aimed |
| *Richard Scarry's Busytown* | Retroid, Mac | With the mouse. The pointer strayed from the player's; fixed, and right since on the Retroid |
| *Aladdin* | Mac | Started, for under a minute |

The sound seemed right by ear.

## The 54

Most are nothing wrong. What's left is the files' own doing:

| | Files | |
|---|---|---|
| Fine | 20 | Demos and programs of one or two colors, a black moment between two screens, and four Sonic hacks caught there |
| Fixed since | 1 | *Sonic Remix*, a hack ([below](#what-the-library-found)) |
| Mega CD and LaserActive BIOS files | 9 | They need the disc drive |
| *Pro Action Replay* and *Pro Action Replay 2* | 2 | They need a game on top |
| Bad copies | 7 | *Star Control* [a2][x], *Olympic Gold* [a1] and *NHLPA Hockey '93* [h2C] fail their own checks; *Davis Cup World Tour Tennis 2* [b1] and *Funnyworld* [b1] are marked bad; *Super 1998 Sonic 6* runs into its own pictures; the *Hoax BIOS* is a joke |
| Hacks that crash or refuse themselves | 7 | Four of *Sonic 2 Delta II* and *Sonic 2 Ultimate* [a2] stop at their own crash handler: V1.0 reads a word from an odd address, which a 68000 won't do. *Splats the Rabbit* and *Sonic 2 Omega* have a wrong checksum, and show the red screen the games keep for that |
| Homebrew written on an emulator | 6 | *Joystick Test Program*, *FM Editor*, and Flavio's *DMA Test* and *GYM Player* set the video chip's upper registers before its Genesis mode, when the chip doesn't take them. *SGCC Demo 3* and *ST Dream* wait for the wrong bit to say the Z80's bus is theirs |
| Waiting for a cable | 1 | The *Comms Link* test |
| Not settled | 1 | *Segaleks* waits for the vertical interrupt's flag to clear with that interrupt off. Here it never does |

*Mega Man: The Wily Wars* [f2] plays, but whoever changed that copy took
the code that saves out of it.

## What the library found

Every one of these is fixed.

| What was wrong | Games |
|---|---|
| A controller port reported its select line falling without being asked to, which froze the video chip's counters | *Ecco: The Tides of Time*, *Ecco Jr.*, *The Magic School Bus*, *Richard Scarry's Busytown*, *Spider-Man*, *Dominus*, *Young Indiana Jones* [h2C] |
| The Z80 finished its instruction before it let go of its bus | *Winter Olympics: Lillehammer '94* [h1C] |
| *Virtua Racing*'s processor lacked an instruction, and read its ROM too fast | *Virtua Racing* |
| Cartridges that check for a chip of their own weren't listed | *A Bug's Life*, *Pocket Monsters*, *Rockman X3*, *The King of Fighters '98* |
| A console built into a joystick switches its games by a read | Both Play TV ROMs |
| Codemasters' serial memories are on the bus's other half | *Micro Machines 2*, *'96* and *Military*, *Brian Lara Cricket* and *'96*, *Shane Warne Cricket* |
| The Justifier went on saying what it was when asked for its trigger | *Lethal Enforcers*, *Lethal Enforcers II* |
| The factory left a mark in the serial memory that the game needs and never writes, so it saved nothing | *Brian Lara Cricket* |
| A file of an odd length was filled out with the wrong byte | *Sonic Remix* (a hack) |

## Saves

161 files have a memory to save to. Each was run, its save kept and given
back on a fresh start, and again with the save spoiled. The games with a
battery that had written theirs found it as they left it (four change a few
bytes at each start), and mended a spoiled one. *Sonic the Hedgehog 3* shows the zone it was left in.

Of the games with a serial memory, all but two were seen to write it and
read it back. *Greatest Heavyweights*, both *NFL Quarterback Club* games,
*Rings of Power* and *Brian Lara Cricket* had to be played to a save first.
*Wonder Boy in Monster World* and its Brazilian version, *Turma da Mônica na
Terra dos Monstros*, save at an inn, and neither was played that far. Both
read theirs, which uses the same two wires.

Saves were moved to and from RetroArch too ([how they fared](saves.md#retroarchs-cores)).

## The hard cases

[Genesis Plus GX's change log](https://raw.githubusercontent.com/ekeeke/Genesis-Plus-GX/master/HISTORY.txt)
names the games that needed the video chip, the interrupts or the DMA timed
just so. The sixty or so of them in the library were run on 2026-12-29, for
about a minute left alone and a minute with buttons pressed, and sixteen
pictures of each were looked at. None froze, and no picture was wrong. Two
that looked odd, the green sides of *Mega Man: The Wily Wars*' opening and
the dark figure on *Skitchin*'s status screen, are the same in Genesis Plus
GX.

That isn't all of it:

- Some of the hard spots are deep in a game, and weren't reached, such as the second
  boss of *The Adventures of Batman & Robin*, the end of *Fatal Labyrinth*,
  the bonus stage of *Sonic 3D Blast*, and stage 2 of *Bugs Bunny in Double
  Trouble*.
- A line that flickers for a frame can fall between two pictures.
- The games named for their sound weren't listened to.
- Not in the library: *Double Dragon II*, *Gouketsuji Ichizoku*, *Madou
  Monogatari I*, *Mamono Hunter Youko*, *Panorama Cotton*, *Power Athlete*,
  *Super Airwolf* and *Yuu Yuu Hakusho*.

## Controllers

| | Checked with |
|---|---|
| Six and three buttons | The library |
| Sega tap | *NBA Jam* and *Gauntlet 4* with four players, *Mega Bomberman*'s eight-player demo |
| 4 Way Play | *NBA Live 95*, which shows four pads |
| J-Cart | *Micro Machines 2* races four cars; its extra pads weren't told apart |
| Mouse | *Richard Scarry's Busytown*, *Cannon Fodder*, *Populous II*, *Shanghai II* and *Lemmings 2*: the pointer goes as far as the player's does. *Busytown* halves what the mouse says and drops the odd one, so it is told twice as much. *Jimmy White's Whirlwind Snooker*, *Wacky Worlds* and *Body Count* read the mouse, but weren't played far enough to see it move anything |
| Menacer | The six-game cartridge: the sight is on the aim, and shots count. *Body Count* starts |
| Justifier | *Lethal Enforcers II* hits where it's aimed; the first game within eight dots, as it reads the beam while it moves |

*NBA Jam* sees one player with the 4 Way Play and four with the tap.

## Regions, and the rest

*Streets of Rage 2* and *Gunstar Heroes* refuse a Japanese or a European
console, as they should. *Castlevania: The New Generation* and
*Probotector* run at 50 Hz. *Sonic the Hedgehog 2*'s two-player game has its
448-line picture, and *Sonic & Knuckles* on top of it has Knuckles in it. An
Action Replay code gives it 99 lives.

## On a handheld

A Retroid with a Snapdragon 865, without the app: the time a frame takes,
on its fastest core and on a middle one. The budget is 5 ms.

| | Fastest | Middle |
|---|---|---|
| *Sonic the Hedgehog* | 1.5 ms | 1.9 ms |
| *Sonic the Hedgehog 2* | 1.8 ms | 2.1 ms |
| *Super Street Fighter II* | 1.6 ms | 1.8 ms |
| *Virtua Racing* | 2.7 ms | 3.1 ms |
| Overdrive | 3.3 ms | 3.7 ms |
| Overdrive 2 | 3.1 ms | 3.6 ms |
