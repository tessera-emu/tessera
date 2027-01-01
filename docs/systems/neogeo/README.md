# Neo Geo and Neo Geo CD

Not playable yet. Cartridge games that aren't scrambled start, and show their
text without the sprites and the sound. The scrambled ones and the discs say
they can't be played yet. [The plan](plan.md) has what comes next.

The crate is `systems/neogeo`:

| File | What it has |
|---|---|
| `board.rs` | What the two processors are wired to, and how they keep together |
| `video.rs` | The picture chip: its memory, the beam, its interrupts, and the text |
| `ym2610.rs` | The sound chip: its timers and registers so far |
| `rtc.rs` | The arcade board's clock |
| `cart.rs`, `bios.rs` | The cartridge's chips and the board's own |
| `console.rs` | The whole, as the app runs it |

It needs `neogeo.zip` in the BIOS folder, and takes the first arcade BIOS in
it that it knows, Europe's before the others.

## Testing

`cargo test --release -p tessera-neogeo --test diag` runs the diagnostics
BIOS, which has to find no fault. It needs the files that
`tools/fetch-neogeo-test-roms.sh` downloads and your own `neogeo.zip`, in
`test-roms/neogeo` or wherever `TESSERA_NEOGEO_BIOS` says. Without them it
passes and says so.

## How a game is known

- **An archive** (`mslug.zip`) holds a cartridge's chips, each a file. It's
  known by their CRC-32s, which the zip's directory lists, so nothing is
  unpacked and its name doesn't matter. The library shows the full title.
  - **A variant** can leave the chips it shares to the original's archive, which
    then has to be beside it. Until it is, the game stays in the library under
    its file's name.
  - **Several in one archive** show as the one it's named for, or the original.
  - Zip only for now, not 7z.
- **`.neo`**, one file with all the chips, is known by its first bytes, and
  shown by its file's name.
- **A disc** has `IPL.TXT` in its root folder, the list of what the console
  loads first.

The code is `crates/loader/src/neogeo.rs` and `disc::neo_geo`.

## The list of games

`crates/loader/src/neogeo.tsv` is made by `tools/make-neogeo-list.py` from
[MAME's list](https://github.com/mamedev/mame/blob/master/hash/neogeo.xml),
which is CC0. It has each chip's place too: a game is put together from its
chips as a `.neo` file's image, which is all the core takes.
Copies with boards of their own aren't in it.
