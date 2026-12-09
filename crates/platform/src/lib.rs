//! The boundary between portable emulation code and each OS.
//!
//! Frontends (`frontends/desktop`, `frontends/android`) implement these
//! traits; the emulation loop in a frontend only ever talks to them, so the
//! same loop logic can drive SDL3 on desktop and AAudio/SurfaceView on Android.

use tessera_core::{Framebuffer, InputState};

/// Something that can show a finished frame.
pub trait VideoOutput {
    fn present(&mut self, frame: &Framebuffer) -> Result<()>;
}

/// An audio device consuming interleaved stereo `f32` samples.
pub trait AudioOutput {
    /// Queue samples for playback. Must not block.
    fn queue(&mut self, samples: &[f32]);
    /// Stereo frames currently buffered but not yet played. Frontends use
    /// this for audio-driven sync and dynamic rate control.
    fn buffered_frames(&self) -> usize;
    fn sample_rate(&self) -> u32;
    /// Stop playing while nothing is fed (menus, the app in the
    /// background), so the device can idle. What's buffered stays queued.
    fn pause(&mut self) {}
    /// Play again after [`AudioOutput::pause`].
    fn resume(&mut self) {}
    /// The output devices the user can choose from, by name; empty where
    /// the platform picks (Android).
    fn devices(&self) -> Vec<String> {
        Vec::new()
    }
    /// Play on the named device, or the system default for `None` (or a
    /// device that's gone).
    fn use_device(&mut self, _name: Option<&str>) {}
}

/// Produces the current input snapshot for player `port`.
pub trait InputSource {
    fn poll(&mut self, port: usize) -> InputState;
}

/// Access to user-supplied files (ROMs, BIOS dumps, saves). Abstracted
/// because Android's Storage Access Framework does not expose plain paths.
pub trait Storage {
    fn read(&self, name: &str) -> std::io::Result<Vec<u8>>;
    fn write(&self, name: &str, data: &[u8]) -> std::io::Result<()>;
}

/// Boxed error so this crate stays dependency-free.
pub type Error = Box<dyn std::error::Error + Send + Sync + 'static>;
pub type Result<T> = std::result::Result<T, Error>;
