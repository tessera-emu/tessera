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
    /// The spots of a mat stepped on (the NES's Power Pad), as the player
    /// facing the screen sees them: three rows of four, from the top left.
    Mat1,
    Mat2,
    Mat3,
    Mat4,
    Mat5,
    Mat6,
    Mat7,
    Mat8,
    Mat9,
    Mat10,
    Mat11,
    Mat12,
}

impl Button {
    /// The mat's spots, in order.
    pub const MAT: [Button; 12] = [
        Button::Mat1,
        Button::Mat2,
        Button::Mat3,
        Button::Mat4,
        Button::Mat5,
        Button::Mat6,
        Button::Mat7,
        Button::Mat8,
        Button::Mat9,
        Button::Mat10,
        Button::Mat11,
        Button::Mat12,
    ];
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

/// A key of a system's own keyboard ([`crate::System::keyboard`]).
#[derive(Debug)]
pub struct Key {
    /// What it says.
    pub label: &'static str,
    /// The keys of the player's keyboard that press it, as bindings name
    /// them without their `Key:`.
    pub codes: &'static [&'static str],
    /// It does nothing alone: typed on the screen, it's held until the next.
    pub shifts: bool,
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
    /// The keys held on the system's own keyboard, a bit each in the order
    /// [`crate::System::keyboard`] has them, from the lowest.
    pub keys: u64,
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

    /// With the left stick as the D-pad, for a pad that had no stick: eight
    /// ways, each as wide as the next. A D-pad held has it alone.
    pub fn stick_as_dpad(mut self) -> Self {
        /// How far it's pushed before it counts.
        const PUSHED: f32 = 0.5;
        /// The sine of 22.5 degrees: a diagonal starts halfway to it.
        const SLANT: f32 = 0.382_683_43;
        let (x, y) = self.left_stick;
        let far = x.hypot(y);
        let dpad = [Button::Up, Button::Down, Button::Left, Button::Right];
        if far >= PUSHED && !dpad.iter().any(|&b| self.is_pressed(b)) {
            for (b, way) in dpad.into_iter().zip([-y, y, -x, x]) {
                self.set(b, way > far * SLANT);
            }
        }
        self
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_left_stick_is_a_dpad_of_eight_ways() {
        use Button::*;
        let held = |x, y, dpad: &[Button]| {
            let mut input = InputState { left_stick: (x, y), ..InputState::default() };
            dpad.iter().for_each(|&b| input.set(b, true));
            let input = input.stick_as_dpad();
            [Up, Down, Left, Right].into_iter().filter(|&b| input.is_pressed(b)).collect::<Vec<_>>()
        };
        assert_eq!(held(0.3, -0.3, &[]), [], "hardly pushed");
        assert_eq!(held(0.0, -1.0, &[]), [Up]);
        assert_eq!(held(0.3, 0.9, &[]), [Down], "nearly straight");
        assert_eq!(held(-0.7, 0.7, &[]), [Down, Left]);
        assert_eq!(held(0.6, -0.4, &[]), [Up, Right], "slanted");
        assert_eq!(held(1.0, 0.0, &[Left]), [Left], "the D-pad goes first");
    }
}
