//! Frame pacing and audio rate control.

use std::collections::VecDeque;
use std::time::Duration;

/// Decides how many emulated frames to run for a slice of host time.
///
/// Two modes:
/// - **Locked to the display** when its refresh rate is the system's frame
///   rate or a whole multiple of it, within [`LOCK_TOLERANCE`]: exactly one
///   frame per refresh (or per 2, 3… refreshes). A 59.73 Hz Game Boy on a
///   60 Hz panel then runs 0.46% fast and never repeats or skips a frame;
///   the audio resampler absorbs the difference.
/// - **Timed** otherwise (144 Hz, VRR, unknown rate, fast-forward): frames
///   follow host time at the native rate, repeating or skipping as needed.
#[derive(Debug, Default)]
pub struct FramePacer {
    /// Fractional frames owed (timed mode).
    owed: f64,
    /// Refreshes owed, as a fraction (locked mode).
    refreshes: f64,
    /// Whole refreshes counted toward the next frame (locked mode, when
    /// several refreshes make one frame).
    counted: u32,
}

/// Never run more than this many frames in one update; beyond it we're too
/// far behind (debugger pause, window drag) and should drop time instead.
const MAX_CATCH_UP: u32 = 4;

/// How far the display may be from the system's rate (or a multiple of it)
/// and still be locked to: covers 59.73 Hz on 60 Hz (0.46%) and 59.94 Hz
/// panels, and stays inside what the audio resampler can absorb.
pub const LOCK_TOLERANCE: f64 = 0.006;

impl FramePacer {
    /// Frames due after `elapsed` of host time at `fps` × `speed`.
    pub fn frames_due(&mut self, elapsed: Duration, fps: f64, speed: f64) -> u32 {
        self.refreshes = 0.0;
        self.counted = 0;
        self.owed += elapsed.as_secs_f64() * fps * speed;
        let due = self.owed.floor();
        if due > MAX_CATCH_UP as f64 {
            self.owed = 0.0;
            return MAX_CATCH_UP;
        }
        self.owed -= due;
        due as u32
    }

    /// Like [`Self::frames_due`], but locked to a display refreshing at
    /// `display_hz` when the rates allow it (see the type's docs). Call once
    /// per rendered frame with the time since the previous one.
    pub fn frames_due_on_display(&mut self, elapsed: Duration, display_hz: f64, fps: f64, speed: f64) -> u32 {
        let Some(per_frame) = refreshes_per_frame(display_hz, fps * speed) else {
            return self.frames_due(elapsed, fps, speed);
        };
        self.owed = 0.0;
        // Refreshes since the last call: normally exactly one. Rounding the
        // running total absorbs timing jitter; a missed refresh counts two.
        self.refreshes += elapsed.as_secs_f64() * display_hz;
        let whole = (self.refreshes + 0.5).floor().max(0.0);
        self.refreshes -= whole;
        self.counted += whole as u32;
        let due = self.counted / per_frame;
        self.counted %= per_frame;
        due.min(MAX_CATCH_UP)
    }

    /// Forget owed time, e.g. after unpausing.
    pub fn reset(&mut self) {
        *self = Self::default();
    }
}

/// Display refreshes per emulated frame if the display can be locked to
/// (its rate is `fps` or a whole multiple of it, within [`LOCK_TOLERANCE`]).
pub fn refreshes_per_frame(display_hz: f64, fps: f64) -> Option<u32> {
    if !(display_hz > 0.0 && fps > 0.0) {
        return None;
    }
    let n = (display_hz / fps).round();
    (n >= 1.0 && ((display_hz / n - fps) / fps).abs() <= LOCK_TOLERANCE).then_some(n as u32)
}

/// Estimates the display's refresh rate from the intervals between frames
/// (vsync timestamps, or render times when presentation waits for vsync).
#[derive(Debug, Default)]
pub struct RefreshEstimator {
    intervals: VecDeque<f64>,
}

/// Intervals kept: about half a second at 60 Hz.
const ESTIMATE_WINDOW: usize = 32;

impl RefreshEstimator {
    /// Record the time between two frames.
    pub fn push(&mut self, interval: Duration) {
        if self.intervals.len() == ESTIMATE_WINDOW {
            self.intervals.pop_front();
        }
        self.intervals.push_back(interval.as_secs_f64());
    }

    /// The refresh rate in Hz, once there are enough steady intervals: the
    /// mean of those within 20% of the median, if at least three quarters
    /// of them are. Missed refreshes and stalls fall outside and are
    /// ignored; an unsteady rate (VRR, a busy system) gives `None`.
    pub fn hz(&self) -> Option<f64> {
        if self.intervals.len() < ESTIMATE_WINDOW {
            return None;
        }
        let mut sorted: Vec<f64> = self.intervals.iter().copied().collect();
        sorted.sort_by(f64::total_cmp);
        let median = sorted[sorted.len() / 2];
        if median <= 0.0 {
            return None;
        }
        let near: Vec<f64> = sorted.into_iter().filter(|i| (i / median - 1.0).abs() <= 0.2).collect();
        if near.len() * 4 < ESTIMATE_WINDOW * 3 {
            return None;
        }
        Some(near.len() as f64 / near.iter().sum::<f64>())
    }

    pub fn reset(&mut self) {
        self.intervals.clear();
    }
}

/// Streaming stereo resampler with dynamic rate control.
///
/// The emulated system and the audio device run on different clocks, and
/// emulation is paced by the host's timer or locked to the display (up to
/// [`LOCK_TOLERANCE`] fast or slow), so the audio queue slowly drains or
/// overfills. Instead of crackling when that happens, the resampling ratio
/// is nudged according to how full the queue is: at once in proportion to
/// the error (up to ±1%), and by a slow trim (also up to ±1%) that learns a
/// steady rate mismatch, such as the display lock's, so the queue settles
/// back on the target latency instead of parking above or below it. The
/// pitch change is inaudible.
pub struct AudioResampler {
    in_rate: f64,
    out_rate: f64,
    /// Read position in input frames, relative to `last` (index 0).
    pos: f64,
    last: [f32; 2],
    /// Learned rate correction for a steady clock mismatch.
    trim: f64,
    out: Vec<f32>,
}

const MAX_RATE_ADJUST: f64 = 0.01;
/// Trim change per chunk (about one per frame) per unit of fill error.
/// With the proportional term this settles a mismatch in about a minute
/// without overshooting much (damping about 0.6 at a 64 ms target).
const TRIM_GAIN: f64 = 0.00002;
const MAX_TRIM: f64 = 0.01;

impl AudioResampler {
    pub fn new(in_rate: u32, out_rate: u32) -> Self {
        Self { in_rate: in_rate as f64, out_rate: out_rate as f64, pos: 1.0, last: [0.0; 2], trim: 0.0, out: Vec::new() }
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
        let error = (fill - 1.0).clamp(-1.0, 1.0);
        self.trim = (self.trim + TRIM_GAIN * error).clamp(-MAX_TRIM, MAX_TRIM);
        let adjust = 1.0 + self.trim + MAX_RATE_ADJUST * error;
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

    /// Frame intervals around `1 / hz` with ±10% jitter, deterministic.
    fn jittered(hz: f64, n: usize) -> impl Iterator<Item = Duration> {
        (0..n).map(move |i| {
            let jitter = [0.0, 0.1, -0.1, 0.05, -0.05][i % 5];
            Duration::from_secs_f64((1.0 + jitter) / hz)
        })
    }

    #[test]
    fn locked_pacer_runs_one_frame_per_refresh() {
        let mut p = FramePacer::default();
        // 59.73 Hz on a 60 Hz panel: every refresh gets exactly one frame,
        // even with jitter, so none repeats.
        for d in jittered(60.0, 600) {
            assert_eq!(p.frames_due_on_display(d, 60.0, 59.7275, 1.0), 1);
        }
    }

    #[test]
    fn locked_pacer_counts_a_missed_refresh() {
        let mut p = FramePacer::default();
        assert_eq!(p.frames_due_on_display(Duration::from_secs_f64(2.0 / 60.0), 60.0, 59.7275, 1.0), 2);
    }

    #[test]
    fn locked_pacer_splits_extra_renders() {
        // Two renders inside one refresh (e.g. an input event) share it.
        let mut p = FramePacer::default();
        let half = Duration::from_secs_f64(0.5 / 60.0);
        let total = p.frames_due_on_display(half, 60.0, 60.0, 1.0) + p.frames_due_on_display(half, 60.0, 60.0, 1.0);
        assert_eq!(total, 1);
    }

    #[test]
    fn locked_pacer_on_a_multiple_of_the_rate() {
        // 120 Hz: one frame every second refresh.
        let mut p = FramePacer::default();
        let due: Vec<u32> = jittered(120.0, 8).map(|d| p.frames_due_on_display(d, 120.0, 59.7275, 1.0)).collect();
        assert_eq!(due.iter().sum::<u32>(), 4);
        assert!(due.iter().all(|&n| n <= 1), "{due:?}");
    }

    #[test]
    fn pacer_falls_back_to_time_when_rates_differ() {
        assert_eq!(refreshes_per_frame(60.0, 59.7275), Some(1));
        assert_eq!(refreshes_per_frame(59.94, 59.7275), Some(1));
        assert_eq!(refreshes_per_frame(119.88, 59.7275), Some(2));
        assert_eq!(refreshes_per_frame(144.0, 59.7275), None);
        assert_eq!(refreshes_per_frame(50.0, 59.7275), None);
        assert_eq!(refreshes_per_frame(60.0, 59.7275 * 2.0), None); // fast-forward
        let mut p = FramePacer::default();
        let total: u32 = (0..1440).map(|_| p.frames_due_on_display(Duration::from_secs_f64(1.0 / 144.0), 144.0, 59.7275, 1.0)).sum();
        assert!((596..=598).contains(&total), "{total}");
    }

    #[test]
    fn refresh_estimate_ignores_missed_refreshes() {
        let mut e = RefreshEstimator::default();
        assert_eq!(e.hz(), None);
        for (i, d) in jittered(60.0, ESTIMATE_WINDOW).enumerate() {
            // Every eighth frame missed a refresh.
            e.push(if i % 8 == 7 { d * 2 } else { d });
        }
        let hz = e.hz().unwrap();
        assert!((hz - 60.0).abs() < 0.5, "{hz}");
    }

    #[test]
    fn refresh_estimate_rejects_unsteady_rates() {
        let mut e = RefreshEstimator::default();
        for i in 0..ESTIMATE_WINDOW {
            e.push(Duration::from_secs_f64(1.0 / [60.0, 90.0, 144.0][i % 3]));
        }
        assert_eq!(e.hz(), None);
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
    fn resampler_settles_on_target_under_a_steady_mismatch() {
        // Display lock: a 59.7275 fps core shown at 60 Hz sends 0.46% more
        // audio than the device plays. The queue must settle on target, not
        // park where the proportional nudge alone balances the mismatch.
        let mut r = AudioResampler::new(48_000, 48_000);
        let target = 3072.0;
        let mut queued = target;
        let chunk = vec![0.0f32; 2 * 804]; // 800 frames per frame × 60 / 59.7275
        let mut fills = Vec::new();
        for _ in 0..60 * 180 {
            queued += (r.process(&chunk, queued / target, 1.0).len() / 2) as f64;
            queued -= 800.0;
            fills.push(queued / target);
        }
        let last_minute = &fills[fills.len() - 3600..];
        let worst = last_minute.iter().map(|f| (f - 1.0).abs()).fold(0.0, f64::max);
        assert!(worst < 0.05, "fill off target by {worst}");
        let peak = fills.iter().copied().fold(0.0, f64::max);
        assert!(peak < 1.5, "overshot to {peak}");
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
