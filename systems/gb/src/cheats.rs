//! Game Genie and GameShark codes (Pan Docs, "Game Genie and GameShark").
//!
//! - **Game Genie** `ABC-DEF-GHI`: the adapter answers reads of one ROM
//!   address itself. AB is the new byte, FCDE the address (XOR 0xF000), G
//!   and I the byte it replaces (rotated and XORed), so the code leaves
//!   other ROM banks alone. Six digits have no byte to compare. H isn't
//!   used here.
//! - **GameShark** `AABBCCDD`: RAM rewritten every frame, from the VBlank
//!   interrupt. AA is the bank, BB the value, CCDD the address, low byte
//!   first. The bank's low digit counts: 01 is the usual one, 91-97 are a
//!   Game Boy Color's work RAM banks.

/// One code, decoded.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Cheat {
    Rom(RomPatch),
    Ram { bank: u8, addr: u16, value: u8 },
}

/// A ROM address that reads as something else.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RomPatch {
    pub addr: u16,
    pub value: u8,
    /// Only where the ROM holds this.
    pub old: Option<u8>,
}

/// Decode a code, dashes and spaces ignored.
pub fn parse(code: &str) -> Result<Cheat, String> {
    let digits = code
        .chars()
        .filter(|c| !matches!(c, '-' | ' '))
        .map(|c| c.to_digit(16).map(|d| d as u8))
        .collect::<Option<Vec<u8>>>()
        .ok_or("Codes use only the digits 0-9 and A-F")?;
    let byte = |hi: usize, lo: usize| digits[hi] << 4 | digits[lo];
    match digits.len() {
        8 => {
            let addr = u16::from_le_bytes([byte(4, 5), byte(6, 7)]);
            match addr {
                0xA000..=0xFDFF | 0xFF80..=0xFFFE => {
                    Ok(Cheat::Ram { bank: digits[1], addr, value: byte(2, 3) })
                }
                _ => Err(format!("This GameShark code writes to ${addr:04X}, which isn't RAM")),
            }
        }
        6 | 9 => {
            let addr = u16::from_be_bytes([byte(5, 2), byte(3, 4)]) ^ 0xF000;
            if addr > 0x7FFF {
                return Err(format!("This Game Genie code changes ${addr:04X}, which isn't in the game's ROM"));
            }
            let old = (digits.len() == 9).then(|| byte(6, 8).rotate_right(2) ^ 0xBA);
            Ok(Cheat::Rom(RomPatch { addr, value: byte(0, 1), old }))
        }
        n => Err(format!("A Game Genie code has 6 or 9 digits and a GameShark code 8, not {n}")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gameshark_codes_decode() {
        // Pan Docs' example: 0x02 to 0xCD38.
        assert_eq!(parse("010238CD"), Ok(Cheat::Ram { bank: 1, addr: 0xCD38, value: 0x02 }));
        assert_eq!(parse("93ff 00d1"), Ok(Cheat::Ram { bank: 3, addr: 0xD100, value: 0xFF }));
        assert!(parse("01020040").is_err(), "ROM");
        assert!(parse("010240FF").is_err(), "a hardware register");
    }

    #[test]
    fn game_genie_codes_decode() {
        // Built from the layout: value 0x3E, address 0x1234, old byte 0xC9.
        // FCDE = 0x1234 ^ 0xF000 = 0xE234; GI = (0xC9 ^ 0xBA) rotated left 2.
        let gi = (0xC9u8 ^ 0xBA).rotate_left(2);
        let code = format!("3E2-34E-{:X}0{:X}", gi >> 4, gi & 0xF);
        assert_eq!(parse(&code), Ok(Cheat::Rom(RomPatch { addr: 0x1234, value: 0x3E, old: Some(0xC9) })));
        assert_eq!(parse("3E2-34E"), Ok(Cheat::Rom(RomPatch { addr: 0x1234, value: 0x3E, old: None })));
        assert!(parse("3E2-340").is_err(), "0xF234 isn't ROM");
    }

    #[test]
    fn other_text_is_refused() {
        for bad in ["", "0102", "01FFZZC0", "0101010101"] {
            assert!(parse(bad).is_err(), "{bad:?}");
        }
    }
}
