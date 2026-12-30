//! Sega's Master System and Mark III, and the Game Gear, which is the same
//! console held in the hands with more colors.
//!
//! [`Console`] is either. Its processor is `tessera-cpu`'s Z80, its sound
//! chips `tessera-chips`' SN76489 and YM2413, and the SG-1000's older
//! picture modes are `tessera-sg1000`'s; the video chip, the cartridges
//! and the ports are here. What it's built from is in
//! `docs/systems/mastersystem/README.md`.

mod cart;
mod cheats;
mod console;
mod ext;
mod games;
mod header;
mod link;
pub mod retroarch;
pub mod vdp;

pub use console::{Console, LoadError, bios_files};
pub use header::Header;
pub use link::Linked;

use tessera_core::{BiosFile, Button, SettingDef, SettingKind, SystemInfo};

/// The processor's and the sound chips' clock.
pub const CLOCK: f64 = 10_738_635.0 / 3.0;
/// The same in a console for a 50 Hz TV.
pub const CLOCK_PAL: f64 = 53_203_424.0 / 15.0;
/// Its ticks in one line of the picture.
pub const CLOCKS_PER_LINE: u32 = 228;

/// Pictures a second at 60 Hz: 262 lines.
pub const FRAME_RATE: f64 = CLOCK / (CLOCKS_PER_LINE as f64 * 262.0);
/// Pictures a second at 50 Hz: 313 lines.
pub const FRAME_RATE_PAL: f64 = CLOCK_PAL / (CLOCKS_PER_LINE as f64 * 313.0);

/// A sample is 72 clocks, which is the FM chip's own.
const AUDIO_RATE: u32 = 49_716;
const AUDIO_RATE_PAL: u32 = 49_262;

/// A 50 Hz TV's square pixels go by at 7.375 MHz, and these at three
/// halves of the clock.
const PIXEL_ASPECT_PAL: f32 = 7.375 / 5.320_342_4;

/// The consoles' own ROMs: they show Sega's logo, look a cartridge over
/// before they start it, and some have a game of their own for when there's
/// none. The last is the Game Gear's.
const BIOS: &[BiosFile] = &[
    BiosFile {
        file_name: "bios_U.sms",
        alt_names: &["[BIOS] Sega Master System (USA, Europe) (v1.3).sms"],
        description: "Master System boot ROM, the Americas",
        size: 0,
        required: false,
    },
    BiosFile {
        file_name: "bios_E.sms",
        alt_names: &["[BIOS] Sega Master System (USA, Europe) (v2.0).sms"],
        description: "Master System boot ROM, Europe",
        size: 0,
        required: false,
    },
    BiosFile {
        file_name: "bios_J.sms",
        alt_names: &["[BIOS] Sega Master System (Japan) (v2.1).sms"],
        description: "Master System boot ROM, Japan",
        size: 0,
        required: false,
    },
    BiosFile {
        file_name: "bios.gg",
        alt_names: &[
            "[BIOS] Sega Game Gear (USA).gg",
            "[BIOS] Sega Game Gear (USA) (Majesco).gg",
        ],
        description: "Game Gear boot ROM (Majesco's later console)",
        size: 0x400,
        required: false,
    },
];

/// Which video chip is in it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Model {
    /// The Mark III's and the first Master System's (315-5124).
    First,
    /// The Master System II's (315-5246), and the Game Gear's.
    Later,
}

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

const GAME_GEAR_BUTTONS: &[(Button, &str)] = &[
    (Button::Up, "Up"),
    (Button::Down, "Down"),
    (Button::Left, "Left"),
    (Button::Right, "Right"),
    (Button::South, "1"),
    (Button::East, "2"),
    (Button::Start, "Start"),
];

pub const INFO: SystemInfo = SystemInfo {
    id: "mastersystem",
    name: "Master System",
    frame_rate: FRAME_RATE,
    audio_sample_rate: AUDIO_RATE,
    // The dots of the SG-1000's picture.
    pixel_aspect: 8.0 / 7.0,
    buttons: BUTTONS,
    players: 2,
};

pub const GAME_GEAR_INFO: SystemInfo = SystemInfo {
    id: "gamegear",
    name: "Game Gear",
    frame_rate: FRAME_RATE,
    audio_sample_rate: AUDIO_RATE,
    // 160 by 144 on a 4:3 screen.
    pixel_aspect: 6.0 / 5.0,
    buttons: GAME_GEAR_BUTTONS,
    players: 1,
};

pub const SETTINGS: &[SettingDef] = &[
    SettingDef {
        key: "region",
        label: "Region",
        description: "The console the game runs on. Auto goes by the game. A European console runs at 50 frames a second and the others at 60: a game made for one runs at the wrong speed on the other. Some games change language or name with it. Most look only as they start: reset the game after a change.",
        kind: SettingKind::Choice(&[
            ("auto", "Auto"),
            ("americas", "Master System (Americas)"),
            ("japan", "Master System (Japan)"),
            ("europe", "Master System (Europe)"),
        ]),
        default: "auto",
    },
    SettingDef {
        key: "controllers",
        label: "Controllers",
        description: "What's in the first port. Auto knows the games made for something other than a pad. The Light Phaser is a light gun and the paddle a dial: aim them with a mouse, a finger or a stick, and fire with a click, a tap or 1. The Sports Pad is a trackball, and rolls as far as whatever points at the picture moves.",
        kind: SettingKind::Choice(&[
            ("auto", "Auto"),
            ("pad", "Control pads"),
            ("phaser", "Light Phaser"),
            ("paddle", "Paddle"),
            ("sports", "Sports Pad"),
        ]),
        default: "auto",
    },
    SettingDef {
        key: "fm",
        label: "FM sound",
        description: "The second sound chip that Japan's console had and its Mark III took as an extra. About ninety games have music for it, many sold elsewhere among them. Auto has it in a Japanese console only. Reset the game after a change.",
        kind: SettingKind::Choice(&[("auto", "Auto"), ("on", "On"), ("off", "Off")]),
        default: "auto",
    },
    SettingDef {
        key: "glasses",
        label: "3-D games",
        description: "Games for the 3-D glasses show each eye its own picture in turn, which flickers without them. One eye shows only the left one's.",
        kind: SettingKind::Choice(&[("one", "One eye"), ("both", "Both in turn")]),
        default: "one",
    },
    SettingDef {
        key: "chip",
        label: "Video chip",
        description: "The Master System II's, which has two taller picture modes, or the first console's, which a few games need. Auto knows the Brazilian ones made for a Mega Drive; the Japanese Ys needs the first console's too.",
        kind: SettingKind::Choice(&[
            ("auto", "Auto"),
            ("later", "Master System II"),
            ("first", "First Master System"),
        ]),
        default: "auto",
    },
    SettingDef {
        key: "boot_rom",
        label: "Start with the boot ROM",
        description: "Show the logo the console started with. It needs that region's boot ROM (bios_U.sms, bios_E.sms or bios_J.sms) in the firmware folder, and stops a game whose header it doesn't like, as the console did. Reset the game after a change.",
        kind: SettingKind::Toggle,
        default: "false",
    },
];

pub const GAME_GEAR_SETTINGS: &[SettingDef] = &[
    SettingDef {
        key: "region",
        label: "Region",
        description: "Which Game Gear the game runs on. Auto goes by the game's header. Some games change language or name with it. Most look only as they start: reset the game after a change.",
        kind: SettingKind::Choice(&[
            ("auto", "Auto"),
            ("americas", "Overseas"),
            ("japan", "Japan"),
        ]),
        default: "auto",
    },
    SettingDef {
        key: "boot_rom",
        label: "Start with the boot ROM",
        description: "Show the license screen Majesco's later Game Gear started with. It needs its boot ROM (bios.gg) in the firmware folder. Reset the game after a change.",
        kind: SettingKind::Toggle,
        default: "false",
    },
];
