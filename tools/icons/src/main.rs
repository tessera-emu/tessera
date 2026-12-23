//! Makes every app icon Tessera ships from `assets/icons/tessera.svg`, for
//! each release channel: Stable as drawn, Beta with an orange ring, Dev with
//! a green one (see `docs/development/releases.md`).
//!
//! `cargo run -p tessera-icons` writes them to `assets/icons/<channel>/`;
//! `cargo run -p tessera-icons -- --check` only says whether the files there
//! are what the SVG makes (CI runs it).
//!
//! Per channel:
//! - `tessera.svg`: the icon with its ring, for Linux's `scalable` size
//! - `tessera-<size>.png` at 16–1024 px: Linux's hicolor sizes, the window
//! - `tessera.ico`: 16–256 px, for the Windows `.exe`
//! - `tessera.icns`: macOS, the square on Apple's grid (824 of 1024 px)
//! - `android/mipmap-<density>/ic_launcher.png`: the launcher icon, and
//!   `ic_launcher_{foreground,background,monochrome}.png` with
//!   `mipmap-anydpi-v26/ic_launcher.xml`: the adaptive icon made of them

use std::path::{Path, PathBuf};
use std::process::ExitCode;

use resvg::{tiny_skia, usvg};

/// A release channel and the color of its ring (none for Stable).
struct Channel {
    name: &'static str,
    ring: Option<&'static str>,
}

const CHANNELS: [Channel; 3] = [
    Channel {
        name: "stable",
        ring: None,
    },
    // The design's accent (Theme.orange).
    Channel {
        name: "beta",
        ring: Some("#FF8A3D"),
    },
    // The FPS counter's dot (Theme.ok).
    Channel {
        name: "dev",
        ring: Some("#5EE0A0"),
    },
];

const PNG_SIZES: [u32; 9] = [16, 24, 32, 48, 64, 128, 256, 512, 1024];
const ICO_SIZES: [u32; 7] = [16, 24, 32, 48, 64, 128, 256];
/// The `.icns` entries: OSType and pixels (the `@2x` ones are ic10–ic14).
const ICNS: [(&[u8; 4], u32); 10] = [
    (b"icp4", 16),
    (b"icp5", 32),
    (b"ic11", 32),
    (b"ic12", 64),
    (b"ic07", 128),
    (b"ic13", 256),
    (b"ic08", 256),
    (b"ic14", 512),
    (b"ic09", 512),
    (b"ic10", 1024),
];
/// Android's launcher icon at each density.
const ANDROID: [(&str, u32); 5] = [
    ("mdpi", 48),
    ("hdpi", 72),
    ("xhdpi", 96),
    ("xxhdpi", 144),
    ("xxxhdpi", 192),
];

/// The SVG's own size, which the ring is measured in.
const VIEW: f32 = 512.0;
/// The square's corner radius in the SVG.
const CORNER: f32 = 112.0;
/// How wide the ring is, in the SVG's units: about 5% of the icon.
const RING: f32 = 28.0;
/// The narrowest the ring may get on screen, so 16 px still shows it.
const RING_MIN_PX: f32 = 1.6;

fn main() -> ExitCode {
    let check = std::env::args().any(|a| a == "--check");
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let icons = root.join("assets/icons");
    let source = match std::fs::read_to_string(icons.join("tessera.svg")) {
        Ok(s) => s,
        Err(e) => {
            eprintln!("can't read assets/icons/tessera.svg: {e}");
            return ExitCode::FAILURE;
        }
    };
    let mut stale = Vec::new();
    for channel in &CHANNELS {
        let dir = icons.join(channel.name);
        for (path, bytes) in files(&source, channel) {
            let path = dir.join(path);
            if check {
                if std::fs::read(&path).ok().as_deref() != Some(&bytes[..]) {
                    stale.push(path);
                }
            } else if let Err(e) = write(&path, &bytes) {
                eprintln!("can't write {}: {e}", path.display());
                return ExitCode::FAILURE;
            }
        }
    }
    if !stale.is_empty() {
        eprintln!("These icons don't match assets/icons/tessera.svg:");
        for path in stale {
            eprintln!("  {}", path.strip_prefix(&root).unwrap_or(&path).display());
        }
        eprintln!("Run `cargo run -p tessera-icons` and commit what it writes.");
        return ExitCode::FAILURE;
    }
    if !check {
        println!("Wrote the icons in assets/icons/{{stable,beta,dev}}.");
    }
    ExitCode::SUCCESS
}

fn write(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    std::fs::write(path, bytes)
}

/// Every file of a channel: its path in the channel's folder, and bytes.
fn files(source: &str, channel: &Channel) -> Vec<(PathBuf, Vec<u8>)> {
    let mut out = Vec::new();
    out.push((
        PathBuf::from("tessera.svg"),
        ringed(source, channel, VIEW).into_bytes(),
    ));
    for size in PNG_SIZES {
        out.push((
            PathBuf::from(format!("tessera-{size}.png")),
            render(source, channel, size, size as f32),
        ));
    }
    let ico_images: Vec<(u32, Vec<u8>)> = ICO_SIZES
        .iter()
        .map(|&size| (size, render(source, channel, size, size as f32)))
        .collect();
    out.push((PathBuf::from("tessera.ico"), ico(&ico_images)));
    // macOS draws the square smaller than the canvas (Apple's grid).
    let icns_images: Vec<(&[u8; 4], Vec<u8>)> = ICNS
        .iter()
        .map(|&(kind, size)| {
            let inner = size as f32 * 824.0 / 1024.0;
            (kind, render(source, channel, size, inner))
        })
        .collect();
    out.push((PathBuf::from("tessera.icns"), icns(&icns_images)));
    for (density, size) in ANDROID {
        out.push((
            PathBuf::from(format!("android/mipmap-{density}/ic_launcher.png")),
            render(source, channel, size, size as f32),
        ));
    }
    // Android's adaptive icon: layers 108 dp square (the launcher icon is
    // 48 dp), of which the launcher's mask shows the middle 72 dp.
    let layers = adaptive_layers(source, channel);
    for (density, size) in ANDROID {
        for (layer, svg) in &layers {
            out.push((
                PathBuf::from(format!("android/mipmap-{density}/ic_launcher_{layer}.png")),
                render_svg(svg, size * 108 / 48),
            ));
        }
    }
    out.push((
        PathBuf::from("android/mipmap-anydpi-v26/ic_launcher.xml"),
        ADAPTIVE_ICON.as_bytes().to_vec(),
    ));
    out
}

/// The adaptive icon, from its layers; `monochrome` is Android 13's themed
/// icon, which the launcher tints (so it can't show the channel).
const ADAPTIVE_ICON: &str = r#"<?xml version="1.0" encoding="utf-8"?>
<adaptive-icon xmlns:android="http://schemas.android.com/apk/res/android">
    <background android:drawable="@mipmap/ic_launcher_background" />
    <foreground android:drawable="@mipmap/ic_launcher_foreground" />
    <monochrome android:drawable="@mipmap/ic_launcher_monochrome" />
</adaptive-icon>
"#;

/// The adaptive icon's layers as SVGs 108 units square: the tiles
/// (foreground); the dark square's color with the channel's ring
/// (background), a circle, since the launcher picks the mask's shape and a
/// circle shows whole in every one; and the tiles in one color
/// (monochrome). The source's first element is the dark square; the rest
/// are tiles.
fn adaptive_layers(source: &str, channel: &Channel) -> [(&'static str, String); 3] {
    let start = source.find("<rect").expect("the icon's dark square");
    let end = start + source[start..].find("/>").expect("a closed element") + 2;
    let color = attribute(&source[start..end], "fill").unwrap_or("#000000");
    let tiles = &source[end..source.rfind("</svg>").expect("the end of the SVG")];
    // The tiles span 92–420 of the 512 square. They're 42 dp here, so
    // their corners (29.7 dp from the middle) stay inside the ring (32 dp)
    // and the 66 dp circle every mask leaves.
    let scale = 42.0 / 328.0;
    let shift = 54.0 - 256.0 * scale;
    let svg = |body: &str| {
        format!("<svg xmlns=\"http://www.w3.org/2000/svg\" viewBox=\"0 0 108 108\">{body}</svg>")
    };
    let group = |tiles: &str| {
        svg(&format!(
            "<g transform=\"translate({shift} {shift}) scale({scale})\">{tiles}</g>"
        ))
    };
    // Along the edge of a round mask (radius 36), as wide as the square
    // icon's ring is for its size.
    let ring = channel.ring.map_or(String::new(), |color| {
        format!(
            "<circle cx=\"54\" cy=\"54\" r=\"34\" fill=\"none\" stroke=\"{color}\" stroke-width=\"4\"/>"
        )
    });
    [
        ("foreground", group(tiles)),
        (
            "background",
            svg(&format!(
                "<rect width=\"108\" height=\"108\" fill=\"{color}\"/>{ring}"
            )),
        ),
        ("monochrome", group(&one_color(tiles))),
    ]
}

/// The value of attribute `name` in one element's markup.
fn attribute<'a>(element: &'a str, name: &str) -> Option<&'a str> {
    let key = format!(" {name}=\"");
    let start = element.find(&key)? + key.len();
    let len = element[start..].find('"')?;
    Some(&element[start..start + len])
}

/// The markup with every fill white.
fn one_color(markup: &str) -> String {
    let mut out = String::with_capacity(markup.len());
    let mut rest = markup;
    while let Some(at) = rest.find("fill=\"") {
        let value = at + "fill=\"".len();
        out.push_str(&rest[..value]);
        out.push_str("#ffffff");
        rest = &rest[value..];
        rest = &rest[rest.find('"').unwrap_or(0)..];
    }
    out.push_str(rest);
    out
}

/// A PNG `size` pixels square of a square SVG.
fn render_svg(svg: &str, size: u32) -> Vec<u8> {
    let tree = usvg::Tree::from_str(svg, &usvg::Options::default(), &usvg::Resolvers::default()).expect("the layer SVG parses");
    let mut pixmap = tiny_skia::Pixmap::new(size, size).expect("a nonzero size");
    let scale = size as f32 / tree.size().width();
    resvg::render(
        &tree,
        tiny_skia::Transform::from_scale(scale, scale),
        &mut pixmap.as_mut(),
    );
    pixmap.encode_png().expect("a PNG")
}

/// The SVG with the channel's ring along the square's edge, sized for
/// drawing the square `px` pixels wide (the ring never gets thinner than
/// [`RING_MIN_PX`] on screen).
fn ringed(source: &str, channel: &Channel, px: f32) -> String {
    let Some(color) = channel.ring else {
        return source.to_string();
    };
    let width = RING.max(RING_MIN_PX * VIEW / px);
    let inset = width / 2.0;
    let side = VIEW - width;
    let radius = (CORNER - inset).max(0.0);
    let ring = format!(
        "<rect x=\"{inset}\" y=\"{inset}\" width=\"{side}\" height=\"{side}\" rx=\"{radius}\" \
         fill=\"none\" stroke=\"{color}\" stroke-width=\"{width}\"/>"
    );
    match source.rfind("</svg>") {
        Some(end) => format!("{}{ring}{}", &source[..end], &source[end..]),
        None => source.to_string(),
    }
}

/// A PNG `size` pixels square with the icon drawn `inner` pixels wide in
/// its middle.
fn render(source: &str, channel: &Channel, size: u32, inner: f32) -> Vec<u8> {
    let svg = ringed(source, channel, inner);
    let tree = usvg::Tree::from_str(&svg, &usvg::Options::default(), &usvg::Resolvers::default()).expect("the icon SVG parses");
    let mut pixmap = tiny_skia::Pixmap::new(size, size).expect("a nonzero size");
    let scale = inner / tree.size().width();
    let offset = (size as f32 - inner) / 2.0;
    let transform = tiny_skia::Transform::from_scale(scale, scale).post_translate(offset, offset);
    resvg::render(&tree, transform, &mut pixmap.as_mut());
    pixmap.encode_png().expect("a PNG")
}

/// An `.ico` of PNG images (Windows Vista and later read PNG entries).
fn ico(images: &[(u32, Vec<u8>)]) -> Vec<u8> {
    let mut out = Vec::new();
    out.extend(0u16.to_le_bytes()); // reserved
    out.extend(1u16.to_le_bytes()); // an icon
    out.extend((images.len() as u16).to_le_bytes());
    let mut offset = 6 + 16 * images.len() as u32;
    for (size, png) in images {
        // 0 stands for 256.
        let side = if *size >= 256 { 0 } else { *size as u8 };
        out.extend([side, side, 0, 0]);
        out.extend(1u16.to_le_bytes()); // color planes
        out.extend(32u16.to_le_bytes()); // bits per pixel
        out.extend((png.len() as u32).to_le_bytes());
        out.extend(offset.to_le_bytes());
        offset += png.len() as u32;
    }
    for (_, png) in images {
        out.extend(png);
    }
    out
}

/// An `.icns` of PNG images.
fn icns(images: &[(&[u8; 4], Vec<u8>)]) -> Vec<u8> {
    let total: usize = 8 + images.iter().map(|(_, png)| 8 + png.len()).sum::<usize>();
    let mut out = Vec::with_capacity(total);
    out.extend(b"icns");
    out.extend((total as u32).to_be_bytes());
    for (kind, png) in images {
        out.extend(*kind);
        out.extend(((8 + png.len()) as u32).to_be_bytes());
        out.extend(png);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ico_entries_point_at_their_pngs() {
        let data = ico(&[(16, vec![1, 2, 3]), (256, vec![4, 5])]);
        assert_eq!(&data[4..6], &2u16.to_le_bytes());
        // The second entry: 256 written as 0, its two bytes after the first's three.
        let entry = &data[6 + 16..6 + 32];
        assert_eq!(entry[0], 0);
        assert_eq!(u32::from_le_bytes(entry[8..12].try_into().unwrap()), 2);
        let offset = u32::from_le_bytes(entry[12..16].try_into().unwrap()) as usize;
        assert_eq!(&data[offset..], &[4, 5]);
    }

    #[test]
    fn icns_length_covers_the_whole_file() {
        let data = icns(&[(b"ic07", vec![0; 10])]);
        assert_eq!(&data[..4], b"icns");
        assert_eq!(
            u32::from_be_bytes(data[4..8].try_into().unwrap()) as usize,
            data.len()
        );
        assert_eq!(&data[8..12], b"ic07");
    }

    #[test]
    fn adaptive_layers_split_the_square_from_the_tiles() {
        let svg = "<svg viewBox=\"0 0 512 512\"><rect width=\"512\" fill=\"#171a21\"/>\
                   <rect x=\"92\" fill=\"#e2674a\"/></svg>";
        let [(_, fg), (_, bg), (_, mono)] = adaptive_layers(svg, &CHANNELS[1]);
        assert!(fg.contains("#e2674a") && !fg.contains("#171a21"));
        assert!(bg.contains("fill=\"#171a21\"") && bg.contains("stroke=\"#FF8A3D\""));
        assert!(mono.contains("fill=\"#ffffff\"") && !mono.contains("#e2674a"));
        let [_, (_, stable_bg), _] = adaptive_layers(svg, &CHANNELS[0]);
        assert!(!stable_bg.contains("circle"));
    }

    #[test]
    fn stable_has_no_ring_and_the_others_do() {
        let svg = "<svg viewBox=\"0 0 512 512\"><rect width=\"512\" height=\"512\"/></svg>";
        assert_eq!(ringed(svg, &CHANNELS[0], 512.0), svg);
        let beta = ringed(svg, &CHANNELS[1], 512.0);
        assert!(beta.contains("stroke=\"#FF8A3D\"") && beta.ends_with("</svg>"));
        // At 16 px the ring widens to stay visible.
        assert!(ringed(svg, &CHANNELS[2], 16.0).contains("stroke-width=\"51.2\""));
    }
}
