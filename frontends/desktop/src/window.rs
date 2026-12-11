//! The window extras Slint's own window API lacks, through winit.

use std::sync::OnceLock;

use slint::winit_030::WinitWindowAccessor;
use slint::winit_030::winit::window::{Icon, WindowAttributes};
use tessera_app::DesktopWindow;

pub struct WinitWindow;

impl DesktopWindow for WinitWindow {
    fn monitor_size(&self, window: &slint::Window) -> Option<(u32, u32)> {
        window
            .with_winit_window(|w| w.current_monitor())
            .flatten()
            .map(|m| (m.size().width, m.size().height))
    }
}

/// Every window gets the app icon (Slint makes a new one when a skin is
/// swapped in its own window). macOS ignores it: there it's the bundle's.
pub fn with_app_icon(attributes: WindowAttributes) -> WindowAttributes {
    attributes.with_window_icon(app_icon())
}

/// The app icon (assets/icons/tessera-512.png), decoded once.
fn app_icon() -> Option<Icon> {
    static ICON: OnceLock<Option<Icon>> = OnceLock::new();
    ICON.get_or_init(|| {
        decode(include_bytes!("../../../assets/icons/tessera-512.png"))
            .and_then(|(rgba, w, h)| Icon::from_rgba(rgba, w, h).ok())
            .or_else(|| {
                log::warn!("the app icon doesn't decode");
                None
            })
    })
    .clone()
}

/// A PNG as 8-bit RGBA, with its width and height.
fn decode(bytes: &[u8]) -> Option<(Vec<u8>, u32, u32)> {
    let mut decoder = png::Decoder::new(std::io::Cursor::new(bytes));
    decoder.set_transformations(png::Transformations::EXPAND | png::Transformations::STRIP_16);
    let mut reader = decoder.read_info().ok()?;
    let mut buf = vec![0; reader.output_buffer_size()?];
    let info = reader.next_frame(&mut buf).ok()?;
    buf.truncate(info.buffer_size());
    let rgba = match info.color_type {
        png::ColorType::Rgba => buf,
        png::ColorType::Rgb => buf
            .chunks(3)
            .flat_map(|p| [p[0], p[1], p[2], 255])
            .collect(),
        png::ColorType::GrayscaleAlpha => buf
            .chunks(2)
            .flat_map(|p| [p[0], p[0], p[0], p[1]])
            .collect(),
        png::ColorType::Grayscale => buf.iter().flat_map(|&g| [g, g, g, 255]).collect(),
        png::ColorType::Indexed => return None,
    };
    Some((rgba, info.width, info.height))
}

#[cfg(test)]
mod tests {
    #[test]
    fn the_app_icon_decodes() {
        let (rgba, w, h) =
            super::decode(include_bytes!("../../../assets/icons/tessera-512.png")).unwrap();
        assert_eq!((w, h, rgba.len()), (512, 512, 512 * 512 * 4));
        assert!(super::app_icon().is_some());
    }
}
