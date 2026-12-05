//! Vulkan renderer built on `ash`.
//!
//! Today it does one job: take a CPU-side [`Framebuffer`] and present it,
//! scaled with integer-preserving aspect ratio and nearest filtering. Later,
//! GPU-emulating systems (PS2 onward) will render into images owned here.
//!
//! Vulkan is the single graphics API on every target: native on Windows,
//! Linux and Android, via MoltenVK on macOS.

mod presenter;

pub use presenter::Presenter;
