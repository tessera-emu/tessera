//! Turns SDL gamepad state into the input codes the session's `InputMapper`
//! understands: `"Pad:<name>"`.

use sdl3::GamepadSubsystem;
use sdl3::gamepad::{Axis, Button as Pad, Gamepad};
use sdl3::joystick::JoystickId;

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
    /// Those open, each with a number of its own.
    pads: Vec<(i32, Gamepad)>,
    next: i32,
    last_rumble: f32,
}

impl SdlInput {
    pub fn new(subsystem: GamepadSubsystem) -> Self {
        Self { subsystem, pads: Vec::new(), next: 1, last_rumble: 0.0 }
    }

    /// Open a gamepad that was plugged in. Returns its name.
    pub fn gamepad_added(&mut self, id: JoystickId) -> Option<String> {
        match self.subsystem.open(id) {
            Ok(pad) => {
                let name = pad.name().unwrap_or_else(|| "Controller".into());
                log::info!("gamepad connected: {name}");
                self.pads.push((self.next, pad));
                self.next += 1;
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
        self.pads.iter().map(|(_, p)| pad_name(p)).collect()
    }

    /// Close a gamepad that was unplugged. Returns its name.
    pub fn gamepad_removed(&mut self, id: JoystickId) -> Option<String> {
        let i = self.pads.iter().position(|(_, p)| p.id().ok() == Some(id))?;
        let name = pad_name(&self.pads.remove(i).1);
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
        for (_, pad) in &mut self.pads {
            let _ = pad.set_rumble(level, level, 100);
        }
    }

    /// What each connected gamepad holds.
    pub fn poll(&self) -> Vec<tessera_app::Pad> {
        let held = |(id, pad): &(i32, Gamepad)| {
            let axis = |a| pad.axis(a) as f32 / i16::MAX as f32;
            let triggers = (axis(Axis::TriggerLeft), axis(Axis::TriggerRight));
            let mut codes: Vec<String> =
                PAD_CODES.iter().filter(|(b, _)| pad.button(*b)).map(|(_, c)| c.to_string()).collect();
            if triggers.0 > TRIGGER_THRESHOLD {
                codes.push("Pad:LeftTrigger".into());
            }
            if triggers.1 > TRIGGER_THRESHOLD {
                codes.push("Pad:RightTrigger".into());
            }
            tessera_app::Pad {
                id: *id,
                name: pad_name(pad),
                codes,
                left_stick: (axis(Axis::LeftX), axis(Axis::LeftY)),
                right_stick: (axis(Axis::RightX), axis(Axis::RightY)),
                triggers,
            }
        };
        self.pads.iter().map(held).collect()
    }
}

fn pad_name(pad: &Gamepad) -> String {
    pad.name().unwrap_or_else(|| "Controller".into())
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
