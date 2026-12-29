# Performance

How fast and how light Tessera is, measured the same way each time, so a
change that costs something shows. The budgets it should stay within are in
the roadmap's performance pass.

## Running the benchmark

The benchmark plays the app by itself with a fixed script and prints a
table. It writes a made-up library of small Game Boy and Game Boy Color
files (once per size) and runs with a fresh config, so your library,
settings and saves aren't touched or used. Measure release builds: a debug
build says so in its report.

Desktop:

```
cargo build --release -p tessera-desktop
target/release/tessera bench 20
target/release/tessera bench 3000
```

With `TESSERA_SKIN` set to a skin file, it measures that skin instead of
the built-in one: a quick way to compare two versions of a change.

Android (the device connected over adb, with a release build installed by
`frontends/android/build-apk.ps1 -Release`, or `build-apk.sh --release`
on macOS and Linux):

```
frontends/android/bench.ps1 -Games 20
frontends/android/bench.ps1 -Games 3000
```

On Android the app is started with `files/bench` under
`/sdcard/Android/data/<app id>/` (Tessera Dev's,
`io.github.tessera_emu.tessera.dev`, unless `TESSERA_CHANNEL` says
otherwise) holding the number of games; the file is used up, and the results go to the log. Everywhere they
are also kept in `bench/results-<games>.md` in the data folder, next to the
made-up games.

## What it does

After the library is listed and every game read, it goes from all the
games back to Home (B) and along the top bar to the systems (RB), draws
them for 3 s unmeasured (phones keep the GPU slow until it has work), then
measures these phases, drawing every frame throughout:

| Phase | What happens |
|---|---|
| systems, still | The systems screen, 2 s, nothing pressed |
| systems, moving | Right and Left in turn, every 0.4 s, for 3 s |
| library, scrolling | The first system's games, Down held for 6 s |
| library, letters | R2 (next letter) every 0.3 s, for 3 s |
| settings | Settings, Down Down Up Up every 0.25 s, for 3 s |
| playing | A made-up game for 10 s: its program keeps the CPU busy and moves the background every line, so a real game costs no more |
| pause menu | Down and Up in turn, every 0.3 s, for 3 s |
| home | Quit to the library, LB to Home, which shows the game just played: 3 s, nothing pressed |

Until 2026-12-15 the letters were R1; since the one TV layout (#63) the
bumpers step along the top bar and the triggers jump by letter. The home
phase is new then too.

The columns:

- **fps**: frames drawn per second.
- **Late**: frames that came at least 1.5 times the usual gap after the
  one before: a refresh went by without a new frame.
- **Draw**: Slint drawing a frame on the CPU, the game's emulation and
  shader pass included; the GPU's own time shows only as fps and late
  frames.
- **Game**: the emulation and the game pass, while a game plays.
- **Tick**: the app's input tick (every 4 ms): input, navigation and what
  they change.
- **Memory**, after each phase: private bytes on Windows, the proportional
  set size (PSS) on Linux and Android, the physical footprint on macOS. The
  numbers aren't comparable across systems: Windows counts the graphics
  driver's memory in the process.

## The recorded profile (Android)

An Android release build is arranged around the code games run most:
rustc is given counts from real games (profile-guided optimization) and
lays out, inlines and orders branches to suit. Nothing the games do
changes. The counts are `frontends/android/pgo/<rustc version>.profdata`,
which `build-apk.sh --release` and `build-apk.ps1 -Release` use by
themselves.

To record them again, with a device connected and games on it:

```
tools/record-android-profile.sh /storage/<card>/ROMs
```

It takes about two minutes, and the script lists the games it plays. Do it
before a release if a core was added or much of one rewritten, and commit
the file. Until then changed functions are compiled as usual, without the
gain.

- **The counts fit one version of Rust.** The release workflow installs the
  one the file is named after, so Android keeps that Rust until the next
  recording. A build with another says there's no profile and goes on
  without it.
- **Functions are found by symbol name,** and cargo puts Tessera's version
  and the building machine into those names. `rustc-wrapper.rs` beside the
  file takes them out again, so one recording works for every version and
  on every machine.
- **Code none of the games reached** is compiled as usual, not as code that
  never runs: a game with a rare chip mustn't get slower for it.

What it's worth, on a Retroid Pocket 5, 2026-12-29: milliseconds a frame
without a window, both builds at once, on the processor's fast and slow
cores. The pictures and sound compared were the same. All but
*Virtua Racing* are games it wasn't recorded on.

| Game | Fast cores | | Slow cores | |
|---|--:|--:|--:|--:|
| *Link's Awakening DX* | 0.79 → 0.71 | −10% | 5.3 → 4.4 | −17% |
| *Kirby's Adventure* | 1.18 → 0.89 | −25% | 4.8 → 3.6 | −25% |
| *Space Harrier* | 0.80 → 0.64 | −20% | 2.7 → 2.1 | −23% |
| *Shining Force: Sword of Hajya* | 0.62 → 0.51 | −18% | 2.4 → 2.0 | −18% |
| *Contra: Hard Corps* | 2.06 → 1.70 | −17% | 10.2 → 8.6 | −16% |
| *Virtua Racing* | 3.94 → 3.45 | −12% | 13.4 → 10.6 | −21% |
| *Metroid Fusion* | 2.61 → 2.38 | −9% | 11.9 → 11.3 | −5% |
| *Mario Kart: Super Circuit* | 3.41 → 3.22 | −6% | 12.9 → 12.0 | −7% |
| *Chrono Trigger* | 4.38 → 3.47 | −21% | 13.2 → 10.3 | −22% |
| *Super Mario RPG* | 5.07 → 3.75 | −26% | 15.5 → 11.5 | −26% |
| *Rayman* | 1.02 → 0.98 | −4% | 22.1 → 17.7 | −20% |
| *Castlevania: Symphony of the Night* | 3.23 → 2.88 | −11% | 21.4 → 18.1 | −16% |
The app's own benchmark gains less, 4.71 to 4.41 ms (Game, p50): its
made-up Game Boy game does one unusual thing over and over, and that time
has the shader pass in it.

### 2026-12-29, the Game Boy Advance's drawing

Drawing was a third of *Pokémon Emerald*'s time. The picture is still
worked out cycle by cycle where the game changes something, but between two
such places tiles, sprites and dots are now done in runs. 1,500 frames of 82
games have the same pictures, sound and states as before, and a test draws
random scenes both ways. On the Retroid Pocket 5, both builds with their
own recorded profile, milliseconds a frame:

| Game | Fast cores | Slow cores |
|---|--:|--:|
| *Pokémon Emerald* | 3.7 → 2.8 | 18.7 → 14.1 |
| *Metroid Fusion* | 3.1 → 1.9 | 10.6 → 6.5 |
| *Mario Kart: Super Circuit* | 3.9 → 2.4 | 14.8 → 8.4 |
| *Castlevania: Aria of Sorrow* | 3.3 → 2.0 | 18.1 → 12.3 |
| *Golden Sun* | 3.0 → 1.8 | 12.9 → 8.1 |
| *Rayman 3* | 4.5 → 2.9 | 18.5 → 12.8 |
| *Yoshi's Island* | 4.8 → 3.4 | 21.7 → 15.6 |
| *Doom* | 1.8 → 1.2 | 7.4 → 4.0 |

## Checks in CI

Two tests fail when something gets much slower, on every pull request:

- `a_large_library_makes_only_the_rows_on_screen` (`crates/app/src/skin.rs`):
  both built-in skins, as a grid and as a list, ask for no more than about a
  screen of a 3,000-game library.
- `no_system_got_much_slower` (`crates/loader/tests/speed.rs`): each
  system's time for a frame of a made-up game (the PlayStation's: a blank
  disc, so the bundled OpenBIOS plays its boot animation), next to a fixed piece of work
  timed on the same machine, since CI's machines differ. The limit is about
  twice what it takes, so it catches a large drop, not a few percent: use
  the benchmark for those. The log has the number on every run.

## Results

### 2026-12-12, on f3c00f1 plus the benchmark

**Desktop:** Ryzen 9 3900X, GeForce GTX 1070, 2560×1440 at 60 Hz,
Windows 11, Vulkan.

20 games (first frame 0.4 s, library listed and read 0.5 s):

| Phase | fps | Late | Draw p50 | p95 | p99 | Max | Game p50 | p99 | Tick p99 | Max | Memory |
|---|--:|--:|--:|--:|--:|--:|--:|--:|--:|--:|--:|
| systems, still | 60.0 | 0 | 1.53 ms | 1.69 ms | 1.71 ms | 1.82 ms | - | - | 0.13 ms | 0.18 ms | 461 MB |
| systems, moving | 60.0 | 0 | 1.50 ms | 1.78 ms | 6.54 ms | 6.56 ms | - | - | 0.18 ms | 0.18 ms | 463 MB |
| library, scrolling | 60.0 | 4 | 1.34 ms | 1.84 ms | 21.18 ms | 22.39 ms | - | - | 0.14 ms | 0.32 ms | 483 MB |
| library, letters | 60.0 | 1 | 1.33 ms | 1.88 ms | 21.93 ms | 22.57 ms | - | - | 0.16 ms | 0.29 ms | 483 MB |
| settings | 61.7 | 0 | 1.13 ms | 3.82 ms | 4.74 ms | 4.95 ms | - | - | 0.23 ms | 0.26 ms | 483 MB |
| playing | 60.0 | 0 | 0.76 ms | 0.88 ms | 1.08 ms | 1.60 ms | 0.60 ms | 0.80 ms | 0.13 ms | 0.53 ms | 495 MB |
| pause menu | 61.7 | 0 | 0.91 ms | 1.51 ms | 2.03 ms | 2.27 ms | - | - | 0.12 ms | 0.48 ms | 494 MB |

3,000 games (first frame 0.4 s, library listed and read 0.5 s):

| Phase | fps | Late | Draw p50 | p95 | p99 | Max | Game p50 | p99 | Tick p99 | Max | Memory |
|---|--:|--:|--:|--:|--:|--:|--:|--:|--:|--:|--:|
| systems, still | 60.0 | 0 | 1.61 ms | 1.86 ms | 2.04 ms | 2.06 ms | - | - | 1.42 ms | 1.47 ms | 470 MB |
| systems, moving | 60.0 | 0 | 1.61 ms | 1.99 ms | 6.25 ms | 6.33 ms | - | - | 2.26 ms | 2.40 ms | 472 MB |
| library, scrolling | 49.0 | 14 | 15.21 ms | 23.71 ms | 27.16 ms | 28.95 ms | - | - | 0.30 ms | 0.36 ms | 510 MB |
| library, letters | 58.0 | 18 | 1.34 ms | 20.46 ms | 22.47 ms | 24.66 ms | - | - | 0.29 ms | 0.33 ms | 510 MB |
| settings | 61.7 | 0 | 1.11 ms | 4.00 ms | 4.68 ms | 4.89 ms | - | - | 0.25 ms | 0.32 ms | 510 MB |
| playing | 60.0 | 0 | 0.80 ms | 0.90 ms | 1.07 ms | 1.30 ms | 0.64 ms | 0.86 ms | 0.11 ms | 0.19 ms | 512 MB |
| pause menu | 61.7 | 0 | 0.94 ms | 1.49 ms | 2.05 ms | 2.13 ms | - | - | 0.13 ms | 0.36 ms | 512 MB |

**Retroid Pocket 5:** Snapdragon 865 (SM8250), 1080×1920 at 60 Hz,
Android 13, Vulkan.

20 games (first frame 0.2 s, library listed and read 0.2 s):

| Phase | fps | Late | Draw p50 | p95 | p99 | Max | Game p50 | p99 | Tick p99 | Max | Memory |
|---|--:|--:|--:|--:|--:|--:|--:|--:|--:|--:|--:|
| systems, still | 60.5 | 0 | 9.70 ms | 10.76 ms | 11.38 ms | 12.38 ms | - | - | 0.23 ms | 0.24 ms | 134 MB |
| systems, moving | 60.0 | 0 | 9.80 ms | 11.35 ms | 20.63 ms | 21.40 ms | - | - | 0.39 ms | 12.42 ms | 134 MB |
| library, scrolling | 59.5 | 1 | 5.03 ms | 17.46 ms | 19.35 ms | 66.24 ms | - | - | 0.23 ms | 1.73 ms | 142 MB |
| library, letters | 60.3 | 0 | 5.09 ms | 16.91 ms | 18.65 ms | 18.87 ms | - | - | 0.79 ms | 4.16 ms | 142 MB |
| settings | 60.3 | 9 | 8.08 ms | 14.68 ms | 16.23 ms | 16.68 ms | - | - | 0.69 ms | 0.69 ms | 142 MB |
| playing | 60.0 | 0 | 4.19 ms | 4.67 ms | 5.12 ms | 6.47 ms | 3.84 ms | 4.66 ms | 0.33 ms | 0.52 ms | 143 MB |
| pause menu | 60.7 | 0 | 5.42 ms | 7.10 ms | 9.28 ms | 9.83 ms | - | - | 0.27 ms | 0.29 ms | 143 MB |

3,000 games (first frame 0.3 s, library listed and read 0.2 s):

| Phase | fps | Late | Draw p50 | p95 | p99 | Max | Game p50 | p99 | Tick p99 | Max | Memory |
|---|--:|--:|--:|--:|--:|--:|--:|--:|--:|--:|--:|
| systems, still | 60.5 | 0 | 3.15 ms | 10.22 ms | 11.31 ms | 11.88 ms | - | - | 7.37 ms | 7.99 ms | 146 MB |
| systems, moving | 60.0 | 0 | 3.18 ms | 3.67 ms | 7.99 ms | 8.16 ms | - | - | 3.57 ms | 7.74 ms | 147 MB |
| library, scrolling | 59.5 | 1 | 9.92 ms | 18.69 ms | 19.83 ms | 64.22 ms | - | - | 0.24 ms | 0.80 ms | 156 MB |
| library, letters | 57.3 | 9 | 6.39 ms | 19.97 ms | 21.98 ms | 22.41 ms | - | - | 0.30 ms | 3.77 ms | 156 MB |
| settings | 60.0 | 8 | 8.24 ms | 14.71 ms | 15.61 ms | 15.69 ms | - | - | 0.59 ms | 0.69 ms | 156 MB |
| playing | 60.0 | 0 | 4.20 ms | 4.66 ms | 4.87 ms | 6.20 ms | 3.85 ms | 4.42 ms | 0.25 ms | 0.43 ms | 155 MB |
| pause menu | 60.7 | 0 | 5.34 ms | 7.23 ms | 8.89 ms | 9.30 ms | - | - | 0.22 ms | 0.25 ms | 156 MB |

**What they show**, against the proposed budgets:

- Playing is within budget on both: 3.9 ms a frame for the emulation and
  game pass on the Retroid (budget 5 ms), 0.6 ms on the desktop.
- Scrolling a 3,000-game library is the slowest thing in the app: on the
  desktop half the frames take 15 ms to draw and it falls to 49 fps; on
  the Retroid half take 10 ms and the slowest 19-64 ms. With 20 games the
  same scroll is 1.3 ms (desktop) and 5 ms (Retroid), with some frames
  over 17 ms on both. (Fixed the same day: see below.)
- The systems screen on the Retroid takes 9.7 ms a frame with 20 games but
  3.2 ms with 3,000, run after run: something on it costs more with a
  small library.
- With 3,000 games the input tick on the systems screen reaches 7.4 ms on
  the Retroid (1.4 ms on the desktop), against 0.2 ms with 20: work that
  grows with the library runs there while nothing is pressed.
- Settings on the Retroid: 8 ms a frame, 15 ms at the 95th percentile, and
  8-9 late frames in 3 s.
- Memory grows about 12 MB from 20 to 3,000 games on the Retroid (146
  against 134 MB on the systems screen), about 4 KB a game: in line with
  the entries themselves.
- A first scan of 3,000 small files takes well under a second on both; the
  2,881-game SD card stays the real test of startup.

### 2026-12-12, library scrolling

The selected card grew by animating its size, so for a quarter of a second
after each move its mosaic's 20 tiles were laid out again on every frame;
holding a direction kept that going. It now grows by a transform
(`transform-scale` in `Card`), which draws the same thing without a new
layout. Before and after, library phases only:

| Machine, games | Phase | fps | Late | Draw p50 | p95 | p99 |
|---|---|--:|--:|--:|--:|--:|
| Desktop, 20 | scrolling, before | 60.0 | 4 | 1.34 ms | 1.84 ms | 21.18 ms |
| Desktop, 20 | scrolling, after | 60.8 | 0 | 1.36 ms | 1.73 ms | 1.85 ms |
| Desktop, 3,000 | scrolling, before | 49.0 | 14 | 15.21 ms | 23.71 ms | 27.16 ms |
| Desktop, 3,000 | scrolling, after | 59.3 | 0 | 1.37 ms | 9.49 ms | 10.71 ms |
| Desktop, 3,000 | letters, before | 58.0 | 18 | 1.34 ms | 20.46 ms | 22.47 ms |
| Desktop, 3,000 | letters, after | 56.7 | 19 | 1.42 ms | 24.90 ms | 28.52 ms |
| Retroid, 3,000 | scrolling, before | 59.5 | 1 | 9.92 ms | 18.69 ms | 19.83 ms |
| Retroid, 3,000 | scrolling, after | 59.7 | 1 | 6.40 ms | 13.25 ms | 13.53 ms |
| Retroid, 3,000 | letters, before | 57.3 | 9 | 6.39 ms | 19.97 ms | 21.98 ms |
| Retroid, 3,000 | letters, after | 56.7 | 9 | 6.47 ms | 20.93 ms | 22.53 ms |

What's left is making rows: one scrolling in costs about 10 ms on the
desktop, and a letter jump, which replaces every row on the screen, 20-28
ms there and on the Retroid, a late frame each time. Ruled out on the way:
the list's re-centering when its height changes, the mosaic's repeater
(20 tiles written out cost the same), the cards' clipping, and rounded
tiles. On the Retroid even cards without a mosaic draw no faster, so its
6 ms is the rest of the screen.

### 2026-12-15, on e1185a1 with the benchmark following the TV layout

The same machines, release builds, after the one TV layout (#63) and its
home screen. Desktop:

20 games (first frame 0.4 s, library listed and read 0.6 s):

| Phase | fps | Late | Draw p50 | p95 | p99 | Max | Game p50 | p99 | Tick p99 | Max | Memory |
|---|--:|--:|--:|--:|--:|--:|--:|--:|--:|--:|--:|
| systems, still | 60.5 | 0 | 1.71 ms | 1.84 ms | 1.96 ms | 2.04 ms | - | - | 0.11 ms | 0.11 ms | 457 MB |
| systems, moving | 60.0 | 0 | 1.50 ms | 2.18 ms | 6.67 ms | 6.88 ms | - | - | 0.12 ms | 0.14 ms | 458 MB |
| library, scrolling | 60.7 | 0 | 1.83 ms | 2.24 ms | 2.39 ms | 8.93 ms | - | - | 0.12 ms | 0.15 ms | 465 MB |
| library, letters | 60.3 | 0 | 1.75 ms | 2.11 ms | 2.46 ms | 2.58 ms | - | - | 0.07 ms | 0.10 ms | 465 MB |
| settings | 61.7 | 0 | 1.10 ms | 3.66 ms | 4.38 ms | 4.56 ms | - | - | 0.20 ms | 0.26 ms | 465 MB |
| playing | 60.0 | 1 | 0.78 ms | 0.89 ms | 1.12 ms | 1.44 ms | 0.63 ms | 0.86 ms | 0.13 ms | 0.53 ms | 469 MB |
| pause menu | 61.7 | 0 | 0.92 ms | 1.46 ms | 1.97 ms | 2.06 ms | - | - | 0.09 ms | 0.14 ms | 469 MB |
| home | 61.7 | 0 | 1.39 ms | 1.81 ms | 2.09 ms | 2.72 ms | - | - | 0.11 ms | 0.47 ms | 476 MB |

3,000 games (first frame 0.4 s, library listed and read 5.1 s):

| Phase | fps | Late | Draw p50 | p95 | p99 | Max | Game p50 | p99 | Tick p99 | Max | Memory |
|---|--:|--:|--:|--:|--:|--:|--:|--:|--:|--:|--:|
| systems, still | 61.0 | 0 | 1.53 ms | 1.79 ms | 2.16 ms | 4.12 ms | - | - | 1.35 ms | 1.37 ms | 477 MB |
| systems, moving | 60.0 | 0 | 1.48 ms | 2.13 ms | 6.14 ms | 6.26 ms | - | - | 2.32 ms | 2.37 ms | 478 MB |
| library, scrolling | 59.3 | 0 | 2.00 ms | 10.19 ms | 11.41 ms | 13.34 ms | - | - | 0.10 ms | 0.16 ms | 485 MB |
| library, letters | 56.7 | 19 | 2.18 ms | 22.72 ms | 25.33 ms | 28.55 ms | - | - | 0.12 ms | 0.16 ms | 492 MB |
| settings | 61.7 | 0 | 1.11 ms | 3.68 ms | 4.88 ms | 5.02 ms | - | - | 0.21 ms | 0.27 ms | 492 MB |
| playing | 60.0 | 1 | 0.79 ms | 0.90 ms | 1.11 ms | 1.25 ms | 0.63 ms | 0.87 ms | 0.10 ms | 0.17 ms | 493 MB |
| pause menu | 61.7 | 0 | 0.91 ms | 1.42 ms | 1.74 ms | 2.02 ms | - | - | 0.08 ms | 0.17 ms | 493 MB |
| home | 61.7 | 0 | 1.48 ms | 1.67 ms | 1.89 ms | 1.92 ms | - | - | 1.02 ms | 1.15 ms | 502 MB |

Retroid Pocket 5, 20 games (first frame 0.2 s, library listed and read 0.2 s):

| Phase | fps | Late | Draw p50 | p95 | p99 | Max | Game p50 | p99 | Tick p99 | Max | Memory |
|---|--:|--:|--:|--:|--:|--:|--:|--:|--:|--:|--:|
| systems, still | 60.0 | 0 | 9.82 ms | 10.75 ms | 10.88 ms | 11.01 ms | - | - | 0.38 ms | 0.38 ms | 132 MB |
| systems, moving | 60.3 | 0 | 9.78 ms | 10.70 ms | 20.86 ms | 20.89 ms | - | - | 0.39 ms | 12.28 ms | 133 MB |
| library, scrolling | 60.0 | 1 | 5.42 ms | 6.61 ms | 7.02 ms | 35.79 ms | - | - | 0.13 ms | 0.19 ms | 138 MB |
| library, letters | 60.0 | 0 | 5.43 ms | 5.75 ms | 5.90 ms | 5.96 ms | - | - | 0.13 ms | 3.70 ms | 138 MB |
| settings | 60.3 | 1 | 6.92 ms | 12.34 ms | 15.08 ms | 15.50 ms | - | - | 0.58 ms | 0.84 ms | 137 MB |
| playing | 60.1 | 0 | 3.43 ms | 3.96 ms | 4.28 ms | 5.72 ms | 3.09 ms | 3.78 ms | 0.21 ms | 0.29 ms | 138 MB |
| pause menu | 60.7 | 0 | 4.71 ms | 6.66 ms | 9.18 ms | 9.87 ms | - | - | 0.24 ms | 0.32 ms | 139 MB |
| home | 60.7 | 0 | 6.15 ms | 6.91 ms | 7.98 ms | 8.57 ms | - | - | 0.43 ms | 4.39 ms | 137 MB |

3,000 games (first frame 0.2 s, library listed and read 0.2 s):

| Phase | fps | Late | Draw p50 | p95 | p99 | Max | Game p50 | p99 | Tick p99 | Max | Memory |
|---|--:|--:|--:|--:|--:|--:|--:|--:|--:|--:|--:|
| systems, still | 60.0 | 0 | 3.21 ms | 11.21 ms | 11.42 ms | 11.64 ms | - | - | 7.81 ms | 7.97 ms | 146 MB |
| systems, moving | 60.3 | 0 | 3.20 ms | 3.90 ms | 7.69 ms | 7.90 ms | - | - | 3.73 ms | 12.76 ms | 146 MB |
| library, scrolling | 60.0 | 1 | 7.22 ms | 14.04 ms | 14.22 ms | 28.33 ms | - | - | 0.13 ms | 0.16 ms | 152 MB |
| library, letters | 56.7 | 9 | 7.29 ms | 19.99 ms | 21.42 ms | 21.63 ms | - | - | 0.15 ms | 3.85 ms | 152 MB |
| settings | 60.3 | 1 | 7.04 ms | 12.50 ms | 14.75 ms | 14.85 ms | - | - | 0.50 ms | 0.63 ms | 152 MB |
| playing | 60.1 | 0 | 3.46 ms | 3.98 ms | 4.23 ms | 5.03 ms | 3.13 ms | 3.67 ms | 0.21 ms | 0.26 ms | 152 MB |
| pause menu | 60.7 | 0 | 4.94 ms | 6.63 ms | 8.12 ms | 8.60 ms | - | - | 0.23 ms | 0.44 ms | 153 MB |
| home | 61.0 | 0 | 5.99 ms | 6.77 ms | 8.37 ms | 11.14 ms | - | - | 5.59 ms | 5.90 ms | 147 MB |

**What they show**, against the 2026-12-12 run:

- Playing on the Retroid: 3.1 ms a frame for the emulation and game pass
  (3.8 ms before), inside the 5 ms budget; on the desktop 0.6 ms, as
  before.
- Home, new: 6 ms a frame on the Retroid and 1.4-1.5 ms on the desktop,
  no late frames. With 3,000 games its input tick reaches 5.6 ms on the
  Retroid (1 ms on the desktop) against 0.4 ms with 20: like the systems
  screen's (7.8 ms there), work that grows with the library runs while
  nothing is pressed.
- Scrolling 20 games on the Retroid is steadier: 6.6 ms at the 95th
  percentile, against 17.5 ms.
- Settings on the Retroid: 6.9 ms a frame and 1 late frame, against 8 ms
  and 8-9.
- Letter jumps in a 3,000-game library still cost a late frame each, as
  before: 9 in 3 s on the Retroid, 19 on the desktop.
- The desktop's first scan of 3,000 games took 5.1 s this time, against
  0.5 s: the made-up games were written on 2026-12-12 and that run read
  them minutes later, this one from disk. The Retroid's took 0.2 s, as
  before.

### 2026-12-15, the Game Boy's dot-by-dot pixel pipeline

The pixel FIFO draws a line the way the hardware does, a dot at a time, in
place of a whole line at once. Retroid, 20 games, the playing phase; main
and the branch were run in turn, twice each, the same evening:

| Build | fps | Late | Draw p50 | p95 | p99 | Game p50 | p99 |
|---|--:|--:|--:|--:|--:|--:|--:|
| main, f3e4b9a (no pixel FIFO) | 60.1 | 0 | 4.21 ms | 4.70 ms | 4.96 ms | 3.86 ms | 4.44 ms |
| the FIFO as first written | 60.1 | 0 | 8.49 ms | 9.15 ms | 9.48 ms | 8.20 ms | 9.09 ms |
| the FIFO, sped up | 60.1 | 0 | 4.93 ms | 5.47 ms | 5.69 ms | 4.59 ms | 5.29 ms |

Inside the 5 ms budget, though the slowest 1% of frames aren't. What made
the difference, each with the same picture and sound in every frame of 147
one-minute runs, and all test ROMs passing:

- The pipeline ran on every CPU cycle of mode 3. Nothing outside can see
  how far it is until a register it reads changes or the line could end,
  so it now runs only then.
- Eight dots with nothing in them but a tile (no object or window edge
  near, no write) are done in one go.
- The Color's palettes are kept as RGBA, not converted for each pixel.
- Outside the PPU: reading a ROM byte no longer divides, and a cartridge
  with no clock, camera or motor has nothing to do each cycle.

At full clock, headless on the desktop, for 3,000 frames:

| Game | main | FIFO, first | FIFO, sped up |
|---|--:|--:|--:|
| the benchmark's | 2,370 fps | 960 fps | 1,630 fps |
| Kirby's Dream Land 2 | 1,790 fps | 920 fps | 1,760 fps |
| Donkey Kong Country (Color) | 1,000 fps | 580 fps | 1,060 fps |

The benchmark's game writes the scroll register all through every line,
the worst case for this; real games run about as fast as before the FIFO.

The other phases match between the two builds. Both draw home (7.3 ms),
the pause menu (5.5 ms) and settings (8.1 ms, 6-9 late frames) about 1 ms
slower than the earlier run that day, so that's the device, not the code:
compare builds run side by side.

### 2026-12-17, the performance pass

On cd1f251, the same desktop and Retroid, release builds before and after
run the same way. What changed:

- **The input tick counted the library.** On the systems screen and Home,
  every tick (4 ms) went through all the games to count what Left and Right
  can reach. The counts are now kept from when the screen was shown.
- **Each card drew its own icon.** A game without a picture shows its
  system's icon twice (once as its shadow), and Slint drew the SVG and made
  a texture for each. Icons are now drawn once per size and color and
  shared (`crates/app/src/icons.rs`, `Theme.drawn-at` in the skins). This
  was most of a letter jump's cost on the desktop.
- **The library reuses its rows.** It makes as many as fit on the screen,
  plus one, and gives them other games as it scrolls, in place of making
  each row that comes in. On the Retroid this took the last late frames out
  of letter jumps.
- **Settings rebuilt every row on each press.** It now changes only the
  rows that differ (`skin::set_rows`).

| Machine, games | | Before | After |
|---|---|--:|--:|
| Desktop, 3,000 | library, scrolling: draw p95 | 11.0 ms | 6.5 ms |
| Desktop, 3,000 | library, letters: draw p95, late frames | 16.6 ms, 10 | 7.4 ms, 0 |
| Desktop, 3,000 | systems, moving: tick p99 | 2.40 ms | 0.09 ms |
| Desktop, 3,000 | home: tick p99 | 1.14 ms | 0.06 ms |
| Desktop, 3,000 | settings: draw p95 | 2.6 ms | 1.8 ms |
| Desktop, 3,000 | memory, over every phase | 432-453 MB | 429-437 MB |
| Retroid, 3,000 | library, scrolling: draw p95 | 14.6 ms | 10.5 ms |
| Retroid, 3,000 | library, letters: draw p95, late frames | 19.3 ms, 9 | 12.2 ms, 0 |
| Retroid, 3,000 | systems, moving: tick p99 | 3.83 ms | 0.25 ms |
| Retroid, 3,000 | home: tick p99 | 5.65 ms | 0.23 ms |
| Retroid, 3,000 | settings: draw p95, late frames | 15.8 ms, 10 | 11.8 ms, 0 |
| Retroid, 20 | settings: draw p95, late frames | 15.6 ms, 11 | 12.9 ms, 0 |
| Retroid, 3,000 | memory, over every phase | 124-130 MB | 113-115 MB |

**Draw times on the Retroid depend on the core.** Its processor has four
slow cores, three fast ones and one faster still, and Android moves a thread
with little to do to the slow ones. That's why the systems screen took 9.8
ms a frame with 20 games and 3.5 ms with 3,000: the counting above kept the
app busy enough for a fast core. Without it, 3,000 games take 9.7 ms too.
Settings, the pause menu and the game itself are also mostly drawn on slow
cores. So for menus, look at the late frames first; compare draw times only
between builds with the same load.

What's left: the first row scrolled in after opening the library on the
Retroid takes about 32 ms, one late frame, with 20 games as with 3,000.

Desktop, 20 games (first frame 0.5 s, library listed and read 0.6 s):

| Phase | fps | Late | Draw p50 | p95 | p99 | Max | Game p50 | p99 | Tick p99 | Max | Memory |
|---|--:|--:|--:|--:|--:|--:|--:|--:|--:|--:|--:|
| systems, still | 60.0 | 0 | 2.35 ms | 2.53 ms | 2.59 ms | 2.68 ms | - | - | 0.13 ms | 0.14 ms | 423 MB |
| systems, moving | 60.0 | 0 | 2.31 ms | 2.75 ms | 3.37 ms | 4.29 ms | - | - | 0.09 ms | 0.09 ms | 423 MB |
| library, scrolling | 60.8 | 0 | 3.91 ms | 4.64 ms | 4.97 ms | 10.18 ms | - | - | 0.07 ms | 0.11 ms | 425 MB |
| library, letters | 60.0 | 0 | 3.92 ms | 4.50 ms | 4.91 ms | 4.98 ms | - | - | 0.08 ms | 0.08 ms | 425 MB |
| settings | 61.7 | 0 | 1.38 ms | 1.75 ms | 2.12 ms | 2.33 ms | - | - | 0.18 ms | 0.27 ms | 425 MB |
| playing | 60.1 | 0 | 0.95 ms | 1.08 ms | 1.30 ms | 1.88 ms | 0.80 ms | 0.98 ms | 0.07 ms | 0.09 ms | 424 MB |
| pause menu | 61.7 | 0 | 1.08 ms | 1.45 ms | 1.89 ms | 1.90 ms | - | - | 0.09 ms | 0.11 ms | 425 MB |
| home | 61.7 | 0 | 1.44 ms | 1.82 ms | 2.05 ms | 2.06 ms | - | - | 0.07 ms | 0.11 ms | 429 MB |

Desktop, 3,000 games (first frame 0.5 s, library listed and read 4.7 s):

| Phase | fps | Late | Draw p50 | p95 | p99 | Max | Game p50 | p99 | Tick p99 | Max | Memory |
|---|--:|--:|--:|--:|--:|--:|--:|--:|--:|--:|--:|
| systems, still | 60.0 | 0 | 2.27 ms | 2.70 ms | 3.02 ms | 3.11 ms | - | - | 0.06 ms | 0.06 ms | 429 MB |
| systems, moving | 60.0 | 0 | 2.24 ms | 2.69 ms | 2.96 ms | 4.45 ms | - | - | 0.09 ms | 0.11 ms | 430 MB |
| library, scrolling | 60.8 | 0 | 4.92 ms | 6.46 ms | 6.75 ms | 7.09 ms | - | - | 0.09 ms | 0.22 ms | 432 MB |
| library, letters | 60.0 | 0 | 4.97 ms | 7.39 ms | 7.87 ms | 8.47 ms | - | - | 0.11 ms | 0.12 ms | 432 MB |
| settings | 61.7 | 0 | 1.43 ms | 1.78 ms | 1.98 ms | 2.69 ms | - | - | 0.19 ms | 0.34 ms | 432 MB |
| playing | 60.1 | 0 | 0.94 ms | 1.05 ms | 1.22 ms | 1.66 ms | 0.79 ms | 0.98 ms | 0.05 ms | 0.10 ms | 429 MB |
| pause menu | 61.7 | 0 | 1.20 ms | 1.53 ms | 2.03 ms | 2.09 ms | - | - | 0.10 ms | 0.57 ms | 430 MB |
| home | 61.7 | 0 | 1.42 ms | 1.81 ms | 1.95 ms | 2.00 ms | - | - | 0.06 ms | 0.14 ms | 437 MB |

Retroid Pocket 5, 20 games (first frame 0.3 s, library listed and read 0.3 s):

| Phase | fps | Late | Draw p50 | p95 | p99 | Max | Game p50 | p99 | Tick p99 | Max | Memory |
|---|--:|--:|--:|--:|--:|--:|--:|--:|--:|--:|--:|
| systems, still | 60.0 | 0 | 9.87 ms | 10.90 ms | 11.18 ms | 11.56 ms | - | - | 0.19 ms | 0.20 ms | 101 MB |
| systems, moving | 60.3 | 0 | 9.86 ms | 11.01 ms | 12.28 ms | 13.16 ms | - | - | 0.22 ms | 10.10 ms | 101 MB |
| library, scrolling | 60.0 | 1 | 5.46 ms | 6.76 ms | 7.35 ms | 31.72 ms | - | - | 0.15 ms | 0.27 ms | 103 MB |
| library, letters | 60.3 | 0 | 5.49 ms | 6.31 ms | 6.81 ms | 6.86 ms | - | - | 0.13 ms | 3.31 ms | 103 MB |
| settings | 60.3 | 0 | 8.31 ms | 12.88 ms | 15.05 ms | 15.95 ms | - | - | 0.87 ms | 1.08 ms | 102 MB |
| playing | 60.1 | 0 | 4.99 ms | 5.60 ms | 5.87 ms | 6.19 ms | 4.63 ms | 5.47 ms | 0.24 ms | 0.30 ms | 103 MB |
| pause menu | 60.3 | 0 | 6.18 ms | 9.48 ms | 11.33 ms | 12.06 ms | - | - | 0.24 ms | 0.25 ms | 103 MB |
| home | 60.7 | 0 | 7.33 ms | 8.03 ms | 8.45 ms | 8.90 ms | - | - | 0.25 ms | 0.30 ms | 104 MB |

Retroid Pocket 5, 3,000 games (first frame 0.3 s, library listed and read 0.5 s):

| Phase | fps | Late | Draw p50 | p95 | p99 | Max | Game p50 | p99 | Tick p99 | Max | Memory |
|---|--:|--:|--:|--:|--:|--:|--:|--:|--:|--:|--:|
| systems, still | 60.5 | 0 | 9.74 ms | 10.73 ms | 11.20 ms | 12.96 ms | - | - | 0.15 ms | 0.26 ms | 114 MB |
| systems, moving | 60.3 | 0 | 10.05 ms | 11.46 ms | 12.81 ms | 19.48 ms | - | - | 0.25 ms | 11.14 ms | 115 MB |
| library, scrolling | 60.0 | 1 | 6.99 ms | 10.50 ms | 11.63 ms | 33.29 ms | - | - | 0.15 ms | 0.25 ms | 113 MB |
| library, letters | 60.0 | 0 | 7.05 ms | 12.16 ms | 12.70 ms | 13.18 ms | - | - | 0.14 ms | 3.29 ms | 113 MB |
| settings | 60.0 | 0 | 8.36 ms | 11.79 ms | 13.81 ms | 16.29 ms | - | - | 1.19 ms | 1.48 ms | 113 MB |
| playing | 60.0 | 0 | 4.99 ms | 5.53 ms | 5.73 ms | 6.49 ms | 4.64 ms | 5.28 ms | 0.24 ms | 0.37 ms | 114 MB |
| pause menu | 60.7 | 0 | 6.38 ms | 8.64 ms | 10.64 ms | 11.38 ms | - | - | 0.25 ms | 0.25 ms | 113 MB |
| home | 60.3 | 0 | 7.38 ms | 8.13 ms | 8.81 ms | 9.08 ms | - | - | 0.23 ms | 0.25 ms | 114 MB |

The desktop took 4.7 s to read the 3,000 games in this run and 0.6 s in four
more right after it; what held up the first isn't known.

## Memory on the desktop, 2026-12-16

Looking into 400 MB on Home, and 560 MB after resizing the window. On macOS
(physical footprint), with a 2,881-game library:

| | main | now |
|---|--:|--:|
| Home, the library cached | 111 MB | 82 MB |
| after the first scan (30 s) | 245 MB | 143 MB |
| Home, after resizing the window 1,050 steps | 248 MB | 160-190 MB |

After a resize, 55 MB of that is the larger window's own three pictures.
The skin takes less where the allocator happens to have pages to give back;
some starts stay at 108 MB. What it was:

- **The compiled skin:** Slint keeps its compiler's state, twice, for
  editors: 33 MB of the heap (`vendor/slint-interpreter`).
- **Letters at every size:** the text's textures were never freed, and each
  step of a resize adds more (`vendor/femtovg`).

- **Round clips:** each clipped box with round corners is a texture and a
  render pass of its own, and a game's card had two. Cards no longer clip,
  and a picture only clips when there is one: 200 of Metal's command lists
  in place of 518 after a scan, and 30-40 MB less then.

While a game plays (a 1150 × 708 window on a Retina screen) it's 310 MB, of
which about 190 MB is Metal's own: a program that only clears its window 60
times a second takes 149 MB on the same Mac. It comes with anything that
keeps drawing, whatever is drawn, and goes 2 s after the picture stands
still. The window's own pictures are three of its size: 36 MB there, about
100 MB at 4K.

Still there: the first scan's freed memory doesn't all go back to macOS.

### On Windows and the Retroid

The benchmark with 3,000 games, release builds side by side: 9e9d2a4
(before), a3e6bc3 (the changes above) and fd36476 (the same with cheats and
player profiles). The desktop is the Windows PC of the first results.
Windows ran twice each and the Retroid once; the Retroid's "now" is
fd36476. Memory is the range over every phase:

| | before | now | with player profiles |
|---|--:|--:|--:|
| Windows (private bytes) | 465-509 MB | 425-451 MB | 430-452 MB |
| Retroid (PSS) | 148-156 MB | - | 130-136 MB |

Frame times on the Retroid are the same. Android draws with Skia, so of the
changes only the skin's two apply there. On Windows the cards draw
differently:

| Windows | before | now |
|---|--:|--:|
| library, scrolling: draw p50 | 2.1-2.2 ms | 5.2-5.3 ms |
| library, letters: draw p95 | 23-25 ms | 17-18 ms |
| library, letters: late frames in 3 s | 19 | 13-14 |
| systems, still: draw p50 | 1.4-1.6 ms | 2.3 ms |

The same program with the old skin gives the old times, so it's the cards:
a clipped card was a picture drawn again only when it changed, and now its
mosaic's tiles are drawn every frame. The usual frame costs more, and the
slow ones, when new cards appear, cost less.

Resizing on Windows at 100% scale, from All games just after the first scan
(1,050 sizes, then 1,050 more of another shape, then both again):

| Resize steps | before | now |
|---|--:|--:|
| 0 | 472 MB | 432 MB |
| 1,050 | 545 MB | 480 MB |
| 2,100 | 564 MB | 505 MB |
| 4,200 | 569 MB | 509 MB |

Both stop growing once the sizes repeat. The text's limit saves less here
than on a Retina screen, and something else still seems to be kept for each
new size: not found yet.
