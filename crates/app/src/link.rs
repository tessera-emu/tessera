//! Two Game Boys joined by a link cable on one device: the pause menu's
//! Link cable page (who the second player is, and their game), the second
//! player's controller, and taking the cable out again. The machines and
//! both players' saves are the session's ([`Session::linked`]).
//!
//! The other players' controllers are here too for a system with more than
//! one of its own (the PlayStation's port 2 and multitaps): the pause
//! menu's Player 2 and on.

use tessera_session::Seat;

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
    /// No game: a linked machine with no cartridge.
    Nothing,
    /// No game: a system started on one of its firmware files.
    Firmware(tessera_loader::SystemKind, usize),
}

impl GameFrom {
    pub fn read(&self, st: &State) -> Result<Vec<u8>> {
        match self {
            GameFrom::Library(location) => st.folders.read(location),
            GameFrom::File(path) => std::fs::read(path),
            GameFrom::Nothing | GameFrom::Firmware(..) => Ok(Vec::new()),
        }
        .context("reading the file")
    }

    /// The game, named `name`. A disc is read in pieces, a cue sheet's
    /// files from beside it; a cartridge is read whole, and may have a disc
    /// beside it.
    pub fn load(&self, st: &State, name: &str, disc: bool) -> Result<tessera_loader::Loaded> {
        let open = |p: &Path| -> std::io::Result<Box<dyn tessera_loader::ReadSeek>> {
            Ok(Box::new(std::io::BufReader::new(std::fs::File::open(p)?)))
        };
        let mut beside = |other: &str| match self {
            GameFrom::Library(location) => st.folders.open(&library::beside(location, other)),
            GameFrom::File(path) => open(&path.with_file_name(other)),
            GameFrom::Nothing | GameFrom::Firmware(..) => Err(std::io::ErrorKind::NotFound.into()),
        };
        if !disc {
            return Ok(tessera_loader::load_beside(name, self.read(st)?, &mut beside)?);
        }
        let file = match self {
            GameFrom::Library(location) => st.folders.open(location),
            GameFrom::File(path) => open(path),
            GameFrom::Nothing | GameFrom::Firmware(..) => anyhow::bail!("no game"),
        };
        Ok(tessera_loader::load_disc(name, file.context("opening the disc")?, &mut beside)?)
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
    /// No game: they play from the first player's cartridge.
    fn none() -> Self {
        Game { name: tessera_loader::NO_CARTRIDGE.into(), title: "No cartridge".into(), system: String::new(), from: GameFrom::Nothing }
    }

    pub fn entry(e: &Entry) -> Self {
        Game {
            name: e.name.clone(),
            title: e.title.clone(),
            system: e.system_name().into(),
            from: GameFrom::Library(e.location.clone()),
        }
    }
}

/// What a player past the first holds.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Held {
    /// The keyboard; the first player has the controllers.
    Keyboard,
    /// This controller; the first player has what no one else does.
    Pad(i32),
}

/// A player past the first: what they hold, how its buttons map, and what
/// they're pressing.
#[derive(Default)]
pub struct Other {
    pub held: Option<Held>,
    mapper: Option<InputMapper>,
    pub input: InputState,
}

/// The most players past the first a cable joins.
const MOST_OTHERS: usize = 3;

#[derive(Default)]
pub struct Link {
    /// The page's choices: how many machines to join (two, if it says
    /// fewer), and for each player past the first who they are (`None`: no
    /// profile) and their game, if it isn't the same as the first's.
    count: usize,
    /// No cable: a Wireless Adapter on each machine.
    wireless: bool,
    players: [Option<u32>; MOST_OTHERS],
    games: [Option<Game>; MOST_OTHERS],
    /// Which of them the list of games is for, and what was looked for on it.
    picking: usize,
    query: String,
    /// The players past the first, the second first: linked, the partner;
    /// on a system with more controllers, those who hold one.
    pub others: Vec<Other>,
    /// Whose play time to count too, and their game's name.
    /// One for each machine past the first.
    partners: Vec<(Option<u32>, String)>,
}

/// What machines can be linked by.
const LINKED_BY: [&str; 2] = ["Link cable", "Wireless Adapter"];

/// A row of the Link cable page.
#[derive(Clone, Copy, PartialEq)]
enum Row {
    By,
    Count,
    Who(usize),
    Game(usize),
    Connect,
}

/// The most machines the game being played can be one of.
fn most(st: &State) -> usize {
    linkable(st).map_or(2, SystemKind::most_linked)
}

/// Whether the game's system has a Wireless Adapter to link with.
fn has_wireless(st: &State) -> bool {
    linkable(st).is_some_and(SystemKind::has_wireless)
}

/// Whether the page is set to link with it.
fn wireless(st: &State) -> bool {
    st.link.wireless && has_wireless(st)
}

/// How many machines the page is set to join.
fn count(st: &State) -> usize {
    st.link.count.clamp(2, most(st))
}

/// The page's rows: how many play, where there's a choice; each other
/// player and their game; and Connect.
fn page(st: &State) -> Vec<Row> {
    let mut rows = Vec::new();
    if has_wireless(st) {
        rows.push(Row::By);
    }
    if most(st) > 2 {
        rows.push(Row::Count);
    }
    for k in 0..count(st) - 1 {
        rows.extend([Row::Who(k), Row::Game(k)]);
    }
    rows.push(Row::Connect);
    rows
}

pub fn rows_len(st: &State) -> usize {
    page(st).len()
}

/// What plays the game being played, if two of it can be linked.
fn linkable(st: &State) -> Option<SystemKind> {
    let id = st.session.as_ref()?.info().id;
    SystemKind::ALL
        .into_iter()
        .find(|k| k.links() && k.info().id == id)
}

/// Whether the game being played can be linked: its system has a cable.
pub fn can_link(st: &State) -> bool {
    linkable(st).is_some()
}

pub fn is_linked(st: &State) -> bool {
    st.session.as_ref().is_some_and(Session::is_linked)
}

/// Whether the game being played has a second controller port of its own,
/// with no cable: the PlayStation's.
pub fn has_second_port(st: &State) -> bool {
    !is_linked(st) && st.session.as_ref().is_some_and(|s| s.info().players >= 2)
}

/// How many players past the first there can be: the linked partner, or
/// the system's other controllers.
pub fn places(st: &State) -> usize {
    if is_linked(st) {
        st.link.partners.len()
    } else if has_second_port(st) {
        st.session.as_ref().map_or(1, |s| s.info().players as usize) - 1
    } else {
        0
    }
}

/// The other players' buttons for the next frame, from the second on: a
/// linked partner always plays; another controller only while someone
/// holds it (`None`, an empty port). Nothing's pressed while the game is
/// paused.
pub fn other_inputs(st: &State, playing: bool) -> Vec<Option<InputState>> {
    let linked = is_linked(st);
    let mut inputs: Vec<Option<InputState>> = (0..places(st))
        .map(|i| {
            let o = st.link.others.get(i);
            let there = linked || o.is_some_and(|o| o.held.is_some());
            there.then(|| o.filter(|_| playing).map_or_else(InputState::default, |o| o.input))
        })
        .collect();
    while inputs.last().is_some_and(Option::is_none) {
        inputs.pop();
    }
    inputs
}

/// Whether a player past the first holds something, at a place there is.
pub fn others_hold(st: &State) -> bool {
    st.link.others.iter().take(places(st)).any(|o| o.held.is_some())
}

/// A new game: no other players until someone's given a controller.
pub fn forget_others(st: &mut State) {
    st.link.others.clear();
}

/// The player `who` places past the first (0: the second), there to set.
fn other(st: &mut State, who: usize) -> &mut Other {
    if st.link.others.len() <= who {
        st.link.others.resize_with(who + 1, Other::default);
    }
    &mut st.link.others[who]
}

/// Whether player `id` is one of those playing a linked game.
pub fn plays(st: &State, id: u32) -> bool {
    is_linked(st) && st.link.partners.iter().any(|(p, _)| *p == Some(id))
}

/// Count the other players' time too.
pub fn add_time(st: &State, seconds: u64) {
    for (k, (_, key)) in st.link.partners.iter().enumerate().filter(|(_, (_, key))| !key.is_empty()) {
        let ids: Vec<Option<u32>> = st.link.partners.iter().map(|(id, _)| *id).collect();
        Played::load(&paths(st, &ids, k).played).add_time(key, seconds);
    }
}

/// Where the files of the player `k` places past the first are, `ids`
/// being who each of them is. Those without a profile each get a guest's
/// folder of their own.
fn paths(st: &State, ids: &[Option<u32>], k: usize) -> Paths {
    match ids.get(k).copied().flatten() {
        Some(id) => st.shared.for_player(id),
        None => st.shared.for_guest_at(ids.iter().take(k).filter(|id| id.is_none()).count()),
    }
}

/// Their settings; without a profile, the first player's.
fn config(st: &State, id: Option<u32>) -> Config {
    id.map_or_else(
        || st.config.clone(),
        |id| tessera_session::stored::load(&st.shared, id).config,
    )
}

/// Who else could be the player `k` places past the first: someone
/// without a profile, or a player no one else on the page is.
fn others(st: &State, k: usize) -> Vec<Option<u32>> {
    let taken = |id: &u32| st.link.players.iter().take(count(st) - 1).enumerate().any(|(i, p)| i != k && *p == Some(*id));
    let all = st.players.players.iter().map(|p| p.id).filter(|id| *id != st.players.current && !taken(id));
    [None].into_iter().chain(all.map(Some)).collect()
}

/// What row `i` can be set to, and which it is ([`choices`](super::choices)).
pub fn row_choices(st: &State, i: usize) -> Option<(Vec<String>, usize)> {
    match *page(st).get(i)? {
        Row::By => Some((LINKED_BY.map(String::from).to_vec(), usize::from(wireless(st)))),
        Row::Count => Some(((2..=most(st)).map(|n| n.to_string()).collect(), count(st) - 2)),
        Row::Who(k) => {
            let who = others(st, k);
            let at = who.iter().position(|w| *w == st.link.players[k]).unwrap_or(0);
            Some((who.into_iter().map(|id| id.map_or_else(|| "No profile".into(), |id| name(st, Some(id), k))).collect(), at))
        }
        Row::Game(_) | Row::Connect => None,
    }
}

/// What to call the player `k` places past the first.
fn name(st: &State, id: Option<u32>, k: usize) -> String {
    id.and_then(|id| st.players.get(id)).map_or_else(|| format!("Player {}", k + 2), |p| p.name.clone())
}

/// Open the page, ready to connect: it needs no choices.
pub fn open(st: &mut State, ui: &ComponentInstance) {
    for k in 0..MOST_OTHERS {
        if !others(st, k).contains(&st.link.players[k]) {
            st.link.players[k] = None;
        }
    }
    st.link.query.clear();
    open_settings(st, ui, Screen::Paused);
    st.settings_sub.push((SettingsPage::Link, 0));
    st.settings_item = rows_len(st) - 1;
    show_settings(st, ui);
}

/// The page's rows, and the help for the one chosen.
pub fn rows(st: &State) -> (Vec<Value>, String) {
    const PLACES: [&str; MOST_OTHERS] = ["Second", "Third", "Fourth"];
    let page = page(st);
    let who = |k: usize| st.link.players[k].map_or_else(|| "No profile".into(), |id| name(st, Some(id), k));
    let step = |label: &str, value: &str| skin::with_kind(skin::setting_row(label, value, true), "step", &[], Vec::new());
    let rows = page
        .iter()
        .map(|row| match *row {
            Row::By => step("Linked by", LINKED_BY[usize::from(wireless(st))]),
            Row::Count => step("Players", &count(st).to_string()),
            Row::Who(k) => step(&format!("{} player", PLACES[k]), &who(k)),
            Row::Game(k) => skin::setting_row("Their game", st.link.games[k].as_ref().map_or("The same game", |g| g.title.as_str()), false),
            Row::Connect => skin::setting_row("Connect", "", false),
        })
        .collect();
    let help = match page.get(st.settings_item).copied().unwrap_or(Row::Connect) {
        Row::By if wireless(st) => "For games that link with the Wireless Adapter. Each machine has one, and needs its own cartridge.".into(),
        Row::By => "The cable most games link with. A few link with the Wireless Adapter instead, or with either.".into(),
        Row::Count => "How many machines are joined, each with its own game and player.".into(),
        Row::Who(k) if st.link.players[k].is_none() => {
            "Anyone can join. Their save is kept for the next one without a profile. For their own, pick a player, or add one in Settings › Players.".into()
        }
        Row::Who(k) => format!("{} plays with their own save, from where they left off.", who(k)),
        Row::Game(_) => "The same game, or another that links with it.".into(),
        Row::Connect => {
            let (which, by) = (if count(st) == 2 { "both games side by side" } else { "the games on one screen" }, if wireless(st) { "with a Wireless Adapter each" } else { "joined by a link cable" });
            format!("Puts {which}, {by}. Yours goes on from here.")
        }
    };
    (rows, help)
}

/// The games to pick from: those looked for, or else the same game, the
/// ones the second player played last, and those named like it.
fn games(st: &State) -> Vec<Entry> {
    let kind = linkable(st);
    let on_a_system = |e: &&Entry| e.system.is_some_and(|s| Some(s.kind) == kind);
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
    let played = Played::load(&paths(st, &st.link.players, st.link.picking).played);
    let mut recent: Vec<_> = all()
        .filter_map(|e| Some((played.last_played(&e.files_key())?, e)))
        .collect();
    recent.sort_by_key(|(t, _)| std::cmp::Reverse(*t));
    list.extend(recent.into_iter().take(RECENT).map(|(_, e)| e.clone()));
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

/// Whether the game's system can send it down the cable to machines with
/// no cartridge.
fn shares(st: &State) -> bool {
    // Not without a cable: what an adapter sends a machine with no
    // cartridge is a program of the adapter's own.
    linkable(st).is_some_and(SystemKind::shares_a_cartridge) && !wireless(st)
}

/// How many rows come before the games listed.
fn before(st: &State) -> usize {
    2 + shares(st) as usize
}

pub fn games_len(st: &State) -> usize {
    games(st).len() + before(st)
}

/// The list's rows: Find a game, the same game, no cartridge where that
/// can be, then the others.
pub fn game_rows(st: &State) -> (Vec<Value>, String) {
    let found = games(st);
    let mut rows = vec![
        skin::setting_row("Find a game", &st.link.query, false),
        skin::setting_row("The same game", "", false),
    ];
    if shares(st) {
        rows.push(skin::setting_row("No cartridge", "", false));
    }
    rows.extend(
        found
            .iter()
            .map(|e| skin::setting_row(&e.title, e.system.map_or("", |s| s.shown_code()), false)),
    );
    let help = match st.settings_item {
        0 => "Looks in the whole library. The games listed are the ones they played last, and those named like yours.".into(),
        1 => format!("They play {} too.", st.game_title),
        2 if shares(st) => "They play from your cartridge, in a game that has single-cartridge play: pick it in the game's own menu.".into(),
        i => found.get(i - before(st)).map_or_else(String::new, |e| e.name.clone()),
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
            1 => st.link.games[st.link.picking] = None,
            2 if shares(st) => st.link.games[st.link.picking] = Some(Game::none()),
            _ => st.link.games[st.link.picking] = games(st).get(i - before(st)).map(Game::entry),
        }
        st.settings_sub.pop();
        st.settings_item = page(st).iter().position(|r| *r == Row::Game(st.link.picking)).unwrap_or(0);
        return;
    }
    match page(st).get(i).copied().unwrap_or(Row::Connect) {
        Row::By => {
            st.link.wireless = !st.link.wireless;
            // Each machine needs a cartridge of its own for it.
            for game in &mut st.link.games {
                if game.as_ref().is_some_and(|g| matches!(g.from, GameFrom::Nothing)) {
                    *game = None;
                }
            }
        }
        Row::Count => {
            let (now, most) = (count(st), most(st));
            st.link.count = if forward { if now == most { 2 } else { now + 1 } } else if now == 2 { most } else { now - 1 };
            // Whoever's place went away is no one now.
            for k in count(st) - 1..MOST_OTHERS {
                st.link.players[k] = None;
            }
        }
        Row::Who(k) => {
            let who = others(st, k);
            let at = who.iter().position(|w| *w == st.link.players[k]).unwrap_or(0);
            let step = if forward { 1 } else { who.len() - 1 };
            st.link.players[k] = who[(at + step) % who.len()];
        }
        Row::Game(k) => {
            st.link.picking = k;
            st.link.query.clear();
            st.settings_sub.push((SettingsPage::LinkGames, 1));
            st.settings_item = 1;
        }
        Row::Connect => {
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
        st.settings_item = if st.link.query.is_empty() { 0 } else { before(st) };
    }
    st.screen = Screen::Settings;
    st.settings_item = st.settings_item.min(games_len(st) - 1);
    show_settings(st, ui);
}

/// Join the games. The first goes on from where it is.
fn connect(st: &mut State, ui: &ComponentInstance) -> Result<()> {
    let game = st.game.clone().context("no game is running")?;
    let their = count(st) - 1;
    let mut all = vec![game.clone()];
    all.extend((0..their).map(|k| st.link.games[k].clone().unwrap_or_else(|| game.clone())));
    let mut data = Vec::new();
    for g in &all {
        data.push((g.name.as_str(), g.from.read(st)?));
    }
    if !crate::folder_away(st) && st.shared.gone() {
        crate::leave_folder(st, ui);
    }
    let pair = if wireless(st) { tessera_loader::load_wireless(data)? } else { tessera_loader::load_linked(data)? };

    let ids: Vec<Option<u32>> = st.link.players[..their].to_vec();
    players::count_time(st, false);
    let Some(mut session) = st.session.take() else {
        return Ok(());
    };
    session.shutdown();
    let none: Vec<bool> = all.iter().map(|g| matches!(g.from, GameFrom::Nothing)).collect();
    let mut seats = vec![Seat { paths: st.paths.clone(), config: st.config.clone(), state: Some(session.own_state()) }];
    let mut partners = Vec::new();
    for file in &pair.files {
        by_system::sort_one(st, &key_of(pair.kind, file));
    }
    for k in 0..their {
        let (paths, key) = (paths(st, &ids, k), key_of(pair.kind, &pair.files[k + 1]));
        // No game of their own: no time played, under no name.
        let key = if none[k + 1] { String::new() } else { key };
        seats.push(Seat { paths, config: config(st, ids[k]), state: None });
        partners.push((ids[k], key));
    }
    let linked = Session::linked(pair, seats);
    if let Some(what) = linked.missing_firmware() {
        // The game goes on alone, as it was.
        st.session = Some(session);
        anyhow::bail!("playing without a cartridge needs {what} (see Folders in Settings)");
    }
    for (k, (_, key)) in partners.iter().enumerate().filter(|(_, (_, key))| !key.is_empty()) {
        Played::load(&paths(st, &ids, k).played).started(key);
    }
    st.session = Some(linked);
    st.link.partners = partners;
    forget_others(st);
    hand_out(st);
    rebuild_mapper(st);
    let mut names = vec![name(st, Some(st.players.current), 0)];
    names.extend((0..their).map(|k| name(st, ids[k], k)));
    let where_each = match their {
        1 => format!("Left: {}, right: {}", names[0], names[1]),
        _ => format!("Top: {}. Bottom: {}", names[..2].join(", "), names[2..].join(", ")),
    };
    toast(st, where_each);
    let waiting: Vec<String> = (0..their).filter(|&k| st.link.others.get(k).is_none_or(|o| o.held.is_none())).map(|k| names[k + 1].clone()).collect();
    if !waiting.is_empty() {
        toast(st, format!("Connect a controller for {}", waiting.join(" and ")));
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
    // Those with a game of their own; one sent down the cable is gone.
    let who: Vec<String> =
        st.link.partners.iter().enumerate().filter(|(_, (_, key))| !key.is_empty()).map(|(k, (id, _))| format!("{}'s", name(st, *id, k))).collect();
    let said = match who.len() {
        0 => "Unplugged".to_string(),
        1 => format!("Unplugged: {} game is kept for them", who[0]),
        _ => format!("Unplugged: {} games are kept for them", who.join(" and ")),
    };
    st.link.partners.clear();
    forget_others(st);
    start_game(st, ui, game);
    if let Some(s) = st.session.as_mut() {
        // The same as its resume state, for those who turned that off.
        if let Err(e) = s.resume_from(&state) {
            log::error!("after the link: {e}");
        }
        s.take_notices();
        toast(st, said);
    } else {
        quit_game(st, ui);
    }
}

// ----- the other players' controls -------------------------------------------

/// What a player past the first could hold: each controller, and the
/// keyboard on the desktop.
fn choices(st: &State) -> Vec<Held> {
    let mut all: Vec<Held> = st.pads.iter().map(|(id, _)| Held::Pad(*id)).collect();
    if st.window.is_some() {
        all.push(Held::Keyboard);
    }
    all
}

/// What player `who` (0: the second) could hold: what no other player past
/// the first does.
fn free_for(st: &State, who: usize) -> Vec<Held> {
    let taken: Vec<Held> = st.link.others.iter().take(places(st)).enumerate().filter(|(i, _)| *i != who).filter_map(|(_, o)| o.held).collect();
    choices(st).into_iter().filter(|c| !taken.contains(c)).collect()
}

/// Give each linked partner something to hold, if they have nothing: not
/// what the first used last, nor what another of them has.
fn hand_out(st: &mut State) {
    let firsts = if st.keyboard_last {
        Some(Held::Keyboard)
    } else {
        st.last_pad.map(Held::Pad)
    };
    for who in 0..st.link.partners.len() {
        if other(st, who).held.is_none_or(|h| !choices(st).contains(&h)) {
            let free = free_for(st, who).into_iter().find(|c| Some(*c) != firsts);
            other(st, who).held = free;
            map(st, who);
        }
    }
}

/// Map player `who`'s buttons as they have them, for what they hold: a
/// linked partner's by their own profile, the others' by this one's.
fn map(st: &mut State, who: usize) {
    // What was pressed on the last thing they held isn't any more.
    other(st, who).input = InputState::default();
    let (Some(held), Some(s)) = (other(st, who).held, &st.session) else {
        other(st, who).mapper = None;
        return;
    };
    let profile = if is_linked(st) { st.link.partners.get(who).and_then(|(id, _)| *id) } else { None };
    let config = config(st, profile);
    let pad: Vec<String> = st
        .pads
        .iter()
        .filter(|(id, _)| held == Held::Pad(*id))
        .map(|(_, n)| n.clone())
        .collect();
    let info = s.info();
    let mapper = InputMapper::new(&tessera_session::game_buttons_first(
        config.bindings_in(info.id, config.profile_for(info.id, &pad)),
        info.buttons,
    ));
    other(st, who).mapper = Some(mapper);
}

/// The pause menu's word for what player `who` (0: the second) holds.
pub fn held_name(st: &State, who: usize) -> String {
    match st.link.others.get(who).and_then(|o| o.held) {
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

/// The next thing for player `who` (0: the second) to hold.
pub fn step_held(st: &mut State, who: usize, forward: bool) {
    let held = next_held(&free_for(st, who), other(st, who).held, forward);
    other(st, who).held = held;
    map(st, who);
}

/// What comes after `held`: each choice, then nothing, which leaves them all
/// to the first player.
fn next_held(choices: &[Held], held: Option<Held>, forward: bool) -> Option<Held> {
    let at = choices
        .iter()
        .position(|c| Some(*c) == held)
        .unwrap_or(choices.len());
    let n = choices.len() + 1;
    let next = (at + if forward { 1 } else { n - 1 }) % n;
    choices.get(next).copied()
}

/// Note the controllers there are now, and the one used last. Whether that
/// changed the other players' controllers.
pub fn note_pads(st: &mut State, frame: &InputFrame) -> bool {
    let mut changed = false;
    if !frame
        .pads
        .iter()
        .map(|p| p.id)
        .eq(st.pads.iter().map(|(id, _)| *id))
    {
        st.pads = frame.pads.iter().map(|p| (p.id, p.name.clone())).collect();
        if is_linked(st) {
            hand_out(st);
            changed = true;
        } else {
            // A controller that went away: no one's at its place now.
            for who in 0..st.link.others.len() {
                if st.link.others[who].held.is_some_and(|h| !choices(st).contains(&h)) {
                    st.link.others[who].held = None;
                    map(st, who);
                    changed = true;
                }
            }
        }
    }
    if let Some(p) = frame.pads.iter().rev().find(|p| !p.codes.is_empty()) {
        st.last_pad = Some(p.id);
    }
    changed
}

/// Take the other players' input out of the frame: their buttons go to
/// their places, and what's returned is the first player's. Also whether
/// one of them asked for the menu.
pub fn split(st: &mut State, frame: &InputFrame) -> (InputFrame, bool) {
    let mut mine = frame.clone();
    if places(st) == 0 || !others_hold(st) {
        return (mine, false);
    }
    let is_key = |c: &String| c.starts_with("Key:");
    // Those at places gone (a multitap unplugged) hold nothing.
    let held: Vec<Option<Held>> = st.link.others.iter().take(places(st)).map(|o| o.held).collect();
    // The first player's: the keyboard and controllers no one else holds.
    let keyboard_taken = held.contains(&Some(Held::Keyboard));
    let taken = |id: i32| held.contains(&Some(Held::Pad(id)));
    if held.iter().any(|h| matches!(h, Some(Held::Pad(_)))) || keyboard_taken {
        mine.codes = frame.codes.iter().filter(|c| is_key(c) && !keyboard_taken).cloned().collect();
        mine.codes.extend(frame.pads.iter().filter(|p| !taken(p.id)).flat_map(|p| p.codes.iter().cloned()));
        if held.iter().any(|h| matches!(h, Some(Held::Pad(_)))) {
            let last = frame.pads.iter().rfind(|p| !taken(p.id)).cloned().unwrap_or_default();
            (mine.left_stick, mine.right_stick, mine.triggers) = (last.left_stick, last.right_stick, last.triggers);
        }
    }
    let mut menu = false;
    for (who, h) in held.into_iter().enumerate() {
        let Some(h) = h else { continue };
        let mut theirs = InputState::default();
        let codes: Vec<String> = match h {
            Held::Keyboard => frame.codes.iter().filter(|c| is_key(c)).cloned().collect(),
            Held::Pad(id) => frame.pads.iter().find(|p| p.id == id).map_or_else(Vec::new, |p| {
                (theirs.left_stick, theirs.right_stick, theirs.triggers) = (p.left_stick, p.right_stick, p.triggers);
                p.codes.clone()
            }),
        };
        let o = &mut st.link.others[who];
        if let Some(m) = &mut o.mapper {
            let (mut pressed, hotkeys) = m.update(codes.iter().map(String::as_str));
            (pressed.left_stick, pressed.right_stick, pressed.triggers) = (theirs.left_stick, theirs.right_stick, theirs.triggers);
            theirs = pressed;
            menu |= hotkeys.iter().any(|h| h.action == Action::Quit && h.pressed);
        }
        o.input = theirs;
    }
    (mine, menu)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_second_player_can_hand_back_what_they_hold() {
        // Only a keyboard: theirs, then the first player's again.
        let keys = Some(Held::Keyboard);
        assert_eq!(next_held(&[Held::Keyboard], None, true), keys);
        assert_eq!(next_held(&[Held::Keyboard], keys, true), None);
        let all = [Held::Pad(3), Held::Keyboard];
        assert_eq!(next_held(&all, Some(Held::Pad(3)), true), keys);
        assert_eq!(next_held(&all, None, false), keys);
        // One that's gone, and nothing at all.
        assert_eq!(next_held(&all, Some(Held::Pad(9)), true), Some(Held::Pad(3)));
        assert_eq!(next_held(&[], None, true), None);
    }
}
