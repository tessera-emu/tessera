//! Run a PlayStation game or test program with the hardware renderer
//! drawing beside the software GPU, and compare: VRAM halfword by halfword
//! (at 1×, where they should agree) and the pictures.
//!
//!   cargo run --release -p tessera-loader --example psx_hw_check -- <bios> <disc or .exe> [frames] [scale] [out] [console|fine|off]
//!
//! Every 100 frames (and at the end) it prints how many halfwords of VRAM
//! differ, and with `out` (which has `{}` in it) saves the software and
//! hardware pictures side by side. `TESSERA_PGXP` draws with the corners
//! the GTE projected (PGXP), so VRAM differs where there's 3D.

use std::fs::File;
use std::io::BufReader;
use std::path::Path;

use tessera_core::Framebuffer;
use tessera_loader::{ReadSeek, disc};
use tessera_psx::draws::{Colors, Draw, Recording};
use tessera_psx::hw::Renderer;
use tessera_psx::machine::Psx;

fn console(bios: &[u8], path: &Path) -> Psx {
    let mut psx = Psx::new(bios).expect("bios");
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
    let [bios, game, rest @ ..] = &args[..] else {
        eprintln!("usage: psx_hw_check <bios> <disc or .exe> [frames] [scale] [out]");
        std::process::exit(2);
    };
    let frames: u32 = rest.first().map_or(600, |f| f.parse().expect("frames"));
    let scale: u32 = rest.get(1).map_or(1, |f| f.parse().expect("scale"));
    let out = rest.get(2);
    // How often to compare and save: `PSX_EVERY` frames (100).
    let every: u32 = std::env::var("PSX_EVERY").ok().and_then(|e| e.parse().ok()).unwrap_or(100);
    // Tessera's Vulkan device, else the platform's own (Metal on macOS).
    let (device, queue) = match tessera_gpu::GpuDevice::get() {
        Ok(gpu) => (gpu.device.clone(), gpu.queue.clone()),
        Err(_) => {
            let (_, _, device, queue) = tessera_gpu::native_device().expect("a GPU");
            (device, queue)
        }
    };
    let mut renderer = Renderer::new(&device, &queue, scale);
    renderer.set_colors(match rest.get(3).map(String::as_str) {
        Some("fine") => Colors::Fine,
        Some("off") => Colors::True,
        _ => Colors::Console,
    });
    let mut psx = console(&std::fs::read(bios).expect("bios"), Path::new(game));
    psx.use_recompiler(true).expect("recompiler");
    psx.bus.gpu.recording = Some(Recording { draws: Vec::new(), full: true });
    psx.bus.set_pgxp(std::env::var_os("TESSERA_PGXP").is_some());
    let mut worst = 0;
    // The software picture every frame, as the system makes it: 480i's
    // older field is filled in from what changed since the last one.
    let mut fb = Framebuffer::new(1, 1);
    // Triangles drawn since the last report, how many at finer corners, how
    // many of those textured, and how many of those with every corner's
    // depth (in perspective).
    let (mut triangles, mut fine, mut textured, mut deep) = (0, 0, 0, 0);
    // Lines drawn at finer ends.
    let mut lines = 0;
    for frame in 1..=frames {
        psx.run_frame();
        let info = psx.bus.gpu.display_info();
        let mut rec = psx.bus.gpu.recording.take().unwrap();
        for d in &rec.draws {
            match d {
                Draw::Triangle { fine: f, state, .. } => {
                    triangles += 1;
                    fine += f.is_some() as u32;
                    textured += (f.is_some() && state.texture.is_some()) as u32;
                    deep += f.as_ref().is_some_and(|f| state.texture.is_some() && f.z.iter().all(|&z| z > 0)) as u32;
                }
                Draw::Line { .. } => lines += 1,
                _ => {}
            }
        }
        renderer.render(&mut rec, &psx.bus.gpu.vram, &info);
        psx.bus.gpu.recording = Some(rec);
        psx.bus.gpu.display(&mut fb);
        if frame % every == 0 || frame == frames {
            let hw = renderer.read_vram();
            let sw = &psx.bus.gpu.vram;
            let differ: Vec<usize> = (0..sw.len()).filter(|&i| sw[i] != hw[i]).collect();
            worst = worst.max(differ.len());
            let sample: Vec<String> = differ.iter().take(4).map(|&i| format!("({}, {}) {:04x}/{:04x}", i % 1024, i / 1024, sw[i], hw[i])).collect();
            let bbox = differ.iter().fold([1024, 512, 0, 0], |b, &i| [b[0].min(i % 1024), b[1].min(i / 1024), b[2].max(i % 1024), b[3].max(i / 1024)]);
            println!("frame {frame}: {} halfwords differ {} in {bbox:?}", differ.len(), sample.join(" "));
            if psx.bus.gte.pgxp {
                println!("  triangles: {triangles}, {fine} at finer corners, {textured} of them textured, {deep} in perspective");
                println!("  lines at finer ends: {lines}");
                (triangles, fine, textured, deep, lines) = (0, 0, 0, 0, 0);
            }
            let (w, h, pixels) = renderer.read_picture().expect("a picture");
            if (w, h) == (fb.width, fb.height) {
                let off = (0..pixels.len()).step_by(4).filter(|&i| pixels[i..i + 3] != fb.pixels[i..i + 3]).count();
                println!("  picture: {off} pixels differ");
            }
            if let Some(out) = out {
                save(&out.replace("{}", &format!("{frame:05}")), &fb, (w, h, &pixels));
            }
        }
    }
    println!("most differing: {worst}");
}

/// The software picture (scaled up to the hardware one's size) beside the
/// hardware one.
fn save(path: &str, fb: &Framebuffer, (w, h, hw): (u32, u32, &[u8])) {
    let (sw_w, sw_h) = (fb.width.max(1), fb.height.max(1));
    let mut both = vec![0u8; (w * 2 * h * 4) as usize];
    for y in 0..h {
        for x in 0..w {
            let (sx, sy) = ((x * sw_w / w).min(sw_w - 1), (y * sw_h / h).min(sw_h - 1));
            let si = ((sy * fb.width + sx) * 4) as usize;
            let o = ((y * w * 2 + x) * 4) as usize;
            if si + 4 <= fb.pixels.len() {
                both[o..o + 4].copy_from_slice(&fb.pixels[si..si + 4]);
            }
            let hi = ((y * w + x) * 4) as usize;
            let o = ((y * w * 2 + w + x) * 4) as usize;
            both[o..o + 4].copy_from_slice(&hw[hi..hi + 4]);
        }
    }
    let mut enc = png::Encoder::new(File::create(path).expect("png"), w * 2, h);
    enc.set_color(png::ColorType::Rgba);
    enc.set_depth(png::BitDepth::Eight);
    enc.write_header().expect("png").write_image_data(&both).expect("png");
}
