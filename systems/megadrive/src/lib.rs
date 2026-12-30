//! The Sega Genesis, the Mega Drive everywhere but North America.
//!
//! [`Genesis`] is the console: the processors are `tessera-cpu`'s, and the
//! video chip, both sound chips, the ports and the cartridges are here.
//! The plan is in `docs/systems/megadrive/plan.md`.

mod boards;
mod bus;
mod cart;
mod cd;
mod cheats;
mod console;
mod header;
mod i2c;
mod io;
pub mod retroarch;
mod s32x;
mod segacd;
mod sound;
mod svp;
pub mod vdp;
pub mod ym2612;

pub use console::{Controllers, Genesis, LoadError, Region};
pub use segacd::SegaCd;
pub use boards::{EEPROMS, Eeprom, Line, eeprom_of};
pub use header::{Header, Ram, Regions, SMD_HEADER, is_32x, is_cartridge, is_smd, plain};

use tessera_core::{BiosFile, Button, SettingDef, SettingKind, SystemInfo};

/// The crystal in a 60 Hz console, which every chip's clock is cut from.
pub const MASTER_CLOCK: f64 = 53_693_175.0;
/// The crystal in a 50 Hz console.
pub const MASTER_CLOCK_PAL: f64 = 53_203_424.0;
/// Master clocks in one line of the picture, at either rate.
pub const CLOCKS_PER_LINE: f64 = 3420.0;

/// Pictures a second at 60 Hz: 262 lines.
pub const FRAME_RATE: f64 = MASTER_CLOCK / (CLOCKS_PER_LINE * 262.0);
/// Pictures a second at 50 Hz: 313 lines.
pub const FRAME_RATE_PAL: f64 = MASTER_CLOCK_PAL / (CLOCKS_PER_LINE * 313.0);

/// The FM chip's own rate, which the sound leaves at: its clock (the
/// master clock over 7) over 144.
const AUDIO_RATE: u32 = 53_267;
/// The same in a 50 Hz console, whose clock is a little slower.
const AUDIO_RATE_PAL: u32 = 52_781;

/// The six-button pad, placed as its buttons sit under a hand on a pad
/// with four in a diamond and two on its shoulders: A, B and C are the
/// row the thumb rests on, and X, Y and Z the row above.
const BUTTONS: &[(Button, &str)] = &[
    (Button::Up, "Up"),
    (Button::Down, "Down"),
    (Button::Left, "Left"),
    (Button::Right, "Right"),
    (Button::West, "A"),
    (Button::South, "B"),
    (Button::East, "C"),
    (Button::L1, "X"),
    (Button::North, "Y"),
    (Button::R1, "Z"),
    (Button::Select, "Mode"),
    (Button::Start, "Start"),
];

pub const INFO: SystemInfo = SystemInfo {
    id: "megadrive",
    name: "Genesis / Mega Drive",
    frame_rate: FRAME_RATE,
    audio_sample_rate: AUDIO_RATE,
    // 320 pixels across a 4:3 screen 224 lines high.
    pixel_aspect: 14.0 / 15.0,
    buttons: BUTTONS,
    players: 2,
};

/// The Sega CD: the same console, with a disc drive under or beside it.
pub const SEGA_CD_INFO: SystemInfo = SystemInfo { id: "segacd", name: "Sega CD / Mega-CD", ..INFO };

/// The 32X: the same console, with two more processors in the slot under
/// the cartridge.
pub const SEGA_32X_INFO: SystemInfo = SystemInfo { id: "sega32x", name: "32X", ..INFO };

/// How long the boot ROM is.
pub const BOOT_ROM_SIZE: usize = 0x800;

/// The file of the ROM *Sonic & Knuckles* puts over the end of *Sonic the
/// Hedgehog 2*.
const PATCH_FILE: &str = "sk2chip.bin";

/// The boot ROM later consoles had, which shows who licensed the game
/// before starting it, and the second ROM in one cartridge. Games start
/// without either, as on the first consoles.
pub const BIOS: &[BiosFile] = &[BiosFile {
    file_name: "bios_MD.bin",
    alt_names: &["tmss.md", "tmss.bin", "GEN_boot.md"],
    description: "Boot ROM (the license screen of later consoles)",
    size: BOOT_ROM_SIZE,
    required: false,
}, BiosFile {
    file_name: PATCH_FILE,
    alt_names: &[],
    description: "Sonic & Knuckles' second ROM (Knuckles in Sonic the Hedgehog 2)",
    size: cart::PATCH_SIZE,
    required: false,
}];

/// The Sega CD's BIOS, one for each region, which shows the opening screen
/// and drives the disc for every game. A game starts only with its own
/// region's, and none without; no one of them is needed by every game.
pub const SEGA_CD_BIOS: &[BiosFile] = &[
    BiosFile {
        file_name: "bios_CD_U.bin",
        alt_names: &["us_scd1_9210.bin", "us_scd2_9306.bin", "us_scd2_9303.bin"],
        description: "Sega CD BIOS (USA)",
        size: SEGA_CD_BIOS_SIZE,
        required: false,
    },
    BiosFile {
        file_name: "bios_CD_E.bin",
        alt_names: &["eu_mcd1_9210.bin", "eu_mcd2_9303.bin", "eu_mcd2_9306.bin"],
        description: "Mega-CD BIOS (Europe)",
        size: SEGA_CD_BIOS_SIZE,
        required: false,
    },
    BiosFile {
        file_name: "bios_CD_J.bin",
        alt_names: &["jp_mcd1_9112.bin", "jp_mcd1_9111.bin", "jp_mcd2_921222.bin"],
        description: "Mega-CD BIOS (Japan)",
        size: SEGA_CD_BIOS_SIZE,
        required: false,
    },
];

/// What a cartridge that comes with a disc can use: the console's own, and
/// the Sega CD's.
pub(crate) const BIOS_WITH_CD: &[BiosFile] = &[BIOS[0], BIOS[1], SEGA_CD_BIOS[0], SEGA_CD_BIOS[1], SEGA_CD_BIOS[2]];

/// The 32X's boot ROMs, one for each of its game's three processors, which
/// check the cartridge and start the two SH-2s. A game starts without them,
/// and is started by them if all three are there.
pub const SEGA_32X_BIOS: &[BiosFile] = &[
    BiosFile { file_name: "32X_G_BIOS.BIN", alt_names: &[], description: "32X boot ROM (68000)", size: 0x100, required: false },
    BiosFile { file_name: "32X_M_BIOS.BIN", alt_names: &[], description: "32X boot ROM (master SH-2)", size: 0x800, required: false },
    BiosFile { file_name: "32X_S_BIOS.BIN", alt_names: &[], description: "32X boot ROM (slave SH-2)", size: 0x400, required: false },
];

/// How long a Sega CD's BIOS is.
const SEGA_CD_BIOS_SIZE: usize = 0x2_0000;

/// The Sega CD's: the console's, but for the boot ROM, which a console
/// with the drive never starts from; and what goes in the slot.
pub const SEGA_CD_SETTINGS: &[SettingDef] = &[
    SettingDef {
        key: "region",
        label: "Region",
        description: "The console the game runs on. Auto goes by the disc, which starts only on a console of its own region. Each region has its own BIOS file, and the game needs that one. A European console runs at 50 frames a second and the others at 60.",
        kind: SettingKind::Choice(&[("auto", "Auto"), ("americas", "Sega CD (Americas)"), ("japan", "Mega-CD (Japan)"), ("europe", "Mega-CD (Europe)")]),
        default: "auto",
    },
    SETTINGS[1],
    SETTINGS[2],
    SettingDef {
        key: "memory_cart",
        label: "Memory cartridge",
        description: "The Backup RAM Cart in the console's slot: sixteen times the room for saves the console has itself, which holds only a few games'. Games and the BIOS offer it where there is one. Each game has its own here, kept with its save.",
        kind: SettingKind::Toggle,
        default: "true",
    },
];

/// The 32X's: the console's, but for its boot ROM, whose place the 32X's
/// own takes, and how its processors are run.
pub const SEGA_32X_SETTINGS: &[SettingDef] = &[
    SettingDef {
        kind: SettingKind::Choice(&[("auto", "Auto"), ("americas", "Genesis 32X (Americas)"), ("japan", "Super 32X (Japan)"), ("europe", "Mega Drive 32X (Europe)")]),
        ..SETTINGS[0]
    },
    SETTINGS[1],
    SETTINGS[2],
    SettingDef {
        key: "recompiler",
        label: "Recompiler",
        description: "Run the code for the 32X's two processors compiled for this device's: faster, with the same results. Off runs it an instruction at a time, which is slower.",
        kind: SettingKind::Toggle,
        default: "true",
    },
];

pub const SETTINGS: &[SettingDef] = &[
    SettingDef {
        key: "region",
        label: "Region",
        description: "The console the game runs on. Auto goes by the game's header. A European console runs at 50 frames a second and the others at 60: a game made for one runs at the wrong speed on the other. Some games refuse to start on another region's console, or change language with it. Most look only as they start: reset the game after a change.",
        kind: SettingKind::Choice(&[("auto", "Auto"), ("americas", "Genesis (Americas)"), ("japan", "Mega Drive (Japan)"), ("europe", "Mega Drive (Europe)")]),
        default: "auto",
    },
    SettingDef {
        key: "controllers",
        label: "Controllers",
        description: "What's plugged in. Most games look only as they start, so reset one already running. Auto is two six-button pads, or three-button pads for the few games the later pad confuses. The Sega tap gives five players, and the 4 Way Play, for Electronic Arts' games, four. The mouse moves as far as whatever points at the picture does: a mouse, which is the game's until you pause, a finger, or the right stick; B is its left button, as a click or a tap is, and C its right. The Menacer and the Justifier are light guns, aimed the same way: a click, a tap or A fires.",
        kind: SettingKind::Choice(&[
            ("auto", "Auto"),
            ("six", "Two six-button pads"),
            ("three", "Two three-button pads"),
            ("tap", "Sega tap, five players"),
            ("four_way", "4 Way Play, four players"),
            ("mouse", "Mouse"),
            ("menacer", "Menacer"),
            ("justifier", "Justifier"),
        ]),
        default: "auto",
    },
    SettingDef {
        key: "sound",
        label: "Sound",
        description: "Which console's sound. The first has the YM2612, whose quiet notes are a little rough, and a filter that softens everything: most games were made on it. Later ones have the cleaner YM3438 and sound brighter.",
        kind: SettingKind::Choice(&[("first", "First console (YM2612)"), ("later", "Later console (YM3438)")]),
        default: "first",
    },
    SettingDef {
        key: "boot_rom",
        label: "Start with the boot ROM",
        description: "Show the license screen later consoles started with. It needs their boot ROM (bios_MD.bin) in the firmware folder, and stops a game without Sega's name in its header, as they did.",
        kind: SettingKind::Toggle,
        default: "false",
    },
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_frame_rates_are_the_consoles() {
        assert!((FRAME_RATE - 59.9228).abs() < 0.0001, "{FRAME_RATE}");
        assert!(
            (FRAME_RATE_PAL - 49.7015).abs() < 0.0001,
            "{FRAME_RATE_PAL}"
        );
        // The FM chip's rate is the master clock over 7 and over 144.
        assert_eq!((MASTER_CLOCK / 7.0 / 144.0).round() as u32, AUDIO_RATE);
        assert_eq!((MASTER_CLOCK_PAL / 7.0 / 144.0).round() as u32, AUDIO_RATE_PAL);
    }

    #[test]
    fn every_button_is_placed_once() {
        for (i, (button, label)) in BUTTONS.iter().enumerate() {
            assert!(
                BUTTONS[..i].iter().all(|(b, l)| b != button && l != label),
                "{label}"
            );
        }
    }
}
