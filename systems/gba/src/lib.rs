//! The Game Boy Advance.
//!
//! So far, what the app knows before the core exists: the buttons, the BIOS
//! file, the frame rate, and a game's header. The plan for the rest is
//! `docs/systems/gba/plan.md`.

use tessera_core::{BiosFile, Button, SettingDef, SystemInfo};

mod header;
pub use header::Header;

/// The handheld's clock, 2^24 Hz, over the 280,896 cycles of a frame: 228
/// lines of 1,232.
pub const FRAME_RATE: f64 = 16_777_216.0 / 280_896.0;

const BUTTONS: &[(Button, &str)] = &[
    (Button::Up, "Up"),
    (Button::Down, "Down"),
    (Button::Left, "Left"),
    (Button::Right, "Right"),
    (Button::East, "A"),
    (Button::South, "B"),
    (Button::L1, "L"),
    (Button::R1, "R"),
    (Button::Select, "Select"),
    (Button::Start, "Start"),
];

pub const INFO: SystemInfo = SystemInfo {
    id: "gba",
    name: "Nintendo Game Boy Advance",
    frame_rate: FRAME_RATE,
    // What the sound's bias register asks for until a game changes it.
    audio_sample_rate: 32_768,
    pixel_aspect: 1.0,
    buttons: BUTTONS,
    players: 1,
};

/// The BIOS is 16 KiB.
pub const BIOS_SIZE: usize = 0x4000;

/// The handheld's own BIOS. Games will start without it, on a free one.
pub const BIOS: &[BiosFile] = &[BiosFile {
    file_name: "gba_bios.bin",
    alt_names: &[
        "gba_bios.rom",
        "gba.bin",
        "gba.rom",
        "agb_bios.bin",
        "bios_gba.bin",
    ],
    description: "Game Boy Advance BIOS",
    size: BIOS_SIZE,
    required: false,
}];

pub const SETTINGS: &[SettingDef] = &[];
