//! A cartridge's header: 256 bytes at `0x100`, after the 68000's vectors,
//! which say what the game is and what its cartridge holds. Nothing in
//! the console reads most of it (the boot ROM checks the first four
//! letters), so games get parts of it wrong, unlicensed ones most of all.

use std::borrow::Cow;

/// The header a copier of the 1990s (the Super Magic Drive) put before a
/// game, whose bytes it also split into odd and even halves.
pub const SMD_HEADER: usize = 512;
/// The copier's block: 8 KB of odd bytes, then 8 KB of even ones.
const SMD_BLOCK: usize = 0x4000;

/// Where a game may be sold, as its header says.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Regions {
    pub japan: bool,
    pub americas: bool,
    pub europe: bool,
}

impl Regions {
    /// As No-Intro's tags have them: "JU", or "-" for none.
    pub fn letters(self) -> String {
        let s: String = [(self.japan, 'J'), (self.americas, 'U'), (self.europe, 'E')]
            .into_iter()
            .filter(|r| r.0)
            .map(|r| r.1)
            .collect();
        if s.is_empty() { "-".to_string() } else { s }
    }

    pub fn none(self) -> bool {
        !(self.japan || self.americas || self.europe)
    }
}

/// The memory a header says the cartridge has beside its ROM.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Ram {
    /// Its first and last address on the 68000's bus.
    pub start: u32,
    pub end: u32,
    /// Whether a battery keeps it.
    pub battery: bool,
    /// Whether it answers at every address, or only at the odd or the
    /// even ones (an 8-bit chip on half of the 16-bit bus).
    pub width: Width,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Width {
    Words,
    Even,
    Odd,
}

impl Ram {
    /// How many bytes the chip holds.
    pub fn len(&self) -> usize {
        let span = self.end.saturating_sub(self.start) as usize + 1;
        match self.width {
            Width::Words => span,
            // One byte in two: 0x200001 to 0x203FFF is 8 KB.
            Width::Even | Width::Odd => span.div_ceil(2),
        }
    }

    pub fn is_empty(&self) -> bool {
        self.end < self.start
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Header {
    /// What the console is called in it: "SEGA GENESIS", "SEGA MEGA DRIVE".
    pub system: String,
    /// The title for sale abroad, or the one for Japan where that's blank
    /// and this one is in plain letters.
    pub title: String,
    /// The product code: "GM 00001009-00".
    pub serial: String,
    /// The checksum the header gives, and the one the ROM adds up to.
    pub checksum: u16,
    pub computed: u16,
    pub regions: Regions,
    /// The controllers and other devices it names: "J" a three-button
    /// pad, "6" a six-button one, "4" a tap, "M" a mouse.
    pub devices: String,
    pub ram: Option<Ram>,
    /// Whether a copier's header came before the game.
    pub smd: bool,
    /// How long the game is, without a copier's header.
    pub size: usize,
}

impl Header {
    /// Read a game's header, from the file as it is or as a copier wrote
    /// it. `None` if it's too short to have one.
    pub fn parse(file: &[u8]) -> Option<Header> {
        let rom = plain(file);
        let h = rom.get(0x100..0x200)?;
        let text = |from: usize, to: usize| {
            let s: String = h[from - 0x100..to - 0x100]
                .iter()
                .map(|&b| {
                    if (0x20..0x7F).contains(&b) {
                        b as char
                    } else {
                        ' '
                    }
                })
                .collect();
            s.split_whitespace().collect::<Vec<_>>().join(" ")
        };
        let word = |at: usize| u16::from_be_bytes([h[at - 0x100], h[at - 0xFF]]);
        let long = |at: usize| (word(at) as u32) << 16 | word(at + 2) as u32;
        let abroad = text(0x150, 0x180);
        // A title for Japan is often in Shift-JIS, which this can't show.
        let japan_is_plain = h[0x20..0x50].iter().all(|b| (0x20..0x7F).contains(b));
        let title = if abroad.is_empty() && japan_is_plain {
            text(0x120, 0x150)
        } else {
            abroad
        };
        let ram = (&h[0xB0..0xB2] == b"RA" && h[0xB2] & 0x80 != 0)
            .then(|| Ram {
                start: long(0x1B4) & 0xFF_FFFF,
                end: long(0x1B8) & 0xFF_FFFF,
                battery: h[0xB2] & 0x40 != 0,
                width: match h[0xB2] >> 3 & 3 {
                    2 => Width::Even,
                    3 => Width::Odd,
                    _ => Width::Words,
                },
            })
            .filter(|r| !r.is_empty());
        Some(Header {
            system: text(0x100, 0x110),
            title,
            serial: text(0x180, 0x18E),
            checksum: word(0x18E),
            computed: checksum(&rom),
            regions: regions(&h[0xF0..0xF3]),
            devices: text(0x190, 0x1A0),
            ram,
            smd: is_smd(file),
            size: rom.len(),
        })
    }

    /// Whether the ROM adds up to what its header says.
    pub fn valid(&self) -> bool {
        self.checksum == self.computed
    }

    /// The product code alone, as lists of games have it: "GM T-081326
    /// -00" is "T-081326", without the kind of product before it and the
    /// revision after.
    pub fn product(&self) -> &str {
        let mut words = self.serial.split(' ');
        let first = words.next().unwrap_or_default();
        let code = if first.len() == 2 && first.bytes().all(|b| b.is_ascii_alphabetic()) {
            words.next().unwrap_or_default()
        } else {
            first
        };
        match code.len().checked_sub(3) {
            Some(cut) if code.len() > 8 && code.as_bytes()[cut] == b'-' => &code[..cut],
            _ => code,
        }
    }

    /// Whether Sega's name is where the boot ROM looks for it.
    pub fn licensed(&self) -> bool {
        self.system.starts_with("SEGA")
    }
}

/// The checksum games check themselves by: every 16-bit word after the
/// header, added up.
fn checksum(rom: &[u8]) -> u16 {
    rom.get(0x200..)
        .unwrap_or_default()
        .chunks(2)
        .fold(0u16, |sum, w| {
            sum.wrapping_add(u16::from_be_bytes([w[0], w.get(1).copied().unwrap_or(0)]))
        })
}

/// The header's three region bytes. Early games give letters (`J`, `U`,
/// `E`); later ones a single hexadecimal digit, a bit for each: 1 Japan,
/// 4 the Americas, 8 Europe. `E` is always the letter.
fn regions(bytes: &[u8]) -> Regions {
    let mut r = Regions::default();
    for &b in bytes {
        match b.to_ascii_uppercase() {
            b'J' | b'K' => r.japan = true,
            b'U' => r.americas = true,
            b'E' => r.europe = true,
            c @ (b'0'..=b'9' | b'A'..=b'F') => {
                let bits = (c as char).to_digit(16).unwrap_or(0);
                r.japan |= bits & 1 != 0;
                r.americas |= bits & 4 != 0;
                r.europe |= bits & 8 != 0;
            }
            _ => {}
        }
    }
    r
}

/// Whether a file is a game as a copier wrote it: its header's two marks,
/// and whole blocks after it.
pub fn is_smd(file: &[u8]) -> bool {
    file.len() > SMD_HEADER
        && (file.len() - SMD_HEADER).is_multiple_of(SMD_BLOCK)
        && file[8] == 0xAA
        && file[9] == 0xBB
        && !has_name(file)
}

fn has_name(rom: &[u8]) -> bool {
    rom.get(0x100..0x104) == Some(b"SEGA") || rom.get(0x101..0x105) == Some(b"SEGA")
}

/// A game's bytes in the order the cartridge has them: a copier's header
/// dropped and its halves put back together. This is what No-Intro
/// hashes, and what the console sees.
pub fn plain(file: &[u8]) -> Cow<'_, [u8]> {
    if !is_smd(file) {
        return Cow::Borrowed(file);
    }
    let mut rom = vec![0; file.len() - SMD_HEADER];
    for (block, out) in file[SMD_HEADER..]
        .chunks(SMD_BLOCK)
        .zip(rom.chunks_mut(SMD_BLOCK))
    {
        let (odd, even) = block.split_at(SMD_BLOCK / 2);
        for (i, pair) in out.chunks_mut(2).enumerate() {
            pair[0] = even[i];
            pair[1] = odd[i];
        }
    }
    Cow::Owned(rom)
}

/// Whether a 68000 could start from the file's first eight bytes: a stack
/// in the console's memory or left at nothing, and a program that begins
/// on an even address inside the file, past the vectors.
fn starts(rom: &[u8]) -> bool {
    let Some(v) = rom.get(..8) else { return false };
    let stack = u32::from_be_bytes([v[0], v[1], v[2], v[3]]);
    let start = u32::from_be_bytes([v[4], v[5], v[6], v[7]]) as usize;
    (stack >> 24 == 0 || stack >> 24 == 0xFF)
        && start.is_multiple_of(2)
        && (0x100..rom.len()).contains(&start)
}

/// Whether a file with a name that says nothing (`.bin`, which a disc's
/// track has too) is a Genesis cartridge: a file no longer than one, with
/// Sega's name where the boot ROM looks for it, or (for the games sold
/// before consoles looked, some of Electronic Arts' and the unlicensed)
/// with a start a 68000 could take. Not a Sega CD's disc or a 32X game,
/// which carry the same words.
pub fn is_cartridge(file: &[u8]) -> bool {
    let rom = plain(file);
    if rom.len() < 0x200
        || rom.len() > 16 << 20
        || rom.starts_with(b"SEGADISC")
        || rom.starts_with(b"SEGABOOT")
        || is_32x(&rom)
    {
        return false;
    }
    has_name(&rom) || starts(&rom)
}

/// Whether a cartridge is a 32X game's: by the code Sega had every one
/// carry, which says what it is, or by the header's first words. Some have
/// only the one, and *Star Wars Arcade* only the other.
pub fn is_32x(file: &[u8]) -> bool {
    let rom = plain(file);
    rom.get(0x3C0..).is_some_and(|r| r.starts_with(b"MARS CHECK MODE")) || rom.get(0x100..).is_some_and(|r| r.starts_with(b"SEGA 32X"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn game() -> Vec<u8> {
        let mut rom = vec![0u8; 0x8000];
        let mut put = |at: usize, s: &[u8]| rom[at..at + s.len()].copy_from_slice(s);
        put(0x100, b"SEGA GENESIS    ");
        put(0x120, &[b' '; 0x60]);
        put(0x120, b"TESUTO");
        put(0x150, b"A  TEST   GAME");
        put(0x180, b"GM 00001234-00");
        put(0x190, b"J6              ");
        put(0x1B0, b"RA\xF8\x20\x00\x20\x00\x01\x00\x20\x3F\xFF");
        put(0x1F0, b"JUE");
        put(0x200, &[0x12, 0x34, 0x00, 0x01]);
        put(0x7FFE, &[0xFF, 0xFF]);
        put(0x18E, &0x1234u16.to_be_bytes());
        rom
    }

    /// As the copier split it: a header, then each 16 KB as odd bytes and
    /// even bytes.
    fn smd(rom: &[u8]) -> Vec<u8> {
        let mut file = vec![0u8; SMD_HEADER];
        file[0] = (rom.len() / SMD_BLOCK) as u8;
        file[1] = 3;
        file[8] = 0xAA;
        file[9] = 0xBB;
        for block in rom.chunks(SMD_BLOCK) {
            file.extend(block.iter().skip(1).step_by(2));
            file.extend(block.iter().step_by(2));
        }
        file
    }

    #[test]
    fn a_header_is_read() {
        let h = Header::parse(&game()).unwrap();
        assert_eq!(h.system, "SEGA GENESIS");
        assert_eq!(h.title, "A TEST GAME");
        assert_eq!(h.serial, "GM 00001234-00");
        assert_eq!(h.product(), "00001234");
        let product = |serial: &str| {
            Header {
                serial: serial.to_string(),
                ..h.clone()
            }
            .product()
            .to_string()
        };
        assert_eq!(product("GM T-081326 -00"), "T-081326");
        assert_eq!(product("GM MK-1228 -00"), "MK-1228");
        assert_eq!(product("T-50176"), "T-50176");
        assert_eq!(product(""), "");
        assert_eq!(h.devices, "J6");
        assert_eq!(h.regions.letters(), "JUE");
        assert_eq!((h.checksum, h.computed), (0x1234, 0x1234));
        assert!(h.valid() && h.licensed() && !h.smd);
        let ram = h.ram.unwrap();
        assert_eq!(
            (ram.start, ram.end, ram.battery, ram.width),
            (0x200001, 0x203FFF, true, Width::Odd)
        );
        assert_eq!(ram.len(), 0x2000);
        assert_eq!(h.size, 0x8000);
    }

    #[test]
    fn a_title_for_japan_stands_in_when_its_plain() {
        let mut rom = game();
        rom[0x150..0x180].fill(b' ');
        assert_eq!(Header::parse(&rom).unwrap().title, "TESUTO");
        // Shift-JIS can't be shown, so the file's name will be.
        rom[0x120] = 0x83;
        assert_eq!(Header::parse(&rom).unwrap().title, "");
    }

    #[test]
    fn regions_are_letters_or_a_digit() {
        let of = |s: &[u8; 3]| regions(s).letters();
        assert_eq!(of(b"U  "), "U");
        assert_eq!(of(b"JU "), "JU");
        assert_eq!(of(b"E  "), "E");
        assert_eq!(of(b"4  "), "U");
        assert_eq!(of(b"1  "), "J");
        assert_eq!(of(b"8  "), "E");
        assert_eq!(of(b"A  "), "E");
        assert_eq!(of(b"F\0\0"), "JUE");
        assert_eq!(of(b"   "), "-");
    }

    #[test]
    fn a_copiers_file_is_put_back_in_order() {
        let rom = game();
        let file = smd(&rom);
        assert!(is_smd(&file) && !is_smd(&rom));
        assert_eq!(&*plain(&file), &rom[..]);
        let h = Header::parse(&file).unwrap();
        assert!(h.smd && h.valid());
        assert_eq!((h.title.as_str(), h.size), ("A TEST GAME", 0x8000));
    }

    #[test]
    fn memory_with_no_battery_or_none_at_all() {
        let mut rom = game();
        rom[0x1B2] = 0xA0;
        let ram = Header::parse(&rom).unwrap().ram.unwrap();
        assert!(!ram.battery && ram.width == Width::Words);
        rom[0x1B0..0x1BC].fill(b' ');
        assert_eq!(Header::parse(&rom).unwrap().ram, None);
    }

    #[test]
    fn a_nameless_file_is_a_cartridge_by_segas_name() {
        let rom = game();
        assert!(is_cartridge(&rom) && is_cartridge(&smd(&rom)));
        // A disc's track, a Sega CD's disc and a 32X game aren't.
        assert!(!is_cartridge(&vec![0u8; 0x8000]));
        let mut disc = rom.clone();
        disc[..14].copy_from_slice(b"SEGADISCSYSTEM");
        assert!(!is_cartridge(&disc));
        let mut other = rom.clone();
        other[0x100..0x108].copy_from_slice(b"SEGA 32X");
        assert!(!is_cartridge(&other) && is_32x(&other) && !is_32x(&rom) && !is_32x(b"short"));
        assert!(!is_cartridge(b"short"));
        // With no name it's one by how it starts, which a disc's track,
        // whose first bytes are its sync mark, doesn't.
        let mut early = rom.clone();
        early[0x100..0x110].fill(b' ');
        assert!(!is_cartridge(&early));
        early[..8].copy_from_slice(&[0x00, 0xFF, 0xFE, 0x00, 0x00, 0x00, 0x02, 0x00]);
        assert!(is_cartridge(&early));
        let mut track = vec![0u8; 2352 * 16];
        track[..12].copy_from_slice(&[
            0, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0,
        ]);
        assert!(!is_cartridge(&track));
    }

    #[test]
    fn too_short_for_a_header() {
        assert_eq!(Header::parse(&[0; 0x1FF]), None);
    }
}
