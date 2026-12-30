//! Start a Sega CD with no disc in it, from its BIOS, and save what it shows.
//!
//!     cargo run --release -p tessera-loader --example segacd_bios -- <bios> <u|e|j> [frames]
//!         [--png out.png] [--press <button>@<frame>]...
//!
//! Prints what the console says of itself every 60 frames, and the time a
//! frame took. `--press start@300` holds a button for 6 frames (up down
//! left right a b c start).

use std::time::Instant;

use tessera_core::{Button, InputState, System};
use tessera_megadrive::{Genesis, Region};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut args = std::env::args().skip(1);
    let usage = "usage: segacd_bios <bios> <u|e|j> [frames] [--png out.png] [--press button@frame]";
    let bios = std::fs::read(args.next().ok_or(usage)?)?;
    let region = match args.next().ok_or(usage)?.as_str() {
        "u" => Region::Americas,
        "e" => Region::Europe,
        "j" => Region::Japan,
        _ => return Err(usage.into()),
    };
    let (mut frames, mut png_out, mut presses) = (600, None, Vec::new());
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--png" => png_out = Some(args.next().ok_or(usage)?),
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
                presses.push((button, frame.parse::<usize>()?));
            }
            _ => frames = arg.parse()?,
        }
    }
    let mut console = Genesis::sega_cd(&bios, region)?;
    let begun = Instant::now();
    for frame in 0..frames {
        let mut input = InputState::default();
        for &(button, _) in presses.iter().filter(|p| (p.1..p.1 + 6).contains(&frame)) {
            input.set(button, true);
        }
        console.run_frame(&input);
        if frame % 60 == 59 {
            println!("frame {}: {}", frame + 1, console.diagnostics()[2..].join("; "));
        }
    }
    println!("{:.3} ms a frame", begun.elapsed().as_secs_f64() * 1000.0 / frames as f64);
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
