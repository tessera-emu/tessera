//! The header at the start of every cartridge: 192 bytes.

/// Where the title starts, and the last byte the checksum covers.
const TITLE: usize = 0xA0;
const VERSION: usize = 0xBC;
const CHECKSUM: usize = 0xBD;
pub const LEN: usize = 0xC0;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Header {
    /// Up to twelve capital letters (`POKEMON EMER`); empty in homebrew that
    /// leaves it out.
    pub title: String,
    /// Four letters, as on the cartridge's label after `AGB-`: `BPEE`. The
    /// last is where it was sold.
    pub code: String,
    /// The publisher's two letters: `01` is Nintendo.
    pub maker: String,
    pub version: u8,
    /// Whether the header's checksum is right. The BIOS won't start a
    /// cartridge whose isn't.
    pub valid: bool,
}

impl Header {
    /// Read the header of `rom`: enough to describe a file in a library.
    /// `None` if it's too short to have one.
    pub fn parse(rom: &[u8]) -> Option<Self> {
        let h = rom.get(..LEN)?;
        // Printable letters only, up to the first that isn't.
        let text = |bytes: &[u8]| -> String {
            bytes
                .iter()
                .take_while(|b| (0x20..0x7F).contains(*b))
                .map(|&b| b as char)
                .collect::<String>()
                .trim()
                .to_string()
        };
        let sum = h[TITLE..=VERSION]
            .iter()
            .fold(0u8, |sum, &b| sum.wrapping_sub(b))
            .wrapping_sub(0x19);
        Some(Self {
            title: text(&h[TITLE..TITLE + 12]),
            code: text(&h[0xAC..0xB0]),
            maker: text(&h[0xB0..0xB2]),
            version: h[VERSION],
            // 0x96 is fixed, and the BIOS checks it too.
            valid: sum == h[CHECKSUM] && h[0xB2] == 0x96,
        })
    }

    /// Where the game was sold, by the last letter of its code, as No-Intro
    /// names regions; empty where the letter doesn't say.
    pub fn region(&self) -> &'static str {
        match self.code.as_bytes().get(3) {
            Some(b'J') => "Japan",
            Some(b'E') => "USA",
            Some(b'P') => "Europe",
            Some(b'D') => "Germany",
            Some(b'F') => "France",
            Some(b'I') => "Italy",
            Some(b'S') => "Spain",
            Some(b'K') => "Korea",
            Some(b'C') => "China",
            _ => "",
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A header for `title` and `code`, with the checksum the BIOS wants.
    pub fn header(title: &str, code: &str) -> Vec<u8> {
        let mut h = vec![0u8; LEN];
        h[TITLE..TITLE + title.len()].copy_from_slice(title.as_bytes());
        h[0xAC..0xB0].copy_from_slice(code.as_bytes());
        h[0xB0..0xB2].copy_from_slice(b"01");
        h[0xB2] = 0x96;
        h[CHECKSUM] = h[TITLE..=VERSION]
            .iter()
            .fold(0u8, |sum, &b| sum.wrapping_sub(b))
            .wrapping_sub(0x19);
        h
    }

    #[test]
    fn a_header_gives_the_title_code_and_region() {
        let h = Header::parse(&header("POKEMON EMER", "BPEE")).unwrap();
        assert_eq!(
            (h.title.as_str(), h.code.as_str(), h.maker.as_str()),
            ("POKEMON EMER", "BPEE", "01")
        );
        assert_eq!(h.region(), "USA");
        assert!(h.valid);
    }

    #[test]
    fn a_wrong_checksum_is_noticed() {
        let mut rom = header("GAME", "AAAJ");
        rom[TITLE] ^= 1;
        let h = Header::parse(&rom).unwrap();
        assert!(!h.valid);
        assert_eq!(h.region(), "Japan");
        // Homebrew often has no title or code at all.
        let blank = Header::parse(&[0u8; LEN]).unwrap();
        assert_eq!((blank.title.as_str(), blank.region()), ("", ""));
        assert!(Header::parse(&[0u8; LEN - 1]).is_none());
    }
}
