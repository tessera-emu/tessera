//! Runs a script of register writes through the sound chip, for
//! `tools/compare-neogeo-sound.sh` to set beside the original ymfm, built
//! from its C++ (`tools/neogeo-sound/harness.cpp`, whose first lines say
//! what a script holds).
//!
//! ```text
//! sound_compare SCRIPT     every sample and every read, to the standard output
//! ```

use std::io::Write;

use tessera_neogeo::ym2610::{SAMPLE, Samples, Ym2610};

fn main() {
    let path = std::env::args().nth(1).expect("a script");
    let script = std::fs::read(path).expect("the script");
    // The same noise the harness makes.
    let mut v = 1u32;
    let mut noise = |size: usize| -> Vec<u8> {
        let next = || {
            v = v.wrapping_mul(1664525).wrapping_add(1013904223);
            (v >> 24) as u8
        };
        std::iter::repeat_with(next).take(size).collect()
    };
    let roms = [noise(0x4_0000), noise(0x8_0000)];
    let (mut chip, mut clock, mut out) = (Ym2610::new(), 0, Vec::new());
    let mut script = script.into_iter();
    let mut next = || script.next();
    while let Some(op) = next() {
        match op {
            0 => {
                let n = u32::from_le_bytes(std::array::from_fn(|_| next().unwrap()));
                for _ in 0..n {
                    clock += SAMPLE;
                    let (sides, squares) = chip.sample(Samples(&roms[0], &roms[1]));
                    for v in sides.into_iter().chain([squares]) {
                        out.extend(v.to_le_bytes());
                    }
                }
            }
            1 => chip.write(next().unwrap().into(), next().unwrap(), clock),
            2 => out.push(chip.read(next().unwrap().into(), clock)),
            3 => out.push(chip.interrupt().into()),
            _ => chip.reset(),
        }
    }
    std::io::stdout().write_all(&out).expect("the output");
}
