//! Start a Sega CD from its BIOS, with a disc in it or none, and save what
//! it shows and plays.
//!
//!     cargo run --release -p tessera-loader --example segacd_bios -- <bios> <u|e|j> [frames]
//!         [--disc image] [--png out.png] [--wav out.wav] [--press <button>@<frame>]...
//!
//! Prints what the console says of itself every 60 frames, and the time a
//! frame took. `--press start@300` holds a button for 6 frames (up down
//! left right a b c start), and `--press right@300-900` from one frame to
//! another.

use std::fs::File;
use std::io::BufReader;
use std::path::Path;
use std::time::Instant;

use tessera_core::{Button, InputState, System};
use tessera_loader::{ReadSeek, disc};
use tessera_megadrive::{Genesis, Region};

/// Interleaved stereo samples as a 16-bit WAV file.
fn save_wav(samples: &[f32], rate: u32, path: &str) -> std::io::Result<()> {
    let length = (samples.len() * 2) as u32;
    let mut out = Vec::with_capacity(44 + length as usize);
    out.extend_from_slice(b"RIFF");
    out.extend_from_slice(&(36 + length).to_le_bytes());
    out.extend_from_slice(b"WAVEfmt ");
    for field in [16, 0x0002_0001, rate, rate * 4, 0x0010_0004] {
        out.extend_from_slice(&u32::to_le_bytes(field));
    }
    out.extend_from_slice(b"data");
    out.extend_from_slice(&length.to_le_bytes());
    for s in samples {
        out.extend_from_slice(&((s.clamp(-1.0, 1.0) * 32767.0) as i16).to_le_bytes());
    }
    std::fs::write(path, out)
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut args = std::env::args().skip(1);
    let usage = "usage: segacd_bios <bios> <u|e|j> [frames] [--disc image] [--png out.png] [--wav out.wav] [--press button@frame]";
    let bios = std::fs::read(args.next().ok_or(usage)?)?;
    let region = match args.next().ok_or(usage)?.as_str() {
        "u" => Region::Americas,
        "e" => Region::Europe,
        "j" => Region::Japan,
        _ => return Err(usage.into()),
    };
    let (mut frames, mut png_out, mut presses) = (600, None, Vec::new());
    let (mut image, mut wav_out) = (None, None);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--png" => png_out = Some(args.next().ok_or(usage)?),
            "--wav" => wav_out = Some(args.next().ok_or(usage)?),
            "--disc" => image = Some(args.next().ok_or(usage)?),
            "--press" => {
                let press = args.next().ok_or(usage)?;
                let (button, frame) = press.split_once('@').ok_or(usage)?;
                let button = match button {
                    "up" => Button::Up,
                    "down" => Button::Down,
                    "left" => Button::Left,
                    "right" => Button::Right,
                    "a" => Button::West,
                    "b" => Button::South,
                    "c" => Button::East,
                    "start" => Button::Start,
                    _ => return Err(usage.into()),
                };
                let (from, to) = match frame.split_once('-') {
                    Some((from, to)) => (from.parse::<usize>()?, to.parse::<usize>()?),
                    None => (frame.parse::<usize>()?, frame.parse::<usize>()? + 6),
                };
                presses.push((button, from, to));
            }
            _ => frames = arg.parse()?,
        }
    }
    let mut console = Genesis::sega_cd(&bios, region)?;
    if let Some(image) = &image {
        let path = Path::new(image);
        let open = |p: &Path| -> std::io::Result<Box<dyn ReadSeek>> { Ok(Box::new(BufReader::new(File::open(p)?))) };
        let folder = path.parent().unwrap_or(Path::new(".")).to_path_buf();
        let mut beside = |name: &str| open(&folder.join(name));
        let name = path.file_name().ok_or(usage)?.to_string_lossy();
        console.insert_disc(Some(disc::open(&name, open(path)?, &mut beside)?));
    }
    let mut sound = Vec::new();
    let begun = Instant::now();
    for frame in 0..frames {
        let mut input = InputState::default();
        for &(button, ..) in presses.iter().filter(|p| (p.1..p.2).contains(&frame)) {
            input.set(button, true);
        }
        console.run_frame(&input);
        if wav_out.is_none() {
            sound.clear();
        }
        console.drain_audio(&mut sound);
        if frame % 60 == 59 {
            println!("frame {}: {}", frame + 1, console.diagnostics()[2..].join("; "));
        }
    }
    println!("{:.3} ms a frame", begun.elapsed().as_secs_f64() * 1000.0 / frames as f64);
    if let Some(path) = wav_out {
        save_wav(&sound, console.info().audio_sample_rate, &path)?;
    }
    if let Some(path) = png_out {
        let picture = console.framebuffer();
        let file = std::io::BufWriter::new(std::fs::File::create(path)?);
        let mut encoder = png::Encoder::new(file, picture.width, picture.height);
        encoder.set_color(png::ColorType::Rgba);
        encoder.set_depth(png::BitDepth::Eight);
        encoder.write_header()?.write_image_data(&picture.pixels)?;
    }
    Ok(())
}
