//! Run a PlayStation game on the recompiler and the interpreter side by
//! side, and stop at the first difference: after every block the
//! interpreter catches up to the same cycle and the CPUs must match; after
//! every frame, RAM and VRAM too.
//!
//!   cargo run --release -p tessera-loader --example psx_lockstep -- <bios> <disc or .exe> [frames]

use std::fs::File;
use std::io::BufReader;
use std::path::Path;

use tessera_loader::{ReadSeek, disc};
use tessera_psx::machine::Psx;

fn console(bios: &[u8], path: &Path) -> Psx {
    let mut psx = Psx::new(bios).expect("bios");
    // A test program, started as the BIOS hands over to its shell.
    if path.extension().is_some_and(|e| e.eq_ignore_ascii_case("exe")) {
        psx.boot_exe(&std::fs::read(path).expect("exe")).expect("boot");
        return psx;
    }
    let open = |p: &Path| -> std::io::Result<Box<dyn ReadSeek>> { Ok(Box::new(BufReader::new(File::open(p)?))) };
    let dir = path.parent().unwrap_or(Path::new(".")).to_path_buf();
    let mut beside = |name: &str| open(&dir.join(name));
    let name = path.file_name().unwrap().to_string_lossy();
    let d = disc::open(&name, open(path).expect("disc"), &mut beside).expect("disc");
    psx.bus.cdrom.insert(Some(d));
    psx
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [bios, disc, rest @ ..] = &args[..] else {
        eprintln!("usage: psx_lockstep <bios> <disc or .exe> [frames]");
        std::process::exit(2);
    };
    let frames: u32 = rest.first().map_or(600, |f| f.parse().expect("frames"));
    let bios = std::fs::read(bios).expect("bios");
    let mut a = console(&bios, Path::new(disc));
    let mut b = console(&bios, Path::new(disc));
    b.use_recompiler(true).expect("recompiler");
    for frame in 0..frames {
        let end = b.cpu.cycles + b.bus.frame_length() as u64;
        while b.cpu.cycles < end {
            let start = b.cpu.clone();
            b.jit.as_mut().unwrap().step(&mut b.cpu, &mut b.bus, end);
            while a.cpu.cycles < b.cpu.cycles {
                a.step();
            }
            if a.cpu != b.cpu {
                eprintln!("frame {frame}: the CPUs differ after the block at {:08x}", start.pc);
                eprintln!("start       {start:x?}");
                eprintln!("interpreter {:x?}", a.cpu);
                eprintln!("recompiler  {:x?}", b.cpu);
                std::process::exit(1);
            }
        }
        if a.bus.ram != b.bus.ram || a.bus.gpu.vram != b.bus.gpu.vram {
            eprintln!("frame {frame}: memory differs");
            std::process::exit(1);
        }
    }
    println!("{frames} frames the same; {:?}", b.jit.as_ref().unwrap().stats);
}
