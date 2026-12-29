//! Start every Super Nintendo or Sega 8- or 16-bit game in a folder and say how each
//! got on, for looking over a library's worth at once.
//!
//!     cargo run --release -p tessera-loader --example snes_sweep -- <folder>
//!         [--out folder] [--frames 1500] [--only text] [--bios folder]
//!
//! Games may be in `.zip` or `.7z` files. Each is opened as the app
//! opens it, and runs `frames` frames with
//! Start, A and B pressed in turn, then 300 more twice over from a save
//! state: the two runs must show the same picture and make the same
//! sound. A line per game goes to standard output, its fields split by
//! tabs: the file, frames a second, how many colors the last picture has,
//! how many of the last 300 pictures differed from the one before, how
//! loud the sound got, whether the state replayed, whether the save
//! memory changed, and a fingerprint of the run: its save state, every
//! sample of its sound and its last picture. Two builds that give the
//! same fingerprints ran the games the same. A game the loader turns away
//! (one with a chip not yet written) has its reason for a line. `--out`
//! saves each game's last picture there. `--bios` is a folder with the
//! chips' files, each under its own name or one of its other names; a
//! game whose chip has no file there says what it is missing.

use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Instant;

use tessera_core::{Button, InputState, StateReader, StateWriter, System};

const PRIME: u64 = 0x0100_0000_01B3;

fn hash(bytes: &[u8]) -> u64 {
    bytes.iter().fold(0xCBF2_9CE4_8422_2325, |h, &b| (h ^ b as u64).wrapping_mul(PRIME))
}

/// Start, A and B in turn, a tenth of a second each, once a second.
fn input(frame: u32) -> InputState {
    let mut input = InputState::default();
    if frame >= 300 && frame % 60 < 6 {
        input.set([Button::Start, Button::East, Button::South][(frame / 60 % 3) as usize], true);
    }
    input
}

fn run(name: &str, rom: Vec<u8>, frames: u32, png: Option<&std::path::Path>, bios: Option<&std::path::Path>) -> String {
    let mut system: Box<dyn System> = match tessera_loader::load(name, rom) {
        Ok(loaded) => loaded.system,
        Err(e) => return format!("not loaded: {e}"),
    };
    // The chips' files, as the app would find them.
    if let (Some(bios), true) = (bios, system.missing_firmware().is_some()) {
        for file in system.bios_files() {
            let found = std::iter::once(&file.file_name).chain(file.alt_names).find_map(|n| std::fs::read(bios.join(n)).ok());
            if let Some(data) = found {
                let _ = system.load_bios(file.file_name, &data);
            }
        }
    }
    if let Some(missing) = system.missing_firmware() {
        return format!("not started: it needs {missing}");
    }
    let fresh = system.battery_save();
    let start = Instant::now();
    let (mut sound, mut heard, mut peak) = (Vec::new(), hash(&[]), 0f32);
    for frame in 0..frames {
        system.run_frame(&input(frame));
        sound.clear();
        system.drain_audio(&mut sound);
        heard = sound.iter().fold(heard, |h, s| (h ^ s.to_bits() as u64).wrapping_mul(PRIME));
        peak = sound.iter().fold(peak, |m, s| m.max(s.abs()));
    }
    let fps = frames as f64 / start.elapsed().as_secs_f64();

    let mut w = StateWriter::new();
    system.save_state(&mut w);
    let state = w.into_bytes();
    let print = hash(&state) ^ heard.rotate_left(21) ^ hash(&system.framebuffer().pixels).rotate_left(42);
    let mut moving = 0;
    let go = |system: &mut dyn System, moving: &mut u32| {
        let (mut last, mut heard) = (hash(&system.framebuffer().pixels), hash(&[]));
        let mut sound = Vec::new();
        for frame in frames..frames + 300 {
            system.run_frame(&input(frame));
            sound.clear();
            system.drain_audio(&mut sound);
            heard = sound.iter().fold(heard, |h, s| (h ^ s.to_bits() as u64).wrapping_mul(PRIME));
            let now = hash(&system.framebuffer().pixels);
            *moving += (now != last) as u32;
            last = now;
        }
        (last, heard)
    };
    let first = go(system.as_mut(), &mut moving);
    let replayed = match system.load_state(&mut StateReader::new(&state)) {
        Ok(()) => {
            if go(system.as_mut(), &mut 0) == first {
                "same"
            } else {
                "DIFFERS"
            }
        }
        Err(_) => "NO LOAD",
    };

    let fb = system.framebuffer();
    let mut colors: Vec<&[u8; 4]> = fb.pixels.as_chunks::<4>().0.iter().collect();
    colors.sort_unstable();
    colors.dedup();
    if let Some(path) = png {
        let file = std::io::BufWriter::new(std::fs::File::create(path).expect("the picture's file"));
        let mut enc = png::Encoder::new(file, fb.width, fb.height);
        enc.set_color(png::ColorType::Rgba);
        enc.set_depth(png::BitDepth::Eight);
        enc.write_header().and_then(|mut w| w.write_image_data(&fb.pixels)).expect("the picture");
    }
    let saved = match (&fresh, system.battery_save()) {
        (Some(before), Some(after)) if *before != after => "saved",
        (Some(_), _) => "battery",
        _ => "-",
    };
    format!("{fps:.0}\t{}\t{moving}\t{peak:.2}\t{replayed}\t{saved}\t{print:016x}", colors.len())
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut args = std::env::args().skip(1);
    let (mut folder, mut out, mut frames, mut only, mut bios) = (None, None, 1500, None, None);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--out" => out = args.next().map(std::path::PathBuf::from),
            "--frames" => frames = args.next().ok_or("--frames needs a number")?.parse()?,
            "--only" => only = args.next(),
            "--bios" => bios = args.next().map(std::path::PathBuf::from),
            _ => folder = Some(arg),
        }
    }
    let folder = folder.ok_or("usage: snes_sweep <folder> [--out folder] [--frames n] [--only text] [--bios folder]")?;
    let mut games: Vec<_> = std::fs::read_dir(folder)?
        .filter_map(|e| Some(e.ok()?.path()))
        .filter(|p| p.extension().is_some_and(|e| ["sfc", "smc", "swc", "fig", "md", "gen", "smd", "sg", "sms", "gg", "bin", "zip", "7z"].iter().any(|x| e.eq_ignore_ascii_case(x))))
        .filter(|p| only.as_ref().is_none_or(|o| p.to_string_lossy().contains(o.as_str())))
        .collect();
    games.sort();
    if let Some(out) = &out {
        std::fs::create_dir_all(out)?;
    }

    let (next, print) = (AtomicUsize::new(0), Mutex::new(()));
    let threads = std::thread::available_parallelism().map_or(4, |n| n.get());
    std::thread::scope(|s| {
        for _ in 0..threads {
            s.spawn(|| {
                loop {
                    let Some(path) = games.get(next.fetch_add(1, Ordering::Relaxed)) else { return };
                    let file = path.file_name().unwrap_or_default().to_string_lossy().into_owned();
                    let name = path.file_stem().unwrap_or_default().to_string_lossy().into_owned();
                    let png = out.as_ref().map(|o| o.join(format!("{name}.png")));
                    let line = match std::fs::read(path) {
                        // A game that stops the core mustn't stop the sweep.
                        Ok(rom) => std::panic::catch_unwind(|| run(&file, rom, frames, png.as_deref(), bios.as_deref())).unwrap_or_else(|_| "PANIC".to_string()),
                        Err(e) => format!("unreadable: {e}"),
                    };
                    let _held = print.lock();
                    println!("{name}\t{line}");
                }
            });
        }
    });
    Ok(())
}
