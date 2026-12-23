//! The FPS counter: what it measures while a game plays, and the text it
//! shows. Simple is the frame rate (and how many times faster while
//! fast-forwarding); Advanced adds a panel of labeled lines.

use std::time::Duration;

/// A gap between frames longer than this is a pause (a menu, the window
/// hidden), not a late frame.
const PAUSE: Duration = Duration::from_millis(250);

/// What the counter has gathered since it last showed.
#[derive(Default)]
pub struct Stats {
    /// The emulation and game pass, per frame drawn.
    work_sum: Duration,
    work_max: Duration,
    work_frames: u32,
    /// Frames that came a refresh or more late, since the game started.
    late: u64,
    display_hz: Option<f64>,
    /// The game's picture as shown, in physical pixels.
    shown: Option<(u32, u32)>,
}

impl Stats {
    /// A new game: count late frames from now.
    pub fn reset(&mut self) {
        *self = Self::default();
    }

    /// A frame drawn while playing: the emulation and game pass took
    /// `work`, `gap` after the frame before.
    pub fn frame(&mut self, work: Duration, gap: Duration, display_hz: Option<f64>) {
        self.work_sum += work;
        self.work_max = self.work_max.max(work);
        self.work_frames += 1;
        if let Some(hz) = display_hz {
            self.display_hz = Some(hz);
            if gap.as_secs_f64() > 1.5 / hz && gap < PAUSE {
                self.late += 1;
            }
        }
    }

    /// Where the game's picture is drawn, in physical pixels.
    pub fn picture(&mut self, w: u32, h: u32) {
        self.shown = Some((w, h));
    }

    /// The average and slowest frame since the last call, then start over.
    fn take_work(&mut self) -> Option<(Duration, Duration)> {
        let n = std::mem::take(&mut self.work_frames);
        let sum = std::mem::take(&mut self.work_sum);
        let max = std::mem::take(&mut self.work_max);
        (n > 0).then(|| (sum / n, max))
    }
}

/// What the counter knows about the game and the app, for the panel.
pub struct Facts {
    pub fps: f64,
    /// New pictures a second the game itself shows, where it can be less
    /// than the frame rate (a PlayStation game drawing at 30).
    pub game_fps: Option<f64>,
    /// The system's own frame rate.
    pub native: f64,
    pub fast_forward: bool,
    pub rewinding: bool,
    /// The game's own picture size.
    pub game_size: (u32, u32),
    /// The shader preset's name, "None" without one.
    pub shader: String,
    pub audio_rate: u32,
    pub audio_buffered: Duration,
    /// The GPU and the graphics API, if known.
    pub gpu: Option<String>,
}

/// The counter's text: the frame rate, the speed (empty at normal speed in
/// Simple), and for Advanced the panel's lines.
pub struct Shown {
    pub fps: String,
    pub speed: String,
    pub lines: Vec<(String, String)>,
}

impl Shown {
    /// The whole counter on one line, for skins that show only `stats`.
    pub fn one_line(&self) -> String {
        if self.speed.is_empty() {
            self.fps.clone()
        } else {
            format!("{} · {}", self.fps, self.speed)
        }
    }
}

pub fn show(stats: &mut Stats, f: &Facts, advanced: bool) -> Shown {
    let work = stats.take_work();
    if f.rewinding {
        // Frames run backwards aren't counted: say so rather than 0.
        return Shown { fps: "Rewinding".into(), speed: String::new(), lines: Vec::new() };
    }
    let ratio = f.fps / f.native;
    let speed = if f.fast_forward { times(ratio) } else { String::new() };
    let fps = match f.game_fps {
        Some(g) => format!("{:.1} fps · game {g:.0}", f.fps),
        None => format!("{:.1} fps", f.fps),
    };
    let mut shown = Shown { fps, speed, lines: Vec::new() };
    if !advanced {
        return shown;
    }
    let lines = &mut shown.lines;
    let percent = (ratio * 100.0).round();
    let speed = if f.fast_forward {
        format!("{} full speed, fast-forwarding", times(ratio))
    } else if percent >= 98.0 {
        format!("{percent:.0}% of full speed, {:.2} fps", f.native)
    } else {
        format!("{percent:.0}% of full speed, {:.2} fps: falling behind", f.native)
    };
    lines.push(("Speed".into(), speed));
    if let Some(g) = f.game_fps {
        lines.push(("Game".into(), format!("{g:.1} new pictures a second")));
    }
    if let Some((avg, max)) = work {
        lines.push((
            "Frame time".into(),
            format!("{} average, {} slowest", ms(avg), ms(max)),
        ));
    }
    let display = match stats.display_hz {
        Some(hz) => format!(
            "{hz:.0} Hz, {} late frame{}",
            stats.late,
            if stats.late == 1 { "" } else { "s" }
        ),
        None => "Measuring…".into(),
    };
    lines.push(("Display".into(), display));
    let (gw, gh) = f.game_size;
    let picture = match stats.shown {
        Some((w, h)) if gw > 0 && gh > 0 => {
            let (sx, sy) = (w as f64 / gw as f64, h as f64 / gh as f64);
            let scale = if w % gw == 0 && h % gh == 0 && w / gw == h / gh {
                format!("{}×", w / gw)
            } else if (sx - sy).abs() < 0.01 {
                format!("{sx:.2}×")
            } else {
                format!("{sx:.2}× by {sy:.2}×")
            };
            format!("{gw}×{gh} shown at {w}×{h} ({scale})")
        }
        _ => format!("{gw}×{gh}"),
    };
    lines.push(("Picture".into(), picture));
    lines.push(("Shader".into(), f.shader.clone()));
    lines.push((
        "Audio".into(),
        format!("{} kHz, {} buffered", f.audio_rate / 1000, ms_whole(f.audio_buffered)),
    ));
    if let Some(gpu) = &f.gpu {
        lines.push(("GPU".into(), gpu.clone()));
    }
    shown
}

/// "3×", "2.5×".
fn times(ratio: f64) -> String {
    let r = (ratio * 10.0).round() / 10.0;
    if r.fract() == 0.0 { format!("{r:.0}×") } else { format!("{r:.1}×") }
}

fn ms(d: Duration) -> String {
    format!("{:.1} ms", d.as_secs_f64() * 1000.0)
}

fn ms_whole(d: Duration) -> String {
    format!("{:.0} ms", d.as_secs_f64() * 1000.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn facts(fps: f64) -> Facts {
        Facts {
            fps,
            game_fps: None,
            native: 59.7275,
            fast_forward: false,
            rewinding: false,
            game_size: (160, 144),
            shader: "None".into(),
            audio_rate: 48_000,
            audio_buffered: Duration::from_millis(42),
            gpu: Some("GeForce GTX 1070 (Vulkan)".into()),
        }
    }

    #[test]
    fn simple_is_the_frame_rate() {
        let s = show(&mut Stats::default(), &facts(59.7275), false);
        assert_eq!(s.one_line(), "59.7 fps");
        assert!(s.lines.is_empty());
    }

    #[test]
    fn a_game_drawing_slower_than_the_console_says_so() {
        let mut f = facts(59.3);
        f.game_fps = Some(23.4);
        assert_eq!(show(&mut Stats::default(), &f, false).one_line(), "59.3 fps · game 23");
        let s = show(&mut Stats::default(), &f, true);
        assert!(s.lines.iter().any(|(l, v)| l == "Game" && v == "23.4 new pictures a second"));
    }

    #[test]
    fn fast_forward_says_how_many_times() {
        let mut f = facts(179.2);
        f.fast_forward = true;
        let s = show(&mut Stats::default(), &f, false);
        assert_eq!(s.one_line(), "179.2 fps · 3×");
        f.fps = 149.3;
        assert_eq!(show(&mut Stats::default(), &f, false).speed, "2.5×");
    }

    #[test]
    fn rewinding_says_so() {
        let mut f = facts(0.0);
        f.rewinding = true;
        assert_eq!(show(&mut Stats::default(), &f, true).one_line(), "Rewinding");
    }

    #[test]
    fn advanced_explains_itself() {
        let mut st = Stats::default();
        let frame = Duration::from_secs_f64(1.0 / 60.0);
        st.frame(Duration::from_micros(600), frame, Some(60.0));
        st.frame(Duration::from_micros(900), frame, Some(60.0));
        // Two refreshes: one late frame. A long gap is a pause, not late.
        st.frame(Duration::from_micros(600), frame * 2, Some(60.0));
        st.frame(Duration::from_micros(600), Duration::from_secs(2), Some(60.0));
        st.picture(960, 864);
        let s = show(&mut st, &facts(59.7), true);
        let line = |label: &str| s.lines.iter().find(|(l, _)| l == label).map(|(_, v)| v.as_str()).unwrap();
        assert_eq!(line("Speed"), "100% of full speed, 59.73 fps");
        assert_eq!(line("Frame time"), "0.7 ms average, 0.9 ms slowest");
        assert_eq!(line("Display"), "60 Hz, 1 late frame");
        assert_eq!(line("Picture"), "160×144 shown at 960×864 (6×)");
        assert_eq!(line("Shader"), "None");
        assert_eq!(line("Audio"), "48 kHz, 42 ms buffered");
        assert_eq!(line("GPU"), "GeForce GTX 1070 (Vulkan)");
        // The frame times start over; late frames count on.
        let again = show(&mut st, &facts(59.7), true);
        assert!(again.lines.iter().all(|(l, _)| l != "Frame time"));
        assert!(again.lines.iter().any(|(l, v)| l == "Display" && v.ends_with("1 late frame")));
    }

    #[test]
    fn a_slow_game_falls_behind_and_odd_scales_show() {
        let mut st = Stats::default();
        st.picture(1000, 900);
        let s = show(&mut st, &facts(50.0), true);
        assert_eq!(s.lines[0].1, "84% of full speed, 59.73 fps: falling behind");
        assert!(s.lines.iter().any(|(_, v)| v == "160×144 shown at 1000×900 (6.25×)"));
    }
}
