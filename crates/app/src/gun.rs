//! Aiming a light gun, for a game that has one plugged in: with the mouse
//! and its left button, a finger on the picture, or a controller's right
//! stick and R1, which move and fire a crosshair.

use std::collections::BTreeSet;
use std::time::{Duration, Instant};

use tessera_core::Gun;

use crate::touch::Rect;

/// Games look at the trigger once a frame, so a quicker click still lasts
/// this long.
const SHORTEST_PULL: Duration = Duration::from_millis(50);
/// How long the stick, pushed all the way, takes to cross the picture.
const CROSSING: f32 = 1.2;

/// What the player aims with, all in the same pixels as the picture.
pub struct Aim<'a> {
    pub picture: Rect,
    /// Where the mouse is, and whether its left button is down.
    pub mouse: Option<(f32, f32, bool)>,
    /// How far the mouse went, while it's held for a game with a pointer of
    /// its own.
    pub moved: Option<(f32, f32)>,
    /// The fingers on the screen, by id.
    pub fingers: &'a [(u64, f32, f32)],
    pub stick: (f32, f32),
    /// The controller's trigger.
    pub button: bool,
}

#[derive(Default)]
pub struct Aiming {
    at: Option<(f32, f32)>,
    /// The stick aims, so the player needs to see where.
    crosshair: bool,
    /// Where the held mouse has gone, past the picture's edges too: only
    /// the way from one place to the next counts. Kept through a pause.
    held: Option<(f32, f32)>,
    mouse: Option<(f32, f32, bool)>,
    /// The mouse button or finger that's firing. One already down when the
    /// game starts, or on the on-screen gamepad, isn't.
    clicking: bool,
    finger: Option<u64>,
    fingers: BTreeSet<u64>,
    button: bool,
    fired: Option<Instant>,
    last: Option<Instant>,
}

impl Aiming {
    /// Where to draw the crosshair, as shares of the picture.
    pub fn crosshair(&self) -> Option<(f32, f32)> {
        self.at.filter(|_| self.crosshair)
    }

    /// The gun now. Called every poll, with `playing` off outside a game
    /// that has one; `on_control` says whether a point is on the on-screen
    /// gamepad.
    pub fn update(&mut self, aim: &Aim, playing: bool, on_control: impl Fn(f32, f32) -> bool, now: Instant) -> Gun {
        let (left, top, width, height) = aim.picture;
        let share = |x: f32, y: f32| {
            let (x, y) = ((x - left) / width, (y - top) / height);
            ((0.0..1.0).contains(&x) && (0.0..1.0).contains(&y)).then_some((x, y))
        };
        let since = self.last.replace(now).map_or(0.0, |t| (now - t).as_secs_f32().min(0.05));
        let mouse = std::mem::replace(&mut self.mouse, aim.mouse);
        let fingers = std::mem::replace(&mut self.fingers, aim.fingers.iter().map(|f| f.0).collect());
        let button = std::mem::replace(&mut self.button, aim.button);
        if !playing || width <= 0.0 || height <= 0.0 {
            *self = Self {
                held: self.held,
                mouse: self.mouse,
                fingers: std::mem::take(&mut self.fingers),
                button: self.button,
                last: self.last,
                ..Self::default()
            };
            return Gun::default();
        }

        let mut fire = false;
        if let Some((x, y, down)) = aim.mouse {
            let before = mouse.unwrap_or((x, y, down));
            let pressed = down && !before.2;
            self.clicking = down && (self.clicking || pressed);
            fire |= pressed;
            if let Some((right, down)) = aim.moved {
                let (x, y) = self.held.unwrap_or((0.5, 0.5));
                self.held = Some((x + right / width, y + down / height));
                if pressed || (right, down) != (0.0, 0.0) || self.at.is_none() {
                    (self.at, self.crosshair) = (self.held, false);
                }
            } else if pressed || (before.0, before.1) != (x, y) {
                (self.at, self.crosshair) = (share(x, y), false);
            }
        }
        self.finger = self.finger.filter(|id| self.fingers.contains(id));
        if let Some(&(id, ..)) = aim.fingers.iter().find(|&&(id, x, y)| !fingers.contains(&id) && !on_control(x, y)) {
            self.finger = Some(id);
            fire = true;
        }
        if let Some(&(_, x, y)) = aim.fingers.iter().find(|f| Some(f.0) == self.finger) {
            (self.at, self.crosshair) = (share(x, y), false);
        }
        let pulled = aim.button && !button;
        if aim.stick != (0.0, 0.0) || pulled && !self.crosshair {
            // From the middle, if nothing was aimed at. As fast down as
            // across.
            let (x, y) = self.at.unwrap_or((0.5, 0.5));
            let far = since / CROSSING;
            self.at = Some((
                (x + aim.stick.0 * far).clamp(0.0, 0.999),
                (y + aim.stick.1 * far * width / height).clamp(0.0, 0.999),
            ));
            self.crosshair = true;
        }
        if fire || pulled {
            self.fired = Some(now);
        }
        let held = self.clicking || self.finger.is_some() || aim.button;
        Gun { at: self.at, trigger: held || self.fired.is_some_and(|t| now - t < SHORTEST_PULL) }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const AIM: Aim = Aim { picture: (100.0, 0.0, 400.0, 200.0), mouse: None, moved: None, fingers: &[], stick: (0.0, 0.0), button: false };

    fn at(start: Instant, ms: u64) -> Instant {
        start + Duration::from_millis(ms)
    }

    #[test]
    fn a_click_fires_where_the_mouse_is_for_long_enough() {
        let (mut a, t) = (Aiming::default(), Instant::now());
        let mut go = |mouse, ms| a.update(&Aim { mouse: Some(mouse), ..AIM }, true, |_, _| false, at(t, ms));
        assert_eq!(go((200.0, 100.0, false), 0), Gun::default());
        assert_eq!(go((300.0, 50.0, true), 5), Gun { at: Some((0.5, 0.25)), trigger: true });
        assert!(go((300.0, 50.0, false), 10).trigger, "a quick click lasts");
        assert_eq!(go((300.0, 50.0, false), 80), Gun { at: Some((0.5, 0.25)), trigger: false });
        // Beside the picture is off the screen.
        assert_eq!(go((50.0, 50.0, true), 90), Gun { at: None, trigger: true });
        assert_eq!(a.crosshair(), None);
    }

    #[test]
    fn a_held_mouse_goes_past_the_edge_and_on_after_a_pause() {
        let (mut a, t) = (Aiming::default(), Instant::now());
        let mut go = |moved, playing, ms| a.update(&Aim { mouse: Some((0.0, 0.0, false)), moved: Some(moved), ..AIM }, playing, |_, _| false, at(t, ms)).at;
        assert_eq!(go((0.0, 0.0), true, 0), Some((0.5, 0.5)));
        assert_eq!(go((-400.0, 50.0), true, 5), Some((-0.5, 0.75)));
        assert_eq!(go((0.0, 0.0), false, 10), None);
        assert_eq!(go((40.0, 0.0), true, 15), Some((-0.4, 0.75)));
    }

    #[test]
    fn a_click_that_started_the_game_doesnt_fire() {
        let (mut a, t) = (Aiming::default(), Instant::now());
        let aim = Aim { mouse: Some((200.0, 100.0, true)), fingers: &[(1, 200.0, 100.0)], button: true, ..AIM };
        a.update(&aim, false, |_, _| false, t);
        let gun = a.update(&Aim { button: false, ..aim }, true, |_, _| false, at(t, 5));
        assert!(!gun.trigger);
    }

    #[test]
    fn fingers_on_the_gamepad_dont_fire() {
        let (mut a, t) = (Aiming::default(), Instant::now());
        let mut go = |fingers: &[(u64, f32, f32)], ms| a.update(&Aim { fingers, ..AIM }, true, |x, _| x < 150.0, at(t, ms));
        assert!(!go(&[(1, 120.0, 10.0)], 0).trigger);
        // One sliding off it doesn't either, but another finger does.
        assert!(!go(&[(1, 300.0, 10.0)], 10).trigger);
        assert_eq!(go(&[(1, 300.0, 10.0), (2, 200.0, 150.0)], 20), Gun { at: Some((0.25, 0.75)), trigger: true });
        // Lifted, the gun stays where it pointed while the game looks.
        assert_eq!(go(&[], 100), Gun { at: Some((0.25, 0.75)), trigger: false });
    }

    #[test]
    fn the_stick_moves_a_crosshair_within_the_picture() {
        let (mut a, t) = (Aiming::default(), Instant::now());
        let mut go = |stick, button, ms| a.update(&Aim { stick, button, ..AIM }, true, |_, _| false, at(t, ms));
        go((0.0, 0.0), false, 0);
        let gun = go((0.0, 0.0), true, 10);
        assert_eq!(gun, Gun { at: Some((0.5, 0.5)), trigger: true });
        for i in 0..200 {
            go((1.0, -1.0), false, 20 + i * 10);
        }
        assert_eq!(a.crosshair(), Some((0.999, 0.0)));
    }
}
