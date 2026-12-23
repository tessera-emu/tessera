//! A controller-agnostic input snapshot. Each system maps these abstract
//! buttons onto its own pad; frontends map keyboards/gamepads onto these.

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum Button {
    Up,
    Down,
    Left,
    Right,
    /// Bottom face button (Xbox A / PlayStation Cross position).
    South,
    /// Right face button (Xbox B / PlayStation Circle position).
    East,
    /// Left face button (Xbox X / PlayStation Square position).
    West,
    /// Top face button (Xbox Y / PlayStation Triangle position).
    North,
    L1,
    R1,
    L2,
    R2,
    L3,
    R3,
    Start,
    Select,
    Home,
    /// The DualShock's Analog button: the sticks on or off.
    Analog,
}

/// A light gun, for a system that has one plugged in
/// ([`crate::System::light_gun`]).
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Gun {
    /// Where it points, as shares of the picture shown from its top left;
    /// `None` away from the screen.
    pub at: Option<(f32, f32)>,
    pub trigger: bool,
}

/// Digital buttons as a bitmask plus two analog sticks and triggers.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct InputState {
    buttons: u32,
    /// Left stick, each axis in `[-1.0, 1.0]`.
    pub left_stick: (f32, f32),
    /// Right stick, each axis in `[-1.0, 1.0]`.
    pub right_stick: (f32, f32),
    /// Analog triggers in `[0.0, 1.0]`.
    pub triggers: (f32, f32),
    /// The light gun this player holds.
    pub gun: Gun,
}

impl InputState {
    pub fn is_pressed(&self, b: Button) -> bool {
        self.buttons & (1 << b as u32) != 0
    }

    /// The buttons held, a bit each in [`Button`]'s order, for recordings.
    pub fn bits(&self) -> u32 {
        self.buttons
    }

    /// The buttons [`InputState::bits`] gave, with the sticks centered.
    pub fn from_bits(buttons: u32) -> Self {
        Self { buttons, ..Self::default() }
    }

    pub fn set(&mut self, b: Button, pressed: bool) {
        if pressed {
            self.buttons |= 1 << b as u32;
        } else {
            self.buttons &= !(1 << b as u32);
        }
    }
}
