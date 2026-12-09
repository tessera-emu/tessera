//! Turns SDL keyboard and gamepad state into the input codes the session's
//! `InputMapper` understands: `"Key:<SDL scancode name>"` and `"Pad:<name>"`.

use sdl3::GamepadSubsystem;
use sdl3::gamepad::{Axis, Button as Pad, Gamepad};
use sdl3::joystick::JoystickId;
use sdl3::keyboard::KeyboardState;

/// Triggers count as pressed past this point (0..1).
const TRIGGER_THRESHOLD: f32 = 0.5;

const PAD_CODES: &[(Pad, &str)] = &[
    (Pad::DPadUp, "Pad:DPadUp"),
    (Pad::DPadDown, "Pad:DPadDown"),
    (Pad::DPadLeft, "Pad:DPadLeft"),
    (Pad::DPadRight, "Pad:DPadRight"),
    (Pad::South, "Pad:South"),
    (Pad::East, "Pad:East"),
    (Pad::West, "Pad:West"),
    (Pad::North, "Pad:North"),
    (Pad::LeftShoulder, "Pad:LeftShoulder"),
    (Pad::RightShoulder, "Pad:RightShoulder"),
    (Pad::LeftStick, "Pad:LeftStick"),
    (Pad::RightStick, "Pad:RightStick"),
    (Pad::Start, "Pad:Start"),
    (Pad::Back, "Pad:Back"),
    (Pad::Guide, "Pad:Guide"),
];

pub struct SdlInput {
    subsystem: GamepadSubsystem,
    pads: Vec<Gamepad>,
    last_rumble: f32,
}

/// Analog values read alongside the digital codes.
#[derive(Debug, Default, Clone, Copy)]
pub struct Analog {
    pub left_stick: (f32, f32),
    pub right_stick: (f32, f32),
    pub triggers: (f32, f32),
}

impl SdlInput {
    pub fn new(subsystem: GamepadSubsystem) -> Self {
        Self { subsystem, pads: Vec::new(), last_rumble: 0.0 }
    }

    /// Open a gamepad that was plugged in. Returns its name.
    pub fn gamepad_added(&mut self, id: JoystickId) -> Option<String> {
        match self.subsystem.open(id) {
            Ok(pad) => {
                let name = pad.name().unwrap_or_else(|| "Controller".into());
                log::info!("gamepad connected: {name}");
                self.pads.push(pad);
                Some(name)
            }
            Err(e) => {
                log::warn!("could not open gamepad: {e}");
                None
            }
        }
    }

    /// The names of the gamepads open now.
    pub fn names(&self) -> Vec<String> {
        self.pads.iter().map(|p| p.name().unwrap_or_else(|| "Controller".into())).collect()
    }

    /// Close a gamepad that was unplugged. Returns its name.
    pub fn gamepad_removed(&mut self, id: JoystickId) -> Option<String> {
        let i = self.pads.iter().position(|p| p.id().ok() == Some(id))?;
        let name = self.pads.remove(i).name().unwrap_or_else(|| "Controller".into());
        log::info!("gamepad disconnected: {name}");
        Some(name)
    }

    /// Drive every connected pad's motors (0..=1). Called once per frame;
    /// each call lasts a little longer than a frame so the motor runs
    /// continuously while the game keeps it on.
    pub fn set_rumble(&mut self, strength: f32) {
        if strength == 0.0 && self.last_rumble == 0.0 {
            return;
        }
        self.last_rumble = strength;
        let level = (strength.clamp(0.0, 1.0) * u16::MAX as f32) as u16;
        for pad in &mut self.pads {
            let _ = pad.set_rumble(level, level, 100);
        }
    }

    /// Codes for everything currently held, plus analog positions. All
    /// connected gamepads are merged (per-port assignment comes with the GUI).
    pub fn poll(&self, keys: &KeyboardState) -> (Vec<String>, Analog) {
        let mut codes: Vec<String> = keys.pressed_scancodes().map(|sc| format!("Key:{}", sc.name())).collect();
        let mut analog = Analog::default();
        for pad in &self.pads {
            codes.extend(PAD_CODES.iter().filter(|(b, _)| pad.button(*b)).map(|(_, c)| c.to_string()));
            let axis = |a| pad.axis(a) as f32 / i16::MAX as f32;
            analog.left_stick = (axis(Axis::LeftX), axis(Axis::LeftY));
            analog.right_stick = (axis(Axis::RightX), axis(Axis::RightY));
            analog.triggers = (axis(Axis::TriggerLeft), axis(Axis::TriggerRight));
            if analog.triggers.0 > TRIGGER_THRESHOLD {
                codes.push("Pad:LeftTrigger".into());
            }
            if analog.triggers.1 > TRIGGER_THRESHOLD {
                codes.push("Pad:RightTrigger".into());
            }
        }
        (codes, analog)
    }
}

#[cfg(test)]
mod tests {
    use sdl3::keyboard::Scancode;

    /// Every default keyboard binding must name a real SDL scancode, or the
    /// binding silently never fires.
    #[test]
    fn default_key_bindings_are_valid_sdl_names() {
        for (action, codes) in tessera_session::input::default_bindings() {
            for code in codes {
                if let Some(name) = code.strip_prefix("Key:") {
                    let sc = Scancode::from_name(name);
                    assert!(sc.is_some(), "{action}: {name:?} is not an SDL scancode name");
                    assert_eq!(sc.unwrap().name(), name, "{action}: name does not round-trip");
                }
            }
        }
    }

    #[test]
    fn pad_codes_cover_default_bindings() {
        let known: Vec<&str> = super::PAD_CODES.iter().map(|(_, c)| *c).chain(["Pad:LeftTrigger", "Pad:RightTrigger"]).collect();
        for (action, codes) in tessera_session::input::default_bindings() {
            // A combo ("Pad:Back+Pad:West") needs each of its buttons.
            for code in codes.iter().flat_map(|c| c.split('+')).filter(|c| c.starts_with("Pad:")) {
                assert!(known.contains(&code), "{action}: {code} is never produced");
            }
        }
    }
}
