//! What a settings row can be set to, for a skin with `places`: a few
//! choices side by side, more in a list over the screen, or a number on a
//! slider. None needs more than a tap, or the D-pad and A.

use tessera_core::SettingKind;

use slint::Model;

use super::*;

/// Choices go side by side if there are up to three, and their names
/// together aren't longer than this: they fit a 640 × 480 screen.
const SIDE_BY_SIDE: usize = 32;

fn fits(choices: &[String]) -> bool {
    choices.len() <= 3 && choices.iter().map(|c| c.chars().count()).sum::<usize>() <= SIDE_BY_SIDE
}

/// What row `i` can be set to, as the player reads it, and which it is now,
/// in the order its steps go through them (past the last: one that's gone,
/// a skin or shader). Empty if it's no choice.
fn of(st: &State, i: usize) -> (Vec<String>, usize) {
    let (names, at) = all(st, i).unwrap_or_default();
    // One is no choice.
    if names.len() < 2 { Default::default() } else { (names, at) }
}

fn all(st: &State, i: usize) -> Option<(Vec<String>, usize)> {
    let strings = |names: &[&str]| names.iter().map(|n| n.to_string()).collect::<Vec<_>>();
    if let Some(page) = binding_page(st) {
        let (choices, at, none) = match page.rows.get(i)? {
            BindRow::Profile => {
                let (choices, at) = profile_choices(st, &page);
                (choices, at, "Default")
            }
            BindRow::Device => {
                let (choices, at) = device_choices(st, &page);
                (choices, at, "Any controller")
            }
            _ => return None,
        };
        return Some((choices.into_iter().map(|c| c.unwrap_or_else(|| none.into())).collect(), at));
    }
    if let Some(page) = system_settings_page(st) {
        return match page.row(i)? {
            SystemRow::AppliesTo => Some((strings(&["All games", "This game only"]), usize::from(st.settings_for_game))),
            SystemRow::Option(def) => {
                let SettingKind::Choice(choices) = def.kind else { return None };
                let (value, _) = system_page::value(&st.config, page.scope(st.settings_for_game), def);
                let at = choices.iter().position(|(id, _)| *id == value).unwrap_or(0);
                Some((choices.iter().map(|(_, l)| l.to_string()).collect(), at))
            }
            SystemRow::Slot => {
                let game = page.game.as_deref()?;
                let files = slot_choices(st, game);
                let at = st.config.slot_file(game).and_then(|f| files.iter().position(|n| n == f)).map_or(0, |i| i + 1);
                let names = files.iter().map(|f| slot_label(f).to_string());
                Some((["None".to_string()].into_iter().chain(names).collect(), at))
            }
            SystemRow::Shader => {
                let at = st.shader_names.iter().position(|n| *n == page.shader).map(|i| i + 1);
                let at = at.unwrap_or(if page.shader.is_empty() { 0 } else { st.shader_names.len() + 1 });
                let names = st.shader_names.iter().map(|n| shaders::label(n));
                Some(([shaders::label("")].into_iter().chain(names).collect(), at))
            }
            SystemRow::Param(_) => None,
        };
    }
    match current_page(st) {
        SettingsPage::Folders => match folder_rows(st).get(i)? {
            FolderRow::ExportCore => {
                let names = Core::names();
                let at = names.iter().position(|c| *c == st.export_core).unwrap_or(0);
                Some((strings(&names), at))
            }
            FolderRow::FindGames => Some((strings(&FIND_GAMES), usize::from(!st.config.general.find_games))),
            _ => None,
        },
        SettingsPage::Link => link::row_choices(st, i),
        SettingsPage::Options(_) => {
            let entry = *settings_entries(st).get(i)?;
            let choices = settings::choices(entry, &settings_context(st));
            let value = (entry.get)(&st.config);
            let at = choices.iter().position(|(id, _)| *id == value).unwrap_or(choices.len());
            Some((choices.into_iter().map(|(_, l)| l).collect(), at))
        }
        _ => None,
    }
}

/// Where a number is between its least and most, 0 to 100, if row `i` is one.
fn share(st: &State, i: usize) -> Option<f64> {
    let of = |v: f64, min: f64, max: f64| (max > min).then(|| ((v - min) / (max - min) * 100.0).clamp(0.0, 100.0));
    let number = |v: String, kind: SettingKind| match kind {
        SettingKind::Range { min, max } => of(v.parse().unwrap_or(min as f64), min as f64, max as f64),
        _ => None,
    };
    if let Some(page) = system_settings_page(st) {
        return match page.row(i)? {
            SystemRow::Option(def) => number(system_page::value(&st.config, page.scope(st.settings_for_game), def).0, def.kind),
            SystemRow::Param(p) => {
                let param = &page.params[p];
                let for_game = page.game_scope(st.settings_for_game);
                let v = shaders::param_value(&st.config, page.id, for_game, &param.id).0.unwrap_or(param.default);
                of(v.into(), param.min.into(), param.max.into())
            }
            _ => None,
        };
    }
    let entry = *settings_entries(st).get(i)?;
    number((entry.get)(&st.config), entry.kind)
}

/// How the skin draws row `i`: "toggle", "choice" (side by side), "list",
/// "slider" or "" (a value to read, open or act on), with a "choice"'s
/// choices and where a slider is.
pub fn kind(st: &State, i: usize) -> (&'static str, Vec<String>, f64) {
    let toggle = match system_settings_page(st) {
        Some(page) => matches!(page.row(i), Some(SystemRow::Option(def)) if def.kind == SettingKind::Toggle),
        None => settings_entries(st).get(i).is_some_and(|e| e.kind == SettingKind::Toggle),
    };
    if toggle {
        return ("toggle", Vec::new(), 0.0);
    }
    if let Some(at) = share(st, i) {
        return ("slider", Vec::new(), at);
    }
    match of(st, i).0 {
        c if c.is_empty() => ("", c, 0.0),
        c if fits(&c) => ("choice", c, 0.0),
        _ => ("list", Vec::new(), 0.0),
    }
}

/// Whether a tap on row `i` only selects it: its control does the rest.
pub fn has_control(st: &State, i: usize) -> bool {
    st.places && matches!(kind(st, i).0, "choice" | "slider")
}

/// Open row `i`'s choices in a list, if that's how they show.
pub fn open_list(st: &mut State, ui: &ComponentInstance, i: usize) -> bool {
    if !st.places || kind(st, i).0 != "list" {
        return false;
    }
    st.settings_item = i;
    show_settings(st, ui);
    let (names, at) = of(st, i);
    let label = match ui.get_property("settings-rows") {
        Ok(Value::Model(rows)) => match rows.row_data(i) {
            Some(Value::Struct(s)) => s.get_field("label").cloned(),
            _ => None,
        },
        _ => None,
    };
    let Some(Value::String(label)) = label else { return false };
    places::open_choices(st, ui, &label, &names, at);
    true
}

/// Set row `i` to its choice `c`.
pub fn choose(st: &mut State, ui: &ComponentInstance, i: usize, c: usize, frame: &InputFrame, now: Instant) {
    let (names, at) = of(st, i);
    if c >= names.len() || c == at {
        return;
    }
    st.settings_item = i;
    if let Some(page) = system_settings_page(st) {
        let for_game = st.settings_for_game;
        match page.row(i) {
            // Straight to it: the game hears of each change.
            Some(SystemRow::Option(def)) => {
                let SettingKind::Choice(choices) = def.kind else { return };
                system_page::set(&mut st.config, page.scope(for_game), def, choices[c].0.to_string());
                return system_setting_changed(st, &page, def);
            }
            // There can be hundreds.
            Some(SystemRow::Shader) => {
                let preset = c.checked_sub(1).map_or(String::new(), |c| st.shader_names[c].clone());
                shaders::set_preset(&mut st.config, page.id, page.game_scope(for_game), &preset);
                return save_config(st);
            }
            _ => {}
        }
    } else if let Some(entry) = settings_entries(st).get(i).copied() {
        let id = settings::choices(entry, &settings_context(st)).swap_remove(c).0;
        (entry.set)(&mut st.config, &id);
        return setting_changed(st, ui, entry);
    }
    for _ in 0..(c + names.len() - at) % names.len() {
        if let Some(page) = binding_page(st) {
            change_binding_row(st, &page, i, true, frame, now);
        } else if let Some(page) = system_settings_page(st) {
            change_system_row(st, &page, i, true);
        } else if current_page(st) == SettingsPage::Link {
            link::pick(st, ui, i, true);
        } else if let Some(row) = folder_rows(st).get(i).copied() {
            change_folder_row(st, ui, row);
        }
    }
}

/// Put row `i`'s slider at `share`, 0 to 100.
pub fn slide(st: &mut State, ui: &ComponentInstance, i: usize, share: f64) {
    let share = share.clamp(0.0, 100.0) / 100.0;
    let whole = |min: i64, max: i64, step: i64| snapped(share, min, max, step).to_string();
    if let Some(page) = system_settings_page(st) {
        match page.row(i) {
            Some(SystemRow::Option(def)) => {
                let SettingKind::Range { min, max } = def.kind else { return };
                st.settings_item = i;
                system_page::set(&mut st.config, page.scope(st.settings_for_game), def, whole(min, max, 1));
                system_setting_changed(st, &page, def);
            }
            Some(SystemRow::Param(p)) => {
                let param = &page.params[p];
                st.settings_item = i;
                let value = param.snap(param.min + (param.max - param.min) * share as f32);
                shaders::set_param(&mut st.config, page.id, page.game_scope(st.settings_for_game), &param.id, value);
                save_config(st);
            }
            _ => {}
        }
    } else if let Some(entry) = settings_entries(st).get(i).copied()
        && let SettingKind::Range { min, max } = entry.kind
    {
        st.settings_item = i;
        (entry.set)(&mut st.config, &whole(min, max, entry.step));
        setting_changed(st, ui, entry);
    }
}

/// The number at `share` (0 to 1) of a range, on one of its steps.
fn snapped(share: f64, min: i64, max: i64, step: i64) -> i64 {
    let step = step.max(1);
    let steps = ((max - min) as f64 * share / step as f64).round() as i64;
    (min + steps * step).clamp(min, max)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_few_short_choices_go_side_by_side() {
        let choices = |c: &[&str]| c.iter().map(|c| c.to_string()).collect::<Vec<_>>();
        assert!(fits(&choices(&["Dark", "Light", "System"])));
        assert!(fits(&choices(&FIND_GAMES)));
        assert!(!fits(&choices(&["1", "2", "3", "4"])), "too many");
        assert!(!fits(&choices(&["System default", "MacBook Pro Speakers"])), "too long");
    }

    #[test]
    fn a_slider_keeps_to_the_steps() {
        assert_eq!([0.0, 0.5, 1.0].map(|s| snapped(s, 16, 256, 8)), [16, 136, 256]);
        assert_eq!(snapped(0.502, 16, 256, 8), 136);
        assert_eq!(snapped(0.26, 0, 10, 1), 3);
        assert_eq!(snapped(1.0, 0, 10, 4), 10, "not past the end");
    }
}
