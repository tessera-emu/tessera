//! What a cartridge has in its window besides the program: chips that choose
//! the bank another way or answer a question, so that a copy without them
//! stops.
//!
//! How each behaves is from MAME's `bus/neogeo` by S. Smith, David Haywood,
//! Fabio Priuli, iq_132, Razoola and Mr.K, and its PRO-CT0 by cam900; how a
//! `.neo` file is known for what it is, from Geolith by Rupert Carmichael
//! (all BSD-3-Clause, `packaging/licenses/mame.txt` and `geolith.txt`).

use tessera_core::{StateError, StateReader, StateWriter};

use crate::NEO_HEADER;

/// Where the text's tiles past the first 4,096 come from: a game with so many
/// says which 4,096 it means in the picture's memory.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TextBanks {
    None,
    /// For lines of them.
    Lines,
    /// For each.
    Tiles,
}

#[derive(Debug)]
pub enum Guard {
    None,
    /// Fatal Fury 2's PRO-CT0, made to turn sprites' bytes into dots: it
    /// shifts what it's given.
    Shifter(u32),
    /// The King of Fighters '98 has something else in its header when asked.
    Header(u8),
    /// Metal Slug X reads a table a bit at a time.
    Bits {
        command: u16,
        count: u16,
    },
    /// NEO-SMA: the bank's number is scrambled, and there are random numbers.
    Sma {
        kind: &'static Sma,
        random: u16,
    },
    /// NEO-PVC: 8 KB of memory, which turns colors around and has the bank.
    Pvc(Box<[u16; 0x1000]>),
    /// Jockey Grand Prix: 8 KB that a battery keeps.
    Memory(Box<[u16; 0x1000]>),
}

pub struct Sma {
    /// Where the bank is written, and the bits of it, lowest first.
    bank: u32,
    order: [u8; 6],
    /// Where a random number is.
    random: [u32; 2],
    /// Where each bank is, in units of 2 KB.
    places: &'static [u16],
}

impl std::fmt::Debug for Sma {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        write!(f, "{:X}", self.bank)
    }
}

const FIRST_RANDOM: u16 = 0x2345;
const MB: usize = 1 << 20;

/// What the cartridge in `image`, a `.neo` file, has.
pub fn of(image: &[u8]) -> (Guard, TextBanks) {
    let number = |at: usize| u32::from_le_bytes(image[at..at + 4].try_into().unwrap());
    let size = number(4) as usize;
    // A byte of the program as the 68000 sees it: the file has words turned
    // around.
    let byte = |at: usize| image.get(NEO_HEADER + (at ^ 1)).copied().unwrap_or(0);
    let sma = |kind| Guard::Sma {
        kind,
        random: FIRST_RANDOM,
    };
    let pvc = || Guard::Pvc(Box::new([0; 0x1000]));
    // The ones without NEO-SMA have five megabytes, and a plain bank.
    let scrambled = size > 5 * MB;
    match number(40) {
        0x008 => (Guard::Memory(Box::new([0; 0x1000])), TextBanks::None),
        0x047 | 0x052 => (Guard::Shifter(0), TextBanks::None),
        0x242 => (Guard::Header(0), TextBanks::None),
        0x250 => {
            let (command, count) = (0, 0);
            (Guard::Bits { command, count }, TextBanks::None)
        }
        0x151 | 0x251 if scrambled => (sma(&KOF99), TextBanks::None),
        0x253 => match byte(0xC_0000 + 0x3_E481) {
            0x9F => (sma(&GAROUH), TextBanks::Lines),
            0x41 => (sma(&GAROU), TextBanks::Lines),
            _ => (Guard::None, TextBanks::None),
        },
        0x256 if !scrambled => (Guard::None, TextBanks::Lines),
        0x256 if byte(0x141) == 0x33 => (sma(&MSLUG3A), TextBanks::Lines),
        0x256 => (sma(&MSLUG3), TextBanks::Lines),
        0x257 if scrambled => (sma(&KOF2000), TextBanks::Tiles),
        0x257 | 0x266 => (Guard::None, TextBanks::Tiles),
        // Metal Slug 4 Plus hasn't any.
        0x263 if byte(0x809) != 0x0C => (Guard::None, TextBanks::Lines),
        0x268 if byte(0x267) == 0x4F => (pvc(), TextBanks::None),
        0x269 if byte(0x2F8F) == 0xC0 => (pvc(), TextBanks::Tiles),
        0x271 => (pvc(), TextBanks::Tiles),
        _ => (Guard::None, TextBanks::None),
    }
}

impl Guard {
    /// As from power-on.
    pub fn reset(&mut self) {
        if let Guard::Sma { random, .. } = self {
            *random = FIRST_RANDOM;
        }
    }

    /// What the window has at `addr` instead of the program. Some change for
    /// having been read.
    pub fn read(&mut self, addr: u32, program: impl Fn(u32) -> u16, ram: &[u8]) -> Option<u16> {
        match self {
            Guard::None | Guard::Header(_) => None,
            Guard::Shifter(held) => Some(shifted_out(*held, addr).into()),
            Guard::Bits { command, count } if (0x2F_FFE0..0x2F_FFF0).contains(&addr) => {
                let bit = |n: u16| {
                    let at = 0xD_EDD2 + u32::from(n >> 3 & 0xFFF);
                    program(at & !1).to_be_bytes()[at as usize & 1] >> (!n & 7) & 1
                };
                Some(u16::from(match *command {
                    1 => {
                        *count = count.wrapping_add(1);
                        bit(count.wrapping_sub(1))
                    }
                    0xFFF => bit(u16::from_be_bytes([ram[0xF00A], ram[0xF00B]]).wrapping_sub(1)),
                    _ => 0,
                }))
            }
            Guard::Sma { .. } if addr == 0x2F_E446 => Some(0x9A37),
            Guard::Sma { kind, random } if kind.random.contains(&addr) => {
                let was = *random;
                // Bits 2, 3, 5, 6, 7, 11, 12 and 15 make the next.
                *random = was << 1 | ((was & 0x98EC).count_ones() & 1) as u16;
                Some(was)
            }
            Guard::Pvc(memory) if addr >= 0x2F_E000 => Some(memory[addr as usize >> 1 & 0xFFF]),
            Guard::Memory(memory) if addr < 0x20_2000 => Some(memory[addr as usize >> 1 & 0xFFF]),
            _ => None,
        }
    }

    /// A word written to the window, or the half of it that `half` has.
    /// Gives where the bank moves to, if it does.
    pub fn write(&mut self, addr: u32, value: u16, half: u16) -> Option<Bank> {
        let plain = (addr >= 0x2F_FFF0).then_some(Bank::Number(value as u8));
        let at = addr as usize >> 1 & 0xFFF;
        let put = |word: &mut u16| *word = *word & !half | value & half;
        match self {
            Guard::None => plain,
            Guard::Shifter(held) => {
                shift_in(held, addr, value);
                None
            }
            Guard::Header(state) => {
                if addr == 0x20_AAAA && matches!(value, 0x90 | 0xF0) {
                    *state = value as u8;
                }
                plain
            }
            Guard::Bits { command, count } => {
                match addr {
                    0x2F_FFE0 => *command = 0,
                    0x2F_FFE2 | 0x2F_FFE4 => *command |= value,
                    0x2F_FFEA => (*command, *count) = (0, 0),
                    _ => {}
                }
                plain
            }
            Guard::Sma { kind, .. } => (addr == kind.bank).then(|| {
                let bits = kind.order.iter().enumerate();
                let bank = bits.fold(0, |bank, (i, bit)| {
                    bank | usize::from(value >> bit & 1) << i
                });
                let place = kind.places.get(bank).copied().unwrap_or(0);
                Bank::At(MB as u32 + u32::from(place) * 0x800)
            }),
            Guard::Pvc(memory) if addr >= 0x2F_E000 => {
                put(&mut memory[at]);
                match at {
                    0xFF0 => unpack(memory),
                    0xFF4 | 0xFF5 => pack(memory),
                    0xFF8.. => {
                        let bank = u32::from(memory[0xFF8] >> 8) | u32::from(memory[0xFF9]) << 8;
                        memory[0xFF8] = memory[0xFF8] & 0xFE00 | 0xA0;
                        memory[0xFF9] &= 0x7FFF;
                        return Some(Bank::At(bank.wrapping_add(MB as u32) & 0xFF_FFFE));
                    }
                    _ => {}
                }
                None
            }
            Guard::Pvc(_) => None,
            Guard::Memory(memory) => {
                if addr < 0x20_2000 {
                    put(&mut memory[at]);
                }
                plain
            }
        }
    }

    /// What's in the program's header at $100, if it isn't the program.
    pub fn header(&self) -> Option<[u8; 4]> {
        match self {
            Guard::Header(0x90) => Some([0x00, 0xC2, 0x00, 0xFD]),
            Guard::Header(0xF0) => Some(*b"NEO-"),
            _ => None,
        }
    }

    /// The part a battery keeps.
    pub fn kept(&self) -> Option<&[u16; 0x1000]> {
        match self {
            Guard::Memory(memory) => Some(memory),
            _ => None,
        }
    }

    pub fn kept_mut(&mut self) -> Option<&mut [u16; 0x1000]> {
        match self {
            Guard::Memory(memory) => Some(memory),
            _ => None,
        }
    }

    pub fn save_state(&self, w: &mut StateWriter) {
        match self {
            Guard::None => {}
            Guard::Shifter(held) => w.u32(*held),
            Guard::Header(state) => w.u8(*state),
            Guard::Bits { command, count } => {
                w.u16(*command);
                w.u16(*count);
            }
            Guard::Sma { random, .. } => w.u16(*random),
            Guard::Pvc(memory) | Guard::Memory(memory) => memory.iter().for_each(|v| w.u16(*v)),
        }
    }

    pub fn load_state(&mut self, r: &mut StateReader) -> Result<(), StateError> {
        match self {
            Guard::None => {}
            Guard::Shifter(held) => *held = r.u32()?,
            Guard::Header(state) => *state = r.u8()?,
            Guard::Bits { command, count } => (*command, *count) = (r.u16()?, r.u16()?),
            Guard::Sma { random, .. } => *random = r.u16()?,
            Guard::Pvc(memory) | Guard::Memory(memory) => {
                for word in memory.iter_mut() {
                    *word = r.u16()?;
                }
            }
        }
        Ok(())
    }
}

/// Where the window goes: to a megabyte by its number, or to a place.
#[derive(Debug, PartialEq, Eq)]
pub enum Bank {
    Number(u8),
    At(u32),
}

/// What PRO-CT0 takes in: the data and the address, unless it's told to
/// shift what it has, every byte by two bits.
fn shift_in(held: &mut u32, addr: u32, value: u16) {
    // The low four of eight lines are every other bit, and the high four.
    let mix = |v: u16| {
        v.to_le_bytes().map(|byte| {
            (0..8).fold(0, |to, i| {
                let bit = if i & 1 == 0 { i / 2 } else { i / 2 + 4 };
                to | (byte >> bit & 1) << i
            })
        })
    };
    let ([a, b], [c, d]) = (mix(value), mix((addr >> 4) as u16));
    *held = match (addr & 2 != 0, addr & 8 != 0) {
        (true, _) => u32::from_le_bytes([a, b, c, d]),
        (false, true) => (*held & 0x3F3F_3F3F) << 2,
        (false, false) => *held >> 2 & 0x3F3F_3F3F,
    };
}

/// The two dots at one end of what it holds: a bit of each from every byte.
fn shifted_out(held: u32, addr: u32) -> u8 {
    let plane = |bit: u32| (0..4).fold(0, |to, i| to | (held >> (i * 8 + bit) & 1) << i) as u8;
    let (mut a, mut b) = if addr & 8 != 0 {
        (plane(7), plane(6))
    } else {
        (plane(0), plane(1))
    };
    if addr & 4 != 0 {
        (a, b) = (b, a);
    }
    a >> 2 | (a & 3) << 2 | (b >> 2) << 4 | (b & 3) << 6
}

/// A color as the picture has it, to one byte for each part.
fn unpack(memory: &mut [u16; 0x1000]) {
    let color = memory[0xFF0];
    let part = |high: u32, low: u32| (color >> high & 0xF) << 1 | color >> low & 1;
    memory[0xFF1] = part(4, 13) << 8 | part(0, 12);
    memory[0xFF2] = (color >> 15) << 8 | part(8, 14);
}

fn pack(memory: &mut [u16; 0x1000]) {
    let (gb, sr) = (memory[0xFF4], memory[0xFF5]);
    let part = |part: u16, high: u32, low: u32| (part >> 1 & 0xF) << high | (part & 1) << low;
    memory[0xFF6] = part(gb, 0, 12) | part(gb >> 8, 4, 13) | part(sr, 8, 14) | (sr >> 8 & 1) << 15;
}

static KOF99: Sma = Sma {
    bank: 0x2F_FFF0,
    order: [14, 6, 8, 10, 12, 5],
    random: [0x2F_FFF8, 0x2F_FFFA],
    places: &[
        0x0, 0x200, 0x400, 0x600, 0x798, 0x998, 0x7E4, 0x9E4, 0x80F, 0xA0F, 0x81A, 0xA1A, 0x82F,
        0xA2F, 0x841, 0xA41, 0x849, 0xA49, 0x852, 0xA52, 0x85D, 0xA5D, 0x863, 0xA63, 0xA9A, 0xAA2,
        0xACE, 0xB25, 0xB11, 0xB03, 0xB33, 0xB29, 0xB30,
    ],
};
static GAROU: Sma = Sma {
    bank: 0x2F_FFC0,
    order: [5, 9, 7, 6, 14, 12],
    random: [0x2F_FFCC, 0x2F_FFF0],
    places: &[
        0x0, 0x200, 0x400, 0x600, 0x500, 0x700, 0x5A0, 0x7A0, 0x5E0, 0x7E0, 0x800, 0xA00, 0x840,
        0xA40, 0x880, 0xA80, 0x930, 0xB30, 0x940, 0xB40, 0x950, 0xB50, 0x960, 0xB60, 0x970, 0xB70,
        0x980, 0xB80, 0x990, 0xB90, 0x9A0, 0xBA0, 0x8B0, 0xAB0, 0x8C0, 0xAC0, 0x8D0, 0xAD0, 0x8E0,
        0xAE0, 0x8F0, 0xAF0, 0x900, 0xB00, 0x910, 0xB10, 0x920, 0xB20, 0xBA0, 0xBB0, 0xBC0, 0xBD0,
        0xBE0, 0xBF0, 0xC00,
    ],
};
static GAROUH: Sma = Sma {
    bank: 0x2F_FFC0,
    order: [4, 8, 14, 2, 11, 13],
    random: [0x2F_FFCC, 0x2F_FFF0],
    places: &[
        0x0, 0x200, 0x400, 0x600, 0x500, 0x700, 0x5A0, 0x7A0, 0x590, 0x790, 0x800, 0xA00, 0x840,
        0xA40, 0x880, 0xA80, 0xB30, 0xD30, 0xB40, 0xD40, 0xB50, 0xD50, 0xB60, 0xD60, 0xB70, 0xD70,
        0xB80, 0xD80, 0xB90, 0xD90, 0xBA0, 0xDA0, 0x8B0, 0xAB0, 0x8C0, 0xAC0, 0x8D0, 0xAD0, 0x8E0,
        0xAE0, 0x8F0, 0xAF0, 0x900, 0xB00, 0x910, 0xB10, 0x920, 0xB20, 0xBB0, 0xDB0, 0xBC0, 0xDC0,
        0xBD0, 0xDD0, 0xDD0,
    ],
};
static MSLUG3: Sma = Sma {
    bank: 0x2F_FFE4,
    order: [14, 12, 15, 6, 3, 9],
    // MAME has none here; no game is known to ask.
    random: [0; 2],
    places: &[
        0x0, 0x40, 0x80, 0xC0, 0xE0, 0x120, 0x160, 0x1A0, 0x1C0, 0x1E0, 0x240, 0x260, 0x280, 0x2A0,
        0x300, 0x320, 0x340, 0x360, 0x3C0, 0x3E0, 0x400, 0x420, 0x480, 0x4A0, 0x4C0, 0x4E0, 0x540,
        0x560, 0x580, 0x5A0, 0x600, 0x620, 0x640, 0x660, 0x6C0, 0x6E0, 0x700, 0x720, 0x780, 0x7A0,
        0x800, 0x820, 0x880, 0x8A0, 0x8C0, 0x8E0, 0x940, 0x960, 0x980,
    ],
};
static MSLUG3A: Sma = Sma {
    bank: 0x2F_FFE4,
    order: [15, 3, 1, 6, 12, 11],
    // MAME has none here; no game is known to ask.
    random: [0; 2],
    places: &[
        0x0, 0x60, 0x80, 0xE0, 0x100, 0x140, 0x180, 0x1C0, 0x1E0, 0x200, 0x260, 0x280, 0x2A0,
        0x2C0, 0x320, 0x340, 0x360, 0x380, 0x3E0, 0x400, 0x420, 0x440, 0x4A0, 0x4C0, 0x4E0, 0x500,
        0x560, 0x580, 0x5A0, 0x5C0, 0x620, 0x640, 0x660, 0x680, 0x6E0, 0x700, 0x720, 0x740, 0x7A0,
        0x7C0, 0x800, 0x820, 0x880, 0x8A0, 0x8C0, 0x8E0, 0x940, 0x960, 0x980,
    ],
};
static KOF2000: Sma = Sma {
    bank: 0x2F_FFEC,
    order: [15, 14, 7, 3, 10, 5],
    random: [0x2F_FFD8, 0x2F_FFDA],
    places: &[
        0x0, 0x200, 0x400, 0x600, 0x7EF, 0x9EF, 0x7FF, 0x9FF, 0x80F, 0xA0F, 0x81F, 0xA1F, 0x82D,
        0xA2D, 0x83B, 0xA3B, 0x848, 0xA48, 0xA47, 0xC47, 0xA4C, 0xC4C, 0xA50, 0xC50, 0xA54, 0xC54,
        0xA57, 0xC57, 0xA5A, 0xC5A, 0xA5D, 0xC5D, 0xC30, 0xC32, 0xC34, 0xC35,
    ],
};

#[cfg(test)]
mod tests {
    use super::*;

    fn guard(number: u32, size: usize) -> Guard {
        let mut image = vec![0; NEO_HEADER + 0x300];
        image[4..8].copy_from_slice(&(size as u32).to_le_bytes());
        image[40..44].copy_from_slice(&number.to_le_bytes());
        image[NEO_HEADER + 0x266] = 0x4F;
        of(&image).0
    }

    #[test]
    fn sma_has_random_numbers_and_a_scrambled_bank() {
        let mut sma = guard(0x251, 9 * MB);
        let mut read = |addr| sma.read(addr, |_| 0, &[]);
        assert_eq!(read(0x2F_E446), Some(0x9A37));
        assert_eq!(
            [(); 3].map(|()| read(0x2F_FFF8).unwrap()),
            [0x2345, 0x468A, 0x8D14]
        );
        assert_eq!(read(0x2F_FFF0), None);
        // Bank 4's only bit is written as bit 8.
        assert_eq!(
            sma.write(0x2F_FFF0, 1 << 8, 0xFFFF),
            Some(Bank::At(0x4C_C000))
        );
        assert_eq!(sma.write(0x2F_FFF2, 1 << 8, 0xFFFF), None);
        // Without the chip, the same game has a plain bank.
        assert_eq!(
            guard(0x251, 5 * MB).write(0x2F_FFF0, 2, 0xFFFF),
            Some(Bank::Number(2))
        );
    }

    #[test]
    fn pvc_turns_colors_around_and_has_the_bank() {
        let mut pvc = guard(0x268, 8 * MB);
        for color in [0x1234, 0x8F0F, 0x7ABC, 0xFFFF] {
            pvc.write(0x2F_FFE0, color, 0xFFFF);
            let parts = [0x2F_FFE2, 0x2F_FFE4].map(|a| pvc.read(a, |_| 0, &[]).unwrap());
            pvc.write(0x2F_FFE8, parts[0], 0xFFFF);
            pvc.write(0x2F_FFEA, parts[1], 0xFFFF);
            assert_eq!(pvc.read(0x2F_FFEC, |_| 0, &[]), Some(color));
        }
        assert_eq!(
            pvc.write(0x2F_FFF2, 0x0012, 0xFFFF),
            Some(Bank::At(0x10_1200))
        );
        assert_eq!(
            pvc.write(0x2F_FFF0, 0x3400, 0xFF00),
            Some(Bank::At(0x10_1234))
        );
        assert_eq!(pvc.read(0x2F_FFF0, |_| 0, &[]), Some(0x34A0));
    }

    #[test]
    fn metal_slug_x_reads_its_table_by_the_bit() {
        let mut bits = guard(0x250, 5 * MB);
        bits.write(0x2F_FFE2, 1, 0xFFFF);
        let mut read = || bits.read(0x2F_FFE0, |_| 0xA5F0, &[]).unwrap();
        assert_eq!([(); 8].map(|()| read()), [1, 0, 1, 0, 0, 1, 0, 1]);
    }

    /// Two of Fatal Fury 2's questions, and what the real chip says.
    #[test]
    fn pro_ct0_answers_fatal_fury_2() {
        let mut chip = guard(0x047, MB);
        for (question, value, at, answers) in [
            (0x25_6782, 0x1234, 0x23_6000, [0xF0, 0x5A, 0x36, 0x01]),
            (0x24_2812, 0x1824, 0x23_600C, [0x18, 0x24, 0x42, 0x81]),
        ] {
            chip.write(question, value, 0xFFFF);
            for answer in answers {
                assert_eq!(chip.read(at, |_| 0, &[]), Some(answer));
                chip.write(at, 0x2020, 0xFF);
            }
        }
    }
}
