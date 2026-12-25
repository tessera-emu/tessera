//! Start every Game Boy Advance game in a folder and say how each got on,
//! for looking over a library's worth at once.
//!
//!     cargo run --release -p tessera-loader --example gba_sweep -- <folder> [bios]
//!         [--out folder] [--frames 1500] [--only text]
//!
//! Without a BIOS file the games run on the core's own BIOS calls.
//!
//! Each game runs `frames` frames with Start and A pressed in turn, then
//! 300 more twice over from a save state: the two runs must show the same
//! picture. A line per game goes to standard output, its fields split by
//! tabs: the file, the header's title, the kind of save, frames a second,
//! how many colors the last picture has, how many of the last 300 pictures
//! differed from the one before, whether the state replayed, whether a
//! save file was written, and a fingerprint of the run: its save state,
//! every sample of its sound and its last picture. Two builds that give
//! the same fingerprints ran the games the same. `--out` saves each game's
//! last picture there.

use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Instant;

use tessera_core::{Button, InputState, StateReader, StateWriter, System};
use tessera_gba::Gba;

fn hash(bytes: &[u8]) -> u64 {
    bytes.iter().fold(0xCBF2_9CE4_8422_2325, |h, &b| (h ^ b as u64).wrapping_mul(0x0100_0000_01B3))
}

/// Start and A in turn, a tenth of a second each, once a second.
fn input(frame: u32) -> InputState {
    let mut input = InputState::default();
    if frame >= 400 && frame % 60 < 6 {
        input.set(if (frame / 60).is_multiple_of(2) { Button::Start } else { Button::East }, true);
    }
    input
}

fn run(rom: Vec<u8>, bios: Option<&[u8]>, frames: u32, png: Option<&std::path::Path>) -> String {
    let title = tessera_gba::Header::parse(&rom).map_or_else(String::new, |h| h.title);
    let mut gba = Gba::new(rom);
    // A cartridge's clock tells the same time every run, so a game with
    // one is the same game: noon on the first day of 2026.
    gba.set_time(Some(1_767_268_800));
    if let Some(Err(e)) = bios.map(|b| gba.set_bios(b)) {
        return e;
    }
    let kind = gba.bus.save.kind;
    let start = Instant::now();
    let (mut sound, mut heard) = (Vec::new(), hash(&[]));
    for frame in 0..frames {
        gba.run_frame(&input(frame));
        sound.clear();
        gba.drain_audio(&mut sound);
        heard = sound.iter().fold(heard, |h, s| (h ^ s.to_bits() as u64).wrapping_mul(0x0100_0000_01B3));
    }
    let fps = frames as f64 / start.elapsed().as_secs_f64();

    let mut w = StateWriter::new();
    gba.save_state(&mut w);
    let state = w.into_bytes();
    let print = hash(&state) ^ heard.rotate_left(21) ^ hash(&gba.framebuffer().pixels).rotate_left(42);
    let (mut moving, mut last) = (0, hash(&gba.framebuffer().pixels));
    let mut go = |gba: &mut Gba, moving: &mut u32| {
        for frame in frames..frames + 300 {
            gba.run_frame(&input(frame));
            gba.drain_audio(&mut Vec::new());
            let now = hash(&gba.framebuffer().pixels);
            *moving += (now != last) as u32;
            last = now;
        }
        last
    };
    let first = go(&mut gba, &mut moving);
    let replayed = match gba.load_state(&mut StateReader::new(&state)) {
        Ok(()) => {
            if go(&mut gba, &mut 0) == first {
                "same"
            } else {
                "DIFFERS"
            }
        }
        Err(_) => "NO LOAD",
    };

    let fb = gba.framebuffer();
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
    let saved = if gba.battery_save().is_some_and(|s| s.iter().any(|&b| b != 0xFF)) { "saved" } else { "-" };
    format!("{title}\t{kind:?}\t{fps:.0}\t{}\t{moving}\t{replayed}\t{saved}\t{print:016x}", colors.len())
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut args = std::env::args().skip(1);
    let (mut plain, mut out, mut frames, mut only) = (Vec::new(), None, 1500, None);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--out" => out = args.next().map(std::path::PathBuf::from),
            "--frames" => frames = args.next().ok_or("--frames needs a number")?.parse()?,
            "--only" => only = args.next(),
            _ => plain.push(arg),
        }
    }
    let (Some(folder), true) = (plain.first(), plain.len() <= 2) else { return Err("usage: gba_sweep <folder> [bios] [--out folder] [--frames n] [--only text]".into()) };
    let bios = plain.get(1).map(std::fs::read).transpose()?;
    let mut games: Vec<_> = std::fs::read_dir(folder)?
        .filter_map(|e| Some(e.ok()?.path()))
        .filter(|p| p.extension().is_some_and(|e| e.eq_ignore_ascii_case("gba")))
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
                    let name = path.file_stem().unwrap_or_default().to_string_lossy().into_owned();
                    let png = out.as_ref().map(|o| o.join(format!("{name}.png")));
                    let line = match std::fs::read(path) {
                        // A game that stops the core mustn't stop the sweep.
                        Ok(rom) => std::panic::catch_unwind(|| run(rom, bios.as_deref(), frames, png.as_deref())).unwrap_or_else(|_| "PANIC".to_string()),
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
