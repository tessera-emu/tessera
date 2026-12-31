//! Rebinding: what each control and hotkey is bound to, shown readably, and
//! changing it by pressing the new key or button.
//!
//! A system's controls are bound per system (`[input.systems.gb]`), over
//! the shared bindings, and may be kept in named profiles
//! (`[input.profiles."Couch".systems.gb]`); hotkeys are shared by every
//! system and profile.

use std::collections::{BTreeMap, HashSet};
use std::time::{Duration, Instant};

use tessera_core::Button;
use tessera_loader::SystemKind;
use tessera_session::{Action, Config, default_bindings, game_buttons_first};

/// How long a capture waits for the first press before giving up.
pub const CAPTURE_WAIT: Duration = Duration::from_secs(5);
/// Holding one button (or key) this long, alone, cancels a capture: a
/// controller has no Esc, and any of its buttons can be a binding.
pub const CAPTURE_HOLD: Duration = Duration::from_secs(2);

/// One rebindable row: the action and what to call it.
#[derive(Clone, Debug, PartialEq)]
pub struct Row {
    pub action: Action,
    pub label: String,
}

/// A system's buttons, named as its controller prints them.
pub fn control_rows(buttons: &[(Button, &str)]) -> Vec<Row> {
    buttons
        .iter()
        .filter_map(|(button, label)| {
            let action = Action::ALL
                .into_iter()
                .find(|a| a.button() == Some(*button))?;
            Some(Row {
                action,
                label: label.to_string(),
            })
        })
        .collect()
}

/// The hotkeys, with Fullscreen only where there's a window.
pub fn hotkey_rows(desktop: bool) -> Vec<Row> {
    let all: &[(Action, &str)] = &[
        (Action::Quit, "Menu"),
        (Action::SaveState, "Save state"),
        (Action::LoadState, "Load state"),
        (Action::NextSlot, "Next slot"),
        (Action::PrevSlot, "Previous slot"),
        (Action::Rewind, "Rewind (hold)"),
        (Action::FastForward, "Fast-forward (hold)"),
        (Action::FastForwardToggle, "Fast-forward on or off"),
        (Action::Screenshot, "Screenshot"),
        (Action::Pause, "Pause"),
        (Action::FrameAdvance, "Next frame (while paused)"),
        (Action::Reset, "Reset"),
        (Action::ShowFps, "FPS counter"),
        (Action::Fullscreen, "Fullscreen"),
    ];
    all.iter()
        .filter(|(a, _)| desktop || *a != Action::Fullscreen)
        .map(|(action, label)| Row {
            action: *action,
            label: label.to_string(),
        })
        .collect()
}

/// The heading a hotkey goes under.
pub fn hotkey_group(action: Action) -> &'static str {
    match action {
        Action::Quit => "",
        Action::SaveState | Action::LoadState | Action::NextSlot | Action::PrevSlot => "Save states",
        Action::Rewind | Action::FastForward | Action::FastForwardToggle => "Speed",
        _ => "While playing",
    }
}

/// What a hotkey does, for its help.
pub fn hotkey_help(action: Action) -> &'static str {
    match action {
        Action::Quit => "Opens the pause menu.",
        Action::SaveState => "Saves to the current slot.",
        Action::LoadState => "Loads the current slot.",
        Action::NextSlot => "Picks the next save slot.",
        Action::PrevSlot => "Picks the previous save slot.",
        Action::Rewind => "Runs the game backwards while held.",
        Action::FastForward => "Runs the game faster while held.",
        Action::FastForwardToggle => "Turns fast-forward on until you press it again.",
        Action::Screenshot => "Saves a picture of the game.",
        Action::Pause => "Pauses without opening the menu.",
        Action::FrameAdvance => "Runs one frame while the game is paused.",
        Action::Reset => "Starts the game again.",
        Action::ShowFps => "Steps the FPS counter: off, simple, advanced.",
        Action::Fullscreen => "Switches the window to fullscreen and back.",
        _ => "",
    }
}

/// Where a hotkey's key or button is a system's own button instead, for
/// its help: "On Sony PlayStation, the controller's L2 is the game's L2
/// instead."
pub fn taken_note(config: &Config, action: Action) -> String {
    let name = action.name();
    let mut notes = Vec::new();
    for kind in SystemKind::ALL {
        let info = kind.info();
        let all = config.bindings_for_system(info.id);
        let kept = game_buttons_first(all.clone(), info.buttons);
        for code in all.get(name).into_iter().flatten() {
            if kept.get(name).is_some_and(|k| k.contains(code)) {
                continue;
            }
            let label = info.buttons.iter().find_map(|(b, label)| {
                let a = Action::ALL.into_iter().find(|a| a.button() == Some(*b))?;
                all.get(a.name())?.contains(code).then_some(*label)
            });
            if let Some(label) = label {
                let code = describe_code(code);
                let code = match code.strip_prefix("Pad ") {
                    Some(button) => format!("the controller's {button}"),
                    None => code,
                };
                notes.push(format!("On {}, {code} is the game's {label} instead.", info.name));
            }
        }
    }
    notes.join(" ")
}

/// Bindings as the user reads them: "Z · Pad South", or "None".
pub fn describe(codes: &[String]) -> String {
    if codes.is_empty() {
        return "None".into();
    }
    let one = |code: &str| {
        code.split('+')
            .map(describe_code)
            .collect::<Vec<_>>()
            .join(" + ")
    };
    codes.iter().map(|c| one(c)).collect::<Vec<_>>().join(" · ")
}

/// One key or button as the user reads it: "Z", "Pad South".
pub fn describe_code(code: &str) -> String {
    let code = code.trim();
    if let Some(key) = code.strip_prefix("Key:") {
        return key.to_string();
    }
    let Some(pad) = code.strip_prefix("Pad:") else {
        return code.to_string();
    };
    let name = match pad {
        "DPadUp" => "Up",
        "DPadDown" => "Down",
        "DPadLeft" => "Left",
        "DPadRight" => "Right",
        "LeftShoulder" => "L1",
        "RightShoulder" => "R1",
        "LeftTrigger" => "L2",
        "RightTrigger" => "R2",
        "LeftStick" => "L3",
        "RightStick" => "R3",
        "Back" => "Select",
        "Guide" => "Home",
        other => other,
    };
    format!("Pad {name}")
}

/// Whose bindings: the shared ones (hotkeys, and every system's defaults),
/// or a system's own, in a profile (`None`: Default).
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Scope<'a> {
    Shared,
    System {
        id: &'a str,
        profile: Option<&'a str>,
    },
}

/// The system's own bindings in `scope`, over the shared ones.
fn own<'c>(config: &'c Config, scope: Scope) -> Option<&'c BTreeMap<String, Vec<String>>> {
    match scope {
        Scope::Shared => None,
        Scope::System { id, profile: None } => config.input.systems.get(id),
        Scope::System {
            id,
            profile: Some(p),
        } => config.input.profiles.get(p)?.systems.get(id),
    }
}

fn own_mut<'c>(
    config: &'c mut Config,
    scope: Scope,
) -> Option<&'c mut BTreeMap<String, BTreeMap<String, Vec<String>>>> {
    match scope {
        Scope::Shared => None,
        Scope::System { profile: None, .. } => Some(&mut config.input.systems),
        Scope::System {
            profile: Some(p), ..
        } => Some(&mut config.input.profiles.get_mut(p)?.systems),
    }
}

/// What `action` is bound to in `scope`.
pub fn bound(config: &Config, scope: Scope, action: Action) -> Vec<String> {
    own(config, scope)
        .and_then(|own| own.get(action.name()))
        .or_else(|| config.input.bindings.get(action.name()))
        .cloned()
        .unwrap_or_default()
}

/// Keyboard or controller: what a code (or a combo's first part) is.
fn kind(code: &str) -> &str {
    code.split(':').next().unwrap_or("")
}

/// Bind `code` to `action`, in place of what it had of the same kind (a
/// key replaces the keys, a controller button the buttons). Another of
/// `group` that had `code` loses it, and is returned, so one press
/// doesn't do two things.
pub fn bind(
    config: &mut Config,
    scope: Scope,
    group: &[Action],
    action: Action,
    code: &str,
) -> Option<Action> {
    let mut moved_from = None;
    for &other in group.iter().filter(|a| **a != action) {
        let mut codes = bound(config, scope, other);
        if codes.iter().any(|c| c == code) {
            codes.retain(|c| c != code);
            store(config, scope, other, codes);
            moved_from = Some(other);
        }
    }
    let mut codes = bound(config, scope, action);
    codes.retain(|c| kind(c) != kind(code));
    codes.push(code.to_string());
    store(config, scope, action, codes);
    moved_from
}

/// Put `action` back to its default: the shared binding for a system, or
/// Tessera's own for a shared one.
pub fn reset(config: &mut Config, scope: Scope, action: Action) {
    match scope {
        Scope::System { id, .. } => {
            if let Some(systems) = own_mut(config, scope)
                && let Some(own) = systems.get_mut(id)
            {
                own.remove(action.name());
                if own.is_empty() {
                    systems.remove(id);
                }
            }
        }
        Scope::Shared => {
            let codes = default_bindings().remove(action.name()).unwrap_or_default();
            config
                .input
                .bindings
                .insert(action.name().to_string(), codes);
        }
    }
}

fn store(config: &mut Config, scope: Scope, action: Action, codes: Vec<String>) {
    match scope {
        Scope::System { id, .. } => {
            if let Some(systems) = own_mut(config, scope) {
                systems
                    .entry(id.to_string())
                    .or_default()
                    .insert(action.name().to_string(), codes);
            }
        }
        Scope::Shared => {
            config
                .input
                .bindings
                .insert(action.name().to_string(), codes);
        }
    }
}

/// Make a profile from a system's bindings in `from`, and choose it for
/// the system. Its name is the first free "Profile 1", "Profile 2"….
pub fn new_profile(config: &mut Config, system_id: &str, from: Option<&str>) -> String {
    let name = (1..)
        .map(|n| format!("Profile {n}"))
        .find(|n| !config.input.profiles.contains_key(n))
        .unwrap();
    let copied = own(
        config,
        Scope::System {
            id: system_id,
            profile: from,
        },
    )
    .cloned();
    let profile = config.input.profiles.entry(name.clone()).or_default();
    if let Some(copied) = copied {
        profile.systems.insert(system_id.to_string(), copied);
    }
    config
        .input
        .use_profile
        .insert(system_id.to_string(), name.clone());
    name
}

/// Delete a profile; the systems that used it go back to Default.
pub fn delete_profile(config: &mut Config, name: &str) {
    config.input.profiles.remove(name);
    config.input.use_profile.retain(|_, p| p != name);
}

/// Choose the profile a system's games use (`None`: Default).
pub fn choose_profile(config: &mut Config, system_id: &str, name: Option<&str>) {
    match name {
        Some(name) => config
            .input
            .use_profile
            .insert(system_id.to_string(), name.to_string()),
        None => config.input.use_profile.remove(system_id),
    };
}

/// Waiting for the user to press what a row should be bound to.
pub struct Capture {
    /// The row being bound.
    pub row: usize,
    started: Instant,
    /// Held when the capture began (the press that started it): not taken
    /// until let go.
    ignore: HashSet<String>,
    /// What's been pressed since, in order.
    pressed: Vec<String>,
    /// When the first of them went down.
    first_at: Option<Instant>,
}

/// How a capture ended.
#[derive(Debug, PartialEq)]
pub enum Captured {
    /// The codes pressed, joined with `+` when several were held together.
    Bound(String),
    /// Nothing pressed in time.
    Canceled,
}

impl Capture {
    pub fn new<'a>(row: usize, held: impl IntoIterator<Item = &'a str>, now: Instant) -> Self {
        Self {
            row,
            started: now,
            ignore: held.into_iter().map(str::to_string).collect(),
            pressed: Vec::new(),
            first_at: None,
        }
    }

    /// Seconds left before it gives up, while nothing's been pressed.
    pub fn seconds_left(&self, now: Instant) -> u64 {
        CAPTURE_WAIT
            .saturating_sub(now - self.started)
            .as_secs_f32()
            .ceil() as u64
    }

    /// Follow what's held. It ends when everything pressed is let go: one
    /// code, or several held together for a combo.
    pub fn update<'a>(
        &mut self,
        held: impl IntoIterator<Item = &'a str>,
        now: Instant,
    ) -> Option<Captured> {
        let held: Vec<&str> = held.into_iter().collect();
        self.ignore.retain(|c| held.contains(&c.as_str()));
        for code in held
            .iter()
            .filter(|c| c.starts_with("Key:") || c.starts_with("Pad:"))
        {
            if !self.ignore.contains(*code) && !self.pressed.iter().any(|p| p == code) {
                // Esc gives up instead: pressed to back out, it would
                // otherwise become the binding.
                if *code == "Key:Escape" {
                    return Some(Captured::Canceled);
                }
                self.pressed.push(code.to_string());
                self.first_at.get_or_insert(now);
            }
        }
        // One button held alone, long enough: a way out with a controller.
        if self.pressed.len() == 1
            && self.first_at.is_some_and(|t| now - t >= CAPTURE_HOLD)
        {
            return Some(Captured::Canceled);
        }
        if !self.pressed.is_empty() && !self.pressed.iter().any(|p| held.contains(&p.as_str())) {
            return Some(Captured::Bound(self.pressed.join("+")));
        }
        if self.pressed.is_empty() && now - self.started >= CAPTURE_WAIT {
            return Some(Captured::Canceled);
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const GB: Scope = Scope::System {
        id: "gb",
        profile: None,
    };

    #[test]
    fn hotkeys_say_where_a_system_takes_their_button() {
        let c = Config::default();
        assert_eq!(
            taken_note(&c, Action::Rewind),
            "On Sony PlayStation, the controller's L2 is the game's L2 instead."
        );
        assert_eq!(taken_note(&c, Action::SaveState), "");
    }

    #[test]
    fn describes_keys_buttons_and_combos() {
        let codes = [
            "Key:Z".to_string(),
            "Pad:South".to_string(),
            "Pad:Back+Pad:North".to_string(),
        ];
        assert_eq!(describe(&codes), "Z · Pad South · Pad Select + Pad North");
        assert_eq!(describe(&[]), "None");
    }

    #[test]
    fn binding_replaces_the_same_kind_for_that_system_only() {
        let mut c = Config::default();
        let group = [Action::East, Action::South];
        bind(&mut c, GB, &group, Action::East, "Key:K");
        assert_eq!(bound(&c, GB, Action::East), ["Pad:East", "Key:K"]);
        // The shared binding and other systems keep theirs.
        assert_eq!(
            bound(&c, Scope::Shared, Action::East),
            ["Key:X", "Pad:East"]
        );
        assert_eq!(c.bindings_for_system("gb")["east"], ["Pad:East", "Key:K"]);

        reset(&mut c, GB, Action::East);
        assert_eq!(bound(&c, GB, Action::East), ["Key:X", "Pad:East"]);
        assert!(c.input.systems.is_empty(), "nothing left over");
    }

    #[test]
    fn a_code_moves_from_another_control() {
        let mut c = Config::default();
        let group = [Action::East, Action::South];
        // Z was B (South); now it's A.
        let moved = bind(&mut c, GB, &group, Action::East, "Key:Z");
        assert_eq!(moved, Some(Action::South));
        assert_eq!(bound(&c, GB, Action::South), ["Pad:South"]);
    }

    #[test]
    fn profiles_copy_and_keep_their_own() {
        let mut c = Config::default();
        bind(&mut c, GB, &[Action::East], Action::East, "Key:K");
        let name = new_profile(&mut c, "gb", None);
        assert_eq!(name, "Profile 1");
        assert_eq!(c.chosen_profile("gb"), Some("Profile 1"));
        let couch = Scope::System {
            id: "gb",
            profile: Some(&name),
        };
        assert_eq!(
            bound(&c, couch, Action::East),
            ["Pad:East", "Key:K"],
            "copied"
        );
        bind(&mut c, couch, &[Action::East], Action::East, "Key:J");
        assert_eq!(bound(&c, couch, Action::East), ["Pad:East", "Key:J"]);
        assert_eq!(
            bound(&c, GB, Action::East),
            ["Pad:East", "Key:K"],
            "Default keeps its own"
        );
        assert_eq!(new_profile(&mut c, "gb", None), "Profile 2");
        delete_profile(&mut c, "Profile 2");
        assert_eq!(c.chosen_profile("gb"), None, "back to Default");
    }

    #[test]
    fn hotkeys_reset_to_tessera_defaults() {
        let mut c = Config::default();
        bind(
            &mut c,
            Scope::Shared,
            &[Action::SaveState],
            Action::SaveState,
            "Key:F9",
        );
        // The key changes; the controller combo stays.
        let combo = "Pad:Back+Pad:RightShoulder";
        assert_eq!(
            bound(&c, Scope::Shared, Action::SaveState),
            [combo, "Key:F9"]
        );
        reset(&mut c, Scope::Shared, Action::SaveState);
        assert_eq!(
            bound(&c, Scope::Shared, Action::SaveState),
            ["Key:F5", combo]
        );
    }

    #[test]
    fn capture_skips_the_starting_press_and_takes_combos() {
        let t0 = Instant::now();
        let at = |ms| t0 + Duration::from_millis(ms);
        // A started it and is still held: not taken.
        let mut cap = Capture::new(0, ["Pad:South"], t0);
        assert_eq!(cap.update(["Pad:South"], at(100)), None);
        assert_eq!(cap.update([], at(200)), None);
        // Select, then North with it: a combo once both are let go.
        assert_eq!(cap.update(["Pad:Back"], at(300)), None);
        assert_eq!(cap.update(["Pad:Back", "Pad:North"], at(400)), None);
        assert_eq!(cap.update(["Pad:North"], at(500)), None);
        assert_eq!(
            cap.update([], at(600)),
            Some(Captured::Bound("Pad:Back+Pad:North".into()))
        );

        let mut cap = Capture::new(0, [], t0);
        assert_eq!(cap.seconds_left(at(1500)), 4);
        assert_eq!(cap.update([], at(5000)), Some(Captured::Canceled));

        // Esc backs out rather than being bound.
        let mut cap = Capture::new(0, [], t0);
        assert_eq!(
            cap.update(["Key:Escape"], at(100)),
            Some(Captured::Canceled)
        );

        // One button held for 2 s backs out; a combo held as long still binds.
        let mut cap = Capture::new(0, [], t0);
        assert_eq!(cap.update(["Pad:East"], at(100)), None);
        assert_eq!(cap.update(["Pad:East"], at(2000)), None);
        assert_eq!(cap.update(["Pad:East"], at(2100)), Some(Captured::Canceled));
        let mut cap = Capture::new(0, [], t0);
        assert_eq!(cap.update(["Pad:Back"], at(100)), None);
        assert_eq!(cap.update(["Pad:Back", "Pad:North"], at(500)), None);
        assert_eq!(cap.update(["Pad:Back", "Pad:North"], at(3000)), None);
        assert_eq!(
            cap.update([], at(3100)),
            Some(Captured::Bound("Pad:Back+Pad:North".into()))
        );
    }
}
