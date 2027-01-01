//! The Game Boy Advance.
//!
//! So far: the CPU on its bus with interrupts, timers and DMA, and the
//! picture. Sound, saves, the serial port and the free BIOS are still to
//! come, and the app doesn't start games on it yet: the plan is
//! `docs/systems/gba/plan.md`.

use tessera_core::{
    BiosFile, Button, CheatFormat, Framebuffer, InputState, MemoryRegion, SettingDef, SettingKind, StateError, StateReader, StateWriter, System, SystemInfo,
};
use tessera_cpu::arm7tdmi::{Access, ArmBus, Cpu, MODE_IRQ, MODE_SVC, MODE_SYS};

mod apu;
mod bus;
mod bios;
pub mod cheats;
pub mod hardware;
mod header;
pub mod link;
mod multiboot;
pub mod ppu;
pub mod retroarch;
pub mod save;
pub use bus::Bus;
pub use link::Linked;
pub use header::Header;
pub use save::Save;

/// The handheld's clock, 2^24 Hz, over the 280,896 cycles of a frame: 228
/// lines of 1,232.
pub const FRAME_RATE: f64 = 16_777_216.0 / 280_896.0;
/// Clocks in a frame.
pub const CYCLES_PER_FRAME: u64 = 280_896;

const BUTTONS: &[(Button, &str)] = &[
    (Button::Up, "Up"),
    (Button::Down, "Down"),
    (Button::Left, "Left"),
    (Button::Right, "Right"),
    (Button::East, "A"),
    (Button::South, "B"),
    (Button::L1, "L"),
    (Button::R1, "R"),
    (Button::Select, "Select"),
    (Button::Start, "Start"),
];

pub const INFO: SystemInfo = SystemInfo {
    id: "gba",
    name: "Nintendo Game Boy Advance",
    frame_rate: FRAME_RATE,
    // What the sound's bias register asks for until a game changes it.
    audio_sample_rate: 32_768,
    pixel_aspect: 1.0,
    buttons: BUTTONS,
    players: 1,
};

/// The BIOS is 16 KiB.
pub const BIOS_SIZE: usize = 0x4000;

/// The handheld's own BIOS. Games will start without it, on a free one.
pub const BIOS: &[BiosFile] = &[BiosFile {
    file_name: "gba_bios.bin",
    alt_names: &[
        "gba_bios.rom",
        "gba.bin",
        "gba.rom",
        "agb_bios.bin",
        "bios_gba.bin",
    ],
    description: "Game Boy Advance BIOS",
    size: BIOS_SIZE,
    required: false,
}];

pub const SETTINGS: &[SettingDef] = &[
    SettingDef {
        key: "color_correction",
        label: "Color correction",
        description: "Show games with the darker, softer colors of the handheld's screen, as most were drawn for. Off shows the raw colors, which look brighter and suit games made for the backlit models.",
        kind: SettingKind::Toggle,
        default: "true",
    },
    SettingDef {
        key: "frame_blending",
        label: "Frame blending",
        description: "Mix each picture with the one before, as the handheld's slow screen did. Some games flicker things on alternate frames to make them look see-through, and need this to look right.",
        kind: SettingKind::Toggle,
        default: "false",
    },
    SettingDef {
        key: "boot_rom",
        label: "Startup animation",
        description: "Run the BIOS's startup (the logo and chime) before the game, if gba_bios.bin is installed. Off starts the game at once. Takes effect when a game starts or is reset.",
        kind: SettingKind::Toggle,
        default: "true",
    },
    // Only a cartridge with a light sensor has this one: it's last.
    SettingDef {
        key: "sunlight",
        label: "Sunlight",
        description: "How much sun the cartridge's light sensor sees, from none to the brightest day. The game's own gauge shows it.",
        kind: SettingKind::Range { min: 0, max: hardware::SUN_STEPS as i64 },
        default: "5",
    },
];

/// The handheld's screen for each 15-bit color: darker, and with some of
/// each color in the others. higan's Game Boy Advance color emulation
/// (Talarubi's, GPL-3.0).
fn screen_colors() -> Vec<[u8; 3]> {
    (0..0x8000u32)
        .map(|c| {
            let part = |shift: u32| (((c >> shift) & 31) as f64 / 31.0).powf(4.0);
            let (r, g, b) = (part(0), part(5), part(10));
            let out = |r_by: f64, g_by: f64, b_by: f64| {
                let v = ((r * r_by + g * g_by + b * b_by) / 255.0).powf(1.0 / 2.2) * 255.0 / 280.0;
                (v * 255.0).round().clamp(0.0, 255.0) as u8
            };
            [out(255.0, 50.0, 0.0), out(10.0, 230.0, 30.0), out(50.0, 10.0, 220.0)]
        })
        .collect()
}

/// A Game Boy Advance.
///
/// Without the handheld's BIOS it starts a game as the BIOS would leave
/// it, on a few instructions of its own that pass interrupts on to the
/// game, and answers the BIOS's calls (`SWI`) itself (`bios.rs`).
pub struct Gba {
    pub cpu: Cpu,
    pub bus: Bus,
    has_bios: bool,
    frames: u64,
    /// The settings, which outlast a reset.
    color_correction: bool,
    blending: bool,
    intro: bool,
    /// The corrected colors, made when first wanted; the last picture as
    /// corrected, for blending; and the picture shown when either is on.
    colors: Vec<[u8; 3]>,
    previous: Vec<u8>,
    shown: Framebuffer,
    /// The cheats in effect, and the cartridge's bytes their patches
    /// replaced. They outlast a reset and aren't in save states.
    cheats: Vec<cheats::Cheat>,
    patched: Vec<(usize, u8)>,
    /// For a cartridge's own hardware: how much sun its light sensor
    /// sees, a time for its clock to tell in place of the real one, and
    /// how long its motor ran in the last frame.
    sun: u8,
    time: Option<i64>,
    rumble: f32,
    /// When the last picture ended.
    drawn_at: u64,
    /// Our own BIOS sending a game down the link cable, or waiting for
    /// one with no cartridge: it runs in the CPU's place.
    multiboot: Option<multiboot::Multiboot>,
}

/// The memory a cheat's steps see: the RAMs, video memory, the cartridge
/// to read, and of the registers only the buttons.
struct CheatMemory<'a>(&'a mut Bus);

impl CheatMemory<'_> {
    fn byte(&mut self, address: u32) -> Option<&mut u8> {
        let a = address as usize;
        let bus = &mut *self.0;
        match address >> 24 {
            0x02 => Some(&mut bus.ewram[a & 0x3_FFFF]),
            0x03 => Some(&mut bus.iwram[a & 0x7FFF]),
            0x05 => Some(&mut bus.ppu.palette[a & 0x3FF]),
            0x06 => {
                let at = a & 0x1_FFFF;
                Some(&mut bus.ppu.vram[if at >= 0x1_8000 { at - 0x8000 } else { at }])
            }
            0x07 => Some(&mut bus.ppu.oam[a & 0x3FF]),
            _ => None,
        }
    }
}

impl cheats::Memory for CheatMemory<'_> {
    fn read(&mut self, address: u32, width: u8) -> u32 {
        (0..width as u32).fold(0, |v, i| {
            let at = address.wrapping_add(i);
            let byte = match at >> 24 {
                0x04 if at & 0x00FF_FFFE == 0x130 => ((!self.0.keys & 0x3FF) >> ((at & 1) * 8)) as u8,
                0x08..=0x0D => self.0.rom.get(at as usize & 0x1FF_FFFF).copied().unwrap_or(0),
                _ => self.byte(at).map_or(0, |b| *b),
            };
            v | (byte as u32) << (i * 8)
        })
    }

    fn write(&mut self, address: u32, width: u8, value: u32) {
        for i in 0..width as u32 {
            if let Some(byte) = self.byte(address.wrapping_add(i)) {
                *byte = (value >> (i * 8)) as u8;
            }
        }
    }
}

const STATE_TAG: [u8; 4] = *b"GBA ";
const STATE_VERSION: u16 = 10;

const SWI_VECTOR: u32 = 0x08;

/// What stands in for the BIOS: every vector returns, but the IRQ one,
/// which calls the handler the game left at 0x03007FFC, as the BIOS does.
const STAND_IN: [(usize, u32); 13] = [
    (0x00, 0xEAFF_FFFE), // reset: stay
    (0x04, 0xE1B0_F00E), // undefined: MOVS PC, LR
    (0x08, 0xE1B0_F00E), // SWI: MOVS PC, LR
    (0x0C, 0xE25E_F004), // aborts: SUBS PC, LR, #4
    (0x10, 0xE25E_F008),
    (0x18, 0xEA00_0042), // IRQ: B 0x128
    (0x128, 0xE92D_500F), // STMFD SP!, {R0-R3, R12, LR}
    (0x12C, 0xE3A0_0301), // MOV R0, #0x04000000
    (0x130, 0xE28F_E000), // ADD LR, PC, #0
    (0x134, 0xE510_F004), // LDR PC, [R0, #-4]
    (0x138, 0xE8BD_500F), // LDMFD SP!, {R0-R3, R12, LR}
    (0x13C, 0xE25E_F004), // SUBS PC, LR, #4
    // Never run: it's what was last fetched when the interrupt is over,
    // and so what a game reading the BIOS's memory is given.
    (0x144, 0xE55E_C002),
];

/// What a game reading the BIOS's memory is given after a call.
const AFTER_CALL: u32 = 0xE3A0_2004;

/// A branch between two words of a piece of the BIOS's code, counted in
/// words: `op` is the instruction with no offset.
const fn branch(op: u32, from: i32, to: i32) -> u32 {
    op | (to - from - 2) as u32 & 0x00FF_FFFF
}
const B: u32 = 0xEA00_0000;
const BEQ: u32 = 0x0A00_0000;
const BL: u32 = 0xEB00_0000;
const NOP: u32 = 0xE1A0_0000; // MOV R0, R0

/// Where [`WAIT`] sits in the BIOS's memory, and which of its words a
/// call starts at.
const WAIT_AT: u32 = 0x1C0;
const WAIT_ENTRY: u32 = 12;
const WAIT_SLEEP: i32 = 23;
const WAIT_EXIT: i32 = 41;

/// `IntrWait`, as code of the BIOS's own: sleep until an interrupt in R1
/// has come and the game's handler has noted it at 0x03007FF8. With R0
/// set, one noted before the call doesn't count.
///
/// It's code in the machine, where the other calls are answered from
/// outside it, because the game's interrupt handler runs in the middle of
/// it and can see where it was interrupted: four games in one library
/// don't start when the wait is anything else. As on the handheld, it
/// waits in system mode on the game's own stack, with what the `SWI`
/// saved on the supervisor's.
///
/// The instructions that do nothing are there for the time: with them
/// each way through takes the cycles the handheld's BIOS takes, to going
/// to sleep and from waking.
const WAIT: [u32; 55] = [
    // Take what's noted and asked for: R0 has it, and Z says there was none.
    0xE3A0_2000, // MOV R2, #0
    0xE5CC_2208, // STRB R2, [R12, #0x208]  interrupts off (IME)
    0xE15C_20B8, // LDRH R2, [R12, #-8]     what the handler has noted
    0xE011_0002, // ANDS R0, R1, R2
    0x1022_2000, // EORNE R2, R2, R0
    0x114C_20B8, // STRNEH R2, [R12, #-8]
    0xE3A0_2001, // MOV R2, #1
    0xE5CC_2208, // STRB R2, [R12, #0x208]  interrupts on
    0xE12F_FF1E, // BX LR
    // One noted before the call counts: look before sleeping.
    branch(BL, 9, 0),
    branch(BEQ, 10, WAIT_SLEEP),
    branch(B, 11, WAIT_EXIT),
    // The call starts here, in supervisor mode.
    0xE92D_5800, // STMFD SP!, {R11, R12, LR}
    0xE14F_B000, // MRS R11, SPSR
    0xE92D_0800, // STMFD SP!, {R11}
    0xE20B_B080, // AND R11, R11, #0x80     the caller's IRQ bit
    0xE38B_B01F, // ORR R11, R11, #0x1F
    0xE121_F00B, // MSR CPSR_c, R11         system mode
    0xE92D_4004, // STMFD SP!, {R2, LR}
    0xE3A0_C301, // MOV R12, #0x04000000
    0xE350_0000, // CMP R0, #0
    branch(BEQ, 21, 9),
    branch(BL, 22, 0), //                   what was noted before is thrown away
    0xE3A0_2000, // sleep: MOV R2, #0
    0xE5CC_2301, // STRB R2, [R12, #0x301]  HALT
    // Awake: take what's noted, as above.
    0xE3A0_2000,
    0xE5CC_2208,
    0xE15C_20B8,
    0xE011_0002,
    0x1022_2000,
    0x114C_20B8,
    0xE3A0_2001,
    0xE5CC_2208,
    NOP,
    NOP,
    NOP,
    NOP,
    NOP,
    NOP,
    NOP,
    branch(BEQ, 40, WAIT_SLEEP),
    NOP, // exit
    NOP,
    NOP,
    NOP,
    NOP,
    0xE8BD_4004, // LDMFD SP!, {R2, LR}
    0xE3A0_C0D3, // MOV R12, #0xD3
    0xE121_F00C, // MSR CPSR_c, R12         supervisor mode, IRQs off
    0xE8BD_0800, // LDMFD SP!, {R11}
    0xE169_F00B, // MSR SPSR_cf, R11
    0xE8BD_5800, // LDMFD SP!, {R11, R12, LR}
    0xE1B0_F00E, // MOVS PC, LR
    0,
    // Never run: what was last fetched when the call is over.
    AFTER_CALL,
];

/// What a call costs with no time of its own: the `SWI`, and the way
/// back.
const CALL_FREE: u32 = 6;

/// Where [`BURN`] sits in the BIOS's memory, the word of it that holds
/// the count, and the cycles it takes beyond four for each of the count.
const BURN_AT: u32 = 0x340;
const BURN_COUNT: usize = 15;
const BURN_FIXED: u32 = 31;
const BURN_WORD: usize = BURN_AT as usize + BURN_COUNT * 4;

/// The time a call takes, as code of the BIOS's own: a count down in
/// system mode, with interrupts as the game had them. The call is
/// answered the moment it's made, and its time is spent here, because the
/// handheld's BIOS takes interrupts while it works: a game that clears a
/// screenful of memory with one call is a frame and more in it, and one
/// in the library waits forever for the interrupts it would miss.
const BURN: [u32; 17] = [
    0xE92D_5800, // STMFD SP!, {R11, R12, LR}
    0xE14F_B000, // MRS R11, SPSR
    0xE92D_0800, // STMFD SP!, {R11}
    0xE59F_C028, // LDR R12, count
    0xE20B_B080, // AND R11, R11, #0x80     the caller's IRQ bit
    0xE38B_B01F, // ORR R11, R11, #0x1F
    0xE121_F00B, // MSR CPSR_c, R11         system mode
    0xE25C_C001, // SUBS R12, R12, #1
    branch(0x1A00_0000, 8, 7), // BNE
    0xE3A0_C0D3, // MOV R12, #0xD3
    0xE121_F00C, // MSR CPSR_c, R12         supervisor mode, IRQs off
    0xE8BD_0800, // LDMFD SP!, {R11}
    0xE169_F00B, // MSR SPSR_cf, R11
    0xE8BD_5800, // LDMFD SP!, {R11, R12, LR}
    0xE1B0_F00E, // MOVS PC, LR
    0,           // the count
    // Never run: what was last fetched when the call is over.
    AFTER_CALL,
];

/// Where [`HALT`] sits in the BIOS's memory.
const HALT_AT: u32 = 0x2C0;
const HALT_PADS: usize = 3;

/// `Halt`, as code of the BIOS's own for the same reason: the interrupt
/// that ends it is taken inside the call, before the game is gone back to.
const HALT: [u32; 19 + HALT_PADS] = {
    let mut code = [NOP; 19 + HALT_PADS];
    let before = [
        0xE92D_5800, // STMFD SP!, {R11, R12, LR}
        0xE14F_B000, // MRS R11, SPSR
        0xE92D_0800, // STMFD SP!, {R11}
        0xE20B_B080, // AND R11, R11, #0x80
        0xE38B_B01F, // ORR R11, R11, #0x1F
        0xE121_F00B, // MSR CPSR_c, R11
        0xE92D_4004, // STMFD SP!, {R2, LR}
        0xE3A0_C301, // MOV R12, #0x04000000
        0xE3A0_2000, // MOV R2, #0
        0xE5CC_2301, // STRB R2, [R12, #0x301]
    ];
    let after = [0xE8BD_4004, 0xE3A0_C0D3, 0xE121_F00C, 0xE8BD_0800, 0xE169_F00B, 0xE8BD_5800, 0xE1B0_F00E, 0, AFTER_CALL];
    let mut i = 0;
    while i < before.len() {
        code[i] = before[i];
        i += 1;
    }
    i = 0;
    while i < after.len() {
        code[before.len() + HALT_PADS + i] = after[i];
        i += 1;
    }
    code
};

impl Gba {
    pub fn new(rom: Vec<u8>) -> Self {
        let save = Save::new(save::Kind::detect(&rom));
        let mut gba = Self {
            cpu: Cpu::new(),
            bus: Bus::new(rom),
            has_bios: false,
            frames: 0,
            color_correction: true,
            blending: false,
            intro: true,
            colors: Vec::new(),
            previous: Vec::new(),
            shown: Framebuffer::new(ppu::WIDTH as u32, ppu::HEIGHT as u32),
            cheats: Vec::new(),
            patched: Vec::new(),
            sun: 5,
            time: None,
            rumble: 0.0,
            drawn_at: 0,
            multiboot: None,
        };
        gba.bus.save = save;
        gba.power_on();
        gba
    }

    /// Give it the handheld's BIOS, and start over from it.
    pub fn set_bios(&mut self, data: &[u8]) -> Result<(), String> {
        if data.len() != BIOS_SIZE {
            return Err(format!("a Game Boy Advance BIOS is {BIOS_SIZE} bytes, not {}", data.len()));
        }
        self.bus.bios.copy_from_slice(data);
        self.has_bios = true;
        self.power_on();
        Ok(())
    }

    fn power_on(&mut self) {
        let rom = std::mem::take(&mut self.bus.rom);
        let bios = self.bus.bios.clone();
        // The save outlasts the power switch.
        let save = std::mem::replace(&mut self.bus.save, Save::new(save::Kind::None));
        // And the cable stays in.
        let serial = self.bus.serial;
        // So does a Wireless Adapter, which starts over as the machine does.
        let adapter = self.bus.adapter.as_ref().map(|a| bus::wireless::Adapter::new(a.seed));
        self.bus = Bus::new(rom);
        self.bus.adapter = adapter;
        (self.bus.serial.id, self.bus.serial.machines, self.bus.serial.changed) = (serial.id, serial.machines, true);
        self.bus.bios = bios;
        self.bus.save = save;
        self.cpu = Cpu::new();
        self.frames = 0;
        self.drawn_at = 0;
        self.multiboot = None;
        self.previous.clear();
        // With no cartridge there's only the startup: it waits for a game
        // to come down the link cable.
        if self.has_bios && (self.intro || self.bus.rom.is_empty()) {
            self.cpu.reset(&mut self.bus);
            return;
        }
        // With the handheld's BIOS and its startup skipped, the game
        // starts as that startup would have left it, and the BIOS's own
        // code answers its calls.
        for (at, word) in STAND_IN.into_iter().filter(|_| !self.has_bios) {
            self.bus.bios[at..at + 4].copy_from_slice(&word.to_le_bytes());
        }
        // `SWI 0x01`: [`bios::RESET_AT`].
        for (at, code) in [(WAIT_AT, &WAIT[..]), (HALT_AT, &HALT[..]), (BURN_AT, &BURN[..]), (bios::RESET_AT, &[0xEF01_0000, NOP, NOP][..])].into_iter().filter(|_| !self.has_bios) {
            for (i, word) in code.iter().enumerate() {
                let at = at as usize + i * 4;
                self.bus.bios[at..at + 4].copy_from_slice(&word.to_le_bytes());
            }
        }
        self.bus.skip_bios();
        self.cpu.set_cpsr(MODE_SVC);
        self.cpu.r[13] = 0x0300_7FE0;
        self.cpu.set_cpsr(MODE_IRQ);
        self.cpu.r[13] = 0x0300_7FA0;
        self.cpu.set_cpsr(MODE_SYS);
        self.cpu.r[13] = 0x0300_7F00;
        self.cpu.r[14] = 0x0800_0000;
        self.cpu.jump(&mut self.bus, 0x0800_0000);
        debug_assert_eq!(self.bus.now, 126 * 1232 + 841);
        // No cartridge: our BIOS waits for a game on the link cable.
        if self.bus.rom.is_empty() {
            self.multiboot = Some(multiboot::Multiboot::take(&mut self.bus));
        }
    }

    /// The picture as the settings have it: the screen's colors, and
    /// mixed with the one before.
    fn present(&mut self) {
        if !self.color_correction && !self.blending {
            return;
        }
        if self.color_correction && self.colors.is_empty() {
            self.colors = screen_colors();
        }
        let raw = &self.bus.ppu.frame.pixels;
        let blend = self.blending && self.previous.len() == raw.len();
        let mut now = Vec::with_capacity(if self.blending { raw.len() } else { 0 });
        for (i, (out, px)) in self.shown.pixels.as_chunks_mut::<4>().0.iter_mut().zip(raw.as_chunks::<4>().0).enumerate() {
            let rgb = if self.color_correction {
                self.colors[(px[0] as usize >> 3) | (px[1] as usize >> 3) << 5 | (px[2] as usize >> 3) << 10]
            } else {
                [px[0], px[1], px[2]]
            };
            for c in 0..3 {
                out[c] = if blend { ((rgb[c] as u16 + self.previous[i * 4 + c] as u16) / 2) as u8 } else { rgb[c] };
            }
            out[3] = 255;
            if self.blending {
                now.extend_from_slice(&[rgb[0], rgb[1], rgb[2], 255]);
            }
        }
        self.previous = now;
    }

    /// One instruction, one DMA, or the wait of a halted CPU.
    pub fn step(&mut self) {
        if let Some(mut sending) = self.multiboot {
            let done = sending.step(&mut self.bus);
            self.multiboot = Some(sending);
            self.multiboot_done(done);
        } else if self.bus.halted {
            if self.bus.dma_waiting() {
                self.bus.run_dma();
            } else if self.bus.wake() {
                self.bus.leave_halt();
            } else {
                self.bus.skip_to_event();
            }
        } else if !self.has_bios && self.cpu.r[15] == SWI_VECTOR + 8 && self.cpu.cpsr & 0x3F == MODE_SVC {
            self.bios_call();
        } else {
            self.cpu.irq = self.bus.irq_line();
            self.cpu.step(&mut self.bus);
        }
    }

    /// Our BIOS's Multiboot got somewhere: the call goes back to its game
    /// with whether the others have it, or the game taken starts.
    fn multiboot_done(&mut self, done: multiboot::Done) {
        let Some(state) = self.multiboot.filter(|_| done != multiboot::Done::Not) else { return };
        self.multiboot = None;
        match done {
            multiboot::Done::Sent(all) => {
                self.cpu.r[0] = !all as u32;
                self.bus.bios_latch = AFTER_CALL;
                self.cpu.set_cpsr(state.was);
                self.cpu.jump(&mut self.bus, state.after);
            }
            multiboot::Done::Taken(id) => {
                // How it came (3: the Multi-Player cable) and which
                // machine this is, where the game looks for them.
                self.bus.write8(multiboot::RAM + 0xC4, 3, Access::N);
                self.bus.write8(multiboot::RAM + 0xC5, id, Access::N);
                self.cpu.r[14] = multiboot::RAM;
                self.cpu.jump(&mut self.bus, multiboot::RAM + multiboot::ENTRY);
            }
            multiboot::Done::Not => {}
        }
    }

    /// With no BIOS file, a `SWI` has just been taken: answer it
    /// ([`bios`]) and go back to the game.
    fn bios_call(&mut self) {
        let (was, after) = (self.cpu.spsr(), self.cpu.r[14]);
        // The call's number is in the instruction itself.
        // The BIOS reads it as a byte, wherever the game is.
        let number = self.bus.read8(after.wrapping_sub(2), Access::N);
        // Multiboot takes a while, and the cable: it's ours to run.
        if number == 0x25 {
            self.multiboot = multiboot::Multiboot::send(&mut self.bus, self.cpu.r[0], self.cpu.r[1], was, after);
            if self.multiboot.is_some() {
                return;
            }
        }
        match bios::call(&mut self.cpu, &mut self.bus, number) {
            bios::Outcome::Jumped => {}
            // Still in supervisor mode, as the `SWI` left it.
            bios::Outcome::Wait => self.cpu.jump(&mut self.bus, WAIT_AT + WAIT_ENTRY * 4),
            bios::Outcome::Halt => self.cpu.jump(&mut self.bus, HALT_AT),
            // Long enough to count down: the rest of its time goes by in
            // the BIOS's code, where an interrupt can be taken.
            bios::Outcome::Takes(cycles) if cycles >= BURN_FIXED + 4 => {
                let spare = cycles - BURN_FIXED;
                self.bus.bios[BURN_WORD..BURN_WORD + 4].copy_from_slice(&(spare / 4).to_le_bytes());
                self.bus.stall(spare % 4);
                self.cpu.jump(&mut self.bus, BURN_AT);
            }
            outcome => {
                if let bios::Outcome::Takes(cycles) = outcome {
                    self.bus.stall(cycles.saturating_sub(CALL_FREE));
                }
                self.bus.bios_latch = AFTER_CALL;
                self.cpu.set_cpsr(was);
                self.cpu.jump(&mut self.bus, after);
            }
        }
    }

    /// Have the cartridge's clock tell this time (seconds since 1970, as
    /// local time) in place of the real one, or the real one again: for
    /// tests, which want the same game every run.
    pub fn set_time(&mut self, time: Option<i64>) {
        self.time = time;
        self.bus.hardware.time = time;
    }

    fn keys(input: &InputState) -> u16 {
        // In `KEYINPUT`'s order.
        [Button::East, Button::South, Button::Select, Button::Start, Button::Right, Button::Left, Button::Up, Button::Down, Button::R1, Button::L1]
            .into_iter()
            .enumerate()
            .fold(0, |keys, (bit, b)| keys | (input.is_pressed(b) as u16) << bit)
    }

    fn load(&mut self, r: &mut StateReader) -> Result<(), StateError> {
        let version = r.section(STATE_TAG)?;
        if version != STATE_VERSION {
            return Err(StateError::UnsupportedVersion { section: STATE_TAG, version });
        }
        self.cpu.load(r)?;
        self.frames = r.u64()?;
        let count = r.u32()?;
        if !self.has_bios {
            self.bus.bios[BURN_WORD..BURN_WORD + 4].copy_from_slice(&count.to_le_bytes());
        }
        self.previous.clear();
        self.bus.load(r)?;
        self.multiboot = if r.bool()? { Some(multiboot::Multiboot::load(r)?) } else { None };
        self.drawn_at = self.bus.now;
        Ok(())
    }
}

impl Gba {
    /// A frame starts: what the player holds, and what the cartridge's
    /// own hardware is given.
    pub(crate) fn begin_frame(&mut self, input: &InputState) {
        self.bus.set_keys(Self::keys(input));
        // A cartridge's sensors follow the right stick, or the left one
        // while the right is centered, as the Game Boy's do.
        let hardware = &mut self.bus.hardware;
        hardware.lean = if input.right_stick != (0.0, 0.0) { input.right_stick } else { input.left_stick };
        hardware.sun = self.sun;
        hardware.time = self.time;
        self.bus.frame_done = false;
        if self.frames == 0 {
            // The first picture starts wherever the startup left off.
            self.drawn_at = self.bus.now;
        }
    }

    /// The picture's last line is drawn: what happens between pictures.
    pub(crate) fn end_frame(&mut self) {
        self.bus.frame_done = false;
        self.frames += 1;
        // The first picture after the power comes on is a short one.
        let length = self.bus.now.saturating_sub(self.drawn_at).clamp(1, CYCLES_PER_FRAME);
        self.drawn_at = self.bus.now;
        self.rumble = self.bus.hardware.rumble(self.bus.now, length);
        // Frames end as the blank starts, when a cheat device writes.
        for cheat in &self.cheats {
            cheat.run(&mut CheatMemory(&mut self.bus));
        }
        self.present();
    }
}

impl System for Gba {
    fn info(&self) -> SystemInfo {
        INFO
    }

    fn uses_left_stick(&self) -> bool {
        self.bus.hardware.leans()
    }

    /// Runs until the picture's last line is drawn.
    fn run_frame(&mut self, input: &InputState) {
        self.begin_frame(input);
        while !self.bus.frame_done {
            self.step();
        }
        self.end_frame();
    }

    fn cheat_formats(&self) -> &'static [CheatFormat] {
        &[
            CheatFormat { name: "GameShark or Action Replay", example: "XXXXXXXX YYYYYYYY" },
            CheatFormat { name: "CodeBreaker", example: "XXXXXXXX YYYY" },
        ]
    }

    fn check_cheat(&self, code: &str) -> Result<(), String> {
        cheats::parse(&[code]).map(|_| ())
    }

    fn check_cheat_lines(&self, lines: &[&str]) -> Result<(), String> {
        cheats::parse(lines).map(|_| ())
    }

    fn set_cheats(&mut self, codes: &[String]) -> Result<(), String> {
        self.set_cheat_groups(&[codes.to_vec()])
    }

    fn set_cheat_groups(&mut self, groups: &[Vec<String>]) -> Result<(), String> {
        let cheats = groups.iter().map(|lines| cheats::parse(lines)).collect::<Result<Vec<_>, _>>()?;
        // The cartridge as it was, then as these cheats have it.
        let rom = &mut self.bus.rom;
        for (at, byte) in self.patched.drain(..).rev() {
            rom[at] = byte;
        }
        for patch in cheats.iter().flat_map(|c| &c.patches) {
            for i in 0..patch.width as usize {
                let at = (patch.address as usize & 0x1FF_FFFF) + i;
                if let Some(byte) = rom.get_mut(at) {
                    self.patched.push((at, *byte));
                    *byte = (patch.value >> (i * 8)) as u8;
                }
            }
        }
        self.cheats = cheats;
        Ok(())
    }

    fn framebuffer(&self) -> &Framebuffer {
        if self.color_correction || self.blending { &self.shown } else { &self.bus.ppu.frame }
    }

    fn settings(&self) -> &'static [SettingDef] {
        if self.bus.hardware.has & hardware::LIGHT != 0 { SETTINGS } else { &SETTINGS[..SETTINGS.len() - 1] }
    }

    fn rumble(&self) -> f32 {
        self.rumble
    }

    fn apply_setting(&mut self, key: &str, value: &str) -> Result<(), String> {
        let def = SETTINGS.iter().find(|d| d.key == key).ok_or_else(|| format!("no setting {key:?}"))?;
        def.validate(value)?;
        let on = value == "true";
        match key {
            "sunlight" => self.sun = value.parse().unwrap_or(0),
            "color_correction" => self.color_correction = on,
            "frame_blending" => {
                self.blending = on;
                self.previous.clear();
            }
            _ => {
                // Before anything has run, it's this start it means.
                if self.intro != on {
                    self.intro = on;
                    if self.frames == 0 && self.has_bios {
                        self.power_on();
                    }
                }
            }
        }
        // A paused game shows the change too.
        self.present();
        Ok(())
    }

    fn memory_regions(&self) -> Vec<MemoryRegion> {
        let region = |id, name, size, guest_base| MemoryRegion { id, name, size, guest_base, writable: true };
        let mut regions = vec![
            region("iwram", "Work RAM in the CPU (32 KiB)", 0x8000, 0x0300_0000),
            region("ewram", "Work RAM on the board (256 KiB)", 0x4_0000, 0x0200_0000),
            region("vram", "Video RAM", 0x1_8000, 0x0600_0000),
            region("oam", "Sprite attributes (OAM)", 0x400, 0x0700_0000),
            region("palette", "Palettes", 0x400, 0x0500_0000),
        ];
        if self.bus.save.kind != save::Kind::None {
            regions.push(region("cart_ram", "Cartridge save", self.bus.save.data().len(), 0x0E00_0000));
        }
        regions
    }

    fn read_memory(&self, region: &str, offset: usize, buf: &mut [u8]) -> bool {
        let bus = &self.bus;
        let src: &[u8] = match region {
            "iwram" => &bus.iwram[..],
            "ewram" => &bus.ewram[..],
            "vram" => &bus.ppu.vram[..],
            "oam" => &bus.ppu.oam[..],
            "palette" => &bus.ppu.palette[..],
            "cart_ram" if bus.save.kind != save::Kind::None => bus.save.data(),
            _ => return false,
        };
        match offset.checked_add(buf.len()).and_then(|end| src.get(offset..end)) {
            Some(bytes) => {
                buf.copy_from_slice(bytes);
                true
            }
            None => false,
        }
    }

    fn write_memory(&mut self, region: &str, offset: usize, data: &[u8]) -> bool {
        let bus = &mut self.bus;
        let dst: &mut [u8] = match region {
            "iwram" => &mut bus.iwram[..],
            "ewram" => &mut bus.ewram[..],
            "vram" => &mut bus.ppu.vram[..],
            "oam" => &mut bus.ppu.oam[..],
            "palette" => &mut bus.ppu.palette[..],
            "cart_ram" if bus.save.kind != save::Kind::None => bus.save.data_mut(),
            _ => return false,
        };
        match offset.checked_add(data.len()).and_then(|end| dst.get_mut(offset..end)) {
            Some(bytes) => {
                bytes.copy_from_slice(data);
                true
            }
            None => false,
        }
    }

    fn drain_audio(&mut self, out: &mut Vec<f32>) {
        self.bus.apu.run(self.bus.now);
        self.bus.apu.drain(out);
    }

    fn save_state(&self, w: &mut StateWriter) {
        w.section(STATE_TAG, STATE_VERSION);
        self.cpu.save(w);
        w.u64(self.frames);
        // The one word of our BIOS that changes: how long the call
        // being made has left, until its count down has read it.
        w.u32(if self.has_bios { 0 } else { u32::from_le_bytes(self.bus.bios[BURN_WORD..BURN_WORD + 4].try_into().unwrap()) });
        self.bus.save(w);
        w.bool(self.multiboot.is_some());
        if let Some(m) = &self.multiboot {
            m.save(w);
        }
    }

    fn load_state(&mut self, r: &mut StateReader) -> Result<(), StateError> {
        // A state that fails partway would leave the machine half loaded.
        let mut before = StateWriter::new();
        self.save_state(&mut before);
        let loaded = self.load(r);
        if loaded.is_err() {
            let before = before.into_bytes();
            self.load(&mut StateReader::new(&before)).expect("a state just saved loads");
        }
        loaded
    }

    fn reset(&mut self) {
        self.power_on();
    }

    fn bios_files(&self) -> &'static [BiosFile] {
        BIOS
    }

    fn load_bios(&mut self, _file_name: &str, data: &[u8]) -> Result<(), String> {
        self.set_bios(data)
    }

    fn diagnostics(&self) -> Vec<String> {
        let (cpu, bus) = (&self.cpu, &self.bus);
        vec![
            format!("save: {:?}", bus.save.kind),
            format!(
                "cpu: pc {:08X} ({}), mode {:02X}{}, lr {:08X}, sp {:08X}",
                cpu.r[15],
                if cpu.cpsr & 0x20 != 0 { "Thumb" } else { "ARM" },
                cpu.cpsr & 0x1F,
                if bus.halted { ", halted" } else { "" },
                cpu.r[14],
                cpu.r[13],
            ),
            format!("interrupts: IE {:04X}, IF {:04X}, IME {}", bus.ie, bus.irq_flags, bus.ime as u8),
            format!("picture: DISPCNT {:04X}, DISPSTAT {:04X}, line {}", bus.ppu.dispcnt, bus.ppu.dispstat, bus.ppu.vcount),
            format!("DMA control: {:04X} {:04X} {:04X} {:04X}", bus.dma_control(0), bus.dma_control(1), bus.dma_control(2), bus.dma_control(3)),
        ]
    }

    fn battery_save(&self) -> Option<Vec<u8>> {
        self.bus.save.file()
    }

    fn load_battery_save(&mut self, data: &[u8]) -> Result<(), String> {
        self.bus.save.load_file(data)
    }

    fn game_frames(&self) -> Option<u64> {
        Some(self.frames)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tessera_cpu::arm7tdmi::FLAG_T;

    /// A game that turns the screen on and counts up the backdrop's color.
    fn counting_rom() -> Vec<u8> {
        let code: [u32; 7] = [
            0xE3A0_2301, // MOV  R2, #0x04000000
            0xE3A0_3000, // MOV  R3, #0
            0xE1C2_30B0, // STRH R3, [R2]
            0xE3A0_0405, // MOV  R0, #0x05000000
            0xE281_1001, // ADD  R1, R1, #1
            0xE1C0_10B0, // STRH R1, [R0]
            0xEAFF_FFFC, // B    back to the ADD
        ];
        code.iter().flat_map(|w| w.to_le_bytes()).collect()
    }

    /// The counting game, as a cartridge with this code would have it.
    fn cartridge(code: &[u8; 4]) -> Gba {
        let mut rom = counting_rom();
        rom.resize(0x200, 0);
        rom[0xAC..0xB0].copy_from_slice(code);
        Gba::new(rom)
    }

    #[test]
    fn a_read_of_nothing_after_a_dma_gets_what_the_dma_moved() {
        const NOTHING: u32 = 0x1000_0000;
        let fetch = Access { seq: false, code: true };
        let mut gba = cartridge(b"AAAE");
        // Where nothing answers, a read gets the instruction fetched last.
        let code = gba.bus.read32(0x0800_0000, fetch);
        assert_eq!(gba.bus.read32(NOTHING, Access::N), code);
        // A DMA of two words, at once: its last is left on the bus.
        gba.bus.write32(0x0200_0000, 0x1111_2222, Access::N);
        gba.bus.write32(0x0200_0004, 0x3333_4444, Access::N);
        gba.bus.write32(0x0400_00D4, 0x0200_0000, Access::N);
        gba.bus.write32(0x0400_00D8, 0x0200_0100, Access::N);
        gba.bus.write16(0x0400_00DC, 2, Access::N);
        gba.bus.write16(0x0400_00DE, 0x8400, Access::N);
        while gba.bus.read16(0x0400_00DE, Access::N) & 0x8000 != 0 {}
        assert_eq!(gba.bus.read32(0x0200_0104, Access::N), 0x3333_4444, "moved");
        assert_eq!(gba.bus.read32(NOTHING, Access::N), 0x3333_4444);
        // Until the next instruction is fetched.
        let code = gba.bus.read32(0x0800_0004, fetch);
        assert_eq!(gba.bus.read32(NOTHING, Access::N), code);
    }

    #[test]
    fn a_cartridge_with_a_port_shows_it_where_the_game_reads() {
        const PORT: u32 = 0x0800_00C4;
        let mut gba = cartridge(b"V49E");
        gba.bus.write16(PORT + 2, 0xF, Access::N);
        gba.bus.write16(PORT, 0x8, Access::N);
        assert_eq!(gba.bus.read16(PORT, Access::N), 0, "not readable until asked");
        gba.bus.write16(PORT + 4, 1, Access::N);
        assert_eq!([0, 2, 4].map(|at| gba.bus.read16(PORT + at, Access::N)), [8, 0xF, 1]);
        // The motor's pin is high from here on: it runs the whole frame.
        gba.run_frame(&InputState::default());
        assert_eq!(gba.rumble(), 1.0);
        // A save state has the port, and a reset puts it away.
        let saved = state(&gba);
        gba.bus.write32(PORT, 0, Access::N);
        assert_eq!(gba.bus.read32(PORT, Access::N), 0x0000_0000);
        gba.run_frame(&InputState::default());
        assert!(gba.rumble() < 1.0);
        gba.load_state(&mut StateReader::new(&saved)).unwrap();
        assert_eq!(gba.bus.read32(PORT, Access::N), 0x000F_0008);
        gba.run_frame(&InputState::default());
        assert_eq!(gba.rumble(), 1.0);
        gba.reset();
        assert_eq!(gba.bus.read32(PORT, Access::N), 0);
        gba.run_frame(&InputState::default());
        assert_eq!(gba.rumble(), 0.0);

        // A cartridge with nothing keeps what it has there.
        let mut plain = cartridge(b"ZZZE");
        plain.bus.rom[0xC4] = 0x5A;
        plain.bus.write16(PORT + 4, 1, Access::N);
        plain.bus.write16(PORT, 0xF, Access::N);
        assert_eq!(plain.bus.read16(PORT, Access::N), 0x5A);
        assert_eq!(plain.rumble(), 0.0);
    }

    #[test]
    fn a_tilt_sensor_follows_a_stick_and_a_light_sensor_has_its_setting() {
        const SENSOR: u32 = 0x0E00_8000;
        let mut gba = cartridge(b"KYGE");
        let mut input = InputState::default();
        input.left_stick = (-1.0, 0.0);
        assert!(gba.uses_left_stick() && !cartridge(b"ZZZE").uses_left_stick());
        gba.run_frame(&input);
        gba.bus.write8(SENSOR, 0x55, Access::N);
        gba.bus.write8(SENSOR + 0x100, 0xAA, Access::N);
        let x = |gba: &mut Gba| gba.bus.read8(SENSOR + 0x200, Access::N) as u32 | (gba.bus.read8(SENSOR + 0x300, Access::N) as u32 & 0xF) << 8;
        assert_eq!(x(&mut gba), 0x3A0 + 234);
        // The right stick has it when it's off center.
        input.right_stick = (1.0, 0.0);
        gba.run_frame(&input);
        gba.bus.write8(SENSOR, 0x55, Access::N);
        gba.bus.write8(SENSOR + 0x100, 0xAA, Access::N);
        assert_eq!(x(&mut gba), 0x3A0 - 234);
        assert!(gba.settings().iter().all(|s| s.key != "sunlight"));

        let mut sunny = cartridge(b"U3IE");
        assert_eq!(sunny.settings().last().unwrap().key, "sunlight");
        sunny.apply_setting("sunlight", "10").unwrap();
        assert!(sunny.apply_setting("sunlight", "11").is_err());
        sunny.reset();
        sunny.run_frame(&InputState::default());
        assert_eq!(sunny.bus.hardware.sun, 10, "a setting outlasts a reset");
    }

    #[test]
    fn cheats_write_every_frame_and_patch_the_cartridge() {
        let mut gba = Gba::new(counting_rom());
        let ram = |gba: &Gba, at: usize| gba.bus.ewram[at];
        let before = gba.bus.rom.clone();
        // A CodeBreaker halfword, then a cheat of two lines: a plain
        // patch to the cartridge and an Action Replay fill.
        let groups = [vec!["82000100 03E7".to_string()], vec!["08000018:AABBCCDD".to_string(), "00200200 00000309".to_string()]];
        gba.set_cheat_groups(&groups).unwrap();
        assert_eq!(gba.bus.rom[0x18..0x1C], [0xDD, 0xCC, 0xBB, 0xAA]);
        gba.run_frame(&InputState::default());
        assert_eq!([ram(&gba, 0x100), ram(&gba, 0x101), ram(&gba, 0x200), ram(&gba, 0x203)], [0xE7, 0x03, 9, 9]);
        // They outlast a reset, and are written again each frame.
        gba.reset();
        gba.bus.ewram[0x100] = 0;
        gba.run_frame(&InputState::default());
        assert_eq!(ram(&gba, 0x100), 0xE7);
        assert_eq!(gba.bus.rom[0x18..0x1C], [0xDD, 0xCC, 0xBB, 0xAA]);
        // A bad cheat changes nothing; none puts the cartridge back.
        assert!(gba.set_cheat_groups(&[vec!["nonsense".to_string()]]).is_err());
        assert_eq!(gba.bus.rom[0x18], 0xDD);
        gba.set_cheat_groups(&[]).unwrap();
        assert_eq!(gba.bus.rom, before);
        gba.bus.ewram[0x100] = 0;
        gba.run_frame(&InputState::default());
        assert_eq!(ram(&gba, 0x100), 0);
        // One line by itself is checked the same way.
        assert!(gba.check_cheat("82000100 03E7").is_ok() && gba.check_cheat("8200010 03E7").is_err());
    }

    fn state(gba: &Gba) -> Vec<u8> {
        let mut w = StateWriter::new();
        gba.save_state(&mut w);
        w.into_bytes()
    }

    #[test]
    fn a_state_keeps_the_time_a_call_has_left() {
        let mut gba = Gba::new(counting_rom());
        gba.bus.bios[BURN_WORD..BURN_WORD + 4].copy_from_slice(&1234u32.to_le_bytes());
        let saved = state(&gba);
        // Another call since, with a time of its own.
        gba.bus.bios[BURN_WORD..BURN_WORD + 4].copy_from_slice(&7u32.to_le_bytes());
        gba.load_state(&mut StateReader::new(&saved)).unwrap();
        assert_eq!(gba.bus.bios[BURN_WORD..BURN_WORD + 4], 1234u32.to_le_bytes());
        assert_eq!(state(&gba), saved);
    }

    #[test]
    fn runs_a_game_without_the_bios() {
        let mut gba = Gba::new(counting_rom());
        gba.run_frame(&InputState::default());
        gba.run_frame(&InputState::default());
        let pixels = &gba.framebuffer().pixels;
        assert_eq!(pixels.len(), 240 * 160 * 4);
        // The backdrop changes many times a line.
        assert!(pixels.chunks(4).any(|p| p != &pixels[..4]));
        assert_eq!(gba.game_frames(), Some(2));
    }

    #[test]
    fn a_loaded_state_carries_on_the_same() {
        let mut gba = Gba::new(counting_rom());
        for _ in 0..3 {
            gba.run_frame(&InputState::default());
        }
        let saved = state(&gba);
        for _ in 0..2 {
            gba.run_frame(&InputState::default());
        }
        let first = state(&gba);
        gba.load_state(&mut StateReader::new(&saved)).unwrap();
        assert_eq!(state(&gba), saved);
        for _ in 0..2 {
            gba.run_frame(&InputState::default());
        }
        assert!(state(&gba) == first, "the same two frames, twice");
    }

    #[test]
    fn a_broken_state_changes_nothing() {
        let mut gba = Gba::new(counting_rom());
        gba.run_frame(&InputState::default());
        let before = state(&gba);
        assert!(gba.load_state(&mut StateReader::new(&before[..before.len() / 2])).is_err());
        assert!(state(&gba) == before);
    }

    #[test]
    fn a_timer_stopped_at_its_top_overflows_as_its_started() {
        const TIMER0: u32 = 0x0400_0100;
        let started = |stopped_at: u32| {
            let mut gba = Gba::new(counting_rom());
            let bus = &mut gba.bus;
            // Left stopped at a count: one that reloads to it sits there.
            bus.write32(TIMER0, 0x0080_0000 | stopped_at, Access::N);
            bus.idle();
            bus.write32(TIMER0, 0, Access::N);
            // The next timer counts its overflows.
            bus.write16(TIMER0 + 6, 0x84, Access::N);
            bus.write16(0x0400_0202, 0xFFFF, Access::N);
            // Started again from nothing, asking for an interrupt.
            bus.write32(TIMER0, 0x00C0_0000, Access::N);
            bus.idle();
            bus.write32(TIMER0, 0, Access::N);
            for _ in 0..4 {
                bus.idle();
            }
            (bus.read16(TIMER0 + 4, Access::N), bus.read16(0x0400_0202, Access::N) & 8)
        };
        assert_eq!(started(0xFFFF), (1, 8), "it counted once before it loaded");
        assert_eq!(started(0xFFF0), (0, 0));
    }

    #[test]
    fn the_bios_must_be_the_right_size() {
        let mut gba = Gba::new(counting_rom());
        assert!(gba.set_bios(&[0; 100]).is_err());
        assert!(gba.set_bios(&[0; BIOS_SIZE]).is_ok());
    }

    /// One BIOS call, made from work RAM with the registers given, on the
    /// handheld's BIOS or ours: how long it took, in cycles, and what it
    /// left in R0, R1 and R3.
    fn call_takes(bios: Option<&[u8]>, thumb: bool, number: u32, regs: [u32; 4], memory: &[(u32, u32)]) -> (u64, [u32; 5]) {
        call_from(0x0300_0000, bios, thumb, number, regs, memory)
    }

    /// The same, with the calling code where `code` says.
    fn call_from(code: u32, bios: Option<&[u8]>, thumb: bool, number: u32, regs: [u32; 4], memory: &[(u32, u32)]) -> (u64, [u32; 5]) {
        // Memory given in the cartridge's range is the cartridge.
        let mut rom = vec![0; 0x1000];
        for &(at, word) in memory.iter().filter(|m| m.0 >> 24 == 8) {
            rom[at as usize & 0xFFC..][..4].copy_from_slice(&word.to_le_bytes());
        }
        let mut gba = Gba::new(rom);
        // Both start as the startup leaves a game, at the same moment.
        gba.intro = false;
        if let Some(bios) = bios {
            gba.set_bios(bios).unwrap();
        }
        for (mode, stack) in [(MODE_SVC, 0x0300_7FE0), (MODE_IRQ, 0x0300_7FA0), (MODE_SYS, 0x0300_7F00)] {
            gba.cpu.set_cpsr(mode);
            gba.cpu.r[13] = stack;
        }
        for &(at, word) in memory.iter().filter(|m| m.0 >> 24 != 8) {
            gba.bus.write32(at, word, Access::N);
        }
        // The call, then a mark in R7 that it's over: a halt comes back
        // before its interrupt is taken.
        if thumb {
            gba.bus.write16(code, 0xDF00 | number as u16, Access::N);
            gba.bus.write16(code + 2, 0x2701, Access::N);
            gba.bus.write16(code + 4, 0xE7FE, Access::N);
            gba.cpu.set_cpsr(MODE_SYS | FLAG_T);
        } else {
            gba.bus.write32(code, 0xEF00_0000 | number << 16, Access::N);
            gba.bus.write32(code + 4, 0xE3A0_7001, Access::N);
            gba.bus.write32(code + 8, 0xEAFF_FFFE, Access::N);
        }
        gba.cpu.r[7] = 0;
        gba.cpu.r[..4].copy_from_slice(&regs);
        gba.cpu.jump(&mut gba.bus, code);
        let from = gba.bus.now;
        // When it first went to sleep, if it did.
        let mut slept = 0;
        // The BIOS uses R7 for its own ends on the way: the mark counts
        // once the game's code is running again.
        let back = |gba: &Gba| gba.cpu.r[7] == 1 && gba.cpu.cpsr & 0x1F == MODE_SYS && (code..code + 0x20).contains(&gba.cpu.r[15]);
        for _ in 0..4_000_000 {
            if back(&gba) {
                break;
            }
            gba.step();
            if gba.bus.halted && slept == 0 {
                slept = (gba.bus.now - from) as u32;
            }
        }
        // One that never comes back says so, in place of a time.
        if !back(&gba) {
            return (u64::MAX, [0; 5]);
        }
        // And a sum of the memory a call might have written.
        let sum = [&gba.bus.ewram[0x1000..0x1200], &gba.bus.iwram[0x1000..0x1200]].iter().flat_map(|m| m.iter()).fold(0u32, |sum, &b| sum.wrapping_mul(31).wrapping_add(b as u32));
        (gba.bus.now - from, [gba.cpu.r[0], gba.cpu.r[1], gba.cpu.r[3], sum, slept])
    }

    /// Our BIOS against the handheld's, call by call. Needs the handheld's
    /// BIOS, in the file `TESSERA_GBA_BIOS` names: without it, nothing.
    #[test]
    fn our_bios_answers_as_the_handhelds_does() {
        let Some(bios) = std::env::var_os("TESSERA_GBA_BIOS").and_then(|p| std::fs::read(p).ok()) else { return };
        const A: u32 = 0x0200_0000;
        const B: u32 = 0x0200_1000;
        let filled: Vec<(u32, u32)> = (0..64).map(|i| (A + i * 4, 0x0101_0101u32.wrapping_mul(i + 1))).collect();
        // A call's number, R0 to R3, and words of memory to set first.
        type Case<'a> = (u32, [u32; 4], &'a [(u32, u32)]);
        let mut cases: Vec<Case> = Vec::new();
        for (n, d) in [(0i32, 1i32), (1, 1), (7, 2), (-7, 2), (7, -2), (100, 3), (0x7FFF_FFFF, 1), (0x7FFF_FFFF, 0x7FFF_FFFF), (1, 100), (123_456_789, 1000), (-123_456_789, 1000), (i32::MIN, 3), (0x10000, 0x100), (5, 5)] {
            cases.push((0x06, [n as u32, d as u32, 0, 0], &[]));
            cases.push((0x07, [d as u32, n as u32, 0, 0], &[]));
        }
        for n in [0u32, 1, 2, 3, 4, 15, 16, 99, 100, 0xFFFF, 0x1_0000, 0x12_3456, 0x7FFF_FFFF, 0xFFFF_FFFF] {
            cases.push((0x08, [n, 0, 0, 0], &[]));
        }
        for t in [0i32, 1, 0x100, 0x1000, 0x2000, 0x3FFF, 0x4000, -0x4000, -0x1234, 0x7FFF, 0x8000, 0xFFFF, 0x1_0000] {
            cases.push((0x09, [t as u32, 0, 0, 0], &[]));
        }
        for (x, y) in [(0i32, 0i32), (100, 0), (0, 100), (-100, 0), (0, -100), (100, 100), (-100, 100), (-100, -100), (100, -100), (300, 100), (100, 300), (-300, 100), (-100, 300), (-300, -100), (-100, -300), (300, -100), (100, -300), (0x4000, 0x1234), (-0x7FFF, 1)] {
            cases.push((0x0A, [x as u32, y as u32, 0, 0], &[]));
        }
        for count in [0u32, 1, 2, 7, 8, 9, 32] {
            for flags in [0u32, 1 << 24, 1 << 26, 1 << 24 | 1 << 26] {
                cases.push((0x0B, [A, B, count | flags, 0], &filled));
            }
            for flags in [0u32, 1 << 24] {
                cases.push((0x0C, [A, B, count | flags, 0], &filled));
            }
        }
        cases.push((0x0B, [A, B, 0x200 | 1 << 26, 0], &filled));
        cases.push((0x0B, [A + 1, B + 1, 4, 0], &filled));
        cases.push((0x0B, [A + 2, B + 3, 4 | 1 << 26, 0], &filled));
        cases.push((0x0C, [A + 2, B + 1, 8, 0], &filled));
        // From and to other memory: the cartridge, work RAM, the BIOS.
        const ROM: u32 = 0x0800_0000;
        const IWRAM: u32 = 0x0300_1000;
        for how in [3u32, 3 | 1 << 24, 3 | 1 << 26, 3 | 1 << 24 | 1 << 26, 0] {
            for (from, to) in [(ROM, B), (ROM + 0x10, IWRAM), (A, IWRAM), (IWRAM, B), (0, B), (0x3FF0, B), (A + 1, IWRAM + 1)] {
                cases.push((0x0B, [from, to, how, 0], &filled));
                cases.push((0x0C, [from, to, how & !(1 << 26) | 8, 0], &filled));
            }
        }
        cases.push((0x0D, [0; 4], &[]));
        // The waits, with a timer's interrupt 512 cycles off and a handler
        // that notes it as the BIOS wants it noted.
        let handler = |timer: u32| {
            vec![
                (0x0300_0100, 0xE280_3C02), // ADD R3, R0, #0x200
                (0x0300_0104, 0xE1D3_10B2), // LDRH R1, [R3, #2]
                (0x0300_0108, 0xE1C3_10B2), // STRH R1, [R3, #2]
                (0x0300_010C, 0xE150_20B8), // LDRH R2, [R0, #-8]
                (0x0300_0110, 0xE182_2001), // ORR R2, R2, R1
                (0x0300_0114, 0xE140_20B8), // STRH R2, [R0, #-8]
                (0x0300_0118, 0xE12F_FF1E), // BX LR
                (0x0300_7FFC, 0x0300_0100),
                (0x0400_0200, 0x0008),
                (0x0400_0208, 1),
                (0x0400_0100, timer),
            ]
        };
        let soon = handler(0x00C0_FE00);
        let mut already = handler(0);
        already.push((0x0300_7FF8, 8));
        let mut noted = soon.clone();
        noted.push((0x0300_7FF8, 8));
        let mut frame = handler(0);
        frame.extend([(0x0400_0200, 0x0001), (0x0400_0004, 0x0008)]);
        cases.push((0x02, [0; 4], &soon));
        cases.push((0x04, [1, 8, 0, 0], &soon));
        cases.push((0x04, [0, 8, 0, 0], &soon));
        cases.push((0x04, [0, 8, 0, 0], &already));
        cases.push((0x04, [1, 8, 0, 0], &noted));
        cases.push((0x04, [0, 8, 0, 0], &noted));
        cases.push((0x05, [0; 4], &frame));
        cases.push((0x04, [1, 1, 0, 0], &frame));
        let show = std::env::var_os("TESSERA_GBA_BIOS_SHOW").is_some();
        let mut wrong = Vec::new();
        for (number, regs, memory) in cases {
            for thumb in [false, true] {
                let real = call_takes(Some(&bios), thumb, number, regs, memory);
                let ours = call_takes(None, thumb, number, regs, memory);
                // R1 and R3 are only said to be something for some calls.
                let same = real.0 == ours.0 && real.1 == ours.1;
                if show || !same {
                    let line = format!("{number:02X} {} {regs:08X?}: handheld {} {:08X?}, ours {} {:08X?}", if thumb { "T" } else { "A" }, real.0, real.1, ours.0, ours.1);
                    if show {
                        println!("{}{line}", if same { "  " } else { "! " });
                    }
                    if !same {
                        wrong.push(line);
                    }
                }
            }
        }
        assert!(wrong.is_empty(), "{} differ:\n{}", wrong.len(), wrong.join("\n"));
    }
    /// Words of memory from bytes, at an address.
    fn words(at: u32, bytes: &[u8]) -> Vec<(u32, u32)> {
        bytes.chunks(4).enumerate().map(|(i, c)| { let mut w = [0u8; 4]; w[..c.len()].copy_from_slice(c); (at + i as u32 * 4, u32::from_le_bytes(w)) }).collect()
    }

    /// Made-up calls of the kinds that unpack and turn, for the test
    /// below: a number, R0 to R3, memory, and a name.
    type MadeUp = (String, u32, [u32; 4], Vec<(u32, u32)>);

    fn made_up_calls() -> Vec<MadeUp> {
        let mut seed = 0x1234_5678u32;
        let mut rnd = move |n: u32| {
            seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            (seed >> 8) % n
        };
        let mut cases = Vec::new();
        for round in 0..60 {
            let src = [0x0200_0000, 0x0300_0800, 0x0800_0400][round % 3];
            let dst = if round % 2 == 1 { 0x0300_1000 } else { 0x0200_1000 };
            // LZ77: bytes, and runs that reach back as far as there is.
            let len = rnd(48);
            let mut d = (0x10 | len << 8).to_le_bytes().to_vec();
            let mut made = 0;
            while made < len {
                let flags = rnd(256) as u8;
                d.push(flags);
                for bit in (0..8).rev() {
                    if made >= len {
                        break;
                    }
                    if flags >> bit & 1 == 0 || made == 0 {
                        d.push(rnd(256) as u8);
                        made += 1;
                        if flags >> bit & 1 != 0 {
                            // A run with nothing behind it: reach one back anyway.
                            d.pop();
                            d.extend_from_slice(&[0x00, 0x00]);
                            made += 2;
                        }
                    } else {
                        let (count, back) = (rnd(6), rnd(made.min(8)));
                        d.extend_from_slice(&[(count << 4) as u8 | (back >> 8) as u8, back as u8]);
                        made += count + 3;
                    }
                }
            }
            for number in [0x11, 0x12] {
                cases.push((format!("LZ77 {round}"), number, [src, dst, 0, 0], words(src, &d)));
            }
            // Runs.
            let len = rnd(40);
            let mut d = (0x30 | len << 8).to_le_bytes().to_vec();
            let mut made = 0;
            while made < len {
                let n = rnd(5);
                if rnd(2) == 0 {
                    d.extend_from_slice(&[0x80 | n as u8, rnd(256) as u8]);
                    made += n + 3;
                } else {
                    d.push(n as u8);
                    d.extend((0..=n).map(|_| rnd(256) as u8));
                    made += n + 1;
                }
            }
            for number in [0x14, 0x15] {
                cases.push((format!("runs {round}"), number, [src, dst, 0, 0], words(src, &d)));
            }
            // Differences.
            let len = rnd(40);
            for (number, unit) in [(0x16, 1), (0x17, 1), (0x18, 2)] {
                let mut d = (0x80 | unit | len << 8).to_le_bytes().to_vec();
                d.extend((0..len + 2).map(|_| rnd(256) as u8));
                cases.push((format!("differences {round}"), number, [src, dst, 0, 0], words(src, &d)));
            }
            // Huffman: two trees, one a level deep and one two, in 8 bits and 4.
            let len = rnd(40);
            let tree: &[u8] = if round % 2 == 0 { &[1, 0xC0, 0x41, 0x42] } else { &[3, 0x00, 0xC0, 0xC1, 0x11, 0x22, 0x33, 0x44] };
            let mut d = (0x20 | if round % 4 < 2 { 8 } else { 4 } | len << 8).to_le_bytes().to_vec();
            d.extend_from_slice(tree);
            for _ in 0..24 {
                d.extend_from_slice(&(rnd(0x1_0000) << 16 | rnd(0x1_0000)).to_le_bytes());
            }
            cases.push((format!("Huffman {round}"), 0x13, [src, dst, 0, 0], words(src, &d)));
            // BitUnPack, with widths the BIOS isn't meant to be given too.
            let (len, from, to) = (rnd(10), [1, 2, 4, 8, 3][rnd(5) as usize], [1, 2, 4, 8, 16, 32, 5][rnd(7) as usize]);
            let mut m = words(src, &(0..12).map(|_| rnd(256) as u8).collect::<Vec<_>>());
            let info = [0x0300_0900, 0x0200_0100, 0x0800_0500, 0x0200_0100][round % 4];
            m.push((info, len | from << 16 | to << 24));
            m.push((info + 4, rnd(4) << 30 | rnd(16)));
            cases.push((format!("BitUnPack {round} {len} of {from} to {to} info {:02X}", info >> 24), 0x10, [src, dst, info, 0], m));
            // The two affine sets.
            let count = rnd(4);
            let mut bg = Vec::new();
            let mut obj = Vec::new();
            for _ in 0..count {
                let small = |r: u32| if r.is_multiple_of(3) { r % 512 } else { r } as u16;
                let (x, y, sx, sy, angle) = (small(rnd(0x1_0000)), small(rnd(0x1_0000)), small(rnd(0x1_0000)), small(rnd(0x1_0000)), rnd(0x1_0000) as u16);
                bg.extend_from_slice(&(rnd(0x1_0000) << 12).to_le_bytes());
                bg.extend_from_slice(&(rnd(0x1_0000) << 4).to_le_bytes());
                for v in [x, y, sx, sy, angle, 0] {
                    bg.extend_from_slice(&v.to_le_bytes());
                }
                for v in [sx, sy, angle, 0] {
                    obj.extend_from_slice(&v.to_le_bytes());
                }
            }
            cases.push((format!("BgAffineSet {round}"), 0x0E, [src, dst, count, 0], words(src, &bg)));
            cases.push((format!("ObjAffineSet {round}"), 0x0F, [src, dst, count, [2, 8][round % 2]], words(src, &obj)));
        }
        // Resets that leave the calling code alone.
        for what in [0u32, 0x04, 0x08, 0x10, 0x20, 0x40, 0x80, 0x84, 0xA0, 0xC0, 0x0C, 0x90, 0xFC] {
            cases.push(("RegisterRamReset".to_string(), 0x01, [what, 0, 0, 0], vec![]));
        }
        cases
    }

    /// The calls that unpack, turn and clear, against the handheld's BIOS:
    /// what they write, the registers they leave and the cycles they
    /// take, from and to work RAM and the cartridge. Needs the BIOS file,
    /// as the test above.
    #[test]
    fn our_bios_unpacks_as_the_handhelds_does() {
        let Some(bios) = std::env::var_os("TESSERA_GBA_BIOS").and_then(|p| std::fs::read(p).ok()) else { return };
        let mut wrong = Vec::new();
        let mut check = |name: &str, code: u32, thumb: bool, number: u32, regs: [u32; 4], memory: &[(u32, u32)]| {
            let real = call_from(code, Some(&bios), thumb, number, regs, memory);
            let ours = call_from(code, None, thumb, number, regs, memory);
            if real != ours {
                wrong.push(format!("{number:02X} {name} {regs:08X?}: handheld {} {:08X?}, ours {} {:08X?}", real.0, real.1, ours.0, ours.1));
            }
        };
        for (name, number, regs, memory) in made_up_calls() {
            for thumb in [false, true] {
                check(&name, 0x0300_0000, thumb, number, regs, &memory);
            }
        }
        // Clearing a work RAM, called from the other one.
        for what in [0x01, 0x81, 0xFD] {
            check("RegisterRamReset", 0x0300_0000, false, 0x01, [what, 0, 0, 0], &[]);
        }
        for what in [0x02, 0x82, 0xFE] {
            check("RegisterRamReset", 0x0203_0000, false, 0x01, [what, 0, 0, 0], &[]);
        }
        // Asked to unpack from where there's nothing to read.
        for number in [0x10, 0x11, 0x12, 0x13, 0x14, 0x15, 0x16, 0x17, 0x18] {
            for from in [0xFFFF_FFFF, 0x0000_1000, 0x01FF_FFFC, 0x1000_0000] {
                // These the handheld's BIOS takes for memory, and is a
                // long time coming back from.
                if from == 0x01FF_FFFC && !matches!(number, 0x10 | 0x13) || from == 0xFFFF_FFFF && number == 0x13 {
                    continue;
                }
                check("from nowhere", 0x0300_0000, false, number, [from, 0x0200_1000, 0x0200_0100, 0], &[(0x0200_0100, 0x0401_0004)]);
            }
        }
        assert!(wrong.is_empty(), "{} differ:\n{}", wrong.len(), wrong[..wrong.len().min(12)].join("\n"));
    }
}
