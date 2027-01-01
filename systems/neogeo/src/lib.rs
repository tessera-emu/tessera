//! SNK's Neo Geo, in the arcade and at home, with the Neo Geo CD.
//!
//! The arcade board, the home console and the CD run. What's left is in
//! `docs/systems/neogeo/plan.md`.

#![allow(clippy::precedence)]

mod bios;
mod board;
mod cart;
mod cd;
mod console;
mod controls;
mod fm;
mod guard;
mod rtc;
mod samples;
mod scramble;
mod squares;
mod video;
pub mod ym2610;

pub use bios::{Bios, Chips};
pub use cart::{LoadError, put_right};
pub use cd::NeoGeoCd;
pub use console::NeoGeo;

use tessera_core::{BiosFile, Button, SettingDef, SettingKind, SystemInfo};

/// The arcade board's crystal.
pub const CLOCK: f64 = 24_000_000.0;
const TICKS: u32 = CLOCK as u32;
/// Pictures a second: 264 lines of 384 dots, each four of the crystal's ticks.
pub const FRAME_RATE: f64 = CLOCK / (4.0 * 384.0 * 264.0);

/// The CD's pad, whose four buttons are in a diamond. The arcade's and the
/// joystick's are in a row, in the same order.
const fn buttons(select: &'static str) -> [(Button, &'static str); 10] {
    [
        (Button::Up, "Up"),
        (Button::Down, "Down"),
        (Button::Left, "Left"),
        (Button::Right, "Right"),
        (Button::South, "A"),
        (Button::East, "B"),
        (Button::West, "C"),
        (Button::North, "D"),
        (Button::Select, select),
        (Button::Start, "Start"),
    ]
}

pub const INFO: SystemInfo = SystemInfo {
    id: "neogeo",
    name: "Neo Geo",
    frame_rate: FRAME_RATE,
    // The sound chip's: a sample each 144 ticks of its 8 MHz.
    audio_sample_rate: 55_556,
    // A dot lasts a 6 MHz tick, where a square one would take one of 6.136.
    pixel_aspect: 45.0 / 44.0,
    buttons: &buttons("Coin"),
    players: 2,
};

pub const CD_INFO: SystemInfo = SystemInfo {
    id: "neogeocd",
    name: "Neo Geo CD",
    buttons: &buttons("Select"),
    ..INFO
};

pub const SETTINGS: &[SettingDef] = &[
    SettingDef {
        key: "console",
        label: "Console",
        description: "The arcade board takes coins. At home, games have options and a number of credits instead. The home console needs aes.zip or the Universe BIOS. The game starts again when it changes.",
        kind: SettingKind::Choice(&[("arcade", "Arcade"), ("home", "Home")]),
        default: "arcade",
    },
    SettingDef {
        key: "region",
        label: "Region",
        description: "Sets the language and, in some games, what is shown. Each is a BIOS in neogeo.zip, and if yours isn't there, another is used. The Universe BIOS has a menu for all of them. The game starts again when it changes.",
        kind: SettingKind::Choice(&[
            ("europe", "Europe"),
            ("america", "America"),
            ("japan", "Japan"),
            ("universe", "Universe BIOS"),
        ]),
        default: "europe",
    },
    SettingDef {
        key: "controllers",
        label: "Controllers",
        description: "What the players hold. Auto is pads, but for The Irritating Maze and Pop 'n Bounce, which turn with whatever points at the picture, a stick or the arrows. Kizuna Encounter takes four pads, in the arcade. The mahjong panel is a keyboard with a key for each tile; those games take a pad too. Changing it starts the game over.",
        kind: SettingKind::Choice(&[
            ("auto", "Auto"),
            ("pads", "Two pads"),
            ("four", "Four pads"),
            ("mahjong", "Mahjong panel"),
            ("ball", "Trackball"),
            ("dial", "Dials"),
        ]),
        default: "auto",
    },
    SettingDef {
        key: "hide-edges",
        label: "Hide the edges",
        description: "Leaves out the outer 8 columns on each side, which a TV hid and many games leave black.",
        kind: SettingKind::Toggle,
        default: "false",
    },
    SettingDef {
        key: "free-play",
        label: "Free play",
        description: "In the arcade, Start is enough, with no coin.",
        kind: SettingKind::Toggle,
        default: "false",
    },
    SettingDef {
        key: "operator",
        label: "Operator's menu",
        description: "In the arcade, starts with the menu for whoever owns the machine: the game's difficulty, its lives and what a coin buys. Turn it off again to play.",
        kind: SettingKind::Toggle,
        default: "false",
    },
];

pub const CD_SETTINGS: &[SettingDef] = &[
    SettingDef {
        key: "console",
        label: "Console",
        description: "The CDZ reads discs twice as fast as the first two. Each has its own BIOS, in neocdz.zip or neocd.zip, and if yours isn't there, another is used. The Universe BIOS runs on a CDZ and has menus for cheats and the region. The game starts again when it changes.",
        kind: SettingKind::Choice(&[
            ("cdz", "CDZ"),
            ("top", "Top loader"),
            ("front", "Front loader"),
            ("universe", "Universe BIOS"),
        ]),
        default: "cdz",
    },
    SettingDef {
        key: "region",
        label: "Region",
        description: "Sets the language and, in some games, what is shown. The game starts again when it changes.",
        kind: SettingKind::Choice(&[
            ("europe", "Europe"),
            ("america", "America"),
            ("japan", "Japan"),
        ]),
        default: "europe",
    },
    SettingDef {
        key: "fast-loading",
        label: "Faster loading",
        description: "While a game reads from the disc, the console runs as fast as eight times. Animations on a loading screen go by as fast.",
        kind: SettingKind::Toggle,
        default: "false",
    },
    SettingDef {
        key: "hide-edges",
        label: "Hide the edges",
        description: "Leaves out the outer 8 columns on each side, which a TV hid and many games leave black.",
        kind: SettingKind::Toggle,
        default: "false",
    },
];

pub const BIOS: &[BiosFile] = &[
    BiosFile {
        file_name: "neogeo.zip",
        alt_names: &[],
        description: "Arcade BIOS, as MAME has it, with the Universe BIOS if you have it",
        size: 0,
        required: true,
    },
    BiosFile {
        file_name: "aes.zip",
        alt_names: &[],
        description: "Home console BIOS, as MAME has it, for the Console setting's Home",
        size: 0,
        required: false,
    },
];

pub const CD_BIOS: &[BiosFile] = &[
    BiosFile {
        file_name: "neocdz.zip",
        alt_names: &["neocd.bin", "neocd_z.rom", "uni-bioscd.rom"],
        description: "Neo Geo CDZ BIOS, as MAME has it, with the Universe BIOS if you have it",
        size: 0,
        required: true,
    },
    BiosFile {
        file_name: "neocd.zip",
        alt_names: &["top-sp1.bin", "neocd_t.rom", "front-sp1.bin", "neocd_f.rom"],
        description: "The first two consoles' BIOSes, as MAME has them, for the Console setting",
        size: 0,
        required: false,
    },
];

/// How long a `.neo` file's header is.
pub const NEO_HEADER: usize = 0x1000;

/// Whether `data` starts a `.neo` file: a cartridge's chips in one, as
/// TerraOnion's flash cartridge takes them.
pub fn is_neo(data: &[u8]) -> bool {
    data.starts_with(b"NEO\x01")
}
