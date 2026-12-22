# Using Tessera

Keys and controllers, the library, folders and firmware, and where Tessera
keeps its files. Saves have [their own page](saves.md), and so do
[skins](skins.md). What each system needs is in its own document, such as
[the Game Boy's](../systems/gb/README.md).

## Keys

Default keys (remap them in `config.toml`):

| Key | Action | Key | Action |
|---|---|---|---|
| Arrows | D-pad | P | Pause |
| X / Z | A / B | . | Frame advance |
| Enter / Right Shift | Start / Select | Tab (hold) / `` ` `` | Fast-forward / toggle |
| F5 / F7 | Save / load state | Backspace (hold) | Rewind |
| F6 / F8 | Previous / next slot | F12 | Screenshot |
| F2 | Reset | Esc | Pause menu |
| F3 | Frame-rate counter | F11 | Fullscreen |

## Controllers

Gamepads are hot-pluggable, with a notice when one connects or
disconnects; the left and right triggers rewind and fast-forward, and
Select + Y (North) shows the frame-rate counter. On a system whose
controller has L2 and R2 (the PlayStation), the triggers are those
instead: a key or button bound to both a game's button and a hotkey is
the game's. There, Select + LT rewinds and Select + RT fast-forwards
until pressed again. A binding can be such a
combo: `"Pad:Back+Pad:North"` acts while every part is held, and its
buttons don't also act on their own meanwhile.

## Touch

On a touch screen, touching the game shows an on-screen gamepad laid out
for the system (a d-pad, the face buttons, Select and Start, and rewind
and fast-forward, held like the triggers), beside the picture in
landscape and under it in portrait; pressing a key or a
controller button hides it again. Several fingers work at once. Touch
controls in the pause menu lets you drag its controls where you want them
and make them bigger or smaller, kept per system and orientation, and
turns the rewind and fast-forward buttons off if you'd rather not have
them (the ◀◀ ▶▶ chip). On
desktop, `TESSERA_MOUSE_TOUCH=1` makes the mouse a finger, for trying it.

## The library

In the library, `/` (Y on a gamepad) searches, F (X) filters by system,
V (Select) switches between grid and list, Page Up / Page Down (the
shoulder buttons) jump to the previous or next letter, and Space (R2)
marks a favorite. The library opens on the game played last.
On desktop, O opens a game file outside the library, and a file dropped on
the window starts at once, zipped or not.

For proper titles, put No-Intro DAT files (Logiqx XML) in the data
folder's `dats` folder or alongside the games: a game the DAT lists by
its SHA-1 gets the DAT's name. Each game is read once, in the
background, and what was found is kept until the file changes.

## The window

On desktop the pause menu also sets the window: Window size steps
through whole multiples of the game's screen that fit the monitor (A,
or Left and Right), and Fullscreen and Borderless switch those on and
off. All three are remembered for the next start.

## Cheats

Cheats, in the pause menu, takes Game Genie and GameShark codes, and an
address with its value (`C123=05`) on any system. Each is switched on and
off by itself. They're kept per game in the data folder's `cheats`, in
RetroArch's `.cht` format, so its files work too: name one after the game.

## Tessera's files

Config lives in `%APPDATA%\tessera` on Windows (`~/.config/tessera` on
Linux), and saves, states, screenshots and cheats go in the platform data folder. Set `TESSERA_HOME` to keep everything in one folder.

## Game and firmware folders

Settings → Folders lists the game folders and the BIOS folders, adds and
removes them (Android: through its own folder picker), and says whether
each system's firmware is found. On desktop it also moves saves, states
and screenshots to another folder (say, one that syncs): everything is
copied, and the originals go only once every copy has worked; X moves
them back. On Android, firmware goes in
`Android/data/io.github.tessera_emu.tessera/files/bios`, where a file
manager or `adb push` reaches it; or add the folder you keep it in (a
handheld's card often has `BIOS` beside `ROMs`) as a game folder, and
Tessera copies what it needs from there.

**Keep saves with the games** there puts saves, states, screenshots,
cheats, recordings and play history (favorites too) in a `Tessera` folder
beside your `ROMs` folder, so they go where the card or drive goes:

```text
<card or drive>/ROMs/       games
<card or drive>/Tessera/    saves/, states/, screenshots/, cheats/,
                            recordings/, played.tsv, players/
```

Switching it on moves what this device has there, and off moves it back;
a file already there is kept, and the one it would replace stays where it
was. On a device with no saves of its own, a `Tessera` folder another
device left is used without asking (on Android, once you switch this on).
Settings stay on each device. Android needs version 11 and its "All files
access" permission for this, which it asks for then. If the folder can't be
reached when Tessera starts, it says so, and saves go on the device until
it's back; those aren't moved to the card by themselves.

Firmware is found by file name in the data folder's `bios` folder and in
any collections added there, up to two folder levels deep, so an existing
collection works as it is. The same folders can be set in `config.toml`:

```toml
[paths]
bios = ['L:\library\bios']
roms = ['L:\roms']
game_data = 'D:\Sync\tessera'
beside_games = true  # instead of game_data: a Tessera folder beside ROMs
```

Game folders are used alongside any given on the command line. The
library follows changes to them while the app runs. They're searched two
levels deep, and two more inside a folder named for a system as
[ES-DE](https://es-de.org) names them (`gb`, `gbc`). A `bios` folder beside
those, or beside the game folder itself (a card's `ROMs` and `BIOS`), is
searched for firmware without being added.

PlayStation games need no firmware: without a BIOS of your own they start on
[OpenBIOS](https://github.com/pcsx-redux/nugget/tree/main/openbios), which
comes with Tessera. A few games don't run on it, so a Sony BIOS is used
when one is found.
