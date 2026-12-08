//! Audio output until the platform outputs arrive (SDL3 on desktop, AAudio
//! on Android).

use tessera_platform::AudioOutput;

const RATE: u32 = 48_000;

/// Discards audio.
pub struct NullAudio;

impl AudioOutput for NullAudio {
    fn queue(&mut self, _samples: &[f32]) {}

    fn buffered_frames(&self) -> usize {
        // Exactly on target, so the session's resampler keeps the nominal
        // rate.
        RATE as usize * tessera_session::Config::default().audio.latency_ms as usize / 1000
    }

    fn sample_rate(&self) -> u32 {
        RATE
    }
}
