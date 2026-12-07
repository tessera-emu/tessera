//! Frame timing statistics shared by the prototypes. Kept in its own file,
//! free of SDL, so the Android spike can include it by path.

use std::time::{Duration, Instant};

/// Rolling CPU-time averages for the GUI's share of each frame, logged
/// every few seconds.
pub struct FrameStats {
    name: &'static str,
    since: Instant,
    frames: u32,
    totals: Vec<(&'static str, Duration)>,
}

impl FrameStats {
    pub fn new(name: &'static str) -> Self {
        Self {
            name,
            since: Instant::now(),
            frames: 0,
            totals: Vec::new(),
        }
    }

    pub fn add(&mut self, label: &'static str, d: Duration) {
        match self.totals.iter_mut().find(|(l, _)| *l == label) {
            Some((_, t)) => *t += d,
            None => self.totals.push((label, d)),
        }
    }

    pub fn end_frame(&mut self) {
        self.frames += 1;
        let elapsed = self.since.elapsed();
        if elapsed < Duration::from_secs(3) {
            return;
        }
        let fps = self.frames as f64 / elapsed.as_secs_f64();
        let parts: Vec<String> = self
            .totals
            .iter()
            .map(|(l, t)| {
                format!(
                    "{l} {:.3} ms",
                    t.as_secs_f64() * 1000.0 / self.frames as f64
                )
            })
            .collect();
        log::info!(
            "{}: {fps:.1} fps, per frame: {}",
            self.name,
            parts.join(", ")
        );
        *self = Self::new(self.name);
    }
}

/// How evenly frames reach the screen while a game runs.
pub struct Pacing {
    since: Instant,
    last_render: Option<Instant>,
    renders: u32,
    new_frames: u32,
    repeats: u32,
    late: u32,
    worst: Duration,
}

impl Default for Pacing {
    fn default() -> Self {
        Self::new()
    }
}

impl Pacing {
    pub fn new() -> Self {
        Self {
            since: Instant::now(),
            last_render: None,
            renders: 0,
            new_frames: 0,
            repeats: 0,
            late: 0,
            worst: Duration::ZERO,
        }
    }

    pub fn record(&mut self, now: Instant, new_frame: bool) {
        if let Some(prev) = self.last_render {
            let gap = now - prev;
            self.worst = self.worst.max(gap);
            if gap > Duration::from_micros(16_667 * 3 / 2) {
                self.late += 1;
            }
        }
        self.last_render = Some(now);
        self.renders += 1;
        if new_frame {
            self.new_frames += 1;
        } else {
            self.repeats += 1;
        }
        let elapsed = now - self.since;
        if elapsed >= Duration::from_secs(3) {
            log::info!(
                "pacing: {:.1} renders/s, {:.1} new game frames/s, {} repeated, {} late (>25 ms), worst gap {:.1} ms",
                self.renders as f64 / elapsed.as_secs_f64(),
                self.new_frames as f64 / elapsed.as_secs_f64(),
                self.repeats,
                self.late,
                self.worst.as_secs_f64() * 1000.0
            );
            *self = Self::new();
            self.last_render = Some(now);
        }
    }

    pub fn reset(&mut self) {
        *self = Self::new();
    }
}
