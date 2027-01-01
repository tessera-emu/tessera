# Sega CD plan

Begun 2026-12-29, on the [decisions](#decisions) as recommended; any can
still change.

**Goal:** the Sega CD and Mega-CD, accurate first, on the
[Genesis core](../megadrive/README.md): the second processor and the
console's keep step as they did, the disc drive answers as the real one
did, every game of the library starts, and it stays within reach of a
handheld.

**Order:** eighth on the [roadmap](../../guide/roadmap.md), then the 32X,
with a plan of its own. The Sega CD goes first because more of it exists
already: the 68000, the disc images and all of the Genesis. The 32X needs a
new processor (the SH-2, twice), which the Saturn and Capcom's CPS-3 use
later.

## What's there already

| Needed | Have |
|---|---|
| A second 68000, at 12.5 MHz | `crates/cpu/src/m68k.rs`, checked against the single-step tests. It runs against a `Bus`, so a second one needs only its own memory |
| The Genesis | `systems/megadrive`: video, sound, controllers, saves, settings, all of it in use by Sega CD games |
| Disc images | `crates/loader/src/disc`: `.chd`, `.cue`, `.ccd`, `.mds`, `.iso`, `.m3u`, audio tracks included, one `Disc` interface |
| Changing discs | The pause menu's Disc row, from the PlayStation |
| CD audio and a drive that seeks | The PlayStation's, to learn from: the drives have little else in common |
| Games to try | 201 entries on the test card, 189 of them `.chd` and 9 playlists. By name, 158 are American, 14 Japanese and 4 European |
| BIOS files | One for each region on the same card, and four later American ones |

## What's new

| Part | What it is |
|---|---|
| The gate array | The registers both processors see: who has which memory, 16 bytes of messages each way, the interrupts, a timer, a stopwatch, and a small aid that colors a font's dots |
| Program memory | 512 KB, the second 68000's. The first sees 128 KB of it at a time, and only while the second is stopped |
| Word memory | 256 KB between them: all of it to one at a time, or half each, swapped at once. In halves, the console sees it a second way, rearranged for tiles, and the second processor sees a dot in each byte |
| The graphics chip | Draws a turned and scaled picture out of a map of 16- or 32-dot stamps into word memory, a line at a time while the processor goes on. *Sonic CD*'s special stages, *Batman Returns*' roads |
| The sound chip (RF5C164) | Eight sampled voices from 64 KB of its own, at 32.55 kHz |
| The disc controller (LC8951) | Puts sectors in 16 KB of its own and hands them on, to either processor, program memory, word memory or the sound chip |
| The drive | A small computer of its own that takes commands and answers 75 times a second: play, seek, pause, the table of contents, and the CD audio's fader |
| Saves | 8 KB in the console that every game shares, and a cartridge with more (Sega's had 128 KB) |

## What proves it

| Question | Passes when |
|---|---|
| Is the hardware right? | Krikzz's *mcd-verificator* passes, apart from a list of failures each with its reason. Genesis Plus GX, BlastEm and Helios were all corrected with it. Its CD controller tests expect one chip version, so real consoles fail some of them too: which version we follow is written down |
| Is the graphics chip right, and as fast? | jvisser's *md-mode1-mcd-asic-test* (CC0-1.0) gives the right picture. Its times are compared with a console's if someone has them |
| Do games play? | Every game in the library starts and runs without the app past its first loading, with a picture of each looked at, and a list of games played is kept |
| Is it fast enough? | Emulation plus drawing under 5 ms a frame on a Snapdragon 865, the roadmap's budget. A Genesis game takes [1.5 to 1.8 ms](../megadrive/compatibility.md#on-a-handheld), and this adds a processor 60% faster than the Genesis's |
| Does everything work? | Each row of [Features](#features) is checked with a game that uses it |
| Is it deterministic? | The session's `replay` example gives the same memory, picture and sound on every playback |

## Decisions

| # | Question | Recommended |
|---|---|---|
| 1 | Its own system, or part of the Genesis? | Its own in the library, `segacd`, shown as "Sega CD", or "Mega-CD" with the Mega Drive's name, with the folders `segacd`, `megacd` and `megacdjp`: that's how players and ES-DE have it. In the code, part of `systems/megadrive`: it's the same console with something plugged in, and a copy would drift |
| 2 | BIOS? | Required, one for each region, by RetroArch's names (`bios_CD_U.bin`, `bios_CD_E.bin`, `bios_CD_J.bin`), found by content too. Games call it all the time, so there's no doing without. No free replacement is known |
| 3 | Which console? | The first model's drive and controller. Where a game needs a later one, that's a setting |
| 4 | How do the two processors keep step? | The second catches up whenever the first touches something they share, and at the end of each line. When the second waits on the first, it runs no further than the first has. Exact where they can see each other, and cheap where they can't |
| 5 | How fast is the drive? | As the real one, loading times included: video and music are timed by it. A faster drive as a setting later, if at all |
| 6 | Where do saves go? | A file for each game, holding the console's 8 KB as it is, which other emulators can take, and so that one game can't fill another's. The cartridge's memory the same way, on by default: some games need more room |
| 7 | Region? | From the disc, which carries it in its first sector, with a setting to override |
| 8 | Sound? | The FM chip, the sampled voices and the CD mixed at the console's balance. The low-pass filter on the sampled voices as the console has it. No smoothing of samples at first |
| 9 | Playing cartridges with a disc ("Mode 1")? | Last, as its own step: a few homebrew games and the sound-replacing hacks use it, and so do the hardware tests, which run from a cartridge |
| 10 | Games for the Sega CD and 32X together? | Six, all of them video. After the 32X |
| 11 | The LaserActive? | Not planned |

## Features

| Feature | How it's played | Checked with |
|---|---|---|
| CD audio and its fader | Nothing to set | Sonic CD |
| Turned and scaled pictures | Nothing to set | Sonic CD's special stages, Batman Returns |
| Video from the disc | Nothing to set | Night Trap, Sewer Shark |
| Several discs | The Disc row in the pause menu | Night Trap, Slam City with Scottie Pippen |
| Saves, in the console and on a cartridge | As other emulators' files | Shining Force CD, and RetroArch's PicoDrive both ways |
| Three regions | By the disc, or a setting | A European game at 50 Hz, a Japanese-only game |
| Light guns, mouse, six buttons | As on the Genesis | Lethal Enforcers |
| The BIOS's own CD player | Start with no disc, from the BIOS's row in Settings › Folders, or with a music CD from the library | An audio disc |
| With every system | Save states, rewind, fast-forward, shaders, cheats, recordings | The app |

## Steps

Each step ends with something that can be checked, and is its own pull
request or a few.

### 0. Groundwork

- [x] `segacd` in the loader: a disc known by the `SEGADISCSYSTEM` in its
  first sector, so that a `.chd` in the wrong folder isn't taken for a
  PlayStation game, with its title, region and serial (2026-12-29)
- [x] The BIOS files listed in Settings (2026-12-29). A game without one
  says which it needs from step 1, when one can start
- [x] The library read (2026-12-29): [what's in it](#the-library)
- [x] The test programs found, with a home that can be pinned (2026-12-29):
  Krikzz took *mcd-verificator* out of their MEGA-PRO repository on
  2026-05-10, but it's in its history, with its source and logs of what a
  real drive and console say to each other
- [x] `tools/fetch-segacd-test-roms.sh`, with its SHA-256 (2026-12-29). The
  graphics chip's test has no build to download, only its source
- [x] An icon of its own, from the front (2026-12-29)

**Done when:** Sega CD games show in the library with their titles, and
starting one says it can't be played yet. They do.

### 1. Two processors

- [x] The Genesis core takes an expansion on its bus, at no cost to a
  cartridge game (2026-12-29): nine test runs, three games and *Virtua
  Racing* give the same frames and sound as the build before, at the same
  speed or a little better
- [x] The second 68000 with program memory, word memory in both layouts, the
  messages, the interrupts and the timer (2026-12-29), in
  `systems/megadrive/src/cd`
- [x] Keeping step, and how much it costs (2026-12-29): 2.0 to 2.2 ms a
  frame on a handheld with a BIOS running and no disc, where a Genesis game
  takes 1.5 to 1.8
- [x] The BIOS draws its opening and says there's no disc (2026-12-29): the
  first consoles' for each region, and the later ones'
- [x] *mcd-verificator*'s memory tests (2026-12-29): everything it tries
  passes but the two tests of the disc controller, which were step 2's and
  pass since it

**Done when:** the BIOS draws its opening screen and says there's no disc, in
all three regions, and the memory tests pass.

#### Notes for this step

Worked out on 2026-12-29 from the Genesis core, ares, jgenesis and
*mcd-verificator*'s source, and written the same day, then set against
*mcd-verificator* itself, which changed four things. They are under "What
the tests showed".

**What the BIOS showed**

- `cargo run --release -p tessera-loader --example segacd_bios -- <bios>
  <u|e|j> [frames] --png out.png --press start@700` starts one with no
  disc. The first consoles' BIOS shows its opening and "Press RESET to open
  the CD tray"; Start brings the CD player. The later ones' player says "NO
  DISC".
- The opening has no logo: that is the graphics chip's, step 3's. The chip
  draws nothing, but it has to take about as long as drawing would before
  it says it is done. The BIOS looks for the console's word to stop only
  while it waits for the chip, and with a chip that is done at once it
  misses the word and runs into word memory it has given away. The time
  here is a guess, five of the processor's clocks a dot.
- A drive that has been reset must say it is stopped until it is told
  something. If its first word is "no disc", the BIOS resets it and starts
  over, every two frames. After the first command, "no disc" to everything
  is enough. That is all of the drive there is so far.
- After Start the console takes word memory back. The second processor
  must have stopped drawing into it by then, which is what the graphics
  chip's time above is for. If it hasn't, it waits there for good and the
  screen stays black.
- The second processor's memory shows at `$020000` while that processor is
  held in reset as well as while the console has its bus.
- The memory on the battery is there, empty and not yet kept.

**What the tests showed**

`cargo run --release -p tessera-loader --example segacd_bios --
test-roms/segacd/mcd-verificator.bin u 900 --png out.png` runs
*mcd-verificator* in the BIOS's place and draws its list. The first run
failed four of the tests that belong here.

- **Word memory (error 20).** The second processor stops on a write to 2M
  word memory the console has, as it does on a read. Nothing is kept for
  later. An interrupt doesn't get it out either.
- **Memory mode (error 25).** The gate array remembers who has the whole
  memory while it is in halves. Going from halves to whole leaves it with
  whoever had it whole last, unless the console gave it over in between.
  In halves the two bits read as "a swap is asked for" and "the console
  has the second half".
- **Timer (error 07).** A timer of *n* asks every *n* + 1 counts.
- **Interrupts (error 0D).** The console reads its request as still
  waiting until the second processor acknowledges it, to the cycle. The
  second processor runs whole instructions and so gets a little ahead, so
  the time of the acknowledgment is kept and set against the console's.
- **Left failing:** "CDC REGS" (error 01) and "CDC INIT" (error 02), the
  disc controller's, for step 2.

**Still to settle**

- Whether the write protection holds for the console's writes too. Here it
  is the second processor's alone, and the tests pass with that.
- What the console reads from word memory the other side has. Here, `$FFFF`.
- The tiled view of a half of word memory, which only its own test has
  tried.
- The reset button: the second processor goes on as it was.

**Where it plugs in**

- A new `systems/megadrive/src/cd/`, held by `Cart` as an
  `Option<Box<Cd>>` with `other_from` at 0. Every read then takes the path
  cartridges with something besides ROM already take, and a plain game's
  reads are left as they are.
- `Cart::run_to` is called on every bus cycle, so it keeps its one check: a
  flag for "has a processor", the SVP's or this one. `word` and `byte` come
  to need `&mut self`, to catch the second side up first.
- `Wires::other_write` puts a byte on both halves of the word. The gate
  array at `$A12000` has to know which half was written.
- The version register's bit 5 is clear with the drive there. A DMA from
  word memory gets each word one late, as the SVP's does.
- `Genesis::sega_cd(bios, region)` starts one, with an example to run it.
  *mcd-verificator* is run with that example and read by eye: there is no
  test that reads its screen yet.

**Keeping step**

- The second side runs up to the first when the first touches the gate
  array, or word memory that is in 1M mode or not its own, and once a line.
  Program memory needs no catching up, since the first sees it only while
  the second is stopped. Nor does 2M word memory the first owns: only the
  first can give it away.
- The second's clock is 12.5 MHz against the master clock's 53.69 (53.20 in
  Europe). Add up the time gone and keep the remainder: the whole clock
  times 12,500,000 overflows 64 bits within hours.
- The second waits when it reaches for 2M word memory it doesn't own, to
  read or to write: put its registers back and run the instruction again
  once the memory comes over. The copy of the registers is only needed
  while the first owns the memory.
- The timer, the stopwatch and the drive count once every 384 of its
  clocks. The drive's 75 a second is 434 of those.

**Memory and registers**

- `$000070` to `$000073` read as `$FFFF` and then the word at `$A12006`.
- `$020000` shows program memory only while the first has the second's bus.
  Otherwise the BIOS is there again.
- Memory mode, written by the first: DMNA 1 gives 2M memory to the second,
  in 1M mode too, where it counts once the memory is whole again; DMNA 0 in
  1M mode asks for a swap. By the second: RET 1 gives 2M memory to the
  first, and a RET that changes clears the request. The first doesn't see
  the priority bits.
- In 1M mode, bank 0 has the even words of the 2M layout and bank 1 the odd
  ones.
- The first's request (level 2) is kept only if the second has that
  interrupt on when it comes.
- These take a byte written to either half: the memory mode, both message
  flags, the timer and the font's colors.

**To watch for**

- The BIOS's opening waits for the graphics chip's interrupt, which is
  step 3's. The chip says it's done here, drawing nothing.
- Before changing the core, keep a build of `headless` from before, to
  compare pictures, sound, states and speed.

**To have at hand:** the three BIOS files, `tools/fetch-segacd-test-roms.sh`,
`tools/fetch-megadrive-test-roms.sh`, and the Retroid for the measurement.

### 2. The disc

- [x] The drive's commands and answers, seeking, and the table of contents
  (2026-12-29), set against the logs of a real drive kept beside
  *mcd-verificator*
- [x] The controller, with its transfers to each place (2026-12-29): every
  test *mcd-verificator* has of it passes, with a data disc in the drive
- [x] CD audio and the fader (2026-12-29): the BIOS plays a disc of two
  tones made for the purpose, at their pitch
- [x] Games to their titles (2026-12-29): ten tried, from the United States
  and Japan, on the first BIOS and a later one. All start, play their music
  and run their openings or demos

**Done when:** the BIOS plays a music CD, and games get to their titles.

#### Notes for this step

**How to run one.** `cargo run --release -p tessera-loader --example
segacd_bios -- bios.bin u 3000 --disc game.chd --png out.png --wav out.wav`
starts the BIOS with a disc in the drive. The BIOS starts a game disc by
itself; a music disc wants `--press start@900` and `--press c@1200` to get
into the player and play.

**The drive**

- It is asked and answers ten digits at a time, 75 times a second, the last
  digit a check on the rest. What it says in each state, and how long it
  takes to get from one to the next, is from the logs: about 70 frames to
  start turning, more to read the table of contents, 13 frames of "stopped"
  after a stop, and a seek that lands three sectors short of where it was
  sent.
- A drive with a disc comes ready by itself after it starts, and one BIOS
  waits for that with no further word. Stopped, it stays stopped until it
  is asked about the disc, as the logs have it. Resume and pause from rest
  send the head to where it last was: that isn't in the logs, and is what
  *Lethal Enforcers* needed.
- It can be told to cross so many turns of the disc and pause there, which
  the BIOS does before a seek with far to go. Step 3 found this one:
  without it the BIOS waited out two ten-second limits, and *Sonic CD* took
  23 seconds from its title to its first zone. It takes 7.
- Each entry of the table of contents takes two frames to come, the first
  twenty.

**The controller**

- A sector's header says it is new until the last of its state is read, and
  the BIOS reads nothing that isn't. Leaving that out was the one thing
  between the BIOS reading a disc and starting it.
- It has a sector sixteen counts, about half a millisecond, after the drive
  answers. BlastEm's source records both times from a Mega-CD 2. Step 5
  found that the order matters, with *Radical Rex*.
- Data moves into memory 128 bytes to a count of the gate array. The tests
  put it under 511 bytes in 854 cycles of the second processor, and nothing
  puts a floor under it.
- A transfer into word memory waits while the console has it.

**Sound from the disc**

- 588 samples of each side from a sector, through the fader, which moves
  one step a sample toward where it is sent, and into the console's sound at
  its own rate. Two sectors are held before any is played.
- It is mixed at half of full. That is a guess until step 3 sets the mix.

**Memory for saves**

- It starts as the BIOS leaves it once it has made it ready: empty, with
  125 blocks free. A console comes that way, and *Sonic CD* stops with a
  message on memory that isn't.

**Still to settle**

- How fast data moves, the fader's step, how long seeks take across a disc,
  and how loud the disc is: none is measured.
- Games that show nothing at all for a long while at their start are seen
  here only by where the processors are. *Shining Force CD* and *Ecco the
  Dolphin* were black at 50 seconds and had their openings at 90.
- No European game has been run: the two in the library aren't games to
  judge by.
- With no disc, *mcd-verificator*'s first test of the controller fails, as
  it has nothing to read.

### 3. Pictures and sound

- [x] The graphics chip (2026-12-29), after BlastEm's, with the time
  BlastEm gives a picture. *Sonic CD*'s special stage and *Batman Returns*'
  road draw
- [x] The sound chip (2026-12-29), after BlastEm's. The BIOS's opening,
  *Final Fight CD*'s hits and the sound of *Sewer Shark*'s video come
  from it
- [ ] The mix and its filters: all three sounds are heard together, but at
  levels nobody has measured, and the filter's corner is a guess
- [x] *Sonic CD* played through a zone and a special stage by hand
  (2026-12-30)

**Done when:** *Sonic CD* plays through a zone and a special stage, with its
sound.

#### Notes for this step

**How to play one.** The example takes `--press right@3000-6000` to hold a
button from one frame to another. *Sonic CD*'s stage select is up, down,
down, left, right, B on its title, and one step up from the first entry is
the special stage's demo.

**The graphics chip**

- A line of the picture is drawn whole once the time for it has passed:
  13 of the second processor's cycles, 2 for each dot the picture is
  shifted, and 9 for each dot but one. That is BlastEm's reading of the
  manual's figure, and nothing here has checked it against a console.
  *md-mode1-mcd-asic-test* would, and needs a cartridge beside the drive,
  which is step 6.
- It draws only while the shared memory is whole and the second
  processor's. Otherwise the time passes and nothing is drawn.
- The lines left and the place of the next line's start count on as lines
  are drawn, and can be read.

**The sound chip**

- One sample of all eight voices at every count of the gate array, 32,552
  a second. When within those 384 cycles a write lands isn't kept.
- The left side is the low half of a voice's balance, as Genesis Plus GX
  and MAME have it. BlastEm has them the other way round.
- A byte of `$FF` isn't played: the byte before it sounds once more while
  the voice goes to its loop.
- The chip's memory reads as `$FF` while the chip is sounding.

**The mix**

- The disc and the sound chip are each added at half of full, and the
  sound chip goes through a low-pass filter with its corner near 8 kHz.
  All three numbers are guesses.

**Speed**

- A Sega CD game takes 2.0 to 2.7 ms a frame on the desk, where step 1 had
  2.0 to 2.2. Video is the slowest.
- The two chips' work is kept out of the routine that calls them. Built
  into it, a Genesis game with no drive at all ran 8% slower, though none
  of this code runs for it.

**Still to settle**

- The levels and the filter, against a console or a recording of one.
- The graphics chip's time, and what it does when the memory changes
  hands under it.
- Whether the sound chip's output keeps all sixteen bits.

### 4. In the app

- [x] Icons, settings, its pages in the guide and here, saves, disc changes,
  the pause menu, and starting the BIOS by itself
- [x] Save states and rewind: the second side alone holds about 860 KB
  of memory, where a whole Genesis has 136, so rewind's length and cost are measured
- [x] The memory cartridge, which decision 6 has on by default
- [x] Each row of [Features](#features) by hand in the app (2026-12-30)
- [x] A music CD from the library (2026-12-30): a disc whose first track is
  music starts the BIOS, whose player reads it

**Done when:** each row of [Features](#features) but Mode 1 is checked.

#### Notes for this step

**How a game starts**

- A Sega CD game is a system of its own to the app, `SegaCd` in
  `systems/megadrive/src/segacd.rs`: the game's discs, the BIOS files found
  so far, and a Genesis with the drive once the right BIOS is there. The
  app hands firmware to a system after making it, so the console can't be
  built with the game. Until it is, the system shows nothing and says which
  BIOS is missing, and the app says so instead of starting.
- The region is the disc's, read from its first sector, unless the setting
  says otherwise. Choosing another builds another console, on that region's
  BIOS, and the saves go with it.
- The settings are the Genesis's without its boot ROM, with the memory
  cartridge.
- A disc change opens the lid: the drive says it is open for a second and a
  half with nothing in it, then closes on the new disc and starts over, as
  it does for a disc put in by hand. A state says which disc is in and how
  long the lid has left.
- With no discs at all, the same system is the console with its drive
  empty. The app starts it from a found BIOS's row in Settings › Folders,
  on that file's region. No other system starts on firmware alone yet.

**Saves**

- A game's save file is the console's 8 KB, then the memory cartridge's
  128 KB, whether or not the cartridge is in the slot. A file of 8 KB alone
  loads, and leaves the cartridge as it is: that is another emulator's.
- The cartridge is Sega's own size, which says 4 at `0x400001`. It has
  its memory on the odd bytes from `0x600000`, and takes writes once bit 0
  of `0x7FFFFF` is set. It comes ready for saves, as the console's memory
  does. The BIOS's page for saves finds it, with 2,045 blocks free.
- With the drive attached, the console's slot is at `0x400000` to
  `0x7FFFFF`. Before this step nothing answered there.
- PicoDrive in RetroArch keeps the console's 8 KB as its `.srm`, so the
  app's import and export take that. Genesis Plus GX writes `.brm` files of
  its own, which the app doesn't look for: one renamed to the game's save
  loads. An empty one that RetroArch wrote is the same, byte for byte, as
  the memory here when new; one with a game's save in it hasn't been tried.
  Its cartridge file is 512 KB where Sega's cartridge has 128, and is
  refused.
- Every game having the console's memory to itself means the BIOS, started
  alone, sees none of them: its page for saves shows its own, empty.

**States and rewind**

- A state is 1,132 KB, where a Genesis game's is 143. Writing one takes
  0.08 ms on the desk, beside a frame's 2.5.
- Ten seconds of rewind, a state every frame, took 6 to 31 MB across seven
  games, where a Genesis game took 1.1. The app keeps twenty seconds at a
  state every other frame, and stops at 128 MB whatever the game, so
  nothing was changed for it.
- The session's `replay` example gives the same memory, picture and sound
  twice over 1,800 frames of random buttons, and plays on the same after a
  rewind, for *Sonic CD*, *Final Fight CD*, *Silpheed*, *Sewer Shark*,
  *Snatcher*, *Shining Force CD* and *The Smurfs* (European, at 50 Hz). It
  takes a folder of firmware now, and says what rewind kept.
- The example's sum of memory was the console's 64 KB alone, which sits
  still while the second processor works, so it matched a rewound state to
  the wrong frame. The second processor's memory and the shared memory are
  regions now, which cheats can search too.

**Checked from the command line, or as it says**

- Three regions: *The Smurfs* starts on the European BIOS at 50 Hz and
  *Earnest Evans* on the Japanese one, each picked by its disc from the
  three on offer.
- Several discs, in the app: *Penn & Teller's Smoke and Mirrors* played to
  where it asks for its second disc, and went on with it once the Disc row
  had put it in and a button was pressed.
- Light guns: *Lethal Enforcers* and *Lethal Enforcers II* hit within two
  dots of the aim with the Justifier. The first reads where the beam is
  in its interrupt, which on a Sega CD comes 12 cycles later, through the
  BIOS's jump in memory, so its shots fell nine dots to the right until
  that was allowed for. *Mad Dog McCree*, *Crime Patrol* and *Who
  Shot Johnny Rock?* take the Menacer, whose timing for cartridges put their
  shots 20 to 45 dots to the right. With timing of their own they hit within
  about 6 dots, but for the right quarter of *Mad Dog McCree*, 10 to the
  right, where the beam's counter jumps. The timing is for American Laser
  Games' discs alone, by their product codes: *Corpse Killer* goes by the
  cartridges'. The menus of *Mad Dog McCree* take only Start, Calibrate the
  joypad's A, and with a Justifier it starts no gun game.
- *Mad Dog II* fell 15 dots left and 18 lines high of the aim until
  calibrated, which no gun's timing accounts for, so the aim is moved for it.
  Its Calibrate measures from a spot 12 dots left of the skull it draws and
  11 above.
- *Corpse Killer*'s crosshair went half as far as the aim. A gun's latch
  waited for the 68000, and so for the end of a DMA, which that game runs
  through most of the picture. The latch is now taken while the DMA runs, and
  the crosshair is within 4 dots and 8 lines of the aim.
- The mouse works in *Dungeon Master II*, *Eye of the Beholder*, *My Paint*,
  *Panic!*, *Rise of the Dragon* and *The Secret of Monkey Island*. Three
  things were in the way. It said it was busy when a game first called on it,
  and *Monkey Island* took that for no mouse. It forgot how far it had gone
  when a game only asked who was there, as *Panic!* does first. *My Paint*
  wants it in the first port, where the BIOS wants a pad, so it goes there
  once the BIOS has started the disc. *Links*, *Mansion of Hidden Souls* and
  *Starblade* list a mouse in their headers, and weren't seen to ask for it.
- All of this was measured without a screen, not with a real mouse or finger.
- Cheats: codes for memory work as on the Genesis. A Game Genie code
  changes a cartridge, which a disc game hasn't got.
- On a handheld, a game started from the library with its BIOS found on
  the card, and ran at full speed: 4.5 ms a frame on average, 8.8 at
  worst, through its opening screens. Nothing more was played there.
- Saves and states are named after the game alone, so a Sega CD game and
  a Genesis or Super Nintendo game of the same name share them. A state
  for another system is refused, but a save would be written over. Many
  games came out on both, so this wants settling for every system.
- The speed test has a Sega CD beside the Genesis: 3.1 times its fixed
  work a frame with both processors spinning, where the Genesis takes 2.1.

### 5. The library

- [x] Every game run, and a picture of each looked at (2026-12-30)
- [x] The ones other emulators had trouble with, by hand: *Radical Rex*,
  *Snatcher*, *Batman Returns*, *Popful Mail*, *Soul Star*,
  *Time Gal*, *Jeopardy!*, *The Adventures of Batman & Robin* (2026-12-30,
  with buttons sent from the command line)

**Done when:** no game in the library has an unexplained fault.

#### Notes for this step

**How to run them all.** `cargo run --release -p tessera-loader --example
snes_sweep -- <folder> --bios <folder> --frames 5400 --out <folder>
--sheets` plays every disc for 90 seconds with Start, A and B pressed in
turn, and puts the last pictures thirty to a sheet.

**The first run** (2026-12-29), over 198 files: none crashed, failed to load
or asked for a BIOS, and every save state replayed the same. Four games that
stopped at their start were fixed after it:

- *MegaRace* and *Dune*: a write by the second processor to a register the
  console reads could be seen a few cycles early. It lands now when the
  console's clock gets there, in the middle of the write's four cycles.
- *Wild Woody*: the disc controller's "ended" flag stayed set when a new
  transfer began.
- *Radical Rex*: the sector came with the drive's answer, and not after it.
  The game's own way of reading takes one sector of a long load, and its
  way of trying again is broken. It starts only because every one of those
  tries fails and the whole load is done again. It starts with a delay of
  14 counts or more and not with 12, so the 16 here is close to the edge.

*Third World War* only looked stopped: it gets to its title after the 90
seconds.

**The second run** (2026-12-30), with those fixes in, on the handheld: again
none crashed, failed to load or asked for a BIOS, every save state replayed
the same, and with eight at once the slowest ran at 166 frames a second.
Every picture was looked at, and each game that ended on a black or odd one
was followed further. **No fault was found that is the emulator's.** What
looked like one:

- *Dragon's Lair*, *Space Ace*, *Flashback* and *Midnight Raiders* are
  paused or skipped along by the run's constant presses, and play without
  them.
- The second discs of *Ground Zero Texas*, *Night Trap* and *Penn & Teller*
  ask for the first.
- *Citizen X*, *Cliffhanger*, *Kids on Site*, *Masked Rider*, *NHL '94* and
  *Wheel of Fortune* play when followed further.
- *Time Cop* (a European beta with dull colors), *The Terminator* and *Heart
  of the Alien* ended on few colors, and play when followed further.
- *ESPN Baseball* shows the same logo twice, which looks like both teams'
  league and wasn't compared with another emulator.

The games other emulators had trouble with were followed for five minutes
each, and all of them get into play. None has been played further, and a
fault later in a game wouldn't show here.

### 6. A cartridge with the drive

- [x] Mode 1: a cartridge starts, and finds the drive beside it
  (2026-12-30)

**Done when:** a homebrew game that plays its music from a disc does so.
None has been tried yet: a small program written for the purpose does. It
starts the drive's own program out of the BIOS, asks it for the second
track, and the track's tone comes out at its pitch.

- *mcd-verificator* run as a cartridge finds the drive at `$400000` and
  passes everything, with a game's disc in.
- The BIOS's horizontal interrupt vector is the gate array's at `$400070`
  too: the test asks for it.
- The disc is the one of the cartridge's name beside it. One that a console
  starts by itself is taken for another game of that name, and left alone.
- Any region's BIOS will do, and the first found is used. A game is made to
  play without the drive, so none is needed.
- The drive's own memory for saves isn't kept: the save file is the
  cartridge's.

## The library

Read on 2026-12-29: 189 images and 9 playlists, and the first sector of
every one could be read. That says nothing of the sectors after it.

- **Region:** the license program every disc starts with is its region's
  own, and a console starts no other. By it, the images and playlists are
  176 American, 14 Japanese and 8 European. The header's region letters
  are wrong or missing on 12: *Snatcher* and *Prince of Persia* (USA) say Japan, and
  *The Smurfs* (Europe) says America.
- **Titles** in the headers are a poor guide ("DISK1", "OVERSEAS TITLE",
  "SEGA SAMPLE PROGRAM"), so games go by their file names.
- **Tracks:** one, with no CD audio, to 95 (*Championship Soccer '94*).

## Risks

| Risk | What we do |
|---|---|
| Two 68000s in step cost too much for a handheld | Measured in step 1. Waiting loops are the first thing to skip, since each processor spends much of its time asking whether the other is done; the numbers go here before anything else is given up |
| Games depend on when the drive answers, not just what | The drive's timing is a table in one place, with the game that showed each number. jgenesis's and Genesis Plus GX's change logs name most of the games |
| Changing the Genesis core breaks its games | The Genesis library's pictures, sound and states are compared before and after each step |
| Later consoles' controllers differ | One is followed and named; the others only where a game asks |

## References

- **Hardware:** Sega's Mega-CD hardware, software and BIOS manuals, and
  Sanyo's LC8950 and LC8951 data sheet, all on Sega Retro; not read yet
- **Code that may be ported, credited:**
  [ares](https://github.com/ares-emulator/ares) (ISC), which the sizes and
  speeds above are from;
  [jgenesis](https://github.com/jsgroth/jgenesis) (GPL-3.0, in Rust), whose
  change log says what broke which game;
  [BlastEm](https://www.retrodev.com/blastem/) (GPL-3.0)
- **Read for behavior only:** Genesis Plus GX and PicoDrive (no commercial
  use) and clownmdemu (AGPL-3.0)
- **Tests:** Krikzz's *mcd-verificator*, at
  [the last commit that had it](https://github.com/krikzz/MEGA-PRO/tree/20c883bc043da2cfed0a5c3a1c93275140283504/mcd-verificator)
  (GPL-3.0 then; the repository is MIT now). It runs from a cartridge or in
  the BIOS's place, for 60 Hz consoles only. Also
  [md-mode1-mcd-asic-test](https://github.com/jvisser/md-mode1-mcd-asic-test)
  (CC0-1.0), and the 240p Test Suite's Sega CD checks
