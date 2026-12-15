# Patched copy of `i-slint-backend-android-activity` 1.19.1

Slint's Android backend, copied unchanged from crates.io except for one
addition, marked `TESSERA PATCH` in the source:

- `set_input_filter()` (`lib.rs`) installs a function that sees every
  Android `InputEvent` before Slint does and can claim it
  (`androidwindowadapter.rs`, `process_inputs`).

- `set_scale_policy()` (`lib.rs`) installs a function that picks the
  window's scale factor from the density's and the window's size
  (`androidwindowadapter.rs`, `wanted_scale_factor`, used when the window
  appears, on a configuration change and on every resize).

Why the scale policy: Slint scales by the density alone (`dpi / 160`), so a
1080p handheld at 360 dpi gets 2.25× and an 853×480 logical screen, smaller
than the 1280×720 the screens are designed for. Tessera scales the 1280×720
design to fill the screen instead (`tessera_app::screen_scale`), as it does
on desktop.

Why the input filter: on desktop the app reads raw physical keys (and, later, multi-touch)
through Slint's winit hook. The Android backend has no such hook; it handles
touches internally and drops game controller buttons (and Android then turns
an unhandled B button into Back). See `docs/gui-evaluation.md`.

Used through `[patch.crates-io]` in the workspace `Cargo.toml`, by
`frontends/android` and the Android spike. To be proposed to Slint upstream;
drop this copy once a hook like it ships. Licence: as upstream (see
`LICENSES/`); Tessera uses it under GPL-3.0.
