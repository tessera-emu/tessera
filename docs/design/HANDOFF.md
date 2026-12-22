# Design hand-off: Tessera's look

The chosen direction from the design round (December 2026), written down so
the skin can be built from this file alone. The full mock-ups live on a
private Claude Design canvas, "Tessera app design", in the maintainer's
claude.ai account (sign in to open it):
<https://claude.ai/artifact/TYY4KY1gHgCBCeNJnMnXDw>

The brief for the old skin is in [README.md](README.md).

## Direction

- **Two ways in.** A system picker (pick a console, then its games) and a
  whole-library view (every game, filtered by a sidebar). A General setting,
  "Start in", picks which one opens first.
- **Dark purple** for the picker, playing, pause, save states and settings;
  **light** for the whole-library view. A General setting, "Theme", picks
  Dark, Light or System.
- **Orange is the accent, never the main color.** It marks the selected
  item, the confirm button glyph and small highlights (favorites, counts).
- **A always acts on the selected item.** No separate Play button: A on a
  game plays it, A on a system opens it.
- **Games without box art** get a soft diagonal gradient in their system's
  color with the title's initials; systems get the same with their short
  code (GB, SNES). No mosaic tiles in placeholders; the mosaic lives in the
  logo only.
- **Logo:** the Eras icon (`assets/icons/tessera.svg`) beside TESSERA in
  Chakra Petch 700, letter spacing 4%.

## Tokens (desktop, 1280×720)

### Color, dark

| Token | Hex |
|---|---|
| Background, top of gradient | `#221846` |
| Background, base | `#110C22` (gradient `#221846` → `#140F29` at 55% → `#110C22`) |
| Surface (cards, rows) | `#1D1638` |
| Raised (buttons, chips) | `#2A2150` |
| Selected surface | `#2F2560` |
| Line | `#2C2452` (rules `#2F2658`) |
| Hint glyph | `#3A2F6B` |
| Text | `#F1EEFC` |
| Muted text | `#B3AAD3` |
| Help text | `#D6CFF0` |
| Brand violet (switches, active segment) | `#7C5CFF` |
| Focus orange | `#FF8A3D` |

### Color, light

| Token | Hex |
|---|---|
| Background | `#F6F4FB` |
| Surface | `#FFFFFF` |
| Line | `#E4E0F0` |
| Sidebar | `#1D1638` |
| Text | `#17122B` |
| Muted text | `#5F5878` |
| Brand violet | `#6A4CF0` |
| Focus orange (darker, for contrast on white) | `#E8620F` |

Placeholder gradients, per system hue `h`: dark `hsl(h 30% 30%)` →
`hsl(h 28% 21%)` with text `hsl(h 32% 64%)`; light `hsl(h 50% 95%)` →
`hsl(h 38% 87%)` with text `hsl(h 28% 56%)`. Sample hues: Game Boy 100,
Game Boy Color 330, GBA 250, NES 0, SNES 275, N64 140, Genesis 225.

### Type

Chakra Petch for display, titles and section headings; Inter for everything
else.

| Use | Font | Size |
|---|---|---|
| Display (selected system or game) | Chakra Petch 700 | 60–64 |
| Title | Chakra Petch 700 | 32 |
| Section | Chakra Petch 600 | 20 |
| Rows, menu items | Inter 600 | 17 |
| Body, tabs, card titles | Inter 500–600 | 15–16 |
| Labels, hints | Inter 500–600 | 13–14, never smaller |

### Spacing, radii, targets

- Spacing: 4 (tile gaps), 8 (inside cards), 12 (icon to text), 16 (between
  cards), 24 (between groups), 32 (screen edge).
- Radii: 6 small, 10 pictures, 12 buttons, 16 cards, 18 panels, pill for
  chips and hint glyphs.
- Targets at least 44 px tall.

### Selection

- Selected item: surface `#2F2560`, 3 px ring of focus orange, glow
  `0 14 30 -10` at 60% of the orange, lifted 6 px (cards) or not (rows),
  150 ms ease.
- Light screens: 4 px ring of `#E8620F`.
- Tabs and filters: 3 px orange underline on the active one.

### Button hints

- 28 px glyphs (circles for A/B/X/Y, pills for LB / RB, Select, Start), 8 px
  to the label, 22 px between hints.
- Only the confirm glyph (A) is orange; the rest are `#3A2F6B` (dark) or
  `#1D1638` (light).
- The bar sits 20 px above the bottom edge with a 1 px rule above it.

## Form factors

One set of tokens, scaled per screen. Lay out by the scaled sizes, then fit
fewer items rather than shrinking them.

| Form factor | Canvas | Scale | Notes |
|---|---|---|---|
| Desktop window | 1280×720 | 1× | Base sizes above |
| Handheld, 5 in 1080p | 1920×1080 | ~2.4× type, ~2× layout | Body 36, minimum 28–30, hint glyphs 60, ring 6. Card density as on desktop (5 games per row); card titles 30–32 |
| TV, 10 ft | 1920×1080 | ~2.4× | Margins 48 px at the sides and 36 px at the top (`Theme.page-x` and `page-top`), as on every screen since 2026-12-21; the boards had 96 and 54. Remote has only D-pad, OK, Back: top bar and tabs reached with Up; hints read "A · OK", "B · Back" |
| Handheld, 4:3 3.5 in | 640×480 | own sizes | Body 15–17 (minimum 15), titles 24–26, glyphs 26, ring 4, targets 40–44. Library sidebar becomes a chip row; 4 games per row; side panels dropped; one system's Options and Controls switch with Y |

## Screens

All drawn on the canvas, in dark and the form factors noted.

- **System picker** (desktop, handheld, 4:3): maker tabs (LB / RB), the
  selected system large (code, maker, name, game count, recently played),
  a row of system cards running off the right edge. A opens, X all games.
- **One system's games** (desktop, handheld, 4:3): Systems back button (B),
  All / Recently played / Favorites, 5 per row (4 on 4:3).
- **Whole library** (light; desktop, handheld, 4:3): sidebar with All games,
  Recently played, Favorites and a scrolling Systems list with swatches and
  counts; 5 per row. **List view**: rows with a small picture, title,
  favorite star, system and last played.
- **Search**: big field, results update while typing, QWERTY on-screen
  keyboard for controllers (Space, Delete, Clear, Done); a physical keyboard
  types straight in.
- **Pause menu** (desktop, TV, 4:3): left panel with the game's picture,
  name and system; Resume, Save state (shows the slot), Load state,
  Settings, Window size (Picture on TV and 4:3), Reset, Quit to library.
- **Save state** (desktop, TV, 4:3): 10 slots, 5×2 (4 per row on 4:3), Save /
  Load switch on LB / RB, empty slots offer "Save here", toast on save.
- **Settings tabs: General, Video, Audio, Systems, Hotkeys.** Rows with a
  help panel for the selected row.
  - General: Resume where you left off, Start in (new), Library view, Theme
    (new), Touch rewind and fast-forward.
  - Video: Scaling (Integer / Fit / Stretch, with a preview), Aspect
    correction, Frame-rate counter, Fullscreen, Borderless window.
  - Audio: Volume as a slider, Latency, Output.
  - Systems: a list grouped by maker (badge, name, what's changed, arrow).
    A opens that system's page: Options (Applies to, the system's own
    options) and Controls (profile, use with, bindings) side by side.
  - Hotkeys: controller combos as button chips ("Select + R1").
- **TV home**: the selected game large at the top, rows by system below
  ("Continue playing", then one row per system).
- **Frame-rate counter**: a small pill in the black bar ("60.0 fps · 100%"),
  orange while fast-forwarding.
- **Android touch controls**: translucent controls, d-pad left, A/B right,
  Select/Start under the game, rewind and fast-forward in the top corners,
  pause at top center; the pressed control lights orange.

## Building it

1. **Tokens in code.** One Slint globals file with the tokens above plus a
   scale value per form factor; every screen reads it.
2. **Restyle what exists** in `crates/app/skins/default.slint`: library grid
   and list, pause, save states, settings rows, hints, toasts, the
   frame-rate counter.
3. **Settings structure** in `crates/app/src/lib.rs`: `settings_pages()`
   gives General, Video, Audio, Systems, Hotkeys; Systems is a list that
   opens each system's page (today every system adds its own tab and its own
   controls tab, which won't scale to many systems).
4. **New screens and data:** the system picker and one system's games (games
   grouped by system, counts, recently played), search with the on-screen
   keyboard, and the Start in / Theme settings.

## Not decided

- "Start in" and "Theme" are proposals, not in the app yet.
- Help text written during design (check against what the settings do):
  Start in, Library view, Theme, Latency, Output, Aspect correction,
  Frame-rate counter, Fullscreen, Borderless window, Use with, each hotkey's
  one-line description.
- Where Open file goes on handhelds and TV (dropped from their top bars).
- Borderless window can be hidden on TV and handhelds.
