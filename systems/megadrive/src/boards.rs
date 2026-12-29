//! What a cartridge holds that its header can't say.
//!
//! A header has a place for battery memory and none for the small serial
//! memories (EEPROMs) some forty games save to instead, nor for which of
//! the cartridge's lines the chip's two wires are on, which differs by
//! publisher. The console can't ask, so the games are listed.
//!
//! The rows are from BlastEm's `rom.db` (GPL-3.0-or-later, by Michael
//! Pavone), set out here as a table: the game, its chip's size, and the
//! wiring.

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
        (0x300000, 0),
        (0x300000, 1),
    ),
    eeprom(
        "9f47fcc7bb2f5921cb1c3beb06b668ffb292cb08",
        "Micro Machines: Turbo Tournament '96",
        2048,
        (0x380000, 7),
        (0x300000, 0),
        (0x300000, 1),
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
        (0x300000, 0),
        (0x300000, 1),
    ),
    eeprom(
        "T-120106",
        "Brian Lara Cricket",
        1024,
        (0x380000, 7),
        (0x300000, 0),
        (0x300000, 1),
    ),
    eeprom(
        "T-120146",
        "Brian Lara Cricket 96",
        8192,
        (0x380000, 7),
        (0x300000, 0),
        (0x300000, 1),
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
        "T-81033",
        "NBA Jam",
        256,
        (0x200000, 1),
        (0x200000, 0),
        (0x200000, 1),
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
        (0x300000, 0),
        (0x300000, 1),
    ),
];

/// The serial memory a game's cartridge has, by its product code or, for
/// one without, its ROM's SHA-1.
pub fn eeprom_of(product: &str, sha1: &str) -> Option<&'static Eeprom> {
    EEPROMS
        .iter()
        .find(|e| e.key == product || e.key.eq_ignore_ascii_case(sha1))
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
