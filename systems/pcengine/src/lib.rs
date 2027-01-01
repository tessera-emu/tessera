//! NEC's PC Engine, the TurboGrafx-16 in North America, with the
//! SuperGrafx and the CD add-on.
//!
//! [`PcEngine`] is the console. Its processor is `tessera-cpu`'s HuC6280;
//! the picture chips, the color chip, the sound and the cards are here. The CD
//! follows `docs/systems/pcengine/plan.md`.

mod base;
mod card;
mod cd;
mod console;
mod dots;
mod pads;
mod psg;
pub mod retroarch;
mod state;
mod vdc;
mod video;

pub use console::{LoadError, PcEngine};

use tessera_core::{BiosFile, Button, SettingDef, SettingKind, SystemInfo};

/// The console's crystal, six times the color burst.
pub const CLOCK: f64 = 315_000_000.0 / 88.0 * 6.0;
/// Its ticks in one line of the picture.
pub const CLOCKS_PER_LINE: u32 = 1365;
/// Pictures a second, with the 263 lines most games ask for.
pub const FRAME_RATE: f64 = CLOCK / (CLOCKS_PER_LINE as f64 * 263.0);

/// The six-button pad's, and the mouse's.
const ALL_BUTTONS: &[(Button, &str)] = &[
    (Button::Up, "Up"),
    (Button::Down, "Down"),
    (Button::Left, "Left"),
    (Button::Right, "Right"),
    (Button::East, "I"),
    (Button::South, "II"),
    (Button::Select, "Select"),
    (Button::Start, "Run"),
    (Button::West, "III"),
    (Button::L1, "IV"),
    (Button::North, "V"),
    (Button::R1, "VI"),
];
/// Those of the pad most games know.
const BUTTONS: &[(Button, &str)] = ALL_BUTTONS.split_at(8).0;
const THREE_BUTTONS: &[(Button, &str)] = ALL_BUTTONS.split_at(9).0;

pub const INFO: SystemInfo = SystemInfo {
    id: "pcengine",
    name: "TurboGrafx-16",
    frame_rate: FRAME_RATE,
    audio_sample_rate: psg::RATE,
    // At the narrowest of its three pictures, whose dots are the NES's.
    pixel_aspect: 8.0 / 7.0,
    buttons: ALL_BUTTONS,
    players: 5,
};

pub const CD_INFO: SystemInfo = SystemInfo {
    id: "pcenginecd",
    name: "TurboGrafx-CD",
    ..INFO
};

pub const SETTINGS: &[SettingDef] = &[
    SettingDef {
        key: "console",
        label: "Console",
        description: "Auto is a SuperGrafx for the few games made for it, and a TurboGrafx-16 for the rest. The game starts again when it changes.",
        kind: SettingKind::Choice(&[
            ("auto", "Auto"),
            ("turbografx", "TurboGrafx-16"),
            ("supergrafx", "SuperGrafx"),
        ]),
        default: "auto",
    },
    SettingDef {
        key: "controllers",
        label: "Controllers",
        description: "What the players hold. Auto knows the games for more than two buttons: Street Fighter II' takes the pad with six, and some shooters the one whose third button is another Select or Run. With another game, six buttons can read as directions held. The mouse is for the few games that know it: it moves as far as whatever points at the picture does, and I or a click is its left button.",
        kind: SettingKind::Choice(&[
            ("auto", "Auto"),
            ("two", "Two buttons"),
            ("select", "Three buttons (III is Select)"),
            ("run", "Three buttons (III is Run)"),
            ("six", "Six buttons"),
            ("mouse", "Mouse"),
        ]),
        default: "auto",
    },
];

/// A disc's: no game of them is for the SuperGrafx.
pub const CD_SETTINGS: &[SettingDef] = SETTINGS.split_at(1).1;

/// The cards the CD add-on starts from, which hold its program. None runs
/// every game, but the newest comes close.
pub const CD_BIOS: &[BiosFile] = &[
    BiosFile {
        file_name: "syscard3.pce",
        alt_names: &["syscard3u.pce", "syscard3j.pce"],
        description: "System Card 3.0, for nearly every CD game",
        size: 0,
        required: true,
    },
    BiosFile {
        file_name: "syscard2.pce",
        alt_names: &["syscard21.pce", "syscard2u.pce"],
        description: "System Card 2, for the few CD games that go wrong with 3.0",
        size: 0,
        required: false,
    },
    BiosFile {
        file_name: "syscard1.pce",
        alt_names: &[],
        description: "System Card 1.0, for the first CD games",
        size: 0,
        required: false,
    },
    BiosFile {
        file_name: "gexpress.pce",
        alt_names: &["gecard.pce"],
        description: "Games Express card, for that company's CD games only",
        size: 0,
        required: false,
    },
];

/// The length of a copier's header.
const COPIER_HEADER: usize = 512;
/// A bank: what one page register reaches. A card is a whole number of them.
const BANK: usize = 0x2000;

/// A card's own bytes: without the header a copier wrote, and without the
/// few bytes some copies have past the end. A header is known by its length,
/// or by being blank past its first bytes where the copy is a little short
/// or long.
pub fn card(data: &[u8]) -> &[u8] {
    let blank = data
        .get(16..COPIER_HEADER)
        .is_some_and(|h| h.iter().all(|b| *b == 0));
    let card = if data.len() % BANK == COPIER_HEADER || blank {
        &data[COPIER_HEADER..]
    } else {
        data
    };
    let past = card.len() % BANK;
    if card.len() > BANK && past < COPIER_HEADER {
        &card[..card.len() - past]
    } else {
        card
    }
}

/// The SuperGrafx's own games by CRC-32, bad copies included: nothing on a
/// card says so, and most are called `.pce`. *Darius Plus*, which only
/// plays better there, isn't one. From Geargrafx's list (GPL-3.0-or-later,
/// Ignacio Sanchez).
const SUPERGRAFX: &[u32] = &[
    // 1941: Counter Attack
    0x8C45_88E2,
    0xCD85_4B38,
    // Aldynes
    0x4C21_26B0,
    0xFF30_DC62,
    0x33A9_2136,
    // Battle Ace
    0x3B13_AF61,
    0x6D97_373E,
    0x130A_2E77,
    // Daimakaimura
    0xB486_A8ED,
    0x3334_202A,
    0xB9F7_58E4,
    0xB5BE_E732,
    0x0E81_080A,
    0x7E4D_6CAF,
    0xD672_2C04,
    // Madou Ou Granzort
    0x1F04_1166,
    0x6B0C_982E,
];

/// The two that play on both, and better there: *Darius Plus* and *Darius
/// Alpha*.
pub(crate) const BETTER_ON_SUPERGRAFX: &[u32] = &[0xBEBF_E042, 0xEB24_66F9, 0xB0BA_689F];

/// Whether a card needs a SuperGrafx: by its CRC-32 ([`card`]'s), or by its
/// file's name, which says so in most collections: `.sgx`, or `(SGX)`.
pub fn is_supergrafx(file_name: &str, crc32: u32) -> bool {
    let name = file_name.to_ascii_lowercase();
    name.ends_with(".sgx") || name.contains("(sgx)") || SUPERGRAFX.contains(&crc32)
}

/// Whether `sector`, the second of a disc's first data track, says the disc
/// is a CD game's. The System Card compares these words with its own before
/// it starts one. The title that follows them is no use: on most it's
/// "SAMPLE PROGRAM" or in Japanese.
pub fn is_cd(sector: &[u8]) -> bool {
    sector
        .get(0x20..)
        .is_some_and(|s| s.starts_with(b"PC Engine CD-ROM SYSTEM"))
}

/// Whether `sector`, a disc's seventeenth, says the disc is one of Games
/// Express's. They start from a card of their own, and have none of what the
/// System Card looks for.
pub fn is_games_express(sector: &[u8]) -> bool {
    sector.starts_with(b"\x01CD001\x01\x00HACKER CD ROM SYSTEM")
}

/// The disc's sector [`is_games_express`] reads.
pub const GAMES_EXPRESS_SECTOR: u32 = 16;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_card_is_what_the_copier_copied() {
        let mut header = vec![0; COPIER_HEADER];
        header[0] = 3;
        let whole = vec![2; BANK * 3];
        let copy = |header: &[u8], len: usize| {
            let mut d = header.to_vec();
            d.resize(header.len() + len, 2);
            d
        };
        assert_eq!(card(&whole), whole);
        assert_eq!(card(&copy(&header, BANK * 3)), whole);
        // A header of another kind, known by the length.
        assert_eq!(card(&copy(&[1; COPIER_HEADER], BANK * 3)), whole);
        // A few bytes past the end, and a few short of it.
        assert_eq!(card(&copy(&header, BANK * 3 + 2)), whole);
        assert_eq!(card(&copy(&[], BANK * 3 + 2)), whole);
        assert_eq!(card(&copy(&header, BANK * 3 - 7)), &whole[7..]);
        assert!(card(&[]).is_empty());
        assert!(card(&header).is_empty());
    }

    #[test]
    fn supergrafx_games_are_known_by_name_or_card() {
        assert!(is_supergrafx("Game.sgx", 0));
        assert!(is_supergrafx("Aldynes (SGX).pce", 0));
        assert!(is_supergrafx("Aldynes (Japan).pce", 0x4C21_26B0));
        assert!(!is_supergrafx("Game (Japan).pce", 0));
    }

    #[test]
    fn the_clocks_give_the_pictures_a_second() {
        assert!((FRAME_RATE - 59.826).abs() < 0.001, "{FRAME_RATE}");
    }
}
