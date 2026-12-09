//! The settings screen's contents: pages of entries, each a value in the
//! config shown and changed the same way, whatever it is.
//!
//! Entries are described with the [`SettingKind`] systems use for their
//! own settings, so a system's page can be shown the same way later.

use tessera_core::SettingKind;
use tessera_session::{Config, LibraryView, Scaling};

/// A page of the settings screen.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Page {
    General,
    Video,
}

impl Page {
    pub const ALL: [Page; 2] = [Page::General, Page::Video];

    pub fn title(self) -> &'static str {
        match self {
            Page::General => "General",
            Page::Video => "Video",
        }
    }
}

/// One setting on a page.
pub struct Entry {
    /// Names the setting for the app to act on a change (`"fullscreen"`).
    pub key: &'static str,
    pub label: &'static str,
    /// A sentence on what it does, shown for the selected entry.
    pub help: &'static str,
    pub kind: SettingKind,
    /// Only on desktop, where there's a window to size.
    pub desktop_only: bool,
    /// The value, as `kind` spells it: `"true"`, a choice id, a number.
    pub get: fn(&Config) -> String,
    /// Store a value `kind` allows.
    pub set: fn(&mut Config, &str),
}

const ON_OFF: SettingKind = SettingKind::Toggle;

fn flag(value: &str) -> bool {
    value == "true"
}

const GENERAL: &[Entry] = &[
    Entry {
        key: "auto_resume",
        label: "Resume where you left off",
        help: "Save the game's state when you quit, and carry on from it the next time you start the game.",
        kind: ON_OFF,
        desktop_only: false,
        get: |c| c.general.auto_resume.to_string(),
        set: |c, v| c.general.auto_resume = flag(v),
    },
    Entry {
        key: "library_view",
        label: "Library view",
        help: "Show the library as a grid of pictures or as a list.",
        kind: SettingKind::Choice(&[("grid", "Grid"), ("list", "List")]),
        desktop_only: false,
        get: |c| match c.general.library_view {
            LibraryView::Grid => "grid".into(),
            LibraryView::List => "list".into(),
        },
        set: |c, v| {
            c.general.library_view = if v == "list" {
                LibraryView::List
            } else {
                LibraryView::Grid
            }
        },
    },
    Entry {
        key: "touch_speed_buttons",
        label: "Touch rewind and fast-forward",
        help: "Rewind and fast-forward buttons on the on-screen gamepad.",
        kind: ON_OFF,
        desktop_only: false,
        get: |c| c.general.touch_speed_buttons.to_string(),
        set: |c, v| c.general.touch_speed_buttons = flag(v),
    },
];

const VIDEO: &[Entry] = &[
    Entry {
        key: "scaling",
        label: "Scaling",
        help: "Integer keeps every pixel the same size; Fit fills as much as it can at the right shape; Stretch fills the window.",
        kind: SettingKind::Choice(&[
            ("integer", "Integer"),
            ("fit", "Fit"),
            ("stretch", "Stretch"),
        ]),
        desktop_only: false,
        get: |c| match c.video.scaling {
            Scaling::Integer => "integer".into(),
            Scaling::Fit => "fit".into(),
            Scaling::Stretch => "stretch".into(),
        },
        set: |c, v| {
            c.video.scaling = match v {
                "fit" => Scaling::Fit,
                "stretch" => Scaling::Stretch,
                _ => Scaling::Integer,
            }
        },
    },
    Entry {
        key: "aspect_correction",
        label: "Aspect correction",
        help: "Show pixels at the shape the original display had, rather than square.",
        kind: ON_OFF,
        desktop_only: false,
        get: |c| c.video.aspect_correction.to_string(),
        set: |c, v| c.video.aspect_correction = flag(v),
    },
    Entry {
        key: "show_fps",
        label: "Frame-rate counter",
        help: "Show frames per second and the speed while a game plays (F3, or Select + Y).",
        kind: ON_OFF,
        desktop_only: false,
        get: |c| c.general.show_fps.to_string(),
        set: |c, v| c.general.show_fps = flag(v),
    },
    Entry {
        key: "fullscreen",
        label: "Fullscreen",
        help: "Fill the screen (F11).",
        kind: ON_OFF,
        desktop_only: true,
        get: |c| c.window.fullscreen.to_string(),
        set: |c, v| c.window.fullscreen = flag(v),
    },
    Entry {
        key: "borderless",
        label: "Borderless window",
        help: "A window without a title bar or border.",
        kind: ON_OFF,
        desktop_only: true,
        get: |c| c.window.borderless.to_string(),
        set: |c, v| c.window.borderless = flag(v),
    },
];

/// The entries on `page`, leaving out those the platform doesn't have.
pub fn entries(page: Page, desktop: bool) -> Vec<&'static Entry> {
    let all = match page {
        Page::General => GENERAL,
        Page::Video => VIDEO,
    };
    all.iter().filter(|e| desktop || !e.desktop_only).collect()
}

/// The value as the user reads it: "On", "Integer", "64".
pub fn shown(entry: &Entry, config: &Config) -> String {
    let value = (entry.get)(config);
    match entry.kind {
        SettingKind::Toggle => if flag(&value) { "On" } else { "Off" }.into(),
        SettingKind::Choice(choices) => choices
            .iter()
            .find(|(id, _)| *id == value)
            .map_or(value, |(_, label)| label.to_string()),
        SettingKind::Range { .. } => value,
    }
}

/// Move the value one step: toggle it, go to the next (or previous)
/// choice, wrapping round, or add (or take) one within the range.
pub fn step(entry: &Entry, config: &mut Config, forward: bool) {
    let value = (entry.get)(config);
    let next = match entry.kind {
        SettingKind::Toggle => (!flag(&value)).to_string(),
        SettingKind::Choice(choices) => {
            let i = choices.iter().position(|(id, _)| *id == value).unwrap_or(0);
            let n = choices.len();
            let j = if forward {
                (i + 1) % n
            } else {
                (i + n - 1) % n
            };
            choices[j].0.to_string()
        }
        SettingKind::Range { min, max } => {
            let v = value.parse::<i64>().unwrap_or(min);
            (if forward { v + 1 } else { v - 1 })
                .clamp(min, max)
                .to_string()
        }
    };
    (entry.set)(config, &next);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn find(page: Page, key: &str) -> &'static Entry {
        entries(page, true)
            .into_iter()
            .find(|e| e.key == key)
            .unwrap()
    }

    #[test]
    fn choices_cycle_both_ways_and_toggles_flip() {
        let mut c = Config::default();
        let scaling = find(Page::Video, "scaling");
        assert_eq!(shown(scaling, &c), "Integer");
        step(scaling, &mut c, true);
        assert_eq!(c.video.scaling, Scaling::Fit);
        step(scaling, &mut c, false);
        step(scaling, &mut c, false);
        assert_eq!(shown(scaling, &c), "Stretch", "wraps round");

        let fps = find(Page::Video, "show_fps");
        assert_eq!(shown(fps, &c), "Off");
        step(fps, &mut c, false);
        assert!(c.general.show_fps);
    }

    #[test]
    fn window_entries_only_on_desktop() {
        let keys = |desktop| -> Vec<&str> {
            entries(Page::Video, desktop)
                .iter()
                .map(|e| e.key)
                .collect()
        };
        assert!(keys(true).contains(&"fullscreen"));
        assert!(!keys(false).contains(&"fullscreen"));
        assert!(keys(false).contains(&"scaling"));
    }

    #[test]
    fn every_value_read_is_one_its_kind_allows() {
        let c = Config::default();
        for page in Page::ALL {
            for e in entries(page, true) {
                let def = tessera_core::SettingDef {
                    key: e.key,
                    label: e.label,
                    description: e.help,
                    kind: e.kind,
                    default: "",
                };
                def.validate(&(e.get)(&c)).unwrap();
            }
        }
    }
}
