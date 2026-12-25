//! Compare the Super Nintendo core's picture with the reference pictures
//! that come with Peter Lemon's test ROMs: each `Name.sfc` with a
//! `Name.png` beside it is run and its frame set against the picture.
//!
//!     cargo run --release -p tessera-loader --example snes_pictures -- <folder> [frames]
//!
//! `TESSERA_SHOW=n` prints the first `n` pixels of each that differ.
//! Prints a line for each: `same`, `close` (no pixel off by more than a
//! shade or two, as another emulator's colors would be), or how much of
//! the picture differs. Demos that move won't match a still.

use std::path::{Path, PathBuf};

use tessera_core::InputState;

fn find(dir: &Path, out: &mut Vec<PathBuf>) {
    for entry in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let path = entry.path();
        if path.is_dir() {
            find(&path, out);
        } else if path.extension().is_some_and(|x| x == "sfc") && path.with_extension("png").exists() {
            out.push(path);
        }
    }
}

fn picture(path: &Path) -> Option<(u32, u32, Vec<u8>)> {
    let mut decoder = png::Decoder::new(std::io::BufReader::new(std::fs::File::open(path).ok()?));
    decoder.set_transformations(png::Transformations::EXPAND | png::Transformations::STRIP_16);
    let mut reader = decoder.read_info().ok()?;
    let mut buf = vec![0; reader.output_buffer_size()?];
    let info = reader.next_frame(&mut buf).ok()?;
    let channels = info.color_type.samples();
    let rgb = buf[..info.buffer_size()].chunks(channels).flat_map(|p| if channels >= 3 { [p[0], p[1], p[2]] } else { [p[0]; 3] }).collect();
    Some((info.width, info.height, rgb))
}

fn main() {
    let mut args = std::env::args().skip(1);
    let dir = PathBuf::from(args.next().expect("a folder of test ROMs"));
    let frames: u32 = args.next().and_then(|n| n.parse().ok()).unwrap_or(120);
    let mut roms = Vec::new();
    find(&dir, &mut roms);
    roms.sort();
    let show: u32 = std::env::var("TESSERA_SHOW").ok().and_then(|n| n.parse().ok()).unwrap_or(0);
    let (mut same, mut close, mut other) = (0, 0, 0);
    for rom in &roms {
        let name = rom.strip_prefix(&dir).unwrap_or(rom).display().to_string().replace('\\', "/");
        let Ok(mut loaded) = tessera_loader::load(&rom.to_string_lossy(), std::fs::read(rom).unwrap()) else {
            println!("{name}\tnot loaded");
            continue;
        };
        for _ in 0..frames {
            loaded.system.run_frame(&InputState::default());
        }
        let fb = loaded.system.framebuffer();
        let Some((width, height, want)) = picture(&rom.with_extension("png")) else {
            println!("{name}\tpicture not read");
            continue;
        };
        if (width, height) != (fb.width, fb.height) {
            println!("{name}\tsize {}x{}, the picture is {width}x{height}", fb.width, fb.height);
            other += 1;
            continue;
        }
        if std::env::var_os("TESSERA_ART").is_some() {
            for y in 0..24 {
                let row = |p: &[u8], n: usize| (0..64).map(|x| if p[(y * width as usize + x) * n] > 127 { '#' } else { '.' }).collect::<String>();
                println!("{}  {}", row(&fb.pixels, 4), row(&want, 3));
            }
        }
        let (mut off, mut worst) = (0u32, 0u8);
        for (n, (got, want)) in fb.pixels.chunks(4).zip(want.chunks(3)).enumerate() {
            let d = (0..3).map(|c| got[c].abs_diff(want[c])).max().unwrap();
            worst = worst.max(d);
            off += (d > 8) as u32;
            // `TESSERA_SHOW=n` prints the first n pixels that differ.
            if d > 8 && off <= show {
                println!("  at {},{}: {:?}, the picture has {:?}", n as u32 % width, n as u32 / width, &got[..3], want);
            }
        }
        if worst == 0 {
            same += 1;
            println!("{name}\tsame");
        } else if off == 0 {
            close += 1;
            println!("{name}\tclose (off by {worst} at most)");
        } else {
            other += 1;
            println!("{name}\t{:.1}% differs", off as f64 * 100.0 / (width * height) as f64);
        }
    }
    println!("{} ROMs: {same} same, {close} close, {other} differ", roms.len());
}
