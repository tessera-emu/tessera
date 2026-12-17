//! Check that games replay exactly: play each with random buttons, record
//! it, and play the recording back twice in a new session, comparing the
//! machine's memory, and every frame's picture and sound.
//!
//!     cargo run --release -p tessera-session --example replay -- [--frames 3600] <file>...

use std::path::Path;
use std::time::Duration;

use tessera_core::{Button, InputState};
use tessera_platform::AudioOutput;
use tessera_session::{Config, Movie, Paths, Recording, Session, recording::checksum};

/// Sums up the sound it's given.
struct Listen(u32);

impl AudioOutput for Listen {
    fn queue(&mut self, samples: &[f32]) {
        let bytes: Vec<u8> = samples.iter().flat_map(|s| s.to_bits().to_le_bytes()).collect();
        self.0 = self.0.rotate_left(1) ^ tessera_loader::crc32(&bytes);
    }
    fn buffered_frames(&self) -> usize {
        48_000 * 64 / 1000
    }
    fn sample_rate(&self) -> u32 {
        48_000
    }
}

fn open(path: &Path, home: &Path) -> Result<Session, String> {
    let name = path.file_name().unwrap_or_default().to_string_lossy();
    let data = std::fs::read(path).map_err(|e| e.to_string())?;
    let loaded = tessera_loader::load(&name, data).map_err(|e| e.to_string())?;
    Ok(Session::new(loaded, Paths::new(home, home), Config::default()))
}

/// One frame, however the pacing counts it.
fn step(s: &mut Session, input: &InputState, audio: &mut Listen) {
    let frame = Duration::from_secs_f64(1.0 / s.info().frame_rate);
    while !s.update(frame, input, audio) {}
}

fn check(path: &Path, frames: u32) -> Result<String, String> {
    let home = std::env::temp_dir().join(format!("tessera-replay-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&home);
    let result = (|| {
        let mut s = open(path, &home)?;
        let (mut seed, mut audio) = (1u32, Listen(0));
        // Past the logos first, pressing Start now and then.
        let mut input = InputState::default();
        let mut press = |n: u32| {
            if n.is_multiple_of(8) {
                seed = seed.wrapping_mul(1_103_515_245).wrapping_add(12_345);
                input = InputState::default();
                for (i, b) in [Button::Up, Button::Down, Button::Left, Button::Right, Button::East, Button::South, Button::Start].into_iter().enumerate() {
                    input.set(b, seed >> (10 + 2 * i) & 3 == 0);
                }
            }
            input
        };
        for n in 0..900 {
            step(&mut s, &press(n), &mut audio);
        }
        s.record()?;
        for n in 0..frames {
            step(&mut s, &press(n), &mut audio);
        }
        let end = checksum(s.system());
        s.stop_movie();
        let file = s.recordings().pop().ok_or("no recording")?.1;
        let size = std::fs::metadata(&file).map_err(|e| e.to_string())?.len();
        let rec = Recording::read(&file)?;

        let mut runs = Vec::new();
        for _ in 0..2 {
            let mut s = open(path, &home)?;
            s.play(rec.clone())?;
            let (mut audio, mut picture) = (Listen(0), 0u32);
            for _ in 0..frames {
                step(&mut s, &InputState::default(), &mut audio);
                picture = picture.rotate_left(1) ^ tessera_loader::crc32(&s.framebuffer().pixels);
            }
            if let Some(n) = s.take_notices().iter().find(|n| n.text.contains("no longer")) {
                return Err(n.text.clone());
            }
            if !matches!(s.movie(), Some(Movie::Playing { .. })) || checksum(s.system()) != end {
                return Err("memory differs at the end".into());
            }
            runs.push((picture, audio.0));
        }
        if runs[0] != runs[1] {
            return Err(format!("two playbacks differ (picture, sound): {runs:X?}"));
        }
        Ok(format!("{} KB", size.div_ceil(1024)))
    })();
    let _ = std::fs::remove_dir_all(&home);
    result
}

fn main() {
    let mut args: Vec<String> = std::env::args().skip(1).collect();
    let mut frames = 3600;
    if args.first().is_some_and(|a| a == "--frames") {
        frames = args.get(1).and_then(|n| n.parse().ok()).expect("--frames <number>");
        args.drain(..2);
    }
    let mut failed = 0;
    for a in &args {
        let path = Path::new(a);
        let name = path.file_name().unwrap_or_default().to_string_lossy();
        match check(path, frames) {
            Ok(size) => println!("ok    {name} ({size})"),
            Err(e) => {
                failed += 1;
                println!("FAIL  {name}: {e}");
            }
        }
    }
    println!("{} of {} replay exactly over {frames} frames", args.len() - failed, args.len());
    std::process::exit(i32::from(failed > 0));
}
