use sdl3::GamepadSubsystem;
use sdl3::gamepad::{Axis, Button as Pad, Gamepad};
use sdl3::joystick::JoystickId;
use sdl3::keyboard::{KeyboardState, Scancode};
use tessera_core::{Button, InputState};
use tessera_platform::InputSource;

const KEYMAP: &[(Scancode, Button)] = &[
    (Scancode::Up, Button::Up),
    (Scancode::Down, Button::Down),
    (Scancode::Left, Button::Left),
    (Scancode::Right, Button::Right),
    (Scancode::Z, Button::South),
    (Scancode::X, Button::East),
    (Scancode::A, Button::West),
    (Scancode::S, Button::North),
    (Scancode::Q, Button::L1),
    (Scancode::W, Button::R1),
    (Scancode::Return, Button::Start),
    (Scancode::RShift, Button::Select),
];

const PADMAP: &[(Pad, Button)] = &[
    (Pad::DPadUp, Button::Up),
    (Pad::DPadDown, Button::Down),
    (Pad::DPadLeft, Button::Left),
    (Pad::DPadRight, Button::Right),
    (Pad::South, Button::South),
    (Pad::East, Button::East),
    (Pad::West, Button::West),
    (Pad::North, Button::North),
    (Pad::LeftShoulder, Button::L1),
    (Pad::RightShoulder, Button::R1),
    (Pad::LeftStick, Button::L3),
    (Pad::RightStick, Button::R3),
    (Pad::Start, Button::Start),
    (Pad::Back, Button::Select),
    (Pad::Guide, Button::Home),
];

/// Keyboard plus every connected gamepad, merged into player 1 for now.
/// Per-port assignment comes with the settings UI.
pub struct SdlInput {
    subsystem: GamepadSubsystem,
    pads: Vec<Gamepad>,
    state: InputState,
}

impl SdlInput {
    pub fn new(subsystem: GamepadSubsystem) -> Self {
        Self { subsystem, pads: Vec::new(), state: InputState::default() }
    }

    pub fn gamepad_added(&mut self, id: JoystickId) {
        match self.subsystem.open(id) {
            Ok(pad) => {
                log::info!("gamepad connected: {}", pad.name().unwrap_or_else(|| "unknown".into()));
                self.pads.push(pad);
            }
            Err(e) => log::warn!("could not open gamepad: {e}"),
        }
    }

    pub fn gamepad_removed(&mut self, id: JoystickId) {
        self.pads.retain(|p| p.id().ok() != Some(id));
    }

    pub fn update(&mut self, keys: &KeyboardState) {
        let mut s = InputState::default();
        for &(sc, b) in KEYMAP {
            if keys.is_scancode_pressed(sc) {
                s.set(b, true);
            }
        }
        for pad in &self.pads {
            for &(pb, b) in PADMAP {
                if pad.button(pb) {
                    s.set(b, true);
                }
            }
            let axis = |a| pad.axis(a) as f32 / i16::MAX as f32;
            s.left_stick = (axis(Axis::LeftX), axis(Axis::LeftY));
            s.right_stick = (axis(Axis::RightX), axis(Axis::RightY));
            s.triggers = (axis(Axis::TriggerLeft), axis(Axis::TriggerRight));
            s.set(Button::L2, s.triggers.0 > 0.5);
            s.set(Button::R2, s.triggers.1 > 0.5);
        }
        self.state = s;
    }
}

impl InputSource for SdlInput {
    fn poll(&mut self, _port: usize) -> InputState {
        self.state
    }
}
