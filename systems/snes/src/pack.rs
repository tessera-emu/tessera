//! The header of a Satellaview memory pack: what a download says of
//! itself, at `7FB0` or `FFB0` in its file.
//!
//! It isn't a cartridge's header. Where a cartridge names its chip and its
//! save memory, a download says which of the pack's blocks it fills, how
//! many more times it may be started, the day it was sent, and whether it
//! runs from the pack or is copied to the BS-X cartridge's memory first.
//! The layout is fullsnes's ("SNES Cart Satellaview FLASH File Header").
//!
//! A pack holds as many downloads as fit, each in blocks of its own, which
//! needn't be next to each other: the header is in a download's first
//! block, and its flags say which blocks are the rest.

use crate::Map;

/// From the maker's code to the last byte of the checksum.
const LEN: usize = 0x30;
/// A block of a pack, which the header's flags count in.
pub const BLOCK: usize = 0x2_0000;

/// A download's header.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PackHeader {
    /// Up to 16 letters. Empty where it is in Shift-JIS, which isn't read.
    pub title: String,
    /// The maker's two letters.
    pub maker: String,
    /// Whether it is a script for the BS-X cartridge to run, and not a
    /// program for the console.
    pub script: bool,
    /// The pack's blocks of 128 KiB it fills, a bit each, the first lowest.
    pub blocks: u32,
    /// How many more times it may be started; `None` for as often as
    /// wanted.
    pub starts: Option<u32>,
    /// The day it was sent: month (1 to 12) and day.
    pub month: u8,
    pub day: u8,
    pub map: Map,
    /// Whether it asks for the faster of the memory's two speeds.
    pub fast: bool,
    /// A SoundLink game, which kept the receiver on for its voices.
    pub sound_link: bool,
    /// Whether it is copied to the BS-X cartridge's memory and run there,
    /// not from the pack.
    pub to_psram: bool,
    /// Whether the broadcaster's opening is left out.
    pub skip_intro: bool,
    /// Whether the checksum is that of its blocks.
    pub valid: bool,
    /// Where in the pack's file the header is.
    pub at: usize,
}

impl PackHeader {
    /// Read the header of the first download in a pack's `file`. `None`
    /// if nothing in it looks like one.
    pub fn parse(file: &[u8]) -> Option<Self> {
        (0..file.len().div_ceil(BLOCK)).find_map(|block| Self::at_block(file, block))
    }

    /// Every download in a pack's `file`, in the order of their first
    /// blocks.
    pub fn all(file: &[u8]) -> Vec<Self> {
        (0..file.len().div_ceil(BLOCK)).filter_map(|block| Self::at_block(file, block)).collect()
    }

    /// The header of the download that starts in a block of the pack, if
    /// one does.
    fn at_block(file: &[u8], block: usize) -> Option<Self> {
        let (score, at, map) = [(0x7FB0, Map::LoRom), (0xFFB0, Map::HiRom)]
            .into_iter()
            .filter_map(|(at, map)| Some((score(file, block * BLOCK + at, map)?, block * BLOCK + at, map)))
            // The first of equals: LoROM, the commoner.
            .rev()
            .max_by_key(|c| c.0)?;
        if score < 5 {
            return None;
        }
        let h = &file[at..at + LEN];
        let blocks = u32::from_le_bytes([h[0x20], h[0x21], h[0x22], h[0x23]]);
        // A download's header is in the first of its own blocks.
        if block != 0 && blocks.trailing_zeros() as usize != block {
            return None;
        }
        let starts = u16::from_le_bytes([h[0x24], h[0x25]]);
        let kind = h[0x29];
        Some(Self {
            title: title(&h[0x10..0x20]),
            maker: h[..2].iter().filter(|b| b.is_ascii_graphic()).map(|&b| b as char).collect(),
            script: h[2..6] == [0, 1, 0, 0],
            blocks,
            starts: (starts & 0x8000 != 0).then(|| (starts & 0x7FFF).count_ones()),
            month: h[0x26] >> 4,
            day: h[0x27] >> 3,
            map,
            fast: h[0x28] & 0x10 != 0,
            sound_link: kind & 0x10 == 0,
            to_psram: kind >> 5 & 3 == 1,
            skip_intro: kind & 0x80 != 0,
            valid: sums(h) == Some(checksum(file, at, blocks)),
            at,
        })
    }
}

/// How much the 48 bytes at `at` look like a download's header wired as
/// `map`. `None` if the file is too short to have one there.
fn score(file: &[u8], at: usize, map: Map) -> Option<i32> {
    let h = file.get(at..at + LEN)?;
    let mut score = 0;
    // The one byte that is always the same.
    if h[0x2A] == 0x33 {
        score += 2;
    }
    // The wiring it names is the wiring that would put it here.
    let wants = if map == Map::LoRom { 0x20 } else { 0x21 };
    if h[0x28] & 0xEF == wants {
        score += 2;
    }
    if let Some(sum) = sums(h) {
        score += 2;
        let blocks = u32::from_le_bytes([h[0x20], h[0x21], h[0x22], h[0x23]]);
        if sum == checksum(file, at, blocks) {
            score += 4;
        }
    }
    if h[6..0x10].iter().all(|&b| b == 0) {
        score += 1;
    }
    // A month there is.
    if (1..=12).contains(&(h[0x26] >> 4)) && h[0x26] & 15 == 0 {
        score += 1;
    }
    Some(score)
}

/// The header's checksum, if its complement beside it agrees.
fn sums(h: &[u8]) -> Option<u16> {
    let complement = u16::from_le_bytes([h[0x2C], h[0x2D]]);
    let sum = u16::from_le_bytes([h[0x2E], h[0x2F]]);
    (sum ^ complement == 0xFFFF).then_some(sum)
}

/// A download's checksum: every byte of its `blocks` but the header's own
/// 48, which is where it differs from a cartridge's. Flags that name none
/// of the file's blocks are taken as all of them.
pub fn checksum(file: &[u8], at: usize, blocks: u32) -> u16 {
    let count = file.len().div_ceil(BLOCK).min(32);
    let within = blocks & (u32::MAX >> (32 - count));
    let mine = |block: usize| within == 0 || within >> block & 1 != 0;
    let all = file.chunks(BLOCK).enumerate().filter(|&(block, _)| mine(block)).flat_map(|(_, bytes)| bytes).fold(0u16, |sum, &b| sum.wrapping_add(b as u16));
    file[at..at + LEN].iter().fold(all, |sum, &b| sum.wrapping_sub(b as u16))
}

/// A title in ASCII and half-width katakana, to its padding. Empty if any
/// of it is something else: Shift-JIS, which most downloads use.
fn title(bytes: &[u8]) -> String {
    let end = bytes.iter().rposition(|&b| b != 0 && b != 0x20).map_or(0, |i| i + 1);
    bytes[..end]
        .iter()
        .map(|&b| match b {
            0x20..=0x7E => Some(b as char),
            0xA1..=0xDF => char::from_u32(0xFF61 + (b as u32 - 0xA1)),
            _ => None,
        })
        .collect::<Option<String>>()
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A megabyte of pack with a header at `at`.
    fn pack(at: usize, map: u8, kind: u8) -> Vec<u8> {
        let mut file: Vec<u8> = (0..0x10_0000u32).map(|i| ((i * 7) >> 3) as u8).collect();
        let h = &mut file[at..at + LEN];
        h.fill(0);
        h[..2].copy_from_slice(b"01");
        h[0x10..0x1A].copy_from_slice(b"BS TEST   ");
        h[0x1A..0x20].fill(0x20);
        h[0x20..0x24].copy_from_slice(&0xFFu32.to_le_bytes());
        h[0x24..0x26].copy_from_slice(&0x8007u16.to_le_bytes());
        h[0x26] = 0x90;
        h[0x27] = 12 << 3;
        h[0x28] = map;
        h[0x29] = kind;
        h[0x2A] = 0x33;
        h[0x2B] = 2;
        let sum = checksum(&file, at, 0xFF);
        file[at + 0x2C..at + 0x2E].copy_from_slice(&(sum ^ 0xFFFF).to_le_bytes());
        file[at + 0x2E..at + 0x30].copy_from_slice(&sum.to_le_bytes());
        file
    }

    #[test]
    fn a_download_says_what_it_is() {
        let h = PackHeader::parse(&pack(0x7FB0, 0x20, 0x30)).unwrap();
        assert_eq!((h.title.as_str(), h.maker.as_str(), h.map, h.fast), ("BS TEST", "01", Map::LoRom, false));
        assert_eq!((h.blocks, h.starts, h.month, h.day), (0xFF, Some(3), 9, 12));
        assert_eq!((h.sound_link, h.to_psram, h.skip_intro, h.script, h.valid), (false, true, false, false, true));
    }

    #[test]
    fn its_header_is_found_at_either_place() {
        let h = PackHeader::parse(&pack(0xFFB0, 0x31, 0x80)).unwrap();
        assert_eq!((h.map, h.fast, h.sound_link, h.to_psram, h.skip_intro), (Map::HiRom, true, true, false, true));
    }

    #[test]
    fn a_changed_file_has_the_wrong_checksum() {
        let mut file = pack(0x7FB0, 0x20, 0x10);
        file[0x1234] ^= 1;
        assert!(!PackHeader::parse(&file).unwrap().valid);
        // The header's own bytes aren't in the sum.
        let mut file = pack(0x7FB0, 0x20, 0x10);
        file[0x7FB0 + 0x24] = 0;
        assert!(PackHeader::parse(&file).unwrap().valid);
    }

    #[test]
    fn a_pack_holds_more_than_one_download() {
        // The first in blocks 0 and 1, the second in 2 and 5.
        let mut file = pack(0x7FB0, 0x20, 0x30);
        let write = |file: &mut Vec<u8>, at: usize, blocks: u32| {
            file[at + 0x20..at + 0x24].copy_from_slice(&blocks.to_le_bytes());
            let sum = checksum(file, at, blocks);
            file[at + 0x2C..at + 0x2E].copy_from_slice(&(sum ^ 0xFFFF).to_le_bytes());
            file[at + 0x2E..at + 0x30].copy_from_slice(&sum.to_le_bytes());
        };
        let second = 2 * BLOCK + 0xFFB0;
        let first: Vec<u8> = file[0x7FB0..0x7FB0 + LEN].to_vec();
        file[second..second + LEN].copy_from_slice(&first);
        file[second + 0x28] = 0x21;
        write(&mut file, 0x7FB0, 0b11);
        write(&mut file, second, 0b10_0100);
        let all = PackHeader::all(&file);
        assert_eq!(all.len(), 2);
        assert_eq!((all[0].at, all[0].blocks, all[0].map, all[0].valid), (0x7FB0, 0b11, Map::LoRom, true));
        assert_eq!((all[1].at, all[1].blocks, all[1].map, all[1].valid), (second, 0b10_0100, Map::HiRom, true));
        // A change in a block is its own download's and no other's.
        file[5 * BLOCK + 9] ^= 1;
        let all = PackHeader::all(&file);
        assert_eq!((all[0].valid, all[1].valid), (true, false));
    }

    #[test]
    fn noise_is_no_download() {
        let file: Vec<u8> = (0..0x10_0000u32).map(|i| ((i * 31) >> 2) as u8).collect();
        assert_eq!(PackHeader::parse(&file), None);
        assert_eq!(PackHeader::parse(&[0; 0x100]), None);
    }

    #[test]
    fn a_title_in_shift_jis_is_left_to_the_files_name() {
        assert_eq!(title(&[0x83, 0x58, 0x81, 0x5B, 0x20, 0x20]), "");
        assert_eq!(title(&[0xBD, 0xB0, 0xCA, 0xDF, 0xB0, 0x20, 0x00]), "ｽｰﾊﾟｰ");
    }
}
