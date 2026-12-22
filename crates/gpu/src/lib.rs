//! GPU code shared by the app and, later, by GPU-emulating systems.
//!
//! Today it owns the device: [`GpuDevice`] creates the `VkDevice` with `ash`
//! and wraps it for wgpu, so the UI (Slint), the game pass and raw Vulkan
//! renderers all use one device.
//!
//! Vulkan is the single graphics API on Windows, Linux and Android. macOS
//! (MoltenVK or Metal) is an open question; there, [`GpuDevice::get`] fails
//! and the app falls back to the device Slint makes.

mod device;

pub use device::{GpuDevice, native_device};
pub use spin_on::spin_on;
/// The wgpu version shared with Slint (`slint::wgpu_30`).
pub use wgpu;

/// Draws a system's picture on the GPU: what its frames left
/// (`tessera_core::System::hardware_video`), drawn, and the picture to
/// show, with its size.
pub trait HardwareRenderer {
    fn render(&mut self, work: &mut dyn std::any::Any) -> Option<(&wgpu::Texture, (u32, u32))>;
}
