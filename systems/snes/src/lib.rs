//! The Super Nintendo Entertainment System and the Super Famicom.
//!
//! So far, what the app knows before the core exists: the buttons, the
//! chips' firmware files, the frame rates, and a game's header. The plan
//! for the rest is `docs/systems/snes/plan.md`.

use tessera_core::{BiosFile, Button, SettingDef, SystemInfo};

mod header;
pub use header::{COPIER_HEADER, Chip, Header, Map, checksum};

/// The master clock of a 60 Hz console, over a frame's: 262 lines of 1,364
/// clocks, less the four of the one short line every other frame.
pub const FRAME_RATE: f64 = 21_477_272.727 / (262.0 * 1364.0 - 2.0);

/// A 50 Hz console's: 312 lines, and a slower clock.
pub const FRAME_RATE_PAL: f64 = 21_281_370.0 / (312.0 * 1364.0);

const BUTTONS: &[(Button, &str)] = &[
    (Button::Up, "Up"),
    (Button::Down, "Down"),
    (Button::Left, "Left"),
    (Button::Right, "Right"),
    (Button::East, "A"),
    (Button::South, "B"),
    (Button::North, "X"),
    (Button::West, "Y"),
    (Button::L1, "L"),
    (Button::R1, "R"),
    (Button::Select, "Select"),
    (Button::Start, "Start"),
];

pub const INFO: SystemInfo = SystemInfo {
    id: "snes",
    name: "Super Nintendo",
    frame_rate: FRAME_RATE,
    // The sound chip's own rate.
    audio_sample_rate: 32_000,
    // 256 pixels across a 4:3 screen 224 lines high.
    pixel_aspect: 8.0 / 7.0,
    buttons: BUTTONS,
    players: 2,
};

/// The programs of the chips some cartridges have, which the cartridge's
/// file doesn't hold: a game with one of these chips can't start without
/// its file, and no other game needs any. Each is the chip's program and
/// data in one file, as most collections have them.
pub const BIOS: &[BiosFile] = &[
    chip(
        "dsp1.rom",
        "DSP-1 chip (Super Mario Kart, Pilotwings)",
        0x2000,
    ),
    chip(
        "dsp1b.rom",
        "DSP-1B chip (later copies of the same games)",
        0x2000,
    ),
    chip("dsp2.rom", "DSP-2 chip (Dungeon Master)", 0x2000),
    chip("dsp3.rom", "DSP-3 chip (SD Gundam GX)", 0x2000),
    chip("dsp4.rom", "DSP-4 chip (Top Gear 3000)", 0x2000),
    chip("st010.rom", "ST010 chip (F1 ROC II)", 0xD000),
    chip(
        "st011.rom",
        "ST011 chip (Hayazashi Nidan Morita Shougi)",
        0xD000,
    ),
    chip(
        "st018.rom",
        "ST018 chip (Hayazashi Nidan Morita Shougi 2)",
        0x2_8000,
    ),
    chip(
        "cx4.rom",
        "CX4 chip's table (Mega Man X2, Mega Man X3)",
        0xC00,
    ),
];

const fn chip(file_name: &'static str, description: &'static str, size: usize) -> BiosFile {
    BiosFile {
        file_name,
        alt_names: &[],
        description,
        size,
        required: false,
    }
}

pub const SETTINGS: &[SettingDef] = &[];
