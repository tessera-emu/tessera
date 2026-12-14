# Skin hand-off: OLED

A black-and-white skin for OLED screens, written down so it can be built
from this file alone. The mock-ups are on a private Claude Design canvas,
"Tessera OLED skin", in the maintainer's claude.ai account:
<https://claude.ai/artifact/Jzp4rWpBobTviYH7ET1gja>

It is the built-in skin with new colors and lines: everything the built-in
skin has, this skin has (screens, controls, hints, toasts, the color mark,
Settings' Theme row), and it adds nothing the built-in skin doesn't, except
dimming idle menus (below). The built-in skin's direction is in
[HANDOFF.md](HANDOFF.md); how skins load is in [skins.md](../skins.md).

## Direction

- **Every unused pixel is off.** The background is pure black (`#000000`)
  everywhere, so an OLED screen leaves most of each menu dark.
- **White draws the interface.** Text, lines, icons and the selection are
  white or gray. There are no surfaces, gradients, shadows or glows; the
  one exception is Home's picture fade.
- **Color only where it carries meaning:** game pictures, box art,
  save-slot pictures, and the color mark on Game Boy games that also play
  in color, which keeps the built-in skin's colors. System icons and
  placeholders are gray and white.
- **Straight lines.** No rounded corners anywhere. Lines are 1 px.
- **Underline, never fill.** The current tab, choice or view is white text
  with a 2 px white underline. The only white fill on any screen is the A
  button's glyph in the hints.
- **Corner brackets mark the selection** on cards, slots and rows.
- **The selection is the brightest thing on screen.** Unselected titles,
  icons and tabs sit at gray (`#8C8C8C` to `#D4D4D4`).
- **The built-in fonts only:** Chakra Petch 600 for display, Inter for the
  rest. No font is added.

## Tokens

The canvas boards are 1280 × 720, the TV design (1920 × 1080) at 2/3, which
is how Tessera scales it on every screen (`Theme.form-factor` is always 2).
All sizes below are board pixels; multiply by 1.5 for the 1920 × 1080
design units `default.slint` uses (`* u`).

### Color

| Token | Hex | Use |
|---|---|---|
| Background | `#000000` | Every screen, panel and card |
| Row divider | `#1A1A1A` | Between list and menu rows |
| Rule | `#262626` | Hint-bar rule, tab-row rule, card and thumbnail frames, mosaic tile |
| Button frame | `#333333` | Bar buttons, back buttons, slot frames |
| Glyph frame | `#4D4D4D` | Hint glyphs, a switch that's off |
| Label | `#737373` | Counts, column heads, the version, an off switch's knob (4.6:1) |
| Unselected | `#8C8C8C` | Unselected icons, tabs, card titles, choices |
| Secondary | `#A6A6A6` | Hint labels, unselected bar tabs, a screen's system label |
| Help | `#C4C4C4` | Settings help text |
| Unselected row | `#D4D4D4` | Text of unselected rows |
| Text | `#FFFFFF` | Text, selection, underlines, brackets, the A glyph |

Mosaic tiles: `#0D0D0D`, `#141414`, `#1C1C1C`, `#262626` (see
Placeholders).

### Type

| Use | Font | Size |
|---|---|---|
| Home title (the game in focus) | Chakra Petch 600 | 80 |
| Systems: the system in focus | Chakra Petch 600 | 56 |
| One system's name | Chakra Petch 600 | 36 |
| Screen title (All games, Save state, Settings) | Chakra Petch 600 | 32 |
| Pause menu: the game's name | Chakra Petch 600 | 30 |
| Settings help title | Chakra Petch 600 | 22 |
| Wordmark TESSERA | Chakra Petch 600 | 20, letter spacing 0.32 em |
| Home detail ("Saved to slot 3, 2 hours ago") | Inter 400 | 20 |
| Rows, menu items | Inter 500 | 17 |
| Bar tabs | Inter 600 current, 500 others | 16 |
| Tabs, card titles, body, help | Inter 400–500 | 15 (help line height 1.55) |
| Hint labels, buttons | Inter 500 | 14 |
| Labels and counts ("RECENTLY PLAYED", "SLOT 03", "6 GAMES") | Inter 500, upper case, tabular figures | 12–13, letter spacing 0.14 em |

Chakra Petch is built in at 600 and 700 only; don't ask for 500. No
negative letter spacing.

### Shape and spacing

- Corner radius 0 everywhere (`radius-*` tokens all 0).
- Lines 1 px; underlines and brackets 2 px.
- No shadows, glows, lift, blur or gradients (Home's fade aside).
- Screen edge 32 (Home's left edge 64: the 96 px TV safe area at 2/3).
- 16 between groups, 16–20 between cards, 18 between grid rows.
- Targets at least 44: bar buttons 48, tabs 44, rows 56–64.

## Selection and controls

| Thing | Selected or current | Others |
|---|---|---|
| Card, save slot | 1 px white frame, title and icon white, 4 corner brackets 7 px outside the frame | 1 px `#262626` frame, title and icon `#8C8C8C` |
| Row (pause menu, settings, All games list) | 1 px white frame drawn inside the row, text white, brackets 5 px outside | `#D4D4D4` text, `#1A1A1A` divider below |
| Bar tab (Home, Systems, All games) | White, Inter 600, 2 px white underline | `#A6A6A6`, Inter 500 |
| Tab row (makers, filters, systems, settings pages) | White, 2 px white underline | `#8C8C8C` |
| Choice (a setting's choices, Save / Load, grid / list) | Same as a tab: white and underlined, no box around the set | `#8C8C8C` |
| Switch, 52 × 28, square 20 px knob | On: white frame, white knob at the right | Off: `#4D4D4D` frame, `#737373` knob at the left |

- **Brackets:** each 14 × 14, two 2 px white strokes. No lift or growth;
  the built-in 150 ms ease can fade them in.
- **The bar's focus** (`nav-row` 2): the canvas doesn't draw it. Put the
  brackets around the current bar tab, the way the built-in skin moves its
  ring there.
- **The tab row's focus** (`nav-row` 1): brackets around the current tab.
- **Hints:** 26 px square glyphs with a 1 px `#4D4D4D` frame and a white
  letter; pills (8 px padding) for LB RB, Start, Select. A is the one
  white-filled glyph, with a black letter. 8 px from glyph to label, 24
  between hints. The bar is 48 tall, 20 above the bottom edge, with a 1 px
  `#262626` rule over it. Home's hints are 36 px ("A · OK" on the A).
- **The bumpers beside the bar's tabs** (LB, RB) and the trigger labels at
  the ends of tab rows (L2, R2, LB, RB) use the glyph style, or `#737373`
  12 px text for the triggers.
- **Toasts:** 44 tall, 1 px white frame, black inside, a 14 px check for a
  done thing, Inter 500 14 white; bottom-right, above the hint bar.

## Placeholders

The mosaic, as in the built-in skin, in grays:

- 5 × 4 tiles filling the picture, 2 px gaps and 2 px padding (1 px on a
  list row's thumbnail).
- Tile `k` (0–19) of picture `n` is
  `["#0D0D0D", "#141414", "#1C1C1C", "#262626"][(k * 7 + n * 3 + floor(k / 4)) % 4]`,
  `n` being the title's length for a game and the system's place for a
  system: the built-in `Mosaic`'s pattern with its lightness steps swapped
  for these.
- The system's icon centered on it, about 62% of the shorter side (as the
  built-in `Mosaic`), white on the selected card, `#8C8C8C` on the others.
  No dark shadow copy under the icon.
- No monogram tile: a game with no picture shows its system's icon.

**Icons are outlines.** Tessera's own system icons are solid one-color
SVGs. This skin ships outline versions as `systems/<ES-DE folder>.svg`
(`gb.svg`, `snes.svg`…), tinted white or `#8C8C8C` with `colorize`. The
canvas draws them from the console set (handhelds as the console, home
consoles from above) at stroke widths of about 1.3 on the 48-unit grid on a
card, 0.8 on the large tiles. The controller set works the same way.

## Screens

Every screen is on the canvas at 1280 × 720.

- **Home** (`screen` 6): the bar; the game in focus's picture top-right,
  547 × 492 at 85% opacity, under the built-in skin's two gradients in
  black: across, black to 42%, 80% black at 58%, clear at 80%; down, 60%
  black at the top, clear from 30% to 52%, black at 70%. On the left, 64 in
  and 140 down: the system (label style, `#A6A6A6`), the title (80), the
  detail (20, white: the built-in skin's orange line), the hints. Then
  "CONTINUE PLAYING", the count and a rule across, at 432; the row's cards
  at 462, 200 × 190 (picture 150), 20 apart, black behind each so the
  picture doesn't show through, running off the right edge. The version
  bottom-right in `#737373` 12, the update notice above it in white
  ("TESSERA 0.2.0 IS OUT").
- **Systems** (`screen` 4): the bar; the maker tabs; the system in focus,
  220 tall: its mosaic tile 261 wide with the icon at 150 and "01 / 12" and
  its code in the corners, then the maker (label), the name (56), the count
  (17, white), "RECENTLY PLAYED" and up to three 72 × 64 pictures (mosaic
  when there's none). Then "SYSTEMS", the count and a rule; system cards
  184 × 178 (mosaic area 112, icon 72, name 15, count label), 16 apart,
  running off the right edge.
- **One system's games** (`screen` 0, `library-system` set): the bar with
  Systems current; a 56-tall row with a 40 px framed icon, the name (36),
  "NINTENDO · 6 GAMES" and the filter tabs (All, Recently played,
  Favorites) at the right; five cards a row, 218 tall (picture 162), 16
  apart with 18 between rows; title, a 14 px white star for a favorite, and
  when it was played as a label.
- **All games** (`screen` 0, `library-system` ""): the bar with All games
  current; the system tabs (All, then each system), and at the right of
  that row the game count and the grid / list choice; in list view, column
  heads (TITLE, SYSTEM, LAST PLAYED) and 58-tall rows: a 56 × 48 picture or
  mosaic, the title (16) and star, the system (14, 75%), when it was played
  (label, 75%). The grid view is One system's games' grid.
- **Pause menu** (`screen` 2): the game behind at 35% opacity (no blur); a
  400-wide black panel on the left with a 1 px `#262626` edge: the game's
  picture 80 × 72, its name (30) and system (label), the menu rows (56 tall,
  18 px line icons, the detail at the right in label style at 60%), the
  hints at the bottom. "PAUSED" with a pause mark top-right.
- **Save state** (`slot-action` set): a back button with the game's name,
  the title (Save state or Load state, 32), Save / Load as choices and the
  LB RB label; ten slots, five by two, 192 tall (picture 150), "SLOT 01"
  and when it was saved under each; a used slot has a solid `#333333`
  frame, an empty one a dashed one with "+ Save here" (Save) or "Empty"
  (Load).
- **Settings** (`screen` 3): a back button and the title; the page tabs
  with LB and RB at the ends; 64-tall rows with each setting's control at
  the right; a 340-wide help column with a 1 px edge: "01 / 05", the
  setting (22), the help (15), and its default as a label. NEW badges are
  1 px outlined in the row's text color. General › Theme keeps its choices
  (Dark, Light, System) for the skins that use it, such as Library; this
  skin is black whichever is chosen.

### Not drawn yet

Follow the same rules for these: black, 1 px lines, underlines for
current, brackets for selected, labels in Inter caps.

- Search (`screen` 5): the field as a 1 px `#333333` box; on-screen keys as
  `#262626`-framed squares, the focused key in brackets.
- The other settings pages: Video, Audio (the slider: a 1 px track and a
  white square thumb), Systems and a system's page, Hotkeys and Button
  names (binding chips 1 px framed, like hint glyphs), About, Folders.
- The FPS counter (Simple and Advanced): white text on black, a 1 px
  `#333333` frame, no colored dot.
- The empty library, touch controls (1 px white outlines at
  `touch-opacity`), the playing screen's toasts.
- Small 4:3 screens (`Theme.compact`): the built-in skin's compact sizes.

## Building it

- **A skin folder:** `OLED/skin.slint` (start from a copy of
  `crates/app/skins/default.slint`), `OLED/tokens.slint` (a copy of the
  built-in one with this palette and radii), and `OLED/systems/*.svg` (the
  outline icons). It installs into the skins folder (skins.md) and is
  picked under General › Skin.
- **Most of it is the tokens.** Point `background`, `base`, `surface`,
  `raised`, `selected`, `trough`, the library and sidebar colors at black;
  `line`, `rule` and `ring` at `#262626`, `#262626` and `#333333`; `text`
  at white, `muted` at `#A6A6A6`, `help` at `#C4C4C4`, `dim` at `#737373`;
  `orange`, `focus` and `violet` at white; every `radius-*` at 0; `lift` at
  0. Ignore `light`: the skin is always black.
- **The rest is in the skin:** the corner brackets in place of `Card`'s
  ring and glow, underlines in place of `Segmented`, `Toggle` and the bar's
  filled tab, the hint glyphs' squares, the gray mosaic, the white logo
  (the mark as white tiles: one square, then 2 × 2, 4 × 4 and 8 × 8 tiles),
  and the gradient colors on Home.
- **Nothing to strip** when copying `default.slint`: it has only the TV
  screens (the Desktop, Handheld and 4:3 ones went in PR 63), with the
  `Theme.compact` sizes for small 4:3 screens.

## Dimming idle menus

OLED screens burn in: pixels that stay lit and bright for hours age faster
than their neighbors and leave a faint ghost. White, unmoving lines are the
worst case, and this skin's bar, tab rows and hint bar are exactly that.

- After 3 minutes with no input on a menu screen (Home, Systems, a
  system's games, All games, Settings, the pause menu), fade the whole
  interface to 25% over 1 s. Any input brings it back at once, and that
  input does nothing else.
- Never while a game plays; the game's own picture is the game's business.
- **It needs one contract addition:** Tessera knows when the last key,
  button or touch came; a skin doesn't (presses that change nothing never
  reach it). Something like `in property <bool> idle` (or the seconds since
  the last input), set by Tessera, which also swallows the waking press.

## Decided

- **Nothing beyond the built-in skin.** The canvas's clock in the hint bar
  ("14:32") and time played beside "PAUSED" ("00:41:07") aren't in the
  built-in skin or the contract: left out.
- **The color mark stays in color.**
- **General › Theme stays,** for the skins that use it (Library); OLED is
  always black.
- **Idle menus dim,** as above.
