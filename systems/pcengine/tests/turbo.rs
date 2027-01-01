//! Turbo Tests, by the author of Geargrafx: programs that check a console's
//! timing, whose right answers were measured on consoles. They need the
//! files `tools/fetch-pcengine-test-roms.sh` gets, and pass without them.

use std::path::PathBuf;

use tessera_core::{InputState, System};
use tessera_pcengine::PcEngine;

/// What differs from a console, and why.
const EXCEPT: &[(&str, &str)] = &[];

/// Where a program leaves its results: `shared/results.asm`.
const RESULTS: usize = 0x200;
const NAMES: usize = 0x4000;

fn folder() -> PathBuf {
    std::env::var_os("TESSERA_PCENGINE_TEST_ROMS")
        .map_or_else(
            || {
                PathBuf::from(concat!(
                    env!("CARGO_MANIFEST_DIR"),
                    "/../../test-roms/pcengine"
                ))
            },
            PathBuf::from,
        )
        .join("turbo")
}

fn run(path: &std::path::Path) -> Vec<String> {
    let file = std::fs::read(path).unwrap();
    let supergrafx = path.extension().is_some_and(|e| e == "sgx");
    let mut console = PcEngine::new(&file, 0, supergrafx).unwrap();
    let mut ram = vec![0; 0x2000];
    for _ in 0..20_000 {
        console.run_frame(&InputState::default());
        console.read_memory("ram", 0, &mut ram);
        if ram[RESULTS + 9] == 2 {
            break;
        }
    }
    let r = &ram[RESULTS..];
    if !r.starts_with(b"TURBOTST") || r[9] != 2 {
        return vec![format!("not finished: test {} of so far {}", r[12], r[10])];
    }
    // The program's name, then an address and a name for each test.
    let mut names = Vec::new();
    let mut at = NAMES + file[NAMES..].iter().position(|b| *b == 0).unwrap() + 1;
    while let Some(list) = file
        .get(at..)
        .filter(|l| l[..2] != [0, 0] && names.len() < r[10].into())
    {
        let end = list[2..].iter().position(|b| *b == 0).unwrap();
        names.push(String::from_utf8_lossy(&list[2..2 + end]).into_owned());
        at += end + 3;
    }
    println!("  {} of {}", r[10] - r[11], r[10]);
    r[16..]
        .as_chunks::<8>()
        .0
        .iter()
        .zip(names)
        .filter(|(t, _)| t[0] != 1)
        .map(|(t, name)| {
            let word = |i| u16::from_le_bytes([t[i], t[i + 1]]);
            format!(
                "{name}: {} {} of {} wrong, check {}: {} for {}",
                ["not finished", "", "failed", "no sync"][usize::from(t[0] & 3)],
                t[2],
                t[1],
                t[3],
                word(4),
                word(6)
            )
        })
        .collect()
}

#[test]
fn turbo_tests() {
    let dir = folder();
    let mut wrong = 0;
    for name in [
        "cpu/cpu",
        "cpu/timer",
        "cpu/interrupts",
        "cpu/bus",
        "video/geometry",
        "video/raster",
        "video/vdc",
        "video/vce",
        "video/vram",
        "video/sprites",
        "video/dma",
        "video/satb",
        "supergrafx/vpc.sgx",
        "supergrafx/dual.sgx",
    ] {
        let mut path = dir.join(name);
        if path.extension().is_none() {
            path.set_extension("pce");
        }
        if !path.is_file() {
            println!("{name}: not there");
            continue;
        }
        println!("{name}");
        for line in run(&path) {
            let except = EXCEPT.iter().find(|(e, _)| *e == line);
            println!("  {line}{}", except.map_or("", |(_, why)| why));
            wrong += usize::from(except.is_none());
        }
    }
    assert_eq!(wrong, 0);
}

/// A sum of a picture's pixels, without a square in the middle.
fn sum(console: &PcEngine, middle: i32) -> u64 {
    let f = console.framebuffer();
    let mut sum = 0xCBF2_9CE4_8422_2325;
    for (i, p) in f.pixels.as_chunks::<4>().0.iter().enumerate() {
        let (x, y) = (i as i32 % f.width as i32, i as i32 / f.width as i32);
        if (x - 128).abs() < middle && (y - 112).abs() < middle {
            continue;
        }
        for b in p {
            sum = (sum ^ u64::from(*b)).wrapping_mul(0x100_0000_01B3);
        }
    }
    sum
}

/// The programs that are looked at, against sums of the pictures that were the
/// same as their `reference.png`. The SuperGrafx's sixth band, in dots half as
/// long, is three of the console's clocks later than drawn there.
#[test]
fn turbo_tests_pictures() {
    let load = |name: &str| {
        let file = std::fs::read(folder().join(name)).ok()?;
        Some(PcEngine::new(&file, 0, name.ends_with(".sgx")).unwrap())
    };
    let input = InputState::default();
    if let Some(mut console) = load("visual/visual.pce") {
        (0..300).for_each(|_| console.run_frame(&input));
        assert_eq!(sum(&console, 0), 18038982587730725477);
    }
    if let Some(mut console) = load("visual/visual-maps.pce") {
        // It counts to 11, a second each, and only the number changes.
        (0..60).for_each(|_| console.run_frame(&input));
        for frame in 0..11 * 60 {
            console.run_frame(&input);
            assert_eq!(sum(&console, 16), 6412121202803959717, "{frame}");
        }
    }
    if let Some(mut console) = load("supergrafx/visual-sgx.sgx") {
        (0..300).for_each(|_| console.run_frame(&input));
        for frame in 0..60 {
            console.run_frame(&input);
            assert_eq!(sum(&console, 0), 7644568895917667989, "{frame}");
        }
    }
}
