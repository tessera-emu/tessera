//! Game Genie and Pro Action Replay codes.
//!
//! - **Game Genie** `XXX-XXX` or `XXX-XXX-XXX`: the adapter answers reads
//!   of one address of the ROM itself; the longer code only where the ROM
//!   has a value it names. As on Nintendo's Game Boy.
//! - **Pro Action Replay** `00AAAA:VV`: an address of the console's memory
//!   and what to keep there.

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Cheat {
    /// Where, what to read there, and what the ROM must have there.
    Rom(u16, u8, Option<u8>),
    /// A byte of the console's 8 KB.
    Ram(u16, u8),
}

/// Decode a code, spaces and dashes ignored.
pub fn parse(code: &str) -> Result<Cheat, String> {
    let digits: String = code
        .chars()
        .filter(|c| !matches!(c, ' ' | '-' | ':'))
        .collect();
    let n = u64::from_str_radix(&digits, 16)
        .ok()
        .filter(|_| digits.bytes().all(|b| b.is_ascii_hexdigit()))
        .ok_or("Codes use only the digits 0-9 and A-F")?;
    if digits.len() == 8 {
        let addr = (n >> 8) as u16;
        if n >> 24 != 0 || addr < 0xC000 {
            return Err("A Pro Action Replay code starts with 00 and an address from C000 up, like 00C0-1205".into());
        }
        return Ok(Cheat::Ram(addr & 0x1FFF, n as u8));
    }
    if digits.len() != 6 && digits.len() != 9 {
        return Err(format!(
            "A Game Genie code has 6 or 9 digits and a Pro Action Replay code 8, not {}",
            digits.len()
        ));
    }
    let short = if digits.len() == 9 { n >> 12 } else { n };
    let addr = ((short & 0xF ^ 0xF) << 12 | short >> 4 & 0xFFF) as u16;
    if addr >= 0xC000 {
        return Err("This Game Genie code isn't for the cartridge".into());
    }
    let old = (digits.len() == 9).then(|| {
        // Its middle digit checks the others.
        let mixed = (n >> 4 & 0xF0 | n & 0xF) as u8;
        mixed.rotate_right(2) ^ 0xBA
    });
    Ok(Cheat::Rom(addr, (short >> 16) as u8, old))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn codes_decode() {
        assert_eq!(parse("3A1-2BC"), Ok(Cheat::Rom(0x312B, 0x3A, None)));
        // The value that must be there: $C8 mixed is $C9 the other way.
        let old = 0xC8u8;
        let mixed = (old ^ 0xBA).rotate_left(2);
        let code = format!("3A1-2BC-{:X}0{:X}", mixed >> 4, mixed & 0xF);
        assert_eq!(parse(&code), Ok(Cheat::Rom(0x312B, 0x3A, Some(old))));
        assert_eq!(parse("00C1-2305"), Ok(Cheat::Ram(0x0123, 5)));
        for bad in ["", "12", "XYZ-123", "0081-2305", "01C1-2305", "3A1-2B0"] {
            assert!(parse(bad).is_err(), "{bad}");
        }
    }
}
