//! Check that games replay exactly: play each with random buttons, record
//! it, and play the recording back twice in a new session, comparing the
//! machine's memory, and every frame's picture and sound. Then rewind: play
//! on noting each frame's memory, rewind, and play the same buttons on
//! from the frame it went back to, which must give the same memory.
//!
//!     cargo run --release -p tessera-session --example replay -- [--frames 3600] [--bios folder] <file>...
//!
//! PlayStation discs run on the bundled OpenBIOS (there's no BIOS in its
//! empty home). `--bios` names a folder of firmware, which a Sega CD game
//! can't start without. It says too how much memory rewind took.

use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use std::time::Duration;

use tessera_core::{Button, InputState};
use tessera_platform::AudioOutput;
use tessera_session::{Action, Config, Movie, Paths, Recording, Session, recording::checksum};

/// A folder of firmware, if one was named.
static BIOS: OnceLock<PathBuf> = OnceLock::new();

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
    let open = |p: &Path| -> std::io::Result<Box<dyn tessera_loader::ReadSeek>> {
        Ok(Box::new(std::io::BufReader::new(std::fs::File::open(p)?)))
    };
    let dir = path.parent().unwrap_or(Path::new("")).to_path_buf();
    let mut beside = |n: &str| open(&dir.join(n));
    let loaded = if tessera_loader::disc::is_disc(&name) {
        // A disc a sector at a time, a cue sheet's files beside it; without
        // a BIOS in the empty home, the bundled OpenBIOS.
        tessera_loader::load_disc(&name, open(path).map_err(|e| e.to_string())?, &mut beside)
    } else {
        let data = std::fs::read(path).map_err(|e| e.to_string())?;
        tessera_loader::load_beside(&name, data, &mut beside)
    }
    .map_err(|e| e.to_string())?;
    let mut config = Config::default();
    config.paths.bios.extend(BIOS.get().cloned());
    let s = Session::new(loaded, Paths::new(home, home), config);
    match s.missing_firmware() {
        Some(what) => Err(format!("it needs {what}")),
        None => Ok(s),
    }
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
        let back = rewind(path, &home)?;
        Ok(format!("{} KB; {back}", size.div_ceil(1024)))
    })();
    let _ = std::fs::remove_dir_all(&home);
    result
}

/// Random buttons, a new set every 8 frames, Start among them.
fn random_inputs(n: usize) -> Vec<InputState> {
    let mut seed = 7u32;
    let mut input = InputState::default();
    (0..n)
        .map(|i| {
            if i.is_multiple_of(8) {
                seed = seed.wrapping_mul(1_103_515_245).wrapping_add(12_345);
                input = InputState::default();
                for (b, button) in [Button::Up, Button::Down, Button::Left, Button::Right, Button::East, Button::South, Button::Start].into_iter().enumerate() {
                    input.set(button, seed >> (10 + 2 * b) & 3 == 0);
                }
            }
            input
        })
        .collect()
}

/// Play 1,500 frames noting each one's memory, rewind for 60 updates, find
/// the frame that brought back, and play on from there with the same
/// buttons: every frame's memory must match. How far back it went.
fn rewind(path: &Path, home: &Path) -> Result<String, String> {
    let mut s = open(path, home)?;
    let inputs = random_inputs(1500);
    let mut audio = Listen(0);
    let mut sums = Vec::new();
    for input in &inputs {
        step(&mut s, input, &mut audio);
        sums.push(checksum(s.system()));
    }
    let (states, bytes) = s.rewind_memory();
    let frame = Duration::from_secs_f64(1.0 / s.info().frame_rate);
    s.hotkey(Action::Rewind, true);
    for _ in 0..60 {
        s.update(frame, &InputState::default(), &mut audio);
    }
    s.hotkey(Action::Rewind, false);
    let now = checksum(s.system());
    // Some games' memory is the same in several frames. It goes back about
    // two for each update.
    let about = inputs.len() - 1 - 2 * 60;
    let at = (0..sums.len()).filter(|&i| sums[i] == now).min_by_key(|i| i.abs_diff(about)).ok_or("rewind brought back no frame that was played")?;
    for (i, input) in inputs.iter().enumerate().skip(at + 1) {
        step(&mut s, input, &mut audio);
        if checksum(s.system()) != sums[i] {
            return Err(format!("memory differs {} frames after rewinding", i - at));
        }
    }
    Ok(format!("rewound {} frames; {states} states kept in {} KB", inputs.len() - 1 - at, bytes.div_ceil(1024)))
}

fn main() {
    let mut args: Vec<String> = std::env::args().skip(1).collect();
    let mut frames = 3600;
    if args.first().is_some_and(|a| a == "--frames") {
        frames = args.get(1).and_then(|n| n.parse().ok()).expect("--frames <number>");
        args.drain(..2);
    }
    if args.first().is_some_and(|a| a == "--bios") {
        let _ = BIOS.set(PathBuf::from(args.get(1).expect("--bios <folder>")));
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
