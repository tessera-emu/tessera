//! The Android input source: raw key and controller events through the
//! patched Slint backend's `set_input_filter` hook (see
//! `vendor/i-slint-backend-android-activity`), turned into the
//! same `Pad:*` / `Key:*` codes the desktop produces. From the Android
//! spike.
//!
//! Controller events are claimed, so Slint never sees them (Android would
//! turn an unclaimed B button into Back). Touches pass through to Slint, so
//! tapping tiles and menu items works; the on-screen gamepad is milestone
//! 3.3.

use std::cell::RefCell;
use std::collections::BTreeSet;
use std::rc::Rc;

use slint::android::android_activity::AndroidApp;
use slint::android::android_activity::input::{
    Axis, InputEvent, KeyAction, KeyEvent, Keycode, MotionEvent,
};
use tessera_app::{InputFrame, InputSource};

/// Android `InputDevice.SOURCE_*` values (they combine as bit masks, which
/// android-activity's `Source` enum can't express).
const SOURCE_JOYSTICK: u32 = 0x0100_0010;
const SOURCE_GAMEPAD: u32 = 0x0000_0401;
const SOURCE_DPAD: u32 = 0x0000_0201;

/// Stick deflection below this counts as centred.
const DEADZONE: f32 = 0.15;

#[derive(Default)]
struct RawInput {
    /// Buttons held, as input codes.
    held: BTreeSet<&'static str>,
    /// Buttons pressed since the last poll, so a press and release that
    /// both arrive between two polls still registers once.
    pressed: BTreeSet<&'static str>,
    /// Hat (d-pad reported as axes) directions held.
    hat: BTreeSet<&'static str>,
    left_stick: (f32, f32),
    right_stick: (f32, f32),
    triggers: (f32, f32),
    /// Axes already logged as in use.
    logged: BTreeSet<&'static str>,
}

impl RawInput {
    /// The filter: record the event; `true` claims it from Slint.
    fn on_event(&mut self, event: &InputEvent<'_>) -> bool {
        match event {
            InputEvent::MotionEvent(m) => {
                let source: u32 = m.source().into();
                if source & SOURCE_JOYSTICK == SOURCE_JOYSTICK {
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

    fn on_axes(&mut self, m: &MotionEvent<'_>) {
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
                log::info!("input: {name} in use (source {:#x})", u32::from(m.source()));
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
        match k.action() {
            KeyAction::Down => {
                if k.repeat_count() == 0 && self.logged.insert(code) {
                    log::info!("input: {:?} (source {source:#x}) -> {code}", k.key_code());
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
        // The system Back key or gesture opens the in-game menu (and closes
        // it again) instead of leaving the app.
        Keycode::Back => "Pad:Guide",
        Keycode::DpadUp if from_pad => "Pad:DPadUp",
        Keycode::DpadDown if from_pad => "Pad:DPadDown",
        Keycode::DpadLeft if from_pad => "Pad:DPadLeft",
        Keycode::DpadRight if from_pad => "Pad:DPadRight",
        Keycode::DpadCenter if from_pad => "Pad:South",
        // Arrow keys from a keyboard (or a pad that reports itself as one)
        // use the desktop's SDL keyboard names.
        Keycode::DpadUp => "Key:Up",
        Keycode::DpadDown => "Key:Down",
        Keycode::DpadLeft => "Key:Left",
        Keycode::DpadRight => "Key:Right",
        Keycode::DpadCenter | Keycode::Enter => "Key:Return",
        Keycode::Escape => "Key:Escape",
        _ => return None,
    })
}

/// Keys and controllers, read through the input filter.
pub struct AndroidInput {
    raw: Rc<RefCell<RawInput>>,
}

impl AndroidInput {
    /// Install the filter and turn on the controller axes Android reports
    /// only on request. Call after `slint::android::init()`.
    pub fn install(app: &AndroidApp) -> anyhow::Result<Self> {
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
            r.try_borrow_mut().is_ok_and(|mut r| r.on_event(event))
        })))
        .map_err(|e| anyhow::anyhow!("set_input_filter: {e}"))?;
        Ok(Self { raw })
    }
}

impl InputSource for AndroidInput {
    fn poll(&mut self) -> InputFrame {
        let mut raw = self.raw.borrow_mut();
        let codes: BTreeSet<&'static str> = raw
            .held
            .iter()
            .chain(&raw.pressed)
            .chain(&raw.hat)
            .copied()
            .collect();
        raw.pressed.clear();
        InputFrame {
            codes: codes.into_iter().map(String::from).collect(),
            left_stick: raw.left_stick,
            right_stick: raw.right_stick,
            triggers: raw.triggers,
            dropped: Vec::new(),
        }
    }
}
