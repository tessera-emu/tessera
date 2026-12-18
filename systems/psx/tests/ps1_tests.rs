//! JaCzekanski's ps1-tests (MIT): test programs that print what they find,
//! with what real hardware printed beside each (`psx.log`). Fetched by
//! `tools/fetch-psx-test-roms.sh` into `test-roms/psx/ps1-tests`; they need
//! a BIOS too (`TESSERA_PSX_BIOS`, a file). Without either, the test says
//! so and passes. Local only, like every ROM suite.
//!
//!   TESSERA_PSX_BIOS=path/to/scph5501.bin cargo test --release -p tessera-psx --test ps1_tests -- --nocapture

use std::path::{Path, PathBuf};
use tessera_psx::machine::Psx;

fn tests_folder() -> PathBuf {
    std::env::var_os("TESSERA_PSX_TEST_ROMS")
        .map(PathBuf::from)
        .unwrap_or_else(|| Path::new(env!("CARGO_MANIFEST_DIR")).join("../../test-roms/psx"))
        .join("ps1-tests")
}

/// The BIOS, and the test's program and hardware log, or `None` to skip.
fn setup(test: &str) -> Option<(Vec<u8>, Vec<u8>, String)> {
    let bios = std::env::var_os("TESSERA_PSX_BIOS").map(PathBuf::from).filter(|p| p.is_file());
    let dir = tests_folder().join(test);
    let name = Path::new(test).file_name().unwrap().to_string_lossy().into_owned();
    let exe = std::fs::read(dir.join(format!("{name}.exe"))).ok();
    let (Some(bios), Some(exe)) = (bios, exe) else {
        println!("{test}: skipped; needs TESSERA_PSX_BIOS and tools/fetch-psx-test-roms.sh");
        return None;
    };
    let log = std::fs::read_to_string(dir.join("psx.log")).unwrap_or_default();
    Some((std::fs::read(bios).unwrap(), exe, log))
}

/// Run a test program until it prints `done` or `cycles` pass; what it
/// printed.
fn run(bios: &[u8], exe: &[u8], done: &str, cycles: u64) -> String {
    let mut psx = Psx::new(bios).unwrap();
    psx.boot_exe(exe).unwrap();
    let start = psx.cpu.cycles;
    while psx.cpu.cycles - start < cycles && !psx.tty.contains(done) {
        psx.step();
    }
    psx.tty
}

/// `cpu/access-time`'s table: segment name to cycles for 8, 16 and 32 bits.
/// It prints hundredths without a leading zero ("5.3" is 5.03).
fn access_table(log: &str) -> Vec<(String, [f64; 3])> {
    let fix = |s: &str| -> Option<f64> {
        let (whole, frac) = s.split_once('.').unwrap_or((s, "0"));
        Some(whole.parse::<f64>().ok()? + frac.parse::<f64>().ok()? / 100.0)
    };
    log.lines()
        .filter_map(|l| {
            let (name, rest) = l.split_once('(')?;
            let (_, values) = rest.split_once(')')?;
            let v: Vec<f64> = values.split_whitespace().map(fix).collect::<Option<_>>()?;
            (v.len() == 3).then(|| (name.trim().to_string(), [v[0], v[1], v[2]]))
        })
        .collect()
}

/// Where Tessera is known to differ from hardware, and why; anything else
/// off by more than half a cycle fails.
///
/// The sound chip's unaligned 32-bit read is an `LWL`/`LWR` pair, two
/// 16-bit reads: 36 cycles here, 39 on hardware. Both emulators that time
/// reads (DuckStation, Mednafen) read whole words and land further off.
const ACCESS_KNOWN: &[(&str, usize)] = &[("SPUCNT", 2)];

#[test]
fn access_time_matches_hardware() {
    let Some((bios, exe, log)) = setup("cpu/access-time") else { return };
    let out = run(&bios, &exe, "Done.", 2_000_000_000);
    println!("{out}");
    let want = access_table(&log);
    let got = access_table(&out);
    assert_eq!(got.len(), want.len(), "the program didn't print its whole table");
    let mut off = Vec::new();
    for ((name, w), (_, g)) in want.iter().zip(&got) {
        for i in 0..3 {
            // Within half a cycle of hardware.
            if (w[i] - g[i]).abs() > 0.5 && !ACCESS_KNOWN.contains(&(name.as_str(), i)) {
                off.push(format!("{name} {}-bit: {} on hardware, {} here", 8 << i, w[i], g[i]));
            }
        }
    }
    assert!(off.is_empty(), "{}", off.join("\n"));
}

/// `timers`: how many counts a delay loop of known length takes, by clock
/// source. Only the system clock's lines for now; the dot clock and HBlank
/// come with the GPU.
#[test]
fn timers_count_the_system_clock() {
    let Some((bios, exe, log)) = setup("timers") else { return };
    let out = run(&bios, &exe, "Testing Timer0 sync modes", 400_000_000);
    println!("{out}");
    let lines = |text: &str| -> Vec<String> {
        text.lines()
            .filter(|l| l.contains("System clock") && l.contains("cycles delay"))
            .map(str::to_string)
            .collect()
    };
    let (want, got) = (lines(&log), lines(&out));
    assert_eq!(got.len(), want.len(), "the program didn't print every line");
    // Known: the ten instructions around each delay loop take 2 cycles more
    // here than on hardware, so system-clock readings are 2 over (and the
    // clock/8 ones the same, rounded). Probably a load's wait overlapping
    // the instructions after it, which isn't modeled yet.
    const OVER: u32 = 2;
    for (w, g) in want.iter().zip(&got) {
        // Each line's most common reading: on hardware an interrupt can
        // land in one (6,737 for 1,011 once).
        let usual = |l: &str| -> u32 {
            let values: Vec<u32> = l.rsplit(':').next().unwrap().split(',').filter_map(|v| v.trim().parse().ok()).collect();
            *values.iter().max_by_key(|v| values.iter().filter(|x| x == v).count()).unwrap()
        };
        let eighths = w.contains("/8");
        let want = if eighths { usual(w) } else { usual(w) + OVER };
        assert!(usual(g).abs_diff(want) <= u32::from(eighths), "\nhardware: {w}\nhere:     {g}");
    }
}

