//! The keyboard of a system that has one (the SC-3000): typed on the
//! player's own, or on one on the screen, along the bottom, with fingers,
//! the mouse or a controller. It's drawn as the on-screen gamepad is, so a
//! skin that draws that draws it too.

use std::time::{Duration, Instant};

use tessera_core::Key;
use tessera_session::NavAction;
use tessera_session::input::Action;

use crate::touch::{Control, Kind, Pressed};

pub type Rows = &'static [&'static [Key]];

/// A tap lasts at least this long: programs look a few times a second.
const SHORTEST: Duration = Duration::from_millis(80);

fn keys(rows: Rows) -> impl Iterator<Item = &'static Key> {
    rows.iter().copied().flatten()
}

/// The bit of each key held on the player's own keyboard; those codes go
/// from `codes`, so that they type and do nothing else.
pub fn typed(rows: Rows, codes: &mut Vec<String>) -> u64 {
    let mut held = 0;
    codes.retain(|code| {
        let name = code.strip_prefix("Key:");
        let key = name.and_then(|n| keys(rows).position(|k| k.codes.contains(&n)));
        held |= key.map_or(0, |i| 1 << i);
        key.is_none()
    });
    held
}

/// How much of a window this tall the keyboard takes.
pub fn height(rows: Rows, window: f32) -> f32 {
    (window * 0.42).min(rows.len() as f32 * 72.0)
}

/// Its keys along the bottom of a window, each row as wide and longer names
/// on wider keys, and the pause menu's button after the last.
pub fn layout(rows: Rows, (w, h): (f32, f32)) -> Vec<Control> {
    let key_h = height(rows, h) / rows.len() as f32;
    let top = h - key_h * rows.len() as f32;
    let gap = 2.0;
    let mut out = Vec::new();
    for (y, row) in rows.iter().enumerate() {
        let last = y + 1 == rows.len();
        let units = |key: Option<&Key>| if key.is_some_and(|k| k.label.len() > 3) { 1.4 } else { 1.0 };
        let row: Vec<Option<&Key>> = row.iter().map(Some).chain(last.then_some(None)).collect();
        let unit = w / row.iter().map(|k| units(*k)).sum::<f32>();
        let mut x = 0.0;
        for key in row {
            let key_w = unit * units(key);
            out.push(Control {
                kind: if key.is_some() { Kind::Pill } else { Kind::Menu },
                button: tessera_core::Button::Home,
                hotkey: key.is_none().then_some(Action::Quit),
                label: key.map_or("pause", |k| k.label).into(),
                x: x + gap,
                y: top + y as f32 * key_h + gap,
                width: key_w - 2.0 * gap,
                height: key_h - 2.0 * gap,
            });
            x += key_w;
        }
    }
    out
}

/// The keyboard on the screen.
#[derive(Default)]
pub struct OnScreen {
    pub shown: bool,
    /// The key a controller is on, once one has been used.
    at: Option<usize>,
    /// Keys like Shift, waiting for the next.
    armed: u64,
    /// The keys down, and until when at least.
    down: Vec<(usize, Instant)>,
    /// The controller's buttons typing, and the key each does.
    buttons: Vec<(String, usize)>,
}

/// What a controller does this poll.
pub struct Pad<'a> {
    pub actions: &'a [NavAction],
    /// The buttons held now, and those held before.
    pub held: &'a [String],
    pub before: &'a std::collections::HashSet<String>,
}

impl OnScreen {
    pub fn new(shown: bool) -> OnScreen {
        OnScreen { shown, ..OnScreen::default() }
    }

    /// Let everything go, as when it's put away.
    pub fn release(&mut self) {
        *self = OnScreen { shown: self.shown, at: self.at, ..OnScreen::default() };
    }

    /// The keys held, with fingers on those of `touched`; and how each
    /// control looks. B puts it away.
    pub fn update(
        &mut self,
        rows: Rows,
        controls: &[Control],
        touched: &[usize],
        pad: &Pad,
        now: Instant,
    ) -> (u64, Vec<Pressed>) {
        let count = keys(rows).count();
        for &action in pad.actions {
            match action {
                NavAction::Up | NavAction::Down | NavAction::Left | NavAction::Right => {
                    self.at = Some(self.at.map_or(count / 2, |at| step(&controls[..count], at, action)));
                }
                NavAction::Back => self.shown = false,
                _ => {}
            }
        }
        // A types the key it's on. X deletes, Y is a space and Start ends
        // the line, as on the search screen.
        let known = |code: &str| keys(rows).position(|k| k.codes.contains(&code));
        self.buttons.retain(|(b, _)| pad.held.contains(b));
        for b in pad.held.iter().filter(|b| b.starts_with("Pad:") && !pad.before.contains(*b)) {
            let key = match b.as_str() {
                "Pad:West" => known("Backspace"),
                "Pad:North" => known("Space"),
                "Pad:Start" => known("Return"),
                _ if pad.actions.contains(&NavAction::Accept) => Some(*self.at.get_or_insert(count / 2)),
                _ => None,
            };
            self.buttons.extend(key.map(|k| (b.clone(), k)));
        }

        let shifts = |i: usize| keys(rows).nth(i).is_some_and(|k| k.shifts);
        let held = touched.iter().copied().chain(self.buttons.iter().map(|b| b.1)).filter(|&i| i < count);
        for i in held.collect::<Vec<_>>() {
            match self.down.iter_mut().find(|d| d.0 == i) {
                Some(d) => d.1 = d.1.max(now),
                None => {
                    self.down.push((i, now + SHORTEST));
                    if shifts(i) {
                        self.armed ^= 1 << i;
                    }
                }
            }
        }
        let typing = self.down.iter().any(|d| !shifts(d.0));
        self.down.retain(|d| d.1 >= now);
        let still = self.down.iter().any(|d| !shifts(d.0));
        if typing && !still {
            self.armed = 0;
        }
        let mut bits = self.down.iter().fold(0, |bits, d| bits | 1 << d.0);
        if still {
            bits |= self.armed;
        }

        // Lit where the controller is and where it's armed; a key going
        // down turns it over, so that it's seen to.
        let looks = (0..controls.len()).map(|i| {
            let lit = self.at == Some(i) || i < count && self.armed >> i & 1 != 0;
            let down = self.down.iter().any(|d| d.0 == i);
            Pressed { on: lit != (down && !shifts(i)), ..Pressed::default() }
        });
        (bits, looks.collect())
    }
}

/// The key next to `at`: along the row and round, or the nearest in the
/// row above or below.
fn step(keys: &[Control], at: usize, action: NavAction) -> usize {
    let (x, y) = keys[at].center();
    let row = |of: f32| keys.iter().enumerate().filter(move |(_, k)| (k.center().1 - of).abs() < 1.0);
    let line: Vec<usize> = row(y).map(|(i, _)| i).collect();
    let place = at - line[0];
    let other = match action {
        NavAction::Left => return line[(place + line.len() - 1) % line.len()],
        NavAction::Right => return line[(place + 1) % line.len()],
        NavAction::Up => line[0].checked_sub(1),
        _ => Some(line[line.len() - 1] + 1),
    };
    let Some(next) = other.and_then(|i| keys.get(i)) else {
        return at;
    };
    let near = |k: &Control| (k.center().0 - x).abs();
    row(next.center().1).min_by(|a, b| near(a.1).total_cmp(&near(b.1))).map_or(at, |(i, _)| i)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    const fn key(label: &'static str, codes: &'static [&'static str], shifts: bool) -> Key {
        Key { label, codes, shifts }
    }

    const ROWS: Rows = &[
        &[key("1", &["1"], false), key("2", &["2"], false), key("DEL", &["Backspace"], false)],
        &[key("SHIFT", &["Left Shift", "Right Shift"], true), key("SPACE", &["Space"], false)],
    ];

    #[test]
    fn the_players_own_keys_type_and_do_nothing_else() {
        let mut codes: Vec<String> = ["Key:2", "Key:Escape", "Key:Right Shift", "Pad:South"].map(String::from).to_vec();
        assert_eq!(typed(ROWS, &mut codes), 0b1010);
        assert_eq!(codes, ["Key:Escape", "Pad:South"]);
    }

    #[test]
    fn the_keys_are_along_the_bottom_with_the_menu_last() {
        let c = layout(ROWS, (900.0, 400.0));
        assert_eq!(c.len(), 6);
        assert_eq!((c[5].kind, c[5].hotkey), (Kind::Menu, Some(Action::Quit)));
        assert!(c.iter().all(|c| c.x >= 0.0 && c.x + c.width <= 900.0 && c.y + c.height <= 400.0));
        assert!((c[0].y - (400.0 - height(ROWS, 400.0))).abs() < 3.0);
        // Down goes to the nearest, and stops at the edges.
        assert_eq!(step(&c[..5], 2, NavAction::Down), 4);
        assert_eq!(step(&c[..5], 4, NavAction::Down), 4);
        assert_eq!(step(&c[..5], 0, NavAction::Left), 2);
        assert_eq!(step(&c[..5], 3, NavAction::Up), 0);
    }

    struct Typist {
        board: OnScreen,
        controls: Vec<Control>,
        before: HashSet<String>,
        now: Instant,
    }

    impl Typist {
        fn new() -> Typist {
            let board = OnScreen::new(true);
            Typist { board, controls: layout(ROWS, (900.0, 400.0)), before: HashSet::new(), now: Instant::now() }
        }

        /// 10 ms with these fingers, buttons and actions.
        fn poll(&mut self, touched: &[usize], held: &[&str], actions: &[NavAction]) -> u64 {
            let held: Vec<String> = held.iter().map(|b| b.to_string()).collect();
            let pad = Pad { actions, held: &held, before: &self.before };
            let bits = self.board.update(ROWS, &self.controls, touched, &pad, self.now).0;
            self.before = held.into_iter().collect();
            self.now += Duration::from_millis(10);
            bits
        }

        fn rest(&mut self) {
            (0..10).for_each(|_| _ = self.poll(&[], &[], &[]));
        }
    }

    #[test]
    fn a_tap_lasts_and_shift_waits_for_the_next_key() {
        let mut t = Typist::new();
        assert_eq!(t.poll(&[0], &[], &[]), 1);
        let still = (0..20).take_while(|_| t.poll(&[], &[], &[]) == 1).count();
        assert_eq!(still, 8);
        t.poll(&[3], &[], &[]);
        t.rest();
        assert_eq!(t.poll(&[1], &[], &[]), 0b1010);
        t.rest();
        assert_eq!(t.poll(&[1], &[], &[]), 0b10, "only that one");
        t.rest();
        // Pressed twice, it's let go.
        t.poll(&[3], &[], &[]);
        t.rest();
        t.poll(&[3], &[], &[]);
        t.rest();
        assert_eq!(t.poll(&[0], &[], &[]), 1);
        t.rest();
        // Held with a finger, for as many as wanted.
        assert_eq!(t.poll(&[3, 0], &[], &[]), 0b1001);
        (0..10).for_each(|_| _ = t.poll(&[3], &[], &[]));
        assert_eq!(t.poll(&[3, 1], &[], &[]), 0b1010);
    }

    #[test]
    fn a_controller_moves_types_and_puts_it_away() {
        let mut t = Typist::new();
        t.poll(&[], &["Pad:DPadLeft"], &[NavAction::Left]);
        let at = t.board.at.unwrap();
        assert_eq!(t.poll(&[], &["Pad:South"], &[NavAction::Accept]), 1 << at);
        (0..50).for_each(|_| assert_eq!(t.poll(&[], &["Pad:South"], &[]), 1 << at, "as long as it's held"));
        t.rest();
        assert_eq!(t.poll(&[], &["Pad:West"], &[]), 0b100);
        t.rest();
        assert_eq!(t.poll(&[], &["Pad:North"], &[]), 0b10000);
        t.rest();
        // One held since the menu types nothing.
        t.before.insert("Pad:South".into());
        assert_eq!(t.poll(&[], &["Pad:South"], &[]), 0);
        t.poll(&[], &["Pad:East"], &[NavAction::Back]);
        assert!(!t.board.shown);
    }
}
