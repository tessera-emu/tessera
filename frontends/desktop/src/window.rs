//! The window extras Slint's own window API lacks, through winit.

use slint::winit_030::WinitWindowAccessor;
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
