//! Turbo Tests' disc for the TurboGrafx-CD, whose right answers were measured
//! on a console. It needs what `tools/fetch-pcengine-test-roms.sh` gets and a
//! System Card 3.0 of your own, named in `TESSERA_SYSTEM_CARD`, and passes
//! without them.

use std::path::Path;

use tessera_core::{Button, InputState};

/// What differs from a console: disc images don't keep index marks past the
/// first, nor the flag for pre-emphasis.
const EXCEPT: &[usize] = &[54, 55];

#[test]
fn turbo_tests_disc() {
    let dir = Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/../../test-roms/pcengine/turbo/cdrom"));
    let card = std::env::var_os("TESSERA_SYSTEM_CARD").and_then(|p| std::fs::read(p).ok());
    let (Some(card), true) = (card, dir.join("cdrom.bin").is_file()) else {
        println!("the disc or the System Card isn't there");
        return;
    };
    let open = |name: &str| -> std::io::Result<Box<dyn tessera_loader::ReadSeek>> { Ok(Box::new(std::io::BufReader::new(std::fs::File::open(dir.join(name))?))) };
    let mut console = tessera_loader::load_disc("cdrom.cue", open("cdrom.cue").unwrap(), &mut |n: &str| open(n)).unwrap().system;
    console.load_bios("syscard3.pce", &card).unwrap();
    let mut ram = [0u8; 0x200];
    let mut run = InputState::default();
    run.set(Button::Start, true);
    for frame in 0..9000 {
        console.run_frame(&if (420..426).contains(&frame) { run } else { InputState::default() });
        console.read_memory("ram", 0x200, &mut ram);
        if ram.starts_with(b"TURBOTST") && ram[9] == 2 {
            break;
        }
    }
    assert_eq!(ram[9], 2, "it isn't done");
    let wrong: Vec<usize> = (1..=62).filter(|n| ram[8 + 8 * n] != 1).collect();
    assert_eq!(wrong, EXCEPT);
}
