# Files and folders

Where Tessera keeps its own files, where it looks for games and BIOS files,
and how to keep saves on a card or a synced folder.

## Tessera's own files

| | Settings for this device (`config.toml`) | `settings.toml`, saves, states, screenshots, cheats, `bios`, skins |
|---|---|---|
| Windows | `%APPDATA%\tessera` | `%APPDATA%\tessera` |
| macOS | `~/Library/Application Support/tessera` | `~/Library/Application Support/tessera` |
| Linux | `~/.config/tessera` | `~/.local/share/tessera` |
| Android | In the app | `Android/data/io.github.tessera_emu.tessera/files` |

Settings are in two files. `settings.toml` has the ones you'd want on every
device: controls, picture, shaders, and the settings of each system and game.
`config.toml` has the ones for this device only: the window, the sound device
and its delay, whether to check for updates and to look for new games, and game
folders that are only on this device. The second player and on have a
`settings.toml` in `players/<number>`.

Up to version 0.4.0, everything was in `config.toml`. Tessera splits it at the
first start and keeps the old one as `config.toml.bak`.

Set the `TESSERA_HOME` environment variable to a folder to keep everything in
that one instead.

## Moving the Tessera folder

For step-by-step instructions, see [Moving to another device](moving.md). This
section explains what each choice does.

Saves, states, screenshots, cheats, recordings, play history (favorites too),
players, settings, shaders and skins are in one folder. At first it's
Tessera's own on this device. Settings → Folders → **Tessera folder** moves it:

- **Move it beside your games** puts it beside your `ROMs` folder, so it goes
  where the card or drive goes.
- On desktop, open the row to pick any other place: a drive, a folder that
  syncs, or a network share that's connected. If the folder you pick has other
  things in it, a `Tessera` folder is made there.
- On Android, open the row for the places there are: your card, the internal
  storage, or any folder you pick on them.
- **Move it to this device** brings it back.

```text
<card or drive>/ROMs/       games
<card or drive>/Tessera/    saves/, states/, screenshots/, cheats/,
                            recordings/, settings.toml, played.tsv,
                            players.toml, players/, shaders/, skins/, dats/
```

Each of the first five has [a folder for each
system](saves.md#what-tessera-keeps).

Everything is copied and each copy checked, and only then are the originals
removed. If it fails or is stopped, everything is still where it was. Games
can't be started until it's done.

**If there's a Tessera folder with saves there already,** choose one:

- **Use the one there** uses it as it is, and leaves the one you had where
  it was.
- **Combine them** moves yours into it. Where both have a file the newer one is
  used, and the other is kept beside it as `.bak`. Players with the same name
  become one.

**If your games or BIOS files are in the folder** (`roms`, `bios`), it says how
big they are and asks whether they come too. If not, they're used from where
they are.

On a device with no saves of its own, a `Tessera` folder another device left
beside the games is used without asking (on Android, once Tessera has the
access below), and setup offers one on any card. Its settings are used, and
the device's are kept as `settings.toml.bak`. Game and BIOS folders on the same card are written from
the `Tessera` folder (`../ROMs`), so another device finds them whatever it
calls the card.

**Two devices can use one folder**, on a network share for example. Each writes
only the settings changed on it. If both play the same game, the save written
last is used, the other device's is kept beside it as `.bak`, and Tessera says
so. The same goes for the place the game resumes from, but not for the numbered
save states: the last one written to a slot is the one in it.

Android needs version 11 and its "All files access" permission for this,
which it asks for then.

**If the folder can't be reached**, at the start or because the card is taken
out during a game, Tessera says so. It goes on with its copy of the settings,
and saves go on the device. When the folder is back and no game is running,
what you made meanwhile is moved to it: saves, save states, screenshots,
recordings, cheats, play time, players and the settings you changed. Where both
have a save the newer is used, and the other is kept as `.bak`. **Keep it on
this device** stops looking for the folder.

## Game and firmware folders

Settings → Folders lists the game folders, and adds and removes them
(Android: through its own folder picker). It also moves [the Tessera
folder](#moving-the-tessera-folder), and **Go through setup** asks where
everything is, as at the first start.

Tessera looks for new games when it starts, and follows changes to your folders
while it runs. With a slow card or network folder, set **Look for new games** in
Settings → Folders to "Only when I ask". **Look for games now** then finds games
you added, and drops those you removed. A folder you add is looked through
either way.

Settings → BIOS files does the same for the BIOS folders, and lists each
system's files: found, missing, or optional.

The game and BIOS folders on a card are kept in its `Tessera` folder on Android
too. A card in another handheld needs nothing picked again, once Tessera has
"All files access" there.

On Android, **Add a BIOS folder** opens the folder picker at the `BIOS` folder
beside your games, if there is one (a handheld's card often has `BIOS` beside
`ROMs`); pick the folder your BIOS files are in, whatever it's called. It's used
where it is: Tessera finds files by name in it and two levels of folders inside,
and looks through it again each time it looks for games. A folder called `bios` inside a
game folder works the same way. Tessera's own folder,
`Android/data/io.github.tessera_emu.tessera/files/bios`, comes first; a file
manager or `adb push` reaches it.

Tessera finds BIOS files by name, in its own `bios` folder and in any BIOS
folders you add, up to two folders deep. You can use an existing collection as
it is. The same folders can be set in `config.toml` (while Tessera isn't
running):

```toml
[paths]
bios = ['L:\library\bios']
roms = ['L:\roms']
folder = 'D:\Sync\Tessera'  # the Tessera folder
```

`beside_games` and `game_data`, from 0.4.0 and before, still work: the folder
they name becomes the Tessera folder the first time this version starts.

Game folders are used alongside any given on the command line. They're searched
two levels deep, and two more inside a folder named for a system as
[ES-DE](https://es-de.org) names them (`gb`, `gbc`, `psx`). A `bios` folder beside
those, or beside the game folder itself (a card's `ROMs` and `BIOS`), is
searched for firmware without being added.
