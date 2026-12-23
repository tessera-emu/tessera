//! Start a PlayStation BIOS, with a disc in or not, and save what's on the
//! TV after some frames as a PNG.
//!
//!   cargo run --release -p tessera-loader --example psx_picture -- <bios> <out.png> [frames] [disc] [presses]
//!
//! `presses` holds buttons down for 6 frames from the frames given:
//! `900:South,1500:Start` presses Cross at frame 900 and Start at 1500;
//! `1600:Start@2` is the second player's, on a pad in port 2.
//! `TESSERA_MULTITAP` puts multitaps in: `1`, `2` or `both` ports; players
//! are then port 1's slots, then port 2's (`@3` is slot C with one in port
//! 1).
//! `out.png` may have `{}` in it for a picture every 100 frames.
//! `TESSERA_WAV=<file>` saves the sound too. `TESSERA_CARD=<file>` is the
//! memory card in slot 1: read at the start if it's there, written at the end.
//! `TESSERA_PSX_JIT` runs the CPU on the recompiler. `TESSERA_CD_TRACE`
//! prints the CD-ROM's commands and interrupts.

use std::fs::File;
use std::io::BufReader;
use std::path::Path;

use tessera_core::{Button, Framebuffer, InputState};
use tessera_loader::{ReadSeek, disc};
use tessera_psx::machine::Psx;

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [bios, out, rest @ ..] = &args[..] else {
        eprintln!("usage: psx_picture <bios> <out.png> [frames] [disc]");
        std::process::exit(2);
    };
    let frames: u32 = rest.first().map_or(600, |f| f.parse().expect("frames"));
    let mut psx = Psx::new(&std::fs::read(bios).expect("bios")).expect("bios");
    if std::env::var_os("TESSERA_PSX_JIT").is_some() {
        psx.use_recompiler(true).expect("recompiler");
    }
    if let Some(path) = rest.get(1).map(Path::new) {
        let open = |p: &Path| -> std::io::Result<Box<dyn ReadSeek>> {
            Ok(Box::new(BufReader::new(File::open(p)?)))
        };
        let dir = path.parent().unwrap_or(Path::new(".")).to_path_buf();
        let mut beside = |name: &str| open(&dir.join(name));
        let name = path.file_name().unwrap().to_string_lossy();
        let d = disc::open(&name, open(path).expect("disc"), &mut beside).expect("disc");
        let d = disc::with_sbi(&name, d, &mut beside);
        psx.bus.cdrom.insert(Some(d));
        psx.bus.cdrom.trace = std::env::var_os("TESSERA_CD_TRACE").is_some();
        let card = std::env::var_os("TESSERA_CARD").and_then(|f| std::fs::read(f).ok());
        psx.bus.sio.insert_card(0, card.as_deref());
    }
    let presses: Vec<(u32, Button, usize)> = rest
        .get(2)
        .map(|p| {
            p.split(',')
                .map(|one| {
                    let (frame, name) = one.split_once(':').expect("frame:Button");
                    let (name, player) = name.split_once('@').map_or((name, 0), |(n, p)| (n, p.parse::<usize>().expect("player") - 1));
                    let button = BUTTONS
                        .iter()
                        .find(|b| format!("{b:?}") == name)
                        .expect("button");
                    (frame.parse().expect("frame"), *button, player)
                })
                .collect()
        })
        .unwrap_or_default();
    let players = presses.iter().map(|p| p.2 + 1).max().unwrap_or(1);
    psx.bus.sio.taps_in = match std::env::var("TESSERA_MULTITAP").as_deref() {
        Ok("1") => [true, false],
        Ok("2") => [false, true],
        Ok("both") => [true, true],
        _ => [false, false],
    };
    let mut fb = Framebuffer::new(1, 1);
    let mut sound = Vec::new();
    for frame in 0..frames {
        let mut inputs = [InputState::default(); 8];
        // Only presses under way: a later press of the same button mustn't
        // let go of an earlier one.
        for &(at, button, player) in &presses {
            if (at..at + 6).contains(&frame) {
                inputs[player].set(button, true);
            }
        }
        psx.bus.sio.set_inputs(&inputs[..players].iter().copied().map(Some).collect::<Vec<_>>());
        psx.run_frame();
        sound.append(&mut psx.bus.spu.out);
        if out.contains("{}") && frame % 100 == 99 {
            save(
                &mut psx,
                &mut fb,
                &out.replace("{}", &format!("{:05}", frame + 1)),
            );
        }
    }
    save(&mut psx, &mut fb, &out.replace("{}", "last"));
    if let (Some(file), Some(card)) = (std::env::var_os("TESSERA_CARD"), &psx.bus.sio.cards[0]) {
        std::fs::write(file, card).expect("card");
    }
    if let Some(wav) = std::env::var_os("TESSERA_WAV") {
        write_wav(Path::new(&wav), &sound);
    }
    println!(
        "{}x{} after {frames} frames, pc {:08x}",
        fb.width, fb.height, psx.cpu.pc
    );
    if let Some(jit) = &psx.jit {
        println!("{:?}", jit.stats);
    }
}

const BUTTONS: [Button; 14] = [
    Button::Up,
    Button::Down,
    Button::Left,
    Button::Right,
    Button::South,
    Button::East,
    Button::West,
    Button::North,
    Button::L1,
    Button::R1,
    Button::L2,
    Button::R2,
    Button::Start,
    Button::Select,
];

fn save(psx: &mut Psx, fb: &mut Framebuffer, path: &str) {
    psx.bus.gpu.display(fb);
    let mut e = png::Encoder::new(File::create(path).expect("out"), fb.width, fb.height);
    e.set_color(png::ColorType::Rgba);
    e.write_header()
        .unwrap()
        .write_image_data(&fb.pixels)
        .unwrap();
}

/// 16-bit stereo at 44.1 kHz.
fn write_wav(path: &Path, samples: &[f32]) {
    let data: Vec<u8> = samples
        .iter()
        .flat_map(|s| ((s.clamp(-1.0, 1.0) * 32767.0) as i16).to_le_bytes())
        .collect();
    let mut w = Vec::new();
    w.extend(b"RIFF");
    w.extend((36 + data.len() as u32).to_le_bytes());
    w.extend(b"WAVEfmt ");
    w.extend(16u32.to_le_bytes());
    w.extend(1u16.to_le_bytes());
    w.extend(2u16.to_le_bytes());
    w.extend(44_100u32.to_le_bytes());
    w.extend((44_100u32 * 4).to_le_bytes());
    w.extend(4u16.to_le_bytes());
    w.extend(16u16.to_le_bytes());
    w.extend(b"data");
    w.extend((data.len() as u32).to_le_bytes());
    w.extend(data);
    std::fs::write(path, w).expect("wav");
}
