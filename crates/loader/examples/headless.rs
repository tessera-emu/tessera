//! Run a game with no window or audio, for debugging and benchmarking.
//!
//!     cargo run --release -p tessera-loader --example headless -- <file> [frames]
//!         [--png out.png] [--wav out.wav] [--bios file]... [--setting key=value]...
//!         [--press <button>@<frame>]...
//!
//! Reports emulation speed, any serial output, and whether the CPU locked up.
//! `--png` saves the last frame. `--wav` records the audio (16-bit stereo). `--press start@300` holds a button for 6
//! frames starting at frame 300 (buttons: up down left right a b start select).
//! `--bios` loads a firmware file, matched to the system's by name or size
//! (`dmg_boot.bin`, `cgb_boot.bin`). `--setting palette=color` applies a setting.

use std::time::Instant;

use tessera_core::{Button, Framebuffer, InputState, System};
use tessera_loader::{SystemKind, unpack};

fn parse_button(s: &str) -> Option<Button> {
    Some(match s.to_ascii_lowercase().as_str() {
        "up" => Button::Up,
        "down" => Button::Down,
        "left" => Button::Left,
        "right" => Button::Right,
        "a" => Button::East,
        "b" => Button::South,
        "start" => Button::Start,
        "select" => Button::Select,
        _ => return None,
    })
}

fn save_png(fb: &Framebuffer, path: &str) -> Result<(), Box<dyn std::error::Error>> {
    let file = std::io::BufWriter::new(std::fs::File::create(path)?);
    let mut enc = png::Encoder::new(file, fb.width, fb.height);
    enc.set_color(png::ColorType::Rgba);
    enc.set_depth(png::BitDepth::Eight);
    enc.write_header()?.write_image_data(&fb.pixels)?;
    Ok(())
}

/// Write interleaved stereo f32 samples as a 16-bit PCM WAV file.
fn save_wav(samples: &[f32], rate: u32, path: &str) -> std::io::Result<()> {
    let data_len = (samples.len() * 2) as u32;
    let mut out = Vec::with_capacity(44 + data_len as usize);
    out.extend_from_slice(b"RIFF");
    out.extend_from_slice(&(36 + data_len).to_le_bytes());
    out.extend_from_slice(b"WAVEfmt ");
    out.extend_from_slice(&16u32.to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes()); // PCM
    out.extend_from_slice(&2u16.to_le_bytes()); // stereo
    out.extend_from_slice(&rate.to_le_bytes());
    out.extend_from_slice(&(rate * 4).to_le_bytes());
    out.extend_from_slice(&4u16.to_le_bytes());
    out.extend_from_slice(&16u16.to_le_bytes());
    out.extend_from_slice(b"data");
    out.extend_from_slice(&data_len.to_le_bytes());
    for s in samples {
        out.extend_from_slice(&((s.clamp(-1.0, 1.0) * 32767.0) as i16).to_le_bytes());
    }
    std::fs::write(path, out)
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut path = None;
    let mut frames: u32 = 600;
    let mut png_out = None;
    let mut wav_out = None;
    let mut bios: Vec<String> = Vec::new();
    let mut settings: Vec<(String, String)> = Vec::new();
    let mut presses: Vec<(Button, u32)> = Vec::new();

    let mut args = std::env::args().skip(1);
    while let Some(a) = args.next() {
        match a.as_str() {
            "--png" => png_out = Some(args.next().ok_or("--png needs a path")?),
            "--wav" => wav_out = Some(args.next().ok_or("--wav needs a path")?),
            "--bios" => bios.push(args.next().ok_or("--bios needs a path")?),
            "--setting" => {
                let spec = args.next().ok_or("--setting needs key=value")?;
                let (k, v) = spec.split_once('=').ok_or("expected key=value")?;
                settings.push((k.into(), v.into()));
            }
            "--press" => {
                let spec = args.next().ok_or("--press needs button@frame")?;
                let (b, f) = spec.split_once('@').ok_or("expected button@frame")?;
                presses.push((parse_button(b).ok_or("unknown button")?, f.parse()?));
            }
            _ if path.is_none() => path = Some(a),
            _ => frames = a.parse()?,
        }
    }
    let path = path.ok_or("usage: headless <file> [frames] [--png out.png] [--wav out.wav] [--press button@frame]")?;

    let name = std::path::Path::new(&path).file_name().unwrap().to_string_lossy().into_owned();
    let file = unpack(&name, std::fs::read(&path)?)?;
    println!("file: {} ({} bytes)", file.name, file.data.len());

    let opts = Opts { frames, presses, wav_out, png_out };
    match SystemKind::from_file_name(&file.name).ok_or("unknown system")? {
        SystemKind::GameBoy => {
            let cart = tessera_gb::Cartridge::from_bytes(file.data)?;
            let h = &cart.header;
            println!("cart: {:?}, {}, {} ROM banks, {} KiB RAM", h.title, cart.mapper_name(), h.rom_banks, h.ram_bytes / 1024);
            let mut gb = tessera_gb::GameBoy::new(Some(cart));
            for (k, v) in &settings {
                gb.apply_setting(k, v)?;
            }
            for path in &bios {
                let data = std::fs::read(path)?;
                let file = std::path::Path::new(path).file_name().unwrap().to_string_lossy().into_owned();
                let known = gb.bios_files().iter().find(|b| b.file_name == file || b.alt_names.contains(&file.as_str()));
                let known = known.or_else(|| gb.bios_files().iter().find(|b| b.size == data.len()));
                let name = known.ok_or_else(|| format!("{file}: not a Game Boy firmware file"))?.file_name;
                gb.load_bios(name, &data)?;
                println!("loaded {path} as {name}");
            }
            run(&mut gb, &opts)?;
            if !gb.serial_output().is_empty() {
                println!("serial: {}", String::from_utf8_lossy(gb.serial_output()));
            }
            match gb.cpu_error() {
                Some(e) => println!("CPU LOCKED: {e:?}"),
                None => println!("CPU still running"),
            }
        }
        SystemKind::Nes => {
            let cart = tessera_nes::Cartridge::from_bytes(&file.data)?;
            let h = &cart.header;
            println!(
                "cart: mapper {} ({}), {} KiB PRG, {} KiB CHR{}, {:?} mirroring{}",
                h.mapper,
                cart.mapper_name(),
                h.prg_rom / 1024,
                h.chr_rom.max(h.chr_ram) / 1024,
                if h.chr_rom == 0 { " RAM" } else { "" },
                h.mirroring,
                if h.battery { ", battery" } else { "" }
            );
            let mut nes = tessera_nes::Nes::new(cart);
            run(&mut nes, &opts)?;
            match nes.cpu_error() {
                Some(e) => println!("CPU JAMMED: {e:?}"),
                None => println!("CPU still running"),
            }
        }
    }
    Ok(())
}

struct Opts {
    frames: u32,
    presses: Vec<(Button, u32)>,
    wav_out: Option<String>,
    png_out: Option<String>,
}

/// The part that's the same for every system: run, time it, save the
/// sound and the last frame.
fn run(system: &mut dyn System, opts: &Opts) -> Result<(), Box<dyn std::error::Error>> {
    let info = system.info();
    let mut audio = Vec::new();
    let start = Instant::now();
    for frame in 0..opts.frames {
        let mut input = InputState::default();
        for &(b, at) in &opts.presses {
            if (at..at + 6).contains(&frame) {
                input.set(b, true);
            }
        }
        system.run_frame(&input);
        if opts.wav_out.is_some() {
            system.drain_audio(&mut audio);
        } else {
            system.drain_audio(&mut Vec::new());
        }
    }
    let secs = start.elapsed().as_secs_f64();
    let frames = opts.frames as f64;
    println!("{} frames in {secs:.3}s = {:.0} fps ({:.1}x real time)", opts.frames, frames / secs, frames / secs / info.frame_rate);
    if let Some(out) = &opts.wav_out {
        save_wav(&audio, info.audio_sample_rate, out)?;
        let peak = audio.iter().fold(0f32, |m, v| m.max(v.abs()));
        println!("saved {out} ({:.1} s, peak {peak:.2})", audio.len() as f64 / 2.0 / info.audio_sample_rate as f64);
    }
    if let Some(out) = &opts.png_out {
        save_png(system.framebuffer(), out)?;
        println!("saved {out}");
    }
    Ok(())
}
