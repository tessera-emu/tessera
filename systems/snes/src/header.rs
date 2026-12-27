//! The header inside every cartridge, and where it is.
//!
//! A cartridge doesn't say how its ROM is wired to the console's
//! addresses. The header sits at the end of the first bank, and where that
//! is in the file depends on the wiring: so each place it could be is
//! tried and scored, and the likeliest wins. The scoring follows the idea
//! of bsnes's (GPL-3.0), written again here.

/// The header's length, and how far before it the extended part starts.
const LEN: usize = 0x40;
const EXTENDED: usize = 0x10;

/// What copiers of the 1990s put in front of a game's file.
pub const COPIER_HEADER: usize = 512;

/// How the ROM is wired to the console's addresses.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Map {
    /// 32 KiB to a bank, in each bank's upper half.
    LoRom,
    /// 64 KiB to a bank.
    HiRom,
    /// HiROM past 4 MiB: the header is 4 MiB in.
    ExHiRom,
}

/// The chip a cartridge has beside its ROM and RAM.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Chip {
    /// DSP-1 to DSP-4: the header doesn't say which.
    Dsp,
    SuperFx,
    Obc1,
    Sa1,
    Sdd1,
    /// A clock by itself.
    Srtc,
    Spc7110,
    /// ST010 or ST011: the header doesn't say which.
    Seta,
    St018,
    Cx4,
    /// A cartridge that takes another: the Super Game Boy, the Satellaview's.
    Other,
}

impl Chip {
    pub fn name(self) -> &'static str {
        match self {
            Chip::Dsp => "DSP",
            Chip::SuperFx => "Super FX",
            Chip::Obc1 => "OBC1",
            Chip::Sa1 => "SA-1",
            Chip::Sdd1 => "S-DD1",
            Chip::Srtc => "S-RTC",
            Chip::Spc7110 => "SPC7110",
            Chip::Seta => "ST010/ST011",
            Chip::St018 => "ST018",
            Chip::Cx4 => "CX4",
            Chip::Other => "another cartridge's slot",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Header {
    /// Up to 21 letters; Japanese games' are in half-width katakana.
    pub title: String,
    /// Four letters, in games from 1993 on: `AXBE`. Empty before that.
    pub code: String,
    pub map: Map,
    /// Whether the game asks for the faster of the ROM's two speeds.
    pub fast: bool,
    pub chip: Option<Chip>,
    /// The header's byte for what is in the cartridge, which `chip` was
    /// read from.
    pub kind: u8,
    /// Save memory in bytes, and whether a battery keeps it.
    pub ram: usize,
    pub battery: bool,
    /// The header's byte for where it was sold.
    pub country: u8,
    pub version: u8,
    /// Whether the header's checksum is the ROM's.
    pub valid: bool,
    /// How many bytes of copier header come before the game: 0 or 512.
    pub copier: usize,
}

impl Header {
    /// Read the header of the game in `file`. `None` if nowhere in it
    /// looks like one.
    pub fn parse(file: &[u8]) -> Option<Self> {
        let copier = if file.len() % 0x400 == COPIER_HEADER {
            COPIER_HEADER
        } else {
            0
        };
        let rom = &file[copier..];
        let (score, at, map) = [
            (0x7FC0, Map::LoRom),
            (0xFFC0, Map::HiRom),
            (0x40_FFC0, Map::ExHiRom),
        ]
        .into_iter()
        .filter_map(|(at, map)| Some((score(rom, at, map)?, at, map)))
        // The first of equals: LoROM, the commonest.
        .rev()
        .max_by_key(|c| c.0)?;
        if score <= 0 {
            return None;
        }
        let h = &rom[at..at + LEN];
        let extended = h[0x1A] == 0x33;
        let before = &rom[at - EXTENDED..at];
        let kind = h[0x16];
        let chip = match (kind >> 4, kind & 0x0F) {
            (_, 0..=2) => None,
            (0x0, _) => Some(Chip::Dsp),
            (0x1, _) => Some(Chip::SuperFx),
            (0x2, _) => Some(Chip::Obc1),
            (0x3, _) => Some(Chip::Sa1),
            (0x4, _) => Some(Chip::Sdd1),
            (0x5, _) => Some(Chip::Srtc),
            (0xF, _) => match before[0x0F] {
                0x00 => Some(Chip::Spc7110),
                0x01 => Some(Chip::Seta),
                0x02 => Some(Chip::St018),
                0x10 => Some(Chip::Cx4),
                _ => Some(Chip::Other),
            },
            _ => Some(Chip::Other),
        };
        // A Super FX keeps its RAM's size in the extended header.
        let ram = match (chip, h[0x18], before[0x0D]) {
            (Some(Chip::SuperFx), _, n) if extended && n & 15 != 0 => 0x400 << (n & 15).min(8),
            // Before the extended header, every Super FX had 32 KiB.
            (Some(Chip::SuperFx), _, _) => 0x8000,
            (_, n @ 1..=9, _) => 0x400 << n,
            _ => 0,
        };
        Some(Self {
            title: title(&h[..21]),
            code: if extended {
                text(&before[2..6])
            } else {
                String::new()
            },
            map,
            fast: h[0x15] & 0x10 != 0,
            chip,
            kind,
            ram,
            // 9 and 10 are a battery with a clock or more beside it.
            battery: matches!(kind & 0x0F, 2 | 5 | 6 | 9 | 10),
            country: h[0x19],
            version: h[0x1B],
            valid: u16::from_le_bytes([h[0x1E], h[0x1F]]) == checksum(rom),
            copier,
        })
    }

    /// Whether its Super FX is the first one, the Mario Chip of Star Fox,
    /// which has no crystal and runs off the console's clock.
    pub fn mario_chip(&self) -> bool {
        self.chip == Some(Chip::SuperFx) && self.kind == 0x13
    }

    /// Whether it was made for 50 Hz televisions.
    pub fn is_pal(&self) -> bool {
        // Japan, North America, South Korea, Canada and Brazil are 60 Hz.
        !matches!(self.country, 0x00 | 0x01 | 0x0D | 0x0F | 0x10)
    }

    /// Where the game was sold, as No-Intro names regions; empty where the
    /// header's byte isn't one that says.
    pub fn region(&self) -> &'static str {
        match self.country {
            0x00 => "Japan",
            0x01 => "USA",
            0x02 => "Europe",
            0x03 => "Sweden",
            0x04 => "Finland",
            0x05 => "Denmark",
            0x06 => "France",
            0x07 => "Netherlands",
            0x08 => "Spain",
            0x09 => "Germany",
            0x0A => "Italy",
            0x0B => "China",
            0x0D => "Korea",
            0x0F => "Canada",
            0x10 => "Brazil",
            0x11 => "Australia",
            _ => "",
        }
    }
}

/// How much `rom` looks like it has a header at `at`, wired as `map`.
/// `None` if it's too short to.
fn score(rom: &[u8], at: usize, map: Map) -> Option<i32> {
    let h = rom.get(at..at + LEN)?;
    let mut score = 0;
    // The checksum and its complement, which every licensed game has.
    let sum = u16::from_le_bytes([h[0x1E], h[0x1F]]);
    let complement = u16::from_le_bytes([h[0x1C], h[0x1D]]);
    if sum ^ complement == 0xFFFF && sum != 0 && sum != 0xFFFF {
        score += 4;
    }
    // The wiring the header itself names.
    let named = match h[0x15] & 0x0F {
        0x0 | 0x2 | 0x3 => Some(Map::LoRom),
        0x1 | 0xA => Some(Map::HiRom),
        0x5 => Some(Map::ExHiRom),
        _ => None,
    };
    if h[0x15] & 0xE0 == 0x20 && named == Some(map) {
        score += 3;
    }
    // Where the processor starts, and what it finds there.
    let reset = u16::from_le_bytes([h[0x3C], h[0x3D]]) as usize;
    if reset < 0x8000 {
        return Some(0);
    }
    let first = match map {
        Map::LoRom => reset & 0x7FFF,
        Map::HiRom => reset,
        Map::ExHiRom => 0x40_0000 + reset,
    };
    score += match rom.get(first) {
        // SEI, CLC, SEC, STZ, JMP, JML: how nearly every game starts.
        Some(0x78 | 0x18 | 0x38 | 0x9C | 0x4C | 0x5C) => 8,
        // REP, SEP, loads, JSR, JSL: plausible.
        Some(0xC2 | 0xE2 | 0xAD | 0xAE | 0xAC | 0xAF | 0xA9 | 0xA2 | 0xA0 | 0x20 | 0x22) => 4,
        // Returns and compares: not how a program starts.
        Some(0x40 | 0x60 | 0x6B | 0xCD | 0xEC | 0xCC) => -4,
        // BRK, COP, STP, WDM, and erased memory.
        Some(0x00 | 0x02 | 0xDB | 0x42 | 0xFF) | None => -8,
        Some(_) => 0,
    };
    if h[..21]
        .iter()
        .all(|&b| (0x20..0x7F).contains(&b) || (0xA1..0xE0).contains(&b))
    {
        score += 2;
    }
    // Sizes and a country in the ranges cartridges have.
    score += (0x07..=0x0D).contains(&h[0x17]) as i32
        + (h[0x18] <= 0x09) as i32
        + (h[0x19] <= 0x14) as i32;
    Some(score)
}

/// The sum the header should hold: every byte of the ROM, and where its
/// length isn't a power of two, the last part again until it is.
pub fn checksum(rom: &[u8]) -> u16 {
    fn sum(rom: &[u8]) -> (u32, usize) {
        let plain = |part: &[u8]| part.iter().fold(0u32, |sum, &b| sum.wrapping_add(b as u32));
        if rom.len().is_power_of_two() || rom.is_empty() {
            return (plain(rom), rom.len().max(1));
        }
        let whole = 1 << rom.len().ilog2();
        let (rest, size) = sum(&rom[whole..]);
        (
            plain(&rom[..whole]).wrapping_add(rest.wrapping_mul((whole / size) as u32)),
            whole * 2,
        )
    }
    sum(rom).0 as u16
}

/// Printable ASCII, up to the first byte that isn't.
fn text(bytes: &[u8]) -> String {
    bytes
        .iter()
        .take_while(|b| (0x20..0x7F).contains(*b))
        .map(|&b| b as char)
        .collect::<String>()
        .trim()
        .to_string()
}

/// A title: JIS X 0201, which is ASCII with half-width katakana above it.
fn title(bytes: &[u8]) -> String {
    bytes
        .iter()
        .map_while(|&b| match b {
            0x20..=0x7E => Some(b as char),
            0xA1..=0xDF => char::from_u32(0xFF61 + (b as u32 - 0xA1)),
            _ => None,
        })
        .collect::<String>()
        .trim()
        .to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A ROM of `len` bytes with a header at `at`, and a right checksum.
    fn rom(len: usize, at: usize, map_byte: u8, kind: u8) -> Vec<u8> {
        let mut rom = vec![0u8; len];
        rom[at..at + 21].copy_from_slice(b"SUPER TEST WORLD     ");
        rom[at + 0x15] = map_byte;
        rom[at + 0x16] = kind;
        rom[at + 0x17] = 0x09;
        rom[at + 0x18] = 0x03;
        rom[at + 0x19] = 0x01;
        // Starts at 0x8000, with SEI.
        rom[at + 0x3C..at + 0x3E].copy_from_slice(&0x8000u16.to_le_bytes());
        let first = match at {
            0x7FC0 => 0,
            0xFFC0 => 0x8000,
            _ => 0x40_8000,
        };
        rom[first] = 0x78;
        rom[at + 0x1C..at + 0x20].copy_from_slice(&[0xFF, 0xFF, 0, 0]);
        let sum = checksum(&rom);
        rom[at + 0x1C..at + 0x1E].copy_from_slice(&(!sum).to_le_bytes());
        rom[at + 0x1E..at + 0x20].copy_from_slice(&sum.to_le_bytes());
        rom
    }

    #[test]
    fn finds_the_header_whichever_way_the_rom_is_wired() {
        let lo = Header::parse(&rom(0x8_0000, 0x7FC0, 0x20, 0x02)).unwrap();
        assert_eq!(
            (lo.map, lo.title.as_str(), lo.ram, lo.battery, lo.valid),
            (Map::LoRom, "SUPER TEST WORLD", 0x2000, true, true)
        );
        assert_eq!(
            (lo.region(), lo.is_pal(), lo.fast, lo.chip),
            ("USA", false, false, None)
        );
        let hi = Header::parse(&rom(0x10_0000, 0xFFC0, 0x31, 0x00)).unwrap();
        assert_eq!(
            (hi.map, hi.fast, hi.battery, hi.valid),
            (Map::HiRom, true, false, true)
        );
        let ex = Header::parse(&rom(0x60_0000, 0x40_FFC0, 0x35, 0x02)).unwrap();
        assert_eq!((ex.map, ex.valid), (Map::ExHiRom, true));
    }

    #[test]
    fn a_copier_header_is_stepped_over() {
        let mut file = vec![0u8; COPIER_HEADER];
        file.extend(rom(0x8_0000, 0x7FC0, 0x20, 0x00));
        let h = Header::parse(&file).unwrap();
        assert_eq!(
            (h.copier, h.map, h.valid),
            (COPIER_HEADER, Map::LoRom, true)
        );
        assert!(Header::parse(&[0u8; 0x100]).is_none());
        assert!(Header::parse(&vec![0u8; 0x8_0000]).is_none());
    }

    #[test]
    fn names_the_chip() {
        let chip = |map, kind, sub: u8| {
            let mut r = rom(0x8_0000, 0x7FC0, map, kind);
            r[0x7FBF] = sub;
            Header::parse(&r).unwrap().chip
        };
        assert_eq!(chip(0x20, 0x03, 0), Some(Chip::Dsp));
        assert_eq!(chip(0x20, 0x15, 0), Some(Chip::SuperFx));
        assert_eq!(chip(0x23, 0x35, 0), Some(Chip::Sa1));
        assert_eq!(chip(0x32, 0x45, 0), Some(Chip::Sdd1));
        assert_eq!(chip(0x20, 0xF3, 0x10), Some(Chip::Cx4));
        assert_eq!(chip(0x20, 0xF6, 0x01), Some(Chip::Seta));
        assert_eq!(chip(0x20, 0x02, 0), None);
    }

    #[test]
    fn only_the_first_super_fx_is_a_mario_chip() {
        let mario = |kind| Header::parse(&rom(0x8_0000, 0x7FC0, 0x20, kind)).unwrap().mario_chip();
        assert!(mario(0x13));
        assert!(!mario(0x15) && !mario(0x1A), "the later ones have a crystal");
        assert!(!mario(0x03), "nor is another chip one");
    }

    #[test]
    fn a_rom_of_an_odd_length_sums_its_last_part_again() {
        // 3 units: two, then the third twice, as if it were four.
        let mut rom = vec![1u8; 0x2_0000];
        rom.extend(vec![2u8; 0x1_0000]);
        assert_eq!(checksum(&rom), (0x2_0000u32 + 2 * 2 * 0x1_0000) as u16);
    }

    #[test]
    fn a_japanese_title_is_katakana() {
        assert_eq!(title(&[0xBD, 0xB0, 0xCA, 0xDF, 0xB0, 0x20, 0x20]), "ｽｰﾊﾟｰ");
    }
}
