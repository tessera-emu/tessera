# Design brief: Tessera's look

Screenshots of Tessera's built-in skin as of Phase 3.4, for design
exploration (the "Visual identity" item in [the roadmap](../ROADMAP.md),
Phase 3.7). Only homebrew and test ROMs appear: libbet (Damian Yerrick,
zlib licence), dmg-acid2 (Matt Currie, MIT) and made-up test entries
("Alpha Quest" and the like, which have no pictures).

## The screenshots

Desktop, 1280×720:

| File | Screen |
|---|---|
| `01-library-grid.png` | Library, grid view: search, filter chips, cards with box art or the title screen |
| `02-library-list.png` | Library, list view |
| `03-playing.png` | A game playing (libbet's title screen) |
| `04-pause-menu.png` | Pause menu over the dimmed game |
| `05-playing-fps-counter.png` | In game, with the frame-rate counter on |
| `06-load-state.png` | Save slots, with pictures of where each was saved |
| `07-settings-general.png` … `12-settings-hotkeys.png` | Settings: General, Video, Audio, Game Boy, Controls, Hotkeys |

Android handheld (Retroid Pocket, 1920×1080):

| File | Screen |
|---|---|
| `13-android-hotkeys.png` | Settings, Hotkeys page, showing controller bindings only |

## Things to know before designing

- **It's driven by a controller first.** Everything works with a D-pad and
  face buttons: one item is always selected (the blue highlight), and the
  bar at the bottom shows which button does what (A Play, B Back, LB / RB
  Pages). Touch and mouse work too.
- **It runs on very different screens:** a desktop window of any size,
  1080p handhelds about 5 inches across, phones, and TVs seen from a sofa.
  Text and targets must stay readable at arm's length on a handheld.
- **Skins are Slint files** (`crates/app/skins/default.slint`), loaded at
  run time. A design has to be buildable from rectangles, text, images,
  rounded corners, borders, drop shadows and simple animations. The app
  fills in the data (games, rows, slots); a skin decides how it looks. See
  [`docs/skins.md`](../skins.md).
- **The game picture is the star.** Game Boy art is 160×144 pixels in four
  shades; screens should frame it, not compete with it. Later systems will
  have other resolutions and colours.
- **Today's style** is a dark neutral background (`#14161b`), dark grey
  cards and chips (`#22252d`, `#2c3039`), one accent blue (`#4f9dff`) for
  the selection, secondary text in `#9aa0ab`, the system font, 8 px corner
  radii. It's functional, not designed: everything here is up for change.
- Tessera has no logo or app icon yet.

## Prompt for Claude Design

Attach the screenshots, then:

> These are screenshots of Tessera, an open-source multi-system game
> emulator (Game Boy today, more systems later). Its interface is a set of
> screens: a game library (grid and list), the game playing, a pause menu,
> save-state slots, and a settings screen with pages of rows. It's used
> mostly with a game controller, on desktops, handheld gaming devices with
> 5-inch 1080p screens, phones and TVs, so one item is always visibly
> selected and a hint bar shows what each button does.
>
> The current look is a placeholder: dark grey and one accent blue. Please
> propose a visual identity for Tessera: a colour palette (with dark and
> light variants if they make sense), type scale, spacing, corner radii,
> how the selected item stands out, the button-hint bar, and a logo or
> wordmark idea (the name suggests mosaic tiles). Then redesign the
> library grid, the pause menu and one settings page in that style.
>
> Constraints:
> - It must stay readable and easy to navigate with only a D-pad and four
>   face buttons, on a 5-inch handheld at arm's length and on a TV from a
>   sofa.
> - It will be built in Slint: rectangles, text, images, gradients, rounded
>   corners, borders, drop shadows and simple animations. No blur behind
>   panels, no heavy effects.
> - The game's picture (often low-resolution pixel art) is the focus;
>   the interface should frame it, not compete with it.
> - Keep every element the screenshots show (filters, hints, toasts, the
>   frame-rate counter, slot pictures and times, settings help text).
>
> Give me two or three distinct directions first, each shown on the
> library grid, before going deeper on the one I pick. For the one I pick,
> list the design tokens (colours as hex, sizes in px) so they can be
> copied into code.

Follow-ups worth trying: the same screens at 1920×1080 for the handheld,
a "big picture" TV layout (roadmap Phase 3.6), and an app icon.
