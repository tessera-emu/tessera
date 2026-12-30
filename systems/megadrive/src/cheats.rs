//! Game Genie and Pro Action Replay codes.
//!
//! - **Game Genie** `XXXX-XXXX`: the adapter answers reads of one word of
//!   the ROM itself. The code is eight characters of five bits each, with
//!   the word and its address shuffled among them.
//! - **Pro Action Replay** `AAAAAA:VVVV`, or `AAAAAA:VV` for a byte: an
//!   address and what to keep there, in the open. In the console's memory
//!   it's rewritten every frame; in the ROM it reads as the new word, as a
//!   Game Genie code does.

/// One code, decoded.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Cheat {
    /// A word of the ROM.
    Rom(u32, u16),
    /// A word or a byte of the console's memory, by its place in it.
    Word(u16, u16),
    Byte(u16, u8),
}

/// The Game Genie's 32 characters, in the order of what they stand for.
const LETTERS: &[u8; 32] = b"ABCDEFGHJKLMNPRSTVWXYZ0123456789";

/// Decode a code, spaces ignored.
pub fn parse(code: &str) -> Result<Cheat, String> {
    let code: Vec<u8> = code.bytes().filter(|b| *b != b' ').map(|b| b.to_ascii_uppercase()).collect();
    if let [a @ .., b'-', b0, b1, b2, b3] = code.as_slice()
        && a.len() == 4
    {
        let n = a
            .iter()
            .chain([b0, b1, b2, b3])
            .try_fold(0u64, |n, c| Some(n << 5 | LETTERS.iter().position(|l| l == c)? as u64))
            .ok_or("Game Genie codes don't use the letters I, O, Q and U")?;
        // Forty bits: the word's abcdefghijklmnop and the address's
        // ABCDEFGHIJKLMNOPQRSTUVWX come as ijklmnop IJKLMNOP ABCDEFGH
        // defgh abc QRSTUVWX.
        let bits = |from: u32, count: u32| (n >> from & ((1 << count) - 1)) as u32;
        let value = bits(8, 3) << 13 | bits(11, 5) << 8 | bits(32, 8);
        let addr = bits(16, 8) << 16 | bits(24, 8) << 8 | bits(0, 8);
        return place(addr, value as u16, false);
    }
    if code.contains(&b'-') {
        return Err("A Game Genie code is four characters, a dash and four more, like RFAA-A6VR".into());
    }
    let digits: String = code.iter().filter(|b| **b != b':').map(|&b| b as char).collect();
    if digits.len() != 8 && digits.len() != 10 {
        return Err(format!("A Pro Action Replay code has 10 digits, or 8 for a byte, not {}; a Game Genie code has a dash in the middle", digits.len()));
    }
    let n = |s: &str| u32::from_str_radix(s, 16).ok().filter(|_| s.bytes().all(|b| b.is_ascii_hexdigit())).ok_or("Codes use only the digits 0-9 and A-F");
    place(n(&digits[..6])?, n(&digits[6..])? as u16, digits.len() == 8)
}

fn place(addr: u32, value: u16, byte: bool) -> Result<Cheat, String> {
    // Many are written for a byte with a word's digits, as other emulators
    // take them.
    let byte = byte || addr & 1 != 0 && addr >= 0xE0_0000 && value <= 0xFF;
    if !byte && addr & 1 != 0 {
        return Err(format!("This code changes a word at ${addr:06X}, and words are at even addresses"));
    }
    match addr >> 16 {
        0x00..=0x3F if !byte => Ok(Cheat::Rom(addr, value)),
        0x00..=0x3F => Err("A code for a byte can only change the console's memory".into()),
        0xE0..=0xFF if byte => Ok(Cheat::Byte(addr as u16, value as u8)),
        0xE0..=0xFF => Ok(Cheat::Word(addr as u16, value)),
        _ => Err(format!("This code changes ${addr:06X}, which is neither the game's ROM nor memory")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn action_replay_codes_decode() {
        assert_eq!(parse("FFFE12:0063"), Ok(Cheat::Word(0xFE12, 0x63)));
        assert_eq!(parse("fffe1200 63"), Ok(Cheat::Word(0xFE12, 0x63)));
        assert_eq!(parse("FFFE13:63"), Ok(Cheat::Byte(0xFE13, 0x63)));
        assert_eq!(parse("FFFE13:0063"), Ok(Cheat::Byte(0xFE13, 0x63)));
        assert_eq!(parse("00334A:6002"), Ok(Cheat::Rom(0x334A, 0x6002)));
    }

    #[test]
    fn game_genie_codes_decode() {
        // Put together here by the adapter's shuffle.
        let encode = |addr: u64, value: u64| {
            let n = (value & 0xFF) << 32 | (addr >> 8 & 0xFF) << 24 | (addr >> 16) << 16 | (value >> 8 & 0x1F) << 11 | (value >> 13) << 8 | addr & 0xFF;
            let c: String = (0..8).map(|i| LETTERS[(n >> (35 - i * 5) & 31) as usize] as char).collect();
            format!("{}-{}", &c[..4], &c[4..])
        };
        for (addr, value) in [(0x00334A, 0x6002), (0x1F_FFFE, 0xA5C3), (0x3A_5678, 0x1234)] {
            assert_eq!(parse(&encode(addr, value)), Ok(Cheat::Rom(addr as u32, value as u16)));
        }
    }

    #[test]
    fn other_text_is_refused() {
        for bad in ["", "FFFE1", "FFFE12:00G3", "RFA-A6VR", "OOOO-OOOO", "FFFE13:0163", "A10000:0000", "FFFE12:+063"] {
            assert!(parse(bad).is_err(), "{bad}");
        }
    }
}
