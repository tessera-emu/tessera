//! Run many PlayStation discs headless, side by side, pressing Start and
//! Cross now and then to get past title screens, and report how far each
//! got: for the compatibility list (docs/systems/psx/plan.md, step 8).
//!
//!   cargo run --release -p tessera-loader --example psx_sweep -- <bios folder> <list> [frames] [out folder]
//!
//! Each disc starts on the BIOS for its region, as in the app: SCPH-5501
//! (USA), 5502 (Europe) or 5500 (Japan) from `bios folder`.
//!
//! `list` has a disc's path on each line. For each it prints a line of
//! tab-separated columns: the disc, the new pictures it showed (all, then
//! in the last third), the different screens seen in the last third (from
//! a look every half second: 1 is stuck), whether the last screen is black,
//! the frames a second it ran at, and the program counter at the end, or
//! the panic. With `out folder`, four pictures of each, at a quarter, half,
//! three quarters and the end. `PSX_THREADS` sets how many run at once.

use std::collections::BTreeSet;
use std::fs::File;
use std::hash::{Hash, Hasher};
use std::io::BufReader;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::Instant;

use tessera_core::{Button, Framebuffer, InputState};
use tessera_loader::{ReadSeek, disc};
use tessera_psx::machine::Psx;

/// The buttons pressed from here on, after the logos.
const PRESS_FROM: u32 = 1200;

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [bios, list, rest @ ..] = &args[..] else {
        eprintln!("usage: psx_sweep <bios folder> <list> [frames] [out folder]");
        std::process::exit(2);
    };
    let frames: u32 = rest.first().map_or(3600, |f| f.parse().expect("frames"));
    let out = rest.get(1).map(PathBuf::from);
    if let Some(out) = &out {
        std::fs::create_dir_all(out).expect("out folder");
    }
    let bios: Vec<Vec<u8>> = ["scph5501.bin", "scph5502.bin", "scph5500.bin"].iter().map(|f| std::fs::read(Path::new(bios).join(f)).expect("bios")).collect();
    let discs: Vec<PathBuf> = std::fs::read_to_string(list)
        .expect("list")
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty() && !l.starts_with('#'))
        .map(PathBuf::from)
        .collect();
    let threads = std::env::var("PSX_THREADS")
        .ok()
        .and_then(|t| t.parse().ok())
        .unwrap_or_else(|| std::thread::available_parallelism().map_or(4, |n| n.get() / 2).max(1));
    let queue = Mutex::new(discs.iter());
    println!("disc\tpictures\tlate pictures\tlate screens\tblack\tfps\tend");
    std::thread::scope(|s| {
        for _ in 0..threads {
            s.spawn(|| {
                loop {
                    let Some(path) = queue.lock().unwrap().next() else { break };
                    let line = match std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| run(&bios, path, frames, out.as_deref()))) {
                        Ok(line) => line,
                        Err(e) => {
                            let why = e.downcast_ref::<String>().cloned().or_else(|| e.downcast_ref::<&str>().map(|s| s.to_string())).unwrap_or_default();
                            format!("\t\t\t\t\tpanic: {why}")
                        }
                    };
                    println!("{}{line}", name(path));
                }
            });
        }
    });
}

fn name(path: &Path) -> String {
    path.file_stem().unwrap_or_default().to_string_lossy().into_owned()
}

fn run(bios: &[Vec<u8>], path: &Path, frames: u32, out: Option<&Path>) -> String {
    let open = |p: &Path| -> std::io::Result<Box<dyn ReadSeek>> { Ok(Box::new(BufReader::new(File::open(p)?))) };
    let dir = path.parent().unwrap_or(Path::new(".")).to_path_buf();
    let mut beside = |name: &str| open(&dir.join(name));
    let file = path.file_name().unwrap().to_string_lossy();
    let d = disc::open(&file, open(path).expect("disc"), &mut beside).expect("disc");
    let mut d = disc::with_sbi(&file, d, &mut beside);
    let region = match tessera_psx::cdrom::disc_region(d.as_mut()) {
        b'E' => 1,
        b'I' => 2,
        _ => 0,
    };
    let mut psx = Psx::new(&bios[region]).expect("bios");
    psx.use_recompiler(true).expect("recompiler");
    psx.bus.cdrom.insert(Some(d));
    psx.bus.sio.insert_card(0, None);
    let mut fb = Framebuffer::new(1, 1);
    let (mut pictures, mut late_pictures) = (0, 0);
    let mut screens = BTreeSet::new();
    let late = frames - frames / 3;
    let start = Instant::now();
    for frame in 0..frames {
        // Start, then Cross a second later, every two seconds.
        let mut input = InputState::default();
        if frame >= PRESS_FROM && frame % 60 < 6 {
            input.set(if frame / 60 % 2 == 0 { Button::Start } else { Button::South }, true);
        }
        psx.bus.sio.set_input(&input);
        psx.run_frame();
        psx.bus.spu.out.clear();
        let new = psx.bus.gpu.take_new_picture() as u32;
        pictures += new;
        if frame >= late {
            late_pictures += new;
            if frame % 30 == 0 {
                psx.bus.gpu.display(&mut fb);
                let mut h = std::collections::hash_map::DefaultHasher::new();
                fb.pixels.hash(&mut h);
                screens.insert(h.finish());
            }
        }
        if let Some(out) = out
            && (frame + 1) % (frames / 4).max(1) == 0
        {
            psx.bus.gpu.display(&mut fb);
            save(&out.join(format!("{} {:05}.png", name(path), frame + 1)), &fb);
        }
    }
    let fps = frames as f64 / start.elapsed().as_secs_f64();
    psx.bus.gpu.display(&mut fb);
    let black = fb.pixels.chunks(4).all(|p| p[0] < 16 && p[1] < 16 && p[2] < 16);
    format!("\t{pictures}\t{late_pictures}\t{}\t{}\t{fps:.0}\tpc {:08x}", screens.len(), if black { "black" } else { "" }, psx.cpu.pc)
}

fn save(path: &Path, fb: &Framebuffer) {
    let mut enc = png::Encoder::new(File::create(path).expect("png"), fb.width, fb.height);
    enc.set_color(png::ColorType::Rgba);
    enc.set_depth(png::BitDepth::Eight);
    enc.write_header().expect("png").write_image_data(&fb.pixels).expect("png");
}
