//! The Tessera app: library, menus and skins on Slint.
//!
//! Platform shells (`frontends/desktop`, `frontends/android`) set up Slint's
//! backend for their platform, then call [`run`] with what only they know
//! (where games and skins live). Everything the user sees is decided here
//! and drawn by the skin.
//!
//! This is the Phase 3.1 skeleton: it shows the library in the chosen skin.
//! Playing games, input, audio and the GPU device move in from the
//! prototypes in the following steps (see `docs/ROADMAP.md`).

use std::path::PathBuf;

use anyhow::{Result, anyhow};
use slint::{ComponentHandle, Image, ModelRc, VecModel};
use slint_interpreter::{Struct, Value};

pub mod library;
pub mod skin;

pub use skin::SkinSource;

/// What the platform shell tells the app.
#[derive(Clone, Debug, Default)]
pub struct Platform {
    /// Folders scanned for games.
    pub library_dirs: Vec<PathBuf>,
    /// The skin to start with; the built-in one is used if it fails.
    pub skin: SkinSource,
}

/// Run the app until its window closes. Slint's backend must already be set
/// up by the shell.
pub fn run(platform: Platform) -> Result<()> {
    let entries = library::scan(&platform.library_dirs);

    let ui = match skin::load(&platform.skin) {
        Ok(ui) => ui,
        Err(e) if !matches!(platform.skin, SkinSource::BuiltIn) => {
            log::error!("{e:#}; using the built-in skin");
            skin::load(&SkinSource::BuiltIn)?
        }
        Err(e) => return Err(e),
    };

    let games: Vec<Value> = entries
        .iter()
        .map(|e| {
            Value::Struct(Struct::from_iter([
                ("title".to_string(), Value::String(e.title.as_str().into())),
                ("system".to_string(), Value::String(e.system.into())),
                ("thumb".to_string(), Value::Image(Image::default())),
            ]))
        })
        .collect();
    skin::set(
        &ui,
        "games",
        Value::Model(ModelRc::new(VecModel::from(games))),
    );
    skin::set(&ui, "selected", Value::Number(0.0));
    skin::set(&ui, "screen", Value::Number(0.0));

    ui.set_callback("tile-clicked", move |args| {
        if let Some(Value::Number(i)) = args.first() {
            let i = *i as usize;
            if let Some(e) = entries.get(i) {
                log::info!("picked {} ({})", e.title, e.path.display());
            }
        }
        Value::Void
    })
    .map_err(|e| anyhow!("skin: {e}"))?;
    ui.set_callback("menu-clicked", |_| Value::Void)
        .map_err(|e| anyhow!("skin: {e}"))?;

    ui.run()?;
    Ok(())
}
