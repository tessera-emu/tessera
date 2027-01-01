//! Puts right what the later cartridges scrambled, as a game loads.
//!
//! From 1998 on, chips on the cartridge unscrambled what the console read:
//! - a program chip (an Altera, NEO-SMA, NEO-PVC or a few crossed wires),
//! - NEO-CMC 042 and 050 the sprites, which the text is at the end of, and
//!   050 the sound program too,
//! - NEO-PCM2 the samples.
//!
//! How each does is from MAME's `bus/neogeo` by S. Smith, David Haywood and
//! Fabio Priuli, with Razoola and Mr.K, under the BSD-3-Clause license
//! (`packaging/licenses/mame.txt`).

mod tables;

use tables::{CMC42, CMC50, SOUND_0, SOUND_8, Tables};

const MB: usize = 1 << 20;

/// A cartridge's parts, as a `.neo` file has them.
pub struct Parts<'a> {
    pub program: &'a mut [u8],
    pub text: &'a mut [u8],
    pub sound: &'a mut [u8],
    pub samples: &'a mut [u8],
    pub sprites: &'a mut [u8],
}

enum Program {
    Plain,
    Kof98,
    Sma(&'static Sma),
    Pvc(&'static Pvc),
    /// Blocks of 512 KB from the first number of them on, in another order.
    Blocks(usize, &'static [u8]),
}

enum Samples {
    Plain,
    /// The halves of every so many bytes change places.
    Halves(usize),
    Mixed(&'static Mix),
}

struct Kind {
    program: Program,
    /// The sprites' chip, and the game's key for it.
    sprites: (&'static Tables, u8),
    /// The text has a chip of its own.
    own_text: bool,
    samples: Samples,
}

/// What `board` scrambles, or `None` if it isn't known. The names are the
/// ones MAME's list has.
fn kind(board: &str) -> Option<Kind> {
    use Program::{Blocks, Plain};
    let cmc42 = |key, program| (program, (&CMC42, key), Samples::Plain);
    let cmc50 = |key, program, samples| (program, (&CMC50, key), samples);
    let (program, sprites, samples) = match board {
        "cmc42_zupapa" => cmc42(0xBD, Plain),
        "cmc42_mslug3h" => cmc42(0xAD, Plain),
        "cmc42_ganryu" => cmc42(0x07, Plain),
        "cmc42_s1945p" => cmc42(0x05, Plain),
        "cmc42_preisle2" => cmc42(0x9F, Plain),
        "cmc42_bangbead" => cmc42(0xF8, Plain),
        "cmc42_nitd" => cmc42(0xFF, Plain),
        "cmc42_sengoku3" => cmc42(0xFE, Plain),
        "cmc42_kof99k" => cmc42(0x00, Plain),
        "sma_kof99" => cmc42(0x00, Program::Sma(&KOF99)),
        "sma_garou" => cmc42(0x06, Program::Sma(&GAROU)),
        "sma_garouh" => cmc42(0x06, Program::Sma(&GAROUH)),
        "sma_mslug3" => cmc42(0xAD, Program::Sma(&MSLUG3)),
        "sma_mslug3a" => cmc42(0xAD, Program::Sma(&MSLUG3A)),
        "sma_kof2k" => cmc50(0x00, Program::Sma(&KOF2000), Samples::Plain),
        "cmc50_kof2000n" => cmc50(0x00, Plain, Samples::Plain),
        "cmc50_kof2001" => cmc50(0x1E, Plain, Samples::Plain),
        "cmc50_jockeygp" => cmc50(0xAC, Plain, Samples::Plain),
        "pcm2_mslug4" | "pcm2_ms4p" => cmc50(0x31, Plain, Samples::Halves(8)),
        "pcm2_rotd" => cmc50(0x3F, Plain, Samples::Halves(16)),
        "pcm2_pnyaa" => cmc50(0x2E, Plain, Samples::Halves(4)),
        "k2k2_kof2k2" | "k2k2_kf2k2p" => {
            cmc50(0xEC, Blocks(2, &KOF2002), Samples::Mixed(&MIXES[0]))
        }
        "k2k2_matrim" => cmc50(0x6A, Blocks(2, &KOF2002), Samples::Mixed(&MIXES[1])),
        "k2k2_samsh5" => cmc50(0x0F, Blocks(0, &SAMSHO5), Samples::Mixed(&MIXES[4])),
        "k2k2_sams5s" => cmc50(0x0D, Blocks(0, &SAMSH5SP), Samples::Mixed(&MIXES[6])),
        "pvc_mslug5" => cmc50(0x19, Program::Pvc(&MSLUG5), Samples::Mixed(&MIXES[2])),
        "pvc_svc" => cmc50(0x57, Program::Pvc(&SVC), Samples::Mixed(&MIXES[3])),
        "pvc_kf2k3" => cmc50(0x9D, Program::Pvc(&KOF2003), Samples::Mixed(&MIXES[5])),
        "pvc_kf2k3h" => cmc50(0x9D, Program::Pvc(&KOF2003H), Samples::Mixed(&MIXES[5])),
        _ => return None,
    };
    Some(Kind {
        program,
        sprites,
        own_text: matches!(board, "pcm2_ms4p" | "k2k2_kf2k2p"),
        samples,
    })
}

/// Puts a game's parts right for the `board` it has; `false` if that isn't
/// known, or the parts aren't the size they are on it.
pub fn unscramble(board: &str, parts: Parts) -> bool {
    match board {
        // Nothing's scrambled, but the cartridge answers questions.
        "" | "rom_mvs" | "rom_fatfur2" | "rom_mslugx" => return true,
        "rom_kof98" => return program(&Program::Kof98, parts.program),
        _ => {}
    }
    let Some(kind) = kind(board) else {
        return false;
    };
    if !program(&kind.program, parts.program) {
        return false;
    }
    // Both the sprites' chip and the sound's are found by their sizes' mask.
    let (words, rest) = parts.sprites.as_chunks::<4>();
    let whole = words.len().is_power_of_two() || parts.sprites.len() == 48 * MB;
    if !whole || !rest.is_empty() || parts.text.len() > parts.sprites.len() {
        return false;
    }
    let (tables, key) = kind.sprites;
    sprites(parts.sprites, tables, key);
    if !kind.own_text {
        // The text's tiles are the last of the sprites'.
        let from = &parts.sprites[parts.sprites.len() - parts.text.len()..];
        for (i, byte) in parts.text.iter_mut().enumerate() {
            *byte = from[i & !0x1F | (i & 7) << 2 | (!i & 8) >> 2 | (i & 0x10) >> 4];
        }
    }
    if std::ptr::eq(tables, &CMC50) && !sound(parts.sound) {
        return false;
    }
    match kind.samples {
        Samples::Plain => true,
        Samples::Halves(size) => {
            for both in parts.samples.chunks_exact_mut(size) {
                let (a, b) = both.split_at_mut(size / 2);
                a.swap_with_slice(b);
            }
            true
        }
        Samples::Mixed(mix) => mixed(parts.samples, mix),
    }
}

/// `value`'s bits, the numbers of which are in `order`, highest first.
fn bits(value: usize, order: &[u8]) -> usize {
    order.iter().fold(0, |to, bit| to << 1 | value >> bit & 1)
}

/// The same for every value of as many bits, as two tables to join: this is
/// done for each word of a program.
fn all_bits(order: &[u8]) -> impl Fn(usize) -> usize + use<> {
    let half = |shift: usize| -> Vec<u32> {
        (0..1 << 10)
            .map(|v| bits(v << shift, order) as u32)
            .collect()
    };
    let (low, high) = (half(0), half(10));
    move |v| (low[v & 0x3FF] | high[v >> 10 & 0x3FF]) as usize
}

fn program(kind: &Program, program: &mut [u8]) -> bool {
    let size = match kind {
        Program::Plain => 0,
        Program::Kof98 => 6 * MB,
        Program::Sma(_) => 9 * MB,
        Program::Pvc(pvc) => pvc.size,
        Program::Blocks(from, order) => (from + order.len()) * MB / 2,
    };
    if program.len() < size {
        return false;
    }
    match kind {
        Program::Plain => {}
        Program::Kof98 => kof98(program),
        Program::Sma(sma) => sma.unscramble(program),
        Program::Pvc(pvc) => pvc.unscramble(program),
        Program::Blocks(from, order) => {
            let was = program[from * MB / 2..size].to_vec();
            let to = program[from * MB / 2..].as_chunks_mut::<{ MB / 2 }>().0;
            for (to, block) in to.iter_mut().zip(*order) {
                to.copy_from_slice(&was[usize::from(*block) * MB / 2..][..MB / 2]);
            }
        }
    }
    true
}

const KOF2002: [u8; 8] = [2, 5, 6, 3, 0, 7, 4, 1];
const SAMSHO5: [u8; 16] = [0, 1, 14, 13, 10, 3, 4, 9, 6, 15, 12, 5, 2, 11, 8, 7];
const SAMSH5SP: [u8; 16] = [0, 1, 10, 9, 12, 11, 14, 5, 2, 13, 8, 15, 4, 7, 6, 3];

/// The first two megabytes are mixed into each other's place; the second of
/// what's left is the rest of the program.
fn kof98(program: &mut [u8]) {
    const PLACES: [usize; 8] = [
        0x00_0000, 0x10_0000, 0x00_0004, 0x10_0004, 0x10_000A, 0x00_000A, 0x10_000E, 0x00_000E,
    ];
    let was = program[..2 * MB].to_vec();
    let mut word = |to: usize, from: usize| {
        program[to..to + 2].copy_from_slice(&was[from..from + 2]);
    };
    for i in (0x800..MB).step_by(0x200) {
        for j in (i..i + 0x100).step_by(0x10) {
            for (k, place) in PLACES.into_iter().enumerate() {
                word(j + k * 2, j + place + 0x100);
                word(j + k * 2 + 0x100, j + place);
            }
            let other = match i {
                ..0x8_0000 => continue,
                0x8_0000..0xC_0000 => 0,
                _ => 0x100,
            };
            for k in [0, 4, 0xA, 0xE] {
                word(j + k, j + k + other);
                word(j + k + 0x100, j + k + 0x100 - other);
            }
        }
        for half in [i, i + 0x100] {
            word(half, half);
            word(half + 2, half + MB);
        }
    }
    program.copy_within(2 * MB..6 * MB, MB);
}

/// NEO-SMA: a program chip with 256 KB of its own.
struct Sma {
    data: [u8; 16],
    /// Where the part that's always there is, and its words' order.
    fixed: usize,
    fixed_order: [u8; 19],
    /// How much of the rest is mixed, and the words' order in each piece.
    mixed: usize,
    order: &'static [u8],
}

impl Sma {
    fn unscramble(&self, program: &mut [u8]) {
        let data = all_bits(&self.data[..]);
        let (words, _) = program[MB..9 * MB].as_chunks_mut::<2>();
        for word in &mut *words {
            *word = (data(u16::from_le_bytes(*word).into()) as u16).to_le_bytes();
        }
        let order = all_bits(&self.fixed_order);
        let fixed: Vec<[u8; 2]> = (0..0xC_0000 / 2)
            .map(|i| words[(self.fixed - MB) / 2 + order(i)])
            .collect();
        let order = all_bits(self.order);
        let size = 1 << self.order.len();
        let mut was = vec![[0; 2]; size];
        for piece in words[..self.mixed / 2].chunks_exact_mut(size) {
            was.copy_from_slice(piece);
            for (i, word) in piece.iter_mut().enumerate() {
                *word = was[order(i)];
            }
        }
        program[..0xC_0000].copy_from_slice(fixed.as_flattened());
    }
}

static KOF99: Sma = Sma {
    data: [13, 7, 3, 0, 9, 4, 5, 6, 1, 12, 8, 14, 10, 11, 2, 15],
    fixed: 0x70_0000,
    fixed_order: [
        18, 11, 6, 14, 17, 16, 5, 8, 10, 12, 0, 4, 3, 2, 7, 9, 15, 13, 1,
    ],
    mixed: 0x60_0000,
    order: &[6, 2, 4, 9, 8, 3, 1, 7, 0, 5],
};
static GAROU: Sma = Sma {
    data: [13, 12, 14, 10, 8, 2, 3, 1, 5, 9, 11, 4, 15, 0, 6, 7],
    fixed: 0x71_0000,
    fixed_order: [
        18, 4, 5, 16, 14, 7, 9, 6, 13, 17, 15, 3, 1, 2, 12, 11, 8, 10, 0,
    ],
    mixed: 0x80_0000,
    order: &[9, 4, 8, 3, 13, 6, 2, 7, 0, 12, 1, 11, 10, 5],
};
static GAROUH: Sma = Sma {
    data: [14, 5, 1, 11, 7, 4, 10, 15, 3, 12, 8, 13, 0, 2, 9, 6],
    fixed: 0x7F_8000,
    fixed_order: [
        18, 5, 16, 11, 2, 6, 7, 17, 3, 12, 8, 14, 4, 0, 9, 1, 10, 15, 13,
    ],
    mixed: 0x80_0000,
    order: &[12, 8, 1, 7, 11, 3, 13, 10, 6, 9, 5, 4, 0, 2],
};
static MSLUG3: Sma = Sma {
    data: [4, 11, 14, 3, 1, 13, 0, 7, 2, 8, 12, 15, 10, 9, 5, 6],
    fixed: 0x5D_0000,
    fixed_order: [
        18, 15, 2, 1, 13, 3, 0, 9, 6, 16, 4, 11, 5, 7, 12, 17, 14, 10, 8,
    ],
    mixed: 0x80_0000,
    order: &[2, 11, 0, 14, 6, 4, 13, 8, 9, 3, 10, 7, 5, 12, 1],
};
static MSLUG3A: Sma = Sma {
    data: [2, 11, 12, 14, 9, 3, 1, 4, 13, 7, 6, 8, 10, 15, 0, 5],
    fixed: 0x5D_0000,
    fixed_order: [
        18, 1, 16, 14, 7, 17, 5, 8, 4, 15, 6, 3, 2, 0, 13, 10, 12, 9, 11,
    ],
    mixed: 0x80_0000,
    order: &[12, 0, 11, 3, 4, 13, 6, 8, 14, 7, 5, 2, 10, 9, 1],
};
static KOF2000: Sma = Sma {
    data: [12, 8, 11, 3, 15, 14, 7, 0, 10, 13, 6, 5, 9, 2, 1, 4],
    fixed: 0x73_A000,
    fixed_order: [
        18, 8, 4, 15, 13, 3, 14, 16, 2, 6, 17, 7, 12, 10, 0, 5, 11, 1, 9,
    ],
    mixed: 0x63_A000,
    order: &[4, 1, 3, 8, 6, 2, 7, 0, 9, 5],
};

/// NEO-PVC: the program's bytes are changed by a key, then bits in each two
/// words, and last blocks of 64 KB and 256 bytes change places.
struct Pvc {
    size: usize,
    /// For the first megabyte, and the seven after it.
    keys: [&'static [u8; 32]; 2],
    /// The middle eight bits of two words' middle 16.
    middle: [u8; 8],
    fixed_blocks: [u8; 4],
    page: usize,
    blocks: [u8; 8],
}

impl Pvc {
    fn unscramble(&self, program: &mut [u8]) {
        if self.size == 9 * MB {
            for i in 0..MB {
                program[8 * MB + i] ^= program[MB + 2 | i];
            }
        }
        for (i, byte) in program[..8 * MB].iter_mut().enumerate() {
            *byte ^= self.keys[usize::from(i >= MB)][i % 32];
        }
        for two in program[MB..8 * MB].as_chunks_mut::<4>().0 {
            let was = u16::from_le_bytes([two[1], two[2]]);
            let middle = bits(was.into(), &self.middle) as u16;
            [two[1], two[2]] = (was & 0xF00F | middle << 4).to_le_bytes();
        }
        let was = program[..self.size].to_vec();
        let blocks = program[..MB].as_chunks_mut::<0x1_0000>().0;
        for (i, block) in blocks.iter_mut().enumerate() {
            block.copy_from_slice(&was[bits(i, &self.fixed_blocks) << 16..][..0x1_0000]);
        }
        // The last megabyte comes to the front of the rest.
        let rest = (MB..self.size).step_by(0x100);
        for i in rest {
            let to = if i >= self.size - MB {
                i + 2 * MB - self.size
            } else {
                i + MB
            };
            let from =
                i & 0xF0_0000 | i & 0xF00 ^ self.page | bits(i >> 12 & 0xFF, &self.blocks) << 12;
            program[to..to + 0x100].copy_from_slice(&was[from..from + 0x100]);
        }
    }
}

const PVC_KEYS: [[u8; 32]; 2] = [
    *b"\xc2\x4b\x74\xfd\x0b\x34\xeb\xd7\x10\x6d\xf9\xce\x5d\xd5\x61\x29\xf5\xbe\x0d\x82\x72\x45\x0f\x24\xb3\x34\x1b\x99\xea\x09\xf3\x03",
    *b"\x3b\x6a\xf7\xb7\xe8\xa9\x20\x99\x9f\x39\x34\x0c\xc3\x9a\xa5\xc8\xb8\x18\xce\x56\x94\x44\xe3\x7a\xf7\xdd\x42\xf0\x18\x60\x92\x9f",
];
static MSLUG5: Pvc = Pvc {
    size: 8 * MB,
    keys: [
        &PVC_KEYS[0],
        b"\x36\x09\xb0\x64\x95\x0f\x90\x42\x6e\x0f\x30\xf6\xe5\x08\x30\x64\x08\x04\x00\x2f\x72\x09\xa0\x13\xc9\x0b\xa0\x3e\xc2\x00\x40\x2b",
    ],
    middle: [10, 11, 8, 9, 6, 7, 4, 5],
    fixed_blocks: [1, 0, 3, 2],
    page: 0x700,
    blocks: [5, 4, 7, 6, 1, 0, 3, 2],
};
static SVC: Pvc = Pvc {
    size: 8 * MB,
    keys: [
        &PVC_KEYS[1],
        b"\x69\x0b\x60\xd6\x4f\x01\x40\x1a\x9f\x0b\xf0\x75\x58\x0e\x60\xb4\x14\x04\x20\xe4\xb9\x0d\x10\x89\xeb\x07\x30\x90\x50\x0e\x20\x26",
    ],
    middle: [10, 11, 8, 9, 6, 7, 4, 5],
    fixed_blocks: [2, 3, 0, 1],
    page: 0xA00,
    blocks: [4, 5, 6, 7, 1, 0, 3, 2],
};
static KOF2003: Pvc = Pvc {
    size: 9 * MB,
    keys: [
        &PVC_KEYS[1],
        b"\x2f\x02\x60\xbb\x77\x01\x30\x08\xd8\x01\xa0\xdf\x37\x0a\xf0\x65\x28\x03\xd0\x23\xd3\x03\x70\x42\xbb\x06\xf0\x28\xba\x0f\xf0\x7a",
    ],
    middle: [5, 4, 7, 6, 9, 8, 11, 10],
    fixed_blocks: [0, 1, 2, 3],
    page: 0x800,
    blocks: [4, 5, 6, 7, 1, 0, 3, 2],
};
static KOF2003H: Pvc = Pvc {
    size: 9 * MB,
    keys: [
        &PVC_KEYS[0],
        b"\x2b\x09\xd0\x7f\x51\x0b\x10\x4c\x5b\x07\x70\x9d\x3e\x0b\xb0\xb6\x54\x09\xe0\xcc\x3d\x0d\x80\x99\x87\x03\x90\x82\xfe\x04\x20\x18",
    ],
    middle: [10, 11, 8, 9, 6, 7, 4, 5],
    fixed_blocks: [1, 0, 3, 2],
    page: 0x400,
    blocks: [6, 7, 4, 5, 0, 1, 2, 3],
};

/// NEO-CMC: four bytes of a tile at a time, which aren't where they should
/// be and have a key each, both by where they are.
fn sprites(all: &mut [u8], tables: &Tables, key: u8) {
    let was = all.to_vec();
    let (was, _) = was.as_chunks::<4>();
    let (to, _) = all.as_chunks_mut::<4>();
    let words = was.len();
    let from = |to: usize| {
        let [by_16, by_0] = &tables.place_8;
        let [by_8, by_8_again] = &tables.place_16;
        let byte = |at: usize, n: usize| at >> n & 0xFF;
        let mut at = to ^ usize::from(key);
        at ^= usize::from(by_16[byte(at, 16)]) << 8;
        at ^= usize::from(by_0[byte(at, 0)]) << 8;
        at ^= usize::from(by_8[byte(at, 0)]) << 16;
        at ^= usize::from(by_8_again[byte(at, 8)]) << 16;
        at ^= usize::from(tables.place_0[byte(at, 8)]);
        // 48 MB is a set of chips of 32 MB, and one of 16.
        match words {
            0xC0_0000 if to >= 0x80_0000 => 0x80_0000 | at & 0x3F_FFFF,
            0xC0_0000 => at & 0x7F_FFFF,
            _ => at & words - 1,
        }
    };
    let put = |first: usize, to: &mut [[u8; 4]]| {
        for (i, to) in to.iter_mut().enumerate() {
            let at = from(first + i);
            *to = dots(was[at], at, tables);
        }
    };
    in_parallel(to, &put);
}

/// Has `each` fill in all of `to`, in pieces at once: it's told where a piece
/// starts.
pub fn in_parallel<T: Send>(to: &mut [T], each: &(impl Fn(usize, &mut [T]) + Sync)) {
    let workers = std::thread::available_parallelism().map_or(1, |n| n.get().min(8));
    let size = to.len().div_ceil(workers).max(1);
    std::thread::scope(|scope| {
        for (n, piece) in to.chunks_mut(size).enumerate() {
            scope.spawn(move || each(n * size, piece));
        }
    });
}

fn dots(was: [u8; 4], at: usize, tables: &Tables) -> [u8; 4] {
    let (low, page) = (at & 0xFF, at >> 8 & 0xFF);
    let low = low ^ usize::from(tables.place_0[page]);
    let two = |a: u8, b: u8, n: usize, turned: bool| {
        let key = tables.dots_low[n][low];
        let (high, other) = (tables.dots[n][page], tables.dots[1 - n][page]);
        let (a, b) = if turned { (b, a) } else { (a, b) };
        (a ^ (high & 0xFE | key & 1), b ^ (key & 0xFE | other & 1))
    };
    let turned = at >> 16 ^ usize::from(tables.place_16[1][page]);
    let (first, last) = two(was[0], was[3], 0, page & 1 != 0);
    let (second, third) = two(was[1], was[2], 1, turned & 1 != 0);
    [first, second, third, last]
}

/// NEO-CMC 050's sound program, whose key is the sum of its own first 64 KB.
fn sound(program: &mut [u8]) -> bool {
    const ORDERS: [[u8; 16]; 8] = [
        [15, 14, 10, 7, 1, 2, 3, 8, 0, 12, 11, 13, 6, 9, 5, 4],
        [7, 1, 8, 11, 15, 9, 2, 3, 5, 13, 4, 14, 10, 0, 6, 12],
        [8, 6, 14, 3, 10, 7, 15, 1, 4, 0, 2, 5, 13, 11, 12, 9],
        [2, 8, 15, 9, 3, 4, 11, 7, 13, 6, 0, 10, 1, 12, 14, 5],
        [1, 13, 6, 15, 14, 3, 8, 10, 9, 4, 7, 12, 5, 2, 0, 11],
        [11, 15, 3, 4, 7, 0, 9, 2, 6, 14, 12, 1, 8, 5, 10, 13],
        [10, 5, 13, 8, 6, 15, 1, 14, 11, 9, 3, 0, 12, 7, 4, 2],
        [9, 3, 7, 0, 2, 12, 4, 11, 14, 10, 5, 8, 15, 13, 1, 6],
    ];
    // Some have only the first blocks.
    if program.is_empty() || program.len() > MB / 2 || !program.len().is_multiple_of(0x1_0000) {
        return false;
    }
    let was = program.to_vec();
    let sum: usize = was[..0x1_0000].iter().map(|b| usize::from(*b)).sum();
    let key = bits(sum, &[12, 0, 2, 4, 8, 15, 7, 13, 10, 1, 3, 6, 11, 9, 14, 5]);
    let blocks = program.as_chunks_mut::<0x1_0000>().0;
    for (n, (block, mut order)) in blocks.iter_mut().zip(ORDERS).enumerate() {
        order.reverse();
        for (i, byte) in block.iter_mut().enumerate() {
            let mut at = bits(i ^ key, &order);
            at ^= usize::from(SOUND_0[at >> 8]);
            at ^= usize::from(SOUND_8[at & 0xFF]) << 8;
            let at = bits(at, &[7, 15, 14, 6, 5, 13, 12, 4, 11, 3, 10, 2, 9, 1, 8, 0]);
            *byte = was[n << 16 | at];
        }
    }
    true
}

/// How the later games with NEO-PCM2 mix 16 MB of samples: what's added to
/// where a byte is, what changes where it goes, and a key.
struct Mix {
    from: usize,
    to: usize,
    key: [u8; 8],
}

static MIXES: [Mix; 7] = {
    const fn mix(from: usize, to: usize, key: u64) -> Mix {
        let key = key.to_be_bytes();
        Mix { from, to, key }
    }
    [
        mix(0x00_0000, 0xA_5000, 0xF9E0_5DF3_EA92_BEEF),
        mix(0xFF_CE20, 0x0_1000, 0xC483_A85F_2127_64AF),
        mix(0xFE_2CF6, 0x4_E001, 0xC3FD_81AC_6DE7_BF9E),
        mix(0xFF_AC28, 0xC_2000, 0xC3FD_81AC_6DE7_BF9E),
        mix(0xFE_B2C0, 0x0_A000, 0xCB29_7D43_D23A_C2B4),
        mix(0xFF_14EA, 0xA_7001, 0x4BA4_6346_F091_EA62),
        mix(0xFF_B440, 0x0_2000, 0x4BA4_6346_F091_EA62),
    ]
};

fn mixed(samples: &mut [u8], mix: &Mix) -> bool {
    if samples.len() != 16 * MB {
        return false;
    }
    let was = samples.to_vec();
    let put = |first: usize, to: &mut [u8]| {
        for (i, byte) in to.iter_mut().enumerate() {
            let to = first + i;
            let from = to ^ mix.to;
            // The lowest bit and the 16th change places.
            let from = from & !0x1_0001 | (from & 1) << 16 | from >> 16 & 1;
            *byte = was[from + mix.from & 0xFF_FFFF] ^ mix.key[to & 7];
        }
    };
    in_parallel(samples, &put);
    true
}
