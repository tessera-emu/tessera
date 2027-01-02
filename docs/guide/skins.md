# Skins

Tessera's whole interface is a skin: one `.slint` file, compiled when the
app starts. The skin decides what everything looks like (layout, colors,
fonts, animation). Tessera decides what happens: what's selected, what the
menus contain, where the game picture goes and how big it is. They talk
only through the **skin contract** below.

The built-in skin is [`crates/app/skins/default.slint`](../../crates/app/skins/default.slint).
Copy it to start your own.

## Installing and choosing a skin

Put a skin in the skins folder, either as one file (`Night.slint`) or as a
folder with `skin.slint` in it and the pictures it uses (`Mosaic/skin.slint`).
The file or folder name is the skin's name.

| Platform | Skins folder |
|---|---|
| Windows | `%APPDATA%\tessera\skins` |
| Linux | `~/.local/share/tessera/skins` |
| macOS | `~/Library/Application Support/tessera/skins` |
| Android | `Android/data/io.github.tessera_emu.tessera/files/skins` on the shared storage (a file manager or `adb push` reaches it) |
| Portable (`TESSERA_HOME`) | `skins` in that folder |

Settings → General → Skin picks one; the change shows at once, even during
a game, so stepping through the skins previews them. The choice is saved as
`skin = "Night"` under `[general]` in the config file. A skin that doesn't
load leaves the one in use, with a note to see the log.

While a skin is in use, Tessera reloads it whenever its file changes, so you
can edit it and see the result in a second or so. On desktop,
`TESSERA_SKIN=my-skin.slint` starts with a skin from anywhere.


Skins use the [Slint language](https://slint.dev/docs), edition 1.19.

## Skin contract v3

The skin must export a component named `App` (usually
`export component App inherits Window`) that declares these properties and
callbacks at its root. Names may be written with `-` or `_`.

### Version

| Name | Declaration | |
|---|---|---|
| `skin-contract` | `out property <int> skin-contract: 3;` | The contract version the skin was written for. Tessera doesn't load a skin written for an older one (it uses the built-in skin and says why). |

### Set by Tessera (`in` properties)

| Name | Type | Required | Meaning |
|---|---|---|---|
| `screen` | `int` | yes | What to show: `0` library (every game, or one system's games when `library-system` is set), `1` playing, `2` paused (the menu over the game), `3` settings, `4` the systems (the home screen), `5` search (the field, the first of `games`, and an on-screen keyboard), `6` the TV home (`tv-games`), `7` typing a cheat or a player's name (`text-title`, `text-help`, and the search's field and keyboard), `8` who's playing (`players`), `9` adding or changing a player (`edit-player`), `10` setup (`setup-rows`). |
| `games` | `[Game]` | yes | The library, in display order. |
| `selected` | `int` | yes | Index of the selected game in `games`. |
| `game-labels` | `[string]` | no | What each of `games` is besides its title, in the same order: "Hack", "Translation · English", "Homebrew", "Prototype" or "Demo", then what tells it from another game of the same title ("USA · Rev 1"); empty for most. |
| `games-in-color` | `bool` | no | A game in `games` has `color` set: show a key to the color mark (the built-in skin puts "Also in color" in the hint bar). |
| `frame` | `image` | yes | The game picture, already scaled and with effects applied. |
| `frame-x`, `frame-y`, `frame-width`, `frame-height` | `length` | yes | Where to draw `frame`, in the window's coordinates. Draw it exactly there and at exactly that size (`image-fit: fill`): Tessera has sized it for the user's Scaling setting (a whole-pixel scale unless they chose Fit or Stretch), and any other size scales it twice. |
| `menu` | `[MenuEntry]` | yes | The pause menu's items: Resume, Save state, Load state, Settings, Reset, Quit game (and Window size on desktop; on TV and 4:3, Picture with the scaling, "Integer", instead). A skin without `slots` gets no Save state or Load state; one without `settings-rows` gets no Settings, and Fullscreen and Borderless instead (no Borderless on TV). |
| `menu-item` | `int` | yes | Index of the highlighted menu item. |
| `game-title` | `string` | no | The running game's title. |
| `toasts` | `[Toast]` | no | Short notices, oldest first: "Saved to slot 2", "Xbox Wireless Controller connected", "Resumed where you left off". Each stays about 3 seconds; problems with the skin itself stay 10. |
| `stats` | `string` | no | The FPS counter ("59.7 fps", or "179.2 fps · 3×" while fast-forwarding: frames emulated per second) while the user has it on (Settings › Video › FPS counter; F3, or Select + Y, steps through Off, Simple and Advanced) and a game plays; empty otherwise. |
| `stats-fps`, `stats-speed` | `string` | no | The counter's parts: "60.0 fps" (or "Rewinding"), and "3×" while fast-forwarding (else empty). |
| `stats-detail` | `[StatLine]` | no | The Advanced counter's lines, `{label, value}`: Speed ("100% of full speed, 59.73 fps"), Frame time (the emulation and game pass), Display (refresh rate and late frames), Picture, Shader, Audio and GPU. Empty unless the counter is on Advanced. |
| `fast-forward` | `bool` | no | Fast-forward is on (held or toggled), while the counter shows. |
| `borderless` | `bool` | no | The user wants the desktop window without a title bar or border. Bind the window's `no-frame` to it (`no-frame: borderless;`); Slint takes the frame from there. Without it the pause menu doesn't offer Borderless. |
| `touch-controls` | `[TouchControl]` | no | The on-screen gamepad's controls, placed in logical pixels for the window and the game picture (and as the player arranged them), with what's pressed. Draw each at its `x`, `y`, `width` and `height`: Tessera does the hit testing, so the skin needs no touch areas for them. A computer's keyboard on the screen comes the same way, each key a `"pill"`. |
| `touch-visible` | `bool` | no | Show the on-screen gamepad: after the screen is touched in a game, until a key or controller button is pressed, and while it's being arranged; and while a computer's keyboard is on the screen. |
| `touch-arranging` | `bool` | no | The player is arranging the gamepad (Touch controls, in the pause menu): show it over the paused game with Smaller, Larger, Fainter, Bolder, rewind and fast-forward on or off, Reset and Done buttons instead of the menu. Dragging a control moves it. |
| `touch-speed-buttons` | `bool` | no | Whether the gamepad has its rewind and fast-forward buttons, for showing that while it's arranged (`touch-controls` already leaves them out when they're off). |
| `touch-opacity` | `float` | no | How opaque the player wants the gamepad drawn, 0.1 to 0.6 (0.14 at first), set with Fainter and Bolder while arranging it. |
| `crosshair-visible` | `bool` | no | A controller's stick is aiming a light gun: draw a crosshair over the game. With a mouse or a finger there's none, nor for a game that draws its own pointer. |
| `crosshair-x`, `crosshair-y` | `length` | no | The middle of the crosshair, in the window's coordinates. |
| `library-status` | `string` | no | What to tell the user when `games` is empty ("Looking for games…", "Choose the folder your games are in."); empty when there are games. |
| `scan-status` | `string` | no | How far the look through the game folders is, once it has taken a second ("Looking for games · 412 found", "Reading games · 120 of 640"); empty otherwise. The built-in skin shows it at the bottom of the screen, everywhere but in a game. |
| `scan-share` | `float` | no | The share of those games read, 0 to 1, for a progress bar; -1 while it isn't known. |
| `can-add-folders` | `bool` | no | Tessera can ask the user for a game folder (Android's folder picker, the desktop's open dialog). Show a way to do it: A and Start do it while the library is empty, and Start does it from the library on Android. |
| `can-open-files` | `bool` | no | The platform can ask the user for a game file to open (desktop). Show a way to do it: O does it from the library. |
| `library-view` | `int` | no | How to show the library: `0` grid, `1` list. The user switches with Select (V on a keyboard), and Tessera remembers it. In list view, set `columns` to 1. |
| `systems` | `[string]` | no | The filter's choices: "All" first, then "Recently played" (last played first) and "Favorites" when they'd show anything, each system in the library, and "Other" for games whose system isn't known yet. With one system's games (`library-system`), its kinds of game instead of the systems, if it has more than one: "Originals", "Hacks", "Translations" and "Homebrew". |
| `system-filter` | `int` | no | Index of the chosen filter in `systems`; `games` holds only what it lets through. X (F on a keyboard) moves to the next. |
| `search` | `string` | no | The search text; `games` holds only titles containing all its words. |
| `searching` | `bool` | no | The user is typing a search (Y, or / on a keyboard). Give your text field the keyboard focus while it's true and take it away when it turns false. A or Enter ends the search and keeps it; B or Escape clears it. |
| `slots` | `[SaveSlot]` | no | The 10 save slots, while the user picks one to save to or load from (Save state or Load state in the pause menu). Lay them out five across and two down: Up, Down, Left and Right move that way. Empty otherwise. |
| `slot-item` | `int` | no | Index of the highlighted slot. It starts on the slot used last. |
| `slot-action` | `string` | no | `"save"` or `"load"` while the slots show, else empty. Show the slots over the pause menu while it isn't empty. A saves to or loads from the highlighted slot; B goes back to the menu. Loading carries on with the game. |
| `settings-pages` | `[string]` | no | The settings screen's page titles ("General", "Video", "Audio", "Systems", "Folders", "BIOS files", "Players", "Hotkeys", "Button names", "About"), while `screen` is 3. The shoulder buttons (Page Up and Page Down on a keyboard) switch pages. A skin without `settings-rows` has no settings screen. |
| `settings-page` | `int` | no | Index of the page shown, or -1 on the Cheats, Recordings and Link cable pages, which open from the pause menu and aren't among them: hide the tabs. X removes a cheat (not the last row, Add a cheat) or a recording (not the first, which starts and stops one). |
| `settings-rows` | `[SettingRow]` | no | The page's rows: settings, each with its value as the user reads it ("On", "Integer", "64 ms"), or bindings ("Z · Pad South") on the Controls and Hotkeys pages. Up and Down pick one. Left and Right (or A) change a setting a step, wrapping round a list of choices; A on a binding waits for the new key or button (the row's value says "Press…" meanwhile), and X puts it back to its default. Show the rows in a list that scrolls to keep `settings-item` in view: pages can be longer than a handheld's screen. |
| `settings-item` | `int` | no | Index of the selected row. |
| `settings-help` | `string` | no | A sentence on what the selected setting does. |
| `settings-headings` | `[string]` | no | One for each row: the heading to show over it when it starts a group ("Game folders"), or "". |
| `settings-can-remove` | `bool` | no | On the Folders and BIOS files pages, whether X removes the current row's folder. |
| `settings-preview` | `bool` | no | The selected setting changes how the game looks (a shader or one of its parameters): show the game being played, or else the last picture of one of the system's games, or of any game (`frame`), with just the selected row and its help over it, so the change can be seen as it's made. |

`Game` is a struct the skin declares with exactly these fields (Slint
rejects a value with fields the skin's struct lacks, so adding a field
is a new contract version):

```slint
export struct Game { title: string, system: string, color: bool, thumb: image, monogram: string, detail: string, favorite: bool, played: string }
```

`system` is the name of the system the game needs, such as `Game Boy` or
`Game Boy Color` (from the game's header), or empty when it isn't known
yet: Tessera reads each new game once in the background, and a zip's
system shows once it has been looked into. `Game Boy Color` is only for
games that won't start on a Game Boy; a game made for both is a `Game Boy`
game with `color` set, as GoodGB files them (it plays in color). Show
`color` as a mark beside the system, not as another system. `thumb` is the game's
newest picture: the one saved with a save state (the automatic state's
shows where the game was left) or a screenshot; empty for a game with
neither. Its size is the game's screen, 160 × 144 for the Game Boy.
`monogram` is its initials, the first letter or digit of the title's first
two words ("Super Mario Land" → "SM"), for a placeholder without a picture.
`detail` is a line about the game where a screen has one (the TV home's
"Saved to slot 2 just now" when its newest save slot is newer than its
last start, else "Played 2 days ago"; in the library's games, where a disc
was sold, "USA", "Europe" or "Japan"), else empty. `favorite` is true for a starred game. `played`
is when it was last played, for the list view: "Just now", "12 minutes
ago", "Yesterday", "3 days ago", "Last week", "2 weeks ago", "4 months ago"
(shorter units on 4:3: "12 min ago", "2 wk ago"), or "—" for never. If
the skin's `Game` doesn't match, the log says so and the library stays
empty.

`SaveSlot` is a struct of the same kind:

```slint
export struct SaveSlot { title: string, detail: string, thumb: image, used: bool }
```

`title` names the slot ("Slot 3"), `detail` says when it was saved ("5
minutes ago"), `thumb` is the game's picture then, and `used` is false
for an empty slot, whose `detail` and `thumb` are empty.

And `TouchControl`:

```slint
export struct TouchControl { kind: string, label: string, x: float, y: float, width: float, height: float, pressed: bool, dx: float, dy: float }
```

`kind` is `"dpad"`, `"round"` (a face button), `"pill"` (Select and Start,
and rewind and fast-forward under a portrait picture), `"shoulder"`, `"tab"`
(rewind or fast-forward in a top corner beside the picture), `"stick"` (an
analog stick, labeled `"L3"` or `"R3"`) or `"menu"` (the button that opens
the pause menu); `label` is what the original controller prints on it
("A"; a PlayStation's face buttons are `"Cross"`, `"Circle"`, `"Square"`
and `"Triangle"`, and its Analog button `"Analog"`), or an icon name for
the rest: `"rewind"`, `"fast-forward"` or `"pause"` (the menu). A d-pad
labeled `"split"` is four separate keys, as a PlayStation's is. The menu
button comes last. `pressed` says a finger is on it; for the d-pad, `dx`
and `dy` say which way it's held, each -1, 0 or 1 (right and down are
positive), and for a stick how far it's pushed, each -1 to 1 within a
circle. While the gamepad is arranged, `pressed` marks the control being
carried.

And `SettingRow`:

```slint
export struct BindChip { text: string, pad: bool, sep: bool }
export struct SettingRow { label: string, value: string, steps: bool, kind: string, choices: [string], chips: [BindChip], amount: float }
```

`steps` is true for a setting whose value Left and Right step through, so
the skin can show arrows for them; a binding has none. `kind` says how to
draw the value: `"toggle"` (On / Off), `"choice"` (two or three choices, in
`choices`, spelled as `value` is when chosen), `"step"` (‹ value ›),
`"binding"` (its keys and buttons in `chips`, the key first), `"slider"`
(a share such as Volume, at `amount`, 0-100; − and + step it, and
`settings-set` takes a tap or drag on its track), `"button"`
(an action such as New profile, which the built-in skin puts by the
Controls heading), `"pad"` (a card on the Button names page: `choices[0]` is the
`Theme.glyphs` it shows, `choices[1]` is `"on"` for the one chosen, `label`
names it and `value` says what tells it apart; Left, Right, Up and Down move
through the cards four to a row, or two to a row in a skin with `places`) or `""` (a value to open or act
on). A skin with `places` gets `"list"` instead of `"step"`: more choices
than fit side by side. A, or a tap on the row, opens them in `options`, where
`options-game.title` is the setting's name, its `system` is empty, and the
choice it has now has the icon `"check"`. Every number is a `"slider"` there,
with `amount` at its share of the range. A chip is a key
(`pad` false) or a controller button (`pad` true); `sep` marks the words
between chips: "+" in a combo, "or" between a hotkey's alternatives, and
"Not set".

And `MenuEntry` and `Toast`:

```slint
export struct MenuEntry { label: string, detail: string, icon: string }
export struct Toast { text: string, icon: string }
```

A menu entry's `detail` is the setting it shows ("Slot 1" beside Save
state, "2 on" beside Cheats, "5×" beside Window size, "Integer" beside
Picture, "On" / "Off"), and its `icon` an
`icons.slint` name: `play`, `floppy`, `load`, `settings`, `grid`, `expand`,
`bolt`, `record`, `link`, `pad`, `reset` or `exit`. A toast's `icon` is `check` for something done ("Saved
to slot 2"), `pause` for "Paused", or empty.

### Read by Tessera (`out` properties)

| Name | Type | Required | Meaning |
|---|---|---|---|
| `columns` | `int` | no | How many games fit in a row of the library grid, so Up and Down move by a row. Without it, the library moves as a single column. A skin with a list view sets it to 1 when `library-view` is 1. |
| `home` | `string` | no | Read: where Tessera opens and where B goes back to. `"systems"` (the default) opens on the systems; `"library"` opens on every game, and B in the library has nowhere further back. |
| `library-back` | `bool` | no | B in the library goes somewhere: to the systems, or from every game to the TV home in the TV layout. False when there are no games (nothing to go back to), so the skin hides that hint. |
| `system-cards` | `[SystemCard]` | no | The systems screen's systems under the chosen maker tab: `struct SystemCard { name: string, code: string, maker: string, count: string, recent: [image] }` ("Game Boy", "GB", "Nintendo", "1038 games", and pictures of up to three games played on it last). Left and Right move through them, A opens one. |
| `system-item` | `int` | no | The focused system, shown large above the strip. It starts on the system played last. |
| `makers` | `[string]` | no | The systems screen's tabs: "All", each maker in the library, and "Recently played" once anything has been played. LB / RB switch. |
| `maker` | `int` | no | The chosen tab. |
| `library-system` | `string` | no | While `screen` is 0: the one system whose games show ("Game Boy"), or "" for every game. In one system's games, `systems` holds just All, Recently played and Favorites. B goes back to the systems. |
| `library-system-detail` | `string` | no | Beside it: "Nintendo · 1038 games". |
| `theme` | `string` | no | General › Theme: `"dark"`, `"light"` or `"system"` (the OS's choice). The built-in skin sets `Theme.light` from it, using Slint's `Palette.color-scheme` for `"system"`. |
| `system-counts` | `[int]` | no | How many games each of `systems` holds (ignoring the search), for a sidebar's counts. |
| `tv-games` | `[Game]` | no | The TV home's row (`screen` 6): the games played last, the last first, each with `detail` "Played 2 days ago", after its label if it has one ("Hack · Played 2 days ago"). Tessera opens on it in the TV layout (the one Automatic picks everywhere but on a small 4:3 screen); B on the systems or every game comes back to it, and B in a system's games goes to the systems. |
| `tv-item` | `int` | no | The one in focus: Left and Right move, A plays it, Up goes to the bar, Y searches, Start (or S on a keyboard) opens the settings. |
| `tv-clicked(int)` | callback | no | The TV home: a game of the row was tapped (`-1` for its Systems tab still works, from before `tv-tab-clicked`). |
| `tv-tab-clicked(int)` | callback | no | A tab of the TV layout's bar was tapped: `0` Home, `1` Systems, `2` All games. The bar is on all three screens; a system's games are under Systems. |
| `nav-row` | `int` | no | In the TV layout, where the caret is: `0` the screen (its games or systems), `1` its tab row (the systems' makers, the library's filters, Search's scope button), `2` the bar. Up from the top of the screen goes into the tab row, then the bar; Down comes back. LB and RB step along the bar from anywhere (PgUp and PgDn on a keyboard); LT and RT step the makers on the systems and jump by letter in the library (`[` and `]`), and X marks a favorite. Draw the focus ring in the row it names, and not on the screen's selection while it's 1 or 2. |
| `nav-icon` | `int` | no | While `nav-row` is 2, the icon at the end of the bar the caret is on: `1` search, `2` settings, `3` the player (with more than one), or `0` for the bar's tab. Right from All games goes to them, Left comes back, and A opens one. A skin without `nav-icon` keeps the caret on the tabs. |
| `nav-bar` | `[string]` | no | Read, in a skin whose `home` is the library: the buttons in the row over its games, left to right, for a controller to reach: `"search"`, `"view"` (Grid or List), `"open-file"`, `"settings"`. Up from the top games goes there, and A opens one; `nav-row` is 2 and `nav-icon` the button, from 1. Without it, the caret has nothing to go to. |
| `nav-side` | `bool` | no | Read, with `nav-bar`: the filters (`systems`) are a column left of the games with Settings under them, not a row between the games and the buttons. Left from the first column goes there; `nav-row` is 1, and `nav-icon` 1 on Settings. LB and RB step the filters from anywhere. |
| `places` | `bool` | no | Read: the skin has four places instead of the bar of Home, Systems and All games: Home (`screen` 6), Library (0), Search (5) and Settings (3), then who's playing. In a rail at the left, or a bar at the bottom of an upright window. The rows below are for these skins. `nav-row` is 2 while the caret is on the places, with `nav-icon` the place, from 0; `nav-row` 1 is the library's systems (`nav-icon` 1 the kind of game, 2 the view, 3 Open file) or the settings' pages. |
| `place-clicked(int)` | callback | no | A place was tapped: `0` Home, `1` Library, `2` Search, `3` Settings, `4` who's playing. |
| `caret` | `bool` | no | Show what's selected: false after a tap, true again after a button or key. |
| `home-row`, `home-item` | `int` | no | Home's caret: row `0` the last game's buttons (item 0 plays it, 1 is its options), `1` the games before it (`tv-games` from the second), `2` the systems (`system-cards`). |
| `home-resumes` | `bool` | no | The last game goes on where it was left, so its button can say Resume. |
| `library-kind`, `kind-clicked` | `string`, callback | no | The kind of game the library shows ("All kinds", "Hacks"), "" when there's only one; the callback asks for the next. |
| `options`, `options-item`, `options-game` | `[MenuEntry]`, `int`, `Game` | no | A game's options, over the screen: what they are, the one in focus, and the game. Closed while `options` is empty. |
| `options-clicked(int)`, `game-options-clicked(int)` | callback | no | One of them was tapped, or -1 to close; a game's "…" was tapped, an index into the games on the screen. |
| `menu-more` | `bool` | no | The pause menu shows what's under More. |
| `settings-over-game` | `bool` | no | The settings were opened from the pause menu. |
| `search-columns`, `system-columns`, `slot-columns` | `int` | no | Read: how many search results, systems on Home and save slots fit side by side, so the D-pad moves as they're drawn. |
| `setup-rows` | `[SettingRow]` | no | Setup's answers, at the first start and from Settings › Folders: rows to choose, `value` empty on those that lead on. A skin without `setup-rows` gets the built-in skin's setup, and comes back after it. |
| `setup-item` | `int` | no | The selected row of `setup-rows`. |
| `setup-title`, `setup-text` | `string` | no | The question, and what to know about it (may be empty). |
| `setup-help` | `string` | no | About the selected row; may be empty. |
| `setup-page` | `int` | no | Which of setup's four pages it is, from 0. |
| `setup-back` | `bool` | no | There's a page to go back to: call `back-clicked`. |
| `setup-clicked` | `callback(int)` | no | Call with a row's index to choose it. |
| `players` | `[Player]` | no | Who plays on this device: `struct Player { name: string, detail: string, color: int, picture: int }` (exactly these fields), with `detail` "Played yesterday" and the color and picture as `PlayerPicture` in design.slint numbers them. A skin without `players` is never asked who's playing. |
| `player-item` | `int` | no | The picker (`screen` 8): the player in focus, or one past the last for Add a player. Left and Right move, A plays as them, X edits, B carries on as whoever played last. Tessera opens on it with more than one player, unless Settings › Players turns that off; Select on Home and the systems goes to it. |
| `player-current` | `int` | no | Who's playing, to show in the bar of Home, Systems and All games; -1 with one player. |
| `player-facts` | `[StatLine]` | no | On Settings › Players, what the selected player has: `{label, value}`, "Games with a save" and "6". Empty on the rows that aren't players. |
| `edit-player` | `Player` | no | The edit screen (`screen` 9): the player as they'd be, with a line about them in `detail`. |
| `edit-new`, `edit-can-remove` | `bool` | no | It's a new player; the player can be removed (the first can't). |
| `edit-item` | `int` | no | The control in focus there: 0 the name, 1-8 the colors, 9-18 the pictures in two rows of five. |
| `edit-typing` | `bool` | no | The name is being typed, on the edit screen: draw a field with `search` in it, and the on-screen keys unless `system-keyboard`, as on the typing screen. Without this property the name is typed on that screen (`screen` 7). |
| `remove-player` | `int` | no | The remove dialog, over the settings or the edit screen: who it asks about, or -1 for no dialog. |
| `remove-item` | `int` | no | The dialog's button in focus: 0 Keep, 1 Remove. |
| `remove-facts` | `[StatLine]` | no | What goes with the player. |
| `player-clicked(int)` | callback | no | A card on the picker was tapped, numbered as `player-item`. |
| `switch-player-clicked` | callback | no | The player in that bar was tapped. |
| `edit-clicked(int)` | callback | no | A control on the edit screen was tapped, numbered as `edit-item`. |
| `edit-done-clicked`, `edit-remove-clicked` | callback | no | Its Save and Remove buttons. |
| `remove-answered(bool)` | callback | no | The dialog's answer: true removes the player and everything that's theirs. |
| `app-version` | `string` | no | The version and the commit it was built from, `"0.1.0 (60ecf15) · Dev"`: a `+` after the hash for uncommitted changes, no hash without git, and the channel unless it's Stable. The built-in skin shows it in a corner of the TV home; Settings › About lists it too. |
| `update-notice` | `string` | no | `"0.2.0 is out"` when the update check found a newer release of the channel, else empty. The built-in skin shows it above the version on the TV home; Settings › About has an Update row. |
| `search-key` | `int` | no | The search screen's on-screen key in focus: 0-39 the keys `1234567890qwertyuiopasdfghjkl'zxcvbnm-.&`, 40 Space, 41 Delete, 42 Clear, 43 Done; -1 while a result has the focus. |
| `search-result` | `int` | no | The search result in focus, an index into `games`, or -1 while the keys (or the system's keyboard) have it. Up from the top row of keys moves into the results; Left and Right move, A plays, Down or B goes back. |
| `search-first` | `int` | no | The first result the search screen's row shows: 0 until `search-result` passes the last card, then it scrolls to keep it in view. Tessera counts 7 cards, 4 on 4:3. |
| `search-scope` | `string` | no | What the search covers: "All systems", or the system whose games it came from. LB / RB step through All systems and each system the library holds. |
| `system-keyboard` | `bool` | no | Search types with the system's keyboard (General › Search keyboard; automatic: the system's on Android when the search was opened by touch or its field is typed in, Tessera's after a button press and elsewhere): hide the on-screen keys and their hints, and give the field focus, which raises the keyboard on Android. A goes to the results. |
| `movie` | `string` | no | Over the game while it's recorded or a recording plays: "Recording 0:12" or "Playing back 0:12 / 2:10", else "". |
| `movie-recording` | `bool` | no | It's being recorded, rather than played back. |
| `text-title` | `string` | no | While `screen` is 7: what's being typed, "Cheat code" and then "Name". `search`, `search-key` and `system-keyboard` work as on the search screen, with `+` for key 29 and `=` for key 39. Without this property cheats can be turned on and off, but not added. |
| `text-help` | `string` | no | What to type there, or what's wrong with it. |
| `text-error` | `bool` | no | `text-help` says what's wrong. |
| `search-scope-clicked` | callback | no | The scope control was tapped: the next scope. |
| `game-system` | `string` | no | The running game's system, as the library names it ("Game Boy Color"). |
| `slot-mode-clicked(string)` | callback | no | The slots screen's Save / Load switch was used: `"save"` or `"load"`. LB / RB switch too. |
| `can-copy` | `bool` | no | There's another player to copy a save to: on the slots, X (C on a keyboard) opens the page that does. Only with `copy-what`. |
| `copy-item` | `int` | no | That page, over the slots: what's in focus, a row of `copy-what` and then of `copy-to`, or -1 while it isn't open. A ticks a row of the first, and copies to a player of the second. |
| `copy-what` | `[SaveSlot]` | no | What there is to copy: the game's own save (no `thumb`) and the save states. `used` is whether it's ticked. |
| `copy-to` | `[Player]` | no | Who could get it; `detail` says whether they have a save in the game. |
| `copy-note` | `string` | no | What copying will do, in words: what it replaces and which slots are filled. |
| `copy-clicked(int)` | callback | no | A row was tapped, numbered as `copy-item`. While the page isn't open, any number opens it. |
| `back-clicked` | callback | no | A back button was used (the slots screen's "Pause menu"). |
| `system-opened(int)` | callback | no | A system on the systems screen was tapped: open its games. |
| `maker-clicked(int)` | callback | no | A maker tab was tapped. |
| `all-games-clicked` | callback | no | "All games" was tapped: every game, in the library. |
| `search-key-clicked(int)` | callback | no | An on-screen key was tapped (numbered as `search-key`); also Enter in the field (43, Done). |
| `settings-choice(int, int)` | callback | no | Choice `.1` of row `.0` was tapped. |
| `settings-title` | `string` | no | The title of a settings page opened from a row ("Game Boy", "Get shaders"); "" on the tabs' own pages. |
| `settings-subtitle` | `string` | no | Under or beside the title: "Settings · playing Tetris" on a system's page while one of its games plays. |
| `settings-back-label` | `string` | no | What Back goes back to: the parent page ("Systems", "General") or "Back". |
| `about-action` | `string` | no | What A does on the About page's current row ("Add", "Remove" or "Use this one" on an AppImage's App menu row), or of the Folders and BIOS files pages ("Add", "Change", "Start"), or "" when it does nothing. |
| `settings-section` | `int` | no | On a system's page, `0` while its options show and `1` while its controls do; `-1` elsewhere. Y (Tab) switches. |
| `settings-section-clicked(int)` | callback | no | The Options (0) / Controls (1) switch was tapped. |
| `settings-set(int, float)` | callback | no | A `"slider"` row's track was tapped or dragged: set it near that value (0-100); Tessera rounds it to the setting's step. |
| `settings-bind-start`, `settings-bind-count` | `int` | no | Where the page's bindings start (-1 if it has none) and how many there are, for drawing them as a grid. Tessera moves through them two to a row except on 4:3 screens. |
| `settings-other-rows`, `settings-other-bind-start`, `settings-other-bind-count` | as above | no | On a system's page, the column not in use (its controls while its options are, or the reverse), to draw beside it. Empty elsewhere. |
| `settings-other-row-clicked(int)` | callback | no | A row of that column was tapped: it becomes the column in use, with that row selected. |

### Callbacks

| Name | Required | Meaning |
|---|---|---|
| `tile-clicked(int)` | no | A game was tapped or clicked: starts it. |
| `menu-clicked(int)` | no | A menu item was tapped or clicked. |
| `slot-clicked(int)` | no | A save slot was tapped or clicked: it saves or loads, as A does. |
| `touch-arrange(string)` | no | A button while arranging the gamepad: `"smaller"`, `"larger"`, `"fainter"`, `"bolder"` (how opaque it's drawn), `"speed"` (rewind and fast-forward buttons on or off), `"reset"` (to the default places and size) or `"done"`. |
| `add-folder-clicked()` | no | The skin's add-folder control was tapped or clicked: asks the user for a game folder, where `can-add-folders` is true. |
| `open-file-clicked()` | no | The skin's open-file control was clicked: asks the user for a game file and starts it, where `can-open-files` is true. |
| `view-clicked(int)` | no | The user chose a library view (`0` grid, `1` list). |
| `system-clicked(int)` | no | The user chose an entry of `systems`. |
| `search-clicked()` | no | The search field got the keyboard focus (tapped or clicked): starts a search. |
| `search-edited(string)` | no | The search field's text changed. |
| `search-done()` | no | The search field lost the focus or the user pressed Enter in it: ends the search, keeping the text. |
| `settings-clicked()` | no | The skin's settings control was tapped or clicked: opens the settings from the library, as Start (or Guide, or S on a keyboard) does. |
| `settings-page-clicked(int)` | no | A settings page was chosen. |
| `settings-row-clicked(int)` | no | A setting was tapped or clicked: selects it, and does what A does on rows that open or do something (a second tap, where X does something too). |
| `settings-step(int, bool)` | no | Change row `int` of `settings-rows` a step forward (`true`) or back. |
| `settings-back-clicked()` | no | Leave the settings, back to where they were opened from (as B does). |

Controllers and keys work without these; they add touch and mouse.

## Skins, themes and colors

A skin decides how Tessera looks: its layout, where it opens, and its
colors, for dark and for light. General › Theme (Dark, Light or System)
only says which of the two to show; the skin gets it as `theme` and picks
its colors. A skin that ships its own `tokens.slint` (below) sets its own
palette for both; one that doesn't uses Tessera's.

Tessera has one built-in skin, **Default**. The two it had before 0.4,
Midnight Mosaic and Midnight Mosaic Library, are in
[tessera-emu/skins](https://github.com/tessera-emu/skins): copy a folder from
there into your skins folder.

## Design tokens and fonts

The colors, sizes and fonts of Tessera's design are in a global, `Theme`,
which any skin can use:

```slint
import { Theme } from "tokens.slint";
```

A skin needs no `tokens.slint` of its own: Tessera supplies its built-in one
(`crates/app/skins/tokens.slint`) whenever the file isn't next to the skin.
A skin that ships its own `tokens.slint` gets that one instead.

Two more files work the same way:

- `icons.slint`: `Icon { name: "search"; size: 18px; tint: Theme.text; }`
  draws one of the design's icons: `chevron-left`, `chevron-right`,
  `chevron-down`, `check`, `plus`, `search`, `sliders`, `gear`, `grid`,
  `list`, `play`, `floppy`, `load`, `settings`, `expand`, `reset`, `pencil`, `trash`, `bolt`, `record`, `link`, `pad`, `exit`,
  `star`, `pause`, `fast-forward`, `rewind`, `up`, `down`, `left`, `right`,
  `home`, `folder`, `close`, `copy`, `more` and `play-solid`;
- `design.slint`: shared components: `Hint` (a button glyph and its label),
  `HintBar`, `StatusPill` (a toast or status, with an optional icon) and
  `Placeholder` (a system-hue picture with a code or monogram on it, or a
  system's `icon` in its place), and the
  settings controls: `Segmented`, `Toggle`, `Stepper`, `Slider`, `NewBadge`,
  `Button` (a back, text or icon button), `Scrollbar` and `Fade`. The controls
  draw the state they're given and report taps through callbacks; the skin
  passes those on to Tessera, which decides what changes. Also `Card` (a card
  or row that rings and lifts when `selected`; `lift: false` for rows), `Tabs` (text tabs with an
  orange underline), `Logo` (Tessera's mark) and `Wordmark` (the mark and
  "TESSERA").

Line your screens up with the built-in ones by the page sizes in `Theme`:
`page-x` (the side margin, 32 px, or 20 on a small 4:3 screen), `page-top`,
`page-bottom` (where the content ends, over the hints), `page-gap`,
`column-gap`, `card-gap`, and `hints-height` and `hints-bottom` for a
`HintBar`. Rows, cards and panels all start and end at `page-x`.

Tessera sets `Theme.form-factor` while the skin runs. It's always 2, the TV
design, on every device and screen: Tessera looks the same everywhere,
scaled to the screen. (0 desktop, 1 handheld and 3 4:3 were the layouts
from before it; the built-in skin no longer has their screens.) A skin
written for those can still read it, but needs nothing but 2.

The window is scaled for the skin: on every device, Tessera picks the
scale factor that fits 1280 × 720 logical pixels to the window or screen
(1.5 at 1080p, 2 at 1440p, 3 at 4K, 0.75 at 960 × 540, never less), so a
skin lays out every screen for 1280 × 720 and it looks the same at any
size. The OS's own scale (Windows' display scale, Android's density)
doesn't count. A wider or taller window gives the skin more logical
pixels in that direction (an ultrawide 2560 × 1080 is 1707 × 720). A
small 4:3 screen keeps a scale of 1 and gets `Theme.compact` instead.

It sets `Theme.compact` on a small landscape screen near 4:3 (up to 800
wide, under 1.45:1, such as 640 × 480), for tighter sizes there: the
built-in skin scales the TV home and Systems by the height and gives every
other screen the smaller sizes.

It sets `Theme.glyphs` to whose button names the hints use: `"xbox"`,
`"playstation"` or `"nintendo"` for the controller pressed last (by its
name; any other pad is `"xbox"`), or as chosen in Settings › Button names, or `"keyboard"` on the desktop when a key
was pressed after it (or no controller is connected). Skins name a `Hint`'s
`button` by the Xbox layout's positions (`"A"` is the bottom face button,
`"LB / RB"` the shoulders, `"R2"` the right trigger), and the glyph shows the
player's: `"B"` for that button on a Nintendo pad, a cross on a
PlayStation's, `"Enter"` on the keyboard. A `Hint`'s `key` names the
keyboard key when it isn't the usual one (`"F"` for X in the library);
`Glyphs.name(button, key)` gives the name to skins that draw their own
glyphs (and `Glyphs.name-for(glyphs, button, key)` for a given style) (the PlayStation shapes come back as icon names: `"ps-cross"`,
`"ps-circle"`, `"ps-square"`, `"ps-triangle"`).

It sets `Theme.system-icons` to an icon for each system, the console or its
controller as chosen in Settings › General › System icons, and NEC's as
TurboGrafx or PC Engine consoles by General › NEC consoles;
`Theme.system-icon(name)` gives one by the system's name or code, or an
empty image for a system without one. Icons are one-color SVGs drawn on a
48-unit grid, tinted with the system's hue (`colorize`). Where many are on
screen at once, as on the cards of a library, use
`Theme.drawn-at(icon, size, tint)` as the image's source instead of
`colorize`: the icon is then drawn once for that size and color and shared,
not once per card. A skin in a folder
can bring its own as `systems/<ES-DE folder>.svg` (`systems/gb.svg`), used in
place of Tessera's whichever set is chosen.

Tessera builds in three fonts, which every skin can name by family on every
platform: `"Chakra Petch"` (600 and 700), `"Inter"` (all weights) and
`"Space Grotesk"` (all weights). `Theme.display-font`, `Theme.body-font` and
`Theme.library-font` name them too.

## When a skin loads

Tessera compiles the skin and compares its `App` with the contract. Nothing
in the check stops a skin from loading, so a skin in progress can be tried
out; the log says what's wrong:

- a **required** name that's missing or has the wrong type: a warning. The
  part of the interface that needs it won't work;
- an **optional** name that's missing: a note;
- a public name the contract doesn't have: a note. Tessera leaves it alone,
  so it's fine for the skin's own use;
- a `skin-contract` version other than this Tessera's: a warning.

A skin that doesn't compile, or has no exported `App`, is replaced by the
built-in skin, with the compiler's messages in the log.

## Versions

A skin works on the Tessera it was made for and on later ones, until a
release changes something it uses. That covers everything a skin can use: the
contract, the structs, the shared files (`tokens.slint`, `icons.slint`,
`design.slint`) and the built-in fonts.

| Tessera | For skins |
|---|---|
| 0.1 | The first. Contract v3 |
| 0.4 | Added `places` and what goes with it (`place-clicked`, `caret`, `home-row`, `home-item`, `home-resumes`, `library-kind`, `kind-clicked`, `options` and its callbacks, `edit-typing`, `menu-more`, `settings-over-game`, `search-columns`, `system-columns`, `slot-columns`), `Theme.on-focus` and `Theme.panel`, and the icons `home`, `folder`, `close`, `copy`, `more` and `play-solid`. The built-in skin's look changed, and with it the shared files' colors and sizes |
| 0.5 | Added the first start's setup (`setup-title`, `setup-text`, `setup-page`, `setup-back`, `setup-rows`, `setup-item`, `setup-help`, `setup-clicked`), `scan-status` and `scan-share`, `settings-headings` and `settings-can-remove`, and the icons `chip`, `console`, `info`, `monitor`, `person` and `speaker` |

- **Adding** something skins can do without breaks nothing. A skin that uses
  it needs that Tessera or later.
- **Removing, renaming or retyping** something, adding a field to a struct
  Tessera fills in, or requiring a name breaks skins. The contract version
  goes up, and Tessera doesn't load skins written for an older one.
- **Fix releases** (the third number) do neither.

Colors, sizes and drawings of the shared parts can change in any release: a
skin that needs them to stay ships its own copy of the file.

`SKINS_CHANGED` and `SKINS_BROKE` in `crates/app/src/skin.rs` hold the last
version that did each. When you change something skins use, run:

```sh
python3 tools/check-skins.py
```

It compares with the last release, lists what's different, and says which
versions to raise. Every pull request and release runs it. It can't see a
name that starts to mean something else, or what a newer Slint does
differently: raise the versions by hand for those, and add a row above.

### Before 0.1

**v2** (Phase 3.6, the new design): `Game` gains `monogram`; `SettingRow`
gains `kind`, `choices` and `chips`; `menu` is `[MenuEntry]` and `toasts`
`[Toast]`, with icons and details. v1 skins aren't loaded.

**v3**: `Game` gains `color` (and `games-in-color` says when one has it), and a game made for both the Game Boy and the
Game Boy Color is a `Game Boy` game (it was `Game Boy Color`). v2 skins
aren't loaded.
