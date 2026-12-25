//! Run two games joined by a link cable, with no window, pressing buttons
//! by script.
//!
//!     cargo run --release -p tessera-loader --example link -- <left> <right> <frames>
//!         [--press <1|2><button>@<frame>]... [--png <frame>=out.png]...
//!         [--also <third>] [--also <fourth>] [--bios <file>]
//!         [--wireless on]
//!
//! `none` for a game past the first is a machine with no cartridge, to be
//! sent the first's (a Game Boy Advance's). `--bios` gives every machine
//! that BIOS in place of our own.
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
    let (mut presses, mut pictures, mut more, mut bios, mut wireless) = (Vec::new(), Vec::new(), Vec::new(), None, false);
    for pair in rest.chunks(2) {
        let [flag, value] = pair else {
            return Err("each option takes a value".into());
        };
        match flag.as_str() {
            "--press" => {
                let (what, at) = value.split_once('@').ok_or("<1|2><button>@<frame>")?;
                let who = what[..1].parse::<usize>().map_err(|_| "<1|2><button>@<frame>")?.clamp(1, 4) - 1;
                presses.push((who, button(&what[1..]), at.parse::<u32>()?));
            }
            "--also" => more.push(value.as_str()),
            "--bios" => bios = Some(std::fs::read(value)?),
            "--wireless" => wireless = value == "on",
            "--png" => {
                let (at, path) = value.split_once('=').ok_or("<frame>=<file>")?;
                pictures.push((at.parse::<u32>()?, path));
            }
            _ => return Err(format!("unknown option {flag}").into()),
        }
    }
    let mut games = vec![(left.as_str(), std::fs::read(left)?)];
    for file in std::iter::once(right.as_str()).chain(more) {
        // A machine with no cartridge, to be sent the first's game.
        if file == "none" {
            games.push((tessera_loader::NO_CARTRIDGE, Vec::new()));
        } else {
            games.push((file, std::fs::read(file)?));
        }
    }
    let joined = if wireless { tessera_loader::load_wireless(games) } else { tessera_loader::load_linked(games) };
    let mut system = joined?.system;
    for i in 0..4 {
        if let (Some(data), Some(machine)) = (&bios, system.machine_mut(i)) {
            machine.load_bios("bios", data)?;
        }
    }
    if let Some(what) = system.missing_firmware() {
        return Err(format!("this needs {what}: --bios <file>").into());
    }
    let start = std::time::Instant::now();
    let frames: u32 = frames.parse()?;
    let mut sound = Vec::new();
    for f in 0..frames {
        let mut inputs = [InputState::default(); 4];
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
