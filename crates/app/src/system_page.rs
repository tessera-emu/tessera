//! A system's own settings page, made from the options the system declares
//! ([`SettingDef`]), for all its games or for the game being played.

use tessera_core::{SettingDef, SettingKind};
use tessera_session::Config;

/// Whose settings a change goes to.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Scope<'a> {
    /// Every game of the system: `[systems.<id>]`.
    System(&'a str),
    /// One game, over its system's: `[games."<game>"]`.
    Game { system: &'a str, game: &'a str },
}

/// The value a game (or, without one, every game) gets, and whether the
/// game sets it itself.
pub fn value(config: &Config, scope: Scope, def: &SettingDef) -> (String, bool) {
    let (system, game) = match scope {
        Scope::System(id) => (id, None),
        Scope::Game { system, game } => (system, Some(game)),
    };
    if let Some(v) = game
        .and_then(|g| config.games.get(g))
        .and_then(|own| own.get(def.key))
        .filter(|v| def.validate(v).is_ok())
    {
        return (v.clone(), true);
    }
    let v = config
        .systems
        .get(system)
        .and_then(|s| s.get(def.key))
        .filter(|v| def.validate(v).is_ok())
        .map_or_else(|| def.default.to_string(), Clone::clone);
    (v, false)
}

/// The value as shown: On or Off, a choice's label, or the number.
pub fn label(def: &SettingDef, value: &str) -> String {
    match def.kind {
        SettingKind::Toggle => if value == "true" { "On" } else { "Off" }.into(),
        SettingKind::Choice(choices) => choices
            .iter()
            .find(|(id, _)| *id == value)
            .map_or(value, |(_, label)| label)
            .to_string(),
        SettingKind::Range { .. } | SettingKind::Colors(_) => value.to_string(),
    }
}

/// Move the setting one step (wrapping round choices) and store it in the
/// scope. Returns the new value. Colors aren't stepped: they stay as they are.
pub fn step(config: &mut Config, scope: Scope, def: &SettingDef, forward: bool) -> String {
    let (current, _) = value(config, scope, def);
    let next = match def.kind {
        SettingKind::Toggle => (current != "true").to_string(),
        SettingKind::Choice(choices) => {
            let n = choices.len();
            let i = choices
                .iter()
                .position(|(id, _)| *id == current)
                .unwrap_or(0);
            choices[if forward {
                (i + 1) % n
            } else {
                (i + n - 1) % n
            }]
            .0
            .to_string()
        }
        SettingKind::Range { min, max } => {
            let v = current.parse::<i64>().unwrap_or(min);
            (if forward { v + 1 } else { v - 1 })
                .clamp(min, max)
                .to_string()
        }
        SettingKind::Colors(_) => return current,
    };
    set(config, scope, def, next.clone());
    next
}

/// Store the setting's value in the scope.
pub fn set(config: &mut Config, scope: Scope, def: &SettingDef, value: String) {
    let (map, key) = match scope {
        Scope::System(id) => (config.systems.entry(id.to_string()).or_default(), def.key),
        Scope::Game { game, .. } => (config.games.entry(game.to_string()).or_default(), def.key),
    };
    map.insert(key.to_string(), value);
}

/// Put the setting back: a game goes back to its system's value, a system
/// to the default. Returns the value now in effect.
pub fn reset(config: &mut Config, scope: Scope, def: &SettingDef) -> String {
    match scope {
        Scope::System(id) => {
            if let Some(s) = config.systems.get_mut(id) {
                s.remove(def.key);
                if s.is_empty() {
                    config.systems.remove(id);
                }
            }
        }
        Scope::Game { game, .. } => {
            if let Some(own) = config.games.get_mut(game) {
                own.remove(def.key);
                if own.is_empty() {
                    config.games.remove(game);
                }
            }
        }
    }
    value(config, scope, def).0
}

#[cfg(test)]
mod tests {
    use super::*;

    const PALETTE: SettingDef = SettingDef {
        key: "palette",
        label: "Screen palette",
        description: "",
        kind: SettingKind::Choice(&[
            ("dmg", "Original"),
            ("pocket", "Pocket"),
            ("gray", "Grayscale"),
        ]),
        default: "dmg",
    };
    const BOOT: SettingDef = SettingDef {
        key: "boot_rom",
        label: "Startup animation",
        description: "",
        kind: SettingKind::Toggle,
        default: "true",
    };
    const GB: Scope = Scope::System("gb");
    const TETRIS: Scope = Scope::Game {
        system: "gb",
        game: "Tetris",
    };

    #[test]
    fn defaults_then_system_then_game() {
        let mut c = Config::default();
        assert_eq!(value(&c, TETRIS, &PALETTE), ("dmg".into(), false));
        step(&mut c, GB, &PALETTE, true);
        assert_eq!(
            value(&c, TETRIS, &PALETTE),
            ("pocket".into(), false),
            "the system's"
        );
        step(&mut c, TETRIS, &PALETTE, true);
        assert_eq!(
            value(&c, TETRIS, &PALETTE),
            ("gray".into(), true),
            "the game's own"
        );
        assert_eq!(
            value(&c, GB, &PALETTE).0,
            "pocket",
            "other games keep the system's"
        );
        assert_eq!(c.game_settings("gb", "Tetris")["palette"], "gray");

        assert_eq!(reset(&mut c, TETRIS, &PALETTE), "pocket");
        assert!(c.games.is_empty());
        assert_eq!(reset(&mut c, GB, &PALETTE), "dmg");
        assert!(c.systems.is_empty());
    }

    #[test]
    fn steps_wrap_and_toggles_flip() {
        let mut c = Config::default();
        assert_eq!(step(&mut c, GB, &PALETTE, false), "gray", "wraps round");
        assert_eq!(label(&PALETTE, "gray"), "Grayscale");
        assert_eq!(label(&BOOT, &value(&c, GB, &BOOT).0), "On");
        assert_eq!(step(&mut c, GB, &BOOT, true), "false");
        assert_eq!(label(&BOOT, "false"), "Off");
    }

    #[test]
    fn invalid_stored_values_read_as_the_default() {
        let mut c = Config::default();
        c.systems
            .entry("gb".into())
            .or_default()
            .insert("palette".into(), "pink".into());
        assert_eq!(value(&c, GB, &PALETTE).0, "dmg");
    }
}
