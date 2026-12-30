# Troubleshooting

What to try when something doesn't work, and how to report it.

## Tessera won't open

- **Windows or macOS blocks it:** Tessera isn't signed yet. Allow it once, as
  [Installing](install.md) describes.
- **It closes at once:** update your graphics driver. Tessera draws with
  Vulkan on Windows and Linux.

## A game isn't in the library

- **Zipped PlayStation games** aren't read. Unpack them, or use `.chd`.
- **A `.bin` or `.iso` with no `.cue`** shows only from a folder named `psx`.
- **Folders too deep:** game folders are searched two levels down, and two
  more inside one named for a system (`gb`, `gbc`, `psx`).

## A PlayStation game doesn't start or stops

- Try it with a BIOS from your own console: a few games
  [don't run on the free one](playstation.md#bios).
- A European game may need its [`.sbi` file](playstation.md#european-games-with-copy-protection).
- Turn off **Recompiler** in Settings › Systems › PlayStation for that game.
  If that helps, please report it.

## A 32X game goes wrong

Turn off **Recompiler** in Settings › Systems › 32X for that game. If that
helps, please report it.

## A PlayStation game has no music

A `.bin`, `.img` or `.iso` alone doesn't say where its music is. Keep the
`.cue` file beside it.

## A game is slow

Press F3 twice for the detailed counter. Below 100% speed, lower the
PlayStation's Resolution, or choose no shader in Settings › Video.

## The picture has gaps or bent textures

Turn off **Precise geometry (PGXP)** for that game.

## The sticks do nothing

[Press Analog](playstation.md#analog-sticks).

## Reporting a problem

[Open an issue](https://github.com/tessera-emu/tessera/issues) with the game
and its region, where it happens, your device, and the version from
Settings › About. On a Mac or Linux, starting Tessera from a
terminal shows its log, which helps. Please don't attach games or BIOS files.
