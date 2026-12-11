//! RetroArch slang shader presets: the shaders folder's list, each preset's
//! parameters, and which preset (with which parameter values) the config
//! gives a system or game.
//!
//! The config keeps them with the system's own settings: `shader` is the
//! preset's path in the shaders folder (`handheld/gameboy.slangp`), and
//! `shader.<parameter>` a parameter's value, in `[systems.<id>]` or, for one
//! game, `[games."<game>"]`. `upscaler` names one of [`UPSCALERS`], drawn
//! before the shader.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use librashader::preprocess::ShaderSource;
use librashader::presets::{ShaderFeatures, ShaderPreset};
use tessera_session::Config;

mod bundled {
    include!(concat!(env!("OUT_DIR"), "/bundled_shaders.rs"));
}

/// What the bundled shaders' marker file is called: the set's version,
/// then the files written, one a line.
const MARKER: &str = ".bundled";

/// Write the shaders that come with Tessera into `dir`, unless this set is
/// there already. Files of an earlier set that this one hasn't are removed;
/// nothing else in the folder is touched.
pub fn install_bundled(dir: &Path) -> std::io::Result<bool> {
    install(dir, bundled::FILES, bundled::VERSION)
}

fn install(dir: &Path, files: &[(&str, &[u8])], version: &str) -> std::io::Result<bool> {
    let marker = dir.join(MARKER);
    let old = std::fs::read_to_string(&marker).unwrap_or_default();
    let mut lines = old.lines();
    if lines.next() == Some(version) {
        return Ok(false);
    }
    for gone in lines.filter(|l| !files.iter().any(|(p, _)| p == l)) {
        let _ = std::fs::remove_file(dir.join(gone));
    }
    let mut list = format!("{version}\n");
    for (rel, bytes) in files {
        let path = dir.join(rel);
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        std::fs::write(&path, bytes)?;
        list += rel;
        list.push('\n');
    }
    std::fs::write(marker, list)?;
    Ok(true)
}

/// The setting's key; parameters are `shader.<id>`.
pub const KEY: &str = "shader";
/// The upscaler's key.
const UPSCALER_KEY: &str = "upscaler";

/// The Upscaling row's choices, bundled: name, and preset in the shaders
/// folder.
pub const UPSCALERS: &[(&str, &str)] = &[
    ("xBRZ", "edge-smoothing/xbrz/xbrz-freescale.slangp"),
    ("ScaleFX", "edge-smoothing/scalefx/scalefx.slangp"),
    ("Super-xBR", "edge-smoothing/xbr/super-xbr.slangp"),
    ("HQ4x", "edge-smoothing/hqx/hq4x.slangp"),
    ("OmniScale", "edge-smoothing/omniscale/omniscale.slangp"),
];
const PARAM_PREFIX: &str = "shader.";

/// The features the game pass loads presets with; parsing must match.
pub const FEATURES: ShaderFeatures =
    ShaderFeatures::ORIGINAL_ASPECT_UNIFORMS.union(ShaderFeatures::FRAMETIME_UNIFORMS);

/// Every preset under `dir`, as paths relative to it with `/` between
/// folders, sorted.
pub fn find(dir: &Path) -> Vec<String> {
    fn walk(dir: &Path, base: &Path, out: &mut Vec<String>) {
        let Ok(entries) = std::fs::read_dir(dir) else {
            return;
        };
        for e in entries.flatten() {
            let p = e.path();
            if p.is_dir() {
                walk(&p, base, out);
            } else if p
                .extension()
                .is_some_and(|x| x.eq_ignore_ascii_case("slangp"))
                && let Ok(rel) = p.strip_prefix(base)
            {
                out.push(rel.to_string_lossy().replace('\\', "/"));
            }
        }
    }
    let mut out = Vec::new();
    walk(dir, dir, &mut out);
    out.sort_by_key(|s| s.to_lowercase());
    out
}

/// How a preset is named in the settings: its path without `.slangp`.
pub fn label(rel: &str) -> String {
    if rel.is_empty() {
        return "None".into();
    }
    rel.strip_suffix(".slangp").unwrap_or(rel).to_string()
}

/// A parameter a preset's shaders declare (`#pragma parameter`).
#[derive(Clone, Debug, PartialEq)]
pub struct Param {
    pub id: String,
    pub label: String,
    /// The preset's value, or the shader's when the preset doesn't set one.
    pub default: f32,
    pub min: f32,
    pub max: f32,
    pub step: f32,
}

impl Param {
    /// Move `value` one step, staying in range.
    pub fn step(&self, value: f32, forward: bool) -> f32 {
        let step = if self.step > 0.0 {
            self.step
        } else {
            (self.max - self.min) / 20.0
        };
        let v = if forward { value + step } else { value - step };
        // Snap to the step's grid from the minimum, so repeated steps
        // don't drift (0.1 + 0.1 + 0.1 ...).
        let snapped = if step > 0.0 {
            self.min + ((v - self.min) / step).round() * step
        } else {
            v
        };
        snapped.clamp(self.min.min(self.max), self.max.max(self.min))
    }
}

/// A value as the settings show it: no more decimals than the step has.
pub fn shown(value: f32, step: f32) -> String {
    let decimals = (0..4)
        .find(|&d| {
            let scaled = step * 10f32.powi(d);
            (scaled - scaled.round()).abs() < 1e-3
        })
        .unwrap_or(4) as usize;
    format!("{value:.decimals$}")
}

/// The preset's parameters, in the order its passes declare them.
pub fn params(preset: &Path) -> Result<Vec<Param>, String> {
    let parsed = ShaderPreset::try_parse(preset, FEATURES).map_err(|e| e.to_string())?;
    let overrides: BTreeMap<&str, f32> = parsed
        .parameters
        .iter()
        .map(|p| (p.name.as_str(), p.value))
        .collect();
    let mut out: Vec<Param> = Vec::new();
    for pass in &parsed.passes {
        let source = ShaderSource::load(&pass.path, FEATURES).map_err(|e| e.to_string())?;
        // In the order the shader declares them (they come as a map):
        // where each `#pragma parameter` line is, then by name.
        let mut order = Vec::new();
        declared(&pass.path, &mut order, 0);
        let at = |id: &str| order.iter().position(|o| o == id).unwrap_or(usize::MAX);
        let mut found: Vec<_> = source.parameters.values().collect();
        found.sort_by(|a, b| at(&a.id).cmp(&at(&b.id)).then_with(|| a.id.cmp(&b.id)));
        for p in found {
            if out.iter().any(|o| o.id == p.id.as_str()) {
                continue;
            }
            out.push(Param {
                id: p.id.to_string(),
                label: p.description.trim().to_string(),
                default: overrides.get(p.id.as_str()).copied().unwrap_or(p.initial),
                min: p.minimum,
                max: p.maximum,
                step: p.step,
            });
        }
    }
    Ok(out)
}

/// The parameters a shader file declares, in order, following its
/// `#include`s (the preprocessed source drops the lines).
fn declared(path: &Path, out: &mut Vec<String>, depth: u32) {
    let Ok(text) = std::fs::read_to_string(path) else {
        return;
    };
    for line in text.lines().map(str::trim_start) {
        if let Some(rest) = line.strip_prefix("#pragma parameter ") {
            if let Some(id) = rest.split_whitespace().next() {
                out.push(id.to_string());
            }
        } else if let Some(rest) = line.strip_prefix("#include ")
            && depth < 16
            && let Some(name) = rest
                .trim()
                .strip_prefix('"')
                .and_then(|r| r.split('"').next())
            && let Some(dir) = path.parent()
        {
            declared(&dir.join(name), out, depth + 1);
        }
    }
}

/// When the preset or any of its passes last changed, to reload it when
/// someone edits it.
pub fn modified(preset: &Path) -> Option<SystemTime> {
    let mtime = |p: &Path| std::fs::metadata(p).and_then(|m| m.modified()).ok();
    let mut newest = mtime(preset)?;
    if let Ok(parsed) = ShaderPreset::try_parse(preset, FEATURES) {
        for pass in &parsed.passes {
            if let Some(t) = mtime(&pass.path) {
                newest = newest.max(t);
            }
        }
    }
    Some(newest)
}

/// Where a scope's settings are kept.
fn table<'a>(
    config: &'a Config,
    system: &str,
    game: Option<&str>,
) -> Option<&'a BTreeMap<String, String>> {
    match game {
        Some(g) => config.games.get(g),
        None => config.systems.get(system),
    }
}

fn table_mut<'a>(
    config: &'a mut Config,
    system: &str,
    game: Option<&str>,
) -> &'a mut BTreeMap<String, String> {
    match game {
        Some(g) => config.games.entry(g.to_string()).or_default(),
        None => config.systems.entry(system.to_string()).or_default(),
    }
}

/// Drop a scope's table once it's empty, as the system page does.
fn tidy(config: &mut Config, system: &str, game: Option<&str>) {
    match game {
        Some(g) => {
            if config.games.get(g).is_some_and(BTreeMap::is_empty) {
                config.games.remove(g);
            }
        }
        None => {
            if config.systems.get(system).is_some_and(BTreeMap::is_empty) {
                config.systems.remove(system);
            }
        }
    }
}

/// The preset a game (or, without one, every game of `system`) gets, as a
/// path in the shaders folder ("" for none), and whether the game sets it
/// itself.
pub fn preset(config: &Config, system: &str, game: Option<&str>) -> (String, bool) {
    stored(config, system, game, KEY)
}

/// The upscaler a game (or every game of `system`) gets, by name ("" for
/// none), and whether the game sets it itself.
pub fn upscaler(config: &Config, system: &str, game: Option<&str>) -> (String, bool) {
    stored(config, system, game, UPSCALER_KEY)
}

fn stored(config: &Config, system: &str, game: Option<&str>, key: &str) -> (String, bool) {
    if let Some(v) = game
        .and_then(|g| table(config, system, Some(g)))
        .and_then(|t| t.get(key))
    {
        return (v.clone(), true);
    }
    let v = table(config, system, None)
        .and_then(|t| t.get(key))
        .cloned()
        .unwrap_or_default();
    (v, false)
}

/// Step the scope's upscaler through [`UPSCALERS`] ("" first, for none),
/// wrapping round. None for every game is no setting at all.
pub fn step_upscaler(config: &mut Config, system: &str, game: Option<&str>, forward: bool) {
    let current = upscaler(config, system, game).0;
    let names: Vec<&str> = std::iter::once("")
        .chain(UPSCALERS.iter().map(|u| u.0))
        .collect();
    let n = names.len();
    let i = names.iter().position(|c| *c == current).unwrap_or(0);
    let next = names[if forward {
        (i + 1) % n
    } else {
        (i + n - 1) % n
    }];
    if next.is_empty() && game.is_none() {
        reset_upscaler(config, system, None);
    } else {
        table_mut(config, system, game).insert(UPSCALER_KEY.to_string(), next.to_string());
    }
}

/// Put the upscaler back: a game to its system's, a system to none.
pub fn reset_upscaler(config: &mut Config, system: &str, game: Option<&str>) {
    table_mut(config, system, game).remove(UPSCALER_KEY);
    tidy(config, system, game);
}

/// The upscaler's preset in `dir`, if `name` is one.
pub fn upscaler_path(dir: &Path, name: &str) -> Option<PathBuf> {
    UPSCALERS
        .iter()
        .find(|u| u.0 == name)
        .map(|u| dir.join(u.1))
}

/// What the game pass draws with: the upscaler's passes, then the
/// shader's, as RetroArch's "append preset" joins them. None for neither.
pub fn chain(
    upscaler: Option<&Path>,
    shader: Option<&Path>,
) -> Result<Option<ShaderPreset>, String> {
    let parse = |p: &Path| {
        ShaderPreset::try_parse(p, FEATURES).map_err(|e| format!("{}: {e}", p.display()))
    };
    Ok(
        match (
            upscaler.map(parse).transpose()?,
            shader.map(parse).transpose()?,
        ) {
            (Some(mut first), Some(then)) => {
                let n = first.passes.len() as i32;
                first.passes.extend(then.passes.into_iter().map(|mut p| {
                    p.meta.id += n;
                    p
                }));
                first.pass_count = first.passes.len() as i32;
                first.textures.extend(then.textures);
                first.parameters.extend(then.parameters);
                first.features = then.features;
                Some(first)
            }
            (one, other) => one.or(other),
        },
    )
}

/// A parameter's stored value for the scope, and whether the game sets it
/// itself. A game with its own preset doesn't take the system's values
/// (they were for another preset).
pub fn param_value(
    config: &Config,
    system: &str,
    game: Option<&str>,
    id: &str,
) -> (Option<f32>, bool) {
    let key = format!("{PARAM_PREFIX}{id}");
    let read = |t: Option<&BTreeMap<String, String>>| {
        t.and_then(|t| t.get(&key))
            .and_then(|v| v.parse::<f32>().ok())
    };
    if let Some(g) = game {
        if let Some(v) = read(table(config, system, Some(g))) {
            return (Some(v), true);
        }
        if preset(config, system, Some(g)).1 {
            return (None, false);
        }
    }
    (read(table(config, system, None)), false)
}

/// Every parameter's value in effect: stored, or the preset's default.
pub fn values(
    config: &Config,
    system: &str,
    game: Option<&str>,
    params: &[Param],
) -> Vec<(String, f32)> {
    params
        .iter()
        .map(|p| {
            let v = param_value(config, system, game, &p.id)
                .0
                .unwrap_or(p.default);
            (p.id.clone(), v.clamp(p.min.min(p.max), p.max.max(p.min)))
        })
        .collect()
}

/// Set the scope's preset ("" for none). Its parameter values go: they were
/// for the preset it had. None for every game is no setting at all; for
/// one game it's kept, over the system's.
pub fn set_preset(config: &mut Config, system: &str, game: Option<&str>, rel: &str) {
    if rel.is_empty() && game.is_none() {
        reset_preset(config, system, None);
        return;
    }
    let t = table_mut(config, system, game);
    t.retain(|k, _| !k.starts_with(PARAM_PREFIX));
    t.insert(KEY.to_string(), rel.to_string());
}

/// Step the scope's preset through `choices` ("" first, for none),
/// wrapping round. Returns the new one.
pub fn step_preset(
    config: &mut Config,
    system: &str,
    game: Option<&str>,
    choices: &[String],
    forward: bool,
) -> String {
    let current = preset(config, system, game).0;
    // Nothing to choose from: leave it be.
    if choices.is_empty() {
        return current;
    }
    let mut all = vec![String::new()];
    all.extend(choices.iter().cloned());
    let i = all.iter().position(|c| *c == current).unwrap_or(0);
    let n = all.len();
    let next = all[if forward {
        (i + 1) % n
    } else {
        (i + n - 1) % n
    }]
    .clone();
    set_preset(config, system, game, &next);
    next
}

/// Store a parameter's value for the scope.
pub fn set_param(config: &mut Config, system: &str, game: Option<&str>, id: &str, value: f32) {
    table_mut(config, system, game).insert(format!("{PARAM_PREFIX}{id}"), value.to_string());
}

/// Put the preset back: a game to its system's, a system to none (its
/// parameter values go too).
pub fn reset_preset(config: &mut Config, system: &str, game: Option<&str>) {
    let t = table_mut(config, system, game);
    t.remove(KEY);
    t.retain(|k, _| !k.starts_with(PARAM_PREFIX));
    tidy(config, system, game);
}

/// Put a parameter back to the system's value (for a game) or the preset's.
pub fn reset_param(config: &mut Config, system: &str, game: Option<&str>, id: &str) {
    table_mut(config, system, game).remove(&format!("{PARAM_PREFIX}{id}"));
    tidy(config, system, game);
}

/// The preset's file, if one is set.
pub fn path(dir: &Path, rel: &str) -> Option<PathBuf> {
    (!rel.is_empty()).then(|| dir.join(rel))
}

#[cfg(test)]
mod tests {
    use super::*;

    const GB: &str = "gb";
    const TETRIS: Option<&str> = Some("Tetris");

    #[test]
    fn system_then_game_and_params_follow_the_preset() {
        let mut c = Config::default();
        assert_eq!(preset(&c, GB, TETRIS), (String::new(), false));
        let choices = vec![
            "crt/zfast.slangp".to_string(),
            "handheld/dot.slangp".to_string(),
        ];
        assert_eq!(
            step_preset(&mut c, GB, None, &choices, true),
            "crt/zfast.slangp"
        );
        set_param(&mut c, GB, None, "CURV", 0.5);
        assert_eq!(preset(&c, GB, TETRIS), ("crt/zfast.slangp".into(), false));
        assert_eq!(
            param_value(&c, GB, TETRIS, "CURV"),
            (Some(0.5), false),
            "the system's"
        );

        // A game's own value over the system's.
        set_param(&mut c, GB, TETRIS, "CURV", 0.25);
        assert_eq!(param_value(&c, GB, TETRIS, "CURV"), (Some(0.25), true));
        reset_param(&mut c, GB, TETRIS, "CURV");
        assert!(c.games.is_empty());

        // A game's own preset doesn't take the system's values.
        step_preset(&mut c, GB, TETRIS, &choices, false);
        assert_eq!(
            preset(&c, GB, TETRIS),
            (String::new(), true),
            "none, for this game"
        );
        assert_eq!(param_value(&c, GB, TETRIS, "CURV"), (None, false));

        // Changing a preset drops its values.
        step_preset(&mut c, GB, None, &choices, true);
        assert_eq!(param_value(&c, GB, None, "CURV"), (None, false));

        reset_preset(&mut c, GB, TETRIS);
        reset_preset(&mut c, GB, None);
        assert!(c.games.is_empty() && c.systems.is_empty());

        // No presets: nothing changes. None for every game stores nothing.
        assert_eq!(step_preset(&mut c, GB, None, &[], true), "");
        assert!(c.systems.is_empty());
        step_preset(&mut c, GB, None, &choices, true);
        step_preset(&mut c, GB, None, &choices, false);
        assert!(c.systems.is_empty(), "back to none");
    }

    #[test]
    fn steps_snap_and_stay_in_range() {
        let p = Param {
            id: "x".into(),
            label: String::new(),
            default: 0.0,
            min: 0.0,
            max: 0.3,
            step: 0.1,
        };
        let mut v = 0.0;
        for _ in 0..5 {
            v = p.step(v, true);
        }
        assert_eq!(shown(v, p.step), "0.3");
        assert_eq!(p.step(0.0, false), 0.0);
        assert_eq!(shown(2.0, 1.0), "2");
        assert_eq!(shown(0.05, 0.05), "0.05");
    }

    #[test]
    fn params_come_in_the_shaders_order_with_the_presets_values() {
        let dir = tempfile::tempdir().unwrap();
        let d = dir.path();
        std::fs::write(
            d.join("a.slang"),
            "#version 450
#pragma parameter ZED \"Zed\" 1.0 0.0 2.0 0.5
#pragma parameter ALPHA \"Alpha\" 0.25 0.0 1.0 0.05
#pragma stage vertex
void main() {}
#pragma stage fragment
void main() {}
",
        )
        .unwrap();
        std::fs::write(
            d.join("p.slangp"),
            "shaders = 1
shader0 = a.slang
parameters = \"ALPHA\"
ALPHA = 0.5
",
        )
        .unwrap();
        let p = params(&d.join("p.slangp")).unwrap();
        let ids: Vec<_> = p.iter().map(|p| p.id.as_str()).collect();
        assert_eq!(ids, ["ZED", "ALPHA"]);
        assert_eq!(p[0].label, "Zed");
        assert_eq!(p[1].default, 0.5, "the preset's value");
        assert_eq!((p[0].min, p[0].max, p[0].step), (0.0, 2.0, 0.5));
    }

    #[test]
    fn bundled_shaders_install_once_and_replace_their_old_set() {
        let dir = tempfile::tempdir().unwrap();
        let d = dir.path();
        std::fs::write(d.join("mine.slangp"), "").unwrap();
        let v1: &[(&str, &[u8])] = &[("crt/a.slangp", b"1"), ("crt/old.slang", b"x")];
        assert!(install(d, v1, "v1").unwrap());
        assert!(!install(d, v1, "v1").unwrap(), "already there");
        let v2: &[(&str, &[u8])] = &[("crt/a.slangp", b"2")];
        assert!(install(d, v2, "v2").unwrap());
        assert_eq!(std::fs::read(d.join("crt/a.slangp")).unwrap(), b"2");
        assert!(!d.join("crt/old.slang").exists(), "the old set's file goes");
        assert!(d.join("mine.slangp").exists(), "the user's stay");
    }

    #[test]
    fn the_bundled_set_loads_as_presets() {
        let dir = tempfile::tempdir().unwrap();
        install_bundled(dir.path()).unwrap();
        let found = find(dir.path());
        assert!(
            found.contains(&"crt/zfast-crt.slangp".to_string()),
            "{found:?}"
        );
        for rel in &found {
            params(&dir.path().join(rel)).unwrap_or_else(|e| panic!("{rel}: {e}"));
        }
    }

    #[test]
    fn upscalers_are_bundled_and_go_before_the_shader() {
        let dir = tempfile::tempdir().unwrap();
        install_bundled(dir.path()).unwrap();
        let shader = dir.path().join("crt/zfast-crt.slangp");
        let alone = chain(None, Some(&shader)).unwrap().unwrap().passes.len();
        for (name, _) in UPSCALERS {
            let up = upscaler_path(dir.path(), name).unwrap();
            let first = chain(Some(&up), None).unwrap().unwrap().passes.len();
            let both = chain(Some(&up), Some(&shader)).unwrap().unwrap();
            assert_eq!(both.passes.len(), first + alone, "{name}");
            assert_eq!(both.pass_count as usize, both.passes.len());
            let ids: Vec<i32> = both.passes.iter().map(|p| p.meta.id).collect();
            assert_eq!(
                ids,
                (0..both.passes.len() as i32).collect::<Vec<_>>(),
                "{name}"
            );
        }
        assert!(chain(None, None).unwrap().is_none());

        let mut c = Config::default();
        step_upscaler(&mut c, GB, None, true);
        assert_eq!(upscaler(&c, GB, TETRIS), ("xBRZ".to_string(), false));
        step_upscaler(&mut c, GB, TETRIS, false);
        assert_eq!(upscaler(&c, GB, TETRIS), (String::new(), true));
        step_upscaler(&mut c, GB, None, false);
        assert!(upscaler(&c, GB, None).0.is_empty() && !c.systems.contains_key(GB));
    }

    #[test]
    fn finds_presets_in_folders() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(dir.path().join("crt")).unwrap();
        std::fs::write(dir.path().join("crt/b.slangp"), "").unwrap();
        std::fs::write(dir.path().join("A.slangp"), "").unwrap();
        std::fs::write(dir.path().join("notes.txt"), "").unwrap();
        assert_eq!(find(dir.path()), ["A.slangp", "crt/b.slangp"]);
        assert_eq!(label("crt/b.slangp"), "crt/b");
        assert_eq!(label(""), "None");
    }
}
