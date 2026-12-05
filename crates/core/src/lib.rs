//! Platform-agnostic emulation core.
//!
//! Nothing in this crate (or in any `systems/*` crate) may touch the OS:
//! no files, no windows, no threads, no clocks. Systems receive input and
//! produce video/audio through plain data types, which keeps them portable
//! to every frontend and lets them run headless in CI.

pub mod bus;
pub mod input;
pub mod scheduler;
pub mod state;
pub mod video;

pub use bus::Bus;
pub use input::{Button, InputState};
pub use scheduler::Scheduler;
pub use state::{StateError, StateReader, StateWriter};
pub use video::Framebuffer;

/// Static facts about an emulated system, used by frontends to configure
/// timing and audio before the first frame runs.
#[derive(Debug, Clone)]
pub struct SystemInfo {
    /// Short identifier, e.g. `"gb"`.
    pub id: &'static str,
    /// Human-readable name, e.g. `"Nintendo Game Boy"`.
    pub name: &'static str,
    /// Native refresh rate in frames per second.
    pub frame_rate: f64,
    /// Rate of the interleaved stereo samples produced by [`System::drain_audio`].
    pub audio_sample_rate: u32,
}

/// A complete emulated machine. Every console implements this.
pub trait System {
    fn info(&self) -> SystemInfo;

    /// Emulate until the next frame is complete.
    fn run_frame(&mut self, input: &InputState);

    /// The most recently completed frame.
    fn framebuffer(&self) -> &Framebuffer;

    /// Move all audio generated since the last call into `out` as
    /// interleaved stereo `f32` samples in `[-1.0, 1.0]`.
    fn drain_audio(&mut self, out: &mut Vec<f32>);

    /// Serialize the full machine state.
    fn save_state(&self, w: &mut StateWriter);

    /// Restore state previously written by [`System::save_state`].
    fn load_state(&mut self, r: &mut StateReader) -> Result<(), StateError>;

    /// Reset as if the power button were cycled.
    fn reset(&mut self);
}
