# Files and folders

Where Tessera keeps its own files, where it looks for games and BIOS files,
and how to keep saves on a card or a synced folder.

## Tessera's own files

| | This device's settings (`config.toml`) | `settings.toml`, saves, states, screenshots, cheats, `bios`, skins |
|---|---|---|
| Windows | `%APPDATA%\tessera` | `%APPDATA%\tessera` |
| macOS | `~/Library/Application Support/tessera` | `~/Library/Application Support/tessera` |
| Linux | `~/.config/tessera` | `~/.local/share/tessera` |
| Android | In the app | `Android/data/io.github.tessera_emu.tessera/files` |

Settings are in two files. `settings.toml` has the ones that make sense on
any device: controls, picture, shaders, and each system's and game's own.
`config.toml` has the ones that don't: the window, the sound device and its
delay, whether to check for updates, and game folders that are only on this
device. The second player and on have a `settings.toml` in `players/<number>`.

Up to 0.4.0 it was all in `config.toml`. Tessera splits it at the first start
and keeps the old one as `config.toml.bak`.

Set the `TESSERA_HOME` environment variable to a folder to keep everything in
that one instead.

## Game and firmware folders

Settings → Folders lists the game folders and the BIOS folders, adds and
removes them (Android: through its own folder picker), and says whether
each system's firmware is found. On desktop it also moves saves, states
and screenshots to another folder (say, one that syncs): everything is
copied, and the originals go only once every copy has worked; X moves
them back.

On Android, **Add a BIOS folder** opens the folder picker at the `BIOS`
folder beside your games, if there is one (a handheld's card often has
`BIOS` beside `ROMs`); pick the folder you keep firmware in, whatever it's
called. It's used where it is: Tessera finds files by name in it and two
levels of folders inside, and looks through it again each time it starts. A
folder called `bios` inside a game folder is used the same way. Tessera's
own folder, `Android/data/io.github.tessera_emu.tessera/files/bios`, comes
first; a file manager or `adb push` reaches it.

**Keep saves with the games** there puts saves, states, screenshots,
cheats, recordings, play history (favorites too), players, settings, shaders
and skins in a `Tessera` folder beside your `ROMs` folder, so they go where
the card or drive goes:

```text
<card or drive>/ROMs/       games
<card or drive>/Tessera/    saves/, states/, screenshots/, cheats/,
                            recordings/, settings.toml, played.tsv,
                            players.toml, players/, shaders/, skins/, dats/
```

In each of the first five is [a folder for each system](saves.md#what-tessera-keeps).

Switching it on moves what this device has there, and off moves it back;
a file already there is kept, and the one it would replace stays where it
was. On a device with no saves of its own, a `Tessera` folder another
device left is used without asking (on Android, once you switch this on).
Game and BIOS folders on the same card are written from the `Tessera`
folder (`../ROMs`), so another device finds them whatever it calls the card.

If the folder has settings already, those are used, and the device's are kept
as `settings.toml.bak`. Two devices can use one folder: each writes only the
settings changed on it. Android needs version 11 and its "All files
access" permission for this, which it asks for then. If the folder can't be
reached when Tessera starts, it says so, and uses the device's copy of the
settings. Saves go on the device until the folder is back; those, and
settings changed meanwhile, aren't moved to the card by themselves.

Firmware is found by file name in the data folder's `bios` folder and in
any collections added there, up to two folder levels deep, so an existing
collection works as it is. The same folders can be set in `config.toml`
(while Tessera isn't running):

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
[ES-DE](https://es-de.org) names them (`gb`, `gbc`, `psx`). A `bios` folder beside
those, or beside the game folder itself (a card's `ROMs` and `BIOS`), is
searched for firmware without being added.
