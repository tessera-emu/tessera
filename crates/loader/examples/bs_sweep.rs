//! Start every Satellaview download in a folder straight in and say what
//! each shows: how many different pictures in its first frames, and
//! whether the last is one flat color.
//!
//! bs_sweep <folder> [--bios <BS-X file>] [--frames n]

use std::collections::HashSet;
use std::sync::Mutex;

use tessera_core::InputState;

fn main() {
    let mut args = std::env::args().skip(1);
    let folder = args.next().expect("a folder of downloads");
    let (mut bios, mut frames) = (None, 1500u32);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--bios" => bios = Some(std::fs::read(args.next().expect("a file")).unwrap()),
            "--frames" => frames = args.next().expect("a number").parse().unwrap(),
            other => panic!("unknown argument {other}"),
        }
    }
    let mut paths: Vec<_> = std::fs::read_dir(&folder).unwrap().map(|e| e.unwrap().path()).filter(|p| p.is_file()).collect();
    paths.sort();
    let next = Mutex::new(paths.iter());
    let lines = Mutex::new(Vec::new());
    std::thread::scope(|scope| {
        for _ in 0..std::thread::available_parallelism().map_or(4, |n| n.get()) {
            scope.spawn(|| {
                loop {
                    let Some(path) = next.lock().unwrap().next() else { break };
                    let name = path.file_name().unwrap().to_string_lossy().into_owned();
                    let line = match std::fs::read(path).map_err(|e| e.to_string()).and_then(|data| tessera_loader::load(&name, data).map_err(|e| e.to_string())) {
                        Err(e) => format!("{name}\tNOT LOADED\t{e}"),
                        Ok(game) => {
                            let mut system = game.system;
                            if let Some(bios) = &bios {
                                system.load_bios("BS-X.bin", bios).unwrap();
                            }
                            let mut seen = HashSet::new();
                            for _ in 0..frames {
                                system.run_frame_with(&[Some(InputState::default())]);
                                seen.insert(system.framebuffer().pixels.iter().fold(0xCBF2_9CE4_8422_2325u64, |sum, &b| (sum ^ b as u64).wrapping_mul(0x0100_0000_01B3)));
                            }
                            let pixels = &system.framebuffer().pixels;
                            let flat = pixels.as_chunks::<4>().0.iter().all(|p| p[..] == pixels[..4]);
                            format!("{name}\t{}\t{}", seen.len(), if flat { "flat" } else { "picture" })
                        }
                    };
                    lines.lock().unwrap().push(line);
                }
            });
        }
    });
    let mut lines = lines.into_inner().unwrap();
    lines.sort();
    for line in lines {
        println!("{line}");
    }
}
