//! The settings screen's contents: pages of entries, each a value in the
//! config shown and changed the same way, whatever it is.
//!
//! Entries are described with the [`SettingKind`] systems use for their
//! own settings, so a system's page can be shown the same way later.

use tessera_core::SettingKind;
use tessera_session::{
    Aspect, Config, FpsCounter, LibraryView, Scaling, SearchKeyboard, SystemIcons, ThemeChoice,
};

/// A page of the settings screen.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Page {
    General,
    Video,
    Audio,
}

impl Page {
    pub const ALL: [Page; 3] = [Page::General, Page::Video, Page::Audio];

    pub fn title(self) -> &'static str {
        match self {
            Page::General => "General",
            Page::Video => "Video",
            Page::Audio => "Audio",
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
    /// How far Left and Right move a range, and what its numbers are in.
    pub step: i64,
    pub unit: &'static str,
    /// The value, as `kind` spells it: `"true"`, a choice id, a number.
    pub get: fn(&Config) -> String,
    /// Store a value `kind` allows.
    pub set: fn(&mut Config, &str),
}

const ON_OFF: SettingKind = SettingKind::Toggle;

fn flag(value: &str) -> bool {
    value == "true"
}

/// The heading a setting goes under, on a page that has them.
pub fn group(key: &str) -> &'static str {
    match key {
        "auto_resume" | "touch_speed_buttons" => "Playing",
        "theme" | "skin" | "library_view" | "system_icons" | "sega_names" | "pc_engine" => "Look",
        "search_keyboard" | "check_updates" => "Other",
        _ => "",
    }
}

const GENERAL: &[Entry] = &[
    Entry {
        key: "auto_resume",
        label: "Resume where you left off",
        help: "Save the game's state when you quit, and carry on from it the next time you start the game.",
        kind: ON_OFF,
        desktop_only: false,
        step: 1,
        unit: "",
        get: |c| c.general.auto_resume.to_string(),
        set: |c, v| c.general.auto_resume = flag(v),
    },
    Entry {
        key: "touch_speed_buttons",
        label: "Touch rewind and fast-forward",
        help: "Rewind and fast-forward buttons on the on-screen gamepad.",
        kind: ON_OFF,
        desktop_only: false,
        step: 1,
        unit: "",
        get: |c| c.general.touch_speed_buttons.to_string(),
        set: |c, v| c.general.touch_speed_buttons = flag(v),
    },
    Entry {
        key: "theme",
        label: "Theme",
        help: "Dark or light screens, or whichever the system uses.",
        kind: SettingKind::Choice(&[("dark", "Dark"), ("light", "Light"), ("system", "System")]),
        desktop_only: false,
        step: 1,
        unit: "",
        get: |c| match c.general.theme {
            ThemeChoice::Dark => "dark".into(),
            ThemeChoice::Light => "light".into(),
            ThemeChoice::System => "system".into(),
        },
        set: |c, v| {
            c.general.theme = match v {
                "light" => ThemeChoice::Light,
                "system" => ThemeChoice::System,
                _ => ThemeChoice::Dark,
            }
        },
    },
    Entry {
        key: "skin",
        label: "Skin",
        help: "How Tessera looks. It changes at once; add skins to the skins folder.",
        // Built-in and the skins folder's; see [`choices`].
        kind: SettingKind::Choice(&[]),
        desktop_only: false,
        step: 1,
        unit: "",
        get: |c| c.general.skin.clone().unwrap_or_default(),
        set: |c, v| c.general.skin = (!v.is_empty()).then(|| v.to_string()),
    },
    Entry {
        key: "library_view",
        label: "Library view",
        help: "Show the library as a grid of pictures or as a list.",
        kind: SettingKind::Choice(&[("grid", "Grid"), ("list", "List")]),
        desktop_only: false,
        step: 1,
        unit: "",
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
        key: "system_icons",
        label: "System icons",
        help: "Show each system as its console or as its controller.",
        kind: SettingKind::Choice(&[("consoles", "Consoles"), ("controllers", "Controllers")]),
        desktop_only: false,
        step: 1,
        unit: "",
        get: |c| match c.general.system_icons {
            SystemIcons::Consoles => "consoles".into(),
            SystemIcons::Controllers => "controllers".into(),
        },
        set: |c, v| {
            c.general.system_icons = if v == "controllers" {
                SystemIcons::Controllers
            } else {
                SystemIcons::Consoles
            }
        },
    },
    Entry {
        key: "sega_names",
        label: "Sega consoles",
        help: "Name them as sold in North America (Genesis, Sega CD) or everywhere else (Mega Drive, Mega-CD). The games are the same.",
        kind: SettingKind::Choice(&[("genesis", "Genesis"), ("megadrive", "Mega Drive")]),
        desktop_only: false,
        step: 1,
        unit: "",
        get: |c| if c.general.mega_drive { "megadrive" } else { "genesis" }.into(),
        set: |c, v| c.general.mega_drive = v == "megadrive",
    },
    Entry {
        key: "pc_engine",
        label: "NEC consoles",
        help: "Name and draw them as sold in America (TurboGrafx) or in Japan (PC Engine). The games are the same.",
        kind: SettingKind::Choice(&[("turbografx", "TurboGrafx"), ("pcengine", "PC Engine")]),
        desktop_only: false,
        step: 1,
        unit: "",
        get: |c| if c.general.pc_engine { "pcengine" } else { "turbografx" }.into(),
        set: |c, v| c.general.pc_engine = v == "pcengine",
    },
    Entry {
        key: "search_keyboard",
        label: "Search keyboard",
        help: "What search types with. System is the device's own keyboard; Tessera is on-screen keys you pick with the d-pad. Automatic is the system's on Android after a touch, and Tessera's after a button press or anywhere else.",
        kind: SettingKind::Choice(&[
            ("auto", "Automatic"),
            ("system", "System"),
            ("tessera", "Tessera"),
        ]),
        desktop_only: false,
        step: 1,
        unit: "",
        get: |c| match c.general.search_keyboard {
            SearchKeyboard::Auto => "auto".into(),
            SearchKeyboard::System => "system".into(),
            SearchKeyboard::Tessera => "tessera".into(),
        },
        set: |c, v| {
            c.general.search_keyboard = match v {
                "system" => SearchKeyboard::System,
                "tessera" => SearchKeyboard::Tessera,
                _ => SearchKeyboard::Auto,
            }
        },
    },
    Entry {
        key: "check_updates",
        label: "Check for updates",
        help: "At start, ask GitHub whether a newer Tessera is out, and say so on Home and in About. Nothing is downloaded. Dev builds don't check.",
        kind: ON_OFF,
        desktop_only: false,
        step: 1,
        unit: "",
        get: |c| c.general.check_updates.to_string(),
        set: |c, v| c.general.check_updates = flag(v),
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
        step: 1,
        unit: "",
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
        key: "aspect",
        label: "Aspect ratio",
        help: "For systems whose pixels weren't square, such as the NES. Original is the shape a TV gave them (PAL's are wider), 4:3 makes the whole picture that shape, and Square leaves them narrow.",
        kind: SettingKind::Choice(&[
            ("original", "Original"),
            ("4:3", "4:3"),
            ("square", "Square"),
        ]),
        desktop_only: false,
        step: 1,
        unit: "",
        get: |c| match c.video.aspect {
            Aspect::Original => "original".into(),
            Aspect::FourThree => "4:3".into(),
            Aspect::Square => "square".into(),
        },
        set: |c, v| {
            c.video.aspect = match v {
                "4:3" => Aspect::FourThree,
                "square" => Aspect::Square,
                _ => Aspect::Original,
            }
        },
    },
    Entry {
        key: "fps_counter",
        label: "FPS counter",
        help: "While a game plays: frames per second, or Advanced for its speed, frame time, picture, audio and more (F3, or Select + Y, steps through).",
        kind: SettingKind::Choice(&[("off", "Off"), ("simple", "Simple"), ("advanced", "Advanced")]),
        desktop_only: false,
        step: 1,
        unit: "",
        get: |c| match c.general.fps_counter {
            FpsCounter::Off => "off".into(),
            FpsCounter::Simple => "simple".into(),
            FpsCounter::Advanced => "advanced".into(),
        },
        set: |c, v| {
            c.general.fps_counter = match v {
                "simple" => FpsCounter::Simple,
                "advanced" => FpsCounter::Advanced,
                _ => FpsCounter::Off,
            }
        },
    },
    Entry {
        key: "fullscreen",
        label: "Fullscreen",
        help: "Fill the screen (F11).",
        kind: ON_OFF,
        desktop_only: true,
        step: 1,
        unit: "",
        get: |c| c.window.fullscreen.to_string(),
        set: |c, v| c.window.fullscreen = flag(v),
    },
    Entry {
        key: "borderless",
        label: "Borderless window",
        help: "A window without a title bar or border.",
        kind: ON_OFF,
        desktop_only: true,
        step: 1,
        unit: "",
        get: |c| c.window.borderless.to_string(),
        set: |c, v| c.window.borderless = flag(v),
    },
];

const AUDIO: &[Entry] = &[
    Entry {
        key: "volume",
        label: "Volume",
        help: "How loud games play.",
        kind: SettingKind::Range { min: 0, max: 100 },
        desktop_only: false,
        step: 5,
        unit: "%",
        get: |c| ((c.audio.volume.clamp(0.0, 1.0) * 100.0).round() as i64).to_string(),
        set: |c, v| c.audio.volume = v.parse::<f32>().unwrap_or(100.0) / 100.0,
    },
    Entry {
        key: "latency",
        label: "Latency",
        help: "How much sound is queued ahead. Lower answers sooner; raise it if the sound crackles.",
        kind: SettingKind::Range { min: 16, max: 256 },
        desktop_only: false,
        step: 16,
        unit: " ms",
        get: |c| c.audio.latency_ms.to_string(),
        set: |c, v| c.audio.latency_ms = v.parse().unwrap_or(64),
    },
    Entry {
        key: "audio_device",
        label: "Output",
        help: "Where the sound plays. The system default follows the system as it changes.",
        // The platform's devices; see [`choices`].
        kind: SettingKind::Choice(&[]),
        desktop_only: true,
        step: 1,
        unit: "",
        get: |c| c.audio.device.clone().unwrap_or_default(),
        set: |c, v| c.audio.device = (!v.is_empty()).then(|| v.to_string()),
    },
];

/// What the settings depend on besides the config.
pub struct Context<'a> {
    /// There's a window to size (desktop).
    pub desktop: bool,
    /// The TV layout, where a window's frame means nothing.
    pub tv: bool,
    /// The audio output devices to choose from, if the platform can.
    pub devices: &'a [String],
    /// The skins in the skins folder, by name.
    pub skins: &'a [String],
}

/// The entries on `page`, leaving out those the platform doesn't have.
pub fn entries(page: Page, ctx: &Context) -> Vec<&'static Entry> {
    let all = match page {
        Page::General => GENERAL,
        Page::Video => VIDEO,
        Page::Audio => AUDIO,
    };
    all.iter()
        .filter(|e| ctx.desktop || !e.desktop_only)
        .filter(|e| !(ctx.tv && e.key == "borderless"))
        .filter(|e| e.key != "audio_device" || !ctx.devices.is_empty())
        .collect()
}

/// A choice entry's choices, as (stored id, what the user reads).
pub fn choices(entry: &Entry, ctx: &Context) -> Vec<(String, String)> {
    if entry.key == "skin" {
        // The built-in one, then the skins folder's.
        let mut all = vec![(String::new(), "Default".to_string())];
        all.extend(ctx.skins.iter().map(|s| (s.clone(), s.clone())));
        return all;
    }
    if entry.key == "audio_device" {
        let mut all = vec![(String::new(), "System default".to_string())];
        all.extend(ctx.devices.iter().map(|d| (d.clone(), d.clone())));
        return all;
    }
    match entry.kind {
        SettingKind::Choice(c) => c
            .iter()
            .map(|(id, l)| (id.to_string(), l.to_string()))
            .collect(),
        _ => Vec::new(),
    }
}

/// The entry stored under `key`, on any page.
pub fn by_key(key: &str) -> Option<&'static Entry> {
    GENERAL
        .iter()
        .chain(VIDEO)
        .chain(AUDIO)
        .find(|e| e.key == key)
}

/// The value as the user reads it: "On", "Integer", "64".
pub fn shown(entry: &Entry, config: &Config, ctx: &Context) -> String {
    let value = (entry.get)(config);
    match entry.kind {
        SettingKind::Toggle => if flag(&value) { "On" } else { "Off" }.into(),
        SettingKind::Choice(_) => choices(entry, ctx)
            .into_iter()
            .find(|(id, _)| *id == value)
            .map_or(value, |(_, label)| label),
        SettingKind::Range { .. } => format!("{value}{}", entry.unit),
        SettingKind::Colors(_) => value,
    }
}

/// Move the value one step: toggle it, go to the next (or previous)
/// choice, wrapping round, or add (or take) a step within the range.
pub fn step(entry: &Entry, config: &mut Config, forward: bool, ctx: &Context) {
    let value = (entry.get)(config);
    let next = match entry.kind {
        SettingKind::Toggle => (!flag(&value)).to_string(),
        SettingKind::Choice(_) => {
            let choices = choices(entry, ctx);
            let i = choices.iter().position(|(id, _)| *id == value).unwrap_or(0);
            let n = choices.len();
            let j = if forward {
                (i + 1) % n
            } else {
                (i + n - 1) % n
            };
            choices[j].0.clone()
        }
        SettingKind::Range { min, max } => {
            let v = value.parse::<i64>().unwrap_or(min);
            (if forward {
                v + entry.step
            } else {
                v - entry.step
            })
            .clamp(min, max)
            .to_string()
        }
        SettingKind::Colors(_) => return,
    };
    (entry.set)(config, &next);
}

#[cfg(test)]
mod tests {
    use super::*;

    const DEVICES: &[String] = &[];
    const DESKTOP: Context = Context {
        desktop: true,
        tv: false,
        devices: DEVICES,
        skins: DEVICES,
    };

    fn find(page: Page, key: &str) -> &'static Entry {
        entries(page, &DESKTOP)
            .into_iter()
            .find(|e| e.key == key)
            .unwrap()
    }

    #[test]
    fn choices_cycle_both_ways_and_toggles_flip() {
        let mut c = Config::default();
        let scaling = find(Page::Video, "scaling");
        assert_eq!(shown(scaling, &c, &DESKTOP), "Integer");
        step(scaling, &mut c, true, &DESKTOP);
        assert_eq!(c.video.scaling, Scaling::Fit);
        step(scaling, &mut c, false, &DESKTOP);
        step(scaling, &mut c, false, &DESKTOP);
        assert_eq!(shown(scaling, &c, &DESKTOP), "Stretch", "wraps round");

        let fps = find(Page::Video, "fps_counter");
        assert_eq!(shown(fps, &c, &DESKTOP), "Off");
        step(fps, &mut c, true, &DESKTOP);
        assert_eq!(c.general.fps_counter, FpsCounter::Simple);
        step(fps, &mut c, false, &DESKTOP);
        step(fps, &mut c, false, &DESKTOP);
        assert_eq!(shown(fps, &c, &DESKTOP), "Advanced", "wraps round");

        let aspect = find(Page::Video, "aspect");
        assert_eq!(shown(aspect, &c, &DESKTOP), "Original");
        step(aspect, &mut c, true, &DESKTOP);
        assert_eq!(c.video.aspect, Aspect::FourThree);
        step(aspect, &mut c, true, &DESKTOP);
        assert_eq!(c.video.aspect, Aspect::Square);
    }

    #[test]
    fn ranges_step_and_stop_at_their_ends() {
        let mut c = Config::default();
        let volume = find(Page::Audio, "volume");
        assert_eq!(shown(volume, &c, &DESKTOP), "100%");
        step(volume, &mut c, true, &DESKTOP);
        assert_eq!(shown(volume, &c, &DESKTOP), "100%", "stops at the top");
        step(volume, &mut c, false, &DESKTOP);
        assert!((c.audio.volume - 0.95).abs() < 1e-6);
        let latency = find(Page::Audio, "latency");
        step(latency, &mut c, true, &DESKTOP);
        assert_eq!(shown(latency, &c, &DESKTOP), "80 ms");
    }

    #[test]
    fn skins_are_built_in_then_the_folders() {
        let skins = ["Mosaic".to_string(), "Night".to_string()];
        let ctx = Context {
            desktop: false,
            tv: false,
            devices: DEVICES,
            skins: &skins,
        };
        let mut c = Config::default();
        let skin = find(Page::General, "skin");
        assert_eq!(shown(skin, &c, &ctx), "Default");
        step(skin, &mut c, true, &ctx);
        assert_eq!(c.general.skin.as_deref(), Some("Mosaic"));
        step(skin, &mut c, false, &ctx);
        step(skin, &mut c, false, &ctx);
        assert_eq!(shown(skin, &c, &ctx), "Night", "wraps round");
    }

    #[test]
    fn devices_come_from_the_platform() {
        let none = |desktop| Context {
            desktop,
            tv: false,
            devices: DEVICES,
            skins: DEVICES,
        };
        let has_device = |ctx: &Context| {
            entries(Page::Audio, ctx)
                .iter()
                .any(|e| e.key == "audio_device")
        };
        assert!(!has_device(&none(true)), "no list, no entry");

        let devices = ["Speakers".to_string(), "Headphones".to_string()];
        let ctx = Context {
            desktop: true,
            tv: false,
            devices: &devices,
            skins: DEVICES,
        };
        assert!(has_device(&ctx));
        let mut c = Config::default();
        let device = entries(Page::Audio, &ctx)
            .into_iter()
            .find(|e| e.key == "audio_device")
            .unwrap();
        assert_eq!(shown(device, &c, &ctx), "System default");
        step(device, &mut c, false, &ctx);
        assert_eq!(c.audio.device.as_deref(), Some("Headphones"));
        step(device, &mut c, true, &ctx);
        assert_eq!(c.audio.device, None);
    }

    #[test]
    fn window_entries_only_on_desktop() {
        let keys = |desktop, tv| -> Vec<&str> {
            entries(
                Page::Video,
                &Context {
                    desktop,
                    tv,
                    devices: DEVICES,
                    skins: DEVICES,
                },
            )
            .iter()
            .map(|e| e.key)
            .collect()
        };
        assert!(keys(true, false).contains(&"fullscreen"));
        assert!(keys(true, false).contains(&"borderless"));
        assert!(!keys(false, false).contains(&"fullscreen"));
        assert!(keys(false, false).contains(&"scaling"));
        // A TV window can go fullscreen, but has no frame worth losing.
        assert!(keys(true, true).contains(&"fullscreen"));
        assert!(!keys(true, true).contains(&"borderless"));
    }

    #[test]
    fn every_value_read_is_one_its_kind_allows() {
        let c = Config::default();
        for page in Page::ALL {
            // Choices from the platform (devices, skins) are tested apart.
            for e in entries(page, &DESKTOP)
                .into_iter()
                .filter(|e| e.kind != SettingKind::Choice(&[]))
            {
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
