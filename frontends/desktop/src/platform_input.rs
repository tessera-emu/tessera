//! The desktop's input source: keys from the window (winit, through
//! Slint's winit hook) and controllers from SDL3 (gamepad mappings, rumble).
//! Both become the session's input codes; files dropped on the window come
//! along with them.

use std::cell::RefCell;
use std::collections::{BTreeSet, HashMap};
use std::rc::Rc;

use anyhow::Result;
use slint::winit_030::{EventResult, WinitWindowAccessor, winit};
use tessera_app::{InputFrame, InputSource};
use winit::dpi::PhysicalPosition;
use winit::event::{MouseButton, TouchPhase, WindowEvent};
use winit::keyboard::{Key, KeyCode, KeyLocation, NamedKey, PhysicalKey};
use winit::window::CursorGrabMode;

use crate::input::SdlInput;

#[derive(Default)]
struct Keys {
    /// Keys held, as input codes.
    held: HashMap<PhysicalKey, String>,
    /// Keys pressed since the last poll, so a quick tap still counts.
    pressed: BTreeSet<String>,
    /// Files dropped on the window since the last poll.
    dropped: Vec<std::path::PathBuf>,
    /// Fingers on the screen, by id, in physical pixels.
    touches: HashMap<u64, (f32, f32)>,
    /// A finger went down since the last poll.
    touch_began: bool,
    /// With `TESSERA_MOUSE_TOUCH` set, the mouse is a finger.
    mouse_touch: bool,
    /// Where the mouse is, and whether its left button is down, or was since
    /// the last poll.
    cursor: (f32, f32),
    mouse_down: bool,
    mouse_clicked: bool,
}

pub struct DesktopInput {
    // Kept alive: dropping it shuts SDL down.
    _sdl: sdl3::Sdl,
    events: sdl3::EventPump,
    pads: SdlInput,
    keys: Rc<RefCell<Keys>>,
    /// The mouse is held in the window.
    holding: bool,
    /// The system wouldn't: not to be asked every poll.
    cant_hold: bool,
    /// Until then, controllers that turn up were there at startup: no
    /// notice for those.
    quiet_until: std::time::Instant,
    connected: Vec<String>,
    disconnected: Vec<String>,
}

impl DesktopInput {
    pub fn new(sdl: &sdl3::Sdl) -> Result<Self> {
        let pads = SdlInput::new(sdl.gamepad()?);
        let events = sdl.event_pump()?;
        Ok(Self {
            _sdl: sdl.clone(),
            events,
            pads,
            keys: Rc::default(),
            holding: false,
            cant_hold: false,
            quiet_until: std::time::Instant::now() + std::time::Duration::from_millis(1500),
            connected: Vec::new(),
            disconnected: Vec::new(),
        })
    }
}

impl InputSource for DesktopInput {
    fn attach(&mut self, window: &slint::Window) {
        let keys = self.keys.clone();
        keys.borrow_mut().mouse_touch = std::env::var_os("TESSERA_MOUSE_TOUCH").is_some();
        window.on_winit_window_event(move |_, event| {
            let Ok(mut keys) = keys.try_borrow_mut() else {
                return EventResult::Propagate;
            };
            match event {
                WindowEvent::KeyboardInput { event, .. } => {
                    if event.state.is_pressed() {
                        let name = key_by_meaning(&event.logical_key, event.location)
                            .map(str::to_string)
                            .or(match event.physical_key {
                                PhysicalKey::Code(code) => sdl_key_name(code),
                                PhysicalKey::Unidentified(_) => None,
                            });
                        if let Some(name) = name {
                            let c = format!("Key:{name}");
                            keys.pressed.insert(c.clone());
                            keys.held.insert(event.physical_key, c);
                        }
                    } else {
                        keys.held.remove(&event.physical_key);
                    }
                }
                // Keys released while the window is in the background never
                // report their release.
                WindowEvent::Focused(false) => keys.held.clear(),
                WindowEvent::DroppedFile(path) => keys.dropped.push(path.clone()),
                WindowEvent::Touch(t) => {
                    let at = (t.location.x as f32, t.location.y as f32);
                    match t.phase {
                        TouchPhase::Started => {
                            keys.touch_began = true;
                            keys.touches.insert(t.id, at);
                        }
                        TouchPhase::Moved => {
                            keys.touches.insert(t.id, at);
                        }
                        TouchPhase::Ended | TouchPhase::Cancelled => {
                            keys.touches.remove(&t.id);
                        }
                    }
                }
                WindowEvent::CursorMoved { position, .. } => {
                    keys.cursor = (position.x as f32, position.y as f32);
                }
                WindowEvent::MouseInput { state, button: MouseButton::Left, .. } => {
                    keys.mouse_down = state.is_pressed();
                    keys.mouse_clicked |= keys.mouse_down;
                    keys.touch_began |= keys.mouse_down && keys.mouse_touch;
                }
                _ => {}
            }
            EventResult::Propagate
        });
    }

    fn poll(&mut self) -> InputFrame {
        for event in self.events.poll_iter() {
            match event {
                sdl3::event::Event::GamepadAdded { which, .. } => {
                    if let Some(name) = self.pads.gamepad_added(which)
                        && std::time::Instant::now() >= self.quiet_until
                    {
                        self.connected.push(name);
                    }
                }
                sdl3::event::Event::GamepadRemoved { which, .. } => {
                    self.disconnected.extend(self.pads.gamepad_removed(which));
                }
                // SDL turns SIGTERM and SIGINT into this: quit as the window's
                // close button does, so the game's state is saved.
                sdl3::event::Event::Quit { .. } => {
                    let _ = slint::quit_event_loop();
                }
                _ => {}
            }
        }
        let pads = self.pads.poll();
        let moved = crate::window::MOUSE_MOVED.take();
        // The last one's sticks count for them all.
        let analog = pads.last().cloned().unwrap_or_default();
        let mut keys = self.keys.borrow_mut();
        let pressed = std::mem::take(&mut keys.pressed);
        let dropped = std::mem::take(&mut keys.dropped);
        let mut touches: Vec<(u64, f32, f32)> = keys.touches.iter().map(|(&id, &(x, y))| (id, x, y)).collect();
        if keys.mouse_down && keys.mouse_touch {
            // The mouse as a finger, with an id no touch has.
            touches.push((u64::MAX, keys.cursor.0, keys.cursor.1));
        }
        let touch_began = std::mem::take(&mut keys.touch_began);
        let clicked = std::mem::take(&mut keys.mouse_clicked) || keys.mouse_down;
        // As a finger it's in `touches`.
        let mouse = (!keys.mouse_touch).then_some((keys.cursor.0, keys.cursor.1, clicked));
        let key_codes: BTreeSet<String> = keys.held.values().cloned().chain(pressed).collect();
        InputFrame {
            // SDL's keyboard state is empty without an SDL window; keys come
            // from winit.
            codes: pads.iter().flat_map(|p| p.codes.iter().cloned()).chain(key_codes).collect(),
            left_stick: analog.left_stick,
            right_stick: analog.right_stick,
            triggers: analog.triggers,
            dropped,
            connected: std::mem::take(&mut self.connected),
            disconnected: std::mem::take(&mut self.disconnected),
            controllers: self.pads.names(),
            pads,
            touches,
            touch_began,
            mouse,
            mouse_moved: self.holding.then_some((moved.0 as f32, moved.1 as f32)),
        }
    }

    fn hold_mouse(&mut self, window: &slint::Window, hold: bool) {
        if self.cant_hold || !hold && !self.holding {
            return;
        }
        window.with_winit_window(|w| {
            // Another program's turn: it needs the mouse.
            let hold = hold && w.has_focus();
            if hold == self.holding {
                return;
            }
            let grabbed = if hold {
                // Off the window's middle, a click could land elsewhere.
                let size = w.inner_size();
                let _ = w.set_cursor_position(PhysicalPosition::new(size.width / 2, size.height / 2));
                w.set_cursor_grab(CursorGrabMode::Locked).or_else(|_| w.set_cursor_grab(CursorGrabMode::Confined))
            } else {
                w.set_cursor_grab(CursorGrabMode::None)
            };
            if let Err(e) = grabbed {
                log::warn!("holding the mouse ({hold}): {e}");
                // It aims from where it is instead.
                self.cant_hold = true;
                if hold {
                    return;
                }
            }
            w.set_cursor_visible(!hold);
            crate::window::MOUSE_MOVED.take();
            self.holding = hold;
        });
    }

    fn set_rumble(&mut self, strength: f32) {
        self.pads.set_rumble(strength);
    }
}

/// The SDL name of a key whose meaning says where it is, whatever code the
/// system gave it: the arrows, the editing keys and the right-hand
/// modifiers, outside the number pad. A remote desktop's X server (xrdp)
/// numbers keys the old xfree86 way, where those keys' codes differ from
/// the evdev ones winit expects (Up is 98, not 111), so their physical
/// codes come out as other keys; their meaning is still right. Letters and
/// digits keep going by position, so layouts other than US play the same.
fn key_by_meaning(key: &Key, location: KeyLocation) -> Option<&'static str> {
    use NamedKey as N;
    let Key::Named(named) = key else {
        return None;
    };
    Some(match (named, location) {
        (N::ArrowUp, KeyLocation::Standard) => "Up",
        (N::ArrowDown, KeyLocation::Standard) => "Down",
        (N::ArrowLeft, KeyLocation::Standard) => "Left",
        (N::ArrowRight, KeyLocation::Standard) => "Right",
        (N::Home, KeyLocation::Standard) => "Home",
        (N::End, KeyLocation::Standard) => "End",
        (N::PageUp, KeyLocation::Standard) => "PageUp",
        (N::PageDown, KeyLocation::Standard) => "PageDown",
        (N::Insert, KeyLocation::Standard) => "Insert",
        (N::Delete, KeyLocation::Standard) => "Delete",
        (N::Enter, KeyLocation::Numpad) => "Keypad Enter",
        (N::Control, KeyLocation::Right) => "Right Ctrl",
        (N::Alt | N::AltGraph, KeyLocation::Right) => "Right Alt",
        _ => return None,
    })
}

/// winit physical key → SDL scancode name, as used in the input bindings.
fn sdl_key_name(code: KeyCode) -> Option<String> {
    use KeyCode as K;
    let name = match code {
        K::ArrowUp => "Up",
        K::ArrowDown => "Down",
        K::ArrowLeft => "Left",
        K::ArrowRight => "Right",
        K::Enter => "Return",
        K::NumpadEnter => "Keypad Enter",
        K::Escape => "Escape",
        K::Backspace => "Backspace",
        K::Tab => "Tab",
        K::PageUp => "PageUp",
        K::PageDown => "PageDown",
        K::Delete => "Delete",
        K::Insert => "Insert",
        K::Home => "Home",
        K::End => "End",
        K::Space => "Space",
        K::ShiftLeft => "Left Shift",
        K::ShiftRight => "Right Shift",
        K::ControlLeft => "Left Ctrl",
        K::ControlRight => "Right Ctrl",
        K::AltLeft => "Left Alt",
        K::AltRight => "Right Alt",
        K::Period => ".",
        K::Comma => ",",
        K::Slash => "/",
        K::Semicolon => ";",
        K::Quote => "'",
        K::BracketLeft => "[",
        K::BracketRight => "]",
        K::Backslash => "\\",
        K::Minus => "-",
        K::Equal => "=",
        K::Backquote => "`",
        K::F1 => "F1",
        K::F2 => "F2",
        K::F3 => "F3",
        K::F4 => "F4",
        K::F5 => "F5",
        K::F6 => "F6",
        K::F7 => "F7",
        K::F8 => "F8",
        K::F9 => "F9",
        K::F10 => "F10",
        K::F11 => "F11",
        K::F12 => "F12",
        other => {
            // KeyA..KeyZ, Digit0..Digit9
            let dbg = format!("{other:?}");
            let rest = dbg
                .strip_prefix("Key")
                .or_else(|| dbg.strip_prefix("Digit"))?;
            return (rest.len() == 1).then(|| rest.to_string());
        }
    };
    Some(name.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every key the default bindings use must be produced from some winit
    /// key, under the same SDL name.
    #[test]
    fn delete_resets_settings() {
        assert_eq!(sdl_key_name(KeyCode::Delete).as_deref(), Some("Delete"));
    }

    /// Over xrdp, Up's physical code is another key's; its meaning says Up.
    #[test]
    fn arrows_and_editing_keys_go_by_meaning() {
        let named = |k| Key::Named(k);
        assert_eq!(key_by_meaning(&named(NamedKey::ArrowUp), KeyLocation::Standard), Some("Up"));
        assert_eq!(key_by_meaning(&named(NamedKey::Delete), KeyLocation::Standard), Some("Delete"));
        assert_eq!(key_by_meaning(&named(NamedKey::Control), KeyLocation::Right), Some("Right Ctrl"));
        assert_eq!(key_by_meaning(&named(NamedKey::Enter), KeyLocation::Numpad), Some("Keypad Enter"));
        // The number pad's 8 with Num Lock off means Up, but stays the pad's key.
        assert_eq!(key_by_meaning(&named(NamedKey::ArrowUp), KeyLocation::Numpad), None);
        // Left Ctrl and letters go by position.
        assert_eq!(key_by_meaning(&named(NamedKey::Control), KeyLocation::Left), None);
        assert_eq!(key_by_meaning(&Key::Character("z".into()), KeyLocation::Standard), None);
    }

    #[test]
    fn default_key_bindings_are_reachable() {
        let all = [
            KeyCode::ArrowUp,
            KeyCode::ArrowDown,
            KeyCode::ArrowLeft,
            KeyCode::ArrowRight,
            KeyCode::Enter,
            KeyCode::Escape,
            KeyCode::Backspace,
            KeyCode::Tab,
            KeyCode::ShiftRight,
            KeyCode::Period,
            KeyCode::Backquote,
            KeyCode::KeyZ,
            KeyCode::KeyX,
            KeyCode::KeyA,
            KeyCode::KeyS,
            KeyCode::KeyQ,
            KeyCode::KeyW,
            KeyCode::KeyP,
            KeyCode::Digit1,
            KeyCode::Digit2,
            KeyCode::Digit3,
            KeyCode::KeyB,
            KeyCode::KeyG,
            KeyCode::KeyH,
            KeyCode::KeyI,
            KeyCode::KeyJ,
            KeyCode::KeyK,
            KeyCode::KeyM,
            KeyCode::KeyN,
            KeyCode::KeyT,
            KeyCode::KeyU,
            KeyCode::KeyY,
            KeyCode::Comma,
            KeyCode::F2,
            KeyCode::F5,
            KeyCode::F6,
            KeyCode::F7,
            KeyCode::F8,
            KeyCode::F1,
            KeyCode::F3,
            KeyCode::F4,
            KeyCode::F9,
            KeyCode::F10,
            KeyCode::F11,
            KeyCode::Delete,
            KeyCode::F12,
        ];
        let produced: Vec<String> = all.into_iter().filter_map(sdl_key_name).collect();
        for (action, codes) in tessera_session::input::default_bindings() {
            for code in codes.iter().flat_map(|c| c.split('+')) {
                if let Some(name) = code.strip_prefix("Key:") {
                    assert!(
                        produced.iter().any(|p| p == name),
                        "{action}: {name:?} is never produced from a winit key"
                    );
                }
            }
        }
    }
}
