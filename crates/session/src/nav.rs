//! Controller-first menu navigation, independent of any GUI toolkit.
//!
//! GUI toolkits handle mice and keyboards but none handle gamepads, so the
//! frontend turns the same input codes the game uses (`"Key:Up"`,
//! `"Pad:South"`) into a small set of menu actions, with key repeat, and the
//! GUI only has to move a selection. The mapping is fixed (the way console
//! menus work) so menus stay usable however the game controls are bound.

use std::time::{Duration, Instant};

/// A menu action.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum NavAction {
    Up,
    Down,
    Left,
    Right,
    /// Confirm: A on a pad (bottom face button), Enter on a keyboard.
    Accept,
    /// Cancel / go back: B (right face button), Escape or Backspace.
    Back,
    /// Open or close the in-game menu: Guide, or Start + Select together.
    Menu,
    /// The previous or next page of a screen with pages (settings): the
    /// shoulder buttons, or Page Up and Page Down.
    PrevPage,
    NextPage,
}

const DIRECTIONS: [NavAction; 4] = [NavAction::Up, NavAction::Down, NavAction::Left, NavAction::Right];
/// Actions that fire once per press.
const BUTTONS: [NavAction; 5] = [NavAction::Accept, NavAction::Back, NavAction::Menu, NavAction::PrevPage, NavAction::NextPage];

/// Held-down directions repeat after this delay...
const REPEAT_DELAY: Duration = Duration::from_millis(400);
/// ...at this interval.
const REPEAT_INTERVAL: Duration = Duration::from_millis(90);
/// Analog stick deflection that counts as a direction.
const STICK_THRESHOLD: f32 = 0.5;

/// Which input codes produce which action.
fn codes_for(action: NavAction) -> &'static [&'static str] {
    match action {
        NavAction::Up => &["Key:Up", "Pad:DPadUp"],
        NavAction::Down => &["Key:Down", "Pad:DPadDown"],
        NavAction::Left => &["Key:Left", "Pad:DPadLeft"],
        NavAction::Right => &["Key:Right", "Pad:DPadRight"],
        NavAction::Accept => &["Key:Return", "Key:Keypad Enter", "Pad:South"],
        NavAction::Back => &["Key:Escape", "Key:Backspace", "Pad:East"],
        NavAction::Menu => &["Pad:Guide"],
        NavAction::PrevPage => &["Key:PageUp", "Pad:LeftShoulder"],
        NavAction::NextPage => &["Key:PageDown", "Pad:RightShoulder"],
    }
}

/// Turns held input codes into menu actions, one call per frame.
#[derive(Debug, Default)]
pub struct NavInput {
    /// For each held direction: when it was pressed and when it last fired.
    held: [Option<(Instant, Instant)>; 4],
    prev_buttons: [bool; 5],
    prev_chord: bool,
    /// Start is held: `Some(true)` once Select joined it, so its release
    /// isn't a tap.
    start: Option<bool>,
    /// Start was tapped this frame: pressed and released on its own.
    start_tapped: bool,
}

impl NavInput {
    pub fn new() -> Self {
        Self::default()
    }

    /// Actions triggered this frame. `left_stick` is (x, y) in -1..=1 with
    /// +y down, as SDL reports it.
    pub fn update<'a>(&mut self, codes: impl IntoIterator<Item = &'a str>, left_stick: (f32, f32), now: Instant) -> Vec<NavAction> {
        let codes: Vec<&str> = codes.into_iter().collect();
        let down = |a: NavAction| codes_for(a).iter().any(|c| codes.contains(c));
        let mut out = Vec::new();

        let stick = [
            left_stick.1 < -STICK_THRESHOLD,
            left_stick.1 > STICK_THRESHOLD,
            left_stick.0 < -STICK_THRESHOLD,
            left_stick.0 > STICK_THRESHOLD,
        ];
        for (i, &dir) in DIRECTIONS.iter().enumerate() {
            let pressed = down(dir) || stick[i];
            match (&mut self.held[i], pressed) {
                (slot @ None, true) => {
                    *slot = Some((now, now));
                    out.push(dir);
                }
                (Some((since, last)), true) => {
                    if now - *since >= REPEAT_DELAY && now - *last >= REPEAT_INTERVAL {
                        *last = now;
                        out.push(dir);
                    }
                }
                (slot, false) => *slot = None,
            }
        }

        // Buttons fire once per press, no repeat.
        for (i, action) in BUTTONS.into_iter().enumerate() {
            let pressed = down(action);
            if pressed && !self.prev_buttons[i] {
                out.push(action);
            }
            self.prev_buttons[i] = pressed;
        }
        // Start + Select, for pads without a usable Guide button.
        let chord = codes.contains(&"Pad:Start") && codes.contains(&"Pad:Back");
        if chord && !self.prev_chord && !out.contains(&NavAction::Menu) {
            out.push(NavAction::Menu);
        }
        // A tap of Start alone, reported on release so Start + Select
        // stays a chord. Menus use it for Settings; in a game Start is the
        // game's.
        let select = codes.contains(&"Pad:Back");
        self.start_tapped = false;
        if codes.contains(&"Pad:Start") {
            let joined = self.start.unwrap_or(false) || select;
            self.start = Some(joined);
        } else if let Some(joined) = self.start.take() {
            self.start_tapped = !joined;
        }
        self.prev_chord = chord;
        out
    }

    /// Forget held state, e.g. when switching between game and menu so a
    /// button held across the switch doesn't fire.
    pub fn reset(&mut self) {
        *self = Self::default();
    }

    /// Mark everything currently held as already handled, so nothing fires
    /// until it is released and pressed again.
    pub fn swallow<'a>(&mut self, codes: impl IntoIterator<Item = &'a str>, now: Instant) {
        let codes: Vec<&str> = codes.into_iter().collect();
        let down = |a: NavAction| codes_for(a).iter().any(|c| codes.contains(c));
        for (i, &dir) in DIRECTIONS.iter().enumerate() {
            self.held[i] = down(dir).then_some((now + Duration::from_secs(3600), now));
        }
        for (i, action) in BUTTONS.into_iter().enumerate() {
            self.prev_buttons[i] = down(action);
        }
        self.prev_chord = codes.contains(&"Pad:Start") && codes.contains(&"Pad:Back");
        // A Start held now isn't a tap when it's let go.
        self.start = codes.contains(&"Pad:Start").then_some(true);
        self.start_tapped = false;
    }

    /// Start was pressed and released on its own, without Select, this
    /// frame.
    pub fn start_tapped(&self) -> bool {
        self.start_tapped
    }
}

/// Selection movement in a grid of `count` items laid out `columns` wide,
/// row by row. Left/right wrap across rows; up/down stop at the edges
/// (except that moving down from a short last row's neighbor lands on
/// the last item).
pub fn grid_move(index: usize, count: usize, columns: usize, action: NavAction) -> usize {
    if count == 0 {
        return 0;
    }
    let columns = columns.max(1);
    let index = index.min(count - 1);
    match action {
        NavAction::Left => index.saturating_sub(1),
        NavAction::Right => (index + 1).min(count - 1),
        NavAction::Up => index.checked_sub(columns).unwrap_or(index),
        NavAction::Down => {
            if index + columns < count {
                index + columns
            } else if index / columns < (count - 1) / columns {
                count - 1
            } else {
                index
            }
        }
        _ => index,
    }
}

/// Selection movement in a vertical list, wrapping at both ends.
pub fn list_move(index: usize, count: usize, action: NavAction) -> usize {
    if count == 0 {
        return 0;
    }
    match action {
        NavAction::Up => (index + count - 1) % count,
        NavAction::Down => (index + 1) % count,
        _ => index,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn press_fires_once_then_repeats() {
        let mut nav = NavInput::new();
        let t0 = Instant::now();
        assert_eq!(nav.update(["Pad:DPadDown"], (0.0, 0.0), t0), [NavAction::Down]);
        assert!(nav.update(["Pad:DPadDown"], (0.0, 0.0), t0 + Duration::from_millis(100)).is_empty());
        let t = t0 + REPEAT_DELAY;
        assert_eq!(nav.update(["Pad:DPadDown"], (0.0, 0.0), t), [NavAction::Down]);
        assert!(nav.update(["Pad:DPadDown"], (0.0, 0.0), t + Duration::from_millis(10)).is_empty());
        assert_eq!(nav.update(["Pad:DPadDown"], (0.0, 0.0), t + REPEAT_INTERVAL), [NavAction::Down]);
        assert!(nav.update([], (0.0, 0.0), t + REPEAT_INTERVAL * 2).is_empty());
    }

    #[test]
    fn buttons_do_not_repeat_and_stick_counts() {
        let mut nav = NavInput::new();
        let t0 = Instant::now();
        assert_eq!(nav.update(["Key:Return"], (0.0, 0.0), t0), [NavAction::Accept]);
        assert!(nav.update(["Key:Return"], (0.0, 0.0), t0 + Duration::from_secs(2)).is_empty());
        assert_eq!(nav.update([], (0.9, 0.0), t0 + Duration::from_secs(3)), [NavAction::Right]);
        assert_eq!(nav.update(["Pad:Start", "Pad:Back"], (0.0, 0.0), t0 + Duration::from_secs(4)), [NavAction::Menu]);
    }

    #[test]
    fn start_alone_is_a_tap_and_with_select_a_chord() {
        let mut nav = NavInput::new();
        let t = Instant::now();
        nav.update(["Pad:Start"], (0.0, 0.0), t);
        assert!(!nav.start_tapped(), "not until it's let go");
        nav.update([], (0.0, 0.0), t);
        assert!(nav.start_tapped());
        nav.update([], (0.0, 0.0), t);
        assert!(!nav.start_tapped(), "once");
        // Start, then Select: the chord, and no tap when Start is let go.
        nav.update(["Pad:Start"], (0.0, 0.0), t);
        assert_eq!(nav.update(["Pad:Start", "Pad:Back"], (0.0, 0.0), t), [NavAction::Menu]);
        nav.update(["Pad:Back"], (0.0, 0.0), t);
        nav.update([], (0.0, 0.0), t);
        assert!(!nav.start_tapped());
        // Held through a swallow: not a tap either.
        nav.swallow(["Pad:Start"], t);
        nav.update([], (0.0, 0.0), t);
        assert!(!nav.start_tapped());
    }

    #[test]
    fn swallow_ignores_held_input() {
        let mut nav = NavInput::new();
        let t0 = Instant::now();
        nav.swallow(["Pad:South", "Pad:DPadUp"], t0);
        assert!(nav.update(["Pad:South", "Pad:DPadUp"], (0.0, 0.0), t0 + Duration::from_secs(5)).is_empty());
        nav.update([], (0.0, 0.0), t0 + Duration::from_secs(6));
        assert_eq!(nav.update(["Pad:South"], (0.0, 0.0), t0 + Duration::from_secs(7)), [NavAction::Accept]);
    }

    #[test]
    fn grid_movement() {
        // 7 items, 3 columns:  0 1 2 / 3 4 5 / 6
        assert_eq!(grid_move(0, 7, 3, NavAction::Left), 0);
        assert_eq!(grid_move(2, 7, 3, NavAction::Right), 3);
        assert_eq!(grid_move(4, 7, 3, NavAction::Down), 6, "lands on the short last row");
        assert_eq!(grid_move(5, 7, 3, NavAction::Down), 6);
        assert_eq!(grid_move(6, 7, 3, NavAction::Down), 6);
        assert_eq!(grid_move(1, 7, 3, NavAction::Up), 1);
        assert_eq!(grid_move(6, 7, 3, NavAction::Up), 3);
        assert_eq!(list_move(0, 4, NavAction::Up), 3);
    }
}
