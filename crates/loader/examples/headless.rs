//! Run a game with no window or audio, for debugging and benchmarking.
//!
//!     cargo run --release -p tessera-loader --example headless -- <file> [frames]
//!         [--png out.png] [--press <button>@<frame>]...
//!
//! Reports emulation speed, any serial output, and whether the CPU locked up.
//! `--png` saves the last frame. `--press start@300` holds a button for 6
//! frames starting at frame 300 (buttons: up down left right a b start select).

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

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut path = None;
    let mut frames: u32 = 600;
    let mut png_out = None;
    let mut presses: Vec<(Button, u32)> = Vec::new();

    let mut args = std::env::args().skip(1);
    while let Some(a) = args.next() {
        match a.as_str() {
            "--png" => png_out = Some(args.next().ok_or("--png needs a path")?),
            "--press" => {
                let spec = args.next().ok_or("--press needs button@frame")?;
                let (b, f) = spec.split_once('@').ok_or("expected button@frame")?;
                presses.push((parse_button(b).ok_or("unknown button")?, f.parse()?));
            }
            _ if path.is_none() => path = Some(a),
            _ => frames = a.parse()?,
        }
    }
    let path = path.ok_or("usage: headless <file> [frames] [--png out.png] [--press button@frame]")?;

    let name = std::path::Path::new(&path).file_name().unwrap().to_string_lossy().into_owned();
    let file = unpack(&name, std::fs::read(&path)?)?;
    println!("file: {} ({} bytes)", file.name, file.data.len());

    match SystemKind::from_file_name(&file.name).ok_or("unknown system")? {
        SystemKind::GameBoy => {
            let cart = tessera_gb::Cartridge::from_bytes(file.data)?;
            let h = &cart.header;
            println!("cart: {:?}, {}, {} ROM banks, {} KiB RAM", h.title, h.mapper_name(), h.rom_banks, h.ram_bytes / 1024);
            let mut gb = tessera_gb::GameBoy::new(Some(cart));
            let start = Instant::now();
            for frame in 0..frames {
                let mut input = InputState::default();
                for &(b, at) in &presses {
                    if (at..at + 6).contains(&frame) {
                        input.set(b, true);
                    }
                }
                gb.run_frame(&input);
            }
            let secs = start.elapsed().as_secs_f64();
            let fps = gb.info().frame_rate;
            println!("{frames} frames in {secs:.3}s = {:.0} fps ({:.1}x real time)", frames as f64 / secs, frames as f64 / secs / fps);
            if !gb.serial_output().is_empty() {
                println!("serial: {}", String::from_utf8_lossy(gb.serial_output()));
            }
            match gb.cpu_error() {
                Some(e) => println!("CPU LOCKED: {e:?}"),
                None => println!("CPU still running"),
            }
            if let Some(out) = png_out {
                save_png(gb.framebuffer(), &out)?;
                println!("saved {out}");
            }
        }
    }
    Ok(())
}
