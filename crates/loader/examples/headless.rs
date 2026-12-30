//! Run a game (a cartridge, or a disc a sector at a time) with no window or
//! audio, for debugging and benchmarking.
//!
//!     cargo run --release -p tessera-loader --example headless -- <file> [frames]
//!         [--png out.png] [--wav out.wav] [--bios file]... [--setting key=value]...
//!         [--press [<player>:]<button>@<frame>]... [--cheat <line>+<line>]...
//!         [--point <across>,<down>@<frame>]... [--fire <frame>]... [--disc <number>@<frame>]...
//!
//! Reports emulation speed, and what the system says about the machine (the
//! Game Boy: its cartridge, serial output, and whether the CPU locked up).
//! `--png` saves the last frame. `--wav` records the audio (16-bit stereo). `--press start@300` holds a button for 6
//! frames starting at frame 300 (buttons: up down left right a b x y l r start select),
//! and `--press 2:start@300` is the second player's. `--point 0.5,0.25@300`
//! aims the first player's light gun, or whatever else points at the picture,
//! from that frame on, at shares of the picture from its top left (`off@300`:
//! away from it), and `--fire 320` pulls its trigger for 6 frames.
//! `--disc 2@900` changes to the game's second disc at frame 900.
//! `--type "SHIFT+2 A CR@300"` types on the system's own keyboard, by what
//! its keys say, a key every 12 frames.
//! `--pack` puts a file in the slot of the game's cartridge, for one that
//! has a slot (a Satellaview memory pack).
//! `--bios` loads a firmware file, matched to the system's by name or size
//! (`dmg_boot.bin`, `cgb_boot.bin`). `--setting palette=color` applies a setting.
//! `--cheat` puts a cheat in effect, its lines joined with `+`.
//! `--save-in` gives the game a battery save to start with and `--save-out`
//! writes the one it ends with. `--sums` writes a line for each frame, a sum
//! of its picture taken at 256 columns and five bits a color and a sum of
//! the system's first memory region, to set beside another emulator's and
//! find the frame where the two part; `--ram-out` writes that memory as it
//! is at the end.

use std::time::Instant;

use tessera_core::{Button, Framebuffer, InputState};
use tessera_loader::load;

fn parse_button(s: &str) -> Option<Button> {
    Some(match s.to_ascii_lowercase().as_str() {
        "up" => Button::Up,
        "down" => Button::Down,
        "left" => Button::Left,
        "right" => Button::Right,
        "a" => Button::East,
        "b" => Button::South,
        "x" => Button::North,
        "y" => Button::West,
        "l" => Button::L1,
        "r" => Button::R1,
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

/// A sum of a picture that another emulator's same picture also has,
/// whatever its width and however it widens five bits of color to eight.
fn picture_sum(fb: &Framebuffer) -> u64 {
    let (w, h) = (fb.width as usize, fb.height as usize);
    let step = (w / 256).max(1);
    let mut sum = 0xCBF2_9CE4_8422_2325u64;
    for y in 2..h.saturating_sub(2) {
        for x in (0..w).step_by(step) {
            for c in 0..3 {
                sum = (sum ^ (fb.pixels[(y * w + x) * 4 + c] >> 3) as u64).wrapping_mul(0x0100_0000_01B3);
            }
        }
    }
    sum
}

/// The system's first memory region: its working memory.
fn first_region(system: &dyn tessera_core::System) -> Vec<u8> {
    let Some(region) = system.memory_regions().into_iter().next() else { return Vec::new() };
    let mut bytes = vec![0; region.size];
    system.read_memory(region.id, 0, &mut bytes);
    bytes
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut sums_out = None::<String>;
    let mut ram_out = None::<String>;
    let mut sums = String::new();
    let mut path = None;
    let mut frames: u32 = 600;
    let mut png_out = None;
    let mut wav_out = None;
    let mut bios: Vec<String> = Vec::new();
    let mut pack = None::<String>;
    let mut settings: Vec<(String, String)> = Vec::new();
    let mut cheats: Vec<String> = Vec::new();
    let (mut save_in, mut save_out) = (None::<String>, None::<String>);
    let mut presses: Vec<(usize, Button, u32)> = Vec::new();
    let mut typed: Vec<(Vec<String>, u32)> = Vec::new();
    let mut points: Vec<(Option<(f32, f32)>, u32)> = Vec::new();
    let mut fires: Vec<u32> = Vec::new();
    let mut changes: Vec<(usize, u32)> = Vec::new();

    let mut args = std::env::args().skip(1);
    while let Some(a) = args.next() {
        match a.as_str() {
            "--png" => png_out = Some(args.next().ok_or("--png needs a path")?),
            "--wav" => wav_out = Some(args.next().ok_or("--wav needs a path")?),
            "--save-in" => save_in = Some(args.next().ok_or("--save-in needs a path")?),
            "--save-out" => save_out = Some(args.next().ok_or("--save-out needs a path")?),
            "--sums" => sums_out = Some(args.next().ok_or("--sums needs a path")?),
            "--ram-out" => ram_out = Some(args.next().ok_or("--ram-out needs a path")?),
            "--bios" => bios.push(args.next().ok_or("--bios needs a path")?),
            "--pack" => pack = Some(args.next().ok_or("--pack needs a path")?),
            "--cheat" => cheats.push(args.next().ok_or("--cheat needs a cheat's lines, joined with +")?),
            "--setting" => {
                let spec = args.next().ok_or("--setting needs key=value")?;
                let (k, v) = spec.split_once('=').ok_or("expected key=value")?;
                settings.push((k.into(), v.into()));
            }
            "--press" => {
                let spec = args.next().ok_or("--press needs button@frame")?;
                let (b, f) = spec.split_once('@').ok_or("expected button@frame")?;
                let (player, b) = match b.split_once(':') {
                    Some((player, b)) => (player.parse::<usize>()?.checked_sub(1).ok_or("players count from 1")?, b),
                    None => (0, b),
                };
                presses.push((player, parse_button(b).ok_or("unknown button")?, f.parse()?));
            }
            "--type" => {
                let spec = args.next().ok_or("--type needs keys@frame")?;
                let (keys, f) = spec.rsplit_once('@').ok_or("expected keys@frame")?;
                typed.push((keys.split(' ').map(String::from).collect(), f.parse()?));
            }
            "--point" => {
                let spec = args.next().ok_or("--point needs across,down@frame")?;
                let (at, f) = spec.split_once('@').ok_or("expected across,down@frame")?;
                let at = match at.split_once(',') {
                    Some((across, down)) => Some((across.parse()?, down.parse()?)),
                    None if at == "off" => None,
                    None => return Err("expected across,down or off".into()),
                };
                points.push((at, f.parse()?));
            }
            "--fire" => fires.push(args.next().ok_or("--fire needs a frame")?.parse()?),
            "--disc" => {
                let spec = args.next().ok_or("--disc needs <number>@<frame>")?;
                let (n, at) = spec.split_once('@').ok_or("--disc needs <number>@<frame>")?;
                changes.push((n.parse::<usize>()?.checked_sub(1).ok_or("discs count from 1")?, at.parse()?));
            }
            _ if path.is_none() => path = Some(a),
            _ => frames = a.parse()?,
        }
    }
    let path = path.ok_or("usage: headless <file> [frames] [--png out.png] [--wav out.wav] [--press button@frame]")?;

    let name = std::path::Path::new(&path).file_name().unwrap().to_string_lossy().into_owned();
    let game = if tessera_loader::disc::is_disc(&name) {
        // A disc is read a sector at a time; a cue sheet's files beside it.
        let open = |p: &std::path::Path| -> std::io::Result<Box<dyn tessera_loader::ReadSeek>> {
            Ok(Box::new(std::io::BufReader::new(std::fs::File::open(p)?)))
        };
        let dir = std::path::Path::new(&path).parent().unwrap_or(std::path::Path::new("")).to_path_buf();
        let mut beside = |n: &str| open(&dir.join(n));
        tessera_loader::load_disc(&name, open(std::path::Path::new(&path))?, &mut beside)?
    } else {
        load(&name, std::fs::read(&path)?)?
    };
    println!("file: {} ({} bytes)", game.file.name, game.file.data.len());
    let mut system = game.system;
    let info = system.info();
    println!("{} on {}", game.title, info.name);

    for (k, v) in &settings {
        system.apply_setting(k, v)?;
    }
    if let Some(path) = &save_in {
        system.load_battery_save(&std::fs::read(path)?)?;
    }
    let groups: Vec<Vec<String>> = cheats.iter().map(|c| c.split('+').map(|l| l.trim().to_string()).collect()).collect();
    system.set_cheat_groups(&groups)?;
    for path in &bios {
        let data = std::fs::read(path)?;
        let file = std::path::Path::new(path).file_name().unwrap().to_string_lossy().into_owned();
        let known = system.bios_files().iter().find(|b| b.file_name == file || b.alt_names.contains(&file.as_str()));
        let known = known.or_else(|| system.bios_files().iter().find(|b| b.size == data.len()));
        let name = known.ok_or_else(|| format!("{file}: not a firmware file of the {}", info.name))?.file_name;
        system.load_bios(name, &data)?;
        println!("loaded {path} as {name}");
    }
    if let Some(path) = &pack {
        let what = system.slot().ok_or("this game's cartridge has no slot")?;
        tessera_loader::fill_slot(system.as_mut(), path, std::fs::read(path)?)?;
        println!("{what}: {path}");
    }
    let mut audio = Vec::new();
    let start = Instant::now();
    for frame in 0..frames {
        let players = presses.iter().map(|p| p.0 + 1).max().unwrap_or(1);
        let mut inputs = vec![Some(InputState::default()); players];
        for (keys, at) in &typed {
            let Some(since) = frame.checked_sub(*at) else { continue };
            let Some(now) = keys.get(since as usize / 12).filter(|_| since % 12 < 6) else { continue };
            for (n, key) in system.keyboard().iter().copied().flatten().enumerate() {
                if now.split('+').any(|k| k == key.label) {
                    inputs[0].as_mut().unwrap().keys |= 1 << n;
                }
            }
        }
        for &(player, b, at) in &presses {
            if (at..at + 6).contains(&frame) {
                inputs[player].as_mut().unwrap().set(b, true);
            }
        }
        let first = inputs[0].as_mut().unwrap();
        first.gun.at = points.iter().filter(|p| p.1 <= frame).max_by_key(|p| p.1).and_then(|p| p.0);
        first.gun.trigger = fires.iter().any(|&at| (at..at + 6).contains(&frame));
        for &(disc, _) in changes.iter().filter(|c| c.1 == frame) {
            system.change_disc(disc)?;
        }
        system.run_frame_with(&inputs);
        if sums_out.is_some() {
            let ram = first_region(system.as_ref()).iter().fold(0xCBF2_9CE4_8422_2325u64, |sum, &b| (sum ^ b as u64).wrapping_mul(0x0100_0000_01B3));
            sums.push_str(&format!("{frame} {:016x} {ram:016x}\n", picture_sum(system.framebuffer())));
        }
        if wav_out.is_some() {
            system.drain_audio(&mut audio);
        } else {
            system.drain_audio(&mut Vec::new());
        }
    }
    let secs = start.elapsed().as_secs_f64();
    println!("{frames} frames in {secs:.3}s = {:.0} fps ({:.1}x real time)", frames as f64 / secs, frames as f64 / secs / info.frame_rate);
    if let Some(pictures) = system.game_frames() {
        println!("the game showed {pictures} new pictures ({:.1} a second)", pictures as f64 * info.frame_rate / frames as f64);
    }
    for line in system.diagnostics() {
        println!("{line}");
    }
    if let Some(out) = wav_out {
        save_wav(&audio, info.audio_sample_rate, &out)?;
        let peak = audio.iter().fold(0f32, |m, v| m.max(v.abs()));
        println!("saved {out} ({:.1} s, peak {peak:.2})", audio.len() as f64 / 2.0 / info.audio_sample_rate as f64);
    }
    if let Some(out) = sums_out {
        std::fs::write(&out, sums)?;
    }
    if let Some(out) = ram_out {
        std::fs::write(&out, first_region(system.as_ref()))?;
    }
    if let Some(out) = png_out {
        save_png(system.framebuffer(), &out)?;
        println!("saved {out}");
    }
    if let Some(out) = save_out {
        std::fs::write(&out, system.battery_save().ok_or("the game has no battery save")?)?;
        println!("saved {out}");
    }
    Ok(())
}
