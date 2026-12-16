# Patched copy of `femtovg` 0.28.0

The 2D renderer Slint draws with on desktop, copied from crates.io without
its book, tests and dev-dependencies, and with one change, marked `TESSERA`
in the source (`src/lib.rs`, in `flush_to_output()` and `flush()`):

- **The glyph atlas starts again once it passes 16 textures.** femtovg keeps
  every letter it has drawn, at every size, in 1 MB textures, and never
  frees any. Tessera scales its text to the window, so each step of resizing
  a window is a new set of sizes: dragging one about took 150 MB and kept it.
  No one screen needs 16; the letters in use are drawn again the next frame.

Used through `[patch.crates-io]` in the workspace `Cargo.toml`. To be
proposed to femtovg upstream; drop this copy once it ships a limit of its
own. When Slint moves to a newer femtovg, copy that version and make the
change again. License: MIT or Apache-2.0, as upstream.
