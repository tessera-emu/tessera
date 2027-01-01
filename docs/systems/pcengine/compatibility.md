# TurboGrafx-16 and PC Engine compatibility

Cards checked against the core, on 2026-12-31: the 94 American games of one
collection, and 1,202 files of another, with every known copy of each game,
homebrew and hacks among them. A few were
played by hand.

**How they were checked.** All on a Mac, without the app:

- Each ran for 2,400 frames (40 seconds) with Run, I and II pressed in turn,
  then 300 more twice over from a save state
  (`crates/loader/examples/snes_sweep.rs`). All 1,289 but the SuperGrafx's
  played on to the same picture and sound both times.
- A picture of each of the 318 games that have an archive of their own was
  looked at after 30 seconds, and those that were black, still or silent ran
  again for longer.
- The SuperGrafx's six archives ran the same way, each with its picture looked
  at twice and a minute of random buttons played back.
- 23 cards were played with random buttons for a minute, then again from the
  recording, and after a rewind: each did exactly the same.

**What that doesn't show:** later levels, whether the colors and the sound
are quite those of a real console, and how a game feels to play. If you find
a problem, please open an issue with the game and where it happens.

## CD games

Eleven discs so far, on 2026-12-31, each for two and a half minutes with
System Card 3.0: *The Addams Family*, *Akumajou Dracula X*, *Brandish*, *Buster
Bros.*, *Dungeon Explorer II*, *Fighting Street*, *Garou Densetsu 2*, *Gate of
Thunder*, *Sapphire*, *It Came from the Desert* and *Ys Book I & II*. All start
and play, and each went on exactly the same from a recording and after a
rewind.

## Not faults

| Game | What happens |
|---|---|
| *Bomberman: Users Battle* | Says that no adapter is connected until a second player joins |
| Files with `Sounds` in their name | A game's sounds alone: the screen stays black |
| *Parodius Da!* `[b1]`, and other `[b]` copies | Bad copies: some stay black. The good ones run |
| CD-ROM System, Games Express | The cards a CD add-on starts from. They wait for a disc |

## Known oddities

| Game | What happens |
|---|---|
| *Maniac Pro Wrestling* | The first time, it makes its save while its music starts, and the two can trip over each other for good. Whether they do depends on the moment of the picture the console was switched on at. Of 41 moments tried, it hung at 24. Tessera switches on at one where it starts |
