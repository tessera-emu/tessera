# Skins

Tessera's whole interface is a skin: one `.slint` file, compiled when the
app starts. The skin decides what everything looks like (layout, colours,
fonts, animation). Tessera decides what happens: what's selected, what the
menus contain, where the game picture goes and how big it is. They talk
only through the **skin contract** below.

The built-in skin is [`crates/app/skins/default.slint`](../crates/app/skins/default.slint).
Copy it to start your own. On desktop, try a skin with
`TESSERA_SKIN=my-skin.slint`. Picking and reloading skins from the settings
comes in milestone 3.3.

Skins use the [Slint language](https://slint.dev/docs), edition 1.19.

## Skin contract v1

The skin must export a component named `App` (usually
`export component App inherits Window`) that declares these properties and
callbacks at its root. Names may be written with `-` or `_`.

### Version

| Name | Declaration | |
|---|---|---|
| `skin-contract` | `out property <int> skin-contract: 1;` | The contract version the skin was written for. |

### Set by Tessera (`in` properties)

| Name | Type | Required | Meaning |
|---|---|---|---|
| `screen` | `int` | yes | What to show: `0` library, `1` playing, `2` paused (the menu over the game). |
| `games` | `[Game]` | yes | The library, in display order. |
| `selected` | `int` | yes | Index of the selected game in `games`. |
| `frame` | `image` | yes | The game picture, already scaled and with effects applied. |
| `frame-x`, `frame-y`, `frame-width`, `frame-height` | `length` | yes | Where to draw `frame`, in the window's coordinates. Draw it exactly there and at exactly that size (`image-fit: fill`): Tessera has worked out a whole-pixel scale, and any other size blurs it. |
| `menu` | `[string]` | yes | The pause menu's items. |
| `menu-item` | `int` | yes | Index of the highlighted menu item. |
| `game-title` | `string` | no | The running game's title. |
| `toasts` | `[string]` | no | Short notices ("Paused", "Resumed where you left off"), oldest first. Each stays about 3 seconds. |
| `library-status` | `string` | no | What to tell the user when `games` is empty ("Looking for games…", "Choose the folder your games are in."); empty when there are games. |
| `can-add-folders` | `bool` | no | The platform can ask the user for a game folder (Android). Show a way to do it: Start does it from the library, and so does A when the library is empty. |

`Game` is a struct the skin declares with exactly these fields (Slint
rejects a value with fields the skin's struct lacks, so adding a field
is a new contract version):

```slint
export struct Game { title: string, system: string, thumb: image }
```

`system` is the system's name, such as `Game Boy`, or empty when it isn't
known yet (games inside a `.zip`). `thumb` is empty for now; box art comes
in milestone 3.2. If the skin's `Game` doesn't match, the log says so and
the library stays empty.

### Read by Tessera (`out` properties)

| Name | Type | Required | Meaning |
|---|---|---|---|
| `columns` | `int` | no | How many games fit in a row of the library grid, so Up and Down move by a row. Without it, the library moves as a single column. |

### Callbacks

| Name | Required | Meaning |
|---|---|---|
| `tile-clicked(int)` | no | A game was tapped or clicked: starts it. |
| `menu-clicked(int)` | no | A menu item was tapped or clicked. |
| `add-folder-clicked()` | no | The skin's add-folder control was tapped or clicked: asks the user for a game folder, where `can-add-folders` is true. |

Controllers and keys work without these; they add touch and mouse.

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

Within a version, names are only ever **added**, and only as optional ones,
so a skin written for v1 keeps working on every Tessera that implements v1.
Removing, renaming or retyping a name, or making one required, means a new
version.
