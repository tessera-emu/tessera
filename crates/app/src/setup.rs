//! Setup, at the first start and from Settings › Folders: where the Tessera
//! folder goes, where the games are and where the BIOS files are. A folder
//! from another device needs only the first page.

use std::sync::mpsc::{Receiver, channel};

use super::*;

#[derive(Clone, Copy, Debug, PartialEq)]
enum Page {
    Folder,
    Games,
    Bios,
    Ready,
}

const PAGES: [Page; 4] = [Page::Folder, Page::Games, Page::Bios, Page::Ready];

/// A card, drive or share, and what's on it.
#[derive(Clone, Debug, PartialEq)]
struct Place {
    name: String,
    /// The Tessera folder it has or would get.
    dir: PathBuf,
    /// It has one with something in it.
    used: bool,
    roms: Option<PathBuf>,
    bios: Option<PathBuf>,
}

#[derive(Clone, Debug, PartialEq)]
enum Row {
    /// A place for the Tessera folder.
    Place(Place),
    Keep,
    Pick,
    Skip,
    /// A row of the Folders page: a folder, or a question about a move.
    Folder(FolderRow),
    /// A folder found beside the Tessera folder or on a card.
    Games(PathBuf),
    Bios(PathBuf),
    /// Make `roms` with a folder for each system.
    Make,
    Next,
    /// What was chosen, and the page it was on.
    Chosen(Page),
    Start,
}

pub struct Setup {
    page: Page,
    rows: Vec<Row>,
    item: usize,
    /// The caret was moved on this page.
    moved: bool,
    places: Vec<Place>,
    finding: Option<Receiver<Vec<Place>>>,
    /// What was chosen, to go on with once Android gives access.
    waiting: Option<Row>,
    drawn: Instant,
    /// The folder is being moved there; whether it had settings before.
    going: Option<(At, bool)>,
    /// Pages left out because the folder says it all.
    known: bool,
    /// Opened from the settings, not at the first start.
    again: bool,
    /// The skin to go back to: the one in use has no setup.
    skin: Option<SkinSource>,
}

/// Whether this is the first start on the device. Not with `TESSERA_HOME`,
/// which says where everything is.
pub fn is_first(device: &Paths) -> bool {
    std::env::var_os("TESSERA_HOME").is_none() && !device.config_file.exists() && !device.settings.exists()
}

pub fn open(st: &mut State, ui: &ComponentInstance, again: bool) {
    let skin = ui.get_property("setup-rows").is_err().then(|| st.skin.clone());
    if skin.is_some() {
        st.skin_wanted = Some(SkinSource::BuiltIn);
    }
    st.setup_clicked = None;
    st.back_clicked = false;
    (st.move_found, st.move_large) = (None, None);
    *st.bios_seen.get_mut() = None;
    note_folders(st);
    st.setup = Some(Setup {
        page: Page::Folder,
        rows: Vec::new(),
        item: 0,
        moved: false,
        places: Vec::new(),
        finding: Some(find(st)),
        waiting: None,
        drawn: Instant::now(),
        going: None,
        known: false,
        again,
        skin,
    });
    st.screen = Screen::Setup;
    show(st, ui);
}

/// Look for cards, on a thread of its own: a share can take seconds.
fn find(st: &State) -> Receiver<Vec<Place>> {
    let (tx, rx) = channel();
    let folders = st.folders.clone();
    let _ = std::thread::Builder::new().name("cards".into()).spawn(move || {
        let mut volumes = folders.volumes();
        volumes.extend(tessera_folder::beside_games(&folders.paths()).and_then(|d| d.parent().map(Path::to_path_buf)));
        // Android has no picker for it, so every card is offered.
        let _ = tx.send(places(&volumes, folders.can_add()));
    });
    rx
}

/// Those of `volumes` that have games or a Tessera folder; or `all`. The
/// ones with a Tessera folder in use come first.
fn places(volumes: &[PathBuf], all: bool) -> Vec<Place> {
    let mut found: Vec<Place> = Vec::new();
    for v in volumes {
        let named = |key| folder_in(v, key);
        let dir = named("tessera").unwrap_or_else(|| v.join("Tessera"));
        let place = Place { name: volume_name(v), used: tessera_folder::has_data(&dir), dir, roms: named("roms"), bios: named("bios") };
        if (all || place.used || place.roms.is_some()) && !found.iter().any(|p| p.dir == place.dir) {
            found.push(place);
        }
    }
    found.sort_by_key(|p| !p.used);
    found
}

/// The folder in `dir` that's called `key`, in any case.
fn folder_in(dir: &Path, key: &str) -> Option<PathBuf> {
    let mut entries = std::fs::read_dir(dir).into_iter().flatten().flatten().map(|e| e.path());
    entries.find(|p| p.file_name().is_some_and(|n| tessera_loader::folder_key(&n.to_string_lossy()) == key) && p.is_dir())
}

const INTERNAL: &str = "Internal storage";

fn volume_name(v: &Path) -> String {
    match v.to_str() {
        Some("/storage/emulated/0") => INTERNAL.into(),
        Some(p) if p.starts_with("/storage/") => "SD card".into(),
        _ => v.file_name().map_or_else(|| v.display().to_string(), |n| n.to_string_lossy().into_owned()),
    }
}

fn rows(st: &State, s: &Setup) -> Vec<Row> {
    let of_folders = |want: fn(&FolderRow) -> bool| folder_rows(st).into_iter().chain(bios_rows(st)).filter(want).map(Row::Folder).collect::<Vec<_>>();
    let mut rows = Vec::new();
    match s.page {
        Page::Folder if st.moving.is_some() => {}
        Page::Folder if st.move_found.is_some() || st.move_large.is_some() => {
            rows = of_folders(|r| matches!(r, FolderRow::UseThere | FolderRow::Combine | FolderRow::BringLarge | FolderRow::LeaveLarge | FolderRow::Leave));
        }
        Page::Folder => {
            let here = st.shared.folder();
            let access = st.folders.storage() != library::StorageAccess::No;
            let (used, others): (Vec<_>, Vec<_>) = s.places.iter().filter(|p| access && p.dir != here).cloned().partition(|p| p.used);
            // The first is the one to take: what's in use, or a card that
            // has everything, or on Android any card.
            let android = st.pick_folder.is_none();
            let keep = [Row::Keep];
            let placed = placed(st, s);
            if placed {
                rows.extend(keep.clone());
            }
            rows.extend(used.into_iter().map(Row::Place));
            if !placed && !android {
                rows.extend(keep.clone());
            }
            rows.extend(others.into_iter().map(Row::Place));
            if !placed && android {
                rows.extend(keep);
            }
            if st.shared.portable.is_some() {
                rows.push(Row::Folder(FolderRow::ToDevice));
            }
            if access || !android {
                rows.push(Row::Pick);
            }
            rows.push(Row::Skip);
        }
        Page::Games => {
            rows = of_folders(|r| matches!(r, FolderRow::Games(_)));
            rows.retain(|r| !matches!(r, Row::Folder(FolderRow::Games(GameFolder::Platform(i))) if platform_firmware(st, *i)));
            let have = st.folders.paths();
            rows.extend(offers(st, s, |p| p.roms.clone(), "roms").into_iter().filter(|p| !have.contains(p)).map(Row::Games));
            if can_add_game_folder(st) {
                rows.push(Row::Folder(FolderRow::AddGames));
            }
            if !tessera_folder::large_dirs(&st.shared)[0].is_dir() {
                rows.push(Row::Make);
            }
            rows.push(Row::Next);
        }
        Page::Bios => {
            rows = of_folders(|r| matches!(r, FolderRow::Bios(_) | FolderRow::Games(GameFolder::Platform(_))));
            rows.retain(|r| !matches!(r, Row::Folder(FolderRow::Games(GameFolder::Platform(i))) if !platform_firmware(st, *i)));
            let have = |p: &PathBuf| st.config.paths.bios.contains(p) || st.folder_paths.contains(&(p.clone(), true));
            rows.extend(offers(st, s, |p| p.bios.clone(), "bios").into_iter().filter(|p| !have(p)).map(Row::Bios));
            rows.extend(of_folders(|r| *r == FolderRow::AddBios));
            rows.push(Row::Next);
        }
        Page::Ready => rows = vec![Row::Start, Row::Chosen(Page::Folder), Row::Chosen(Page::Games), Row::Chosen(Page::Bios)],
    }
    rows
}

/// Whether the Tessera folder has a place already: it's setup again, or it
/// was closed halfway.
fn placed(st: &State, s: &Setup) -> bool {
    s.again || st.shared.portable.is_some()
}

/// The folders found for games or BIOS files: on the cards, and beside the
/// Tessera folder.
fn offers(st: &State, s: &Setup, on: fn(&Place) -> Option<PathBuf>, key: &str) -> Vec<PathBuf> {
    if st.folders.storage() != library::StorageAccess::Granted {
        return Vec::new();
    }
    // The one beside the Tessera folder first.
    let mut all: Vec<PathBuf> = st.shared.portable.as_ref().and_then(|dir| folder_in(dir.parent()?, key)).into_iter().collect();
    for p in s.places.iter().filter_map(on) {
        if !all.contains(&p) {
            all.push(p);
        }
    }
    all
}

/// A row's label, value and help.
fn shown(st: &State, s: &Setup, row: &Row, selected: bool) -> (String, String, String) {
    let new = |label: &str, help: String| (label.to_string(), String::new(), help);
    let access = if st.folders.storage() == library::StorageAccess::Ask { " Android asks you to allow access to all files first, for Tessera to keep saves there." } else { "" };
    match row {
        Row::Place(p) if p.used => new(&format!("Use the one on {}", if p.name == "SD card" { "your SD card" } else { &p.name }), format!("There's a Tessera folder in {}. Its saves, controls and settings are used here too.{}", shown_path(&p.dir), access)),
        Row::Place(p) => {
            let why = if p.name == INTERNAL { "It stays if you uninstall Tessera." } else { "Put the card or drive in another device and everything is there." };
            new(&p.name, format!("Goes in {}. {why}{access}", shown_path(&p.dir)))
        }
        Row::Keep if placed(st, s) => ("Leave it where it is".into(), String::new(), shown_path(&st.shared.folder())),
        Row::Keep => {
            let (value, gone) = if st.pick_folder.is_none() { ("Deleted if you uninstall", " Android deletes it if you uninstall Tessera.") } else { ("", "") };
            ("This device".into(), value.into(), format!("Goes in {}.{gone}", shown_path(&st.shared.folder())))
        }
        Row::Pick if st.pick_folder.is_none() => new("Pick a folder", format!("Any folder on your card or in the internal storage, or a new one.{access}")),
        Row::Pick => new("Pick a folder", "Any folder: on a drive, one that syncs, or a network share.".into()),
        Row::Skip if s.again => new("Close", String::new()),
        Row::Skip => new("Skip setup", "Tessera is ready as it is. All of this is in Settings too, under Folders and BIOS files.".into()),
        Row::Folder(r) => {
            let (label, value, help) = folder_row_shown(st, *r, selected);
            let path = match r {
                FolderRow::Games(GameFolder::Config(i)) => st.config.paths.roms.get(*i),
                FolderRow::Bios(i) => st.config.paths.bios.get(*i),
                _ => None,
            };
            (label, if path.is_some_and(|p| !p.is_dir()) { "Not here".into() } else { value }, help)
        }
        Row::Games(p) => new(&format!("Use {}", short_path(Path::new(&shown_path(p)), 48)), "It's there already. Games are used where they are.".into()),
        Row::Bios(p) => new(&format!("Use {}", short_path(Path::new(&shown_path(p)), 48)), "It's there already. Files are found by name, in it and two levels of folders inside.".into()),
        Row::Make => new("Make folders to put games in", format!("Makes {} with a folder for each system, and bios for BIOS files.", shown_path(&tessera_folder::large_dirs(&st.shared)[0]))),
        Row::Next => {
            let none = match s.page {
                Page::Games if st.folders.folder_count() == 0 => "You can add games later, in Settings › Folders.",
                _ => "",
            };
            new("Continue", none.into())
        }
        Row::Chosen(Page::Folder) => ("Tessera folder".into(), short_path(Path::new(&shown_path(&st.shared.folder())), 32), "Saves, states, settings and players.".into()),
        Row::Chosen(Page::Games) => {
            let n = st.entries.len();
            let value = match (n, st.scan.is_some()) {
                (0, true) => "Looking…".into(),
                (n, true) => format!("{} so far", games_text(n)),
                (n, false) => games_text(n),
            };
            ("Games".into(), value, "More are found as you add them to the folders.".into())
        }
        Row::Chosen(_) => {
            let found = firmware_found(st);
            ("BIOS files".into(), match found.len() { 0 => "None found".into(), 1 => "For 1 system".into(), n => format!("For {n} systems") }, found.join(", "))
        }
        Row::Start => new("Start", String::new()),
    }
}

/// The systems with a BIOS file.
fn firmware_found(st: &State) -> Vec<&'static str> {
    let found = |k: &SystemKind| k.bios_files().iter().any(|b| crate::firmware_place(st, *k, b).is_some());
    SystemKind::ALL.into_iter().filter(found).map(|k| k.label()).collect()
}

/// Draw the page, with the caret on the row it was on.
pub fn show(st: &mut State, ui: &ComponentInstance) {
    let Some(mut s) = st.setup.take() else { return };
    let was = s.rows.get(s.item).cloned();
    s.rows = rows(st, &s);
    s.item = if s.moved { was.and_then(|r| s.rows.iter().position(|q| *q == r)).unwrap_or(s.item.min(s.rows.len().saturating_sub(1))) } else { first(st, &s) };
    let (title, text) = match s.page {
        Page::Folder if st.moving.is_some() => ("Moving your Tessera folder", "This can take a while. The one you had is kept until everything is copied.".to_string()),
        Page::Folder => ("Where do you want your Tessera folder?", "It keeps your saves, controls and settings together, so you can take them to another device.".into()),
        Page::Games if gone(&st.config.paths.roms) => ("Where are your games?", "The folder they were in isn't here. Pick where they are on this device.".into()),
        Page::Games => ("Where are your games?", "Pick the folder they're in. They stay where they are.".into()),
        Page::Bios => {
            let found = firmware_found(st);
            let found = if found.is_empty() { String::new() } else { format!(" Found for {}.", found.join(", ")) };
            let away = if gone(&st.config.paths.bios) { " The folder they were in isn't here." } else { "" };
            ("Where are your BIOS files?", format!("Neo Geo, Sega CD, TurboGrafx-CD and Famicom Disk System games need them. Everything else plays without.{away}{found}"))
        }
        Page::Ready => ("Ready to play", String::new()),
    };
    let mut help = String::new();
    let shown: Vec<Value> = s
        .rows
        .iter()
        .enumerate()
        .map(|(i, r)| {
            let (label, value, row_help) = shown(st, &s, r, i == s.item);
            if i == s.item {
                help = row_help;
            }
            skin::setting_row(&label, &value, false)
        })
        .collect();
    let page = PAGES.iter().position(|p| *p == s.page).unwrap_or(0);
    let text_of = |t: &str| Value::String(t.into());
    skin::set(ui, "setup-title", text_of(title));
    skin::set(ui, "setup-text", text_of(&text));
    skin::set(ui, "setup-page", Value::Number(page as f64));
    skin::set(ui, "setup-back", Value::Bool(back(&s).is_some() && st.moving.is_none()));
    skin::set(ui, "setup-rows", skin::model(shown));
    skin::set(ui, "setup-item", Value::Number(s.item as f64));
    skin::set(ui, "setup-help", text_of(&help));
    skin::set(ui, "screen", Value::Number(Screen::Setup as i32 as f64));
    s.drawn = Instant::now();
    st.setup_seen = seen(st);
    st.setup = Some(s);
}

/// The row the caret starts on: what's most likely wanted.
fn first(st: &State, s: &Setup) -> usize {
    let at = |want: &dyn Fn(&Row) -> bool| s.rows.iter().position(want);
    match s.page {
        Page::Games if st.folders.folder_count() == 0 || gone(&st.config.paths.roms) => at(&|r| matches!(r, Row::Games(_) | Row::Folder(FolderRow::AddGames) | Row::Make)),
        Page::Bios => at(&|r| matches!(r, Row::Bios(_))).or(at(&|r| *r == Row::Next)),
        Page::Games => at(&|r| *r == Row::Next),
        _ => None,
    }
    .unwrap_or(0)
}

/// What the page shows that changes by itself.
fn seen(st: &State) -> (usize, usize, bool, bool) {
    (st.entries.len(), st.folder_names.len() + st.config.paths.roms.len() + st.config.paths.bios.len(), st.scan.is_some(), st.moving.is_some())
}

/// The page B goes to.
fn back(s: &Setup) -> Option<Page> {
    match s.page {
        Page::Folder => None,
        _ if s.known => Some(Page::Folder),
        page => PAGES.iter().position(|p| *p == page).map(|i| PAGES[i - 1]),
    }
}

pub fn input(st: &mut State, ui: &ComponentInstance, actions: &[NavAction], frame: &InputFrame, now: Instant) {
    poll_library(st, ui, now);
    poll(st, ui);
    let mut actions = actions.to_vec();
    if std::mem::take(&mut st.back_clicked) {
        actions.push(NavAction::Back);
    }
    if let Some(i) = st.setup_clicked.take()
        && let Some(s) = &mut st.setup
        && i < s.rows.len()
    {
        (s.item, s.moved) = (i, true);
        st.confirm_delete = false;
        actions.insert(0, NavAction::Accept);
    }
    let fresh = |code: &str| frame.codes.iter().any(|c| c == code) && !st.held.contains(code);
    let remove = fresh("Pad:West") || fresh("Key:Delete");
    // Nothing to do but wait.
    if st.screen != Screen::Setup || st.moving.is_some() {
        return;
    }
    if remove
        && let Some(Row::Folder(r @ (FolderRow::Games(_) | FolderRow::Bios(_)))) = st.setup.as_ref().and_then(|s| s.rows.get(s.item)).cloned()
    {
        reset_folder_row(st, ui, r);
        return show(st, ui);
    }
    for a in actions {
        let Some(s) = &mut st.setup else { return };
        match a {
            NavAction::Up | NavAction::Down => {
                (s.item, s.moved) = (nav::list_move(s.item, s.rows.len(), a), true);
                st.confirm_delete = false;
            }
            NavAction::Accept => {
                let Some(row) = s.rows.get(s.item).cloned() else { return };
                accept(st, ui, row);
                if st.screen != Screen::Setup {
                    return;
                }
            }
            NavAction::Back if st.move_found.is_some() || st.move_large.is_some() => (st.move_found, st.move_large) = (None, None),
            NavAction::Back => match back(s) {
                Some(page) => go(st, page),
                None if s.again => return close(st, ui),
                None => {}
            },
            _ => continue,
        }
        show(st, ui);
    }
}

/// What came by itself: the cards found, Android's access, a finished move.
fn poll(st: &mut State, ui: &ComponentInstance) {
    let Some(s) = &mut st.setup else { return };
    let mut changed = false;
    if let Some(found) = s.finding.as_ref().and_then(|rx| rx.try_recv().ok()) {
        (s.places, s.finding) = (found, None);
        changed = true;
    }
    if s.waiting.is_some() && st.folders.storage() == library::StorageAccess::Granted {
        let row = s.waiting.take();
        changed = true;
        // Now it can be told what's on the cards.
        let finding = find(st);
        if let Some(s) = &mut st.setup {
            s.finding = Some(finding);
        }
        if let Some(row) = row {
            accept(st, ui, row);
        }
    }
    let asking = st.moving.is_some() || st.move_found.is_some() || st.move_large.is_some();
    if !asking
        && let Some((at, had)) = st.setup.as_mut().and_then(|s| s.going.take())
    {
        let to = tessera_folder::paths(&st.device_paths, &PathSettings::default(), &at);
        changed = true;
        // If not, a notice says why.
        if to.settings == st.shared.settings {
            moved_there(st, ui, had);
        }
    }
    // Android's scan finds the BIOS files along the way.
    changed |= st.paths.bios_listed && st.scan.is_some() && st.setup.as_ref().is_some_and(|s| s.drawn.elapsed() > Duration::from_secs(1));
    // A folder was added: on to Continue.
    if seen(st).1 > st.setup_seen.1 {
        to_first(st);
    }
    if st.screen == Screen::Setup && (changed || st.setup_seen != seen(st)) {
        show(st, ui);
    }
}

fn go(st: &mut State, page: Page) {
    *st.bios_seen.get_mut() = None;
    st.confirm_delete = false;
    if let Some(s) = &mut st.setup {
        (s.page, s.item, s.moved) = (page, 0, false);
        s.waiting = None;
        if page == Page::Folder {
            s.known = false;
        }
    }
}

fn accept(st: &mut State, ui: &ComponentInstance, row: Row) {
    let Some(s) = &st.setup else { return };
    let page = s.page;
    if matches!(row, Row::Place(_) | Row::Pick) && st.folders.storage() == library::StorageAccess::Ask {
        if let Some(s) = &mut st.setup {
            s.waiting = Some(row);
        }
        return st.folders.ask_storage();
    }
    match row {
        Row::Place(p) => move_to(st, ui, At::Folder(p.dir)),
        Row::Keep => {
            if st.shared.portable.is_none() {
                // Chosen: one found beside the games isn't used by itself.
                st.config.paths.beside_games = Some(false);
                save_config(st);
            }
            go(st, Page::Games);
        }
        Row::Pick => match &st.save_picker {
            Some(picker) => {
                picker.ask(false);
                st.awaiting_folder = true;
            }
            None => st.want_folder = Some(FolderFor::Tessera),
        },
        Row::Skip | Row::Start => close(st, ui),
        Row::Folder(FolderRow::ToDevice) => move_to(st, ui, At::Device),
        // Those are for looking at, or to remove.
        Row::Folder(FolderRow::Games(_) | FolderRow::Bios(_)) => {}
        Row::Folder(r) => {
            change_folder_row(st, ui, r);
            if r == FolderRow::Leave
                && let Some(s) = &mut st.setup
            {
                s.going = None;
            }
        }
        Row::Games(p) => {
            folder_picked(st, ui, FolderFor::Games, p);
            to_first(st);
        }
        Row::Bios(p) => {
            folder_picked(st, ui, FolderFor::Bios, p);
            to_first(st);
        }
        Row::Make => {
            let [roms, bios] = tessera_folder::large_dirs(&st.shared);
            let made = tessera_loader::SYSTEMS.iter().map(|s| roms.join(s.id)).chain([bios]).try_for_each(std::fs::create_dir_all);
            match made {
                Ok(()) => {
                    folder_picked(st, ui, FolderFor::Games, roms);
                    to_first(st);
                }
                Err(e) => toast(st, format!("Couldn't make them: {e}")),
            }
        }
        Row::Next => next(st, ui),
        Row::Chosen(p) => go(st, p),
    }
    log::debug!("setup: {page:?}");
}

/// Something was added: the caret goes to Continue.
fn to_first(st: &mut State) {
    if let Some(s) = &mut st.setup {
        s.moved = false;
    }
}

fn next(st: &mut State, ui: &ComponentInstance) {
    let Some(s) = &st.setup else { return };
    match s.page {
        Page::Folder => go(st, Page::Games),
        Page::Games if s.known && bios_there(st) => close(st, ui),
        Page::Games => go(st, Page::Bios),
        Page::Bios if s.known => close(st, ui),
        Page::Bios => go(st, Page::Ready),
        Page::Ready => close(st, ui),
    }
}

/// Use `at` from now on: the folder that's there, if nothing was played
/// here, or this one moved there.
pub fn move_to(st: &mut State, ui: &ComponentInstance, at: At) {
    let to = tessera_folder::paths(&st.device_paths, &PathSettings::default(), &at);
    let mut had = false;
    if let At::Folder(dir) = &at {
        had = dir.join("settings.toml").is_file();
        if to.settings != st.shared.settings
            && tessera_folder::has_data(dir)
            && !tessera_folder::has_saves(&st.shared.game_data_folder())
            && tessera_folder::usable(dir)
            && can_move_folder(st)
        {
            tessera_folder::switch(&st.shared, &to);
            use_folder(st, ui, to);
            return moved_there(st, ui, had);
        }
    }
    move_folder(st, ui, at.clone());
    if let Some(s) = &mut st.setup {
        s.going = Some((at, had));
    }
}

/// Another device's folder says where the games and BIOS files are: only
/// what isn't there is asked for.
fn moved_there(st: &mut State, ui: &ComponentInstance, had: bool) {
    if let Some(s) = &mut st.setup {
        s.known = had;
    }
    if !had || !games_there(st) {
        go(st, Page::Games);
    } else if !bios_there(st) {
        go(st, Page::Bios);
    } else {
        close(st, ui);
        toast_for(st, "Using the saves and settings in your Tessera folder".into(), Duration::from_secs(6));
        return;
    }
    if let Some(s) = &mut st.setup {
        s.known = had;
    }
}

/// Whether one of the folders can't be reached.
fn gone(folders: &[PathBuf]) -> bool {
    folders.iter().any(|p| !p.is_dir())
}

fn games_there(st: &State) -> bool {
    st.folders.folder_count() > 0 && !gone(&st.config.paths.roms)
}

fn bios_there(st: &State) -> bool {
    !gone(&st.config.paths.bios)
}

/// Done: Home, or who is playing.
fn close(st: &mut State, ui: &ComponentInstance) {
    let Some(s) = st.setup.take() else { return };
    (st.move_found, st.move_large) = (None, None);
    if st.config.general.setup_pending {
        st.config.general.setup_pending = false;
        save_config(st);
    }
    // The folder may have brought another skin.
    let wanted = st.config.general.skin.as_deref().and_then(|n| skin_named(&st.skins, Some(n)));
    if let Some(skin) = wanted.or(s.skin)
        && skin != st.skin
    {
        st.skin_wanted = Some(skin);
    }
    go_home(st, ui);
    skin::set(ui, "screen", Value::Number(st.screen as i32 as f64));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_card_with_a_tessera_folder_is_offered_first() {
        let d = tempfile::tempdir().unwrap();
        let at = |p: &str| d.path().join(p);
        for dir in ["empty", "games/ROMs/gb", "games/BIOS", "used/Tessera", "named/Tessera"] {
            std::fs::create_dir_all(at(dir)).unwrap();
        }
        std::fs::write(at("used/Tessera/settings.toml"), "").unwrap();
        let volumes = ["empty", "games", "used", "named", "gone"].map(at);
        let found = places(&volumes, false);
        // A folder that's only called Tessera isn't one.
        assert_eq!(found.iter().map(|p| (p.name.as_str(), p.used)).collect::<Vec<_>>(), [("used", true), ("games", false)]);
        assert_eq!((found[1].roms.clone(), found[1].bios.clone()), (Some(at("games/ROMs")), Some(at("games/BIOS"))));
        assert_eq!(found[1].dir, at("games/Tessera"));
        assert_eq!(places(&volumes, true).len(), 5, "every card on Android");
        assert_eq!(volume_name(Path::new("/storage/4A21-0000")), "SD card");
    }

    #[test]
    fn setup_is_for_a_device_without_settings_and_until_its_done() {
        let d = tempfile::tempdir().unwrap();
        let device = Paths::new(d.path(), d.path());
        assert!(is_first(&device));
        let mut l = stored::load(&device, 0);
        // Whoever updates has these.
        assert!(!is_first(&device) && !l.config.general.setup_pending);
        l.config.general.setup_pending = true;
        stored::save(&l.config, &mut l.saved, &device, 0).unwrap();
        // Closed halfway: it's still to do, on this device only.
        let mut l = stored::load(&device, 0);
        assert!(l.config.general.setup_pending);
        assert!(!std::fs::read_to_string(&device.settings).unwrap().contains("setup_pending"));
        l.config.general.setup_pending = false;
        stored::save(&l.config, &mut l.saved, &device, 0).unwrap();
        assert!(!stored::load(&device, 0).config.general.setup_pending);
    }
}
