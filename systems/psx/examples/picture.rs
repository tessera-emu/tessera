//! Start a BIOS and save what's on the TV after some frames, as a PNG.
//!
//!   cargo run --release -p tessera-psx --example picture -- <bios> <out.png> [frames]

use tessera_core::Framebuffer;
use tessera_psx::machine::Psx;

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [bios, out, rest @ ..] = &args[..] else {
        eprintln!("usage: picture <bios> <out.png> [frames]");
        std::process::exit(2);
    };
    let frames: u32 = rest.first().map_or(600, |f| f.parse().expect("frames"));
    let mut psx = Psx::new(&std::fs::read(bios).expect("bios")).expect("bios");
    for _ in 0..frames {
        psx.run_frame();
    }
    let mut fb = Framebuffer::new(1, 1);
    psx.bus.gpu.display(&mut fb);
    let mut e = png::Encoder::new(
        std::fs::File::create(out).expect("out"),
        fb.width,
        fb.height,
    );
    e.set_color(png::ColorType::Rgba);
    e.write_header()
        .unwrap()
        .write_image_data(&fb.pixels)
        .unwrap();
    println!("{}x{} after {frames} frames", fb.width, fb.height);
}
