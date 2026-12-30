//! What a cartridge holds that its header can't say.
//!
//! A header has a place for battery memory and none for the small serial
//! memories (EEPROMs) some forty games save to instead, nor for which of
//! the cartridge's lines the chip's two wires are on, which differs by
//! publisher. The console can't ask, so the games are listed.
//!
//! The rows are from BlastEm's `rom.db` (GPL-3.0-or-later, by Michael
//! Pavone), set out here as a table: the game, its chip's size, and the
//! wiring. Codemasters' games drive theirs with the low bits of a byte sent
//! to an even address, which is 8 and 9 here.

use crate::header::{Ram, Width};

/// A place on the 68000's bus: the address of a 16-bit word, and which of
/// its bits, 15 the highest. Bits 8 to 15 are the byte at the address
/// itself, 0 to 7 the byte after.
pub type Line = (u32, u8);

/// A serial memory on two wires (I2C): a clock the game drives, and data
/// either end can.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Eeprom {
    /// The header's product code ([`crate::Header::product`]), or the
    /// ROM's SHA-1 in lower-case hexadecimal for a game with no code.
    pub key: &'static str,
    pub name: &'static str,
    /// How many bytes it holds.
    pub size: usize,
    /// Where the game reads the data wire.
    pub read_data: Line,
    /// Where it drives the data wire.
    pub write_data: Line,
    /// Where it drives the clock.
    pub clock: Line,
}

const fn eeprom(
    key: &'static str,
    name: &'static str,
    size: usize,
    read_data: Line,
    write_data: Line,
    clock: Line,
) -> Eeprom {
    Eeprom {
        key,
        name,
        size,
        read_data,
        write_data,
        clock,
    }
}

/// Every game known to save to one, in the order of their keys.
pub const EEPROMS: &[Eeprom] = &[
    eeprom(
        "00001211",
        "Sports Talk Baseball",
        128,
        (0x200000, 0),
        (0x200000, 0),
        (0x200000, 1),
    ),
    eeprom(
        "00004076",
        "Honoo no Toukyuuji Dodge Danpei",
        128,
        (0x200000, 0),
        (0x200000, 0),
        (0x200000, 1),
    ),
    eeprom(
        "00054503",
        "Game Toshokan",
        128,
        (0x200000, 0),
        (0x200000, 0),
        (0x200000, 1),
    ),
    eeprom(
        "6d3df64ab8bb0b559f216adca62d1cdd74704a26",
        "Micro Machines: Military",
        1024,
        (0x380000, 7),
        (0x300000, 8),
        (0x300000, 9),
    ),
    eeprom(
        "9f47fcc7bb2f5921cb1c3beb06b668ffb292cb08",
        "Micro Machines: Turbo Tournament '96",
        2048,
        (0x380000, 7),
        (0x300000, 8),
        (0x300000, 9),
    ),
    eeprom(
        "G-4060",
        "Wonder Boy in Monster World",
        128,
        (0x200000, 0),
        (0x200000, 0),
        (0x200000, 1),
    ),
    eeprom(
        "G-4524",
        "Ninja Burai Densetsu",
        128,
        (0x200000, 0),
        (0x200000, 0),
        (0x200000, 1),
    ),
    eeprom(
        "G-5538",
        "Greatest Heavyweights of the Ring",
        128,
        (0x200000, 0),
        (0x200000, 0),
        (0x200000, 1),
    ),
    eeprom(
        "MK-1215",
        "Evander 'Real Deal' Holyfield's Boxing",
        128,
        (0x200000, 0),
        (0x200000, 0),
        (0x200000, 1),
    ),
    eeprom(
        "MK-1228",
        "Greatest Heavyweights of the Ring",
        128,
        (0x200000, 0),
        (0x200000, 0),
        (0x200000, 1),
    ),
    eeprom(
        "PR-1993",
        "Greatest Heavyweights of the Ring (Prototype)",
        128,
        (0x200000, 0),
        (0x200000, 0),
        (0x200000, 1),
    ),
    eeprom(
        "T-081276",
        "NFL Quarterback Club",
        256,
        (0x200000, 0),
        (0x200000, 0),
        (0x200000, 8),
    ),
    eeprom(
        "T-081326",
        "NBA Jam",
        256,
        (0x200000, 1),
        (0x200000, 0),
        (0x200000, 1),
    ),
    eeprom(
        "T-081586",
        "NFL Quarterback Club '96",
        2048,
        (0x200000, 0),
        (0x200000, 0),
        (0x200000, 8),
    ),
    eeprom(
        "T-120096",
        "Micro Machines 2: Turbo Tournament",
        2048,
        (0x380000, 7),
        (0x300000, 8),
        (0x300000, 9),
    ),
    eeprom(
        "T-120106",
        "Brian Lara Cricket",
        1024,
        (0x380000, 7),
        (0x300000, 8),
        (0x300000, 9),
    ),
    eeprom(
        "T-120146",
        "Brian Lara Cricket 96",
        8192,
        (0x380000, 7),
        (0x300000, 8),
        (0x300000, 9),
    ),
    eeprom(
        "T-12046",
        "Mega Man - The Wily Wars",
        128,
        (0x200000, 0),
        (0x200000, 0),
        (0x200000, 1),
    ),
    eeprom(
        "T-12053",
        "Rockman Mega World",
        128,
        (0x200000, 0),
        (0x200000, 0),
        (0x200000, 1),
    ),
    eeprom(
        "T-50176",
        "Rings of Power",
        128,
        (0x200000, 7),
        (0x200000, 7),
        (0x200000, 6),
    ),
    eeprom(
        "T-50396",
        "NHLPA Hockey '93",
        128,
        (0x200000, 7),
        (0x200000, 7),
        (0x200000, 6),
    ),
    eeprom(
        "T-50446",
        "John Madden Football '93",
        128,
        (0x200000, 7),
        (0x200000, 7),
        (0x200000, 6),
    ),
    eeprom(
        "T-50516",
        "John Madden Football '93: Championship Edition",
        128,
        (0x200000, 7),
        (0x200000, 7),
        (0x200000, 6),
    ),
    eeprom(
        "T-50606",
        "Bill Walsh College Football",
        128,
        (0x200000, 7),
        (0x200000, 7),
        (0x200000, 6),
    ),
    eeprom(
        "T-8102B",
        "NFL Quarterback Club (32X)",
        256,
        (0x200000, 0),
        (0x200000, 0),
        (0x200000, 8),
    ),
    eeprom(
        "T-81033",
        "NBA Jam",
        256,
        (0x200000, 1),
        (0x200000, 0),
        (0x200000, 1),
    ),
    eeprom(
        "T-8104B",
        "NBA Jam TE (32X)",
        512,
        (0x200000, 0),
        (0x200000, 0),
        (0x200000, 8),
    ),
    eeprom(
        "T-81406",
        "NBA Jam TE",
        512,
        (0x200000, 0),
        (0x200000, 0),
        (0x200000, 8),
    ),
    eeprom(
        "T-81476",
        "Frank Thomas Big Hurt Baseball",
        8192,
        (0x200000, 0),
        (0x200000, 0),
        (0x200000, 8),
    ),
    eeprom(
        "T-81576",
        "College Slam",
        8192,
        (0x200000, 0),
        (0x200000, 0),
        (0x200000, 8),
    ),
    eeprom(
        "e8ff759679a0df2b3f9ece37ef686f248d3cf37b",
        "Micro Machines: Turbo Tournament '96",
        2048,
        (0x380000, 7),
        (0x300000, 8),
        (0x300000, 9),
    ),
];

/// The serial memory a game's cartridge has, by its product code or, for
/// one without, its ROM's SHA-1.
pub fn eeprom_of(product: &str, sha1: &str) -> Option<&'static Eeprom> {
    EEPROMS
        .iter()
        .find(|e| e.key == product || e.key.eq_ignore_ascii_case(sha1))
}

/// Battery memory a header leaves out or gets wrong: the product code or
/// the ROM's SHA-1, and where the memory is, on the odd bytes. An end
/// below the start is a game that has none, whatever its header says.
///
/// From BlastEm's `rom.db`, and what Genesis Plus GX's notes say of the
/// last four.
const RAMS: &[(&str, u32, u32)] = &[
    ("T-172196", 0x20_0001, 0x20_7FFF), // Madden NFL 98
    ("T-50286", 0x20_0001, 0x20_3FFF),  // Buck Rogers: Countdown to Doomsday
    ("ACLD012", 0x20_0001, 0x20_FFFF),  // Hardball III
    ("T-50166", 0x20_0001, 0x20_FFFF),  // Might and Magic
    (
        "d366d05644eb59a14baf3c2e7281c1584630c021",
        0x20_0001,
        0x20_FFFF,
    ), // Might and Magic III
    ("T-172116", 0x20_0001, 0x20_FFFF), // Triple Play: Gold Edition
    ("T-172026", 0x20_0001, 0x20_FFFF), // Triple Play 96
    ("T-172036", 0x20_0001, 0x20_3FFF), // NHL 96
    ("T-172186", 0x20_0001, 0x20_3FFF), // NBA Live 98
    ("T-172176", 0x20_0001, 0x20_FFFF), // NHL 98
    ("T-26013", 0x20_0001, 0x20_3FFF),  // Psy-O-Blade
    ("T-50086", 0x20_0001, 0x20_3FFF),  // PGA Tour Golf
    ("ACLD007", 0x20_0001, 0x20_0FFF),  // Winter Challenge
    ("T-113016", 1, 0),                 // Pugsy, which checks for a copier by it
];

/// The memory a game has by that list: `Some(None)` for none at all.
pub fn ram_of(product: &str, sha1: &str) -> Option<Option<Ram>> {
    let &(_, start, end) = RAMS.iter().find(|r| r.0 == product || r.0 == sha1)?;
    Some((start < end).then_some(Ram {
        start,
        end,
        battery: true,
        width: Width::Odd,
    }))
}

/// Codemasters' cartridges with two more controller ports on them (the
/// J-Cart).
const J_CARTS: &[&str] = &[
    "222a66cdb8865a7f89e5a72418413888bb400176", // Pete Sampras Tennis
    "4c830ace4590294bb374b4cab71ebebf44d9a07a", // Pete Sampras Tennis
    "6d3df64ab8bb0b559f216adca62d1cdd74704a26", // Micro Machines: Military
    "T-120096",                                 // Micro Machines 2
    "e8ff759679a0df2b3f9ece37ef686f248d3cf37b", // Micro Machines: Turbo Tournament '96
];

pub fn is_j_cart(product: &str, sha1: &str) -> bool {
    J_CARTS.contains(&product) || J_CARTS.contains(&sha1)
}

/// Unlicensed games whose cartridges answer at a few addresses with words
/// of their own, which they check for, or keep what is written there:
/// `None`.
type Answers = &'static [(u32, Option<u16>)];
const ANSWERS: &[(&str, Answers)] = &[
    // Ya Se Chuan Shuo
    (
        "8fe0806427e123717ba20478ab1410c25fa942e6",
        &[
            (0x40_0000, Some(0x6300)),
            (0x40_0002, Some(0x9800)),
            (0x40_0004, Some(0xC900)),
            (0x40_0006, Some(0x1800)),
        ],
    ),
    // 16 Zhang Ma Jiang
    (
        "7857c797245b52641a3d1d4512089bccb0ed5359",
        &[(0x40_0002, Some(0xAA00)), (0x40_0006, Some(0xF000))],
    ),
    // Elf Wor
    (
        "5fc4591fbb1acc64e184466c7b6287c7f64e0b7a",
        &[
            (0x40_0000, Some(0x5500)),
            (0x40_0002, Some(0x0F00)),
            (0x40_0004, Some(0xC900)),
            (0x40_0006, Some(0x1800)),
        ],
    ),
    // Huan Le Tao Qi Shu: Smart Mouse
    (
        "df7a2527875317406b466175f0614d343dd32117",
        &[
            (0x40_0000, Some(0x5500)),
            (0x40_0002, Some(0x0F00)),
            (0x40_0004, Some(0xAA00)),
            (0x40_0006, Some(0xF000)),
        ],
    ),
    // Mighty Morphin Power Rangers: The Fighting Edition
    (
        "25d2d6a5ab20e16b8b42b67e5fb338421b64b29b",
        &[
            (0x40_0000, Some(0x5500)),
            (0x40_0002, Some(0x0F00)),
            (0x40_0004, Some(0xC900)),
            (0x40_0006, Some(0x1800)),
        ],
    ),
    // Super Bubble Bobble MD
    (
        "03f40c14624f1522d6e3105997d14e8eaba12257",
        &[(0x40_0000, Some(0x5500)), (0x40_0002, Some(0x0F00))],
    ),
    // Thunderbolt II
    (
        "3dca68795b6c9a16cafa5e71218d5ce83aa465fc",
        &[(0x40_0000, Some(0x5500)), (0x40_0006, Some(0xF000))],
    ),
    // Rock Heaven
    (
        "5e5ca20b39122c86b8f662bd8014af674f9dbed7",
        &[(0x50_0008, Some(0x5082))],
    ),
    // Rock World
    (
        "68366449fd1497538741b5a1949e342202d48948",
        &[(0x50_0008, Some(0x4000)), (0x50_0208, Some(0xA000))],
    ),
    // A Bug's Life
    (
        "b620c2bebd5bab39bc9258a925169b4c93614599",
        &[
            (0xA1_3000, Some(0x0028)),
            (0xA1_3002, Some(0x0001)),
            (0xA1_303E, Some(0x001F)),
        ],
    ),
    // Pocket Monsters
    (
        "d10de935e099c520384c986b1f00fd5e72d64e03",
        &[(0xA1_3002, Some(0x0001)), (0xA1_303E, Some(0x001F))],
    ),
    // Rockman X3
    (
        "37024d0088fab1d76c082014663c58921cdf33df",
        &[(0xA1_3000, Some(0x000C))],
    ),
    // The Lion King II
    (
        "5649fa1fbfb28d58b0608e8ebc5dc7bd5c4c9678",
        &[
            (0x40_0000, None),
            (0x40_0002, None),
            (0x40_0004, None),
            (0x40_0006, None),
        ],
    ),
];

/// The King of Fighters '98, whose cartridge answers all over `0x400000`
/// to `0x4FFFFF`, a quarter of it to each word. The game makes some of the
/// addresses it looks at from the video chip's counters.
const QUARTERS: &str = "aeee33bfc2c440b6b861ac0d1b9bc9bface24861";

pub fn answers_in_quarters(sha1: &str) -> bool {
    sha1 == QUARTERS
}

/// The Play TV consoles, several games in one ROM: which 64 KB of it
/// comes first is set by where in `0xA13000` to `0xA1307F` they read.
const PLAY_TVS: &[&str] = &[
    "72ce8622949b64be1a3e90c9817942615e24d416", // Arcade Legends Street Fighter II'
    "eb19fb4ba1cb61785ee990a620ddd1812999cf0d", // Arcade Legends Sega Mega Drive
];

pub fn is_play_tv(sha1: &str) -> bool {
    PLAY_TVS.contains(&sha1)
}

/// What a game's cartridge answers with past the ROM's space.
pub fn answers_of(sha1: &str) -> Answers {
    ANSWERS.iter().find(|a| a.0 == sha1).map_or(&[], |a| a.1)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_list_is_in_order_and_sound() {
        assert!(
            EEPROMS.windows(2).all(|w| w[0].key < w[1].key),
            "sorted, once each"
        );
        for e in EEPROMS {
            assert!(
                e.size.is_power_of_two() && (128..=8192).contains(&e.size),
                "{}",
                e.name
            );
            for line in [e.read_data, e.write_data, e.clock] {
                assert!(
                    line.0 >= 0x20_0000 && line.0 % 2 == 0 && line.1 < 16,
                    "{}",
                    e.name
                );
            }
        }
    }

    #[test]
    fn a_game_is_found_by_code_or_by_hash() {
        assert_eq!(
            eeprom_of("T-081326", "").map(|e| (e.name, e.size)),
            Some(("NBA Jam", 256))
        );
        let by_hash = eeprom_of("", "6D3DF64AB8BB0B559F216ADCA62D1CDD74704A26").unwrap();
        assert_eq!(by_hash.name, "Micro Machines: Military");
        assert_eq!(eeprom_of("T-000000", "00"), None);
    }
}
