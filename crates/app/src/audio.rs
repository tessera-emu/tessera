//! The app's side of audio output. Each platform shell opens one output
//! (SDL3 on desktop, AAudio on Android) and the session feeds it through
//! its resampler, which nudges the rate to hold the buffer at the latency
//! target.

use std::time::{Duration, Instant};

use tessera_platform::AudioOutput;

const NULL_RATE: u32 = 48_000;

/// The platform output, metered: remembers the loudest sample queued, for
/// the fill log.
pub struct Metered {
    inner: Box<dyn AudioOutput>,
    peak: f32,
}

impl Metered {
    pub fn new(inner: Box<dyn AudioOutput>) -> Self {
        Self { inner, peak: 0.0 }
    }

    fn take_peak(&mut self) -> f32 {
        std::mem::take(&mut self.peak)
    }
}

impl AudioOutput for Metered {
    fn queue(&mut self, samples: &[f32]) {
        self.peak = samples.iter().fold(self.peak, |p, s| p.max(s.abs()));
        self.inner.queue(samples);
    }

    fn buffered_frames(&self) -> usize {
        self.inner.buffered_frames()
    }

    fn sample_rate(&self) -> u32 {
        self.inner.sample_rate()
    }

    fn pause(&mut self) {
        self.inner.pause();
    }

    fn resume(&mut self) {
        self.inner.resume();
    }

    fn devices(&self) -> Vec<String> {
        self.inner.devices()
    }

    fn use_device(&mut self, name: Option<&str>) {
        self.inner.use_device(name);
    }
}

/// Discards audio. Used when the platform's output can't be opened.
pub struct NullAudio;

impl AudioOutput for NullAudio {
    fn queue(&mut self, _samples: &[f32]) {}

    fn buffered_frames(&self) -> usize {
        // Exactly on target, so the session's resampler keeps the nominal
        // rate.
        NULL_RATE as usize * tessera_session::Config::default().audio.latency_ms as usize / 1000
    }

    fn sample_rate(&self) -> u32 {
        NULL_RATE
    }
}

/// Frames buffered at the latency target.
pub fn target_frames(audio: &dyn AudioOutput, latency_ms: u32) -> usize {
    (latency_ms as usize * audio.sample_rate() as usize / 1000).max(1)
}

/// When the buffer has run dry (a game starting or resuming, or a stall),
/// queue silence up to the target. Otherwise the output would run right at
/// empty and crackle for seconds while the resampler's small rate nudge
/// slowly built the buffer back up.
pub fn prime(audio: &mut dyn AudioOutput, latency_ms: u32) -> bool {
    if audio.buffered_frames() > 0 {
        return false;
    }
    let silence = vec![0.0; target_frames(audio, latency_ms) * 2];
    audio.queue(&silence);
    true
}

/// Logs how full the buffer runs, relative to the target, every few
/// seconds while a game plays.
pub struct FillMonitor {
    since: Instant,
    min: f64,
    max: f64,
    sum: f64,
    samples: u32,
    primes: u32,
    peak: f32,
}

const LOG_EVERY: Duration = Duration::from_secs(5);

impl FillMonitor {
    pub fn new() -> Self {
        Self {
            since: Instant::now(),
            min: f64::MAX,
            max: 0.0,
            sum: 0.0,
            samples: 0,
            primes: 0,
            peak: 0.0,
        }
    }

    pub fn reset(&mut self) {
        *self = Self::new();
    }

    pub fn record(&mut self, audio: &mut Metered, latency_ms: u32, primed: bool) {
        self.peak = self.peak.max(audio.take_peak());
        let fill = audio.buffered_frames() as f64 / target_frames(audio, latency_ms) as f64;
        self.min = self.min.min(fill);
        self.max = self.max.max(fill);
        self.sum += fill;
        self.samples += 1;
        self.primes += primed as u32;
        if self.since.elapsed() >= LOG_EVERY {
            log::info!(
                "audio: buffer {:.2}x target on average ({:.2}-{:.2}), {} refill(s) after running dry, peak level {:.2}",
                self.sum / self.samples as f64,
                self.min,
                self.max,
                self.primes,
                self.peak
            );
            self.reset();
        }
    }
}
