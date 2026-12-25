//! Skins: the whole UI is a `.slint` file compiled at runtime. A skin must
//! export a component named `App` with the properties and callbacks of the
//! skin contract ([`CONTRACT`], documented in `docs/guide/skins.md`). A skin that
//! breaks the contract still loads: what's missing or mistyped is reported,
//! and the parts of the UI that depend on it don't work.

use std::cell::RefCell;
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::time::Instant;

use anyhow::{Context, Result};
use slint::{Image, Model, ModelRc, VecModel};
use slint_interpreter::{ComponentDefinition, ComponentInstance, Struct, Value, ValueType};

/// The built-in skin, used when no other is chosen or the chosen one fails.
const BUILT_IN: &str = include_str!("../skins/default.slint");
/// What the built-in Library skin changes in the default one (it opens on
/// every game, with a sidebar); see [`library_source`].
const BUILT_IN_LIBRARY: &str = include_str!("../skins/library.slint");
/// The settings' name for the built-in Library skin.
pub const LIBRARY_SKIN: &str = "built-in:library";

/// The design tokens (`Theme`), icons and shared components, for skins that
/// import these files without having their own.
const LIBRARY: &[(&str, &str)] = &[
    ("tokens.slint", include_str!("../skins/tokens.slint")),
    ("icons.slint", include_str!("../skins/icons.slint")),
    ("design.slint", include_str!("../skins/design.slint")),
];

/// Where a skin comes from.
#[derive(Clone, Debug, Default, PartialEq)]
pub enum SkinSource {
    #[default]
    BuiltIn,
    /// The built-in Library skin.
    Library,
    File(PathBuf),
}

/// The skin contract version this build implements. Within a version, new
/// names are only ever added as optional, so older skins keep working; a
/// name removed, renamed, retyped or made required means a new version.
pub const CONTRACT_VERSION: i32 = 3;

/// The Tessera version that last changed anything a skin can use (the
/// contract, the structs, the shared files, the fonts): a skin made for a
/// newer one may need something this build lacks. The coming version while
/// it's being worked on. `tools/check-skins.py` checks both.
pub const SKINS_CHANGED: (u32, u32) = (0, 1);

/// The Tessera version that last broke skins: ones made for an older version
/// may not work.
pub const SKINS_BROKE: (u32, u32) = (0, 1);

/// What the skin's `App` declares for a contract name.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Kind {
    /// A property: `in` when Tessera sets it, `out` when it reads it.
    Property(ValueType),
    Callback,
}

/// One name in the contract.
#[derive(Debug)]
pub struct Item {
    pub name: &'static str,
    pub kind: Kind,
    /// The app can't be used without it. Optional names only add something
    /// (touch, toasts, a better grid).
    pub required: bool,
}

const fn req(name: &'static str, kind: Kind) -> Item {
    Item {
        name,
        kind,
        required: true,
    }
}

const fn opt(name: &'static str, kind: Kind) -> Item {
    Item {
        name,
        kind,
        required: false,
    }
}

const NUMBER: Kind = Kind::Property(ValueType::Number);
const STRING: Kind = Kind::Property(ValueType::String);
const MODEL: Kind = Kind::Property(ValueType::Model);
const IMAGE: Kind = Kind::Property(ValueType::Image);
const BOOL: Kind = Kind::Property(ValueType::Bool);

/// Skin contract v1. `docs/guide/skins.md` describes each name.
pub const CONTRACT: &[Item] = &[
    req("skin-contract", NUMBER),
    req("screen", NUMBER),
    req("games", MODEL),
    req("selected", NUMBER),
    req("frame", IMAGE),
    req("frame-x", NUMBER),
    req("frame-y", NUMBER),
    req("frame-width", NUMBER),
    req("frame-height", NUMBER),
    req("menu", MODEL),
    req("menu-item", NUMBER),
    opt("games-in-color", BOOL),
    opt("game-labels", MODEL),
    opt("game-title", STRING),
    opt("game-system", STRING),
    opt("toasts", MODEL),
    opt("stats", STRING),
    opt("stats-fps", STRING),
    opt("stats-speed", STRING),
    opt("stats-detail", MODEL),
    opt("fast-forward", BOOL),
    opt("movie", STRING),
    opt("movie-recording", BOOL),
    opt("columns", NUMBER),
    opt("tv-games", MODEL),
    opt("tv-item", NUMBER),
    opt("tv-clicked", Kind::Callback),
    opt("tv-tab-clicked", Kind::Callback),
    opt("nav-row", NUMBER),
    opt("nav-icon", NUMBER),
    opt("nav-bar", MODEL),
    opt("nav-side", BOOL),
    opt("app-version", STRING),
    opt("update-notice", STRING),
    opt("players", MODEL),
    opt("player-item", NUMBER),
    opt("player-current", NUMBER),
    opt("player-facts", MODEL),
    opt("player-clicked", Kind::Callback),
    opt("switch-player-clicked", Kind::Callback),
    opt("edit-player", Kind::Property(ValueType::Struct)),
    opt("edit-new", BOOL),
    opt("edit-item", NUMBER),
    opt("edit-can-remove", BOOL),
    opt("edit-clicked", Kind::Callback),
    opt("edit-done-clicked", Kind::Callback),
    opt("edit-remove-clicked", Kind::Callback),
    opt("remove-player", NUMBER),
    opt("remove-item", NUMBER),
    opt("remove-facts", MODEL),
    opt("remove-answered", Kind::Callback),
    opt("search-scope-clicked", Kind::Callback),
    opt("home", STRING),
    opt("system-counts", MODEL),
    opt("theme", STRING),
    opt("search-key", NUMBER),
    opt("search-result", NUMBER),
    opt("search-first", NUMBER),
    opt("search-scope", STRING),
    opt("text-title", STRING),
    opt("text-help", STRING),
    opt("text-error", BOOL),
    opt("system-keyboard", BOOL),
    opt("search-key-clicked", Kind::Callback),
    opt("system-cards", MODEL),
    opt("system-item", NUMBER),
    opt("makers", MODEL),
    opt("maker", NUMBER),
    opt("library-system", STRING),
    opt("library-system-detail", STRING),
    opt("library-back", BOOL),
    opt("system-opened", Kind::Callback),
    opt("maker-clicked", Kind::Callback),
    opt("all-games-clicked", Kind::Callback),
    opt("tile-clicked", Kind::Callback),
    opt("menu-clicked", Kind::Callback),
    opt("library-status", STRING),
    opt("can-add-folders", BOOL),
    opt("add-folder-clicked", Kind::Callback),
    opt("can-open-files", BOOL),
    opt("open-file-clicked", Kind::Callback),
    opt("slots", MODEL),
    opt("slot-item", NUMBER),
    opt("slot-action", STRING),
    opt("slot-clicked", Kind::Callback),
    opt("slot-mode-clicked", Kind::Callback),
    opt("can-copy", BOOL),
    opt("copy-what", MODEL),
    opt("copy-to", MODEL),
    opt("copy-item", NUMBER),
    opt("copy-note", STRING),
    opt("copy-clicked", Kind::Callback),
    opt("back-clicked", Kind::Callback),
    opt("touch-controls", MODEL),
    opt("touch-visible", BOOL),
    opt("touch-arranging", BOOL),
    opt("touch-speed-buttons", BOOL),
    opt("touch-opacity", NUMBER),
    opt("crosshair-visible", BOOL),
    opt("crosshair-x", NUMBER),
    opt("crosshair-y", NUMBER),
    opt("borderless", BOOL),
    opt("settings-pages", MODEL),
    opt("settings-page", NUMBER),
    opt("settings-rows", MODEL),
    opt("settings-item", NUMBER),
    opt("settings-help", STRING),
    opt("settings-preview", BOOL),
    opt("settings-clicked", Kind::Callback),
    opt("settings-page-clicked", Kind::Callback),
    opt("settings-row-clicked", Kind::Callback),
    opt("settings-step", Kind::Callback),
    opt("settings-choice", Kind::Callback),
    opt("settings-set", Kind::Callback),
    opt("settings-title", STRING),
    opt("settings-subtitle", STRING),
    opt("settings-back-label", STRING),
    opt("about-action", STRING),
    opt("settings-section", NUMBER),
    opt("settings-section-clicked", Kind::Callback),
    opt("settings-bind-start", NUMBER),
    opt("settings-bind-count", NUMBER),
    opt("settings-other-rows", MODEL),
    opt("settings-other-bind-start", NUMBER),
    opt("settings-other-bind-count", NUMBER),
    opt("settings-other-row-clicked", Kind::Callback),
    opt("settings-back-clicked", Kind::Callback),
    opt("touch-arrange", Kind::Callback),
    opt("library-view", NUMBER),
    opt("view-clicked", Kind::Callback),
    opt("systems", MODEL),
    opt("system-filter", NUMBER),
    opt("system-clicked", Kind::Callback),
    opt("search", STRING),
    opt("searching", BOOL),
    opt("search-clicked", Kind::Callback),
    opt("search-edited", Kind::Callback),
    opt("search-done", Kind::Callback),
];

/// How a skin's `App` measures up against the contract.
#[derive(Debug, Default, PartialEq)]
pub struct Report {
    pub missing_required: Vec<&'static str>,
    pub missing_optional: Vec<&'static str>,
    /// Declared with the wrong type, or as a property instead of a
    /// callback (or the other way round).
    pub wrong_kind: Vec<&'static str>,
    /// Public names the contract doesn't have; Tessera never touches them.
    pub unknown: Vec<String>,
}

/// Slint reports names as written; `a_b` and `a-b` are the same name.
fn normalize(name: &str) -> String {
    name.replace('_', "-")
}

/// Compare a compiled skin's `App` with the contract.
pub fn check(def: &ComponentDefinition) -> Report {
    let props: Vec<(String, ValueType)> =
        def.properties().map(|(n, t)| (normalize(&n), t)).collect();
    let callbacks: Vec<String> = def.callbacks().map(|n| normalize(&n)).collect();
    let mut report = Report::default();
    for item in CONTRACT {
        let found = match item.kind {
            Kind::Property(want) => props
                .iter()
                .find(|(n, _)| n == item.name)
                .map(|(_, t)| *t == want),
            Kind::Callback => callbacks.iter().any(|n| n == item.name).then_some(true),
        };
        let found = found.or_else(|| {
            // Present, but as the other kind.
            let other = match item.kind {
                Kind::Property(_) => callbacks.iter().any(|n| n == item.name),
                Kind::Callback => props.iter().any(|(n, _)| n == item.name),
            };
            other.then_some(false)
        });
        match found {
            Some(true) => {}
            Some(false) => report.wrong_kind.push(item.name),
            None if item.required => report.missing_required.push(item.name),
            None => report.missing_optional.push(item.name),
        }
    }
    let known = |n: &str| CONTRACT.iter().any(|i| i.name == n);
    report.unknown = props
        .into_iter()
        .map(|(n, _)| n)
        .chain(callbacks)
        .filter(|n| !known(n))
        .collect();
    report
}

/// Log the report. Returns a short note for the user if parts of the UI
/// won't work.
fn log_report(report: &Report) -> Option<String> {
    if !report.missing_required.is_empty() {
        log::warn!(
            "skin: missing contract names, the parts of the UI that need them won't work: {}",
            report.missing_required.join(", ")
        );
    }
    if !report.wrong_kind.is_empty() {
        log::warn!(
            "skin: wrong type for contract names (see docs/guide/skins.md): {}",
            report.wrong_kind.join(", ")
        );
    }
    if !report.missing_optional.is_empty() {
        log::info!(
            "skin: optional names not used: {}",
            report.missing_optional.join(", ")
        );
    }
    if !report.unknown.is_empty() {
        log::info!(
            "skin: names that aren't in contract v{CONTRACT_VERSION} (Tessera leaves them alone): {}",
            report.unknown.join(", ")
        );
    }
    (!report.missing_required.is_empty() || !report.wrong_kind.is_empty()).then(|| {
        "The skin doesn't match the skin contract: parts may not work (see the log)".into()
    })
}

/// Check the version the skin says it was written for. Returns a short
/// note for the user if it isn't this Tessera's.
fn check_version(ui: &ComponentInstance) -> Option<String> {
    let v = match ui.get_property("skin-contract") {
        Ok(Value::Number(v)) => v as i32,
        _ => {
            log::warn!(
                "skin: no `out property <int> skin-contract`; treating it as v{CONTRACT_VERSION}"
            );
            return None;
        }
    };
    if v == CONTRACT_VERSION {
        return None;
    }
    if v > CONTRACT_VERSION {
        log::warn!(
            "skin: written for skin contract v{v}, this Tessera has v{CONTRACT_VERSION}; \
             parts of it may not work"
        );
    } else {
        log::warn!(
            "skin: written for skin contract v{v}, which this Tessera (v{CONTRACT_VERSION}) \
             no longer supports; parts of it may not work"
        );
    }
    Some(format!(
        "The skin was written for skin contract v{v}, not v{CONTRACT_VERSION}: parts may not work"
    ))
}

/// A library entry as the skin's `Game` struct: `color` for a game that
/// also plays in color on a newer system (a Game Boy game made for the Game
/// Boy Color too); `monogram` is its initials, for a placeholder when it has
/// no picture; `detail` a line about it where a screen wants one ("Played
/// yesterday"), or ""; `favorite` if it's starred; `played` when it was last
/// played ("3 days ago", "—" for never).
#[allow(clippy::too_many_arguments)]
pub fn game(
    title: &str,
    system: &str,
    color: bool,
    thumb: Image,
    monogram: &str,
    detail: &str,
    favorite: bool,
    played: &str,
) -> Value {
    Value::Struct(Struct::from_iter([
        ("title".to_string(), Value::String(title.into())),
        ("system".to_string(), Value::String(system.into())),
        ("color".to_string(), Value::Bool(color)),
        ("thumb".to_string(), Value::Image(thumb)),
        ("monogram".to_string(), Value::String(monogram.into())),
        ("detail".to_string(), Value::String(detail.into())),
        ("favorite".to_string(), Value::Bool(favorite)),
        ("played".to_string(), Value::String(played.into())),
    ]))
}

/// A pause-menu item as the skin's `MenuEntry`: its words, the setting it
/// shows ("Slot 1", "5×"), and its icon (icons.slint names).
pub fn menu_entry(label: &str, detail: &str, icon: &str) -> Value {
    Value::Struct(Struct::from_iter([
        ("label".to_string(), Value::String(label.into())),
        ("detail".to_string(), Value::String(detail.into())),
        ("icon".to_string(), Value::String(icon.into())),
    ]))
}

/// A player as the skin's `Player`: `detail` a line about them ("Played
/// yesterday"), `color` and `picture` as `PlayerPicture` numbers them.
pub fn player(name: &str, detail: &str, color: usize, picture: usize) -> Value {
    Value::Struct(Struct::from_iter([
        ("name".to_string(), Value::String(name.into())),
        ("detail".to_string(), Value::String(detail.into())),
        ("color".to_string(), Value::Number(color as f64)),
        ("picture".to_string(), Value::Number(picture as f64)),
    ]))
}

/// A line of the advanced FPS counter or of a player's facts, as the skin's
/// `StatLine`.
pub fn stat_line(label: &str, value: &str) -> Value {
    Value::Struct(Struct::from_iter([
        ("label".to_string(), Value::String(label.into())),
        ("value".to_string(), Value::String(value.into())),
    ]))
}

/// Whether the skin's model `name` has no rows (or the skin has no such
/// model).
pub fn model_is_empty(ui: &ComponentInstance, name: &str) -> bool {
    match ui.get_property(name) {
        Ok(Value::Model(m)) => m.row_count() == 0,
        _ => true,
    }
}

/// A notice as the skin's `Toast`: its words and icon ("check", "pause", "").
pub fn toast(text: &str, icon: &str) -> Value {
    Value::Struct(Struct::from_iter([
        ("text".to_string(), Value::String(text.into())),
        ("icon".to_string(), Value::String(icon.into())),
    ]))
}

/// A list of struct values as a skin model.
pub fn model(items: Vec<Value>) -> Value {
    Value::Model(ModelRc::new(VecModel::from(items)))
}

/// Set a list the skin shows, changing only the rows that differ while it's
/// as long as before: for every row of a new list, the skin makes the row
/// anew.
pub fn set_rows(ui: &ComponentInstance, name: &str, rows: Vec<Value>) {
    if let Ok(Value::Model(shown)) = ui.get_property(name)
        && shown.row_count() == rows.len()
        && !rows.is_empty()
    {
        for (i, row) in rows.into_iter().enumerate() {
            if !shown.row_data(i).is_some_and(|old| same(&old, &row)) {
                shown.set_row_data(i, row);
            }
        }
    } else {
        set(ui, name, model(rows));
    }
}

/// Whether two values are the same to look at. (Two lists are equal to
/// Slint only when they're one and the same.)
fn same(a: &Value, b: &Value) -> bool {
    match (a, b) {
        (Value::Model(a), Value::Model(b)) => {
            a.row_count() == b.row_count() && a.iter().zip(b.iter()).all(|(a, b)| same(&a, &b))
        }
        (Value::Struct(a), Value::Struct(b)) => {
            a.iter().count() == b.iter().count()
                && a.iter().all(|(name, a)| b.get_field(name).is_some_and(|b| same(a, b)))
        }
        _ => a == b,
    }
}

/// A `SettingRow` for the skin's `settings-rows`: `steps` when Left and
/// Right move its value through choices or a range.
pub fn setting_row(label: &str, value: &str, steps: bool) -> Value {
    Value::Struct(Struct::from_iter([
        ("label".to_string(), Value::String(label.into())),
        ("value".to_string(), Value::String(value.into())),
        ("steps".to_string(), Value::Bool(steps)),
        ("kind".to_string(), Value::String("".into())),
        ("choices".to_string(), strings(&[])),
        ("chips".to_string(), model(Vec::new())),
        ("amount".to_string(), Value::Number(0.0)),
    ]))
}

/// `row` with how to draw it: `kind` ("toggle", "choice", "step",
/// "binding", "button" or ""), a choice row's `choices`, a binding's `chips`.
pub fn with_kind(row: Value, kind: &str, choices: &[String], chips: Vec<Value>) -> Value {
    let Value::Struct(mut s) = row else {
        return row;
    };
    s.set_field("kind".into(), Value::String(kind.into()));
    s.set_field("choices".into(), strings(choices));
    s.set_field("chips".into(), model(chips));
    // A slider's position, 0-100, from its value ("35%").
    if kind == "slider"
        && let Some(Value::String(v)) = s.get_field("value")
    {
        let amount = v.trim_end_matches('%').parse::<f64>().unwrap_or(0.0);
        s.set_field("amount".into(), Value::Number(amount));
    }
    Value::Struct(s)
}

/// A `TouchControl` for the skin's `touch-controls`.
pub fn touch_control(c: &crate::touch::Control, p: &crate::touch::Pressed) -> Value {
    Value::Struct(Struct::from_iter([
        ("kind".to_string(), Value::String(c.kind.name().into())),
        ("label".to_string(), Value::String(c.label.as_str().into())),
        ("x".to_string(), Value::Number(c.x.into())),
        ("y".to_string(), Value::Number(c.y.into())),
        ("width".to_string(), Value::Number(c.width.into())),
        ("height".to_string(), Value::Number(c.height.into())),
        ("pressed".to_string(), Value::Bool(p.on)),
        ("dx".to_string(), Value::Number(p.dx.into())),
        ("dy".to_string(), Value::Number(p.dy.into())),
    ]))
}

/// A `SaveSlot` for the skin's `slots`.
pub fn save_slot(title: &str, detail: &str, thumb: Image, used: bool) -> Value {
    Value::Struct(Struct::from_iter([
        ("title".to_string(), Value::String(title.into())),
        ("detail".to_string(), Value::String(detail.into())),
        ("thumb".to_string(), Value::Image(thumb)),
        ("used".to_string(), Value::Bool(used)),
    ]))
}

/// A skin's `Game` must have exactly the contract's fields: Slint rejects
/// a struct value with fields its type lacks. Try one, so a mismatch is
/// reported clearly instead of as an empty library. False only when `games`
/// exists but won't take the contract's `Game`.
fn game_struct_matches(ui: &ComponentInstance) -> bool {
    let sample = Value::Model(ModelRc::new(VecModel::from(vec![game(
        "",
        "",
        false,
        Image::default(),
        "",
        "",
        false,
        "",
    )])));
    if ui.set_property("games", sample).is_ok() {
        let _ = ui.set_property("games", Value::Model(ModelRc::default()));
        return true;
    }
    ui.get_property("games").is_err()
}

/// Returns a short note for the user if the skin's `Game` doesn't match.
fn check_game_struct(ui: &ComponentInstance) -> Option<String> {
    if game_struct_matches(ui) {
        return None;
    }
    log::warn!(
        "skin: `games` must be `[Game]` with `struct Game {{ title: string, \
             system: string, color: bool, thumb: image, monogram: string, detail: string, favorite: bool, played: string }}` (exactly these fields); the library \
             will be empty"
    );
    Some("The skin's Game struct doesn't match the skin contract: the library will be empty".into())
}

/// The skins in `dir`, by name, sorted: `name.slint`, or a folder `name`
/// with `skin.slint` in it (and the pictures it uses).
pub fn find(dir: &Path) -> Vec<(String, PathBuf)> {
    let Ok(read) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut found: Vec<(String, PathBuf)> = read
        .flatten()
        .filter_map(|e| {
            let path = e.path();
            if path.is_dir() {
                let name = path.file_name()?.to_str()?.to_string();
                let file = path.join("skin.slint");
                file.is_file().then_some((name, file))
            } else if path
                .extension()
                .is_some_and(|x| x.eq_ignore_ascii_case("slint"))
            {
                Some((path.file_stem()?.to_str()?.to_string(), path))
            } else {
                None
            }
        })
        .collect();
    found.sort_by_key(|(name, _)| name.to_lowercase());
    found.dedup_by(|a, b| a.0 == b.0);
    found
}

/// When a skin's file last changed, to reload it when it does.
pub fn modified(source: &SkinSource) -> Option<std::time::SystemTime> {
    match source {
        SkinSource::File(path) => std::fs::metadata(path).and_then(|m| m.modified()).ok(),
        SkinSource::BuiltIn | SkinSource::Library => None,
    }
}

/// The Library skin: default.slint with library.slint's part in it. Its
/// components go before `App`; its `// override name: value` lines replace
/// those properties' values; the rest goes at the end of `App`. One skin,
/// so Tessera reaches every property (Slint's interpreter doesn't expose a
/// parent component's properties on a component that inherits it).
fn library_source() -> String {
    let (components, app) = BUILT_IN_LIBRARY
        .split_once("// --- App ---")
        .expect("library.slint has its App marker");
    let mut src = BUILT_IN.to_string();
    for line in app.lines() {
        let Some((name, value)) = line
            .strip_prefix("// override ")
            .and_then(|l| l.split_once(": "))
        else {
            continue;
        };
        let decl = format!("> {name}: ");
        if let Some(at) = src.find(&decl) {
            let start = at + decl.len();
            let end = start + src[start..].find(";\n").expect("a property ends its line");
            src.replace_range(start..end, value);
        }
    }
    let app_at = src
        .find("export component App inherits Window {")
        .expect("default.slint has App");
    src.insert_str(app_at, &format!("{components}\n"));
    let end = src.trim_end().rfind('}').expect("App closes");
    src.insert_str(end, app);
    src
}

/// A compiler set up for skins: a fixed language edition, so newer Slint
/// releases keep loading them the same way, and the built-in tokens, icons and
/// components for any of [`LIBRARY`] the skin imports but doesn't have.
fn compiler() -> slint_interpreter::Compiler {
    let mut compiler = slint_interpreter::Compiler::new();
    compiler.set_edition((1, 19));
    compiler.set_file_loader(|path| {
        let built_in = LIBRARY
            .iter()
            .find(|(name, _)| path.file_name().is_some_and(|n| n == *name))
            .filter(|_| !path.exists())
            .map(|(_, source)| Ok((*source).to_owned()));
        Box::pin(std::future::ready(built_in))
    });
    compiler
}

/// Compile a skin and create its `App` component. Also returns short notes
/// for the user about problems that leave parts of the UI not working (the
/// log has the details).
pub fn load(source: &SkinSource) -> Result<(ComponentInstance, Vec<String>)> {
    let (def, problems) = compile(source)?;
    create(&def, problems, None)
}

/// Compile a skin, for [`create`]: the notes so far for the user.
pub fn compile(source: &SkinSource) -> Result<(ComponentDefinition, Vec<String>)> {
    let t = Instant::now();
    FAILED.with_borrow_mut(|f| f.clear());
    let compiler = compiler();
    let result = match source {
        SkinSource::File(path) => spin_on::spin_on(compiler.build_from_path(path)),
        SkinSource::BuiltIn => spin_on::spin_on(
            compiler.build_from_source(BUILT_IN.into(), "skins/default.slint".into()),
        ),
        SkinSource::Library => spin_on::spin_on(
            compiler.build_from_source(library_source(), "skins/library.slint".into()),
        ),
    };
    for d in result.diagnostics() {
        log::warn!("skin: {d}");
    }
    if result.has_errors() {
        anyhow::bail!("the skin has errors (see above)");
    }
    let def = result
        .component("App")
        .context("the skin has no exported `App` component")?;
    let problems: Vec<String> = log_report(&check(&def)).into_iter().collect();
    log::info!(
        "skin {source:?} compiled in {:.0} ms",
        t.elapsed().as_secs_f64() * 1000.0
    );
    Ok((def, problems))
}

/// Create a compiled skin's `App`. With a `window`, the skin is made in it
/// in place of the one there (a skin change, without a new window) — even
/// when it's then turned down for an old contract: the caller puts the one
/// in use back.
pub fn create(
    def: &ComponentDefinition,
    mut problems: Vec<String>,
    window: Option<&slint::Window>,
) -> Result<(ComponentInstance, Vec<String>)> {
    let ui = match window {
        Some(w) => def.create_with_existing_window(w)?,
        None => def.create()?,
    };
    // Skins for an older contract aren't loaded: their structs don't fit.
    if let Ok(Value::Number(v)) = ui.get_property("skin-contract")
        && (v as i32) < CONTRACT_VERSION
    {
        anyhow::bail!(
            "the skin was written for skin contract v{}; this Tessera needs v{CONTRACT_VERSION} \
             (see docs/guide/skins.md)",
            v as i32
        );
    }
    problems.extend(check_version(&ui));
    problems.extend(check_game_struct(&ui));
    Ok((ui, problems))
}

thread_local! {
    /// Properties that failed to set, so each is reported once rather than
    /// every frame.
    static FAILED: RefCell<HashSet<String>> = RefCell::default();
}

/// Set a skin property. If the skin lacks it, or declares it with another
/// type, the load check has already said so; this notes it once, at debug
/// level, rather than every frame.
pub fn set(ui: &ComponentInstance, name: &str, value: Value) {
    if let Err(e) = ui.set_property(name, value) {
        let first = FAILED.with_borrow_mut(|f| f.insert(name.to_string()));
        if first {
            log::debug!("skin property {name}: {e}");
        }
    }
}

/// Set a property of one of the skin's globals (`Theme`), unless it already
/// has that value. Skins without the global are left alone.
pub fn set_global_if_changed(ui: &ComponentInstance, global: &str, name: &str, value: Value) {
    if ui.get_global_property(global, name).ok().as_ref() != Some(&value) {
        let _ = ui.set_global_property(global, name, value);
    }
}

/// A list of strings as a skin model.
pub fn strings(items: &[String]) -> Value {
    let v: Vec<Value> = items
        .iter()
        .map(|s| Value::String(s.as_str().into()))
        .collect();
    Value::Model(ModelRc::new(VecModel::from(v)))
}

/// A list of texts the skin has; empty if it has none by that name.
pub fn get_strings(ui: &ComponentInstance, name: &str) -> Vec<String> {
    match ui.get_property(name) {
        Ok(Value::Model(m)) => m
            .iter()
            .filter_map(|v| match v {
                Value::String(s) => Some(s.to_string()),
                _ => None,
            })
            .collect(),
        _ => Vec::new(),
    }
}

/// Set a number property, skipping the write (and the redraw it causes) when
/// it hasn't changed.
pub fn set_number_if_changed(ui: &ComponentInstance, name: &str, n: f64) {
    if !matches!(ui.get_property(name), Ok(Value::Number(old)) if old == n) {
        set(ui, name, Value::Number(n));
    }
}

/// [`set`], unless the skin already has that value.
pub fn set_if_changed(ui: &ComponentInstance, name: &str, value: Value) {
    if ui.get_property(name).ok().as_ref() != Some(&value) {
        set(ui, name, value);
    }
}

/// A number property, or 0 if the skin lacks it.
pub fn get_number(ui: &ComponentInstance, name: &str) -> f64 {
    match ui.get_property(name) {
        Ok(Value::Number(n)) => n,
        _ => 0.0,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::rc::Rc;
    use slint::ComponentHandle;

    #[test]
    fn skins_get_the_built_in_tokens_unless_they_have_their_own() {
        // Creating the component needs a platform; the default one (winit)
        // panics off the main thread on macOS.
        i_slint_backend_testing::init_no_event_loop();
        let dir = tempfile::tempdir().unwrap();
        let skin = dir.path().join("skin.slint");
        std::fs::write(
            &skin,
            "import { Theme } from \"tokens.slint\";\n\
             export component App inherits Window { out property <color> c: Theme.orange; }",
        )
        .unwrap();
        let built = |path: &std::path::Path| {
            let result = spin_on::spin_on(compiler().build_from_path(path));
            let errors: Vec<String> = result.diagnostics().map(|d| d.to_string()).collect();
            let ui = result
                .component("App")
                .unwrap_or_else(|| panic!("{errors:?}"));
            ui.create().unwrap().get_property("c").unwrap()
        };
        let orange = slint::Color::from_rgb_u8(0xFF, 0x8A, 0x3D);
        assert_eq!(built(&skin), Value::Brush(orange.into()));

        // A skin's own tokens win.
        std::fs::write(
            dir.path().join("tokens.slint"),
            "export global Theme { out property <color> orange: #123456; }",
        )
        .unwrap();
        let own = slint::Color::from_rgb_u8(0x12, 0x34, 0x56);
        assert_eq!(built(&skin), Value::Brush(own.into()));
    }

    #[test]
    fn skins_are_files_or_folders() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("night.slint"), "").unwrap();
        std::fs::create_dir(dir.path().join("Mosaic")).unwrap();
        std::fs::write(dir.path().join("Mosaic/skin.slint"), "").unwrap();
        std::fs::create_dir(dir.path().join("empty")).unwrap();
        std::fs::write(dir.path().join("notes.txt"), "").unwrap();
        let names: Vec<String> = find(dir.path()).into_iter().map(|(n, _)| n).collect();
        assert_eq!(names, ["Mosaic", "night"]);
        assert!(find(&dir.path().join("missing")).is_empty());
    }

    fn compile(source: &str) -> ComponentDefinition {
        let compiler = compiler();
        let result =
            spin_on::spin_on(compiler.build_from_source(source.into(), "test.slint".into()));
        let errors: Vec<String> = result.diagnostics().map(|d| d.to_string()).collect();
        result
            .component("App")
            .unwrap_or_else(|| panic!("{errors:?}"))
    }

    #[test]
    fn built_in_skin_follows_the_contract() {
        // `own-library` is for skins built on this one (the Library skin);
        // Tessera leaves it alone.
        let report = Report {
            unknown: vec!["own-library".into()],
            ..Report::default()
        };
        assert_eq!(check(&compile(BUILT_IN)), report);
    }

    /// Warnings too: a binding loop, say, only warns, but can misbehave
    /// (one once shrank the window).
    #[test]
    fn built_in_skin_compiles_cleanly() {
        let compiler = compiler();
        let result = spin_on::spin_on(
            compiler.build_from_source(BUILT_IN.into(), "skins/default.slint".into()),
        );
        let diagnostics: Vec<String> = result.diagnostics().map(|d| d.to_string()).collect();
        assert!(diagnostics.is_empty(), "{diagnostics:#?}");
    }

    /// A skin for an older contract isn't loaded (Tessera falls back to the
    /// built-in one), and says why.
    #[test]
    fn older_contract_skins_are_refused() {
        i_slint_backend_testing::init_no_event_loop();
        let dir = tempfile::tempdir().unwrap();
        let skin = dir.path().join("old.slint");
        std::fs::write(
            &skin,
            "export component App inherits Window { out property <int> skin-contract: 1; }",
        )
        .unwrap();
        let err = load(&SkinSource::File(skin)).err().expect("refused");
        assert!(err.to_string().contains("contract v1"), "{err}");
    }

    /// Every shared component compiles without warnings, used or not by
    /// the built-in skin.
    #[test]
    fn design_components_compile_cleanly() {
        let source = r#"
            import { Card, Tabs, Logo, Wordmark, Segmented, Toggle, Stepper, Slider, NewBadge,
                Button, Scrollbar, Fade, Placeholder, PlayerPicture, Hint, HintBar, StatusPill } from "design.slint";
            export component App inherits Window {
                VerticalLayout {
                    Card { selected: true; height: 100px; }
                    Card { selected: true; height: 100px; }
                    Tabs { options: ["All", "Favorites"]; }
                    Logo {}
                    Wordmark {}
                    Segmented { options: ["Fit"]; }
                    Toggle {}
                    Stepper { value: "80 ms"; }
                    Slider { value: 35; }
                    NewBadge {}
                    Button { label: "Systems"; icon: "chevron-left"; }
                    Scrollbar {}
                    Fade {}
                    Placeholder { hue: 100; label: "GB"; }
                    PlayerPicture { tone: 4; picture: 9; size: 180px; }
                    HintBar { Hint { button: "A"; label: "Play"; } StatusPill { text: "Saved"; icon: "check"; } }
                }
            }"#;
        let result = spin_on::spin_on(
            compiler().build_from_source(source.into(), "skins/test.slint".into()),
        );
        let diagnostics: Vec<String> = result.diagnostics().map(|d| d.to_string()).collect();
        assert!(diagnostics.is_empty(), "{diagnostics:#?}");
        i_slint_backend_testing::init_no_event_loop();
        result.component("App").unwrap().create().unwrap();
    }

    #[test]
    fn library_skin_compiles_cleanly_and_follows_the_contract() {
        let result = spin_on::spin_on(
            compiler().build_from_source(library_source(), "skins/library.slint".into()),
        );
        let diagnostics: Vec<String> = result.diagnostics().map(|d| d.to_string()).collect();
        assert!(diagnostics.is_empty(), "{diagnostics:#?}");
        let def = result.component("App").unwrap();
        i_slint_backend_testing::init_no_event_loop();
        let ui = def.create().unwrap();
        let report = check(&def);
        assert!(
            report.missing_required.is_empty() && report.wrong_kind.is_empty(),
            "{report:?}"
        );
        assert_eq!(
            ui.get_property("home").unwrap(),
            Value::String("library".into())
        );
    }

    #[test]
    fn broken_skin_is_reported() {
        let def = compile(
            r#"export component App inherits Window {
                out property <int> skin-contract: 1;
                in property <int> screen;
                in property <[string]> games;
                in property <string> selected;       // should be a number
                callback frame();                   // should be an image property
                in property <int> my-extra;
                callback tile-clicked(int);
            }"#,
        );
        let r = check(&def);
        assert_eq!(r.wrong_kind, ["selected", "frame"]);
        assert_eq!(
            r.missing_required,
            [
                "frame-x",
                "frame-y",
                "frame-width",
                "frame-height",
                "menu",
                "menu-item"
            ]
        );
        assert_eq!(
            r.missing_optional,
            [
                "games-in-color",
                "game-labels",
                "game-title",
                "game-system",
                "toasts",
                "stats",
                "stats-fps",
                "stats-speed",
                "stats-detail",
                "fast-forward",
                "movie",
                "movie-recording",
                "columns",
                "tv-games",
                "tv-item",
                "tv-clicked",
                "tv-tab-clicked",
                "nav-row",
                "nav-icon",
                "nav-bar",
                "nav-side",
                "app-version",
                "update-notice",
                "players",
                "player-item",
                "player-current",
                "player-facts",
                "player-clicked",
                "switch-player-clicked",
                "edit-player",
                "edit-new",
                "edit-item",
                "edit-can-remove",
                "edit-clicked",
                "edit-done-clicked",
                "edit-remove-clicked",
                "remove-player",
                "remove-item",
                "remove-facts",
                "remove-answered",
                "search-scope-clicked",
                "home",
                "system-counts",
                "theme",
                "search-key",
                "search-result",
                "search-first",
                "search-scope",
                "text-title",
                "text-help",
                "text-error",
                "system-keyboard",
                "search-key-clicked",
                "system-cards",
                "system-item",
                "makers",
                "maker",
                "library-system",
                "library-system-detail",
                "library-back",
                "system-opened",
                "maker-clicked",
                "all-games-clicked",
                "menu-clicked",
                "library-status",
                "can-add-folders",
                "add-folder-clicked",
                "can-open-files",
                "open-file-clicked",
                "slots",
                "slot-item",
                "slot-action",
                "slot-clicked",
                "slot-mode-clicked",
                "can-copy",
                "copy-what",
                "copy-to",
                "copy-item",
                "copy-note",
                "copy-clicked",
                "back-clicked",
                "touch-controls",
                "touch-visible",
                "touch-arranging",
                "touch-speed-buttons",
                "touch-opacity",
                "crosshair-visible",
                "crosshair-x",
                "crosshair-y",
                "borderless",
                "settings-pages",
                "settings-page",
                "settings-rows",
                "settings-item",
                "settings-help",
                "settings-preview",
                "settings-clicked",
                "settings-page-clicked",
                "settings-row-clicked",
                "settings-step",
                "settings-choice",
                "settings-set",
                "settings-title",
                "settings-subtitle",
                "settings-back-label",
                "about-action",
                "settings-section",
                "settings-section-clicked",
                "settings-bind-start",
                "settings-bind-count",
                "settings-other-rows",
                "settings-other-bind-start",
                "settings-other-bind-count",
                "settings-other-row-clicked",
                "settings-back-clicked",
                "touch-arrange",
                "library-view",
                "view-clicked",
                "systems",
                "system-filter",
                "system-clicked",
                "search",
                "searching",
                "search-clicked",
                "search-edited",
                "search-done"
            ]
        );
        assert_eq!(r.unknown, ["my-extra"]);
    }

    #[test]
    fn game_struct_must_match_exactly() {
        i_slint_backend_testing::init_no_event_loop();
        let ui = compile(BUILT_IN).create().unwrap();
        assert!(game_struct_matches(&ui));
        let other = compile(
            r#"export struct Game { title: string }
            export component App inherits Window { in property <[Game]> games; }"#,
        );
        assert!(!game_struct_matches(&other.create().unwrap()));
    }

    /// A list that notes which of its rows are asked for.
    struct Watched {
        rows: Vec<Value>,
        asked: Rc<RefCell<HashSet<usize>>>,
    }

    impl Model for Watched {
        type Data = Value;
        fn row_count(&self) -> usize {
            self.rows.len()
        }
        fn row_data(&self, row: usize) -> Option<Value> {
            self.asked.borrow_mut().insert(row);
            self.rows.get(row).cloned()
        }
        fn model_tracker(&self) -> &dyn slint::ModelTracker {
            &()
        }
    }

    /// Let the skin lay itself out and run what follows from changes.
    fn settle(ui: &ComponentInstance) {
        for x in 0..4 {
            slint::platform::update_timers_and_animations();
            ui.window().dispatch_event(slint::platform::WindowEvent::PointerMoved {
                position: slint::LogicalPosition::new(900.0 + x as f32, 600.0),
            });
        }
    }

    #[test]
    fn a_large_library_makes_only_the_rows_on_screen() {
        i_slint_backend_testing::init_no_event_loop();
        for (skin, source) in [("default", BUILT_IN.to_string()), ("library", library_source())] {
            for view in [0, 1] {
                let ui = compile(&source).create().unwrap();
                ui.window().set_size(slint::PhysicalSize::new(1920, 1080));
                let asked = Rc::new(RefCell::new(HashSet::new()));
                let rows = (0..3000)
                    .map(|i| game(&format!("Game {i}"), "Game Boy", false, Image::default(), "G", "", false, ""))
                    .collect();
                set(&ui, "library-view", Value::Number(view as f64));
                set(&ui, "games", Value::Model(ModelRc::new(Watched { rows, asked: asked.clone() })));
                ui.show().unwrap();
                settle(&ui);
                // From the top, then a letter jump: what's on screen, the
                // selected game with it, and never the rest.
                for at in [0, 2000] {
                    asked.borrow_mut().clear();
                    set(&ui, "selected", Value::Number(at as f64));
                    settle(&ui);
                    let asked = asked.borrow();
                    let what = format!("{skin}, view {view}, at {at}: {} games", asked.len());
                    assert!(asked.len() <= 60, "{what}");
                    assert!(at == 0 || asked.contains(&at), "{what}");
                }
            }
        }
    }

    #[test]
    fn set_rows_changes_only_the_rows_that_differ() {
        i_slint_backend_testing::init_no_event_loop();
        let ui = compile(BUILT_IN).create().unwrap();
        let row = |value: &str| with_kind(setting_row("Row", value, true), "choice", &["a".into(), "b".into()], Vec::new());
        let shown = || match ui.get_property("settings-rows").unwrap() {
            Value::Model(m) => m,
            _ => unreachable!(),
        };
        set_rows(&ui, "settings-rows", vec![row("a"), row("a")]);
        let first = shown();
        set_rows(&ui, "settings-rows", vec![row("a"), row("b")]);
        // The same list, its second row changed.
        assert!(first == shown());
        assert!(same(&first.row_data(0).unwrap(), &row("a")) && same(&first.row_data(1).unwrap(), &row("b")));
        set_rows(&ui, "settings-rows", vec![row("a")]);
        assert!(first != shown() && shown().row_count() == 1);
    }
}
