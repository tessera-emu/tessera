//! Two Game Boys joined by a link cable on one device: the pause menu's
//! Link cable page (who the second player is, and their game), the second
//! player's controller, and taking the cable out again. The machines and
//! both players' saves are the session's ([`Session::linked`]).

use tessera_session::Seat;
use tessera_session::players::FIRST;

use super::*;

/// The most games listed for the second player.
const LISTED: usize = 40;
/// Of them, the ones they played last.
const RECENT: usize = 8;

/// Where the game being played came from, to read it again.
#[derive(Clone)]
pub enum GameFrom {
    Library(String),
    File(PathBuf),
}

impl GameFrom {
    pub fn read(&self, st: &State) -> Result<Vec<u8>> {
        match self {
            GameFrom::Library(location) => st.folders.read(location),
            GameFrom::File(path) => std::fs::read(path),
        }
        .context("reading the file")
    }
}

/// A game to play: its file's name, its title and system as the library
/// names them, and where it is.
#[derive(Clone)]
pub struct Game {
    pub name: String,
    pub title: String,
    pub system: String,
    pub from: GameFrom,
}

impl Game {
    pub fn entry(e: &Entry) -> Self {
        Game {
            name: e.name.clone(),
            title: e.title.clone(),
            system: e.system.into(),
            from: GameFrom::Library(e.location.clone()),
        }
    }
}

/// What the second player holds.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Held {
    /// The keyboard; the first player has the controllers.
    Keyboard,
    /// This controller; the first player has everything else.
    Pad(i32),
}

#[derive(Default)]
pub struct Link {
    /// The page's choices: the second player (`None`: a guest), and their
    /// game, if it isn't the same as the first's.
    player: Option<u32>,
    game: Option<Game>,
    /// What was looked for on the list of games.
    query: String,
    /// While linked: what the second player holds, how its buttons map, and
    /// what they're pressing.
    pub held: Option<Held>,
    mapper: Option<InputMapper>,
    pub input: InputState,
    /// Whose play time to count too, and their game's name.
    partner: Option<(u32, String)>,
}

/// Whether the game being played can be linked: its system has a cable.
pub fn can_link(st: &State) -> bool {
    let id = st.session.as_ref().map(|s| s.info().id);
    SystemKind::ALL
        .iter()
        .any(|k| k.links() && Some(k.info().id) == id)
}

pub fn is_linked(st: &State) -> bool {
    st.session.as_ref().is_some_and(Session::is_linked)
}

/// Whether player `id` is one of the two playing.
pub fn plays(st: &State, id: u32) -> bool {
    is_linked(st) && st.link.partner.as_ref().is_some_and(|(p, _)| *p == id)
}

/// Count the second player's time too.
pub fn add_time(st: &State, seconds: u64) {
    if let Some((id, stem)) = &st.link.partner {
        Played::load(&st.shared.for_player(*id).played).add_time(stem, seconds);
    }
}

/// Who else could play: the other players, then a guest.
fn others(st: &State) -> Vec<Option<u32>> {
    let all = st
        .players
        .players
        .iter()
        .map(|p| p.id)
        .filter(|id| *id != st.players.current);
    all.map(Some).chain([None]).collect()
}

fn name(st: &State, id: Option<u32>) -> String {
    id.and_then(|id| st.players.get(id))
        .map_or_else(|| "Guest".into(), |p| p.name.clone())
}

/// Open the page, on the first other player and the same game.
pub fn open(st: &mut State, ui: &ComponentInstance) {
    let who = others(st);
    if !who.contains(&st.link.player) || st.link.player.is_none() {
        st.link.player = who[0];
    }
    st.link.query.clear();
    open_settings(st, ui, Screen::Paused);
    st.settings_sub.push((SettingsPage::Link, 0));
    show_settings(st, ui);
}

/// The page's rows: the player, their game, and Connect.
pub fn rows(st: &State) -> (Vec<Value>, String) {
    let who = name(st, st.link.player);
    let game = st
        .link
        .game
        .as_ref()
        .map_or("The same game", |g| g.title.as_str());
    let rows = vec![
        skin::with_kind(
            skin::setting_row("Second player", &who, true),
            "step",
            &[],
            Vec::new(),
        ),
        skin::setting_row("Their game", game, false),
        skin::setting_row("Connect", "", false),
    ];
    let help = match st.settings_item {
        0 if st.link.player.is_none() => {
            "A guest starts the game afresh, and nothing of theirs is kept. Add a player in Settings › Players to keep their save.".into()
        }
        0 => format!("{who} plays with their own save, from where they left off."),
        1 => "The same game, or another that links with it.".into(),
        _ => "Puts both games side by side, joined by a link cable. Yours goes on from here.".into(),
    };
    (rows, help)
}

pub const ROWS: usize = 3;

/// The games to pick from: those looked for, or else the same game, the
/// ones the second player played last, and those named like it.
fn games(st: &State) -> Vec<Entry> {
    let on_a_system = |e: &&Entry| {
        SystemKind::ALL.iter().any(|k| k.links())
            && matches!(e.system, "Game Boy" | "Game Boy Color")
    };
    let here = match st.game.as_ref().map(|g| &g.from) {
        Some(GameFrom::Library(l)) => l.as_str(),
        _ => "",
    };
    let all = || {
        st.entries
            .iter()
            .filter(on_a_system)
            .filter(|e| e.location != here)
    };
    if !st.link.query.is_empty() {
        let words: Vec<String> = st
            .link
            .query
            .to_lowercase()
            .split_whitespace()
            .map(String::from)
            .collect();
        let found = all().filter(|e| words.iter().all(|w| e.title.to_lowercase().contains(w)));
        return found.take(LISTED).cloned().collect();
    }
    let mut list: Vec<Entry> = Vec::new();
    if let Some(id) = st.link.player {
        let played = Played::load(&st.shared.for_player(id).played);
        let mut recent: Vec<_> = all()
            .filter_map(|e| Some((played.last_played(&e.files_stem())?, e)))
            .collect();
        recent.sort_by_key(|(t, _)| std::cmp::Reverse(*t));
        list.extend(recent.into_iter().take(RECENT).map(|(_, e)| e.clone()));
    }
    // "Pokemon" for Pokemon Red: games that link tend to share a name.
    let word = st
        .game_title
        .split_whitespace()
        .find(|w| w.len() > 3)
        .unwrap_or(&st.game_title)
        .to_lowercase();
    for e in all().filter(|e| e.title.to_lowercase().contains(&word)) {
        if list.len() >= LISTED {
            break;
        }
        if !list.iter().any(|l| l.location == e.location) {
            list.push(e.clone());
        }
    }
    list
}

pub fn games_len(st: &State) -> usize {
    games(st).len() + 2
}

/// The list's rows: Find a game, the same game, then the others.
pub fn game_rows(st: &State) -> (Vec<Value>, String) {
    let found = games(st);
    let mut rows = vec![
        skin::setting_row("Find a game", &st.link.query, false),
        skin::setting_row("The same game", "", false),
    ];
    rows.extend(
        found
            .iter()
            .map(|e| skin::setting_row(&e.title, system_code(e.system), false)),
    );
    let help = match st.settings_item {
        0 => "Looks in the whole library. The games listed are the ones they played last, and those named like yours.".into(),
        1 => format!("Both play {}.", st.game_title),
        i => found.get(i - 2).map_or_else(String::new, |e| e.name.clone()),
    };
    (rows, help)
}

/// Left, Right or A on row `i` of either page.
pub fn pick(st: &mut State, ui: &ComponentInstance, i: usize, forward: bool) {
    st.settings_item = i;
    if current_page(st) == SettingsPage::LinkGames {
        match i {
            0 => {
                let typing = Typing::game(&st.link.query);
                return start_typing(st, ui, typing);
            }
            1 => st.link.game = None,
            _ => st.link.game = games(st).get(i - 2).map(Game::entry),
        }
        st.settings_sub.pop();
        st.settings_item = 2;
        return;
    }
    match i {
        0 => {
            let who = others(st);
            let at = who.iter().position(|w| *w == st.link.player).unwrap_or(0);
            let step = if forward { 1 } else { who.len() - 1 };
            st.link.player = who[(at + step) % who.len()];
        }
        1 => {
            st.settings_sub.push((SettingsPage::LinkGames, 1));
            st.settings_item = 1;
        }
        _ => {
            if let Err(e) = connect(st, ui) {
                log::error!("linking: {e:#}");
                toast(st, format!("Could not link them: {e}"));
            }
        }
    }
}

/// The game looked for, typed; back to the list.
pub fn query_typed(st: &mut State, ui: &ComponentInstance, query: Option<String>) {
    if let Some(q) = query {
        st.link.query = q.trim().into();
        st.settings_item = if st.link.query.is_empty() { 0 } else { 2 };
    }
    st.screen = Screen::Settings;
    st.settings_item = st.settings_item.min(games_len(st) - 1);
    show_settings(st, ui);
}

/// Join the two games. The first goes on from where it is.
fn connect(st: &mut State, ui: &ComponentInstance) -> Result<()> {
    let game = st.game.clone().context("no game is running")?;
    let other = st.link.game.clone().unwrap_or_else(|| game.clone());
    let data = [game.from.read(st)?, other.from.read(st)?];
    let [a, b] = data;
    let pair = tessera_loader::load_linked([(&game.name, a), (&other.name, b)])?;

    let keep = st.link.player.is_some();
    let id = st.link.player.unwrap_or(FIRST);
    let theirs = if keep {
        players::load_config(&st.shared, id).0
    } else {
        Config::default()
    };
    let their_stem = tessera_session::storage::GameFiles::new(&pair.files[1].name).stem;
    players::count_time(st, false);
    let Some(mut session) = st.session.take() else {
        return Ok(());
    };
    session.shutdown();
    let seats = [
        Seat {
            paths: st.paths.clone(),
            config: st.config.clone(),
            state: Some(session.own_state()),
            keep: true,
        },
        Seat {
            paths: st.shared.for_player(id),
            config: theirs,
            state: None,
            keep,
        },
    ];
    st.session = Some(Session::linked(pair, seats));
    st.link.partner = keep.then_some((id, their_stem.clone()));
    if keep {
        Played::load(&st.shared.for_player(id).played).started(&their_stem);
    }
    st.link.held = None;
    hand_out(st);
    rebuild_mapper(st);
    let (left, right) = (name(st, Some(st.players.current)), name(st, st.link.player));
    toast(st, format!("{left} on the left, {right} on the right"));
    if st.link.held.is_none() {
        toast(st, format!("Connect a controller for {right}"));
    }
    st.settings_sub.clear();
    resume_game(st, ui);
    Ok(())
}

/// Take the cable out: the first player's game goes on alone, and the
/// second's is kept for them.
pub fn unplug(st: &mut State, ui: &ComponentInstance) {
    let (Some(game), Some(mut pair)) = (st.game.clone(), st.session.take()) else {
        return;
    };
    players::count_time(st, false);
    pair.shutdown();
    let state = pair.own_state();
    let who = name(st, st.link.partner.as_ref().map(|(id, _)| *id));
    st.link.partner = None;
    st.link.held = None;
    st.link.input = InputState::default();
    start_game(st, ui, game);
    if let Some(s) = st.session.as_mut() {
        // The same as its resume state, for those who turned that off.
        if let Err(e) = s.resume_from(&state) {
            log::error!("after the link: {e}");
        }
        s.take_notices();
        toast(
            st,
            if who == "Guest" {
                "Unplugged".into()
            } else {
                format!("Unplugged: {who}'s game is kept for them")
            },
        );
    } else {
        quit_to_library(st);
        refresh_library(st, ui, None);
    }
}

// ----- the second player's controls -------------------------------------------

/// What the second player could hold: each controller, and the keyboard on
/// the desktop.
fn choices(st: &State) -> Vec<Held> {
    let mut all: Vec<Held> = st.pads.iter().map(|(id, _)| Held::Pad(*id)).collect();
    if st.window.is_some() {
        all.push(Held::Keyboard);
    }
    all
}

/// Give the second player something to hold, if they have nothing: not what
/// the first used last.
fn hand_out(st: &mut State) {
    let firsts = if st.keyboard_last {
        Some(Held::Keyboard)
    } else {
        st.last_pad.map(Held::Pad)
    };
    if st.link.held.is_none_or(|h| !choices(st).contains(&h)) {
        let free = choices(st).into_iter().find(|c| Some(*c) != firsts);
        st.link.held = free;
        map(st);
    }
}

/// Map the second player's buttons as they have them, for what they hold.
fn map(st: &mut State) {
    let (Some(held), Some(s)) = (st.link.held, &st.session) else {
        st.link.mapper = None;
        return;
    };
    let config = st
        .link
        .partner
        .as_ref()
        .map_or_else(Config::default, |(id, _)| {
            players::load_config(&st.shared, *id).0
        });
    let pad: Vec<String> = st
        .pads
        .iter()
        .filter(|(id, _)| held == Held::Pad(*id))
        .map(|(_, n)| n.clone())
        .collect();
    let id = s.info().id;
    st.link.mapper = Some(InputMapper::new(
        &config.bindings_in(id, config.profile_for(id, &pad)),
    ));
}

/// The pause menu's word for what the second player holds.
pub fn held_name(st: &State) -> String {
    match st.link.held {
        None => "Nothing".into(),
        Some(Held::Keyboard) => "Keyboard".into(),
        Some(Held::Pad(p)) => {
            let at = st.pads.iter().position(|(id, _)| *id == p);
            let name = at.map_or("Controller", |i| st.pads[i].1.as_str());
            let twins = st.pads.iter().filter(|(_, n)| n == name).count() > 1;
            // Two of a kind are told apart by the order they came in.
            if twins {
                format!("{name} {}", at.unwrap_or(0) + 1)
            } else {
                name.into()
            }
        }
    }
}

/// The next thing for the second player to hold.
pub fn step_held(st: &mut State, forward: bool) {
    let all = choices(st);
    if all.is_empty() {
        return;
    }
    let at = all
        .iter()
        .position(|c| Some(*c) == st.link.held)
        .unwrap_or(0);
    let step = if forward { 1 } else { all.len() - 1 };
    st.link.held = Some(all[(at + step) % all.len()]);
    map(st);
}

/// Note the controllers there are now, and the one used last.
pub fn note_pads(st: &mut State, frame: &InputFrame) {
    if !frame
        .pads
        .iter()
        .map(|p| p.id)
        .eq(st.pads.iter().map(|(id, _)| *id))
    {
        st.pads = frame.pads.iter().map(|p| (p.id, p.name.clone())).collect();
        if is_linked(st) {
            hand_out(st);
        }
    }
    if let Some(p) = frame.pads.iter().rev().find(|p| !p.codes.is_empty()) {
        st.last_pad = Some(p.id);
    }
}

/// Take the second player's input out of the frame: their buttons go to
/// their machine, and what's returned is the first player's. Also whether
/// they asked for the menu.
pub fn split(st: &mut State, frame: &InputFrame) -> (InputFrame, bool) {
    let mut mine = frame.clone();
    let Some(held) = st.link.held.filter(|_| is_linked(st)) else {
        return (mine, false);
    };
    let is_key = |c: &String| c.starts_with("Key:");
    let mut theirs = InputState::default();
    let codes: Vec<String> = match held {
        Held::Keyboard => {
            mine.codes.retain(|c| !is_key(c));
            frame.codes.iter().filter(|c| is_key(c)).cloned().collect()
        }
        Held::Pad(id) => {
            let others = || frame.pads.iter().filter(|p| p.id != id);
            mine.codes.retain(is_key);
            mine.codes
                .extend(others().flat_map(|p| p.codes.iter().cloned()));
            let last = others().next_back().cloned().unwrap_or_default();
            (mine.left_stick, mine.right_stick, mine.triggers) =
                (last.left_stick, last.right_stick, last.triggers);
            frame
                .pads
                .iter()
                .find(|p| p.id == id)
                .map_or_else(Vec::new, |p| {
                    (theirs.left_stick, theirs.right_stick, theirs.triggers) =
                        (p.left_stick, p.right_stick, p.triggers);
                    p.codes.clone()
                })
        }
    };
    let mut menu = false;
    if let Some(m) = &mut st.link.mapper {
        let (mut pressed, hotkeys) = m.update(codes.iter().map(String::as_str));
        (pressed.left_stick, pressed.right_stick, pressed.triggers) =
            (theirs.left_stick, theirs.right_stick, theirs.triggers);
        theirs = pressed;
        menu = hotkeys
            .iter()
            .any(|h| h.action == Action::Quit && h.pressed);
    }
    st.link.input = theirs;
    (mine, menu)
}
