//! The Sony PlayStation: what the rest of Tessera knows about it before
//! it can run (docs/systems/psx/plan.md), and the machine as far as it
//! goes: [`machine::Psx`] starts the BIOS (the plan's step 2).

pub mod bus;
pub mod cdrom;
pub mod draws;
pub mod gpu;
pub mod gte;
pub mod hw;
pub mod machine;
pub mod mdec;
pub mod retroarch;
pub mod sio;
pub mod spu;
pub mod state;
pub mod system;

pub use system::PlayStation;

use tessera_core::{BiosFile, Button, SystemInfo};

/// The PlayStation's controller, the DualShock: L3 and R3 are its sticks
/// pressed in.
const BUTTONS: &[(Button, &str)] = &[
    (Button::Up, "Up"),
    (Button::Down, "Down"),
    (Button::Left, "Left"),
    (Button::Right, "Right"),
    (Button::South, "Cross"),
    (Button::East, "Circle"),
    (Button::West, "Square"),
    (Button::North, "Triangle"),
    (Button::L1, "L1"),
    (Button::R1, "R1"),
    (Button::L2, "L2"),
    (Button::R2, "R2"),
    (Button::L3, "L3"),
    (Button::R3, "R3"),
    (Button::Analog, "Analog"),
    (Button::Start, "Start"),
    (Button::Select, "Select"),
];

/// A frame in NTSC: 263 lines of 3,413 GPU cycles, the GPU at the CPU's
/// 33.8688 MHz times 11/7: about 59.29 Hz, as ps1-tests' `timers` measures
/// on hardware.
const FRAME_RATE: f64 = 33_868_800.0 * 11.0 / 7.0 / (263.0 * 3413.0);

/// A frame in PAL: 314 lines of 3,406 GPU cycles, about 49.76 Hz. The
/// system says so once the GPU is set to PAL, as the BIOS or the game does.
const FRAME_RATE_PAL: f64 = 33_868_800.0 * 11.0 / 7.0 / (314.0 * 3406.0);

pub const INFO: SystemInfo = SystemInfo {
    id: "psx",
    name: "Sony PlayStation",
    frame_rate: FRAME_RATE,
    audio_sample_rate: 44_100,
    pixel_aspect: 1.0,
    buttons: BUTTONS,
    players: 2,
};

/// The console's BIOS, one for each region: a game plays with its own
/// region's. The other names are other models' BIOS for the same region,
/// which games play with too.
pub const BIOS: &[BiosFile] = &[
    BiosFile {
        file_name: "scph5501.bin",
        alt_names: &[
            "scph7003.bin",
            "scph1001.bin",
            "scph7001.bin",
            "scph7501.bin",
            "scph101.bin",
        ],
        description: "PlayStation BIOS (USA)",
        size: 512 * 1024,
        required: false,
    },
    BiosFile {
        file_name: "scph5502.bin",
        alt_names: &[
            "scph5552.bin",
            "scph1002.bin",
            "scph7002.bin",
            "scph7502.bin",
            "scph102.bin",
        ],
        description: "PlayStation BIOS (Europe)",
        size: 512 * 1024,
        required: false,
    },
    BiosFile {
        file_name: "scph5500.bin",
        alt_names: &[
            "scph1000.bin",
            "scph3000.bin",
            "scph3500.bin",
            "scph7000.bin",
            "scph100.bin",
        ],
        description: "PlayStation BIOS (Japan)",
        size: 512 * 1024,
        required: false,
    },
];
