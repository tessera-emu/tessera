//! Copying the running game's save and save states to another player, from
//! the save slots (CopySave.dc.html): what to copy on one side, who gets it
//! on the other, and what that will do under them.

use tessera_session::SlotInfo;
use tessera_session::storage::{self, GameFiles, Slot};

use super::*;

/// One thing to copy.
#[derive(Clone, Copy, PartialEq, Debug)]
enum What {
    /// The game's own save.
    Save,
    State(u8),
}

/// The page, while it's open.
pub struct Copying {
    files: GameFiles,
    /// What there is, when it was saved, its picture, and whether it's ticked.
    what: Vec<(What, SystemTime, slint::Image, bool)>,
    /// Who could get it.
    to: Vec<u32>,
    /// What's in focus: a row of `what`, or past them a row of `to`.
    item: usize,
    /// The row of `to` in focus now or last.
    who: usize,
}

/// Whether there's someone to copy to, and a page to do it on. A linked
/// pair's states hold both games, so they're no use to one player.
pub fn can_copy(st: &State, ui: &ComponentInstance) -> bool {
    st.players.several() && !link::is_linked(st) && ui.get_property("copy-what").is_ok()
}

pub fn open(st: &mut State, ui: &ComponentInstance) {
    if !can_copy(st, ui) {
        return;
    }
    let Some(s) = st.session.as_mut() else { return };
    s.flush_battery();
    let files = GameFiles {
        stem: s.game().to_string(),
    };
    let mut what = Vec::new();
    if let Ok(saved) = std::fs::metadata(files.battery(&st.paths)).and_then(|m| m.modified()) {
        what.push((What::Save, saved, slint::Image::default(), true));
    }
    for n in 1..=SLOT_COUNT {
        let SlotInfo { saved, thumbnail } = s.slot_info(n);
        if let Some(saved) = saved {
            let picture = thumbnail.and_then(|p| slint::Image::load_from_path(&p).ok());
            // The slot the page was opened on is the one they mean.
            let ticked = st.slot_item + 1 == usize::from(n);
            what.push((What::State(n), saved, picture.unwrap_or_default(), ticked));
        }
    }
    if what.is_empty() {
        toast(st, "Nothing is saved in this game yet".into());
        return;
    }
    let to: Vec<u32> = st
        .players
        .players
        .iter()
        .map(|p| p.id)
        .filter(|id| *id != st.players.current)
        .collect();
    let item = what.len();
    st.copy_clicked = None;
    st.back_clicked = false;
    st.copying = Some(Copying {
        files,
        what,
        to,
        item,
        who: 0,
    });
    show(st, ui);
}

pub fn close(st: &mut State, ui: &ComponentInstance) {
    st.copying = None;
    skin::set(ui, "copy-item", Value::Number(-1.0));
    skin::set(ui, "copy-what", Value::Model(ModelRc::default()));
}

fn when(t: SystemTime) -> String {
    ago(SystemTime::now()
        .duration_since(t)
        .map_or(0, |d| d.as_secs()))
}

fn show(st: &State, ui: &ComponentInstance) {
    let Some(c) = &st.copying else { return };
    let what = c.what.iter().map(|(w, saved, picture, ticked)| {
        let title = match w {
            What::Save => "The game's own save".into(),
            What::State(n) => format!("Save state {n}"),
        };
        skin::save_slot(&title, &when(*saved), picture.clone(), *ticked)
    });
    skin::set(ui, "copy-what", skin::model(what.collect()));
    let to = c.to.iter().filter_map(|id| st.players.get(*id)).map(|p| {
        let has = c.files.battery(&st.shared.for_player(p.id)).exists();
        let detail = if has {
            "Has a save in this game"
        } else {
            "No save in this game"
        };
        skin::player(&p.name, detail, p.color, p.picture)
    });
    skin::set(ui, "copy-to", skin::model(to.collect()));
    let note = match plan(st, c) {
        Ok(plan) => plan.note,
        Err(why) => why,
    };
    skin::set(ui, "copy-note", Value::String(note.into()));
    skin::set(ui, "copy-item", Value::Number(c.item as f64));
}

/// What copying what's ticked does, or why it can't be done.
struct Plan {
    save: bool,
    /// Each state's slot, and the one it goes to.
    states: Vec<(u8, u8)>,
    note: String,
}

fn plan(st: &State, c: &Copying) -> Result<Plan, String> {
    let id = c.to[c.who];
    let paths = st.shared.for_player(id);
    let name = |id| st.players.get(id).map_or("", |p| p.name.as_str());
    let exists = |p: PathBuf| p.exists();
    let free = (1..=SLOT_COUNT)
        .filter(|n| !exists(c.files.state(&paths, Slot::Numbered(*n))))
        .collect::<Vec<_>>();
    let ticked = c.what.iter().filter(|w| w.3).map(|w| w.0);
    let save = ticked.clone().any(|w| w == What::Save);
    let states: Vec<u8> = ticked
        .filter_map(|w| match w {
            What::State(n) => Some(n),
            What::Save => None,
        })
        .collect();
    let theirs = std::fs::metadata(c.files.battery(&paths)).and_then(|m| m.modified());
    let note = words(
        name(st.players.current),
        name(id),
        save,
        theirs.ok().map(when),
        exists(c.files.state(&paths, Slot::Auto)),
        &states,
        &free,
    )?;
    Ok(Plan {
        save,
        states: states.into_iter().zip(free).collect(),
        note,
    })
}

/// The plan in words. `theirs` is when the save they have was made, and
/// `left_off` whether there's a place in the game they left.
fn words(
    from: &str,
    to: &str,
    save: bool,
    theirs: Option<String>,
    left_off: bool,
    states: &[u8],
    free: &[u8],
) -> Result<String, String> {
    if !save && states.is_empty() {
        return Err("Tick what to copy.".into());
    }
    if states.len() > free.len() {
        return Err(match free.len() {
            0 => format!("All of {to}'s slots are full. Untick the save states."),
            1 => format!("{to} has only 1 empty slot. Untick some save states."),
            n => format!("{to} has only {n} empty slots. Untick some save states."),
        });
    }
    let mut note = String::new();
    if save {
        note = match (theirs, left_off) {
            (Some(t), _) => format!(
                "{to}'s own save ({}) will be replaced, and the game starts from the new one. ",
                t.to_lowercase()
            ),
            (None, true) => {
                format!("{to}'s game will start from the save, not where they left off. ")
            }
            (None, false) => format!("{to}'s game will start from the save. "),
        };
    }
    let list = |n: &[u8]| {
        let n: Vec<String> = n.iter().map(u8::to_string).collect();
        match n.split_last() {
            Some((last, rest)) if !rest.is_empty() => format!("{} and {last}", rest.join(", ")),
            _ => n.concat(),
        }
    };
    let slots = list(&free[..states.len()]);
    match states.len() {
        0 => {}
        1 => note += &format!("Save state {} goes in {to}'s slot {slots}. ", list(states)),
        _ => note += &format!("Save states {} go in {to}'s slots {slots}. ", list(states)),
    }
    let keeps = match usize::from(save) + states.len() {
        1 => "it",
        2 => "both",
        _ => "them all",
    };
    Ok(format!("{note}{from} keeps {keeps}."))
}

fn copy(st: &mut State, ui: &ComponentInstance) {
    let Some(c) = &st.copying else { return };
    let plan = match plan(st, c) {
        Ok(p) => p,
        Err(why) => return toast(st, why),
    };
    let (id, files) = (c.to[c.who], c.files.clone());
    let name = st
        .players
        .get(id)
        .map_or_else(String::new, |p| p.name.clone());
    let to = st.shared.for_player(id);
    match storage::copy_game(&files, &st.paths, &to, plan.save, &plan.states) {
        Ok(()) => {
            toast(st, format!("Copied to {name}"));
            close(st, ui);
        }
        Err(e) => {
            log::error!("copying {} to player {id}: {e}", files.stem);
            toast(st, format!("Couldn't copy it: {e}"));
            show(st, ui);
        }
    }
}

/// The page's input: Up and Down in a column, Left and Right between them;
/// A ticks on the left and copies on the right.
pub fn input(st: &mut State, ui: &ComponentInstance, actions: &[NavAction]) {
    let mut actions = actions.to_vec();
    let back = std::mem::take(&mut st.back_clicked);
    let Some(c) = &mut st.copying else { return };
    let (rows, people) = (c.what.len(), c.to.len());
    if let Some(i) = st.copy_clicked.take().filter(|i| *i < rows + people) {
        // A tap ticks, or picks a player; another on them copies.
        if i < rows || i == c.item {
            actions.push(NavAction::Accept);
        }
        c.item = i;
        c.who = i.checked_sub(rows).unwrap_or(c.who);
    } else if actions.is_empty() && !back {
        return;
    }
    if back || actions.contains(&NavAction::Back) {
        return close(st, ui);
    }
    for a in actions {
        match a {
            NavAction::Up | NavAction::Down if c.item < rows => {
                c.item = nav::list_move(c.item, rows, a);
            }
            NavAction::Up | NavAction::Down => {
                c.who = nav::list_move(c.who, people, a);
                c.item = rows + c.who;
            }
            NavAction::Left if c.item >= rows => c.item = 0,
            NavAction::Right => c.item = rows + c.who,
            NavAction::Accept if c.item < rows => c.what[c.item].3 ^= true,
            NavAction::Accept => return copy(st, ui),
            _ => {}
        }
    }
    show(st, ui);
}

#[cfg(test)]
mod tests {
    use super::words;

    #[test]
    fn the_note_says_what_will_happen() {
        let free = [1, 3, 4];
        let say = |save, theirs: Option<&str>, left, states: &[u8]| {
            words(
                "Sam",
                "Robin",
                save,
                theirs.map(Into::into),
                left,
                states,
                &free,
            )
        };
        assert_eq!(
            say(true, Some("Yesterday"), true, &[1]).unwrap(),
            "Robin's own save (yesterday) will be replaced, and the game starts from the new one. \
             Save state 1 goes in Robin's slot 1. Sam keeps both."
        );
        assert_eq!(
            say(false, None, false, &[2, 5, 9]).unwrap(),
            "Save states 2, 5 and 9 go in Robin's slots 1, 3 and 4. Sam keeps them all."
        );
        assert_eq!(
            say(true, None, true, &[]).unwrap(),
            "Robin's game will start from the save, not where they left off. Sam keeps it."
        );
        assert!(say(false, None, false, &[]).is_err());
        assert!(
            say(false, None, false, &[1, 2, 3, 4])
                .unwrap_err()
                .contains("only 3")
        );
    }
}
