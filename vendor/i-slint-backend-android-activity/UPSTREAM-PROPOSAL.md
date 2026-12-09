<!-- Draft of the issue to open on slint-ui/slint. Not posted yet. -->

# Android backend: a raw input hook, like `on_winit_window_event`

### Feature Description

On desktop, an application can see raw window events before Slint handles
them through `WinitWindowAccessor::on_winit_window_event` (behind
`unstable-winit-030`). The Android backend has no counterpart, so an app
can't read input that Slint doesn't map:

- **Game controller buttons, D-pad hats, sticks and triggers.** Slint drops
  them, and Android then turns an unhandled `BUTTON_B` into Back, which
  closes the activity.
- **Multi-touch with pointer ids.** Slint turns touches into a single
  pointer, so several fingers can't be tracked (for an on-screen gamepad,
  say).

### Proposal

A function in `i-slint-backend-android-activity` that installs a filter
seeing every `android_activity::input::InputEvent` before Slint does:

```rust
pub type InputFilter = Box<dyn Fn(&android_activity::input::InputEvent<'_>) -> bool>;

/// Install (or remove, with `None`) a function that sees every input event
/// before Slint. Returning `true` claims the event: Slint doesn't process it
/// and Android treats it as handled. Call after `slint::android::init()`.
pub fn set_input_filter(filter: Option<InputFilter>) -> Result<(), PlatformError>;
```

It sits next to `set_requested_graphics_api` and works the same way (it
needs the window adapter that `init` creates). Inside `process_inputs`, the
filter runs first; if it returns `true` the event gets
`InputStatus::Handled` and Slint's own mapping is skipped. Without a filter
nothing changes.

This is deliberately small and backend-specific, like the winit hook. It
doesn't compete with first-class gamepad events in Slint's own event API
(#12854); it lets apps that need raw input today get it, and would stay
useful for input Slint doesn't model.

### Product Impact

We're building an emulator frontend on Slint (GPL-3.0, Android and
desktop). On Android we use a patched copy of the backend with exactly this
hook: controllers drive both the menus and the games, multi-touch drove
an on-screen gamepad in our prototype, and touches we don't claim still
reach Slint items.
It has run on a Retroid Pocket 5 (Android 13) with its built-in controls
and injected gamepad events. The patch is about 30 lines across `lib.rs`
and `androidwindowadapter.rs`; happy to open a PR (and sign the CLA) if
the API looks right, or adjust it (for example, to pass a richer context
or a typed result instead of `bool`).
