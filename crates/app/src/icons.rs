//! The system icons as drawn pictures, shared by everything that shows one
//! at the same size in the same color (`Theme.drawn-at`).
//!
//! Slint has no place in its cache for an SVG loaded at runtime (and its
//! Skia renderer, which Android uses, for none at all), so every card in the
//! library would draw its icon from the SVG anew; and the desktop's renderer
//! makes a texture of its own for each `colorize`. Together that was most of
//! the time a screen of new cards took. A picture embedded in the program
//! does have a place, so each icon is drawn once per size and color and
//! handed over as that.

use std::cell::RefCell;
use std::collections::HashMap;

use i_slint_core::graphics::{ImageInner, SharedImageBuffer, load_image_from_embedded_data};
use slint::{Color, ComponentHandle, Image};
use slint_interpreter::{ComponentInstance, Value};

/// Icons are drawn at multiples of this many pixels, and scaled down to the
/// size asked for: resizing the window goes through every size, and each
/// one drawn is kept.
const STEP: u32 = 16;
const LARGEST: u32 = 1024;

#[derive(Default)]
struct Drawn {
    /// Kept so that its address stays its own.
    _svg: Image,
    /// By size and color.
    pictures: HashMap<(u32, u32), Image>,
}

thread_local! {
    /// What's been drawn, by the SVG's address.
    static DRAWN: RefCell<HashMap<usize, Drawn>> = RefCell::default();
}

/// The skin's `Theme.drawn-at(icon, size, tint)`. Skins without it (their
/// own tokens.slint from before it) draw the icons as they are.
pub fn wire(ui: &ComponentInstance) {
    let weak = ui.as_weak();
    let _ = ui.set_global_callback("Theme", "drawn-at", move |args| {
        let [Value::Image(icon), Value::Number(size), Value::Brush(tint)] = args else {
            return Value::Image(Image::default());
        };
        let scale = weak.upgrade().map_or(1.0, |ui| ui.window().scale_factor());
        Value::Image(drawn(icon, *size as f32 * scale, tint.color()))
    });
}

/// `icon` drawn for a square of `size` pixels, all in `tint`; itself if it
/// isn't an SVG.
fn drawn(icon: &Image, size: f32, tint: Color) -> Image {
    let inner: &ImageInner = icon.into();
    let ImageInner::Svg(svg) = inner else {
        return icon.clone();
    };
    let address = &**svg as *const _ as *const () as usize;
    let size = (size.ceil() as u32).next_multiple_of(STEP).clamp(STEP, LARGEST);
    DRAWN.with_borrow_mut(|all| {
        let of = all.entry(address).or_insert_with(|| Drawn { _svg: icon.clone(), ..Default::default() });
        of.pictures
            .entry((size, tint.as_argb_encoded()))
            .or_insert_with(|| draw(inner, size, tint).unwrap_or_else(|| icon.clone()))
            .clone()
    })
}

/// Draw the SVG as a picture embedded in the program: a PNG of a few KB that
/// stays in memory.
fn draw(svg: &ImageInner, size: u32, tint: Color) -> Option<Image> {
    let SharedImageBuffer::RGBA8Premultiplied(drawn) = svg.render_to_buffer(Some([size, size].into()))? else {
        return None;
    };
    // As `colorize` does: the tint wherever the icon is, as opaque as it is
    // there. (PNG's colors aren't multiplied by their alpha.)
    let pixels: Vec<u8> = drawn
        .as_slice()
        .iter()
        .flat_map(|p| {
            let alpha = (p.a as u32 * tint.alpha() as u32 + 127) / 255;
            [tint.red(), tint.green(), tint.blue(), alpha as u8]
        })
        .collect();
    let mut file = Vec::new();
    let mut png = png::Encoder::new(&mut file, drawn.width(), drawn.height());
    png.set_color(png::ColorType::Rgba);
    png.set_depth(png::BitDepth::Eight);
    png.write_header().ok()?.write_image_data(&pixels).ok()?;
    let file: &'static [u8] = file.leak();
    Some(load_image_from_embedded_data(file.into(), b"png".as_slice().into()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_icon_is_drawn_once_per_size_and_color() {
        let svg = br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 48 48"><path d="M0 0H48V48H0Z"/></svg>"#;
        let icon = Image::load_from_svg_data(svg).unwrap();
        let tint = Color::from_argb_u8(128, 10, 20, 30);
        let a = drawn(&icon, 100.0, tint);
        assert_eq!((a.size().width, a.size().height), (112, 112));
        let pixel = a.to_rgba8().unwrap().as_slice()[112 * 56 + 56];
        assert_eq!([pixel.r, pixel.g, pixel.b, pixel.a], [10, 20, 30, 128]);
        // The same picture, for a slightly smaller size too.
        assert!(a == drawn(&icon, 100.0, tint) && a == drawn(&icon, 97.0, tint));
        assert!(a != drawn(&icon, 50.0, tint));
        assert!(a != drawn(&icon, 100.0, Color::from_rgb_u8(1, 2, 3)));
        // Pictures that aren't SVGs stay as they are.
        assert!(drawn(&a, 30.0, tint) == a);
        assert!(drawn(&Image::default(), 30.0, tint) == Image::default());
    }
}
