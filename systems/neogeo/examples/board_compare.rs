//! Puts random chips right for a board, and prints a sum of each part, for
//! `tools/compare-neogeo-boards.sh` to compare with MAME's.

use tessera_neogeo::{NEO_HEADER, put_right};

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [board, sizes @ ..] = &args[..] else {
        panic!("a board and five sizes");
    };
    let sizes: Vec<usize> = sizes
        .iter()
        .map(|s| usize::from_str_radix(s, 16).expect("a size in hexadecimal"))
        .collect();
    let mut image = vec![0; NEO_HEADER];
    for (field, size) in [4, 8, 12, 16, 24].into_iter().zip(&sizes) {
        image[field..field + 4].copy_from_slice(&(*size as u32).to_le_bytes());
    }
    let mut x = 0x9E37_79B9_7F4A_7C15u64;
    image.extend((0..sizes.iter().sum::<usize>()).map(|_| {
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        (x >> 32) as u8
    }));
    assert!(put_right(&mut image, board), "{board} isn't known");
    let mut at = NEO_HEADER;
    for (i, size) in sizes.into_iter().enumerate() {
        let part = &image[at..at + size];
        at += size;
        // The King of Fighters '98 leaves what it no longer needs at the end.
        let part = if board == "rom_kof98" && i == 0 {
            &part[..5 << 20]
        } else {
            part
        };
        let sum = part.iter().fold(0xCBF2_9CE4_8422_2325, |sum: u64, byte| {
            (sum ^ u64::from(*byte)).wrapping_mul(0x100_0000_01B3)
        });
        println!("{sum:016x}");
    }
}
