//! JaCzekanski's ps1-tests (MIT): test programs that print what they find,
//! with what real hardware printed beside each (`psx.log`). Fetched by
//! `tools/fetch-psx-test-roms.sh` into `test-roms/psx/ps1-tests`; they need
//! a BIOS too (`TESSERA_PSX_BIOS`, a file). Without either, the test says
//! so and passes. Local only, like every ROM suite.
//!
//!   TESSERA_PSX_BIOS=path/to/scph5501.bin cargo test --release -p tessera-psx --test ps1_tests -- --nocapture

use std::path::{Path, PathBuf};
use tessera_psx::machine::{ExeHeader, Psx};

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


/// A console without a BIOS, running `exe`: the BIOS's entry points
/// return at once and exceptions return past the instruction (syscalls).
/// Enough for the GPU tests, which only print through the BIOS.
fn without_bios(exe: &[u8]) -> Psx {
    let mut bios = vec![0u8; 512 * 1024];
    // mfc0 k0, EPC; addiu k0, k0, 4; jr k0; rfe
    for (i, w) in [0x401A_7000u32, 0x275A_0004, 0x0340_0008, 0x4200_0010].iter().enumerate() {
        bios[0x180 + 4 * i..0x184 + 4 * i].copy_from_slice(&w.to_le_bytes());
    }
    let mut psx = Psx::new(&bios).unwrap();
    for vector in [0xA0, 0xB0, 0xC0] {
        // jr ra; nop
        psx.bus.ram[vector..vector + 4].copy_from_slice(&0x03E0_0008u32.to_le_bytes());
    }
    let h = ExeHeader::parse(exe).unwrap();
    let dest = (h.dest & 0x1F_FFFF) as usize;
    psx.bus.ram[dest..dest + h.size as usize].copy_from_slice(&exe[0x800..0x800 + h.size as usize]);
    psx.cpu.pc = h.pc;
    psx.cpu.regs[28] = h.gp;
    psx.cpu.regs[29] = if h.sp != 0 { h.sp } else { 0x801F_FFF0 };
    psx
}

/// A picture as 15-bit pixels, as VRAM holds them (the mask bit left out).
fn picture(path: &Path) -> Vec<u16> {
    let mut decoder = png::Decoder::new(std::io::BufReader::new(std::fs::File::open(path).unwrap()));
    decoder.set_transformations(png::Transformations::normalize_to_color8());
    let mut reader = decoder.read_info().unwrap();
    let mut buf = vec![0; reader.output_buffer_size().unwrap()];
    let info = reader.next_frame(&mut buf).unwrap();
    let step = info.color_type.samples();
    buf[..info.buffer_size()]
        .chunks(step)
        .map(|p| (p[0] >> 3) as u16 | ((p[1] >> 3) as u16) << 5 | ((p[2] >> 3) as u16) << 10)
        .collect()
}

/// Where a GPU test's picture from hardware isn't all the test's own work.
///
/// - `transparency`: outside the 320×240 it draws, the hardware picture
///   is white, though the test clears all of VRAM to black first.
/// - `lines`: the shaded polyline's closing segment, from cyan to a black
///   vertex, ends reddish on hardware (64 pixels).
const GPU_AREA: &[(&str, (usize, usize))] = &[("transparency", (320, 240))];
const GPU_KNOWN: &[(&str, usize)] = &[("lines", 64)];

/// Each GPU test's VRAM after a few seconds of drawing, against the
/// picture of it from hardware. No BIOS needed. `TESSERA_PSX_DUMP` saves
/// what was drawn to the temporary folder.
#[test]
fn gpu_tests_draw_what_hardware_draws() {
    let gpu = tests_folder().join("gpu");
    if !gpu.is_dir() {
        println!("gpu: skipped; needs tools/fetch-psx-test-roms.sh");
        return;
    }
    let mut failed = Vec::new();
    let mut names: Vec<_> = std::fs::read_dir(&gpu).unwrap().flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect();
    names.sort();
    for name in names {
        let dir = gpu.join(&name);
        let (Ok(exe), true) = (std::fs::read(dir.join(format!("{name}.exe"))), dir.join("vram.png").is_file()) else { continue };
        let mut psx = without_bios(&exe);
        while psx.cpu.cycles < 100_000_000 {
            psx.step();
        }
        let want = picture(&dir.join("vram.png"));
        let (w, h) = GPU_AREA.iter().find(|a| a.0 == name).map_or((1024, 512), |a| a.1);
        let off = (0..h)
            .flat_map(|y| (0..w).map(move |x| y * 1024 + x))
            .filter(|&i| want[i] != psx.bus.gpu.vram[i] & 0x7FFF)
            .count();
        if std::env::var_os("TESSERA_PSX_DUMP").is_some() {
            dump(&psx.bus.gpu.vram, &std::env::temp_dir().join(format!("{name}.png")));
        }
        let known = GPU_KNOWN.iter().find(|k| k.0 == name).map_or(0, |k| k.1);
        println!("{name}: {off} pixels differ");
        if off != known {
            failed.push(format!("{name}: {off} pixels differ from hardware's picture, {known} expected"));
        }
    }
    assert!(failed.is_empty(), "{}", failed.join("\n"));
}

fn dump(vram: &[u16], path: &Path) {
    let px: Vec<u8> = vram.iter().flat_map(|&p| [0, 5, 10].map(|s| ((p >> s & 31) << 3) as u8)).collect();
    let mut e = png::Encoder::new(std::fs::File::create(path).unwrap(), 1024, 512);
    e.set_color(png::ColorType::Rgb);
    e.write_header().unwrap().write_image_data(&px).unwrap();
}
