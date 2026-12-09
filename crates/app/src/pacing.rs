//! Pacing: when the frame hook runs, how much time has passed, and how fast
//! the display refreshes, so the session can lock emulation to the display.
//!
//! Two ways frames are driven:
//! - **Vsync source** (Android: the Choreographer). Each vsync asks Slint for
//!   a redraw and carries the vsync's timestamp, so elapsed time and the
//!   refresh rate come from the display itself.
//! - **Continuous redraw** (desktop). The frame hook asks for the next frame
//!   straight away; presenting waits for vsync, so render times track the
//!   display, with some jitter.

use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use slint::ComponentHandle;
use slint_interpreter::ComponentInstance;
use tessera_session::timing::RefreshEstimator;

/// Display vsync timestamps from the platform.
pub trait VsyncSource: Send + Sync {
    /// Call `on_vsync` with each vsync's timestamp (any monotonic clock)
    /// until [`Self::stop`]. Calls come from another thread.
    fn start(&self, on_vsync: Box<dyn Fn(Duration) + Send>);
    fn stop(&self);
}

/// The newest vsync, written by the vsync thread.
#[derive(Default)]
struct Latest {
    at: Option<Duration>,
    count: u64,
}

/// What the frame hook needs to know about this frame.
pub struct Tick {
    /// Time since the previous frame hook (vsync time, when there is a
    /// vsync source).
    pub elapsed: Duration,
    /// The display's refresh rate, once it is known and steady.
    pub display_hz: Option<f64>,
}

pub struct FrameClock {
    vsync: Option<Arc<dyn VsyncSource>>,
    latest: Arc<Mutex<Latest>>,
    /// The vsync used by the previous frame hook, and its count.
    last_vsync: Option<(Duration, u64)>,
    last_render: Option<Instant>,
    estimator: RefreshEstimator,
    stats: Stats,
    running: bool,
}

impl FrameClock {
    pub fn new(vsync: Option<Arc<dyn VsyncSource>>) -> Self {
        Self {
            vsync,
            latest: Arc::default(),
            last_vsync: None,
            last_render: None,
            estimator: RefreshEstimator::default(),
            stats: Stats::new(),
            running: false,
        }
    }

    /// Start driving frames (a game started). With a vsync source, each
    /// vsync asks `ui` for a redraw.
    pub fn start(&mut self, ui: &ComponentInstance) {
        self.stop();
        self.running = true;
        self.last_vsync = None;
        self.last_render = None;
        self.estimator.reset();
        self.stats = Stats::new();
        if let Some(vsync) = &self.vsync {
            let latest = self.latest.clone();
            let weak = ui.as_weak();
            vsync.start(Box::new(move |at| {
                {
                    let mut l = latest.lock().unwrap_or_else(|e| e.into_inner());
                    l.at = Some(at);
                    l.count += 1;
                }
                let _ = weak.upgrade_in_event_loop(|ui| ui.window().request_redraw());
            }));
        }
    }

    /// Stop driving frames (no game running).
    pub fn stop(&mut self) {
        if std::mem::take(&mut self.running)
            && let Some(vsync) = &self.vsync
        {
            vsync.stop();
        }
    }

    /// Whether the frame hook must ask for the next frame itself.
    pub fn needs_redraw_requests(&self) -> bool {
        self.running && self.vsync.is_none()
    }

    /// Called at the start of each frame hook.
    pub fn tick(&mut self) -> Tick {
        let now = Instant::now();
        let elapsed = match &self.vsync {
            Some(_) => {
                let (at, count) = {
                    let l = self.latest.lock().unwrap_or_else(|e| e.into_inner());
                    (l.at, l.count)
                };
                match (at, self.last_vsync) {
                    (Some(at), Some((prev, prev_count))) if count > prev_count => {
                        let d = at.saturating_sub(prev);
                        if count == prev_count + 1 {
                            self.estimator.push(d);
                        }
                        self.last_vsync = Some((at, count));
                        d
                    }
                    (Some(at), None) => {
                        self.last_vsync = Some((at, count));
                        Duration::ZERO
                    }
                    // No vsync since the last frame (a redraw for some
                    // other reason): no display time has passed.
                    _ => Duration::ZERO,
                }
            }
            None => {
                let d = self.last_render.map_or(Duration::ZERO, |prev| now - prev);
                if self.last_render.is_some() {
                    self.estimator.push(d);
                }
                d
            }
        };
        self.last_render = Some(now);
        Tick {
            elapsed,
            display_hz: self.estimator.hz(),
        }
    }

    /// Called after emulating, with whether a new game frame was made.
    pub fn record(&mut self, new_frame: bool) {
        self.stats.record(Instant::now(), new_frame);
    }
}

/// How evenly game frames reach the screen, logged every few seconds.
struct Stats {
    since: Instant,
    last: Option<Instant>,
    renders: u32,
    new_frames: u32,
    repeats: u32,
    worst: Duration,
}

const STATS_INTERVAL: Duration = Duration::from_secs(5);

impl Stats {
    fn new() -> Self {
        Self {
            since: Instant::now(),
            last: None,
            renders: 0,
            new_frames: 0,
            repeats: 0,
            worst: Duration::ZERO,
        }
    }

    fn record(&mut self, now: Instant, new_frame: bool) {
        if let Some(prev) = self.last {
            self.worst = self.worst.max(now - prev);
        }
        self.last = Some(now);
        self.renders += 1;
        if new_frame {
            self.new_frames += 1;
        } else {
            self.repeats += 1;
        }
        let elapsed = now - self.since;
        if elapsed >= STATS_INTERVAL {
            let secs = elapsed.as_secs_f64();
            log::info!(
                "pacing: {:.2} renders/s, {:.2} game frames/s, {} repeated, worst gap {:.1} ms",
                self.renders as f64 / secs,
                self.new_frames as f64 / secs,
                self.repeats,
                self.worst.as_secs_f64() * 1000.0
            );
            *self = Self::new();
            self.last = Some(now);
        }
    }
}
