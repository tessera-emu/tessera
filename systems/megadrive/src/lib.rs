//! The Sega Genesis, the Mega Drive everywhere but North America.
//!
//! So far this is what the app needs to know before there is a core: the
//! console's buttons, its boot ROM by name and size, both frame rates, and
//! a cartridge's header ([`Header`]). The plan is in
//! `docs/systems/megadrive/plan.md`.

mod boards;
mod bus;
mod console;
mod header;
mod io;
mod psg;
mod sound;
pub mod vdp;
pub mod ym2612;

pub use console::{Genesis, LoadError, Region};
pub use io::Device;
pub use boards::{EEPROMS, Eeprom, Line, eeprom_of};
pub use header::{Header, Ram, Regions, SMD_HEADER, is_cartridge, is_smd, plain};

use tessera_core::{BiosFile, Button, SettingDef, SystemInfo};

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

/// How long the boot ROM is.
pub const BOOT_ROM_SIZE: usize = 0x800;

/// The boot ROM later consoles had, which shows who licensed the game
/// before starting it. Games start without it, as on the first consoles.
pub const BIOS: &[BiosFile] = &[BiosFile {
    file_name: "bios_MD.bin",
    alt_names: &["tmss.md", "tmss.bin", "GEN_boot.md"],
    description: "Boot ROM (the license screen of later consoles)",
    size: BOOT_ROM_SIZE,
    required: false,
}];

/// The console's options: none until there is a core for them to change.
pub const SETTINGS: &[SettingDef] = &[];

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
