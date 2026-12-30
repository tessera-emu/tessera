//! The Sega SG-1000, Sega's first console, the SG-1000 II, and the SC-3000,
//! the same machine as a computer.
//!
//! [`Sg1000`] is the console. Its processor is `tessera-cpu`'s Z80 and its
//! sound chip `tessera-chips`' SN76489; the video chip, the cartridges and
//! the ports are here. What it's built from is in
//! `docs/systems/sg-1000/README.md`.

mod cart;
mod console;
mod keyboard;
pub mod vdp;

pub use cart::Board;
pub use console::{LoadError, Sg1000};

use tessera_core::{Button, SettingDef, SettingKind, SystemInfo};

/// The processor's and the sound chip's clock, a third of the video
/// chip's crystal. The consoles sold where TVs run at 50 Hz have the same.
pub const CLOCK: f64 = 10_738_635.0 / 3.0;
/// Its ticks in one line of the picture: 342 dots, three to two ticks.
pub const CLOCKS_PER_LINE: u32 = 228;

/// Pictures a second at 60 Hz: 262 lines.
pub const FRAME_RATE: f64 = CLOCK / (CLOCKS_PER_LINE as f64 * 262.0);
/// Pictures a second at 50 Hz: 313 lines.
pub const FRAME_RATE_PAL: f64 = CLOCK / (CLOCKS_PER_LINE as f64 * 313.0);

/// The sound chip steps every 16 clocks, and a sample is four steps.
const AUDIO_RATE: u32 = 55_930;

const BUTTONS: &[(Button, &str)] = &[
    (Button::Up, "Up"),
    (Button::Down, "Down"),
    (Button::Left, "Left"),
    (Button::Right, "Right"),
    (Button::South, "1"),
    (Button::East, "2"),
    // On the console, not the controller.
    (Button::Start, "Pause"),
];

pub const INFO: SystemInfo = SystemInfo {
    id: "sg-1000",
    name: "SG-1000",
    frame_rate: FRAME_RATE,
    audio_sample_rate: AUDIO_RATE,
    // The dots of the NES's and the Super Nintendo's pictures.
    pixel_aspect: 8.0 / 7.0,
    buttons: BUTTONS,
    players: 2,
};

/// A 50 Hz TV's square pixels go by at 7.375 MHz, and these at half the
/// crystal's rate.
const PIXEL_ASPECT_PAL: f32 = 7.375 / 5.369_317_5;

pub const SETTINGS: &[SettingDef] = &[
    SettingDef {
        key: "tv",
        label: "TV",
        description: "The TV the console was sold for. Japan's and Taiwan's run at 60 pictures a second, and games were made for those. Australia's, New Zealand's and Europe's run at 50, and games play a sixth slower on them.",
        kind: SettingKind::Choice(&[("60", "60 Hz"), ("50", "50 Hz")]),
        default: "60",
    },
    SettingDef {
        key: "ram",
        label: "Memory in the cartridge",
        description: "A few games need more memory than the console's 1 KB, from their cartridge or an adapter. Auto knows the ones that were sold. Choose for a homebrew game that asks for one. The game starts again.",
        kind: SettingKind::Choice(&[
            ("auto", "Auto"),
            ("none", "None"),
            ("type_a", "Adapter A (8 KB at $2000)"),
            ("type_b", "Adapter B (8 KB at $C000)"),
            ("castle", "Cartridge (8 KB at $8000)"),
        ]),
        default: "auto",
    },
    SettingDef {
        key: "keyboard",
        label: "SC-3000 keyboard",
        description: "Run the game on an SC-3000, the same console with a keyboard. Auto does for the programs made for it (.sc files). The game starts again.",
        kind: SettingKind::Choice(&[("auto", "Auto"), ("on", "On"), ("off", "Off")]),
        default: "auto",
    },
];
