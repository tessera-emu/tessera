# Neo Geo and Neo Geo CD

Cartridge games and CDs [can be played](compatibility.md). [The plan](plan.md) has how it was built.

The crate is `systems/neogeo`:

| File | What it has |
|---|---|
| `board.rs` | What the two processors are wired to, and how they keep together |
| `video.rs` | The picture chip: its memory, the beam, its interrupts, the sprites and the text |
| `ym2610.rs` | The sound chip: its registers, its timers and the mix |
| `fm.rs`, `squares.rs`, `samples.rs` | Its four FM voices, its three square waves and its seven channels of samples, ported from [ymfm](https://github.com/aaronsgiles/ymfm) |
| `rtc.rs` | The arcade board's clock |
| `cart.rs`, `bios.rs` | The cartridge's chips and the board's own |
| `scramble.rs` | Puts right what the later cartridges scrambled, as a game loads |
| `guard.rs` | The chips that choose the program's bank or answer questions |
| `controls.rs` | What the players hold, and how each puts it on the board's lines |
| `console.rs` | The whole, as the app runs it |
| `cd/` | The Neo Geo CD: its board, its drive, its BIOS and the whole |

It needs `neogeo.zip` in the BIOS folder, or a game's archive with the BIOS's
chips in it too. The Region setting picks the BIOS, and Europe's serves where
there's none for a region. As a home console it takes `aes.zip`, or the
Universe BIOS from `neogeo.zip`.

A game's save is the arcade board's 64 KB of memory, then the memory card's
2 KB, and for *Jockey Grand Prix* the cartridge's 8 KB. Coins go in with Select, which is Select on the home console.

The BIOS tests its memory for some five seconds at the start, twice when a game
has no save yet. The real board shows that as a green screen of letters. Here it's black
(`under_test` in `video.rs`), and takes as long.

## The CD

The same processors and chips, with 7 MB of memory where the cartridge was.
The BIOS fills it from the disc: a chip moves blocks about, and each memory has
to be taken from the chip that uses it first. The interrupts have
vectors of their own, which the board gives.

- **The BIOS** is known by what's in it, in either byte order: the CDZ's, the
  top loader's, the front loader's, and the Universe BIOS 3.3. They run
  unpatched.
- **The check for copies** counts the index marks on the first track, which disc
  images don't keep. `index` in `drive.rs` makes them up as the BIOSes expect
  them.
- **The Universe BIOS** has to be told which console it's in. Here the
  console is the one it takes it for.
- **The chip that shrinks sprites** (`000-lo.lo`) isn't needed from the player:
  `shrink_table` in `board.rs` makes the same.
- **Faster loading** runs up to eight pictures in the time of one while
  the disc gives data, and shows and plays the last.

A game's save is the console's 8 KB of memory.

## Controllers

The game chooses what it reads by writing to $380001, the lines of a
controller with more buttons than a pad.

- **The mahjong panel** has its keys in three rows, one for each line.
- **Four pads** share the two sides' lines, and the first line picks the pair.
  The BIOS has to know of them: only the last boards' do, so `bios.rs`
  takes `sp-45.sp1` or `japan-j3.bin` for them.
- **The ball and the dials** are counters, which `turn` in `console.rs` moves
  by whatever points at the picture, a stick or the arrows.

## Testing

`cargo test --release -p tessera-neogeo --test diag` runs the diagnostics
BIOS, which has to find no fault. It needs the files that
`tools/fetch-neogeo-test-roms.sh` downloads and your own `neogeo.zip`, in
`test-roms/neogeo` or wherever `TESSERA_NEOGEO_BIOS` says. Without them it
passes and says so.

`tools/compare-neogeo-sound.sh` sets the sound chip beside ymfm, built from its
C++, which it downloads: 24 scripts of register writes, and every sample and
every read has to be the same.

`tools/compare-neogeo-boards.sh` does the same for the scrambled cartridges,
with MAME's own code and random chips: all 32 kinds of board.

## The scrambled cartridges

MAME's list names each game's board, and `put_right` undoes what that board
scrambles, so the core always gets a `.neo` file's image as flash cartridges
have it. Which chip answers questions, and how the text's tiles are found
past the first 4,096, is then told from the game's number and a few bytes of
its program, as Geolith does, so a `.neo` file works the same.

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
