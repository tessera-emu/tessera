//! Game Genie and Pro Action Replay codes.
//!
//! - **Game Genie** `XXXX-XXXX`: the adapter answers reads of one ROM
//!   address itself. The code is eight hex digits written in the Game
//!   Genie's own alphabet, the first two the new byte and the other six
//!   the address with its bits shuffled. The alphabet and the shuffle are
//!   as Snes9x has them (`S9xGameGenieToRaw`).
//! - **Pro Action Replay** `AAAAAAVV`: an address and the byte to keep
//!   there, in the open. Where the address is RAM it's rewritten every
//!   frame; where it's ROM it reads as the new byte, as a Game Genie
//!   code does.

/// One code, decoded: the processor's address and the byte for it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Cheat {
    pub addr: u32,
    pub value: u8,
    /// A Game Genie code, which can only change ROM.
    pub rom_only: bool,
}

/// The Game Genie's sixteen letters, in the order of the digits they
/// stand for.
const LETTERS: &[u8; 16] = b"DF4709156BC8A23E";

/// Decode a code, spaces ignored.
pub fn parse(code: &str) -> Result<Cheat, String> {
    let code: Vec<u8> = code.bytes().filter(|b| *b != b' ').map(|b| b.to_ascii_uppercase()).collect();
    let hex = |digits: &[u8], genie: bool| {
        digits.iter().try_fold(0u32, |n, &d| {
            let digit = if genie { LETTERS.iter().position(|&l| l == d)? as u32 } else { (d as char).to_digit(16)? };
            Some(n << 4 | digit)
        })
    };
    match code.as_slice() {
        [a @ .., b'-', b0, b1, b2, b3] if a.len() == 4 => {
            let digits = [a[0], a[1], a[2], a[3], *b0, *b1, *b2, *b3];
            let n = hex(&digits, true).ok_or("Game Genie codes use only the digits 0-9 and A-F")?;
            // The address's bits, from where the code keeps them:
            // ijklqrst opabcduv wxefghmn in the order abcdefgh ijklmnop
            // qrstuvwx.
            let s = n & 0xFF_FFFF;
            let addr = (s & 0x00_3C00) << 10 | (s & 0x00_003C) << 14 | (s & 0xF0_0000) >> 8 | (s & 0x00_0003) << 10 | (s & 0x00_C000) >> 6 | (s & 0x0F_0000) >> 12 | (s & 0x00_03C0) >> 6;
            Ok(Cheat { addr, value: (n >> 24) as u8, rom_only: true })
        }
        _ if code.contains(&b'-') => Err("A Game Genie code is four digits, a dash and four more, like DD62-6DAD".into()),
        _ => {
            let digits: Vec<u8> = code.iter().copied().filter(|b| *b != b':').collect();
            if digits.len() != 8 {
                return Err(format!("A Pro Action Replay code has 8 digits, not {}; a Game Genie code has a dash in the middle", digits.len()));
            }
            let n = hex(&digits, false).ok_or("Codes use only the digits 0-9 and A-F")?;
            Ok(Cheat { addr: n >> 8, value: n as u8, rom_only: false })
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn action_replay_codes_decode() {
        assert_eq!(parse("7E0DBE63"), Ok(Cheat { addr: 0x7E_0DBE, value: 0x63, rom_only: false }));
        assert_eq!(parse("7e0dbe:63 "), Ok(Cheat { addr: 0x7E_0DBE, value: 0x63, rom_only: false }));
    }

    #[test]
    fn game_genie_codes_decode() {
        // Codes for one game, each published beside the Pro Action Replay
        // code that does the same.
        for (genie, replay) in [("14B4-6F07", "009E2562"), ("C222-D4DD", "00D0D8AD"), ("C264-64D7", "008E28AD"), ("D2E5-A7AD", "00F37F0D"), ("31B7-6F07", "009E35E6"), ("d42c-af6f", "00D7A602")] {
            let (genie, replay) = (parse(genie).unwrap(), parse(replay).unwrap());
            assert_eq!((genie.addr, genie.value, genie.rom_only), (replay.addr, replay.value, true));
        }
    }

    #[test]
    fn other_text_is_refused() {
        for bad in ["", "7E0DBE", "7E0DBE6G", "DD62-6DA", "DD6-26DAD", "DG62-6DAD", "7E0DBE6300"] {
            assert!(parse(bad).is_err(), "{bad:?}");
        }
    }
}
