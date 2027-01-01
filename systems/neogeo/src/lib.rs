//! SNK's Neo Geo, in the arcade and at home, with the Neo Geo CD.
//!
//! The arcade board runs so far, without its sprites and its sound. The
//! rest follows `docs/systems/neogeo/plan.md`.

#![allow(clippy::precedence)]

mod bios;
mod board;
mod cart;
mod console;
mod rtc;
mod video;
mod ym2610;

pub use bios::Bios;
pub use cart::LoadError;
pub use console::NeoGeo;

use tessera_core::{BiosFile, Button, SystemInfo};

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

pub const BIOS: &[BiosFile] = &[BiosFile {
    file_name: "neogeo.zip",
    alt_names: &[],
    description: "Arcade BIOS, as MAME has it, with the Universe BIOS if you have it",
    size: 0,
    required: true,
}];

pub const CD_BIOS: &[BiosFile] = &[
    BiosFile {
        file_name: "neocdz.zip",
        alt_names: &[],
        description: "Neo Geo CDZ BIOS, as MAME has it",
        size: 0,
        required: true,
    },
    BiosFile {
        file_name: "neocd.zip",
        alt_names: &[],
        description: "Neo Geo CD BIOS, as MAME has it",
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
