//! The window extras Slint's own window API lacks, through winit.

use std::cell::Cell;
use std::sync::OnceLock;

use slint::winit_030::winit::event::{DeviceEvent, DeviceId};
use slint::winit_030::winit::event_loop::ActiveEventLoop;
use slint::winit_030::winit::window::{Icon, WindowAttributes};
use slint::winit_030::{CustomApplicationHandler, EventResult, WinitWindowAccessor};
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

thread_local! {
    /// How far the mouse went since it was last asked, as the mouse itself
    /// says it: the only word of it while it's held in place.
    pub static MOUSE_MOVED: Cell<(f64, f64)> = const { Cell::new((0.0, 0.0)) };
}

/// Saves the game as the event loop exits (see `tessera_app::exiting`), and
/// listens to the mouse.
pub struct AppEvents;

impl CustomApplicationHandler for AppEvents {
    fn device_event(&mut self, _: &ActiveEventLoop, _: DeviceId, event: DeviceEvent) -> EventResult {
        if let DeviceEvent::MouseMotion { delta: (right, down) } = event {
            let (x, y) = MOUSE_MOVED.get();
            MOUSE_MOVED.set((x + right, y + down));
        }
        EventResult::Propagate
    }

    fn exiting(&mut self, _: &ActiveEventLoop) -> EventResult {
        tessera_app::exiting();
        EventResult::Propagate
    }
}

/// What every window gets (Slint makes a new one when a skin is swapped in
/// its own window): the app icon, which macOS ignores (there it's the
/// bundle's), and on Linux the channel's app id, which Wayland compositors
/// (`app_id`) and X11 (`WM_CLASS`) match to the desktop entry and its icon.
pub fn with_app_identity(attributes: WindowAttributes) -> WindowAttributes {
    let attributes = attributes.with_window_icon(app_icon());
    #[cfg(all(
        unix,
        not(any(target_os = "macos", target_os = "ios", target_os = "android"))
    ))]
    let attributes = {
        // X11's trait sets the same field, so one call does both.
        use slint::winit_030::winit::platform::wayland::WindowAttributesExtWayland;
        let id = tessera_app::app_id();
        WindowAttributesExtWayland::with_name(attributes, id, id)
    };
    attributes
}

/// Windows: the taskbar groups windows, pins and Start menu shortcuts by
/// this id, so each channel gets its own button. Set before any window.
pub fn set_app_user_model_id() {
    #[cfg(windows)]
    {
        let id = match tessera_app::CHANNEL {
            "stable" => "TesseraEmu.Tessera",
            "beta" => "TesseraEmu.Tessera.Beta",
            _ => "TesseraEmu.Tessera.Dev",
        };
        let wide: Vec<u16> = id.encode_utf16().chain([0]).collect();
        // SAFETY: a NUL-terminated UTF-16 string that outlives the call.
        let result = unsafe {
            windows_sys::Win32::UI::Shell::SetCurrentProcessExplicitAppUserModelID(wide.as_ptr())
        };
        if result != 0 {
            log::warn!("couldn't set the taskbar id: {result:#x}");
        }
    }
}

/// Windows release builds have no console. The command-line tools write to
/// the terminal they were run from, if there is one.
pub fn attach_console() {
    #[cfg(all(windows, not(debug_assertions)))]
    // SAFETY: no arguments to get wrong; it fails harmlessly without a
    // parent console.
    unsafe {
        windows_sys::Win32::System::Console::AttachConsole(
            windows_sys::Win32::System::Console::ATTACH_PARENT_PROCESS,
        );
    }
}

/// The app icon of the build's release channel, decoded once.
fn app_icon() -> Option<Icon> {
    static ICON: OnceLock<Option<Icon>> = OnceLock::new();
    ICON.get_or_init(|| {
        decode(icon_png(tessera_app::CHANNEL))
            .and_then(|(rgba, w, h)| Icon::from_rgba(rgba, w, h).ok())
            .or_else(|| {
                log::warn!("the app icon doesn't decode");
                None
            })
    })
    .clone()
}

/// A channel's icon, 256 px (`assets/icons/<channel>/`; Dev unless it's a
/// release).
fn icon_png(channel: &str) -> &'static [u8] {
    match channel {
        "stable" => include_bytes!("../../../assets/icons/stable/tessera-256.png"),
        "beta" => include_bytes!("../../../assets/icons/beta/tessera-256.png"),
        _ => include_bytes!("../../../assets/icons/dev/tessera-256.png"),
    }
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
    fn every_channel_icon_decodes() {
        for channel in ["stable", "beta", "dev"] {
            let (rgba, w, h) = super::decode(super::icon_png(channel)).unwrap();
            assert_eq!((w, h, rgba.len()), (256, 256, 256 * 256 * 4));
        }
        assert!(super::app_icon().is_some());
    }
}
