//! A fixed, hands-off run that measures the app: frame times on the
//! systems, the library, Settings, a game, the pause menu and Home, and
//! the process's memory after each. It plays itself with injected button
//! presses, on a made-up library of Game Boy files it writes once, with a
//! fresh config, so runs compare across builds and machines.
//!
//! Desktop: `tessera bench [games]`. Android: put the number of games in
//! `files/bench` under /sdcard/Android/data/<package>/ and start the app
//! (`frontends/android/bench.ps1` does both); the file is used up.
//! The results go to the log, and to `bench/results-<games>.md` in the
//! data folder.

use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

/// The library sizes the performance pass compares.
pub const DEFAULT_GAMES: usize = 3000;

/// How long to wait for a screen before giving up on the run.
const STEP_TIMEOUT: Duration = Duration::from_secs(15);
/// How long the first scan of the made-up library may take.
const SCAN_TIMEOUT: Duration = Duration::from_secs(600);

/// What the script presses during a measured phase.
#[derive(Clone, Copy)]
enum Press {
    Nothing,
    /// Held all through (a d-pad direction repeats).
    Hold(&'static str),
    /// Tapped in turn, one every this long.
    Taps(&'static [&'static str], Duration),
}

#[derive(Clone, Copy)]
enum Step {
    /// Until the library is listed and every game read.
    Scan,
    Wait(Duration),
    /// Draw every frame for this long, unmeasured: phones run their GPU
    /// slowly until it has work, which would weigh on the first phase.
    WarmUp(Duration),
    Tap(&'static str),
    /// Tap unless this screen shows already.
    TapUnless(i32, &'static str),
    /// Until this screen shows (the app's `Screen` number).
    Screen(i32, &'static str),
    Measure {
        name: &'static str,
        time: Duration,
        press: Press,
    },
}

const fn ms(n: u64) -> Duration {
    Duration::from_millis(n)
}

// Screen numbers, as in the app's `Screen`.
const LIBRARY: i32 = 0;
const PLAYING: i32 = 1;
const PAUSED: i32 = 2;
const SETTINGS: i32 = 3;
const SYSTEMS: i32 = 4;
const HOME: i32 = 6;

const SCRIPT: &[Step] = &[
    Step::Scan,
    // A first run opens on all the games (the library was empty): B goes
    // back to Home, and RB steps along the top bar to the systems.
    Step::Wait(ms(500)),
    Step::TapUnless(HOME, "Pad:East"),
    Step::Screen(HOME, "Home"),
    Step::Wait(ms(500)),
    Step::Tap("Pad:RightShoulder"),
    Step::Screen(SYSTEMS, "the systems"),
    Step::WarmUp(ms(3000)),
    Step::Measure { name: "systems, still", time: ms(2000), press: Press::Nothing },
    Step::Measure {
        name: "systems, moving",
        time: ms(3000),
        press: Press::Taps(&["Pad:DPadRight", "Pad:DPadLeft"], ms(400)),
    },
    Step::Tap("Pad:South"),
    Step::Screen(LIBRARY, "the library"),
    Step::Wait(ms(1000)),
    Step::Measure { name: "library, scrolling", time: ms(6000), press: Press::Hold("Pad:DPadDown") },
    // The triggers jump by letter (the bumpers step along the top bar).
    Step::Measure {
        name: "library, letters",
        time: ms(3000),
        press: Press::Taps(&["Pad:RightTrigger"], ms(300)),
    },
    Step::Tap("Pad:Start"),
    Step::Screen(SETTINGS, "Settings"),
    Step::Wait(ms(1000)),
    Step::Measure {
        name: "settings",
        time: ms(3000),
        press: Press::Taps(&["Pad:DPadDown", "Pad:DPadDown", "Pad:DPadUp", "Pad:DPadUp"], ms(250)),
    },
    Step::Tap("Pad:East"),
    Step::Screen(LIBRARY, "the library"),
    Step::Wait(ms(500)),
    Step::Tap("Pad:South"),
    Step::Screen(PLAYING, "a game"),
    Step::Wait(ms(2000)),
    Step::Measure { name: "playing", time: ms(10_000), press: Press::Nothing },
    Step::Tap("Pad:Guide"),
    Step::Screen(PAUSED, "the pause menu"),
    Step::Wait(ms(1000)),
    Step::Measure {
        name: "pause menu",
        time: ms(3000),
        press: Press::Taps(&["Pad:DPadDown", "Pad:DPadUp"], ms(300)),
    },
    // Back to the game and pause again, so the caret is on Resume; Up wraps
    // to the last item, Quit to library. LB then steps to Home, which now
    // shows the game just played.
    Step::Tap("Pad:Guide"),
    Step::Screen(PLAYING, "the game again"),
    Step::Wait(ms(500)),
    Step::Tap("Pad:Guide"),
    Step::Screen(PAUSED, "the pause menu"),
    Step::Wait(ms(500)),
    Step::Tap("Pad:DPadUp"),
    Step::Wait(ms(300)),
    Step::Tap("Pad:South"),
    Step::Screen(LIBRARY, "the library"),
    Step::Wait(ms(500)),
    Step::Tap("Pad:LeftShoulder"),
    Step::Screen(HOME, "Home"),
    Step::Wait(ms(1000)),
    Step::Measure { name: "home", time: ms(3000), press: Press::Nothing },
];

/// One phase's samples.
#[derive(Default)]
struct Samples {
    /// Slint drawing a frame, the game's emulation and pass included.
    draw: Vec<Duration>,
    /// Between one frame and the next.
    gaps: Vec<Duration>,
    /// The emulation and the game pass, while a game plays.
    game: Vec<Duration>,
    /// The app's input tick: input, navigation and what it changes.
    tick: Vec<Duration>,
}

struct Phase {
    name: &'static str,
    time: Duration,
    samples: Samples,
    memory: Option<u64>,
}

/// What the bench wants from the app this tick.
pub struct Tick {
    /// Input codes to add to what the platform reports.
    pub codes: Vec<String>,
    /// Draw every frame, so frame times are measured however still the
    /// screen is.
    pub redraw: bool,
    /// The run is over: report and quit.
    pub done: bool,
}

pub struct Bench {
    games: usize,
    root: PathBuf,
    started: Instant,
    step: usize,
    step_from: Instant,
    /// When the current tap's code was last sent, and its index.
    taps: Option<(Instant, usize)>,
    first_frame: Option<Duration>,
    scanned: Option<Duration>,
    draw_from: Option<Instant>,
    last_frame: Option<Instant>,
    phases: Vec<Phase>,
    measuring: bool,
    failed: Option<String>,
}

/// The made-up library and the fresh home for a run of `games` games, under
/// `data` (the app's data folder).
pub struct Setup {
    pub games_dir: PathBuf,
    pub config_dir: PathBuf,
    pub data_dir: PathBuf,
}

/// Write the library (once per size) and empty the run's home.
pub fn set_up(data: &Path, games: usize) -> std::io::Result<Setup> {
    let root = data.join("bench");
    let games_dir = root.join(format!("games-{games}"));
    write_games(&games_dir, games)?;
    let home = root.join("home");
    if home.exists() {
        std::fs::remove_dir_all(&home)?;
    }
    Ok(Setup {
        games_dir,
        config_dir: home.join("config"),
        data_dir: home.join("data"),
    })
}

impl Bench {
    pub fn new(data: &Path, games: usize) -> Self {
        let now = Instant::now();
        Self {
            games,
            root: data.join("bench"),
            started: now,
            step: 0,
            step_from: now,
            taps: None,
            first_frame: None,
            scanned: None,
            draw_from: None,
            last_frame: None,
            phases: Vec::new(),
            measuring: false,
            failed: None,
        }
    }

    /// Move the script on; `screen` is the app's screen and `listed` whether
    /// the library scan is done.
    pub fn tick(&mut self, now: Instant, screen: i32, listed: bool) -> Tick {
        let mut codes = Vec::new();
        loop {
            let Some(&step) = SCRIPT.get(self.step) else {
                return Tick { codes, redraw: false, done: true };
            };
            let since = now.duration_since(self.step_from);
            let next = match step {
                Step::Scan => {
                    if listed {
                        self.scanned = Some(now.duration_since(self.started));
                        true
                    } else if since > SCAN_TIMEOUT {
                        return self.fail("the library scan didn't finish");
                    } else {
                        false
                    }
                }
                Step::Wait(d) => since >= d,
                Step::WarmUp(d) => {
                    if since < d {
                        return Tick { codes, redraw: true, done: false };
                    }
                    true
                }
                Step::Tap(code) => {
                    codes.push(code.to_string());
                    true
                }
                Step::TapUnless(there, code) => {
                    if screen != there {
                        codes.push(code.to_string());
                    }
                    true
                }
                Step::Screen(want, what) => {
                    if screen == want {
                        true
                    } else if since > STEP_TIMEOUT {
                        return self.fail(&format!("{what} didn't show"));
                    } else {
                        false
                    }
                }
                Step::Measure { name, time, press } => {
                    if !self.measuring {
                        self.measuring = true;
                        self.last_frame = None;
                        self.taps = None;
                        self.phases.push(Phase { name, time, samples: Samples::default(), memory: None });
                    }
                    if since >= time {
                        self.measuring = false;
                        if let Some(p) = self.phases.last_mut() {
                            p.memory = memory_bytes();
                        }
                        true
                    } else {
                        match press {
                            Press::Nothing => {}
                            Press::Hold(code) => codes.push(code.to_string()),
                            Press::Taps(list, every) => {
                                let due = match self.taps {
                                    None => Some(0),
                                    Some((at, i)) if now.duration_since(at) >= every => Some(i + 1),
                                    Some(_) => None,
                                };
                                if let Some(i) = due {
                                    codes.push(list[i % list.len()].to_string());
                                    self.taps = Some((now, i));
                                }
                            }
                        }
                        false
                    }
                }
            };
            if !next {
                return Tick { codes, redraw: self.measuring, done: false };
            }
            self.step += 1;
            self.step_from = now;
            // A tap is sent alone, then let go before the next step.
            if matches!(step, Step::Tap(_) | Step::TapUnless(..)) {
                return Tick { codes, redraw: false, done: false };
            }
        }
    }

    fn fail(&mut self, why: &str) -> Tick {
        log::error!("bench: {why}; stopping");
        self.failed = Some(why.to_string());
        self.step = SCRIPT.len();
        Tick { codes: Vec::new(), redraw: false, done: true }
    }

    fn current(&mut self) -> Option<&mut Samples> {
        if self.measuring { self.phases.last_mut().map(|p| &mut p.samples) } else { None }
    }

    /// Slint is about to draw a frame.
    pub fn before_draw(&mut self, now: Instant) {
        self.first_frame.get_or_insert(now.duration_since(self.started));
        self.draw_from = Some(now);
        let last = self.last_frame.replace(now);
        if let (Some(last), Some(s)) = (last, self.current()) {
            s.gaps.push(now.duration_since(last));
        }
    }

    /// Slint has drawn the frame.
    pub fn after_draw(&mut self, now: Instant) {
        if let Some(from) = self.draw_from.take()
            && let Some(s) = self.current()
        {
            s.draw.push(now.duration_since(from));
        }
    }

    /// The emulation and game pass took this long this frame.
    pub fn game_frame(&mut self, took: Duration) {
        if let Some(s) = self.current() {
            s.game.push(took);
        }
    }

    /// The app's input tick took this long.
    pub fn input_tick(&mut self, took: Duration) {
        if let Some(s) = self.current() {
            s.tick.push(took);
        }
    }

    /// The results as a Markdown table, logged and written to
    /// `bench/results-<games>.md`.
    pub fn report(&self) -> String {
        let mut out = String::new();
        let _ = writeln!(
            out,
            "Tessera {} bench, {} games, {} {}",
            env!("CARGO_PKG_VERSION"),
            self.games,
            std::env::consts::OS,
            std::env::consts::ARCH,
        );
        let secs = |d: Option<Duration>| d.map_or("-".to_string(), |d| format!("{:.1} s", d.as_secs_f64()));
        let _ = writeln!(
            out,
            "First frame {}, library listed and read {}{}",
            secs(self.first_frame),
            secs(self.scanned),
            if cfg!(debug_assertions) { " (a debug build: not for the record)" } else { "" },
        );
        if let Some(why) = &self.failed {
            let _ = writeln!(out, "Stopped early: {why}");
        }
        let _ = writeln!(out);
        let _ = writeln!(
            out,
            "| Phase | fps | Late | Draw p50 | p95 | p99 | Max | Game p50 | p99 | Tick p99 | Max | Memory |"
        );
        let _ = writeln!(out, "|---|--:|--:|--:|--:|--:|--:|--:|--:|--:|--:|--:|");
        for p in &self.phases {
            let s = &p.samples;
            let mut draw = s.draw.clone();
            let mut game = s.game.clone();
            let mut tick = s.tick.clone();
            let mut gaps = s.gaps.clone();
            draw.sort();
            game.sort();
            tick.sort();
            gaps.sort();
            // The display's refresh: the usual time between frames while
            // every frame is drawn (fps shows when that falls behind). Late
            // frames took half again as long: a refresh went by without one.
            let period = pick(&gaps, 0.50);
            let late = period.map_or(0, |t| gaps.iter().filter(|g| g.as_secs_f64() > t.as_secs_f64() * 1.5).count());
            let fps = (s.draw.len() as f64) / p.time.as_secs_f64();
            let _ = writeln!(
                out,
                "| {} | {:.1} | {} | {} | {} | {} | {} | {} | {} | {} | {} | {} |",
                p.name,
                fps,
                late,
                ms_text(pick(&draw, 0.50)),
                ms_text(pick(&draw, 0.95)),
                ms_text(pick(&draw, 0.99)),
                ms_text(draw.last().copied()),
                ms_text(pick(&game, 0.50)),
                ms_text(pick(&game, 0.99)),
                ms_text(pick(&tick, 0.99)),
                ms_text(tick.last().copied()),
                p.memory.map_or("-".to_string(), |b| format!("{} MB", b / 1_000_000)),
            );
        }
        out
    }

    /// Log the report and keep it with the made-up library.
    pub fn finish(&self) {
        let report = self.report();
        for line in report.lines() {
            log::info!("bench: {line}");
        }
        #[cfg(not(target_os = "android"))]
        println!("{report}");
        let file = self.root.join(format!("results-{}.md", self.games));
        match std::fs::write(&file, &report) {
            Ok(()) => log::info!("bench: results in {}", file.display()),
            Err(e) => log::warn!("bench: {}: {e}", file.display()),
        }
    }
}

/// The sample at fraction `q` of the sorted `v`.
fn pick(v: &[Duration], q: f64) -> Option<Duration> {
    if v.is_empty() {
        return None;
    }
    let i = ((v.len() as f64 * q) as usize).min(v.len() - 1);
    Some(v[i])
}

fn ms_text(d: Option<Duration>) -> String {
    d.map_or("-".to_string(), |d| format!("{:.2} ms", d.as_secs_f64() * 1000.0))
}

/// Words for made-up titles: varied first letters, so the letter jumps
/// have somewhere to go.
const WORDS: &[&str] = &[
    "Amber", "Brave", "Castle", "Dragon", "Echo", "Forest", "Galaxy", "Harbor", "Island", "Jungle",
    "Knight", "Lantern", "Meteor", "Nova", "Ocean", "Pixel", "Quest", "Rocket", "Shadow", "Tiger",
    "Under", "Valley", "Wizard", "Xenon", "Yonder", "Zephyr",
];

/// `n` made-up Game Boy files in `dir`, written once: a third of them for
/// the Color only, so both systems show. Each is the smallest cartridge
/// (32 KiB, no mapper) whose program keeps the CPU busy and moves the
/// background every line, so playing one costs at least what a game does.
fn write_games(dir: &Path, n: usize) -> std::io::Result<()> {
    let marker = dir.join(".complete");
    if std::fs::read_to_string(&marker).ok().as_deref() == Some(&n.to_string()) {
        return Ok(());
    }
    if dir.exists() {
        std::fs::remove_dir_all(dir)?;
    }
    std::fs::create_dir_all(dir)?;
    log::info!("bench: writing {n} made-up games to {}", dir.display());
    for i in 0..n {
        let a = WORDS[i % WORDS.len()];
        let b = WORDS[(i / WORDS.len() + 7) % WORDS.len()];
        let color = i % 3 == 2;
        let name = format!("{a} {b} {i:04}.{}", if color { "gbc" } else { "gb" });
        std::fs::write(dir.join(name), rom(&format!("{a} {i}"), color))?;
    }
    std::fs::write(marker, n.to_string())
}

/// A 32 KiB cartridge titled `title`.
fn rom(title: &str, color: bool) -> Vec<u8> {
    let mut rom = vec![0u8; 0x8000];
    // Entry: jump past the header.
    rom[0x100..0x104].copy_from_slice(&[0x00, 0xC3, 0x50, 0x01]);
    // The first bytes of the logo, which the header checks look for.
    rom[0x104..0x108].copy_from_slice(&[0xCE, 0xED, 0x66, 0x66]);
    let t = title.as_bytes();
    let len = t.len().min(15);
    rom[0x134..0x134 + len].copy_from_slice(&t[..len]);
    rom[0x143] = if color { 0xC0 } else { 0x00 };
    // ROM only, 32 KiB, no RAM.
    rom[0x147] = 0x00;
    rom[0x148] = 0x00;
    rom[0x149] = 0x00;
    let mut sum: u8 = 0;
    for b in &rom[0x134..0x14D] {
        sum = sum.wrapping_sub(*b).wrapping_sub(1);
    }
    rom[0x14D] = sum;
    // loop: LDH A,(LY); LDH (SCX),A; JR loop
    rom[0x150..0x156].copy_from_slice(&[0xF0, 0x44, 0xE0, 0x43, 0x18, 0xFA]);
    rom
}

/// The memory the process uses, as each system counts it best: private
/// bytes on Windows, the proportional set size on Linux and Android, the
/// physical footprint on macOS.
pub fn memory_bytes() -> Option<u64> {
    imp::memory_bytes()
}

#[cfg(windows)]
mod imp {
    #[repr(C)]
    struct ProcessMemoryCountersEx {
        cb: u32,
        page_fault_count: u32,
        peak_working_set_size: usize,
        working_set_size: usize,
        quota_peak_paged_pool_usage: usize,
        quota_paged_pool_usage: usize,
        quota_peak_non_paged_pool_usage: usize,
        quota_non_paged_pool_usage: usize,
        pagefile_usage: usize,
        peak_pagefile_usage: usize,
        private_usage: usize,
    }

    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetCurrentProcess() -> isize;
        fn K32GetProcessMemoryInfo(process: isize, counters: *mut ProcessMemoryCountersEx, cb: u32) -> i32;
    }

    pub fn memory_bytes() -> Option<u64> {
        let cb = std::mem::size_of::<ProcessMemoryCountersEx>() as u32;
        // SAFETY: all-zero is a valid value of this plain struct.
        let mut c: ProcessMemoryCountersEx = unsafe { std::mem::zeroed() };
        c.cb = cb;
        // SAFETY: `c` is a PROCESS_MEMORY_COUNTERS_EX of the size passed;
        // the pseudo-handle needs no closing.
        let ok = unsafe { K32GetProcessMemoryInfo(GetCurrentProcess(), &mut c, cb) };
        (ok != 0).then_some(c.private_usage as u64)
    }
}

#[cfg(any(target_os = "linux", target_os = "android"))]
mod imp {
    pub fn memory_bytes() -> Option<u64> {
        let text = std::fs::read_to_string("/proc/self/smaps_rollup").ok()?;
        let line = text.lines().find(|l| l.starts_with("Pss:"))?;
        let kb: u64 = line.split_whitespace().nth(1)?.parse().ok()?;
        Some(kb * 1024)
    }
}

#[cfg(target_os = "macos")]
mod imp {
    /// `task_vm_info` up to `phys_footprint` (revision 1).
    #[repr(C)]
    #[derive(Default)]
    struct TaskVmInfo {
        virtual_size: u64,
        region_count: i32,
        page_size: i32,
        resident_size: u64,
        resident_size_peak: u64,
        device: u64,
        device_peak: u64,
        internal: u64,
        internal_peak: u64,
        external: u64,
        external_peak: u64,
        reusable: u64,
        reusable_peak: u64,
        purgeable_volatile_pmap: u64,
        purgeable_volatile_resident: u64,
        purgeable_volatile_virtual: u64,
        compressed: u64,
        compressed_peak: u64,
        compressed_lifetime: u64,
        phys_footprint: u64,
    }

    const TASK_VM_INFO: u32 = 22;

    unsafe extern "C" {
        static mach_task_self_: u32;
        fn task_info(task: u32, flavor: u32, info: *mut i32, count: *mut u32) -> i32;
    }

    pub fn memory_bytes() -> Option<u64> {
        let mut info = TaskVmInfo::default();
        let mut count = (std::mem::size_of::<TaskVmInfo>() / 4) as u32;
        // SAFETY: `info` is task_vm_info up to its revision-1 fields, and
        // `count` says how many 32-bit words of it there are.
        let kr = unsafe { task_info(mach_task_self_, TASK_VM_INFO, (&raw mut info).cast(), &mut count) };
        (kr == 0).then_some(info.phys_footprint)
    }
}

#[cfg(not(any(windows, target_os = "linux", target_os = "android", target_os = "macos")))]
mod imp {
    pub fn memory_bytes() -> Option<u64> {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn made_up_games_are_identified() {
        let gb = tessera_loader::identify("a.gb", rom("Amber 0", false)).unwrap();
        assert_eq!((gb.system, gb.header_title.as_str()), ("Game Boy", "Amber 0"));
        let gbc = tessera_loader::identify("b.gbc", rom("Brave 2", true)).unwrap();
        assert_eq!(gbc.system, "Game Boy Color");
        assert!(tessera_loader::load("a.gb", rom("Amber 0", false)).is_ok());
    }

    #[test]
    fn the_script_runs_through_and_reports() {
        let dir = tempfile::tempdir().unwrap();
        let mut b = Bench::new(dir.path(), 20);
        let mut now = Instant::now();
        // A first run opens on all the games.
        let mut screen = LIBRARY;
        let mut taps = Vec::new();
        let mut menu_item = 0;
        for _ in 0..20_000 {
            now += ms(4);
            let t = b.tick(now, screen, true);
            if t.done {
                break;
            }
            b.before_draw(now);
            b.after_draw(now + ms(1));
            if b.measuring {
                continue;
            }
            for c in t.codes {
                taps.push(c.clone());
                screen = match (screen, c.as_str()) {
                    (LIBRARY, "Pad:East") => HOME,
                    (HOME, "Pad:RightShoulder") => SYSTEMS,
                    (SYSTEMS, "Pad:South") => LIBRARY,
                    (LIBRARY, "Pad:Start") => SETTINGS,
                    (SETTINGS, "Pad:East") => LIBRARY,
                    (LIBRARY, "Pad:South") => PLAYING,
                    (PLAYING, "Pad:Guide") => {
                        menu_item = 0;
                        PAUSED
                    }
                    (PAUSED, "Pad:Guide") => PLAYING,
                    (PAUSED, "Pad:DPadUp") => {
                        // Resume, Picture, Reset, Quit: Up wraps to Quit.
                        menu_item = (menu_item + 3) % 4;
                        PAUSED
                    }
                    (PAUSED, "Pad:South") if menu_item == 3 => LIBRARY,
                    (LIBRARY, "Pad:LeftShoulder") => HOME,
                    (s, _) => s,
                };
            }
        }
        assert_eq!(
            taps,
            [
                "Pad:East",
                "Pad:RightShoulder",
                "Pad:South",
                "Pad:Start",
                "Pad:East",
                "Pad:South",
                "Pad:Guide",
                "Pad:Guide",
                "Pad:Guide",
                "Pad:DPadUp",
                "Pad:South",
                "Pad:LeftShoulder"
            ]
        );
        assert!(b.failed.is_none(), "{:?}", b.failed);
        let report = b.report();
        assert_eq!(report.lines().filter(|l| l.starts_with("| ") && !l.starts_with("| Phase")).count(), 8);
        assert!(report.contains("| playing |"), "{report}");
        assert!(report.contains("| home |"), "{report}");
    }

    #[test]
    fn a_screen_that_never_shows_stops_the_run() {
        let dir = tempfile::tempdir().unwrap();
        let mut b = Bench::new(dir.path(), 20);
        let mut now = Instant::now();
        let mut done = false;
        for _ in 0..10_000 {
            now += ms(10);
            if b.tick(now, PLAYING, true).done {
                done = true;
                break;
            }
        }
        assert!(done);
        assert!(b.report().contains("Stopped early: Home didn't show"));
    }

    #[test]
    fn memory_is_measured_here() {
        if cfg!(any(windows, target_os = "linux", target_os = "macos")) {
            assert!(memory_bytes().is_some_and(|b| b > 1_000_000));
        }
    }
}
