//! The four places of a skin that has them (the skin's `places`, as the
//! built-in one): Home, Library, Search and Settings, in a rail at the left
//! or, on an upright screen, a bar at the bottom. How the caret moves in
//! each and between them, and a game's options.
//!
//! Skins without `places` keep the bar of Home, Systems and All games, in
//! `lib.rs`.

use tessera_session::storage::{GameFiles, Slot};

use super::*;

/// The places, as the skin numbers them (`nav-icon`, `place-clicked`). Who's
/// playing comes after them, with more than one player.
pub const HOME: u8 = 0;
pub const LIBRARY: u8 = 1;
pub const SEARCH: u8 = 2;
pub const SETTINGS: u8 = 3;
pub const PLAYER: u8 = 4;

/// What's at the end of the Library's list of systems (`nav-icon` there).
const KIND: u8 = 1;
const VIEW: u8 = 2;
const OPEN_FILE: u8 = 3;

/// Home's rows (`home-row`).
const HERO: usize = 0;
const RECENT: usize = 1;
const SYSTEMS_ROW: usize = 2;

/// Whether the skin has the four places.
pub fn on(ui: &ComponentInstance) -> bool {
    matches!(ui.get_property("places"), Ok(Value::Bool(true)))
}

/// An upright screen has the places along the bottom.
pub fn upright(ui: &ComponentInstance) -> bool {
    let size = ui.window().size();
    size.height > size.width
}

/// How many columns the skin says it draws, at least one.
fn columns(ui: &ComponentInstance, name: &str) -> usize {
    skin::get_number(ui, name).max(1.0) as usize
}

/// The place the screen is in.
fn current(st: &State) -> u8 {
    match st.screen {
        Screen::Library => LIBRARY,
        Screen::Search => SEARCH,
        Screen::Settings => SETTINGS,
        _ => HOME,
    }
}

/// Go to a place, the caret on what's in it.
pub fn go(st: &mut State, ui: &ComponentInstance, place: u8) {
    if place == current(st) && place != HOME {
        // Settings' pages, or the top of the others.
        let row = if place == SETTINGS {
            ROW_TABS
        } else {
            ROW_CONTENT
        };
        if place == SETTINGS {
            st.settings_sub.clear();
            st.settings_item = first_row(st);
            show_settings(st, ui);
        }
        set_nav_row(st, ui, row);
        return;
    }
    let from = if st.screen == Screen::Library {
        Screen::Library
    } else {
        Screen::TvHome
    };
    leave_search(st, ui);
    if st.screen == Screen::Settings {
        st.settings_sub.clear();
        st.capture = None;
        st.confirm_delete = false;
    }
    set_nav_row(st, ui, ROW_CONTENT);
    match place {
        LIBRARY => {
            st.screen = Screen::Library;
            let keep = selected_location(st);
            refresh_library(st, ui, keep);
        }
        SEARCH => {
            st.screen = from;
            open_search(st, ui);
        }
        SETTINGS => open_settings(st, ui, from),
        PLAYER => players::open_picker(st, ui),
        _ => show_tv_home_screen(st, ui),
    }
}

/// Put the caret on the places, on the one the screen is in.
fn to_places(st: &mut State, ui: &ComponentInstance) {
    // Over a paused game the settings have no places to go to.
    if st.screen == Screen::Settings && st.settings_from == Screen::Paused {
        return;
    }
    set_nav_row(st, ui, ROW_BAR);
    set_nav_icon(st, ui, current(st));
}

/// Where a direction takes the caret along the places: the one it's on, or
/// `None` back to the screen.
fn along(at: u8, last: u8, upright: bool, a: NavAction) -> Option<u8> {
    let (back, forward, away) = if upright {
        (NavAction::Left, NavAction::Right, NavAction::Up)
    } else {
        (NavAction::Up, NavAction::Down, NavAction::Right)
    };
    if a == away {
        None
    } else if a == back {
        Some(at.saturating_sub(1))
    } else if a == forward {
        Some((at + 1).min(last))
    } else {
        Some(at)
    }
}

/// What the places do with `a` while the caret is on them. `Some(true)` when
/// the screen changed, `Some(false)` when they took it, `None` when the
/// caret is elsewhere.
fn on_places(st: &mut State, ui: &ComponentInstance, a: NavAction) -> Option<bool> {
    if st.nav_row != ROW_BAR {
        return None;
    }
    match a {
        NavAction::Accept => {
            go(st, ui, st.nav_icon);
            return Some(true);
        }
        NavAction::Menu => {
            go(st, ui, SETTINGS);
            return Some(true);
        }
        NavAction::PrevPage | NavAction::NextPage => return None,
        _ => {}
    }
    let last = if players::can_switch(st, ui) {
        PLAYER
    } else {
        SETTINGS
    };
    let to = if a == NavAction::Back {
        None
    } else {
        along(st.nav_icon, last, upright(ui), a)
    };
    match to {
        Some(to) => set_nav_icon(st, ui, to),
        None if st.screen == Screen::Settings && st.settings_sub.is_empty() => {
            set_nav_row(st, ui, ROW_TABS)
        }
        None => set_nav_row(st, ui, ROW_CONTENT),
    }
    Some(false)
}

// --- Home ------------------------------------------------------------------

/// Home's caret: the last game's buttons, the games before it, or the
/// systems; and which of them.
fn home_step(
    row: usize,
    item: usize,
    counts: [usize; 3],
    columns: usize,
    a: NavAction,
) -> Option<(usize, usize)> {
    let count = counts[row];
    let near = |row: Option<usize>| row.map(|r| (r, 0));
    match a {
        NavAction::Left if item > 0 && (row != SYSTEMS_ROW || !item.is_multiple_of(columns)) => {
            Some((row, item - 1))
        }
        NavAction::Left => None,
        NavAction::Right
            if item + 1 < count && (row != SYSTEMS_ROW || !(item + 1).is_multiple_of(columns)) =>
        {
            Some((row, item + 1))
        }
        NavAction::Up if row == SYSTEMS_ROW && item >= columns => Some((row, item - columns)),
        NavAction::Up => near((0..row).rev().find(|&r| counts[r] > 0)).or(Some((row, item))),
        NavAction::Down if row == SYSTEMS_ROW => {
            let to = nav::grid_move(item, count, columns, a);
            (to != item).then_some((row, to))
        }
        NavAction::Down => near((row + 1..3).find(|&r| counts[r] > 0)),
        _ => Some((row, item)),
    }
}

fn home_counts(st: &State) -> [usize; 3] {
    [
        if st.tv_count > 0 { 2 } else { 0 },
        st.tv_count.saturating_sub(1),
        st.system_count,
    ]
}

/// Whether a game goes on where it was left.
fn left_off(st: &State, entry: &Entry) -> bool {
    let files = GameFiles {
        key: entry.files_key(),
    };
    st.config.general.auto_resume && files.state(&st.paths, Slot::Auto).exists()
}

/// Put Home's systems and caret in the skin; its games are `show_tv_home`'s.
pub fn show_home(st: &mut State, ui: &ComponentInstance) {
    st.maker = 0;
    show_systems(st, ui);
    show_home_caret(st, ui);
    let resumes = recent_entries(st)
        .first()
        .is_some_and(|&i| left_off(st, &st.entries[i]));
    skin::set_if_changed(ui, "home-resumes", Value::Bool(resumes));
}

fn show_home_caret(st: &mut State, ui: &ComponentInstance) {
    let counts = home_counts(st);
    if counts[st.home_row] == 0 {
        st.home_row = (0..3).find(|&r| counts[r] > 0).unwrap_or(0);
        st.home_item = 0;
    }
    st.home_item = st.home_item.min(counts[st.home_row].saturating_sub(1));
    skin::set_if_changed(ui, "home-row", Value::Number(st.home_row as f64));
    skin::set_if_changed(ui, "home-item", Value::Number(st.home_item as f64));
}

/// Home's input. The arrows move over the last game's buttons, the games
/// before it and the systems; A plays, or opens a system's games; Y opens a
/// game's options, X makes it a favorite, Select asks who's playing.
pub fn home_input(
    st: &mut State,
    ui: &ComponentInstance,
    actions: &[NavAction],
    frame: &InputFrame,
    now: Instant,
) {
    poll_library(st, ui, now);
    let fresh = |code: &str| frame.codes.iter().any(|c| c == code) && !st.held.contains(code);
    let (options, favorite) = (
        fresh("Pad:North") || fresh("Key:Tab"),
        fresh("Pad:West") || fresh("Key:Space"),
    );
    let select = fresh("Pad:Back") || fresh("Key:V");
    if fresh("Key:O") {
        st.want_file = true;
    }
    let search = fresh("Key:/");
    // With no games, Home has the library's buttons to add some.
    for ev in std::mem::take(&mut st.library_events) {
        match ev {
            LibraryEvent::AddFolder if can_add_game_folder(st) => {
                change_folder_row(st, ui, FolderRow::AddGames);
            }
            LibraryEvent::OpenFile => st.want_file = true,
            _ => {}
        }
    }
    if search {
        return go(st, ui, SEARCH);
    }
    if players::switch_asked(st, ui, select) {
        return;
    }
    let recent = recent_entries(st);
    // The game the caret is on: the last one, or one of those before it.
    let focused = |st: &State| match (st.nav_row, st.home_row) {
        (ROW_CONTENT, HERO) => recent.first().copied(),
        (ROW_CONTENT, RECENT) => recent.get(st.home_item + 1).copied(),
        _ => None,
    };
    let play = |st: &mut State, i: usize| {
        let entry = st.entries[i].clone();
        start_game(st, ui, link::Game::entry(&entry));
    };
    if let Some(i) = st.options_asked.take() {
        if let Some(&e) = recent.get(i) {
            open_options(st, ui, e);
        }
        return;
    }
    if let Some(i) = st.tv_clicked.take() {
        if let Some(&e) = usize::try_from(i).ok().and_then(|i| recent.get(i)) {
            play(st, e);
        }
        return;
    }
    if let Some(i) = st.system_opened.take() {
        return open_system(st, ui, i);
    }
    if options && let Some(e) = focused(st) {
        return open_options(st, ui, e);
    }
    if favorite && let Some(e) = focused(st) {
        toggle_favorite(st, e);
    }
    for &a in actions {
        match on_places(st, ui, a) {
            Some(true) => return,
            Some(false) => continue,
            None => {}
        }
        match a {
            NavAction::Accept if st.entries.is_empty() => {
                if st.scan.is_none() && can_add_game_folder(st) {
                    change_folder_row(st, ui, FolderRow::AddGames);
                }
                return;
            }
            NavAction::Accept => {
                return match (st.home_row, focused(st)) {
                    (HERO, Some(e)) if st.home_item == 1 => open_options(st, ui, e),
                    (HERO | RECENT, Some(e)) => play(st, e),
                    (SYSTEMS_ROW, _) if st.system_count > 0 => open_system(st, ui, st.home_item),
                    _ => {}
                };
            }
            NavAction::Menu => return go(st, ui, SETTINGS),
            NavAction::Back | NavAction::PrevPage | NavAction::NextPage => {}
            _ => {
                let cols = columns(ui, "system-columns");
                match home_step(st.home_row, st.home_item, home_counts(st), cols, a) {
                    Some((row, item)) => (st.home_row, st.home_item) = (row, item),
                    // Off the edge the places are on.
                    None if (a == NavAction::Left && !upright(ui))
                        || (a == NavAction::Down && upright(ui)) =>
                    {
                        to_places(st, ui)
                    }
                    None => {}
                }
                show_home_caret(st, ui);
            }
        }
    }
}

// --- Library ---------------------------------------------------------------

/// The buttons after the Library's systems that there are.
fn library_buttons(st: &State) -> Vec<u8> {
    let mut buttons = Vec::new();
    if st.browse.kinds.len() > 1 {
        buttons.push(KIND);
    }
    buttons.push(VIEW);
    if st.pick_file.is_some() {
        buttons.push(OPEN_FILE);
    }
    buttons
}

/// What the places, the systems over the games and the edges of the games do
/// with `a`. As [`on_places`]: `None` when it's the games'.
pub fn library_input(
    st: &mut State,
    ui: &ComponentInstance,
    a: NavAction,
    columns: usize,
    events: &mut Vec<LibraryEvent>,
) -> Option<bool> {
    match a {
        NavAction::PrevPage => {
            events.push(LibraryEvent::System(st.browse.prev_filter()));
            return Some(false);
        }
        NavAction::NextPage => {
            events.push(LibraryEvent::System(st.browse.next_filter()));
            return Some(false);
        }
        _ => {}
    }
    if let Some(took) = on_places(st, ui, a) {
        return Some(took);
    }
    let upright = upright(ui);
    if st.nav_row == ROW_CONTENT {
        let shown = st.browse.shown.len();
        let last_row = shown == 0 || st.selected / columns == (shown - 1) / columns;
        match a {
            NavAction::Up if st.selected < columns => set_nav_row(st, ui, ROW_TABS),
            // B goes to the top first, then Home.
            NavAction::Back if st.selected >= columns => st.selected = 0,
            NavAction::Left if !upright && st.selected.is_multiple_of(columns) => to_places(st, ui),
            NavAction::Down if upright && last_row => to_places(st, ui),
            // Along a row, not round its ends.
            NavAction::Left if st.selected.is_multiple_of(columns) => {}
            NavAction::Right if (st.selected + 1).is_multiple_of(columns) => {}
            _ => return None,
        }
        return Some(false);
    }
    let buttons = library_buttons(st);
    let at = buttons.iter().position(|&b| b == st.nav_icon);
    let filter = st.browse.filter;
    match (a, at) {
        (NavAction::Menu, _) => return None,
        (NavAction::Left, Some(0)) => set_nav_icon(st, ui, 0),
        (NavAction::Left, Some(i)) => set_nav_icon(st, ui, buttons[i - 1]),
        (NavAction::Left, None) if filter > 0 => events.push(LibraryEvent::System(filter - 1)),
        (NavAction::Left, None) if !upright => to_places(st, ui),
        (NavAction::Right, Some(i)) if i + 1 < buttons.len() => {
            set_nav_icon(st, ui, buttons[i + 1])
        }
        (NavAction::Right, None) if filter + 1 < st.browse.filters.len() => {
            events.push(LibraryEvent::System(filter + 1))
        }
        (NavAction::Right, None) => set_nav_icon(st, ui, buttons[0]),
        (NavAction::Accept, Some(i)) => match buttons[i] {
            KIND => events.push(LibraryEvent::Kind),
            VIEW => events.push(LibraryEvent::View(other_view(st))),
            _ => events.push(LibraryEvent::OpenFile),
        },
        (NavAction::Down | NavAction::Accept | NavAction::Back, _) => {
            set_nav_row(st, ui, ROW_CONTENT)
        }
        _ => {}
    }
    Some(false)
}

/// Star or unstar an entry, and say so.
pub fn toggle_favorite(st: &mut State, entry: usize) {
    let (key, title) = (
        st.entries[entry].files_key(),
        st.entries[entry].title.clone(),
    );
    let change = if st.played.toggle_favorite(&key) {
        "added to"
    } else {
        "removed from"
    };
    toast(st, format!("{title} {change} favorites"));
}

// --- Search ----------------------------------------------------------------

/// The on-screen keys as the skin draws them, six to a row: the letters, the
/// digits, `'-.&` and Space, then Delete, Clear and Done, which are wider.
/// Numbered as everywhere (`SEARCH_KEYS`).
const KEY_COLUMNS: usize = 6;
const KEY_ORDER: &str = "abcdefghijklmnopqrstuvwxyz1234567890'-.&";

fn key_cells() -> Vec<usize> {
    let mut cells: Vec<usize> = KEY_ORDER
        .chars()
        .filter_map(|c| SEARCH_KEYS.chars().position(|k| k == c))
        .collect();
    cells.extend([
        KEY_SPACE, KEY_SPACE, KEY_DELETE, KEY_DELETE, KEY_CLEAR, KEY_CLEAR, KEY_DONE, KEY_DONE,
    ]);
    cells
}

/// The key at the top left.
pub fn first_key() -> usize {
    key_cells()[0]
}

/// The key a direction moves to, or `None` off the edge.
pub fn key_move(key: usize, a: NavAction) -> Option<usize> {
    let cells = key_cells();
    let first = cells.iter().position(|&k| k == key).unwrap_or(0);
    let last = cells.iter().rposition(|&k| k == key).unwrap_or(0);
    let to = match a {
        NavAction::Left => (!first.is_multiple_of(KEY_COLUMNS)).then(|| first - 1),
        NavAction::Right => (!(last + 1).is_multiple_of(KEY_COLUMNS)).then(|| last + 1),
        NavAction::Up => first.checked_sub(KEY_COLUMNS),
        NavAction::Down => Some(first + KEY_COLUMNS).filter(|&c| c < cells.len()),
        _ => Some(first),
    };
    to.map(|c| cells[c])
}

/// What a direction does in Search: over the keys (at the left, or under the
/// results on an upright screen), the results in their grid, the button with
/// the systems over them, and out to the places. As [`on_places`]; `None` when `a` is Search's own.
pub fn search_input(
    st: &mut State,
    ui: &ComponentInstance,
    a: NavAction,
    keys: bool,
) -> Option<bool> {
    if let Some(took) = on_places(st, ui, a) {
        return Some(took);
    }
    // The caret is on the button with the systems, over the rest.
    if st.nav_row == ROW_TABS {
        match a {
            NavAction::Left => step_scope(st, ui, -1),
            NavAction::Right | NavAction::Accept => step_scope(st, ui, 1),
            NavAction::Down | NavAction::Back => set_nav_row(st, ui, ROW_CONTENT),
            NavAction::Up => {}
            _ => return None,
        }
        return Some(false);
    }
    if !matches!(
        a,
        NavAction::Up | NavAction::Down | NavAction::Left | NavAction::Right
    ) {
        return None;
    }
    let (upright, results) = (upright(ui), st.browse.shown.len());
    let first = (results > 0).then_some(0);
    match st.search_result {
        Some(i) => {
            let cols = columns(ui, "search-columns");
            let to = nav::grid_move(i, results, cols, a);
            match a {
                NavAction::Left if !i.is_multiple_of(cols) => st.search_result = Some(to),
                NavAction::Left if upright => {}
                NavAction::Left if keys => st.search_result = None,
                NavAction::Left => to_places(st, ui),
                NavAction::Right if (i + 1).is_multiple_of(cols) => {}
                NavAction::Up if to == i && keys => set_nav_row(st, ui, ROW_TABS),
                NavAction::Up if to == i => st.search_result = None,
                NavAction::Down if to == i && upright && keys => st.search_result = None,
                NavAction::Down if to == i && upright => to_places(st, ui),
                _ => st.search_result = Some(to),
            }
        }
        None if keys => match key_move(st.search_key, a) {
            Some(k) => st.search_key = k,
            None if a == NavAction::Left && !upright => to_places(st, ui),
            None if a == NavAction::Down && upright => to_places(st, ui),
            None if a == NavAction::Right && !upright => st.search_result = first,
            None if a == NavAction::Up && upright && results > 0 => st.search_result = first,
            None if a == NavAction::Up => set_nav_row(st, ui, ROW_TABS),
            None => {}
        },
        // The caret is in the field.
        None => match a {
            NavAction::Down if results > 0 => st.search_result = first,
            NavAction::Down if upright => to_places(st, ui),
            NavAction::Left if !upright && st.browse.query.is_empty() => to_places(st, ui),
            NavAction::Up => set_nav_row(st, ui, ROW_TABS),
            NavAction::Right if st.browse.query.is_empty() => set_nav_row(st, ui, ROW_TABS),
            _ => {}
        },
    }
    Some(false)
}

/// Search ends: every system shows in the Library again, as it did before.
pub fn leave_search(st: &mut State, ui: &ComponentInstance) {
    if st.screen != Screen::Search {
        return;
    }
    st.browse.query.clear();
    st.browse.searching = false;
    st.browse.system = None;
    st.search_result = None;
    st.options_asked = None;
    skin::set(ui, "library-system", Value::String("".into()));
    // Before the Library shows: its field would open the search again.
    skin::set_if_changed(ui, "searching", Value::Bool(false));
    if let Some((filter, kind)) = st.search_filter.take() {
        st.browse.pick(filter);
        st.browse.kind = kind;
    }
}

// --- Settings --------------------------------------------------------------

/// What the places and Settings' list of pages do with `a`. As
/// [`on_places`]: `None` when it's the page's.
pub fn settings_input(
    st: &mut State,
    ui: &ComponentInstance,
    a: NavAction,
    steps: bool,
) -> Option<bool> {
    if let Some(took) = on_places(st, ui, a) {
        return Some(took);
    }
    if !st.settings_sub.is_empty() {
        return None;
    }
    if st.nav_row != ROW_TABS {
        // Left goes to the pages from a row it doesn't change.
        if a == NavAction::Left && !steps {
            set_nav_row(st, ui, ROW_TABS);
            return Some(false);
        }
        return None;
    }
    let (upright, pages) = (upright(ui), settings_pages().len());
    let page = match a {
        NavAction::Up => st.settings_page.saturating_sub(1),
        NavAction::Down if st.settings_page + 1 < pages => st.settings_page + 1,
        NavAction::Down if upright => {
            to_places(st, ui);
            return Some(false);
        }
        NavAction::Left if !upright => {
            to_places(st, ui);
            return Some(false);
        }
        NavAction::Right | NavAction::Accept => {
            set_nav_row(st, ui, ROW_CONTENT);
            return Some(false);
        }
        NavAction::Down | NavAction::Left => return Some(false),
        _ => return None,
    };
    st.settings_page = page;
    st.settings_item = first_row(st);
    show_settings(st, ui);
    Some(false)
}

// --- A game's options --------------------------------------------------------

/// What can be done with a game besides playing it.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Choice {
    Play,
    FromStart,
    SaveStates,
    Favorite,
    Settings,
    /// Not a game's: a setting's choice, by its place in the list.
    Value(usize),
}

/// A game's options, or a setting's choices, open over the screen.
pub struct Options {
    /// Where the game is: the library can change under them. Empty for a
    /// setting's choices.
    location: String,
    choices: Vec<Choice>,
    item: usize,
}

/// Open the options of the game at `entry`.
pub fn open_options(st: &mut State, ui: &ComponentInstance, entry: usize) {
    let e = &st.entries[entry];
    let files = GameFiles { key: e.files_key() };
    let left_off = left_off(st, e);
    let has_settings = e
        .system
        .is_some_and(|s| system_kind(s).is_some_and(|k| !k.settings().is_empty()));
    let mut choices = vec![Choice::Play];
    if left_off {
        choices.push(Choice::FromStart);
    }
    if files.last_slot(&st.paths).is_some() {
        choices.push(Choice::SaveStates);
    }
    choices.push(Choice::Favorite);
    if has_settings {
        choices.push(Choice::Settings);
    }
    let favorite = st.played.is_favorite(&files.key);
    let rows = choices
        .iter()
        .map(|c| {
            let (label, icon) = match c {
                Choice::Play if left_off => ("Resume", "play"),
                Choice::Play => ("Play", "play"),
                Choice::FromStart => ("Start from the beginning", "reset"),
                Choice::SaveStates => ("Load a save state", "load"),
                Choice::Favorite if favorite => ("Remove from favorites", "star"),
                Choice::Favorite => ("Add to favorites", "star"),
                Choice::Settings => ("Settings for this game", "settings"),
                Choice::Value(_) => ("", ""),
            };
            skin::menu_entry(label, "", icon)
        })
        .collect();
    let picture = st
        .pictures
        .get_or_insert_with(|| load_pictures(&st.paths))
        .get(&files.key)
        .cloned();
    let game = skin::game(
        &e.title,
        e.system_name(),
        e.in_color(),
        picture.unwrap_or_default(),
        &monogram(&e.title),
        &e.label,
        favorite,
        "",
    );
    st.options = Some(Options {
        location: e.location.clone(),
        choices,
        item: 0,
    });
    st.options_clicked = None;
    skin::set(ui, "options-game", game);
    skin::set(ui, "options-item", Value::Number(0.0));
    skin::set(ui, "options", skin::model(rows));
}

/// Open the choices of the selected setting, `label`, on the one it has.
pub fn open_choices(st: &mut State, ui: &ComponentInstance, label: &str, names: &[String], at: usize) {
    let rows = names.iter().enumerate().map(|(i, n)| skin::menu_entry(n, "", if i == at { "check" } else { "" })).collect();
    let item = at.min(names.len().saturating_sub(1));
    st.options = Some(Options { location: String::new(), choices: (0..names.len()).map(Choice::Value).collect(), item });
    st.options_clicked = None;
    skin::set(ui, "options-game", skin::game(label, "", Default::default(), Default::default(), "", "", false, ""));
    skin::set(ui, "options-item", Value::Number(item as f64));
    skin::set(ui, "options", skin::model(rows));
}

/// Close them.
pub fn close_options(st: &mut State, ui: &ComponentInstance) {
    if st.options.take().is_some() {
        skin::set(ui, "options", skin::model(Vec::new()));
    }
}

/// The options' input: Up and Down move, A picks, B closes them.
pub fn options_input(
    st: &mut State,
    ui: &ComponentInstance,
    actions: &[NavAction],
    frame: &InputFrame,
    now: Instant,
) {
    let fresh = |code: &str| frame.codes.iter().any(|c| c == code) && !st.held.contains(code);
    let mut close = fresh("Pad:North") || fresh("Key:Tab");
    let mut picked = None;
    // Nothing under them hears a tap.
    (
        st.clicked,
        st.tv_clicked,
        st.options_asked,
        st.place_clicked,
    ) = (None, None, None, None);
    let Some(o) = &mut st.options else { return };
    match st.options_clicked.take() {
        Some(i) => match usize::try_from(i).ok().filter(|&i| i < o.choices.len()) {
            Some(i) => picked = Some(i),
            None => close = true,
        },
        None => {
            for &a in actions {
                match a {
                    NavAction::Up | NavAction::Down => {
                        o.item = nav::list_move(o.item, o.choices.len(), a)
                    }
                    NavAction::Accept => picked = Some(o.item),
                    NavAction::Back | NavAction::Menu => close = true,
                    _ => {}
                }
            }
            skin::set_number_if_changed(ui, "options-item", o.item as f64);
        }
    }
    let choice = picked.map(|i| (o.choices[i], o.location.clone()));
    if close || choice.is_some() {
        close_options(st, ui);
    }
    let Some((choice, location)) = choice else {
        return;
    };
    if let Choice::Value(c) = choice {
        super::choices::choose(st, ui, st.settings_item, c, frame, now);
        return show_settings(st, ui);
    }
    let Some(entry) = st.entries.iter().position(|e| e.location == location) else {
        return;
    };
    if choice == Choice::Favorite {
        toggle_favorite(st, entry);
        return match st.screen {
            Screen::TvHome => show_tv_home(st, ui),
            Screen::Search => show_search(st, ui),
            _ => refresh_library(st, ui, Some(location)),
        };
    }
    // Back to this game after it, if it wasn't the one the caret was on.
    let at = st.browse.shown.iter().position(|&e| e == entry);
    match st.screen {
        Screen::Library => st.selected = at.unwrap_or(st.selected),
        Screen::Search => st.search_result = at,
        _ => {}
    }
    let game = link::Game::entry(&st.entries[entry]);
    start_game(st, ui, game);
    st.nav.swallow(frame.codes.iter().map(String::as_str), now);
    // It may need firmware, and not start.
    if st.screen != Screen::Playing {
        return;
    }
    match choice {
        Choice::FromStart => {
            if let Some(s) = st.session.as_mut() {
                s.reset();
                // "Resumed where you left off" isn't so.
                s.take_notices();
            }
        }
        Choice::SaveStates => {
            pause(st, ui, now, frame);
            open_slots(st, ui, SlotAction::Load);
        }
        Choice::Settings => {
            pause(st, ui, now, frame);
            open_settings(st, ui, Screen::Paused);
            if let Some(kind) = st.session.as_ref().and_then(|s| {
                SystemKind::ALL
                    .iter()
                    .copied()
                    .find(|k| k.info().id == s.info().id)
            }) {
                st.settings_sub.push((SettingsPage::System(kind), 0));
                st.settings_for_game = true;
                st.settings_direct = true;
                set_nav_row(st, ui, ROW_CONTENT);
                show_settings(st, ui);
            }
        }
        Choice::Play | Choice::Favorite | Choice::Value(_) => {}
    }
}

fn system_kind(system: &GameSystem) -> Option<SystemKind> {
    SystemKind::ALL
        .iter()
        .copied()
        .find(|k| k.info().id == system.id)
}

#[cfg(test)]
mod tests {
    use super::*;
    use NavAction::*;

    #[test]
    fn the_places_are_a_rail_or_a_bar() {
        assert_eq!(along(HOME, SETTINGS, false, Down), Some(LIBRARY));
        assert_eq!(
            along(SETTINGS, SETTINGS, false, Down),
            Some(SETTINGS),
            "no further"
        );
        assert_eq!(along(SETTINGS, PLAYER, false, Down), Some(PLAYER));
        assert_eq!(
            along(LIBRARY, SETTINGS, false, Right),
            None,
            "to the screen"
        );
        assert_eq!(along(HOME, SETTINGS, true, Right), Some(LIBRARY));
        assert_eq!(along(LIBRARY, SETTINGS, true, Up), None);
    }

    #[test]
    fn homes_caret_skips_rows_with_nothing_in_them() {
        // The last game, three before it, six systems in four columns.
        let all = [2, 3, 6];
        assert_eq!(home_step(HERO, 1, all, 4, Down), Some((RECENT, 0)));
        assert_eq!(home_step(RECENT, 2, all, 4, Right), Some((RECENT, 2)));
        assert_eq!(home_step(RECENT, 2, all, 4, Down), Some((SYSTEMS_ROW, 0)));
        assert_eq!(
            home_step(SYSTEMS_ROW, 3, all, 4, Right),
            Some((SYSTEMS_ROW, 3)),
            "not round the end"
        );
        assert_eq!(
            home_step(SYSTEMS_ROW, 3, all, 4, Down),
            Some((SYSTEMS_ROW, 5))
        );
        assert_eq!(home_step(SYSTEMS_ROW, 5, all, 4, Down), None);
        assert_eq!(
            home_step(SYSTEMS_ROW, 4, all, 4, Left),
            None,
            "to the places"
        );
        assert_eq!(home_step(SYSTEMS_ROW, 1, all, 4, Up), Some((RECENT, 0)));
        // One game played: there's no row of others.
        assert_eq!(
            home_step(HERO, 0, [2, 0, 6], 4, Down),
            Some((SYSTEMS_ROW, 0))
        );
        assert_eq!(
            home_step(SYSTEMS_ROW, 1, [0, 0, 6], 4, Up),
            Some((SYSTEMS_ROW, 1)),
            "nothing over it"
        );
    }

    #[test]
    fn every_key_is_reachable_and_drawn_once() {
        let cells = key_cells();
        assert_eq!(cells.len() % KEY_COLUMNS, 0);
        let mut keys = cells.clone();
        keys.dedup();
        keys.sort_unstable();
        assert_eq!(keys, (0..=KEY_DONE).collect::<Vec<_>>());
        let key = |c: char| SEARCH_KEYS.chars().position(|k| k == c).unwrap();
        assert_eq!(key_move(key('a'), Right), Some(key('b')));
        assert_eq!(key_move(key('a'), Down), Some(key('g')));
        assert_eq!(key_move(key('a'), Left), None);
        assert_eq!(key_move(key('f'), Right), None);
        assert_eq!(key_move(key('&'), Right), Some(KEY_SPACE));
        assert_eq!(key_move(KEY_SPACE, Down), Some(KEY_DONE));
        assert_eq!(key_move(KEY_SPACE, Right), None);
        assert_eq!(key_move(KEY_DELETE, Right), Some(KEY_CLEAR));
        assert_eq!(key_move(KEY_DONE, Down), None);
    }
}
