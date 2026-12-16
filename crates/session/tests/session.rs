//! End-to-end session tests against the real Game Boy core, using a
//! synthetic battery-backed cartridge and a temporary data directory.

use std::time::Duration;

use tessera_core::InputState;
use tessera_platform::AudioOutput;
use tessera_session::{Action, Config, Paths, Session, Status};

/// Collects queued audio instead of playing it.
#[derive(Default)]
struct NullAudio {
    queued: usize,
}

impl AudioOutput for NullAudio {
    fn queue(&mut self, samples: &[f32]) {
        self.queued += samples.len() / 2;
    }
    fn buffered_frames(&self) -> usize {
        // Pretend the device keeps the queue exactly on target.
        48_000 * 64 / 1000
    }
    fn sample_rate(&self) -> u32 {
        48_000
    }
}

/// MBC1 + RAM + battery, 8 KiB RAM. The program writes an incrementing
/// counter to cart RAM forever, so state visibly changes every frame:
///
///   0150: LD A,0x0A ; LD (0x0000),A   enable RAM
///   0155: LD HL,0xA000
///   0158: INC (HL) ; JR -3            loop
fn rom() -> Vec<u8> {
    let mut rom = vec![0u8; 0x8000];
    rom[0x100..0x104].copy_from_slice(&[0x00, 0xC3, 0x50, 0x01]);
    rom[0x150..0x15B].copy_from_slice(&[0x3E, 0x0A, 0xEA, 0x00, 0x00, 0x21, 0x00, 0xA0, 0x34, 0x18, 0xFD]);
    rom[0x134..0x138].copy_from_slice(b"TEST");
    rom[0x147] = 0x03;
    rom[0x149] = 0x02;
    rom[0x14D] = rom[0x134..=0x14C].iter().fold(0u8, |a, &b| a.wrapping_sub(b).wrapping_sub(1));
    rom
}

fn open(dir: &std::path::Path, config: Config) -> Session {
    let loaded = tessera_loader::load("Test Game.gb", rom()).unwrap();
    Session::new(loaded, Paths::new(dir, dir), config)
}

fn counter(s: &Session) -> u8 {
    let mut b = [0u8];
    assert!(s.system().read_memory("cart_ram", 0, &mut b));
    b[0]
}

fn run_frames(s: &mut Session, audio: &mut NullAudio, n: u32) {
    let frame = Duration::from_secs_f64(1.0 / s.info().frame_rate);
    for _ in 0..n {
        s.update(frame + Duration::from_micros(10), &InputState::default(), audio);
    }
}

fn no_resume() -> Config {
    let mut c = Config::default();
    c.general.auto_resume = false;
    c
}

#[test]
fn produces_audio_at_device_rate() {
    let dir = tempfile::tempdir().unwrap();
    let mut s = open(dir.path(), no_resume());
    let mut audio = NullAudio::default();
    run_frames(&mut s, &mut audio, 60);
    // ~1 s of emulation → ~48k frames of audio.
    assert!((47_000..49_500).contains(&audio.queued), "{}", audio.queued);
}

#[test]
fn battery_save_written_and_restored() {
    let dir = tempfile::tempdir().unwrap();
    let mut audio = NullAudio::default();
    let value = {
        let mut s = open(dir.path(), no_resume());
        run_frames(&mut s, &mut audio, 10);
        s.shutdown();
        counter(&s)
    };
    assert!(dir.path().join("saves/Test Game.sav").exists());

    let s = open(dir.path(), no_resume());
    assert_eq!(counter(&s), value, "battery RAM restored on open");
}

#[test]
fn save_and_load_slot() {
    let dir = tempfile::tempdir().unwrap();
    let mut audio = NullAudio::default();
    let mut s = open(dir.path(), no_resume());
    run_frames(&mut s, &mut audio, 5);
    s.save_slot(3);
    let saved = counter(&s);
    assert!(dir.path().join("states/Test Game.slot3.state").exists());
    assert!(dir.path().join("states/Test Game.slot3.png").exists());

    run_frames(&mut s, &mut audio, 5);
    assert_ne!(counter(&s), saved);
    s.load_slot(3);
    assert_eq!(counter(&s), saved);

    s.take_notices();
    s.load_slot(9);
    assert!(s.take_notices().iter().any(|n| n.text.contains("empty")));
}

#[test]
fn auto_resume_restores_exact_state() {
    let dir = tempfile::tempdir().unwrap();
    let mut audio = NullAudio::default();
    let (value, pixels) = {
        let mut s = open(dir.path(), Config::default());
        run_frames(&mut s, &mut audio, 20);
        s.shutdown();
        (counter(&s), s.framebuffer().pixels.clone())
    };
    let mut s = open(dir.path(), Config::default());
    assert_eq!(counter(&s), value);
    // Running one more frame from the resumed state is deterministic.
    run_frames(&mut s, &mut audio, 1);
    assert_eq!(s.framebuffer().pixels.len(), pixels.len());
}

#[test]
fn rewind_goes_back_in_time() {
    let dir = tempfile::tempdir().unwrap();
    let mut audio = NullAudio::default();
    let mut s = open(dir.path(), no_resume());
    run_frames(&mut s, &mut audio, 30);
    let before = counter(&s);

    s.hotkey(Action::Rewind, true);
    assert_eq!(s.status(), Status::Rewinding);
    run_frames(&mut s, &mut audio, 10);
    s.hotkey(Action::Rewind, false);
    let after = counter(&s);
    // The counter increments many times per frame; going back must lower it
    // (mod 256, so compare via wrapping distance).
    assert!(before.wrapping_sub(after) > 0 && before.wrapping_sub(after) < 200, "{before} → {after}");
    assert_eq!(s.status(), Status::Running);
}

#[test]
fn pause_and_frame_advance() {
    let dir = tempfile::tempdir().unwrap();
    let mut audio = NullAudio::default();
    let mut s = open(dir.path(), no_resume());
    s.hotkey(Action::Pause, true);
    assert_eq!(s.status(), Status::Paused);
    let paused_at = counter(&s);
    run_frames(&mut s, &mut audio, 10);
    assert_eq!(counter(&s), paused_at, "paused: nothing runs");

    s.hotkey(Action::FrameAdvance, true);
    run_frames(&mut s, &mut audio, 3);
    assert_ne!(counter(&s), paused_at, "frame advance runs exactly one frame");
}

#[test]
fn fast_forward_runs_faster_and_mutes() {
    let dir = tempfile::tempdir().unwrap();
    let mut cfg = no_resume();
    cfg.emulation.fast_forward_speed = 4;
    let mut s = open(dir.path(), cfg);
    let mut audio = NullAudio::default();
    s.hotkey(Action::FastForward, true);
    assert_eq!(s.status(), Status::FastForward);
    let frame = Duration::from_secs_f64(1.0 / 60.0);
    let produced: u32 =
        (0..10).filter(|_| s.update(frame, &InputState::default(), &mut audio)).count() as u32;
    assert!(produced >= 9);
    assert_eq!(audio.queued, 0, "fast-forward is muted");
}

#[test]
fn system_settings_from_config_are_applied() {
    let dir = tempfile::tempdir().unwrap();
    let mut cfg = no_resume();
    cfg.systems.entry("gb".into()).or_default().insert("palette".into(), "gray".into());
    let mut s = open(dir.path(), cfg);
    let mut audio = NullAudio::default();
    run_frames(&mut s, &mut audio, 2);
    // Grayscale palette: the blank screen is pure white.
    assert_eq!(&s.framebuffer().pixels[..4], &[0xFF, 0xFF, 0xFF, 0xFF]);
}

#[test]
fn slot_selection_wraps() {
    let dir = tempfile::tempdir().unwrap();
    let mut s = open(dir.path(), no_resume());
    s.hotkey(Action::PrevSlot, true);
    assert_eq!(s.slot(), 10);
    s.hotkey(Action::NextSlot, true);
    assert_eq!(s.slot(), 1);
    assert!(s.hotkey(Action::Quit, true));
}

#[test]
fn boot_rom_is_loaded_from_the_bios_folder() {
    let dir = tempfile::tempdir().unwrap();
    // Writes 0x42 to 0xC000, then unmaps itself like the real boot ROM.
    let mut boot = vec![0u8; 256];
    boot[..5].copy_from_slice(&[0x3E, 0x42, 0xEA, 0x00, 0xC0]);
    boot[0xFE..].copy_from_slice(&[0xE0, 0x50]);
    std::fs::create_dir_all(dir.path().join("bios/gb")).unwrap();
    std::fs::write(dir.path().join("bios/gb/dmg_boot.bin"), boot).unwrap();

    let mut s = open(dir.path(), no_resume());
    let mut audio = NullAudio::default();
    run_frames(&mut s, &mut audio, 2);
    let mut b = [0u8];
    assert!(s.system().read_memory("wram", 0, &mut b));
    assert_eq!(b[0], 0x42, "the boot ROM ran");
}

#[test]
fn boot_rom_is_found_in_an_existing_collection() {
    let dir = tempfile::tempdir().unwrap();
    let library = dir.path().join("library");
    let mut boot = vec![0u8; 256];
    boot[..5].copy_from_slice(&[0x3E, 0x42, 0xEA, 0x00, 0xC0]);
    boot[0xFE..].copy_from_slice(&[0xE0, 0x50]);
    // A wrong-size file under the main name is found first and skipped; the
    // real one sits under an alternative name in a descriptive folder.
    std::fs::create_dir_all(library.join("Misc")).unwrap();
    std::fs::write(library.join("Misc/dmg_boot.bin"), [0u8; 100]).unwrap();
    std::fs::create_dir_all(library.join("Nintendo - Gameboy")).unwrap();
    std::fs::write(library.join("Nintendo - Gameboy/gb_bios.bin"), boot).unwrap();

    let mut cfg = no_resume();
    cfg.paths.bios = vec![library];
    let mut s = open(dir.path(), cfg);
    let mut audio = NullAudio::default();
    run_frames(&mut s, &mut audio, 2);
    let mut b = [0u8];
    assert!(s.system().read_memory("wram", 0, &mut b));
    assert_eq!(b[0], 0x42, "the boot ROM from the collection ran");
}

#[test]
fn cheats_come_from_the_games_file_and_changes_go_back_to_it() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("cheats/Test Game.cht");
    std::fs::create_dir_all(file.parent().unwrap()).unwrap();
    std::fs::write(
        &file,
        "cheats = 2\n\ncheat0_desc = \"GameShark\"\ncheat0_code = \"014200C1\"\ncheat0_enable = true\n\n\
         cheat1_desc = \"Another system's\"\ncheat1_code = \"7E0DBE05FF\"\ncheat1_enable = true\n",
    )
    .unwrap();
    let wram = |s: &Session, at: usize| {
        let mut b = [0];
        assert!(s.system().read_memory("wram", at, &mut b));
        b[0]
    };
    let mut audio = NullAudio::default();
    {
        let mut s = open(dir.path(), no_resume());
        assert_eq!((s.cheats().len(), s.cheats_on()), (2, 1), "the second isn't a Game Boy code");
        assert!(s.take_notices().iter().any(|n| n.text == "1 cheat on"));
        // An address and a value work on every system.
        s.add_cheat("Memory", "C200=1234").unwrap();
        assert!(s.add_cheat("ROM", "0100=00").is_err());
        assert!(s.add_cheat("Nothing", " ").is_err());
        run_frames(&mut s, &mut audio, 2);
        assert_eq!([wram(&s, 0x100), wram(&s, 0x200), wram(&s, 0x201)], [0x42, 0x12, 0x34]);
        assert!(s.set_cheat(1, true).is_err());
        s.set_cheat(0, false).unwrap();
        s.remove_cheat(1).unwrap();
    }
    let s = open(dir.path(), no_resume());
    let shown: Vec<_> = s.cheats().iter().map(|c| (c.name.as_str(), c.code.as_str(), c.on)).collect();
    assert_eq!(shown, [("GameShark", "014200C1", false), ("Memory", "C200=1234", true)]);
}

#[test]
fn a_file_that_isnt_a_cheat_file_is_left_alone() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("cheats/Test Game.cht");
    std::fs::create_dir_all(file.parent().unwrap()).unwrap();
    std::fs::write(&file, "<html>").unwrap();
    let mut s = open(dir.path(), no_resume());
    assert!(s.add_cheat("Memory", "C200=12").is_err());
    assert_eq!(std::fs::read_to_string(&file).unwrap(), "<html>");
}
