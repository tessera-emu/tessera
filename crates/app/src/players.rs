//! Who's playing: the picker at start and from Home, Settings › Players,
//! and adding, editing and removing players. Each has their own saves,
//! favorites and settings ([`Paths::for_player`]).

use tessera_session::players::FIRST;
use tessera_session::{Player, Players};

use super::*;

/// The skin's colors and pictures (`PlayerPicture` in design.slint).
const COLORS: usize = 8;
const PICTURES: usize = 10;
/// The edit screen draws the pictures in rows of this many.
const PICTURE_COLUMNS: usize = 5;
/// The edit screen's controls in order: the name, the colors, the pictures.
const FIRST_COLOR: usize = 1;
const FIRST_PICTURE: usize = FIRST_COLOR + COLORS;
/// Then, in a skin with places, its Save and Remove buttons.
const SAVE: usize = FIRST_PICTURE + PICTURES;
const REMOVE: usize = SAVE + 1;
/// The longest name, in characters.
const NAME_LENGTH: usize = 20;

/// A tap or click on the players' screens.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum PlayerEvent {
    /// A card on the picker; one past the last is Add a player.
    Pick(usize),
    /// The player in the main screens' bar.
    Switch,
    /// A control on the edit screen, numbered as `Editing::item`.
    Control(usize),
    /// The edit screen's Save or Remove button.
    Done,
    Remove,
    /// The remove dialog's answer.
    Answer(bool),
}

/// A player being added or changed.
pub struct Editing {
    /// `None` for a new one.
    id: Option<u32>,
    name: String,
    color: usize,
    picture: usize,
    item: usize,
    from: Screen,
}

/// The remove dialog: who, and whether the caret is on Remove.
pub struct Removing {
    id: u32,
    remove: bool,
}

/// Whether the skin has the players' screens.
pub fn has_players(ui: &ComponentInstance) -> bool {
    ui.get_property("players").is_ok()
}

/// The config player `id` uses, and whether it may be saved: their own, with
/// what everyone shares from the first player's.
pub fn load_config(shared: &Paths, id: u32) -> (Config, bool) {
    let load = |path: &Path| match Config::load_or_create(path) {
        Ok(c) => (c, true),
        Err(e) => {
            log::error!(
                "{}: {e}; using defaults (file left untouched)",
                path.display()
            );
            (Config::default(), false)
        }
    };
    let (main, ok) = load(&shared.config_file);
    if id == FIRST {
        return (main, ok);
    }
    let (mut own, own_ok) = load(&shared.for_player(id).config_file);
    own.share_from(&main);
    (own, own_ok)
}

/// Keep what `config`, another player's, shares with everyone in the first
/// player's config too.
pub fn save_shared(shared: &Paths, config: &Config) {
    let Ok(mut main) = Config::load_or_create(&shared.config_file) else {
        return; // Broken: left alone, as ever.
    };
    let before = main.clone();
    main.share_from(config);
    if main != before
        && let Err(e) = main.save(&shared.config_file)
    {
        log::warn!("cannot save {}: {e}", shared.config_file.display());
    }
}

fn save_players(st: &mut State) {
    if let Err(e) = st.players.save(&st.shared.players) {
        log::warn!("cannot save {}: {e}", st.shared.players.display());
        toast(st, format!("Couldn't save the players: {e}"));
    }
}

/// Count the time the game's being played towards its player: from the
/// first call with `playing` to the first without.
pub fn count_time(st: &mut State, playing: bool) {
    if !playing {
        if let Some((from, stem)) = st.playing_since.take() {
            let seconds = from.elapsed().as_secs();
            if seconds > 0 {
                st.played.add_time(&stem, seconds);
                link::add_time(st, seconds);
            }
        }
    } else if st.playing_since.is_none()
        && let Some(s) = &st.session
    {
        st.playing_since = Some((Instant::now(), s.game().to_string()));
    }
}

/// Put player `id`'s saves, favorites and settings in place of the last
/// player's. Only while no game runs.
fn switch_to(st: &mut State, ui: &ComponentInstance, id: u32) {
    if id != st.players.current {
        let skin = st.config.general.skin.clone();
        st.players.current = id;
        st.paths = st.shared.for_player(id);
        (st.config, st.config_ok) = load_config(&st.shared, id);
        st.played = Played::load(&st.paths.played);
        st.pictures = None;
        st.browse.query.clear();
        st.tv_item = 0;
        st.touch_laid_out_for = None;
        rebuild_mapper(st);
        if st.config.general.skin != skin {
            st.skin_wanted = skin_named(&st.skins, st.config.general.skin.as_deref());
        }
        select_last_played(st, ui);
    }
    save_players(st);
}

fn play_as(st: &mut State, ui: &ComponentInstance, id: u32) {
    switch_to(st, ui, id);
    set_nav_row(st, ui, ROW_CONTENT);
    show_tv_home_screen(st, ui);
    show_players(st, ui);
}

/// The picker, with the player who played last in focus.
pub fn open_picker(st: &mut State, ui: &ComponentInstance) {
    let current = st.players.current;
    st.player_item = st
        .players
        .players
        .iter()
        .position(|p| p.id == current)
        .unwrap_or(0);
    st.player_events.clear();
    st.screen = Screen::Players;
    show_players(st, ui);
}

/// Whether there's another player to switch to, and a picker to do it in.
pub fn can_switch(st: &State, ui: &ComponentInstance) -> bool {
    st.players.several() && has_players(ui)
}

/// Go to the picker if `select` was pressed or the player in the bar was
/// tapped. True if it went.
pub fn switch_asked(st: &mut State, ui: &ComponentInstance, select: bool) -> bool {
    let tapped = std::mem::take(&mut st.player_events).contains(&PlayerEvent::Switch);
    let go = (select || tapped) && can_switch(st, ui);
    if go {
        open_picker(st, ui);
    }
    go
}

fn now_millis() -> u64 {
    millis(SystemTime::now())
}

/// What a player's card says: the game they played last and when if
/// `with_game`, else just when.
fn player_detail(st: &State, p: &Player, with_game: bool) -> String {
    let played = Played::load(&st.shared.for_player(p.id).played);
    let Some((stem, last)) = played
        .most_recent()
        .and_then(|s| Some((s, played.last_played(s)?)))
    else {
        return "New here".into();
    };
    let when = ago(now_millis().saturating_sub(last) / 1000).to_lowercase();
    if !with_game {
        return format!("Played {when}");
    }
    let title = st
        .entries
        .iter()
        .find(|e| e.files_stem() == stem)
        .map_or(stem, |e| e.title.as_str());
    let both = format!("Played {title} {when}");
    // A card has room for about this much: then the game matters more.
    if both.chars().count() > 26 {
        format!("Played {title}")
    } else {
        both
    }
}

/// "12 h", "2 h 10 min", "None yet".
fn time_text(seconds: u64) -> String {
    match (seconds / 3600, seconds / 60 % 60) {
        (0, 0) if seconds == 0 => "None yet".into(),
        (0, 0) => "Under a minute".into(),
        (0, m) => format!("{m} min"),
        (h, 0) => format!("{h} h"),
        (h, m) => format!("{h} h {m} min"),
    }
}

/// What a player has that's only theirs.
struct Facts {
    time: u64,
    saves: usize,
    states: usize,
    screenshots: usize,
    favorites: usize,
}

fn facts(st: &State, id: u32) -> Facts {
    let paths = st.shared.for_player(id);
    let count = |dir: &Path, end: &str| {
        std::fs::read_dir(dir)
            .into_iter()
            .flatten()
            .flatten()
            .filter(|e| e.file_name().to_string_lossy().ends_with(end))
            .count()
    };
    let played = Played::load(&paths.played);
    Facts {
        time: played.total_time(),
        saves: count(&paths.saves, ".sav"),
        states: count(&paths.states, ".state"),
        screenshots: count(&paths.screenshots, ".png"),
        favorites: played.favorites(),
    }
}

/// Put the players in the skin: the list, who's playing, and the dialog.
pub fn show_players(st: &State, ui: &ComponentInstance) {
    let on_picker = st.screen == Screen::Players;
    let players: Vec<Value> = st
        .players
        .players
        .iter()
        .enumerate()
        .map(|(i, p)| {
            skin::player(
                &p.name,
                &player_detail(st, p, on_picker && i == st.player_item),
                p.color,
                p.picture,
            )
        })
        .collect();
    skin::set(ui, "players", skin::model(players));
    skin::set(ui, "player-item", Value::Number(st.player_item as f64));
    // With one player there's nobody to switch to: Home doesn't show them.
    let current = st
        .players
        .players
        .iter()
        .position(|p| p.id == st.players.current)
        .filter(|_| st.players.several());
    skin::set(
        ui,
        "player-current",
        Value::Number(current.map_or(-1.0, |i| i as f64)),
    );
    let removing = st.removing.as_ref().and_then(|r| {
        let i = st.players.players.iter().position(|p| p.id == r.id)?;
        Some((i, r))
    });
    skin::set(
        ui,
        "remove-player",
        Value::Number(removing.map_or(-1.0, |(i, _)| i as f64)),
    );
    skin::set(
        ui,
        "remove-item",
        Value::Number(removing.map_or(0.0, |(_, r)| f64::from(u8::from(r.remove)))),
    );
    if let Some((_, r)) = removing {
        let f = facts(st, r.id);
        let lines = [
            ("Games with a save", f.saves.to_string()),
            ("Save states", f.states.to_string()),
            ("Screenshots", f.screenshots.to_string()),
            ("Favorites, time played, cheats, recordings and settings", "All".into()),
        ];
        skin::set(
            ui,
            "remove-facts",
            skin::model(lines.iter().map(|(l, v)| skin::stat_line(l, v)).collect()),
        );
    }
}

/// The picker's input: Left and Right move along the players, A plays as
/// one (or adds one), X edits, Start opens the settings, B goes Home as the
/// player who played last.
pub fn picker_input(
    st: &mut State,
    ui: &ComponentInstance,
    actions: &[NavAction],
    frame: &InputFrame,
    now: Instant,
) {
    poll_library(st, ui, now);
    let fresh = |code: &str| frame.codes.iter().any(|c| c == code) && !st.held.contains(code);
    let edit = fresh("Pad:West") || fresh("Key:E");
    let count = st.players.players.len();
    let mut actions = actions.to_vec();
    for e in std::mem::take(&mut st.player_events) {
        if let PlayerEvent::Pick(i) = e {
            st.player_item = i.min(count);
            actions.insert(0, NavAction::Accept);
        }
    }
    if edit && let Some(p) = st.players.players.get(st.player_item).cloned() {
        return open_editor(st, ui, Some(p));
    }
    for a in actions {
        match a {
            NavAction::Left => st.player_item = st.player_item.saturating_sub(1),
            NavAction::Right => st.player_item = (st.player_item + 1).min(count),
            NavAction::Up if st.places => st.player_item = st.player_item.saturating_sub(1),
            NavAction::Down if st.places => st.player_item = (st.player_item + 1).min(count),
            NavAction::Accept => {
                return match st.players.players.get(st.player_item).map(|p| p.id) {
                    Some(id) => play_as(st, ui, id),
                    None => open_editor(st, ui, None),
                };
            }
            NavAction::Back => return play_as(st, ui, st.players.current),
            NavAction::Menu if has_settings(ui) => return open_settings(st, ui, Screen::Players),
            _ => continue,
        }
        show_players(st, ui);
    }
}

/// Edit `player`, or add one with a color and picture nobody has yet.
pub fn open_editor(st: &mut State, ui: &ComponentInstance, player: Option<Player>) {
    if !has_players(ui) {
        toast(st, "This skin has no screens for players".into());
        return;
    }
    let all = &st.players.players;
    let unused = |count: usize, used: fn(&Player) -> usize| {
        (0..count)
            .find(|c| all.iter().all(|p| used(p) != *c))
            .unwrap_or(0)
    };
    st.editing = Some(match player {
        Some(p) => Editing {
            id: Some(p.id),
            name: p.name,
            color: p.color,
            picture: p.picture,
            item: 0,
            from: st.screen,
        },
        None => Editing {
            id: None,
            name: format!("Player {}", all.len() + 1),
            color: unused(COLORS, |p| p.color),
            picture: unused(PICTURES, |p| p.picture),
            item: 0,
            from: st.screen,
        },
    });
    st.player_events.clear();
    st.back_clicked = false;
    st.screen = Screen::EditPlayer;
    show_editor(st, ui);
}

/// Whether the skin has a player's name typed on the edit screen itself.
pub fn names_in_place(ui: &ComponentInstance) -> bool {
    ui.get_property("edit-typing").is_ok()
}

pub fn show_editor(st: &State, ui: &ComponentInstance) {
    let Some(e) = &st.editing else { return };
    let note = match e.id {
        None => "Starts with no saves and Tessera's usual settings. The games are there already."
            .to_string(),
        Some(id) => {
            let f = facts(st, id);
            let played = if f.time == 0 {
                "Not played yet".into()
            } else {
                format!("{} played", time_text(f.time))
            };
            format!("{played}, {} with a save", games_text(f.saves))
        }
    };
    skin::set(
        ui,
        "edit-player",
        skin::player(&e.name, &note, e.color, e.picture),
    );
    skin::set(ui, "edit-new", Value::Bool(e.id.is_none()));
    if names_in_place(ui) {
        skin::set(ui, "edit-typing", Value::Bool(st.typing.is_some()));
    }
    skin::set(ui, "edit-item", Value::Number(e.item as f64));
    skin::set(
        ui,
        "edit-can-remove",
        Value::Bool(e.id.is_some_and(|id| id != FIRST)),
    );
    show_players(st, ui);
}

/// Where a direction goes from control `i` of the edit screen.
fn editor_move(i: usize, a: NavAction) -> usize {
    let end = FIRST_PICTURE + PICTURES;
    if i < FIRST_COLOR {
        return if a == NavAction::Down { FIRST_COLOR } else { i };
    }
    let (start, columns, count) = if i < FIRST_PICTURE {
        (FIRST_COLOR, COLORS, COLORS)
    } else {
        (FIRST_PICTURE, PICTURE_COLUMNS, PICTURES)
    };
    let (n, column) = (i - start, (i - start) % columns);
    match a {
        NavAction::Left if column > 0 => i - 1,
        NavAction::Right if column + 1 < columns && n + 1 < count => i + 1,
        NavAction::Up if n >= columns => i - columns,
        NavAction::Up if start == FIRST_PICTURE => FIRST_COLOR + column,
        NavAction::Up => 0,
        NavAction::Down if start == FIRST_COLOR => FIRST_PICTURE + column.min(PICTURE_COLUMNS - 1),
        NavAction::Down if i + columns < end => i + columns,
        _ => i,
    }
}

/// Where a direction goes from the last row of pictures down to Save, and
/// from Save and Remove (if there is one).
fn buttons_move(i: usize, remove: bool, a: NavAction) -> usize {
    match a {
        NavAction::Up => SAVE - PICTURE_COLUMNS,
        NavAction::Right if remove => REMOVE,
        NavAction::Right => i,
        _ => SAVE,
    }
}

/// The edit screen's input: the arrows move over its controls, A types the
/// name or picks the color or picture, Start adds a new player, B saves
/// changes (or drops a new player), X removes.
pub fn editor_input(
    st: &mut State,
    ui: &ComponentInstance,
    actions: &[NavAction],
    frame: &InputFrame,
) {
    let fresh = |code: &str| frame.codes.iter().any(|c| c == code) && !st.held.contains(code);
    let mut done = fresh("Pad:Start") || fresh("Key:S");
    let mut remove = fresh("Pad:West") || fresh("Key:Delete");
    let Some(mut e) = st.editing.take() else {
        st.screen = Screen::Players;
        return;
    };
    let mut actions = actions.to_vec();
    if std::mem::take(&mut st.back_clicked) {
        actions.push(NavAction::Back);
    }
    for ev in std::mem::take(&mut st.player_events) {
        match ev {
            PlayerEvent::Control(i) => {
                e.item = i.min(FIRST_PICTURE + PICTURES - 1);
                actions.push(NavAction::Accept);
            }
            PlayerEvent::Done => done = true,
            PlayerEvent::Remove => remove = true,
            _ => {}
        }
    }
    let mut back = false;
    let mut changed = false;
    for a in actions {
        match a {
            NavAction::Accept if e.item == 0 => {
                // The name a new player comes with isn't worth editing.
                let given = e.id.is_none() && e.name.starts_with("Player ");
                let typing = Typing::player_name(if given { "" } else { &e.name });
                st.editing = Some(e);
                return start_typing(st, ui, typing);
            }
            NavAction::Accept if e.item == SAVE => done = true,
            NavAction::Accept if e.item == REMOVE => remove = true,
            NavAction::Accept if e.item < FIRST_PICTURE => e.color = e.item - FIRST_COLOR,
            NavAction::Accept => e.picture = e.item - FIRST_PICTURE,
            NavAction::Back | NavAction::Menu => back = true,
            NavAction::PrevPage | NavAction::NextPage => {}
            _ if e.item >= SAVE || st.places && a == NavAction::Down && e.item + PICTURE_COLUMNS >= SAVE => {
                e.item = buttons_move(e.item, e.id.is_some_and(|id| id != FIRST), a);
            }
            _ => e.item = editor_move(e.item, a),
        }
        changed = true;
    }
    if remove && let Some(id) = e.id {
        st.editing = Some(e);
        return ask_remove(st, ui, id);
    }
    // B keeps changes to a player, but not a new one.
    if done || (back && e.id.is_some()) {
        match e.id {
            Some(id) => {
                if let Some(p) = st.players.players.iter_mut().find(|p| p.id == id) {
                    (p.name, p.color, p.picture) = (e.name.clone(), e.color, e.picture);
                }
            }
            None => {
                st.players.add(e.name.clone(), e.color, e.picture);
                st.player_item = st.players.players.len() - 1;
            }
        }
        save_players(st);
    }
    if done || back {
        return close_editor(st, ui, e.from);
    }
    st.editing = Some(e);
    if changed {
        show_editor(st, ui);
    }
}

fn close_editor(st: &mut State, ui: &ComponentInstance, to: Screen) {
    st.editing = None;
    st.screen = to;
    st.player_item = st.player_item.min(st.players.players.len());
    show_players(st, ui);
    if to == Screen::Settings {
        st.settings_item = st.settings_item.min(rows(st) - 1);
        show_settings(st, ui);
    }
}

/// The typed name, back on the edit screen. Blank keeps the old one.
pub fn name_typed(st: &mut State, ui: &ComponentInstance, name: Option<String>) {
    if let (Some(e), Some(name)) = (&mut st.editing, name.filter(|n| !n.trim().is_empty())) {
        e.name = name.trim().chars().take(NAME_LENGTH).collect();
    }
    st.screen = Screen::EditPlayer;
    show_editor(st, ui);
}

/// Open the remove dialog, or say why the player can't go.
pub fn ask_remove(st: &mut State, ui: &ComponentInstance, id: u32) {
    let why = if id == FIRST {
        "The first player can't be removed"
    } else if (id == st.players.current && st.session.is_some()) || link::plays(st, id) {
        "Quit their game first"
    } else if !has_players(ui) {
        "This skin has no screens for players"
    } else {
        st.removing = Some(Removing { id, remove: false });
        st.player_events.clear();
        return show_players(st, ui);
    };
    toast(st, why.into());
}

/// The remove dialog's input: it starts on Keep, and B keeps.
pub fn remove_input(st: &mut State, ui: &ComponentInstance, actions: &[NavAction]) {
    let mut answer = std::mem::take(&mut st.player_events)
        .iter()
        .find_map(|e| match e {
            PlayerEvent::Answer(yes) => Some(*yes),
            _ => None,
        });
    // The dialog covers the screen: taps there don't count.
    st.settings_events.clear();
    st.back_clicked = false;
    let Some(r) = &mut st.removing else { return };
    let id = r.id;
    for a in actions {
        match a {
            NavAction::Left => r.remove = false,
            NavAction::Right => r.remove = true,
            NavAction::Accept => answer = answer.or(Some(r.remove)),
            NavAction::Back | NavAction::Menu => answer = Some(false),
            _ => {}
        }
    }
    let Some(yes) = answer else {
        if !actions.is_empty() {
            show_players(st, ui);
        }
        return;
    };
    st.removing = None;
    if yes {
        let name = st
            .players
            .get(id)
            .map(|p| p.name.clone())
            .unwrap_or_default();
        if id == st.players.current {
            switch_to(st, ui, FIRST);
        }
        match st.players.remove(id, &st.shared) {
            Ok(()) => {
                save_players(st);
                toast(st, format!("Removed {name}"));
                if let Some(e) = &st.editing {
                    return close_editor(st, ui, e.from);
                }
            }
            Err(e) => {
                log::error!("removing player {id}: {e}");
                toast(st, format!("Couldn't remove {name}: {e}"));
            }
        }
    }
    show_players(st, ui);
    if st.screen == Screen::Settings {
        show_settings(st, ui);
    }
}

/// Settings › Players' rows: the players, Add a player, Ask at start.
pub fn rows(st: &State) -> usize {
    st.players.players.len() + 2
}

pub fn ask_row(st: &State) -> usize {
    rows(st) - 1
}

/// The rows for the skin, the selected one's help, and what a selected
/// player has.
pub fn settings_rows(st: &State) -> (Vec<Value>, String, Vec<Value>) {
    let mut rows: Vec<Value> = st
        .players
        .players
        .iter()
        .map(|p| {
            let detail = if p.id == st.players.current {
                "Playing now".into()
            } else {
                player_detail(st, p, false)
            };
            skin::setting_row(&p.name, &detail, false)
        })
        .collect();
    rows.push(skin::setting_row("Add a player", "", false));
    let ask = skin::setting_row(
        "Ask who's playing at start",
        if st.players.ask { "On" } else { "Off" },
        true,
    );
    rows.push(skin::with_kind(ask, "toggle", &[], Vec::new()));
    let Some(p) = st.players.players.get(st.settings_item) else {
        let help = if st.settings_item == ask_row(st) {
            "With more than one player, Tessera asks who's playing when it starts. Off, it carries on as whoever played last."
        } else {
            "Someone else who plays here, with their own saves, favorites and settings. Everyone shares the games, BIOS files and shaders."
        };
        return (rows, help.into(), Vec::new());
    };
    let f = facts(st, p.id);
    let lines = [
        ("Time played", time_text(f.time)),
        ("Games with a save", f.saves.to_string()),
        ("Save states", f.states.to_string()),
        ("Screenshots", f.screenshots.to_string()),
        ("Favorites", f.favorites.to_string()),
    ];
    let help = format!(
        "Saves, favorites and settings are {}'s own. Everyone shares the games, BIOS files and shaders.",
        p.name
    );
    (
        rows,
        help,
        lines.iter().map(|(l, v)| skin::stat_line(l, v)).collect(),
    )
}

/// A (or a click) on row `i` of Settings › Players.
pub fn change_row(st: &mut State, ui: &ComponentInstance, i: usize) {
    st.settings_item = i;
    if i == ask_row(st) {
        st.players.ask = !st.players.ask;
        save_players(st);
    } else {
        let player = st.players.players.get(i).cloned();
        open_editor(st, ui, player);
    }
}

/// Y on a player in Settings › Players: play as them, unless a game runs.
pub fn play_as_row(st: &mut State, ui: &ComponentInstance) {
    let Some(id) = st.players.players.get(st.settings_item).map(|p| p.id) else {
        return;
    };
    if st.session.is_some() {
        toast(st, "Quit the game to switch players".into());
    } else {
        play_as(st, ui, id);
    }
}

/// Whether to ask who's playing at start.
pub fn asks(players: &Players, ui: &ComponentInstance) -> bool {
    players.ask && players.several() && has_players(ui)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_edit_screen_moves_as_drawn() {
        use NavAction::*;
        let path =
            |from: usize, moves: &[NavAction]| moves.iter().fold(from, |i, &a| editor_move(i, a));
        assert_eq!(path(0, &[Up, Left, Right]), 0);
        assert_eq!(path(0, &[Down, Right, Right]), 3, "the third color");
        assert_eq!(path(8, &[Right]), 8, "the last color");
        assert_eq!(
            path(8, &[Down]),
            13,
            "past the pictures' columns: the last one"
        );
        assert_eq!(
            path(1, &[Down, Down, Down]),
            14,
            "the second row of pictures, and no further"
        );
        assert_eq!(path(18, &[Right, Up, Up, Up]), 0);
        assert_eq!(path(9, &[Left]), 9);
    }

    #[test]
    fn times_in_words() {
        let said: Vec<String> = [0, 20, 60, 7_800, 43_200]
            .into_iter()
            .map(time_text)
            .collect();
        assert_eq!(
            said,
            ["None yet", "Under a minute", "1 min", "2 h 10 min", "12 h"]
        );
    }

    #[test]
    fn players_share_folders_but_not_settings() {
        let dir = tempfile::tempdir().unwrap();
        let shared = Paths::new(dir.path(), dir.path());
        let (mut main, ok) = load_config(&shared, FIRST);
        assert!(ok);
        main.paths.roms.push("/roms".into());
        main.general.auto_resume = false;
        main.save(&shared.config_file).unwrap();

        let (mut own, _) = load_config(&shared, 1);
        assert_eq!(own.paths.roms, main.paths.roms);
        assert!(own.general.auto_resume, "their own");

        // A folder they add is everyone's.
        own.paths.roms.push("/more".into());
        own.general.library_view = LibraryView::List;
        save_shared(&shared, &own);
        let (main, _) = load_config(&shared, FIRST);
        assert_eq!(main.paths.roms.len(), 2);
        assert_eq!(main.general.library_view, LibraryView::Grid);
        assert!(!main.general.auto_resume);
    }
}
