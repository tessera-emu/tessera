//! Maps raw input codes to emulated buttons and hotkeys.
//!
//! Frontends describe what's held as plain strings: `"Key:<name>"` for
//! keyboard keys and `"Pad:<name>"` for gamepad buttons/triggers. That keeps
//! this layer identical on desktop and Android and makes bindings readable
//! in the config file.

use std::collections::{BTreeMap, HashMap, HashSet};

use tessera_core::{Button, InputState};

/// Everything a binding can trigger: an emulated button or a hotkey.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Action {
    Up,
    Down,
    Left,
    Right,
    South,
    East,
    West,
    North,
    L1,
    R1,
    L2,
    R2,
    L3,
    R3,
    Start,
    Select,
    Analog,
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
    // Hotkeys
    Pause,
    FrameAdvance,
    Reset,
    SaveState,
    LoadState,
    NextSlot,
    PrevSlot,
    Screenshot,
    /// Held: fast-forward while pressed.
    FastForward,
    FastForwardToggle,
    /// Held: rewind while pressed.
    Rewind,
    Quit,
    /// Step the FPS counter: off, simple, advanced.
    ShowFps,
    /// Fullscreen on or off (desktop).
    Fullscreen,
}

impl Action {
    pub const ALL: [Action; 43] = [
        Action::Up,
        Action::Down,
        Action::Left,
        Action::Right,
        Action::South,
        Action::East,
        Action::West,
        Action::North,
        Action::L1,
        Action::R1,
        Action::L2,
        Action::R2,
        Action::L3,
        Action::R3,
        Action::Start,
        Action::Select,
        Action::Analog,
        Action::Mat1,
        Action::Mat2,
        Action::Mat3,
        Action::Mat4,
        Action::Mat5,
        Action::Mat6,
        Action::Mat7,
        Action::Mat8,
        Action::Mat9,
        Action::Mat10,
        Action::Mat11,
        Action::Mat12,
        Action::Pause,
        Action::FrameAdvance,
        Action::Reset,
        Action::SaveState,
        Action::LoadState,
        Action::NextSlot,
        Action::PrevSlot,
        Action::Screenshot,
        Action::FastForward,
        Action::FastForwardToggle,
        Action::Rewind,
        Action::Quit,
        Action::ShowFps,
        Action::Fullscreen,
    ];

    /// Name used in the config file.
    pub fn name(self) -> &'static str {
        match self {
            Action::Up => "up",
            Action::Down => "down",
            Action::Left => "left",
            Action::Right => "right",
            Action::South => "south",
            Action::East => "east",
            Action::West => "west",
            Action::North => "north",
            Action::L1 => "l1",
            Action::R1 => "r1",
            Action::L2 => "l2",
            Action::R2 => "r2",
            Action::L3 => "l3",
            Action::R3 => "r3",
            Action::Start => "start",
            Action::Select => "select",
            Action::Analog => "analog",
            Action::Mat1 => "mat_1",
            Action::Mat2 => "mat_2",
            Action::Mat3 => "mat_3",
            Action::Mat4 => "mat_4",
            Action::Mat5 => "mat_5",
            Action::Mat6 => "mat_6",
            Action::Mat7 => "mat_7",
            Action::Mat8 => "mat_8",
            Action::Mat9 => "mat_9",
            Action::Mat10 => "mat_10",
            Action::Mat11 => "mat_11",
            Action::Mat12 => "mat_12",
            Action::Pause => "pause",
            Action::FrameAdvance => "frame_advance",
            Action::Reset => "reset",
            Action::SaveState => "save_state",
            Action::LoadState => "load_state",
            Action::NextSlot => "next_slot",
            Action::PrevSlot => "prev_slot",
            Action::Screenshot => "screenshot",
            Action::FastForward => "fast_forward",
            Action::FastForwardToggle => "fast_forward_toggle",
            Action::Rewind => "rewind",
            Action::Quit => "quit",
            Action::ShowFps => "show_fps",
            Action::Fullscreen => "fullscreen",
        }
    }

    pub fn from_name(name: &str) -> Option<Action> {
        Action::ALL.into_iter().find(|a| a.name() == name)
    }

    /// The emulated button this action presses, if it isn't a hotkey.
    pub fn button(self) -> Option<Button> {
        Some(match self {
            Action::Up => Button::Up,
            Action::Down => Button::Down,
            Action::Left => Button::Left,
            Action::Right => Button::Right,
            Action::South => Button::South,
            Action::East => Button::East,
            Action::West => Button::West,
            Action::North => Button::North,
            Action::L1 => Button::L1,
            Action::R1 => Button::R1,
            Action::L2 => Button::L2,
            Action::R2 => Button::R2,
            Action::L3 => Button::L3,
            Action::R3 => Button::R3,
            Action::Start => Button::Start,
            Action::Select => Button::Select,
            Action::Analog => Button::Analog,
            Action::Mat1 => Button::Mat1,
            Action::Mat2 => Button::Mat2,
            Action::Mat3 => Button::Mat3,
            Action::Mat4 => Button::Mat4,
            Action::Mat5 => Button::Mat5,
            Action::Mat6 => Button::Mat6,
            Action::Mat7 => Button::Mat7,
            Action::Mat8 => Button::Mat8,
            Action::Mat9 => Button::Mat9,
            Action::Mat10 => Button::Mat10,
            Action::Mat11 => Button::Mat11,
            Action::Mat12 => Button::Mat12,
            _ => return None,
        })
    }

    pub fn is_hotkey(self) -> bool {
        self.button().is_none()
    }
}

pub fn default_bindings() -> BTreeMap<String, Vec<String>> {
    let table: &[(Action, &[&str])] = &[
        (Action::Up, &["Key:Up", "Pad:DPadUp"]),
        (Action::Down, &["Key:Down", "Pad:DPadDown"]),
        (Action::Left, &["Key:Left", "Pad:DPadLeft"]),
        (Action::Right, &["Key:Right", "Pad:DPadRight"]),
        (Action::South, &["Key:Z", "Pad:South"]),
        (Action::East, &["Key:X", "Pad:East"]),
        (Action::West, &["Key:A", "Pad:West"]),
        (Action::North, &["Key:S", "Pad:North"]),
        (Action::L1, &["Key:Q", "Pad:LeftShoulder"]),
        (Action::R1, &["Key:W", "Pad:RightShoulder"]),
        // The triggers are L2 and R2 where a system has them, else rewind
        // and fast-forward (`game_buttons_first`).
        (Action::L2, &["Key:1", "Pad:LeftTrigger"]),
        (Action::R2, &["Key:2", "Pad:RightTrigger"]),
        (Action::L3, &["Pad:LeftStick"]),
        (Action::R3, &["Pad:RightStick"]),
        (Action::Start, &["Key:Return", "Pad:Start"]),
        (Action::Select, &["Key:Right Shift", "Pad:Back"]),
        (Action::Analog, &["Key:3", "Pad:Back+Pad:LeftStick"]),
        // Three rows of four on the keyboard too, clear of the hotkeys.
        (Action::Mat1, &["Key:T"]),
        (Action::Mat2, &["Key:Y"]),
        (Action::Mat3, &["Key:U"]),
        (Action::Mat4, &["Key:I"]),
        (Action::Mat5, &["Key:G"]),
        (Action::Mat6, &["Key:H"]),
        (Action::Mat7, &["Key:J"]),
        (Action::Mat8, &["Key:K"]),
        (Action::Mat9, &["Key:B"]),
        (Action::Mat10, &["Key:N"]),
        (Action::Mat11, &["Key:M"]),
        (Action::Mat12, &["Key:,"]),
        (Action::Pause, &["Key:P"]),
        (Action::FrameAdvance, &["Key:."]),
        (Action::Reset, &["Key:F2"]),
        // On controllers, hotkeys are Select with another button (while the
        // pair is held, neither reaches the game).
        (Action::SaveState, &["Key:F5", "Pad:Back+Pad:RightShoulder"]),
        (Action::LoadState, &["Key:F7", "Pad:Back+Pad:LeftShoulder"]),
        (Action::NextSlot, &["Key:F8", "Pad:Back+Pad:DPadRight"]),
        (Action::PrevSlot, &["Key:F6", "Pad:Back+Pad:DPadLeft"]),
        (Action::Screenshot, &["Key:F12", "Pad:Back+Pad:West"]),
        (Action::FastForward, &["Key:Tab", "Pad:RightTrigger"]),
        (Action::FastForwardToggle, &["Key:`", "Pad:Back+Pad:RightTrigger"]),
        (Action::Rewind, &["Key:Backspace", "Pad:LeftTrigger", "Pad:Back+Pad:LeftTrigger"]),
        (Action::Quit, &["Key:Escape", "Pad:Guide", "Pad:Start+Pad:Back"]),
        (Action::ShowFps, &["Key:F3", "Pad:Back+Pad:North"]),
        (Action::Fullscreen, &["Key:F11"]),
    ];
    table.iter().map(|(a, codes)| (a.name().to_string(), codes.iter().map(|c| c.to_string()).collect())).collect()
}

/// The rewind binding before Select + LT was added, which an old config
/// still has.
pub const OLD_REWIND: [&str; 2] = ["Key:Backspace", "Pad:LeftTrigger"];

/// Bindings for a system with `buttons`: a key or button bound to one of
/// them and also to a hotkey is the game's, so a system with L2 and R2
/// gets the triggers, which rewind and fast-forward elsewhere. Combos stay
/// hotkeys.
pub fn game_buttons_first(
    mut bindings: BTreeMap<String, Vec<String>>,
    buttons: &[(Button, &str)],
) -> BTreeMap<String, Vec<String>> {
    let game: HashSet<String> = Action::ALL
        .into_iter()
        .filter(|a| a.button().is_some_and(|b| buttons.iter().any(|(x, _)| *x == b)))
        .flat_map(|a| bindings.get(a.name()).cloned().unwrap_or_default())
        .filter(|c| !c.contains('+'))
        .collect();
    for action in Action::ALL.into_iter().filter(|a| a.is_hotkey()) {
        if let Some(codes) = bindings.get_mut(action.name()) {
            codes.retain(|c| !game.contains(c));
        }
    }
    bindings
}

/// A hotkey edge: pressed or released this update.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HotkeyEvent {
    pub action: Action,
    pub pressed: bool,
}

pub struct InputMapper {
    by_code: HashMap<String, Vec<Action>>,
    /// Bindings that need several codes held together (`"Pad:Back+Pad:North"`).
    combos: Vec<(Vec<String>, Action)>,
    held_hotkeys: HashSet<Action>,
}

impl InputMapper {
    pub fn new(bindings: &BTreeMap<String, Vec<String>>) -> Self {
        let mut by_code: HashMap<String, Vec<Action>> = HashMap::new();
        let mut combos = Vec::new();
        for (name, codes) in bindings {
            let Some(action) = Action::from_name(name) else {
                log::warn!("config: ignoring binding for unknown action {name:?}");
                continue;
            };
            for code in codes {
                if code.contains('+') {
                    combos.push((code.split('+').map(|c| c.trim().to_string()).collect(), action));
                } else {
                    by_code.entry(code.clone()).or_default().push(action);
                }
            }
        }
        Self { by_code, combos, held_hotkeys: HashSet::new() }
    }

    /// Turn the set of currently held codes into the emulated pad state
    /// plus hotkey press/release edges since the previous call. While a
    /// combo is held, its codes don't also act on their own.
    pub fn update<'a>(&mut self, held: impl IntoIterator<Item = &'a str>) -> (InputState, Vec<HotkeyEvent>) {
        let held: HashSet<&str> = held.into_iter().collect();
        let active: Vec<&(Vec<String>, Action)> =
            self.combos.iter().filter(|(parts, _)| parts.iter().all(|p| held.contains(p.as_str()))).collect();
        let in_combo = |code: &str| active.iter().any(|(parts, _)| parts.iter().any(|p| p == code));

        let mut state = InputState::default();
        let mut hotkeys = HashSet::new();
        let mut apply = |action: Action| match action.button() {
            Some(b) => state.set(b, true),
            None => {
                hotkeys.insert(action);
            }
        };
        for code in held.iter().filter(|c| !in_combo(c)) {
            for &action in self.by_code.get(*code).into_iter().flatten() {
                apply(action);
            }
        }
        for (_, action) in &active {
            apply(*action);
        }

        let mut events: Vec<HotkeyEvent> = hotkeys
            .difference(&self.held_hotkeys)
            .map(|&action| HotkeyEvent { action, pressed: true })
            .chain(self.held_hotkeys.difference(&hotkeys).map(|&action| HotkeyEvent { action, pressed: false }))
            .collect();
        // Deterministic order for callers and tests.
        events.sort_by_key(|e| (Action::ALL.iter().position(|a| *a == e.action), !e.pressed));
        self.held_hotkeys = hotkeys;
        (state, events)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_round_trip() {
        for a in Action::ALL {
            assert_eq!(Action::from_name(a.name()), Some(a));
        }
    }

    #[test]
    fn every_action_has_a_default() {
        let d = default_bindings();
        for a in Action::ALL {
            assert!(d.contains_key(a.name()), "{a:?}");
        }
    }

    #[test]
    fn maps_buttons_and_reports_hotkey_edges() {
        let mut m = InputMapper::new(&default_bindings());
        let (s, ev) = m.update(["Key:Z", "Pad:Start", "Key:F5"]);
        assert!(s.is_pressed(Button::South));
        assert!(s.is_pressed(Button::Start));
        assert_eq!(ev, [HotkeyEvent { action: Action::SaveState, pressed: true }]);

        // Still held: no new edge.
        let (_, ev) = m.update(["Key:F5"]);
        assert!(ev.is_empty());

        // Released.
        let (s, ev) = m.update([]);
        assert!(!s.is_pressed(Button::South));
        assert_eq!(ev, [HotkeyEvent { action: Action::SaveState, pressed: false }]);
    }

    #[test]
    fn combos_need_every_part_and_hide_them() {
        let mut m = InputMapper::new(&default_bindings());
        // Select alone is the game's Select.
        let (s, ev) = m.update(["Pad:Back"]);
        assert!(s.is_pressed(Button::Select));
        assert!(ev.is_empty());
        // With North: the counter, and neither button reaches the game.
        let (s, ev) = m.update(["Pad:Back", "Pad:North"]);
        assert_eq!(s, InputState::default());
        assert_eq!(ev, [HotkeyEvent { action: Action::ShowFps, pressed: true }]);
        // Other buttons still work meanwhile.
        let (s, ev) = m.update(["Pad:Back", "Pad:North", "Pad:South"]);
        assert!(s.is_pressed(Button::South) && !s.is_pressed(Button::Select));
        assert!(ev.is_empty());
        let (_, ev) = m.update(["Pad:Back"]);
        assert_eq!(ev, [HotkeyEvent { action: Action::ShowFps, pressed: false }]);
    }

    #[test]
    fn a_system_with_l2_and_r2_gets_the_triggers() {
        let ps1 = [(Button::L2, "L2"), (Button::R2, "R2")];
        let mut m = InputMapper::new(&game_buttons_first(default_bindings(), &ps1));
        let (s, ev) = m.update(["Pad:LeftTrigger"]);
        assert!(s.is_pressed(Button::L2) && ev.is_empty());
        let (_, ev) = m.update(["Pad:Back", "Pad:LeftTrigger"]);
        assert_eq!(ev, [HotkeyEvent { action: Action::Rewind, pressed: true }]);
        // Without them, the trigger rewinds.
        let mut m = InputMapper::new(&game_buttons_first(default_bindings(), &[(Button::South, "A")]));
        let (_, ev) = m.update(["Pad:LeftTrigger"]);
        assert_eq!(ev, [HotkeyEvent { action: Action::Rewind, pressed: true }]);
    }

    #[test]
    fn unknown_codes_are_ignored() {
        let mut m = InputMapper::new(&default_bindings());
        let (s, ev) = m.update(["Key:NoSuchKey"]);
        assert_eq!(s, InputState::default());
        assert!(ev.is_empty());
    }
}
