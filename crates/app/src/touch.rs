//! The on-screen gamepad: where its controls go for a system, and which
//! buttons the fingers on the screen press.
//!
//! The layout comes from the system's controller description
//! (`SystemInfo::buttons`): a d-pad if it has the four directions, its face
//! buttons, Select and Start, and shoulder buttons. A controller with L3 and
//! R3 has sticks (the DualShock), which go inward of and below the d-pad and
//! the face buttons, with its Analog button between them. Everything is in
//! the skin's logical pixels.

use std::collections::BTreeMap;

use tessera_core::{Button, InputState};
use tessera_session::input::Action;

/// What a control is, which decides its shape and how it's pressed.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Kind {
    /// Four directions and the diagonals between them, by angle from the
    /// center.
    DPad,
    /// A round face button.
    Round,
    /// A small pill: Select, Start.
    Pill,
    /// A shoulder button along the top edge.
    Shoulder,
    /// A tab in a top corner of the screen: rewind or fast-forward beside
    /// the picture. Its label names its icon (`rewind`, `fast-forward`).
    Tab,
    /// The pause menu's button.
    Menu,
    /// An analog stick: `button` is L3 for the left one, R3 for the right.
    /// A finger that lands on it keeps it, wherever it goes, until lifted.
    Stick,
}

impl Kind {
    /// The name skins see.
    pub fn name(self) -> &'static str {
        match self {
            Kind::DPad => "dpad",
            Kind::Round => "round",
            Kind::Pill => "pill",
            Kind::Shoulder => "shoulder",
            Kind::Tab => "tab",
            Kind::Menu => "menu",
            Kind::Stick => "stick",
        }
    }
}

/// One control on the screen.
#[derive(Debug, Clone, PartialEq)]
pub struct Control {
    pub kind: Kind,
    /// The button it presses; `Up` for the d-pad, which presses all four.
    pub button: Button,
    /// Instead of a button, the hotkey it holds (rewind, fast-forward).
    pub hotkey: Option<Action>,
    /// The label printed on the original controller.
    pub label: String,
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
}

impl Control {
    pub fn center(&self) -> (f32, f32) {
        (self.x + self.width / 2.0, self.y + self.height / 2.0)
    }
}

/// What the fingers are doing to one control, for drawing it.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Pressed {
    pub on: bool,
    /// For the d-pad: the direction held, each axis -1, 0 or 1 (down and
    /// right are positive). For a stick: how far it's pushed, each axis
    /// -1 to 1, within a circle.
    pub dx: f32,
    pub dy: f32,
}

/// The fingers on the screen, by the id the platform gives each while it's
/// down, and the stick each one has (if it landed on one).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Fingers(BTreeMap<u64, Option<usize>>);

/// What the fingers on the gamepad do.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Touched {
    /// The buttons pressed.
    pub state: InputState,
    /// The hotkeys held (rewind, fast-forward).
    pub hotkeys: Vec<Action>,
    /// How each control looks.
    pub looks: Vec<Pressed>,
}

/// A rectangle in logical pixels: x, y, width, height.
pub type Rect = (f32, f32, f32, f32);

/// Hit areas reach this much beyond a button's drawn edge, so near misses
/// still count (fingers are imprecise and cover what they press).
const SLOP: f32 = 0.25;

/// Whether there's a mat to step on (the NES's Power Pad).
pub fn has_mat(buttons: &[(Button, &str)]) -> bool {
    buttons.iter().any(|(b, _)| *b == Button::Mat1)
}

/// Lay out the controls for a system with `buttons` in a window of
/// `window` (width, height) where the game is drawn at `frame`.
pub fn layout(buttons: &[(Button, &str)], window: (f32, f32), frame: Rect) -> Vec<Control> {
    let (w, h) = window;
    let has = |b: Button| buttons.iter().any(|(x, _)| *x == b);
    let label = |b: Button| {
        buttons
            .iter()
            .find(|(x, _)| *x == b)
            .map_or(String::new(), |(_, l)| l.to_string())
    };
    // The size everything is measured in: a comfortable thumb.
    let mut u = (w.min(h) * 0.13).clamp(44.0, 96.0);

    // Beside the picture when both sides have room (a landscape handheld),
    // a little smaller if need be; otherwise under it, over the picture if
    // there isn't room there.
    let left_room = frame.0;
    let right_room = w - (frame.0 + frame.2);
    let below_room = h - (frame.1 + frame.3);
    // A cluster (the d-pad, or the face buttons) is about 3.2 units wide,
    // plus a margin.
    let side_u = left_room.min(right_room) / 3.7;
    // A mat's twelve spots need the sides' whole height, so they and the
    // rest go at the edges, over the picture if need be.
    let mat = has_mat(buttons);
    let beside = side_u >= 48.0 && !mat;
    if beside {
        u = u.min(side_u);
    }
    // Over the picture on a screen wider than it is tall (a 4:3 picture on
    // a 16:9 handheld): smaller, and out at the edges, where games have
    // least.
    let over = !beside && w > h;
    if over {
        u *= 0.85;
    }
    // The d-pad's height, the mat's three rows and the pills', with gaps.
    if mat {
        let room = if over { h } else { below_room.max(h / 2.0) };
        u = u.min(room / 9.0);
    }
    // The sizes on the design board (TouchControls), where u is 53.6.
    let dpad_size = 2.9 * u;
    let round = 1.35 * u;
    let (menu_w, menu_h) = (0.9 * u, 0.64 * u);
    // Under the picture the row is rewind, Select, the menu, Start and
    // fast-forward: narrower pills if that's the only way they fit.
    let row_w = (w / 2.0 - menu_w / 2.0 - 0.65 * u) / 2.0;
    let (pill_w, pill_h) = (if beside { 1.55 * u } else { (1.55 * u).min(row_w) }, 0.6 * u);
    let (tab_w, tab_h) = (2.25 * u, 0.82 * u);
    // Beside the picture, Select and Start go under it, in the middle, when
    // there's room there.
    let pills_under = beside && below_room >= pill_h + 0.5 * u;
    let (mut left_x, mut right_x, mut cluster_y, pills_y) = if beside {
        let pills_y = if pills_under {
            frame.1 + frame.3 + below_room / 2.0
        } else {
            h - 0.9 * u
        };
        // A little toward the outer edges, as thumbs reach.
        (left_room * 0.44, w - right_room * 0.43, h * 0.55, pills_y)
    } else {
        let top = if below_room >= dpad_size + 1.6 * u {
            frame.1 + frame.3
        } else {
            h - (dpad_size + 1.6 * u)
        };
        let room = h - top;
        let (left_x, right_x) = if over {
            (dpad_size / 2.0 + 0.3 * u, w - 1.8 * u - 0.3 * u)
        } else {
            (w * 0.22, w * 0.78)
        };
        (left_x, right_x, top + room * 0.42, h - 0.75 * u)
    };

    // Four face buttons reach further than the d-pad: keep them on screen.
    let edge = 1.7 * u + 0.1 * u;
    left_x = left_x.max(dpad_size / 2.0 + 0.1 * u);
    right_x = right_x.min(w - edge);

    // Sticks, as on a DualShock: inward of (or right under) and below the d-pad and the face
    // buttons, which go up to make room, with the Analog button between
    // them. Beside the picture they reach a little over it, and Select and
    // Start go to the middle (as under the picture).
    let sticks = has(Button::L3) && has(Button::R3);
    let stick = 2.2 * u;
    let analog = 0.8 * u;
    let pills_middle = pills_under || (sticks && beside);
    let stick_y = if beside {
        h - 0.3 * u - stick / 2.0
    } else {
        pills_y - pill_h / 2.0 - 0.25 * u - stick / 2.0
    };
    // Inward, but leaving the Analog button room between them.
    // (Over the picture, straight under them, at the edges.)
    let stick_dx = if over { 0.0 } else { (0.62 * dpad_size).min(w / 2.0 - left_x - stick / 2.0 - analog / 2.0 - 0.2 * u).max(0.0) };
    if sticks {
        // Far enough below the d-pad and the face buttons (1.7 units from
        // their center) that they don't touch.
        let reach = 1.7 * u + stick / 2.0 + 0.1 * u;
        let dy = (reach * reach - stick_dx * stick_dx).max(0.0).sqrt();
        cluster_y = cluster_y.min(stick_y - dy);
    }

    let mut out = Vec::new();
    if mat {
        // Half on each side of a wide screen, a thumb or two for each foot;
        // in one piece under the picture otherwise.
        let step = 1.08 * round;
        let bottom = pills_y - pill_h / 2.0 - 0.2 * u;
        cluster_y = bottom - 3.0 * step - 0.2 * u - dpad_size / 2.0;
        for (i, b) in Button::MAT.into_iter().enumerate() {
            let (row, col) = (i / 4, (i % 4) as f32);
            let cx = if !over {
                w / 2.0 + (col - 1.5) * step
            } else if col < 2.0 {
                0.3 * u + step * (col + 0.5)
            } else {
                w - 0.3 * u - step * (3.5 - col)
            };
            out.push(Control {
                kind: Kind::Round,
                button: b,
                hotkey: None,
                label: (i + 1).to_string(),
                x: cx - round / 2.0,
                y: bottom - step * (2.5 - row as f32) - round / 2.0,
                width: round,
                height: round,
            });
        }
    }
    if [Button::Up, Button::Down, Button::Left, Button::Right]
        .iter()
        .all(|b| has(*b))
    {
        out.push(Control {
            kind: Kind::DPad,
            button: Button::Up,
            hotkey: None,
            // A PlayStation's is four keys, not a cross.
            label: if label(Button::South) == "Cross" { "split".into() } else { String::new() },
            x: left_x - dpad_size / 2.0,
            y: cluster_y - dpad_size / 2.0,
            width: dpad_size,
            height: dpad_size,
        });
    }

    // Face buttons around a center, where each sits on a pad.
    let faces: Vec<Button> = [Button::West, Button::South, Button::North, Button::East]
        .into_iter()
        .filter(|b| has(*b))
        .collect();
    let gap = 0.75 * round;
    let spots: Vec<(f32, f32)> = match faces.len() {
        // Two buttons on a diagonal, the right one higher (Game Boy, NES).
        2 => {
            // A touch lower than the d-pad, as on the design board.
            let (ox, oy, down) = (0.67 * round, 0.39 * round, 0.22 * round);
            vec![(-ox, oy + down), (ox, -oy + down)]
        }
        // A diamond: West, South, North, East.
        _ => faces
            .iter()
            .map(|b| match b {
                Button::West => (-gap, 0.0),
                Button::South => (0.0, gap),
                Button::North => (0.0, -gap),
                _ => (gap, 0.0),
            })
            .collect(),
    };
    for (b, (ox, oy)) in faces.iter().zip(spots) {
        out.push(Control {
            kind: Kind::Round,
            button: *b,
            hotkey: None,
            label: label(*b),
            x: right_x + ox - round / 2.0,
            y: cluster_y + oy - round / 2.0,
            width: round,
            height: round,
        });
    }

    // Select under the d-pad side, Start under the buttons; side by side in
    // the middle under the picture when there's room (with the menu button
    // between them when the controls are under the picture, and the Analog
    // button between them beside it).
    let pill_xs = if pills_middle && sticks {
        let off = pill_w / 2.0 + analog / 2.0 + 0.2 * u;
        (w / 2.0 - off, w / 2.0 + off)
    } else if pills_under {
        (w / 2.0 - pill_w * 0.64, w / 2.0 + pill_w * 0.64)
    } else if beside {
        (left_x, right_x)
    } else {
        let off = (pill_w + menu_w) / 2.0 + 0.25 * u;
        (w / 2.0 - off, w / 2.0 + off)
    };
    for (b, cx) in [(Button::Select, pill_xs.0), (Button::Start, pill_xs.1)] {
        if has(b) {
            out.push(Control {
                kind: Kind::Pill,
                button: b,
                hotkey: None,
                label: label(b),
                x: cx - pill_w / 2.0,
                y: pills_y - pill_h / 2.0,
                width: pill_w,
                height: pill_h,
            });
        }
    }

    if sticks {
        for (b, cx) in [(Button::L3, left_x + stick_dx), (Button::R3, right_x - stick_dx)] {
            out.push(Control {
                kind: Kind::Stick,
                button: b,
                hotkey: None,
                label: label(b),
                x: cx - stick / 2.0,
                y: stick_y - stick / 2.0,
                width: stick,
                height: stick,
            });
        }
        if has(Button::Analog) {
            // Between Select and Start, or above the menu button between
            // them under the picture.
            let ay = if pills_middle {
                pills_y
            } else {
                pills_y - pill_h / 2.0 - 0.3 * u - analog / 2.0
            };
            out.push(Control {
                kind: Kind::Round,
                button: Button::Analog,
                hotkey: None,
                label: label(Button::Analog),
                x: w / 2.0 - analog / 2.0,
                y: ay - analog / 2.0,
                width: analog,
                height: analog,
            });
        }
    }

    // Shoulders along the top corners; L2 and R2, where there are, beside
    // them toward the middle.
    // Narrower if four don't fit across.
    let (sh_w, sh_h) = ((2.0 * u).min((w - 1.2 * u) / 4.0), 0.7 * u);
    for (b, left, inner) in [
        (Button::L1, true, 0.0),
        (Button::R1, false, 0.0),
        (Button::L2, true, sh_w + 0.2 * u),
        (Button::R2, false, sh_w + 0.2 * u),
    ] {
        if has(b) {
            out.push(Control {
                kind: Kind::Shoulder,
                button: b,
                hotkey: None,
                label: label(b),
                x: if left { 0.3 * u + inner } else { w - 0.3 * u - sh_w - inner },
                y: 0.3 * u,
                width: sh_w,
                height: sh_h,
            });
        }
    }

    // Rewind and fast-forward, held like the triggers: tabs in the top
    // corners beside the picture (under the shoulders if there are any), or
    // pills at the ends of the Select and Start row under it. Their labels
    // name their icons.
    let shoulders = has(Button::L1) || has(Button::R1);
    let mut tab_bottom = 0.0;
    for (action, label, left) in [
        (Action::Rewind, "rewind", true),
        (Action::FastForward, "fast-forward", false),
    ] {
        let (kind, x, y, width, height) = if !beside {
            let x = if left { 0.3 * u } else { w - 0.3 * u - pill_w };
            (Kind::Pill, x, pills_y - pill_h / 2.0, pill_w, pill_h)
        } else if shoulders {
            let x = if left { 0.3 * u } else { w - 0.3 * u - tab_w };
            (Kind::Tab, x, 0.6 * u + sh_h, tab_w, tab_h)
        } else {
            (
                Kind::Tab,
                if left { 0.0 } else { w - tab_w },
                0.0,
                tab_w,
                tab_h,
            )
        };
        tab_bottom = y + height;
        out.push(Control {
            kind,
            button: Button::Home,
            hotkey: Some(action),
            label: label.into(),
            x,
            y,
            width,
            height,
        });
    }

    // The menu button: over the picture's middle when there's room above
    // it, under the rewind tab when there isn't, or between Select and
    // Start under the picture.
    let (mx, my) = if !beside {
        (w / 2.0, pills_y)
    } else if frame.1 >= menu_h + 0.25 * u {
        (w / 2.0, frame.1 / 2.0)
    } else {
        let below = if shoulders { tab_bottom } else { tab_h };
        (left_x, below + 0.3 * u + menu_h / 2.0)
    };
    out.push(Control {
        kind: Kind::Menu,
        button: Button::Home,
        hotkey: Some(Action::Quit),
        label: "pause".into(),
        x: mx - menu_w / 2.0,
        y: my - menu_h / 2.0,
        width: menu_w,
        height: menu_h,
    });
    out
}

/// Whether a control is rewind or fast-forward, which can be turned off.
pub fn is_speed_button(c: &Control) -> bool {
    matches!(c.hotkey, Some(Action::Rewind | Action::FastForward))
}

/// The name a control's place is saved under: `dpad`, the hotkey's
/// name (`rewind`), or the button.
pub fn key(c: &Control) -> String {
    match (c.kind, c.hotkey) {
        (Kind::DPad, _) => "dpad".into(),
        (_, Some(action)) => action.name().into(),
        _ => format!("{:?}", c.button),
    }
}

/// Apply the player's arrangement: every control `scale` times its size
/// around its center, and those in `moved` centered there instead (as
/// shares of the window's width and height). All stay on screen.
pub fn arrange(
    controls: &mut [Control],
    scale: f32,
    moved: &BTreeMap<String, [f32; 2]>,
    window: (f32, f32),
) {
    for c in controls {
        let (mut cx, mut cy) = c.center();
        if let Some([fx, fy]) = moved.get(&key(c)) {
            (cx, cy) = (fx * window.0, fy * window.1);
        }
        c.width *= scale;
        c.height *= scale;
        place(c, cx, cy, window);
    }
}

/// Center `c` at (cx, cy), kept on screen.
pub fn place(c: &mut Control, cx: f32, cy: f32, window: (f32, f32)) {
    c.x = (cx - c.width / 2.0).clamp(0.0, (window.0 - c.width).max(0.0));
    c.y = (cy - c.height / 2.0).clamp(0.0, (window.1 - c.height).max(0.0));
}

/// The control a finger at (x, y) is on, if any.
pub fn hit(controls: &[Control], x: f32, y: f32) -> Option<usize> {
    hit_where(controls, x, y, |_| true)
}

/// The control among those `which` allows that a finger at (x, y) is
/// nearest the middle of, so overlapping hit areas don't press two.
fn hit_where(controls: &[Control], x: f32, y: f32, which: impl Fn(&Control) -> bool) -> Option<usize> {
    controls
        .iter()
        .enumerate()
        .filter(|(_, c)| which(c))
        .filter_map(|(i, c)| reach(c, x, y).map(|d| (i, d)))
        .min_by(|a, b| a.1.total_cmp(&b.1))
        .map(|(i, _)| i)
}

/// What fingers at `touches` (by id, in logical pixels) do: the buttons
/// they press, the sticks they push, the hotkeys they hold, and how each
/// control looks. `fingers` keeps which stick each finger has, from one
/// call to the next; start it afresh when the controls are laid out again.
pub fn press(controls: &[Control], touches: &[(u64, f32, f32)], fingers: &mut Fingers) -> Touched {
    let mut state = InputState::default();
    let mut hotkeys = Vec::new();
    let mut looks = vec![Pressed::default(); controls.len()];
    let mut now = BTreeMap::new();
    for &(id, tx, ty) in touches {
        // A finger takes a stick it lands on, and keeps it.
        let stick = match fingers.0.get(&id) {
            Some(had) => had.filter(|&i| i < controls.len()),
            None => hit(controls, tx, ty).filter(|&i| controls[i].kind == Kind::Stick),
        };
        now.insert(id, stick);
        if let Some(i) = stick {
            let c = &controls[i];
            let (cx, cy) = c.center();
            let (x, y) = stick_tilt(tx - cx, ty - cy, c.width / 2.0);
            if c.button == Button::R3 {
                state.right_stick = (x, y);
            } else {
                state.left_stick = (x, y);
            }
            looks[i] = Pressed { on: true, dx: x, dy: y };
            continue;
        }
        // Any other finger presses what it's on, but never a stick.
        let Some(i) = hit_where(controls, tx, ty, |c| c.kind != Kind::Stick) else {
            continue;
        };
        let c = &controls[i];
        if c.kind == Kind::DPad {
            let (cx, cy) = c.center();
            let (dx, dy) = dpad_direction(tx - cx, ty - cy, c.width / 2.0);
            if dx < 0.0 {
                state.set(Button::Left, true);
            }
            if dx > 0.0 {
                state.set(Button::Right, true);
            }
            if dy < 0.0 {
                state.set(Button::Up, true);
            }
            if dy > 0.0 {
                state.set(Button::Down, true);
            }
            if dx != 0.0 || dy != 0.0 {
                looks[i] = Pressed { on: true, dx, dy };
            }
        } else if let Some(action) = c.hotkey {
            if !hotkeys.contains(&action) {
                hotkeys.push(action);
            }
            looks[i].on = true;
        } else {
            state.set(c.button, true);
            looks[i].on = true;
        }
    }
    fingers.0 = now;
    Touched {
        state,
        hotkeys,
        looks,
    }
}

/// How far a stick is pushed by a finger at (dx, dy) from its middle: all
/// the way at three quarters of its radius (a thumb needn't reach its edge),
/// and no further, in any direction.
fn stick_tilt(dx: f32, dy: f32, radius: f32) -> (f32, f32) {
    let full = radius * 0.75;
    let (x, y) = (dx / full, dy / full);
    let m = (x * x + y * y).sqrt();
    if m > 1.0 { (x / m, y / m) } else { (x, y) }
}

/// How far a touch is from the control's center, as a share of its size,
/// if it's within reach.
fn reach(c: &Control, tx: f32, ty: f32) -> Option<f32> {
    let (cx, cy) = c.center();
    let (hw, hh) = (c.width / 2.0, c.height / 2.0);
    let (nx, ny) = ((tx - cx) / hw, (ty - cy) / hh);
    let inside = match c.kind {
        Kind::Round | Kind::DPad | Kind::Stick => (nx * nx + ny * ny).sqrt() <= 1.0 + SLOP,
        Kind::Pill | Kind::Shoulder | Kind::Tab | Kind::Menu => {
            nx.abs() <= 1.0 + SLOP && ny.abs() <= 1.0 + SLOP * 2.0
        }
    };
    inside.then(|| (nx * nx + ny * ny).sqrt())
}

/// The direction of a touch at (dx, dy) from the d-pad's center: eight ways,
/// with a dead spot in the middle.
fn dpad_direction(dx: f32, dy: f32, radius: f32) -> (f32, f32) {
    if (dx * dx + dy * dy).sqrt() < radius * 0.2 {
        return (0.0, 0.0);
    }
    // Eight 45Â° sectors, starting with right.
    let angle = dy.atan2(dx).to_degrees();
    let sector = ((angle + 22.5).rem_euclid(360.0) / 45.0) as i32;
    match sector {
        0 => (1.0, 0.0),
        1 => (1.0, 1.0),
        2 => (0.0, 1.0),
        3 => (-1.0, 1.0),
        4 => (-1.0, 0.0),
        5 => (-1.0, -1.0),
        6 => (0.0, -1.0),
        _ => (1.0, -1.0),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const GB: &[(Button, &str)] = &[
        (Button::Up, "Up"),
        (Button::Down, "Down"),
        (Button::Left, "Left"),
        (Button::Right, "Right"),
        (Button::East, "A"),
        (Button::South, "B"),
        (Button::Select, "Select"),
        (Button::Start, "Start"),
    ];

    fn find(controls: &[Control], b: Button) -> &Control {
        controls.iter().find(|c| c.button == b).unwrap()
    }

    fn center_of(c: &Control) -> (f32, f32) {
        c.center()
    }

    /// Fingers put down at these places, each new.
    fn tap(c: &[Control], at: &[(f32, f32)]) -> Touched {
        let touches: Vec<_> = at.iter().enumerate().map(|(i, &(x, y))| (i as u64, x, y)).collect();
        press(c, &touches, &mut Fingers::default())
    }

    const PS1: &[(Button, &str)] = &[
        (Button::Up, "Up"),
        (Button::Down, "Down"),
        (Button::Left, "Left"),
        (Button::Right, "Right"),
        (Button::South, "Cross"),
        (Button::East, "Circle"),
        (Button::West, "Square"),
        (Button::North, "Triangle"),
        (Button::L1, "L1"),
        (Button::R1, "R1"),
        (Button::L2, "L2"),
        (Button::R2, "R2"),
        (Button::L3, "L3"),
        (Button::R3, "R3"),
        (Button::Analog, "Analog"),
        (Button::Start, "Start"),
        (Button::Select, "Select"),
    ];

    fn overlap(a: &Control, b: &Control) -> bool {
        a.x < b.x + b.width && b.x < a.x + a.width && a.y < b.y + b.height && b.y < a.y + a.height
    }

    fn round_overlap(a: &Control, b: &Control) -> bool {
        let ((ax, ay), (bx, by)) = (a.center(), b.center());
        ((ax - bx).powi(2) + (ay - by).powi(2)).sqrt() < (a.width + b.width) / 2.0
    }

    #[test]
    fn a_dualshock_has_its_sticks_inward_and_below() {
        // A phone, the picture beside the controls; the Retroid (853 × 480,
        // the picture over them); a phone held upright.
        for (window, frame) in [
            ((915.0, 412.0), (183.0, 0.0, 549.0, 412.0)),
            ((853.0, 480.0), (107.0, 0.0, 640.0, 480.0)),
            ((400.0, 800.0), (0.0, 40.0, 400.0, 300.0)),
        ] {
            let c = layout(PS1, window, frame);
            let (l3, r3) = (find(&c, Button::L3), find(&c, Button::R3));
            assert_eq!((l3.kind, r3.kind), (Kind::Stick, Kind::Stick));
            let (dpad, cross) = (find(&c, Button::Up), find(&c, Button::South));
            assert!(l3.center().0 >= dpad.center().0 && l3.center().1 > dpad.center().1, "{window:?}: {l3:?}");
            assert!(r3.center().0 <= find(&c, Button::East).center().0 && r3.center().1 > cross.center().1, "{window:?}: {r3:?}");
            let analog = find(&c, Button::Analog);
            assert!(analog.x >= l3.x + l3.width && analog.x + analog.width <= r3.x, "{window:?}: between the sticks");
            for (i, a) in c.iter().enumerate() {
                assert!(a.x >= 0.0 && a.y >= 0.0 && a.x + a.width <= window.0 && a.y + a.height <= window.1, "{window:?}: {a:?} on screen");
                for b in &c[i + 1..] {
                    let hits = if matches!(a.kind, Kind::Round | Kind::DPad | Kind::Stick) && matches!(b.kind, Kind::Round | Kind::DPad | Kind::Stick) {
                        round_overlap(a, b)
                    } else {
                        overlap(a, b)
                    };
                    assert!(!hits, "{window:?}: {a:?} and {b:?}");
                }
            }
        }
    }

    #[test]
    fn a_finger_keeps_the_stick_it_landed_on() {
        let c = layout(PS1, (853.0, 480.0), (107.0, 0.0, 640.0, 480.0));
        let l3 = find(&c, Button::L3);
        let (cx, cy) = l3.center();
        let r = l3.width / 2.0;
        let mut fingers = Fingers::default();
        // A little up and to the right: pushed partway, no button pressed.
        let t = press(&c, &[(7, cx + r * 0.3, cy - r * 0.3)], &mut fingers);
        let (x, y) = t.state.left_stick;
        assert!((x - 0.4).abs() < 0.01 && (y + 0.4).abs() < 0.01, "{x} {y}");
        assert_eq!(t.state.right_stick, (0.0, 0.0));
        assert_eq!(t.state.bits(), 0, "the stick isn't L3");
        // Dragged far off, over the d-pad: still the stick, all the way
        // toward it, and the d-pad isn't pressed.
        let dpad = find(&c, Button::Up).center();
        let t = press(&c, &[(7, dpad.0 + 1.0, dpad.1 + 1.0)], &mut fingers);
        let (x, y) = t.state.left_stick;
        let (tx, ty) = (dpad.0 + 1.0 - cx, dpad.1 + 1.0 - cy);
        let toward = (x * tx + y * ty) / (tx * tx + ty * ty).sqrt();
        assert!((x * x + y * y).sqrt() > 0.99 && toward > 0.99, "{x} {y}");
        assert_eq!(t.state.bits(), 0);
        // Lifted, and a new finger on the d-pad presses it.
        let t = press(&c, &[], &mut fingers);
        assert_eq!(t.state, InputState::default());
        let t = press(&c, &[(8, dpad.0 - r, dpad.1)], &mut fingers);
        assert!(t.state.is_pressed(Button::Left));
        // A finger that slides onto a stick from elsewhere doesn't take it.
        let t = press(&c, &[(8, cx, cy)], &mut fingers);
        assert_eq!(t.state, InputState::default());

        // The right stick, and the Analog button.
        let r3 = find(&c, Button::R3).center();
        let analog = find(&c, Button::Analog).center();
        let t = tap(&c, &[(r3.0, r3.1 + r), analog]);
        assert_eq!(t.state.right_stick, (0.0, 1.0));
        assert!(t.state.is_pressed(Button::Analog));
        assert_eq!(key(find(&c, Button::R3)), "R3");
    }

    #[test]
    fn a_landscape_screen_puts_the_controls_beside_the_picture() {
        // 960 Ã 540 with a 600-wide picture in the middle.
        let c = layout(GB, (960.0, 540.0), (180.0, 0.0, 600.0, 540.0));
        assert_eq!(
            c.len(),
            8,
            "d-pad, A, B, Select, Start, rewind, fast-forward, menu"
        );
        let dpad = find(&c, Button::Up);
        assert!(dpad.x + dpad.width <= 180.0, "left of the picture");
        for b in [Button::East, Button::South] {
            assert!(find(&c, b).x >= 780.0, "right of the picture");
        }
        // A sits higher and further right than B.
        let (a, b) = (find(&c, Button::East), find(&c, Button::South));
        assert!(a.x > b.x && a.y < b.y);
        assert_eq!(a.label, "A");
    }

    #[test]
    fn l2_and_r2_sit_beside_l1_and_r1() {
        let ps1 = [(Button::South, "Cross"), (Button::L1, "L1"), (Button::R1, "R1"), (Button::L2, "L2"), (Button::R2, "R2")];
        let c = layout(&ps1, (960.0, 540.0), (180.0, 0.0, 600.0, 540.0));
        let (l1, l2) = (find(&c, Button::L1), find(&c, Button::L2));
        let (r1, r2) = (find(&c, Button::R1), find(&c, Button::R2));
        assert_eq!((l2.y, r2.y), (l1.y, r1.y), "on the same row");
        assert!(l2.x >= l1.x + l1.width && r2.x + r2.width <= r1.x, "inside, not over them");
        assert_eq!((l2.label.as_str(), r2.label.as_str()), ("L2", "R2"));
    }

    #[test]
    fn a_portrait_screen_puts_them_under_the_picture() {
        let c = layout(GB, (400.0, 800.0), (0.0, 40.0, 400.0, 360.0));
        for ctl in &c {
            assert!(ctl.y >= 400.0, "{ctl:?} is under the picture");
            assert!(
                ctl.x >= 0.0 && ctl.x + ctl.width <= 400.0,
                "{ctl:?} is on screen"
            );
        }
    }

    #[test]
    fn fingers_press_what_they_touch() {
        let c = layout(GB, (960.0, 540.0), (180.0, 0.0, 600.0, 540.0));
        let a = center_of(find(&c, Button::East));
        let Touched { state, looks, .. } = tap(&c, &[a]);
        assert!(state.is_pressed(Button::East) && !state.is_pressed(Button::South));
        assert!(looks.iter().filter(|p| p.on).count() == 1);

        // Two fingers: up-left on the d-pad, and Start.
        let dpad = find(&c, Button::Up);
        let (cx, cy) = center_of(dpad);
        let r = dpad.width / 2.0;
        let start = center_of(find(&c, Button::Start));
        let Touched { state, .. } = tap(&c, &[(cx - r * 0.5, cy - r * 0.5), start]);
        for b in [Button::Up, Button::Left, Button::Start] {
            assert!(state.is_pressed(b), "{b:?}");
        }
        assert!(!state.is_pressed(Button::Down) && !state.is_pressed(Button::Right));

        // The middle of the d-pad and empty screen press nothing.
        let Touched { state, .. } = tap(&c, &[(cx, cy), (480.0, 270.0)]);
        assert_eq!(state, InputState::default());

        // Rewind is held, not pressed: it's no game button.
        let rewind = c.iter().find(|c| c.hotkey == Some(Action::Rewind)).unwrap();
        assert!(rewind.x < 180.0 && rewind.y < 100.0, "top left");
        let t = tap(&c, &[center_of(rewind), a]);
        assert_eq!(t.hotkeys, [Action::Rewind]);
        assert!(t.state.is_pressed(Button::East) && !t.state.is_pressed(Button::Home));
        assert_eq!(key(rewind), "rewind");
    }

    #[test]
    fn arrangements_move_and_scale_controls_on_screen() {
        let window = (960.0, 540.0);
        let mut c = layout(GB, window, (180.0, 0.0, 600.0, 540.0));
        let before = find(&c, Button::Start).clone();
        let moved = BTreeMap::from([
            ("East".to_string(), [0.5, 0.5]),
            ("Select".to_string(), [0.0, 1.0]),
        ]);
        arrange(&mut c, 1.5, &moved, window);
        let a = find(&c, Button::East);
        assert_eq!(a.center(), (480.0, 270.0));
        // Pushed back on screen from the corner.
        let select = find(&c, Button::Select);
        assert_eq!((select.x, select.y + select.height), (0.0, 540.0));
        // Not moved, but bigger around the same center.
        let start = find(&c, Button::Start);
        assert_eq!(start.width, before.width * 1.5);
        let (moved, was) = (start.center(), before.center());
        assert!((moved.0 - was.0).abs() < 0.01 && (moved.1 - was.1).abs() < 0.01);
        assert_eq!(key(find(&c, Button::Up)), "dpad");
    }

    #[test]
    fn the_design_boards_phone_matches_it() {
        // TouchControls.dc.html: 915 x 412, the picture at 297, 50.
        let c = layout(GB, (915.0, 412.0), (297.0, 50.0, 320.0, 288.0));
        let near = |a: f32, b: f32| (a - b).abs() <= 8.0;
        let dpad = find(&c, Button::Up);
        assert!(near(dpad.width, 156.0) && near(dpad.x, 54.0), "{dpad:?}");
        let a = find(&c, Button::East);
        assert!(
            near(a.width, 72.0) && near(a.x, 800.0) && near(a.y, 180.0),
            "{a:?}"
        );
        let b = find(&c, Button::South);
        assert!(near(b.x, 704.0) && near(b.y, 236.0), "{b:?}");
        // Select and Start under the picture, in the middle.
        let (select, start) = (find(&c, Button::Select), find(&c, Button::Start));
        assert!(near(select.x, 362.0) && near(start.x, 470.0) && near(select.y, 360.0));
        // Tabs in the corners, the menu over the picture.
        let tab = |a| c.iter().find(|c| c.hotkey == Some(a)).unwrap();
        let rewind = tab(Action::Rewind);
        assert_eq!((rewind.kind, rewind.x, rewind.y), (Kind::Tab, 0.0, 0.0));
        assert!(near(rewind.width, 120.0) && near(rewind.height, 44.0));
        let ff = tab(Action::FastForward);
        assert_eq!(ff.x + ff.width, 915.0);
        let menu = tab(Action::Quit);
        assert_eq!(
            c.last().unwrap().kind,
            Kind::Menu,
            "the menu button comes last"
        );
        assert!(
            near(menu.x, 433.0) && menu.y + menu.height < 50.0,
            "{menu:?}"
        );
    }

    #[test]
    fn dpad_directions_go_eight_ways() {
        assert_eq!(dpad_direction(10.0, 0.0, 10.0), (1.0, 0.0));
        assert_eq!(dpad_direction(0.0, -10.0, 10.0), (0.0, -1.0));
        assert_eq!(dpad_direction(-7.0, 7.0, 10.0), (-1.0, 1.0));
        assert_eq!(dpad_direction(0.5, 0.5, 10.0), (0.0, 0.0));
    }

    #[test]
    fn a_mat_fits_with_the_controller() {
        let names: Vec<(Button, &str)> = GB.iter().copied().chain(Button::MAT.map(|b| (b, ""))).collect();
        // The Retroid, a phone both ways, a tablet both ways.
        for (window, frame) in [
            ((853.0, 480.0), (152.0, 0.0, 549.0, 480.0)),
            ((915.0, 412.0), (222.0, 0.0, 471.0, 412.0)),
            ((400.0, 800.0), (0.0, 0.0, 400.0, 350.0)),
            ((1024.0, 768.0), (73.0, 0.0, 878.0, 768.0)),
            ((768.0, 1024.0), (0.0, 0.0, 768.0, 672.0)),
        ] {
            let c = layout(&names, window, frame);
            assert_eq!(c.len(), 20);
            for (i, a) in c.iter().enumerate() {
                assert!(a.x >= 0.0 && a.y >= 0.0 && a.x + a.width <= window.0 && a.y + a.height <= window.1, "{window:?}: {a:?} on screen");
                for b in &c[i + 1..] {
                    let round = |k| matches!(k, Kind::Round | Kind::DPad);
                    let hits = if round(a.kind) && round(b.kind) { round_overlap(a, b) } else { overlap(a, b) };
                    assert!(!hits, "{window:?}: {a:?} and {b:?}");
                }
            }
            let (first, last) = (find(&c, Button::Mat1), find(&c, Button::Mat12));
            assert!(first.x < last.x && first.y < last.y && first.width >= 44.0, "{window:?}: {first:?}");
            let t = tap(&c, &[first.center(), last.center()]);
            assert!(t.state.is_pressed(Button::Mat1) && t.state.is_pressed(Button::Mat12));
        }
    }
}
