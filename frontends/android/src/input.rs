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
use std::collections::{BTreeMap, BTreeSet};
use std::rc::Rc;
use std::time::{Duration, Instant};

use jni::objects::{JString, JValue};
use jni::{jni_sig, jni_str};
use slint::android::android_activity::AndroidApp;
use slint::android::android_activity::input::{
    Axis, InputEvent, KeyAction, KeyEvent, Keycode, MotionAction, MotionEvent,
};
use tessera_app::{InputFrame, InputSource, Pad};

use crate::folders::with_activity;

/// Android `InputDevice.SOURCE_*` values (they combine as bit masks, which
/// android-activity's `Source` enum can't express).
const SOURCE_JOYSTICK: u32 = 0x0100_0010;
const SOURCE_GAMEPAD: u32 = 0x0000_0401;
const SOURCE_DPAD: u32 = 0x0000_0201;
const SOURCE_TOUCHSCREEN: u32 = 0x0000_1002;

/// Stick deflection below this counts as centered.
const DEADZONE: f32 = 0.15;

/// What one device (a controller, a keyboard) holds.
#[derive(Default)]
struct Device {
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
}

impl Device {
    /// The codes held, or pressed since the last call.
    fn take_codes(&mut self) -> BTreeSet<&'static str> {
        let pressed = std::mem::take(&mut self.pressed);
        self.held.iter().chain(&self.hat).copied().chain(pressed).collect()
    }
}

#[derive(Default)]
struct RawInput {
    /// By Android's device id.
    devices: BTreeMap<i32, Device>,
    /// The device whose sticks moved last: those count for the menus and a
    /// game with one player.
    sticks: i32,
    /// Axes already logged as in use.
    logged: BTreeSet<&'static str>,
    /// Fingers on the screen, by pointer id, in physical pixels.
    touches: BTreeMap<i32, (f32, f32)>,
    /// A finger went down since the last poll.
    touch_began: bool,
}

impl RawInput {
    /// The filter: record the event; `true` claims it from Slint.
    fn on_event(&mut self, event: &InputEvent<'_>) -> bool {
        match event {
            InputEvent::MotionEvent(m) => {
                let source: u32 = m.source().into();
                if source & SOURCE_TOUCHSCREEN == SOURCE_TOUCHSCREEN {
                    // Noted for the on-screen gamepad, and left to Slint
                    // too, for taps on the skin.
                    self.on_touch(m);
                    return false;
                }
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

    /// Keep the fingers on the screen up to date.
    fn on_touch(&mut self, m: &MotionEvent<'_>) {
        match m.action() {
            MotionAction::Down | MotionAction::PointerDown | MotionAction::Move => {
                if m.action() != MotionAction::Move {
                    self.touch_began = true;
                }
                for p in m.pointers() {
                    self.touches.insert(p.pointer_id(), (p.x(), p.y()));
                }
            }
            MotionAction::Up | MotionAction::PointerUp => {
                let lifted = m.pointer_at_index(m.pointer_index()).pointer_id();
                self.touches.remove(&lifted);
                if m.action() == MotionAction::Up {
                    self.touches.clear();
                }
            }
            MotionAction::Cancel => self.touches.clear(),
            _ => {}
        }
    }

    fn on_axes(&mut self, m: &MotionEvent<'_>) {
        let Some(p) = m.pointers().next() else { return };
        let dz = |v: f32| if v.abs() < DEADZONE { 0.0 } else { v };
        self.sticks = m.device_id();
        let d = self.devices.entry(m.device_id()).or_default();
        d.left_stick = (dz(p.axis_value(Axis::X)), dz(p.axis_value(Axis::Y)));
        d.right_stick = (dz(p.axis_value(Axis::Z)), dz(p.axis_value(Axis::Rz)));
        // Controllers report triggers on either pair of axes.
        let l = p.axis_value(Axis::Ltrigger).max(p.axis_value(Axis::Brake));
        let r = p.axis_value(Axis::Rtrigger).max(p.axis_value(Axis::Gas));
        d.triggers = (l, r);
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
        d.pressed.extend(hat.difference(&d.hat).copied());
        d.hat = hat;
        for (used, name) in [
            (d.left_stick != (0.0, 0.0), "left stick"),
            (d.right_stick != (0.0, 0.0), "right stick"),
            (!d.hat.is_empty(), "hat (d-pad)"),
            (l > 0.5, "left trigger"),
            (r > 0.5, "right trigger"),
        ] {
            if used && self.logged.insert(name) {
                log::info!("input: {name} in use (source {:#x})", u32::from(m.source()));
            }
        }
        for (on, code) in [(l > 0.5, "Pad:LeftTrigger"), (r > 0.5, "Pad:RightTrigger")] {
            if on {
                d.held.insert(code);
                d.pressed.insert(code);
            } else {
                d.held.remove(code);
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
        let d = self.devices.entry(k.device_id()).or_default();
        match k.action() {
            KeyAction::Down => {
                if k.repeat_count() == 0 && self.logged.insert(code) {
                    log::info!("input: {:?} (source {source:#x}) -> {code}", k.key_code());
                }
                d.held.insert(code);
                d.pressed.insert(code);
            }
            KeyAction::Up => {
                d.held.remove(code);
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
        // A TV remote's Menu key, where it has one.
        Keycode::Menu => "Pad:Guide",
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

/// How often the list of controllers is read.
const GAMEPAD_CHECK: Duration = Duration::from_secs(1);

/// How long the motors run for each time they're told, and how soon they're
/// told again while the game rumbles: they stop by themselves soon after the
/// app does.
const RUMBLE_MS: i32 = 300;
const RUMBLE_RENEW: Duration = Duration::from_millis(200);

/// Keys and controllers, read through the input filter.
pub struct AndroidInput {
    raw: Rc<RefCell<RawInput>>,
    app: AndroidApp,
    /// Controllers by device id, as last read; `None` before the first
    /// read, whose controllers were there at startup.
    gamepads: Option<BTreeMap<i32, String>>,
    next_check: Instant,
    connected: Vec<String>,
    disconnected: Vec<String>,
    /// The rumble last sent, in 16ths, and when.
    rumble: (i32, Instant),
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
        Ok(Self {
            raw,
            app: app.clone(),
            gamepads: None,
            next_check: Instant::now(),
            connected: Vec::new(),
            disconnected: Vec::new(),
            rumble: (0, Instant::now()),
        })
    }

    /// Read the controllers now and then, and note those that came or went.
    fn check_gamepads(&mut self) {
        let now = Instant::now();
        if now < self.next_check {
            return;
        }
        self.next_check = now + GAMEPAD_CHECK;
        let Some(text) = with_activity(&self.app, "gamepads", |env, activity| {
            let s = env
                .call_method(
                    activity,
                    jni_str!("gamepads"),
                    jni_sig!("()Ljava/lang/String;"),
                    &[],
                )?
                .l()?;
            env.cast_local::<JString>(s)?.try_to_string(env)
        }) else {
            return;
        };
        let now_there: BTreeMap<i32, String> = text
            .lines()
            .filter_map(|l| {
                let (id, name) = l.split_once('\t')?;
                Some((id.parse().ok()?, name.to_string()))
            })
            .collect();
        if let Some(before) = &self.gamepads {
            for (id, name) in &now_there {
                if !before.contains_key(id) {
                    log::info!("controller connected: {name}");
                    self.connected.push(name.clone());
                }
            }
            for (id, name) in before {
                if !now_there.contains_key(id) {
                    // Whatever it held, it can't let go of now.
                    self.raw.borrow_mut().devices.remove(id);
                    log::info!("controller disconnected: {name}");
                    self.disconnected.push(name.clone());
                }
            }
        } else {
            log::info!("controllers: {:?}", now_there.values().collect::<Vec<_>>());
        }
        self.gamepads = Some(now_there);
    }
}

impl InputSource for AndroidInput {
    fn poll(&mut self) -> InputFrame {
        self.check_gamepads();
        let mut raw = self.raw.borrow_mut();
        let held: BTreeMap<i32, Vec<String>> = raw
            .devices
            .iter_mut()
            .map(|(id, d)| (*id, d.take_codes().into_iter().map(String::from).collect()))
            .collect();
        let none = Device::default();
        let all: BTreeSet<&String> = held.values().flatten().collect();
        let pad = |(id, name): (&i32, &String)| {
            let d = raw.devices.get(id).unwrap_or(&none);
            Pad {
                id: *id,
                name: name.clone(),
                codes: held.get(id).cloned().unwrap_or_default(),
                left_stick: d.left_stick,
                right_stick: d.right_stick,
                triggers: d.triggers,
            }
        };
        let pads = self.gamepads.iter().flatten().map(pad).collect();
        let sticks = raw.devices.get(&raw.sticks).unwrap_or(&none);
        let (left_stick, right_stick, triggers) = (sticks.left_stick, sticks.right_stick, sticks.triggers);
        InputFrame {
            codes: all.into_iter().cloned().collect(),
            left_stick,
            right_stick,
            triggers,
            pads,
            dropped: Vec::new(),
            connected: std::mem::take(&mut self.connected),
            disconnected: std::mem::take(&mut self.disconnected),
            controllers: self.gamepads.iter().flat_map(|g| g.values().cloned()).collect(),
            touches: raw.touches.iter().map(|(&id, &(x, y))| (id as u64, x, y)).collect(),
            touch_began: std::mem::take(&mut raw.touch_began),
            mouse: None,
            mouse_moved: None,
        }
    }

    /// Sent to Java in 16 steps, so a motor that changes speed every frame
    /// isn't a call each poll; any rumble at all is at least the first.
    fn set_rumble(&mut self, strength: f32) {
        let level = match strength.clamp(0.0, 1.0) {
            0.0 => 0,
            s => ((s * 16.0).round() as i32).max(1),
        };
        let now = Instant::now();
        let (last, sent) = self.rumble;
        if level == last && (level == 0 || now < sent + RUMBLE_RENEW) {
            return;
        }
        self.rumble = (level, now);
        let amplitude = (level * 16).min(255);
        with_activity(&self.app, "rumble", |env, activity| {
            env.call_method(
                activity,
                jni_str!("rumble"),
                jni_sig!("(II)V"),
                &[JValue::Int(amplitude), JValue::Int(RUMBLE_MS)],
            )
            .map(drop)
        });
    }
}
