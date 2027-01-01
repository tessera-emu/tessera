# Neo Geo and Neo Geo CD

Not playable yet. The library knows the games, and starting one says so.
[The plan](plan.md) has what comes next.

The crate is `systems/neogeo`.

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
which is CC0. It has each chip's place too, for when a game is put together.
Copies with boards of their own aren't in it.
