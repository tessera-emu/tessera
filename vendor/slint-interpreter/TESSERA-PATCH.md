# Patched copy of `slint-interpreter` 1.19.1

Slint's runtime compiler for skins, copied from crates.io without its tests,
and with one change, marked `TESSERA` in the source (`component.rs`,
`build_from_document()`):

- **The compiler's state goes once a skin is compiled.** Slint keeps it, and
  a second copy from before its optimizations, for the LSP and the live
  preview; nothing at run time reads either. For the built-in skin they're
  about 33 MB of the 50 MB it takes. With the `internal-highlight` feature,
  which those tools use, they're still kept.

Without them `ComponentDefinition::root_component()` (hidden, behind the
`internal` feature) panics; Tessera doesn't call it.

Used through `[patch.crates-io]` in the workspace `Cargo.toml`, on every
platform. To be proposed to Slint upstream; drop this copy once it ships.
When Slint is upgraded, copy that version and make the change again.
License: as upstream (see `LICENSES/`); Tessera uses it under GPL-3.0.
