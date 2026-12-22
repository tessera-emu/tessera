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
    // `PSX_AFFINE`: finer corners without textures in perspective.
    renderer.perspective = std::env::var_os("PSX_AFFINE").is_none();
    let mut psx = console(&std::fs::read(bios).expect("bios"), Path::new(game));
    psx.use_recompiler(true).expect("recompiler");
    // `PSX_STATE`: start from a save state of the app's (a `.state` file),
    // to check a place in a game that only play reaches.
    if let Some(path) = std::env::var_os("PSX_STATE") {
        use tessera_psx::state::Field;
        let file = std::fs::read(path).expect("state");
        // The app's wrapper: magic, version, the system's id, 8 bytes.
        let mut r = tessera_core::StateReader::new(&file[7 + file[6] as usize + 8..]);
        r.section(*b"PSX0").expect("a PlayStation state");
        assert!(r.bool().expect("state"), "the state has no machine");
        let _disc_and_lid = (r.u8().expect("state"), r.u32().expect("state"));
        psx.take(&mut r).expect("state");
    }
    // `PSX_REC`: play back a recording of the app's (a `.trec` file, from
    // the pause menu's Recordings): its state, then its buttons frame by
    // frame, to see exactly what was seen in play.
    let mut played = std::env::var_os("PSX_REC").map(|path| {
        use tessera_psx::state::Field;
        let file = std::fs::read(path).expect("recording");
        let mut at = 6;
        let mut take = |n: usize| {
            at += n;
            &file[at - n..at]
        };
        let u32_of = |b: &[u8]| u32::from_le_bytes(b.try_into().unwrap());
        let id = take(1)[0] as usize;
        take(id + 4);
        for _ in 0..u32_of(take(4)) {
            let n = u32_of(take(4)) as usize;
            take(n);
        }
        let n = u32_of(take(4)) as usize;
        let mut r = tessera_core::StateReader::new(take(n));
        r.section(*b"PSX0").expect("a PlayStation state");
        assert!(r.bool().expect("state"), "the state has no machine");
        let _disc_and_lid = (r.u8().expect("state"), r.u32().expect("state"));
        psx.take(&mut r).expect("state");
        // Each frame's input, the runs spread out.
        let mut inputs = Vec::new();
        for _ in 0..u32_of(take(4)) {
            let (frames, buttons, analog) = (u32_of(take(4)), u32_of(take(4)), take(1)[0]);
            let mut input = tessera_core::InputState::from_bits(buttons);
            if analog == 1 {
                let v: Vec<f32> = take(12).chunks(2).map(|b| f32::from(i16::from_le_bytes([b[0], b[1]])) / 32767.0).collect();
                (input.left_stick, input.right_stick, input.triggers) = ((v[0], v[1]), (v[2], v[3]), (v[4], v[5]));
            }
            inputs.extend(std::iter::repeat_n(input, frames as usize));
        }
        inputs.into_iter()
    });
    psx.bus.gpu.recording = Some(Recording { draws: Vec::new(), full: true });
    psx.set_pgxp(std::env::var_os("TESSERA_PGXP").is_some());
    psx.bus.perspective = renderer.perspective;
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
    // `PSX_PAD`: buttons held throughout, as the pad's bits in hex (10 up,
    // 20 right, 40 down, 80 left), to see a place in motion.
    let held: u16 = std::env::var("PSX_PAD").ok().map_or(0, |h| u16::from_str_radix(&h, 16).expect("buttons"));
    // `PSX_TAP=from,to`: Cross and Start tapped by turns every two seconds
    // between those frames, to get through menus into play.
    let tap: Option<Vec<u32>> = std::env::var("PSX_TAP").ok().map(|t| t.split(',').map(|f| f.parse().expect("from,to")).collect());
    let dump = std::env::var_os("PSX_DUMP").is_some();
    for frame in 1..=frames {
        match played.as_mut().map(Iterator::next) {
            Some(Some(input)) => psx.bus.sio.set_input(&input),
            Some(None) => break,
            None => {
                let tapped = match &tap {
                    Some(t) if (t[0]..t[1]).contains(&frame) && frame % 120 < 6 => [0x4000, 0x0008][frame as usize / 120 % 2],
                    _ => 0,
                };
                // The buttons held only once the taps are over.
                let held = if tap.as_ref().is_some_and(|t| frame < t[1]) { 0 } else { held };
                psx.bus.sio.pads[0].buttons = !(held | tapped);
            }
        }
        psx.run_frame();
        let info = psx.bus.gpu.display_info();
        let mut rec = psx.bus.gpu.recording.take().unwrap();
        // As the renderer will, so the counts below are of what it draws.
        tessera_psx::hw::settle(&mut rec.draws);
        at(&rec.draws, frame, "as projected");
        tessera_psx::hw::level_depths(&mut rec.draws);
        tessera_psx::hw::fill_depths(&mut rec.draws);
        at(&rec.draws, frame, "as drawn");
        for d in &rec.draws {
            match d {
                Draw::Triangle { fine: f, state, .. } => {
                    triangles += 1;
                    fine += f.is_some() as u32;
                    textured += (f.is_some() && state.texture.is_some()) as u32;
                    // `PSX_DUMP`: the textured triangles of any size on screen
                    // that are drawn without perspective, and their depths.
                    if dump && let (Some(f), Draw::Triangle { v, .. }) = (f, d) && state.texture.is_some() {
                        let (near, far) = (*f.z.iter().min().unwrap() as i64, *f.z.iter().max().unwrap() as i64);
                        let [l, t, r, b] = state.area.map(|a| a as i32);
                        let span = |c: usize, lo: i32, hi: i32| (v.iter().map(|p| p[c]).max().unwrap().min(hi) - v.iter().map(|p| p[c]).min().unwrap().max(lo)).max(0);
                        let seen = span(0, l, r) * span(1, t, b);
                        if (near <= 0 || far > near * 32) && seen > 300 {
                            println!("F{frame} flat {seen} {v:?} {:?}", f.z.map(|z| z / 4096));
                        }
                    }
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

/// `PSX_AT=x,y,frame`: the textured triangles at finer corners that cover a
/// pixel of either frame buffer around that frame, with their depths and
/// texture coordinates, to see why a texture is drawn as it is.
fn at(draws: &[Draw], frame: u32, when: &str) {
    let Ok(at) = std::env::var("PSX_AT") else { return };
    let a: Vec<i32> = at.split(',').map(|n| n.parse().expect("x,y,frame")).collect();
    for d in draws {
        let Draw::Triangle { v, fine: Some(f), state, .. } = d else { continue };
        let side = |p: [i32; 2], q: [i32; 2], y: i32| (q[0] - p[0]) * (y - p[1]) - (q[1] - p[1]) * (a[0] - p[0]);
        let inside = |y: i32| {
            let e = [side(v[0], v[1], y), side(v[1], v[2], y), side(v[2], v[0], y)];
            e.iter().all(|&x| x >= 0) || e.iter().all(|&x| x <= 0)
        };
        if state.texture.is_some() && frame.abs_diff(a[2] as u32) <= 1 && (inside(a[1]) || inside(a[1] + 240)) {
            println!("{frame} {when}: {v:?} finer {:?} depths {:?} uv {:?}", f.v.map(|c| c.map(|p| (p as f32 / 655.36).round() / 100.0)), f.z.map(|z| z / 4096), f.values.map(|c| [c[3], c[4]]));
        }
    }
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
