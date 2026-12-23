//! Run two games joined by a link cable, with no window, pressing buttons
//! by script.
//!
//!     cargo run --release -p tessera-loader --example link -- <left> <right> <frames>
//!         [--press <1|2><button>@<frame>]... [--png <frame>=out.png]...
//!
//! `--press 2start@300` holds the right one's Start for 6 frames. Buttons:
//! up down left right a b start select. `--png` saves the pair's picture.

use tessera_core::{Button, InputState, System};

fn button(s: &str) -> Button {
    match s {
        "up" => Button::Up,
        "down" => Button::Down,
        "left" => Button::Left,
        "right" => Button::Right,
        "a" => Button::East,
        "b" => Button::South,
        "start" => Button::Start,
        "select" => Button::Select,
        _ => panic!("no button {s:?}"),
    }
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [left, right, frames, rest @ ..] = &args[..] else {
        return Err("usage: link <left> <right> <frames> [--press ..] [--png ..]".into());
    };
    let (mut presses, mut pictures) = (Vec::new(), Vec::new());
    for pair in rest.chunks(2) {
        let [flag, value] = pair else {
            return Err("each option takes a value".into());
        };
        match flag.as_str() {
            "--press" => {
                let (what, at) = value.split_once('@').ok_or("<1|2><button>@<frame>")?;
                let who = what.starts_with('2') as usize;
                presses.push((who, button(&what[1..]), at.parse::<u32>()?));
            }
            "--png" => {
                let (at, path) = value.split_once('=').ok_or("<frame>=<file>")?;
                pictures.push((at.parse::<u32>()?, path));
            }
            _ => return Err(format!("unknown option {flag}").into()),
        }
    }
    let (a, b) = (std::fs::read(left)?, std::fs::read(right)?);
    let mut system = tessera_loader::load_linked([(left, a), (right, b)])?.system;
    let start = std::time::Instant::now();
    let frames: u32 = frames.parse()?;
    let mut sound = Vec::new();
    for f in 0..frames {
        let mut inputs = [InputState::default(); 2];
        for (who, b, at) in &presses {
            if (*at..at + 6).contains(&f) {
                inputs[*who].set(*b, true);
            }
        }
        system.run_frame_with(&inputs.map(Some));
        sound.clear();
        system.drain_audio(&mut sound);
        for (_, path) in pictures.iter().filter(|(at, _)| *at == f) {
            save(system.as_ref(), path)?;
        }
    }
    println!(
        "{:.0} fps",
        f64::from(frames) / start.elapsed().as_secs_f64()
    );
    Ok(())
}

fn save(system: &dyn System, path: &str) -> Result<(), Box<dyn std::error::Error>> {
    let fb = system.framebuffer();
    let mut enc = png::Encoder::new(
        std::io::BufWriter::new(std::fs::File::create(path)?),
        fb.width,
        fb.height,
    );
    enc.set_color(png::ColorType::Rgba);
    enc.set_depth(png::BitDepth::Eight);
    enc.write_header()?.write_image_data(&fb.pixels)?;
    Ok(())
}
