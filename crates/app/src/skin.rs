//! Skins: the whole UI is a `.slint` file compiled at runtime. A skin must
//! export a component named `App` with the properties and callbacks listed
//! at the top of `skins/default.slint` (the skin contract).

use std::path::PathBuf;
use std::time::Instant;

use anyhow::{Context, Result};
use slint::{ModelRc, VecModel};
use slint_interpreter::{ComponentInstance, Value};

/// The built-in skin, used when no other is chosen or the chosen one fails.
const BUILT_IN: &str = include_str!("../skins/default.slint");

/// Where a skin comes from.
#[derive(Clone, Debug, Default)]
pub enum SkinSource {
    #[default]
    BuiltIn,
    File(PathBuf),
}

/// Compile a skin and create its `App` component.
pub fn load(source: &SkinSource) -> Result<ComponentInstance> {
    let t = Instant::now();
    let mut compiler = slint_interpreter::Compiler::new();
    // Skins are written against a fixed language edition, so newer Slint
    // releases keep loading them the same way.
    compiler.set_edition((1, 19));
    let result = match source {
        SkinSource::File(path) => spin_on::spin_on(compiler.build_from_path(path)),
        SkinSource::BuiltIn => spin_on::spin_on(
            compiler.build_from_source(BUILT_IN.into(), "skins/default.slint".into()),
        ),
    };
    for d in result.diagnostics() {
        log::warn!("skin: {d}");
    }
    let def = result
        .component("App")
        .context("the skin has no exported `App` component")?;
    let ui = def.create()?;
    log::info!(
        "skin {source:?} compiled and created in {:.0} ms",
        t.elapsed().as_secs_f64() * 1000.0
    );
    Ok(ui)
}

/// Set a skin property, logging (not failing) if the skin lacks it.
pub fn set(ui: &ComponentInstance, name: &str, value: Value) {
    if let Err(e) = ui.set_property(name, value) {
        log::warn!("skin property {name}: {e}");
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

/// Set a number property, skipping the write (and the redraw it causes) when
/// it hasn't changed.
pub fn set_number_if_changed(ui: &ComponentInstance, name: &str, n: f64) {
    if !matches!(ui.get_property(name), Ok(Value::Number(old)) if old == n) {
        set(ui, name, Value::Number(n));
    }
}

/// A number property, or 0 if the skin lacks it.
pub fn get_number(ui: &ComponentInstance, name: &str) -> f64 {
    match ui.get_property(name) {
        Ok(Value::Number(n)) => n,
        _ => 0.0,
    }
}
