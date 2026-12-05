//! Frame pacing and audio rate control.

use std::time::Duration;

/// Decides how many emulated frames to run for a slice of host time, so
/// emulation runs at the system's native rate regardless of the display's
/// refresh rate (60 Hz, 144 Hz, VRR...).
#[derive(Debug, Default)]
pub struct FramePacer {
    /// Fractional frames owed.
    owed: f64,
}

/// Never run more than this many frames in one update; beyond it we're too
/// far behind (debugger pause, window drag) and should drop time instead.
const MAX_CATCH_UP: u32 = 4;

impl FramePacer {
    pub fn frames_due(&mut self, elapsed: Duration, fps: f64, speed: f64) -> u32 {
        self.owed += elapsed.as_secs_f64() * fps * speed;
        let due = self.owed.floor();
        if due > MAX_CATCH_UP as f64 {
            self.owed = 0.0;
            return MAX_CATCH_UP;
        }
        self.owed -= due;
        due as u32
    }

    /// Forget owed time, e.g. after unpausing.
    pub fn reset(&mut self) {
        self.owed = 0.0;
    }
}

/// Streaming stereo resampler with dynamic rate control.
///
/// The emulated system and the audio device run on different clocks, and
/// emulation is paced by the host's timer, so the audio queue slowly drains
/// or overfills. Instead of crackling when that happens, the resampling
/// ratio is nudged by up to ±0.5% according to how full the queue is,
/// which keeps it hovering at the target latency. The pitch change is
/// inaudible.
pub struct AudioResampler {
    in_rate: f64,
    out_rate: f64,
    /// Read position in input frames, relative to `last` (index 0).
    pos: f64,
    last: [f32; 2],
    out: Vec<f32>,
}

const MAX_RATE_ADJUST: f64 = 0.005;

impl AudioResampler {
    pub fn new(in_rate: u32, out_rate: u32) -> Self {
        Self { in_rate: in_rate as f64, out_rate: out_rate as f64, pos: 1.0, last: [0.0; 2], out: Vec::new() }
    }

    /// Resample interleaved stereo `input`. `fill` is the output queue level
    /// relative to the target: 1.0 = on target, below = running dry.
    pub fn process(&mut self, input: &[f32], fill: f64, volume: f32) -> &[f32] {
        self.out.clear();
        let frames = input.len() / 2;
        if frames == 0 {
            return &self.out;
        }
        // Queue too full → step through input faster → fewer output samples.
        let adjust = 1.0 + MAX_RATE_ADJUST * (fill - 1.0).clamp(-1.0, 1.0);
        let step = self.in_rate / self.out_rate * adjust;

        // Index 0 is the previous chunk's last frame; 1..=frames is `input`.
        let sample = |i: usize, ch: usize| if i == 0 { self.last[ch] } else { input[(i - 1) * 2 + ch] };
        while self.pos <= frames as f64 {
            let i = self.pos.floor() as usize;
            let t = (self.pos - i as f64) as f32;
            for ch in 0..2 {
                let a = sample(i.min(frames), ch);
                let b = sample((i + 1).min(frames), ch);
                self.out.push((a + (b - a) * t) * volume);
            }
            self.pos += step;
            if i >= frames {
                break;
            }
        }
        self.last = [input[(frames - 1) * 2], input[(frames - 1) * 2 + 1]];
        self.pos -= frames as f64;
        &self.out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pacer_matches_native_rate_on_a_60hz_display() {
        let mut p = FramePacer::default();
        let fps = 59.7275;
        let total: u32 = (0..600).map(|_| p.frames_due(Duration::from_secs_f64(1.0 / 60.0), fps, 1.0)).sum();
        // 10 s of host time → ~597 emulated frames.
        assert!((596..=598).contains(&total), "{total}");
    }

    #[test]
    fn pacer_drops_time_when_far_behind() {
        let mut p = FramePacer::default();
        assert_eq!(p.frames_due(Duration::from_secs(5), 60.0, 1.0), MAX_CATCH_UP);
        assert_eq!(p.frames_due(Duration::ZERO, 60.0, 1.0), 0);
    }

    #[test]
    fn resampler_preserves_rate_on_target() {
        let mut r = AudioResampler::new(48_000, 44_100);
        let input = vec![0.5f32; 48_000 * 2];
        let mut produced = 0;
        for chunk in input.chunks(800 * 2) {
            produced += r.process(chunk, 1.0, 1.0).len() / 2;
        }
        assert!((produced as i64 - 44_100).abs() <= 2, "{produced}");
    }

    #[test]
    fn resampler_slows_down_when_queue_is_full() {
        let input = vec![0.0f32; 48_000 * 2];
        let count = |fill| {
            let mut r = AudioResampler::new(48_000, 48_000);
            input.chunks(800 * 2).map(|c| r.process(c, fill, 1.0).len()).sum::<usize>() / 2
        };
        assert!(count(2.0) < count(1.0));
        assert!(count(0.0) > count(1.0));
    }

    #[test]
    fn resampler_is_continuous_across_chunks() {
        // A ramp split into chunks must come out as a smooth ramp.
        let ramp: Vec<f32> = (0..2000).flat_map(|i| [i as f32, i as f32]).collect();
        let mut r = AudioResampler::new(48_000, 48_000);
        let mut out = Vec::new();
        for c in ramp.chunks(2 * 333) {
            out.extend_from_slice(r.process(c, 1.0, 1.0));
        }
        let left: Vec<f32> = out.iter().step_by(2).copied().collect();
        assert!(left.windows(2).all(|w| (w[1] - w[0] - 1.0).abs() < 1e-3), "non-uniform steps");
    }
}
