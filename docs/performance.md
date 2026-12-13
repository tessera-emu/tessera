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
`frontends/android/build-apk.ps1 -Release`):

```
frontends/android/bench.ps1 -Games 20
frontends/android/bench.ps1 -Games 3000
```

On Android the app is started with `files/bench` under
`/sdcard/Android/data/io.github.tessera_emu.tessera/` holding the number of
games; the file is used up, and the results go to the log. Everywhere they
are also kept in `bench/results-<games>.md` in the data folder, next to the
made-up games.

## What it does

After the library is listed and every game read, it draws the systems
screen for 3 s unmeasured (phones keep the GPU slow until it has work), then
measures these phases, drawing every frame throughout:

| Phase | What happens |
|---|---|
| systems, still | The systems screen, 2 s, nothing pressed |
| systems, moving | Right and Left in turn, every 0.4 s, for 3 s |
| library, scrolling | The first system's games, Down held for 6 s |
| library, letters | R1 (next letter) every 0.3 s, for 3 s |
| settings | Settings, Down Down Up Up every 0.25 s, for 3 s |
| playing | A made-up game for 10 s: its program keeps the CPU busy and moves the background every line, so a real game costs no more |
| pause menu | Down and Up in turn, every 0.3 s, for 3 s |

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
