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
use winit::event::{MouseButton, TouchPhase, WindowEvent};
use winit::keyboard::{KeyCode, PhysicalKey};

use crate::input::SdlInput;

#[derive(Default)]
struct Keys {
    /// Keys held, as input codes.
    held: HashMap<KeyCode, String>,
    /// Keys pressed since the last poll, so a quick tap still counts.
    pressed: BTreeSet<String>,
    /// Files dropped on the window since the last poll.
    dropped: Vec<std::path::PathBuf>,
    /// Fingers on the screen, by id, in physical pixels.
    touches: HashMap<u64, (f32, f32)>,
    /// A finger went down since the last poll.
    touch_began: bool,
    /// With `TESSERA_MOUSE_TOUCH` set, the mouse is a finger too: where it
    /// is, and whether its left button is down.
    mouse_touch: bool,
    cursor: (f32, f32),
    mouse_down: bool,
}

pub struct DesktopInput {
    // Kept alive: dropping it shuts SDL down.
    _sdl: sdl3::Sdl,
    events: sdl3::EventPump,
    pads: SdlInput,
    keys: Rc<RefCell<Keys>>,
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
                    if let PhysicalKey::Code(code) = event.physical_key {
                        if event.state.is_pressed() {
                            if let Some(name) = sdl_key_name(code) {
                                let c = format!("Key:{name}");
                                keys.pressed.insert(c.clone());
                                keys.held.insert(code, c);
                            }
                        } else {
                            keys.held.remove(&code);
                        }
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
                WindowEvent::MouseInput { state, button: MouseButton::Left, .. }
                    if keys.mouse_touch =>
                {
                    keys.mouse_down = state.is_pressed();
                    keys.touch_began |= keys.mouse_down;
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
        let (pad_codes, analog) = self.pads.poll(&self.events.keyboard_state());
        let mut keys = self.keys.borrow_mut();
        let pressed = std::mem::take(&mut keys.pressed);
        let dropped = std::mem::take(&mut keys.dropped);
        let mut touches: Vec<(f32, f32)> = keys.touches.values().copied().collect();
        if keys.mouse_down {
            touches.push(keys.cursor);
        }
        let touch_began = std::mem::take(&mut keys.touch_began);
        let key_codes: BTreeSet<String> = keys.held.values().cloned().chain(pressed).collect();
        InputFrame {
            // SDL's keyboard state is empty without an SDL window; keys come
            // from winit.
            codes: pad_codes
                .into_iter()
                .filter(|c| !c.starts_with("Key:"))
                .chain(key_codes)
                .collect(),
            left_stick: analog.left_stick,
            right_stick: analog.right_stick,
            triggers: analog.triggers,
            dropped,
            connected: std::mem::take(&mut self.connected),
            disconnected: std::mem::take(&mut self.disconnected),
            controllers: self.pads.names(),
            touches,
            touch_began,
        }
    }

    fn set_rumble(&mut self, strength: f32) {
        self.pads.set_rumble(strength);
    }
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
