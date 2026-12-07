//! Raw Android input through the patched backend's `set_input_filter` hook
//! (see `prototypes/vendor/i-slint-backend-android-activity`): every finger
//! with its id, game controller buttons, d-pad, hats and sticks, turned into
//! the same `Pad:*` / `Key:*` codes the desktop app's SDL input produces, so
//! `NavInput` and `InputMapper` work unchanged.

use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};
use std::rc::Rc;

use slint::android::android_activity::AndroidApp;
use slint::android::android_activity::input::{
    Axis, InputEvent, KeyAction, KeyEvent, Keycode, MotionAction, MotionEvent,
};

/// Android `InputDevice.SOURCE_*` values (they combine as bit masks, which
/// android-activity's `Source` enum can't express).
const SOURCE_TOUCHSCREEN: u32 = 0x0000_1002;
const SOURCE_JOYSTICK: u32 = 0x0100_0010;
const SOURCE_GAMEPAD: u32 = 0x0000_0401;
const SOURCE_DPAD: u32 = 0x0000_0201;

/// Stick and hat deflection that counts as pressed.
const DEADZONE: f32 = 0.15;

#[derive(Default)]
pub struct RawInput {
    /// Fingers down: Android pointer id → position in physical pixels.
    pub fingers: BTreeMap<i32, (f32, f32)>,
    /// Buttons held, as input codes.
    held: BTreeSet<&'static str>,
    /// Buttons pressed since the last `take_codes`, so a press and release
    /// that both arrive between two input ticks still registers once.
    pressed: BTreeSet<&'static str>,
    /// Hat (d-pad reported as axes) directions currently held.
    hat: BTreeSet<&'static str>,
    pub left_stick: (f32, f32),
    pub right_stick: (f32, f32),
    pub triggers: (f32, f32),
    /// Count of events by kind, for the log.
    pub seen: BTreeMap<&'static str, u32>,
    /// Axes already logged as used once.
    logged: BTreeSet<&'static str>,
}

impl RawInput {
    /// Held codes for this tick (including presses already released).
    pub fn take_codes(&mut self) -> Vec<String> {
        let codes = self
            .held
            .iter()
            .chain(&self.pressed)
            .chain(&self.hat)
            .map(|c| c.to_string())
            .collect::<BTreeSet<_>>();
        self.pressed.clear();
        codes.into_iter().collect()
    }

    /// The filter: record the event, and claim controller input so Slint
    /// doesn't see it (Android would turn an unclaimed B button into Back).
    /// Touches are recorded but passed on, so taps on Slint items still work.
    fn on_event(&mut self, event: &InputEvent<'_>) -> bool {
        match event {
            InputEvent::MotionEvent(m) => {
                let source: u32 = m.source().into();
                if source & SOURCE_TOUCHSCREEN == SOURCE_TOUCHSCREEN {
                    self.on_touch(m);
                    false
                } else if source & SOURCE_JOYSTICK == SOURCE_JOYSTICK {
                    self.on_axes(m);
                    true
                } else {
                    false
                }
            }
            InputEvent::KeyEvent(k) => self.on_key(k),
            _ => false,
        }
    }

    fn on_touch(&mut self, m: &MotionEvent<'_>) {
        *self.seen.entry("touch").or_default() += 1;
        match m.action() {
            MotionAction::Down | MotionAction::PointerDown | MotionAction::Move => {
                for p in m.pointers() {
                    self.fingers.insert(p.pointer_id(), (p.x(), p.y()));
                }
            }
            MotionAction::Up | MotionAction::PointerUp => {
                if let Some(p) = m.pointers().nth(m.pointer_index()) {
                    self.fingers.remove(&p.pointer_id());
                }
                if m.action() == MotionAction::Up {
                    self.fingers.clear();
                }
            }
            MotionAction::Cancel => self.fingers.clear(),
            _ => {}
        }
    }

    fn on_axes(&mut self, m: &MotionEvent<'_>) {
        *self.seen.entry("axes").or_default() += 1;
        let Some(p) = m.pointers().next() else { return };
        let dz = |v: f32| if v.abs() < DEADZONE { 0.0 } else { v };
        self.left_stick = (dz(p.axis_value(Axis::X)), dz(p.axis_value(Axis::Y)));
        self.right_stick = (dz(p.axis_value(Axis::Z)), dz(p.axis_value(Axis::Rz)));
        // Controllers report triggers on either pair of axes.
        let l = p.axis_value(Axis::Ltrigger).max(p.axis_value(Axis::Brake));
        let r = p.axis_value(Axis::Rtrigger).max(p.axis_value(Axis::Gas));
        self.triggers = (l, r);
        let (hx, hy) = (p.axis_value(Axis::HatX), p.axis_value(Axis::HatY));
        let hat: BTreeSet<&'static str> = [
            (hx < -0.5, "Pad:DPadLeft"),
            (hx > 0.5, "Pad:DPadRight"),
            (hy < -0.5, "Pad:DPadUp"),
            (hy > 0.5, "Pad:DPadDown"),
        ]
        .into_iter()
        .filter_map(|(on, code)| on.then_some(code))
        .collect();
        self.pressed.extend(hat.difference(&self.hat).copied());
        self.hat = hat;
        for (used, name) in [
            (self.left_stick != (0.0, 0.0), "left stick"),
            (self.right_stick != (0.0, 0.0), "right stick"),
            (!self.hat.is_empty(), "hat (d-pad)"),
            (l > 0.5, "left trigger"),
            (r > 0.5, "right trigger"),
        ] {
            if used && self.logged.insert(name) {
                log::info!("axis: {name} in use (source {:#x})", u32::from(m.source()));
            }
        }
        for (on, code) in [(l > 0.5, "Pad:LeftTrigger"), (r > 0.5, "Pad:RightTrigger")] {
            if on {
                self.held.insert(code);
                self.pressed.insert(code);
            } else {
                self.held.remove(code);
            }
        }
    }

    fn on_key(&mut self, k: &KeyEvent<'_>) -> bool {
        let source: u32 = k.source().into();
        let from_pad = source & SOURCE_GAMEPAD == SOURCE_GAMEPAD
            || source & SOURCE_JOYSTICK == SOURCE_JOYSTICK
            || source & SOURCE_DPAD == SOURCE_DPAD;
        let Some(code) = pad_code(k.key_code(), from_pad) else {
            return false;
        };
        *self.seen.entry("keys").or_default() += 1;
        match k.action() {
            KeyAction::Down => {
                if k.repeat_count() == 0 {
                    log::info!("key {:?} (source {source:#x}) -> {code}", k.key_code());
                }
                self.held.insert(code);
                self.pressed.insert(code);
            }
            KeyAction::Up => {
                self.held.remove(code);
            }
            _ => {}
        }
        true
    }
}

/// Android key code → input code. Android's button names follow the Xbox
/// layout by position: BUTTON_A is the bottom face button ("South").
fn pad_code(key: Keycode, from_pad: bool) -> Option<&'static str> {
    Some(match key {
        Keycode::ButtonA => "Pad:South",
        Keycode::ButtonB => "Pad:East",
        Keycode::ButtonX => "Pad:West",
        Keycode::ButtonY => "Pad:North",
        Keycode::ButtonL1 => "Pad:LeftShoulder",
        Keycode::ButtonR1 => "Pad:RightShoulder",
        Keycode::ButtonL2 => "Pad:LeftTrigger",
        Keycode::ButtonR2 => "Pad:RightTrigger",
        Keycode::ButtonThumbl => "Pad:LeftStick",
        Keycode::ButtonThumbr => "Pad:RightStick",
        Keycode::ButtonStart => "Pad:Start",
        Keycode::ButtonSelect => "Pad:Back",
        Keycode::ButtonMode => "Pad:Guide",
        // The system Back key/gesture opens the in-game menu (and closes it
        // again) instead of leaving the app.
        Keycode::Back => "Pad:Guide",
        Keycode::DpadUp if from_pad => "Pad:DPadUp",
        Keycode::DpadDown if from_pad => "Pad:DPadDown",
        Keycode::DpadLeft if from_pad => "Pad:DPadLeft",
        Keycode::DpadRight if from_pad => "Pad:DPadRight",
        Keycode::DpadCenter if from_pad => "Pad:South",
        // Arrow keys from a keyboard (or a pad that reports itself as one)
        // use the same names as the desktop app's SDL keyboard codes.
        Keycode::DpadUp => "Key:Up",
        Keycode::DpadDown => "Key:Down",
        Keycode::DpadLeft => "Key:Left",
        Keycode::DpadRight => "Key:Right",
        Keycode::DpadCenter | Keycode::Enter => "Key:Return",
        Keycode::Escape => "Key:Escape",
        _ => return None,
    })
}

/// Install the filter and turn on the controller axes Android reports only
/// on request. Call after `slint::android::init()`.
pub fn install(app: &AndroidApp) -> anyhow::Result<Rc<RefCell<RawInput>>> {
    for axis in [
        Axis::X,
        Axis::Y,
        Axis::Z,
        Axis::Rz,
        Axis::HatX,
        Axis::HatY,
        Axis::Ltrigger,
        Axis::Rtrigger,
        Axis::Brake,
        Axis::Gas,
    ] {
        app.enable_motion_axis(axis);
    }
    let raw = Rc::new(RefCell::new(RawInput::default()));
    let r = raw.clone();
    i_slint_backend_android_activity::set_input_filter(Some(Box::new(move |event| {
        match r.try_borrow_mut() {
            Ok(mut r) => r.on_event(event),
            Err(_) => false,
        }
    })))
    .map_err(|e| anyhow::anyhow!("set_input_filter: {e}"))?;
    Ok(raw)
}
