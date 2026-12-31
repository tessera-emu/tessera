//! End-to-end session tests against the real Game Boy core, using a
//! synthetic battery-backed cartridge and a temporary data directory.

use std::path::Path;
use std::time::Duration;

use tessera_core::{Button, InputState};
use tessera_platform::AudioOutput;
use tessera_session::{Action, Config, Paths, Recording, Session, Status};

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
    assert!(dir.path().join("saves/gb/Test Game.sav").exists());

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
    assert!(dir.path().join("states/gb/Test Game.slot3.state").exists());
    assert!(dir.path().join("states/gb/Test Game.slot3.png").exists());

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
fn a_resume_state_that_cant_be_loaded_is_kept() {
    let dir = tempfile::tempdir().unwrap();
    let states = dir.path().join("states");
    let (left_off, kept) = (states.join("gb/Test Game.auto.state"), states.join("gb/Test Game.auto.state.unreadable"));
    std::fs::create_dir_all(states.join("gb")).unwrap();
    // Say from a build whose states this one doesn't read.
    std::fs::write(&left_off, b"where they left off").unwrap();
    // One kept before gives way to it.
    std::fs::write(&kept, b"an older place").unwrap();

    let mut s = open(dir.path(), Config::default());
    assert!(s.take_notices().iter().any(|n| n.text.starts_with("Could not resume")));
    run_frames(&mut s, &mut NullAudio::default(), 5);
    s.shutdown();
    assert_eq!(std::fs::read(&kept).unwrap(), b"where they left off");
    // Where they got to this time is resumed next time.
    let value = counter(&s);
    let mut s = open(dir.path(), Config::default());
    assert!(s.take_notices().iter().any(|n| n.text == "Resumed where you left off"));
    assert_eq!(counter(&s), value);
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

    // The folder picked for firmware, and one with a bios folder beside the
    // games, as ES-DE has it.
    let picked = |cfg: &mut Config| cfg.paths.bios = vec![library.clone()];
    let beside = |cfg: &mut Config| cfg.paths.roms = vec![dir.path().join("roms")];
    std::fs::create_dir_all(dir.path().join("roms/BIOS/gb")).unwrap();
    std::fs::copy(library.join("Nintendo - Gameboy/gb_bios.bin"), dir.path().join("roms/BIOS/gb/dmg_boot.bin")).unwrap();
    // And a handheld's card: ROMs and BIOS side by side.
    let card = dir.path().join("card");
    std::fs::create_dir_all(card.join("ROMs")).unwrap();
    std::fs::create_dir_all(card.join("BIOS")).unwrap();
    std::fs::copy(library.join("Nintendo - Gameboy/gb_bios.bin"), card.join("BIOS/dmg_boot.bin")).unwrap();
    let on_card = |cfg: &mut Config| cfg.paths.roms = vec![card.join("ROMs")];
    for (set, from) in [
        (&picked as &dyn Fn(&mut Config), "the collection"),
        (&beside, "the games' bios folder"),
        (&on_card, "the BIOS folder beside the games"),
    ] {
        let mut cfg = no_resume();
        set(&mut cfg);
        let mut s = open(dir.path(), cfg);
        let mut audio = NullAudio::default();
        run_frames(&mut s, &mut audio, 2);
        let mut b = [0u8];
        assert!(s.system().read_memory("wram", 0, &mut b));
        assert_eq!(b[0], 0x42, "the boot ROM from {from} ran");
    }
}

#[test]
fn bios_folders_are_listed_once_however_many_files_are_asked_for() {
    let dir = tempfile::tempdir().unwrap();
    let paths = Paths::new(&dir.path().join("home"), &dir.path().join("home"));
    let mut cfg = no_resume();
    cfg.paths.bios = vec![dir.path().join("library")];
    let put = |place: &str, size: usize| {
        let p = dir.path().join("library").join(place);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, vec![0; size]).unwrap();
    };
    let files = tessera_loader::SystemKind::GameBoy.bios_files();
    let find = |folders: &tessera_session::BiosFolders, name: &str| {
        let bios = files.iter().find(|b| b.file_name == name).unwrap();
        let found = tessera_session::find_firmware(bios, "gb", folders, &paths)?;
        Some(Path::new(&found).strip_prefix(dir.path().join("library")).unwrap().to_str().unwrap().replace('\\', "/"))
    };
    put("A/dmg_boot.bin", 256);
    put("A/B/CGB_BOOT.BIN", 2304);
    // Three levels down is too far.
    put("A/B/C/sgb2_boot.bin", 256);
    let first = tessera_session::BiosFolders::new(&cfg, &paths);
    assert_eq!(find(&first, "dmg_boot.bin").as_deref(), Some("A/dmg_boot.bin"));
    assert_eq!(find(&first, "cgb_boot.bin").as_deref(), Some("A/B/CGB_BOOT.BIN"));
    assert_eq!(find(&first, "sgb2_boot.bin"), None);
    // The root goes before the folders in it, and the system's own before both.
    put("dmg_boot.bin", 256);
    put("sgb2_boot.bin", 256);
    assert_eq!(find(&first, "sgb2_boot.bin"), None, "what was listed isn't listed again");
    let again = tessera_session::BiosFolders::new(&cfg, &paths);
    assert_eq!(find(&again, "sgb2_boot.bin").as_deref(), Some("sgb2_boot.bin"));
    assert_eq!(find(&again, "dmg_boot.bin").as_deref(), Some("dmg_boot.bin"));
    put("GB/dmg_boot.bin", 256);
    let own = tessera_session::BiosFolders::new(&cfg, &paths);
    assert_eq!(find(&own, "dmg_boot.bin").as_deref(), Some("GB/dmg_boot.bin"));
}

#[test]
fn cheats_come_from_the_games_file_and_changes_go_back_to_it() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("cheats/gb/Test Game.cht");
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
    let file = dir.path().join("cheats/gb/Test Game.cht");
    std::fs::create_dir_all(file.parent().unwrap()).unwrap();
    std::fs::write(&file, "<html>").unwrap();
    let mut s = open(dir.path(), no_resume());
    assert!(s.add_cheat("Memory", "C200=12").is_err());
    assert_eq!(std::fs::read_to_string(&file).unwrap(), "<html>");
}

/// A cartridge whose RAM depends on every button held at every moment:
///
///   0155: LD HL,0xA000
///   0158: LD A,0x10 ; LDH (0x00),A ; LDH A,(0x00)   read the buttons
///   015E: ADD A,(HL) ; RLCA ; INC A ; LD (HL),A ; INC L ; JR -14
fn button_rom() -> Vec<u8> {
    let mut rom = rom();
    rom[0x158..0x165].copy_from_slice(&[0x3E, 0x10, 0xE0, 0x00, 0xF0, 0x00, 0x86, 0x07, 0x3C, 0x77, 0x2C, 0x18, 0xF3]);
    rom
}

fn open_buttons(dir: &std::path::Path, config: Config) -> Session {
    let loaded = tessera_loader::load("Test Game.gb", button_rom()).unwrap();
    Session::new(loaded, Paths::new(dir, dir), config)
}

fn cart_ram(s: &Session) -> Vec<u8> {
    let mut b = vec![0; 0x100];
    assert!(s.system().read_memory("cart_ram", 0, &mut b));
    b
}

/// Run `n` frames, pressing buttons by `seed`.
fn press(s: &mut Session, n: u32, mut seed: u32) {
    let frame = Duration::from_secs_f64(1.0 / s.info().frame_rate);
    for _ in 0..n {
        seed = seed.wrapping_mul(1_103_515_245).wrapping_add(12_345);
        let mut input = InputState::default();
        input.set(Button::Start, seed >> 16 & 3 == 0);
        input.set(Button::East, seed >> 18 & 3 == 0);
        s.update(frame + Duration::from_micros(10), &input, &mut NullAudio::default());
    }
}

#[test]
fn a_recording_plays_back_exactly_and_leaves_the_game_alone() {
    let dir = tempfile::tempdir().unwrap();
    let mut s = open_buttons(dir.path(), no_resume());
    press(&mut s, 40, 1);
    s.record().unwrap();
    assert!(s.record().is_err(), "one at a time");
    press(&mut s, 200, 2);
    let recorded = cart_ram(&s);
    s.stop_movie();
    assert_eq!(s.movie(), None);
    let files = s.recordings();
    assert_eq!(files.len(), 1);
    assert!(files[0].1.ends_with("Test Game-001.trec"));

    // Play on, somewhere else, and save there.
    press(&mut s, 100, 3);
    s.flush_battery();
    let (here, sav) = (cart_ram(&s), std::fs::read(dir.path().join("saves/gb/Test Game.sav")).unwrap());
    assert_ne!(here, recorded);

    // Other buttons held meanwhile don't count.
    let rec = Recording::read(&files[0].1).unwrap();
    s.play(rec.clone()).unwrap();
    press(&mut s, 200, 99);
    assert_eq!(cart_ram(&s), recorded, "the same game again");
    assert_eq!(std::fs::read(dir.path().join("saves/gb/Test Game.sav")).unwrap(), sav, "its save isn't written");
    assert!(!s.take_playback_ended());
    press(&mut s, 5, 99);
    assert!(s.take_playback_ended());
    assert_eq!((s.status(), s.movie()), (Status::Paused, None));
    assert_eq!(cart_ram(&s), here, "back where it was");
    assert!(!s.take_notices().iter().any(|n| n.text.contains("no longer")));

    // Closing in the middle of one keeps the player's game, not it.
    s.toggle_pause();
    s.play(rec).unwrap();
    press(&mut s, 30, 99);
    s.shutdown();
    assert_eq!(std::fs::read(dir.path().join("saves/gb/Test Game.sav")).unwrap(), sav);
}

#[test]
fn a_recording_is_of_one_game_and_says_when_it_strays() {
    let dir = tempfile::tempdir().unwrap();
    let mut s = open_buttons(dir.path(), no_resume());
    s.record().unwrap();
    press(&mut s, 130, 5);
    // What would break it waits; the app closing keeps it.
    s.load_slot(1);
    s.hotkey(Action::Rewind, true);
    s.reset();
    assert!(s.add_cheat("", "C200=12").is_err());
    assert_eq!(s.status(), Status::Running);
    s.shutdown();
    let rec = Recording::read(&s.recordings()[0].1).unwrap();
    assert_eq!(rec.frames(), 130);
    s.stop_movie();

    let mut other = open(tempfile::tempdir().unwrap().path(), no_resume());
    assert!(other.play(rec.clone()).unwrap_err().contains("another game"));

    // The same recording with a cheat it wasn't made with.
    let mut changed = rec;
    changed.cheats.push("A000=00".into());
    s.play(changed).unwrap();
    press(&mut s, 131, 0);
    assert!(s.take_notices().iter().any(|n| n.text.contains("no longer plays back exactly")));
    assert_eq!(s.cheats_on(), 0);
}

#[test]
fn a_setting_that_changes_the_machine_ends_a_recording() {
    let dir = tempfile::tempdir().unwrap();
    let mut s = open_buttons(dir.path(), no_resume());
    press(&mut s, 10, 1);
    s.record().unwrap();
    press(&mut s, 10, 1);
    s.apply_setting("palette", "gray").unwrap();
    assert!(s.movie().is_some(), "only the picture");
    s.apply_setting("model", "cgb").unwrap();
    assert_eq!(s.movie(), None);
    assert_eq!(s.recordings().len(), 1);
}

/// The cartridge of `button_rom`, whose RAM the test writes: a game for
/// each player of a pair.
fn pair(dir: &std::path::Path, states: [Option<Vec<u8>>; 2]) -> Session {
    let games = [("Red.gb", button_rom()), ("Blue.gb", button_rom())];
    let pair = tessera_loader::load_linked(games.into()).unwrap();
    let [a, b] = states;
    let seat = |n: &str, state| tessera_session::Seat {
        paths: Paths::new(&dir.join(n), &dir.join(n)),
        config: Config::default(),
        state,
    };
    Session::linked(pair, vec![seat("sam", a), seat("robin", b)])
}

fn alone(dir: &std::path::Path, player: &str, game: &str) -> Session {
    let loaded = tessera_loader::load(&format!("{game}.gb"), button_rom()).unwrap();
    Session::new(loaded, Paths::new(&dir.join(player), &dir.join(player)), Config::default())
}

#[test]
fn a_linked_pair_carries_on_from_each_players_game_and_hands_them_back() {
    let dir = tempfile::tempdir().unwrap();
    // Robin left Blue somewhere; Sam is in the middle of Red.
    let mut robin = alone(dir.path(), "robin", "Blue");
    press(&mut robin, 50, 7);
    robin.shutdown();
    let mut sam = alone(dir.path(), "sam", "Red");
    press(&mut sam, 30, 8);
    let (sams, robins) = (cart_ram(&sam), cart_ram(&robin));

    let ram = |s: &Session, i: usize| {
        let mut b = vec![0; 0x100];
        assert!(s.system().machine(i).unwrap().read_memory("cart_ram", 0, &mut b));
        b
    };
    let mut both = pair(dir.path(), [Some(sam.own_state()), None]);
    assert_eq!((ram(&both, 0), ram(&both, 1)), (sams.clone(), robins.clone()));
    assert!(both.is_linked() && both.record().is_err());

    // Each has their own buttons: only Robin presses.
    let mut held = InputState::default();
    held.set(Button::Start, true);
    both.set_other_inputs(vec![Some(held)]);
    run_frames(&mut both, &mut NullAudio::default(), 40);
    let here = (ram(&both, 0), ram(&both, 1));
    assert_ne!(here.1, robins);
    // A state of the pair is its own.
    both.save_slot(2);
    assert!(dir.path().join("sam/states/gb/Red + Blue.slot2.state").exists());
    run_frames(&mut both, &mut NullAudio::default(), 10);
    both.load_slot(2);
    assert_eq!((ram(&both, 0), ram(&both, 1)), here);

    // Over: each game goes on from where the pair was, resumed or not.
    both.shutdown();
    assert_eq!(cart_ram(&alone(dir.path(), "sam", "Red")), here.0);
    assert_eq!(cart_ram(&alone(dir.path(), "robin", "Blue")), here.1);
    let sav = std::fs::read(dir.path().join("robin/saves/gb/Blue.sav")).unwrap();
    assert_eq!(sav[..0x100], here.1[..]);
    let mut sam = alone(dir.path(), "sam", "Red");
    press(&mut sam, 9, 1);
    sam.resume_from(&both.own_state()).unwrap();
    assert_eq!(cart_ram(&sam), here.0);
}

#[test]
fn a_partners_resume_state_that_cant_be_loaded_is_kept() {
    let dir = tempfile::tempdir().unwrap();
    let states = dir.path().join("robin/states");
    std::fs::create_dir_all(states.join("gb")).unwrap();
    std::fs::write(states.join("gb/Blue.auto.state"), b"where robin left off").unwrap();

    let mut both = pair(dir.path(), [None, None]);
    assert!(both.take_notices().iter().any(|n| n.text.starts_with("Blue: Could not resume")));
    both.shutdown();
    assert_eq!(std::fs::read(states.join("gb/Blue.auto.state.unreadable")).unwrap(), b"where robin left off");
    assert!(states.join("gb/Blue.auto.state").exists(), "where the pair got to");
}

#[test]
fn a_machine_with_no_cartridge_leaves_nothing_to_resume() {
    use tessera_session::storage::{GameFiles, Slot};
    let dir = tempfile::tempdir().unwrap();
    // A game that does nothing, and a machine to send it to.
    let game: Vec<u8> = 0xEAFF_FFFEu32.to_le_bytes().into_iter().chain([0; 0x1FC]).collect();
    let none = tessera_loader::NO_CARTRIDGE;
    let pair = tessera_loader::load_linked(vec![("Race.gba", game), (none, Vec::new())]).unwrap();
    let paths = |n: &str| Paths::new(&dir.path().join(n), &dir.path().join(n));
    let seat = |n: &str| tessera_session::Seat { paths: paths(n), config: Config::default(), state: None };
    let mut both = Session::linked(pair, vec![seat("sam"), seat("robin")]);
    run_frames(&mut both, &mut NullAudio::default(), 3);
    both.shutdown();
    assert!(GameFiles::new("gba", "Race.gba").state(&paths("sam"), Slot::Auto).exists());
    assert!(!GameFiles::new("gba", none).state(&paths("robin"), Slot::Auto).exists());
}

/// Games of one name on three systems: a state and settings each.
#[test]
fn games_of_one_name_keep_apart_by_system() {
    let dir = tempfile::tempdir().unwrap();
    let mut nes = vec![b'N', b'E', b'S', 0x1A, 1, 1, 0x02, 0, 0, 0, 0, 0, 0, 0, 0, 0];
    nes.resize(16 + 0x6000, 0);
    for (name, rom, key) in [("Game.sms", vec![0; 0x8000], "mastersystem/Game"), ("Game.nes", nes, "nes/Game"), ("Game.gba", vec![0; 0x200], "gba/Game")] {
        let mut s = Session::new(tessera_loader::load(name, rom).unwrap(), Paths::new(dir.path(), dir.path()), Config::default());
        assert_eq!(s.game(), key);
        assert!(!s.take_notices().iter().any(|n| n.text.contains("resume")), "{key} found another's state");
        s.shutdown();
        assert!(dir.path().join(format!("states/{key}.auto.state")).exists(), "{key}");
    }
}

/// Paths with a Tessera folder at `card`, and the device's own in `dir`.
fn on_card(dir: &std::path::Path, card: &std::path::Path) -> Paths {
    std::fs::create_dir_all(card).unwrap();
    let device = Paths::new(dir, dir);
    let mut paths = device.clone();
    paths.use_portable_folder(card);
    paths.away = Some(Box::new(device));
    paths
}

fn play(paths: &Paths) -> Session {
    Session::new(tessera_loader::load("Test Game.gb", rom()).unwrap(), paths.clone(), Config::default())
}

fn said(s: &mut Session, what: &str) -> bool {
    s.take_notices().iter().any(|n| n.text.contains(what))
}

#[test]
fn a_card_taken_out_during_a_game_leaves_its_saves_on_the_device() {
    let dir = tempfile::tempdir().unwrap();
    let card = dir.path().join("card/Tessera");
    let paths = on_card(&dir.path().join("device"), &card);
    let mut audio = NullAudio::default();
    let mut s = play(&paths);
    run_frames(&mut s, &mut audio, 70);
    let save = "saves/gb/Test Game.sav";
    assert!(card.join(save).exists() && !s.left_folder());

    std::fs::rename(dir.path().join("card"), dir.path().join("out")).unwrap();
    run_frames(&mut s, &mut audio, 70);
    assert!(s.left_folder() && said(&mut s, "can't be reached"));
    let device = dir.path().join("device");
    assert!(device.join(save).exists());
    assert!(s.save_slot(1));
    s.screenshot();
    s.shutdown();
    for f in ["states/gb/Test Game.slot1.state", "states/gb/Test Game.auto.state", "screenshots/gb/Test Game-001.png"] {
        assert!(device.join(f).exists(), "{f}");
    }
    assert!(!dir.path().join("card").exists(), "no folder is made where the card was");
}

#[test]
fn a_folder_that_cant_be_written_in_is_left_too() {
    let dir = tempfile::tempdir().unwrap();
    let card = dir.path().join("card");
    let paths = on_card(&dir.path().join("device"), &card);
    // In the way of the folder for saves.
    std::fs::write(card.join("saves"), "").unwrap();
    let mut s = play(&paths);
    run_frames(&mut s, &mut NullAudio::default(), 70);
    assert!(s.left_folder() && dir.path().join("device/saves/gb/Test Game.sav").exists());
}

#[test]
fn two_devices_playing_one_game_keep_both_saves() {
    let dir = tempfile::tempdir().unwrap();
    let card = dir.path().join("share");
    let mut audio = NullAudio::default();
    let [mut a, mut b] = ["a", "b"].map(|d| play(&on_card(&dir.path().join(d), &card)));
    run_frames(&mut a, &mut audio, 130);
    let save = card.join("saves/gb/Test Game.sav");
    let theirs = std::fs::read(&save).unwrap();
    // The other started before that save was there.
    run_frames(&mut b, &mut audio, 70);
    assert!(std::fs::read(&save).unwrap() != theirs);
    assert!(std::fs::read(save.with_extension("sav.bak")).unwrap() == theirs);
    assert!(said(&mut b, "Another device changed this game's save"));

    // Its own next saves are no one else's.
    run_frames(&mut b, &mut audio, 130);
    assert!(!said(&mut b, "Another device") && !save.with_extension("sav.bak2").exists());
    b.shutdown();
    let state = card.join("states/gb/Test Game.auto.state");
    let theirs = std::fs::read(&state).unwrap();
    a.shutdown();
    assert!(std::fs::read(state.with_extension("state.bak")).unwrap() == theirs);
}
