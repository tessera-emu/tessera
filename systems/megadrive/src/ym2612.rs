//! The FM sound chip: Yamaha's YM2612, and the YM3438 that replaced it.
//!
//! This is a port to Rust of Nuked-OPN2 by Nuke.YKT (Alexey Khokholov),
//! version 1.0.12, from <https://github.com/nukeykt/Nuked-OPN2> at commit
//! 335747d78cb0abbc3b55b004e62dad9763140115 (`ym3438.c` and `ym3438.h`).
//! Nuked-OPN2 was written from photographs of the YM3438's silicon, and it
//! steps the chip one of its own cycles at a time, so everything a game
//! can see or hear comes out when the chip would give it.
//!
//! The port keeps the original's functions and names, so the two can be
//! read side by side. It was checked against the C: both were given the
//! same register writes, and every step's two outputs and every read were
//! the same. The differences are these. The C's global `chip_type` is a
//! field here ([`Model`]). Two fields the C never reads (`pin_irq` and
//! `eg_csm_mode`) are gone. Where the C leans on its integer types to cut a
//! value down, the cut is written out.
//!
//! It also does less work than the C for the same result. A step leaves
//! out what would only put a value where it already is: a register write
//! that has settled, a phase increment whose frequency has not changed, an
//! envelope that is not moving. [`Ym2612::clock_sample`] runs a whole
//! sample of 24 steps and, when nothing is being written, also leaves
//! until the sample's end what only a later step would read. After every
//! step, and after every whole sample, each field the C has holds what the
//! C's would. This too was checked: against the C as above, and against
//! the port as it was before, whose saved state had to be the same.
//!
//! Nuked-OPN2 is under the GNU Lesser General Public License, version 2.1
//! or later, and so is this port of it. The original's notice follows.
//!
//! ```text
//! Copyright (C) 2017-2022 Alexey Khokholov (Nuke.YKT)
//!
//! This file is part of Nuked OPN2.
//!
//! This library is free software; you can redistribute it and/or
//! modify it under the terms of the GNU Lesser General Public
//! License as published by the Free Software Foundation; either
//! version 2.1 of the License, or (at your option) any later version.
//!
//! This library is distributed in the hope that it will be useful,
//! but WITHOUT ANY WARRANTY; without even the implied warranty of
//! MERCHANTABILITY or FITNESS FOR A PARTICULAR PURPOSE.  See the GNU
//! Lesser General Public License for more details.
//!
//! You should have received a copy of the GNU Lesser General Public
//! License along with this library; if not, write to the Free Software
//! Foundation, Inc., 51 Franklin Street, Fifth Floor, Boston, MA 02110-1301 USA
//!
//!  Nuked OPN2(Yamaha YM3438) emulator.
//!  Thanks:
//!      Silicon Pr0n:
//!          Yamaha YM3438 decap and die shot(digshadow).
//!      OPLx decapsulated(Matthew Gambrell, Olli Niemitalo):
//!          OPL2 ROMs.
//!
//! version: 1.0.12
//! ```

use tessera_core::{StateError, StateReader, StateWriter};

/// The C's `ym3438_mode_ym2612`: the YM2612's output stage.
const MODE_YM2612: u32 = 0x01;
/// The C's `ym3438_mode_readmode`: the status can be read on any port.
const MODE_READMODE: u32 = 0x02;

/// Which chip: the discrete YM2612 of the first consoles (with its DAC's
/// "ladder" distortion), or the YM3438 inside later ones.
///
/// `Ym2612` sets the C's `ym3438_mode_ym2612` flag alone: the YM2612's
/// output stage, a status that reads back only on port 0, and a status
/// that fades to 0 after 300,000 steps without a read of it. `Ym3438` sets
/// `ym3438_mode_readmode` alone: the YM3438's output stage, a status that
/// reads back on all four ports, and a fade after 40,000,000 steps.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Model {
    #[default]
    Ym2612,
    Ym3438,
}

impl Model {
    /// The C's `chip_type` for this chip.
    const fn flags(self) -> u32 {
        match self {
            Model::Ym2612 => MODE_YM2612,
            Model::Ym3438 => MODE_READMODE,
        }
    }
}

/// The C's `SIGN_EXTEND`: `value` as a number whose sign is bit `bit`.
#[inline(always)]
const fn sign_extend(bit: u32, value: u32) -> u32 {
    (value & ((1 << bit) - 1)).wrapping_sub(value & (1 << bit))
}

const EG_NUM_ATTACK: u8 = 0;
const EG_NUM_DECAY: u8 = 1;
const EG_NUM_SUSTAIN: u8 = 2;
const EG_NUM_RELEASE: u8 = 3;

/// How many steps after a register write nothing is skipped. The write
/// is taken on the next step, an operator's register when its turn comes
/// (12 steps at most), and what a step keeps of it for the next two steps
/// is right two steps after that: 15 steps, and 18 to be safe.
const SETTLE: u8 = 18;
/// A bit for each of the 24 slots.
const ALL_SLOTS: u32 = 0x00ff_ffff;

/// The log-sine table.
const LOGSINROM: [u16; 256] = [
    0x859, 0x6c3, 0x607, 0x58b, 0x52e, 0x4e4, 0x4a6, 0x471, 0x443, 0x41a, 0x3f5, 0x3d3, 0x3b5, 0x398, 0x37e, 0x365,
    0x34e, 0x339, 0x324, 0x311, 0x2ff, 0x2ed, 0x2dc, 0x2cd, 0x2bd, 0x2af, 0x2a0, 0x293, 0x286, 0x279, 0x26d, 0x261,
    0x256, 0x24b, 0x240, 0x236, 0x22c, 0x222, 0x218, 0x20f, 0x206, 0x1fd, 0x1f5, 0x1ec, 0x1e4, 0x1dc, 0x1d4, 0x1cd,
    0x1c5, 0x1be, 0x1b7, 0x1b0, 0x1a9, 0x1a2, 0x19b, 0x195, 0x18f, 0x188, 0x182, 0x17c, 0x177, 0x171, 0x16b, 0x166,
    0x160, 0x15b, 0x155, 0x150, 0x14b, 0x146, 0x141, 0x13c, 0x137, 0x133, 0x12e, 0x129, 0x125, 0x121, 0x11c, 0x118,
    0x114, 0x10f, 0x10b, 0x107, 0x103, 0x0ff, 0x0fb, 0x0f8, 0x0f4, 0x0f0, 0x0ec, 0x0e9, 0x0e5, 0x0e2, 0x0de, 0x0db,
    0x0d7, 0x0d4, 0x0d1, 0x0cd, 0x0ca, 0x0c7, 0x0c4, 0x0c1, 0x0be, 0x0bb, 0x0b8, 0x0b5, 0x0b2, 0x0af, 0x0ac, 0x0a9,
    0x0a7, 0x0a4, 0x0a1, 0x09f, 0x09c, 0x099, 0x097, 0x094, 0x092, 0x08f, 0x08d, 0x08a, 0x088, 0x086, 0x083, 0x081,
    0x07f, 0x07d, 0x07a, 0x078, 0x076, 0x074, 0x072, 0x070, 0x06e, 0x06c, 0x06a, 0x068, 0x066, 0x064, 0x062, 0x060,
    0x05e, 0x05c, 0x05b, 0x059, 0x057, 0x055, 0x053, 0x052, 0x050, 0x04e, 0x04d, 0x04b, 0x04a, 0x048, 0x046, 0x045,
    0x043, 0x042, 0x040, 0x03f, 0x03e, 0x03c, 0x03b, 0x039, 0x038, 0x037, 0x035, 0x034, 0x033, 0x031, 0x030, 0x02f,
    0x02e, 0x02d, 0x02b, 0x02a, 0x029, 0x028, 0x027, 0x026, 0x025, 0x024, 0x023, 0x022, 0x021, 0x020, 0x01f, 0x01e,
    0x01d, 0x01c, 0x01b, 0x01a, 0x019, 0x018, 0x017, 0x017, 0x016, 0x015, 0x014, 0x014, 0x013, 0x012, 0x011, 0x011,
    0x010, 0x00f, 0x00f, 0x00e, 0x00d, 0x00d, 0x00c, 0x00c, 0x00b, 0x00a, 0x00a, 0x009, 0x009, 0x008, 0x008, 0x007,
    0x007, 0x007, 0x006, 0x006, 0x005, 0x005, 0x005, 0x004, 0x004, 0x004, 0x003, 0x003, 0x003, 0x002, 0x002, 0x002,
    0x002, 0x001, 0x001, 0x001, 0x001, 0x001, 0x001, 0x001, 0x000, 0x000, 0x000, 0x000, 0x000, 0x000, 0x000, 0x000,
];

/// The exponent table.
const EXPROM: [u16; 256] = [
    0x000, 0x003, 0x006, 0x008, 0x00b, 0x00e, 0x011, 0x014, 0x016, 0x019, 0x01c, 0x01f, 0x022, 0x025, 0x028, 0x02a,
    0x02d, 0x030, 0x033, 0x036, 0x039, 0x03c, 0x03f, 0x042, 0x045, 0x048, 0x04b, 0x04e, 0x051, 0x054, 0x057, 0x05a,
    0x05d, 0x060, 0x063, 0x066, 0x069, 0x06c, 0x06f, 0x072, 0x075, 0x078, 0x07b, 0x07e, 0x082, 0x085, 0x088, 0x08b,
    0x08e, 0x091, 0x094, 0x098, 0x09b, 0x09e, 0x0a1, 0x0a4, 0x0a8, 0x0ab, 0x0ae, 0x0b1, 0x0b5, 0x0b8, 0x0bb, 0x0be,
    0x0c2, 0x0c5, 0x0c8, 0x0cc, 0x0cf, 0x0d2, 0x0d6, 0x0d9, 0x0dc, 0x0e0, 0x0e3, 0x0e7, 0x0ea, 0x0ed, 0x0f1, 0x0f4,
    0x0f8, 0x0fb, 0x0ff, 0x102, 0x106, 0x109, 0x10c, 0x110, 0x114, 0x117, 0x11b, 0x11e, 0x122, 0x125, 0x129, 0x12c,
    0x130, 0x134, 0x137, 0x13b, 0x13e, 0x142, 0x146, 0x149, 0x14d, 0x151, 0x154, 0x158, 0x15c, 0x160, 0x163, 0x167,
    0x16b, 0x16f, 0x172, 0x176, 0x17a, 0x17e, 0x181, 0x185, 0x189, 0x18d, 0x191, 0x195, 0x199, 0x19c, 0x1a0, 0x1a4,
    0x1a8, 0x1ac, 0x1b0, 0x1b4, 0x1b8, 0x1bc, 0x1c0, 0x1c4, 0x1c8, 0x1cc, 0x1d0, 0x1d4, 0x1d8, 0x1dc, 0x1e0, 0x1e4,
    0x1e8, 0x1ec, 0x1f0, 0x1f5, 0x1f9, 0x1fd, 0x201, 0x205, 0x209, 0x20e, 0x212, 0x216, 0x21a, 0x21e, 0x223, 0x227,
    0x22b, 0x230, 0x234, 0x238, 0x23c, 0x241, 0x245, 0x249, 0x24e, 0x252, 0x257, 0x25b, 0x25f, 0x264, 0x268, 0x26d,
    0x271, 0x276, 0x27a, 0x27f, 0x283, 0x288, 0x28c, 0x291, 0x295, 0x29a, 0x29e, 0x2a3, 0x2a8, 0x2ac, 0x2b1, 0x2b5,
    0x2ba, 0x2bf, 0x2c4, 0x2c8, 0x2cd, 0x2d2, 0x2d6, 0x2db, 0x2e0, 0x2e5, 0x2e9, 0x2ee, 0x2f3, 0x2f8, 0x2fd, 0x302,
    0x306, 0x30b, 0x310, 0x315, 0x31a, 0x31f, 0x324, 0x329, 0x32e, 0x333, 0x338, 0x33d, 0x342, 0x347, 0x34c, 0x351,
    0x356, 0x35b, 0x360, 0x365, 0x36a, 0x370, 0x375, 0x37a, 0x37f, 0x384, 0x38a, 0x38f, 0x394, 0x399, 0x39f, 0x3a4,
    0x3a9, 0x3ae, 0x3b4, 0x3b9, 0x3bf, 0x3c4, 0x3c9, 0x3cf, 0x3d4, 0x3da, 0x3df, 0x3e4, 0x3ea, 0x3ef, 0x3f5, 0x3fa,
];

/// The log-sine table over half a turn: the C's `logsinrom[quarter]`, by the
/// low nine bits of the phase.
const LOGSIN_HALF: [u16; 512] = {
    let mut table = [0; 512];
    let mut phase = 0;
    while phase < 512 {
        table[phase] = LOGSINROM[if phase & 0x100 != 0 { (phase ^ 0xff) & 0xff } else { phase & 0xff }];
        phase += 1;
    }
    table
};

/// The exponent table as the operator uses it: the C's
/// `(exprom[(level & 0xff) ^ 0xff] | 0x400) << 2`, by `level & 0xff`.
const EXP_OUT: [u16; 256] = {
    let mut table = [0; 256];
    let mut level = 0;
    while level < 256 {
        table[level] = (EXPROM[level ^ 0xff] | 0x400) << 2;
        level += 1;
    }
    table
};

/// The note table.
static FN_NOTE: [u8; 16] = [0, 0, 0, 0, 0, 0, 0, 1, 2, 3, 3, 3, 3, 3, 3, 3];

// Envelope generator.
static EG_STEPHI: [[u8; 4]; 4] = [[0, 0, 0, 0], [1, 0, 0, 0], [1, 0, 1, 0], [1, 1, 1, 0]];
static EG_AM_SHIFT: [u8; 4] = [7, 3, 1, 0];

// Phase generator.
static PG_DETUNE: [u32; 8] = [16, 17, 19, 20, 22, 24, 27, 29];

static PG_LFO_SH1: [[u8; 8]; 8] = [
    [7, 7, 7, 7, 7, 7, 7, 7],
    [7, 7, 7, 7, 7, 7, 7, 7],
    [7, 7, 7, 7, 7, 7, 1, 1],
    [7, 7, 7, 7, 1, 1, 1, 1],
    [7, 7, 7, 1, 1, 1, 1, 0],
    [7, 7, 1, 1, 0, 0, 0, 0],
    [7, 7, 1, 1, 0, 0, 0, 0],
    [7, 7, 1, 1, 0, 0, 0, 0],
];

static PG_LFO_SH2: [[u8; 8]; 8] = [
    [7, 7, 7, 7, 7, 7, 7, 7],
    [7, 7, 7, 7, 2, 2, 2, 2],
    [7, 7, 7, 2, 2, 2, 7, 7],
    [7, 7, 2, 2, 7, 7, 2, 2],
    [7, 7, 2, 7, 7, 7, 2, 7],
    [7, 7, 7, 2, 7, 7, 2, 1],
    [7, 7, 7, 2, 7, 7, 2, 1],
    [7, 7, 7, 2, 7, 7, 2, 1],
];

// Address decoder.
static OP_OFFSET: [u16; 12] = [
    0x000, // Ch1 OP1/OP2
    0x001, // Ch2 OP1/OP2
    0x002, // Ch3 OP1/OP2
    0x100, // Ch4 OP1/OP2
    0x101, // Ch5 OP1/OP2
    0x102, // Ch6 OP1/OP2
    0x004, // Ch1 OP3/OP4
    0x005, // Ch2 OP3/OP4
    0x006, // Ch3 OP3/OP4
    0x104, // Ch4 OP3/OP4
    0x105, // Ch5 OP3/OP4
    0x106, // Ch6 OP3/OP4
];

static CH_OFFSET: [u16; 6] = [0x000, 0x001, 0x002, 0x100, 0x101, 0x102];

// LFO.
static LFO_CYCLES: [u8; 8] = [108, 77, 71, 67, 62, 44, 8, 5];

/// The FM algorithms: by operator, by what is taken, by the channel's algorithm.
const FM_ALGORITHM: [[[u8; 8]; 6]; 4] = [
    [
        [1, 1, 1, 1, 1, 1, 1, 1], // OP1_0
        [1, 1, 1, 1, 1, 1, 1, 1], // OP1_1
        [0, 0, 0, 0, 0, 0, 0, 0], // OP2
        [0, 0, 0, 0, 0, 0, 0, 0], // Last operator
        [0, 0, 0, 0, 0, 0, 0, 0], // Last operator
        [0, 0, 0, 0, 0, 0, 0, 1], // Out
    ],
    [
        [0, 1, 0, 0, 0, 1, 0, 0], // OP1_0
        [0, 0, 0, 0, 0, 0, 0, 0], // OP1_1
        [1, 1, 1, 0, 0, 0, 0, 0], // OP2
        [0, 0, 0, 0, 0, 0, 0, 0], // Last operator
        [0, 0, 0, 0, 0, 0, 0, 0], // Last operator
        [0, 0, 0, 0, 0, 1, 1, 1], // Out
    ],
    [
        [0, 0, 0, 0, 0, 0, 0, 0], // OP1_0
        [0, 0, 0, 0, 0, 0, 0, 0], // OP1_1
        [0, 0, 0, 0, 0, 0, 0, 0], // OP2
        [1, 0, 0, 1, 1, 1, 1, 0], // Last operator
        [0, 0, 0, 0, 0, 0, 0, 0], // Last operator
        [0, 0, 0, 0, 1, 1, 1, 1], // Out
    ],
    [
        [0, 0, 1, 0, 0, 1, 0, 0], // OP1_0
        [0, 0, 0, 0, 0, 0, 0, 0], // OP1_1
        [0, 0, 0, 1, 0, 0, 0, 0], // OP2
        [1, 1, 0, 1, 1, 0, 0, 0], // Last operator
        [0, 0, 1, 0, 0, 0, 0, 0], // Last operator
        [1, 1, 1, 1, 1, 1, 1, 1], // Out
    ],
];

/// [`FM_ALGORITHM`] with a row as a byte: bit `n` is the row's entry for
/// algorithm `n`.
const FM_ALGORITHM_BITS: [[u8; 6]; 4] = {
    let mut bits = [[0; 6]; 4];
    let mut i = 0;
    while i < 4 * 6 * 8 {
        bits[i / 48][i / 8 % 6] |= FM_ALGORITHM[i / 48][i / 8 % 6][i % 8] << (i % 8);
        i += 1;
    }
    bits
};

/// The chip. The fields are the C's `ym3438_t`, with its names. A field
/// that holds a yes or no is a `u8` of 0 or 1, as in the C.
#[derive(Clone)]
pub struct Ym2612 {
    /// The C's global `chip_type`.
    model: Model,
    /// The step within a sample, 0 to 23.
    cycles: usize,
    mol: i16,
    mor: i16,
    // IO
    write_data: u16,
    write_a: u8,
    write_d: u8,
    write_a_en: u8,
    write_d_en: u8,
    write_busy: u8,
    write_busy_cnt: u8,
    write_fm_address: u8,
    write_fm_data: u8,
    write_fm_mode_a: u16,
    address: u16,
    data: u8,
    pin_test_in: u8,
    busy: u8,
    // LFO
    lfo_en: u8,
    lfo_freq: u8,
    lfo_pm: u8,
    lfo_am: u8,
    lfo_cnt: u8,
    lfo_inc: u8,
    lfo_quotient: u8,
    // Phase generator
    pg_fnum: u16,
    pg_block: u8,
    pg_kcode: u8,
    pg_inc: [u32; 24],
    pg_phase: [u32; 24],
    pg_reset: [u8; 24],
    pg_read: u32,
    // Envelope generator
    eg_cycle: u8,
    eg_cycle_stop: u8,
    eg_shift: u8,
    eg_shift_lock: u8,
    eg_timer_low_lock: u8,
    eg_timer: u16,
    eg_timer_inc: u8,
    eg_quotient: u16,
    eg_custom_timer: u8,
    eg_rate: u8,
    eg_ksv: u8,
    eg_inc: u8,
    eg_ratemax: u8,
    eg_sl: [u8; 2],
    eg_lfo_am: u8,
    eg_tl: [u8; 2],
    eg_state: [u8; 24],
    eg_level: [u16; 24],
    eg_out: [u16; 24],
    eg_kon: [u8; 24],
    eg_kon_csm: [u8; 24],
    eg_kon_latch: [u8; 24],
    eg_ssg_enable: [u8; 24],
    eg_ssg_pgrst_latch: [u8; 24],
    eg_ssg_repeat_latch: [u8; 24],
    eg_ssg_hold_up_latch: [u8; 24],
    eg_ssg_dir: [u8; 24],
    eg_ssg_inv: [u8; 24],
    eg_read: [u32; 2],
    eg_read_inc: u8,
    // FM
    fm_op1: [[i16; 2]; 6],
    fm_op2: [i16; 6],
    fm_out: [i16; 24],
    fm_mod: [u16; 24],
    // Channel
    ch_acc: [i16; 6],
    ch_out: [i16; 6],
    ch_lock: i16,
    ch_lock_l: u8,
    ch_lock_r: u8,
    ch_read: i16,
    // Timer
    timer_a_cnt: u16,
    timer_a_reg: u16,
    timer_a_load_lock: u8,
    timer_a_load: u8,
    timer_a_enable: u8,
    timer_a_reset: u8,
    timer_a_load_latch: u8,
    timer_a_overflow_flag: u8,
    timer_a_overflow: u8,

    timer_b_cnt: u16,
    timer_b_subcnt: u8,
    timer_b_reg: u16,
    timer_b_load_lock: u8,
    timer_b_load: u8,
    timer_b_enable: u8,
    timer_b_reset: u8,
    timer_b_load_latch: u8,
    timer_b_overflow_flag: u8,
    timer_b_overflow: u8,

    // Register set
    mode_test_21: [u8; 8],
    mode_test_2c: [u8; 8],
    mode_ch3: u8,
    mode_kon_channel: u8,
    mode_kon_operator: [u8; 4],
    mode_kon: [u8; 24],
    mode_csm: u8,
    mode_kon_csm: u8,
    dacen: u8,
    dacdata: i16,

    ks: [u8; 24],
    ar: [u8; 24],
    sr: [u8; 24],
    dt: [u8; 24],
    multi: [u8; 24],
    sl: [u8; 24],
    rr: [u8; 24],
    dr: [u8; 24],
    am: [u8; 24],
    tl: [u8; 24],
    ssg_eg: [u8; 24],

    fnum: [u16; 6],
    block: [u8; 6],
    kcode: [u8; 6],
    fnum_3ch: [u16; 6],
    block_3ch: [u8; 6],
    kcode_3ch: [u8; 6],
    reg_a4: u8,
    reg_ac: u8,
    connect: [u8; 6],
    fb: [u8; 6],
    pan_l: [u8; 6],
    pan_r: [u8; 6],
    ams: [u8; 6],
    pms: [u8; 6],
    status: u8,
    status_time: u32,

    // What follows is worked out from the rest, and is not in a saved state.
    /// How many more steps registers are still being taken in. While it
    /// counts, nothing below is trusted.
    settle: u8,
    /// Whether any test bit is set.
    test: u8,
    /// By slot: whether `pg_inc` has to be worked out again.
    pg_dirty: u32,
    /// By slot: whether the envelope stays as it is while `eg_inc` is 0.
    eg_frozen: u32,
    /// By slot: whether `eg_out` stays as it is.
    eg_held: u32,
    /// By slot, by the envelope's state: the rate, as the C's `eg_rate`.
    eg_rates: [[u8; 4]; 24],
}

/// The chip with every field 0: what the C's `memset` leaves.
const ZERO: Ym2612 = Ym2612 {
    model: Model::Ym2612,
    cycles: 0,
    mol: 0,
    mor: 0,
    write_data: 0,
    write_a: 0,
    write_d: 0,
    write_a_en: 0,
    write_d_en: 0,
    write_busy: 0,
    write_busy_cnt: 0,
    write_fm_address: 0,
    write_fm_data: 0,
    write_fm_mode_a: 0,
    address: 0,
    data: 0,
    pin_test_in: 0,
    busy: 0,
    lfo_en: 0,
    lfo_freq: 0,
    lfo_pm: 0,
    lfo_am: 0,
    lfo_cnt: 0,
    lfo_inc: 0,
    lfo_quotient: 0,
    pg_fnum: 0,
    pg_block: 0,
    pg_kcode: 0,
    pg_inc: [0; 24],
    pg_phase: [0; 24],
    pg_reset: [0; 24],
    pg_read: 0,
    eg_cycle: 0,
    eg_cycle_stop: 0,
    eg_shift: 0,
    eg_shift_lock: 0,
    eg_timer_low_lock: 0,
    eg_timer: 0,
    eg_timer_inc: 0,
    eg_quotient: 0,
    eg_custom_timer: 0,
    eg_rate: 0,
    eg_ksv: 0,
    eg_inc: 0,
    eg_ratemax: 0,
    eg_sl: [0; 2],
    eg_lfo_am: 0,
    eg_tl: [0; 2],
    eg_state: [0; 24],
    eg_level: [0; 24],
    eg_out: [0; 24],
    eg_kon: [0; 24],
    eg_kon_csm: [0; 24],
    eg_kon_latch: [0; 24],
    eg_ssg_enable: [0; 24],
    eg_ssg_pgrst_latch: [0; 24],
    eg_ssg_repeat_latch: [0; 24],
    eg_ssg_hold_up_latch: [0; 24],
    eg_ssg_dir: [0; 24],
    eg_ssg_inv: [0; 24],
    eg_read: [0; 2],
    eg_read_inc: 0,
    fm_op1: [[0; 2]; 6],
    fm_op2: [0; 6],
    fm_out: [0; 24],
    fm_mod: [0; 24],
    ch_acc: [0; 6],
    ch_out: [0; 6],
    ch_lock: 0,
    ch_lock_l: 0,
    ch_lock_r: 0,
    ch_read: 0,
    timer_a_cnt: 0,
    timer_a_reg: 0,
    timer_a_load_lock: 0,
    timer_a_load: 0,
    timer_a_enable: 0,
    timer_a_reset: 0,
    timer_a_load_latch: 0,
    timer_a_overflow_flag: 0,
    timer_a_overflow: 0,
    timer_b_cnt: 0,
    timer_b_subcnt: 0,
    timer_b_reg: 0,
    timer_b_load_lock: 0,
    timer_b_load: 0,
    timer_b_enable: 0,
    timer_b_reset: 0,
    timer_b_load_latch: 0,
    timer_b_overflow_flag: 0,
    timer_b_overflow: 0,
    mode_test_21: [0; 8],
    mode_test_2c: [0; 8],
    mode_ch3: 0,
    mode_kon_channel: 0,
    mode_kon_operator: [0; 4],
    mode_kon: [0; 24],
    mode_csm: 0,
    mode_kon_csm: 0,
    dacen: 0,
    dacdata: 0,
    ks: [0; 24],
    ar: [0; 24],
    sr: [0; 24],
    dt: [0; 24],
    multi: [0; 24],
    sl: [0; 24],
    rr: [0; 24],
    dr: [0; 24],
    am: [0; 24],
    tl: [0; 24],
    ssg_eg: [0; 24],
    fnum: [0; 6],
    block: [0; 6],
    kcode: [0; 6],
    fnum_3ch: [0; 6],
    block_3ch: [0; 6],
    kcode_3ch: [0; 6],
    reg_a4: 0,
    reg_ac: 0,
    connect: [0; 6],
    fb: [0; 6],
    pan_l: [0; 6],
    pan_r: [0; 6],
    ams: [0; 6],
    pms: [0; 6],
    status: 0,
    status_time: 0,
    settle: SETTLE,
    test: 0,
    pg_dirty: ALL_SLOTS,
    eg_frozen: 0,
    eg_held: 0,
    eg_rates: [[0; 4]; 24],
};

impl Default for Ym2612 {
    fn default() -> Ym2612 {
        Ym2612::new(Model::default())
    }
}

impl Ym2612 {
    /// The chip as a reset leaves it.
    pub fn new(model: Model) -> Ym2612 {
        let mut chip = Ym2612 { model, ..ZERO };
        chip.reset();
        chip
    }

    /// The C's `OPN2_Reset`. Everything goes back to its first state, the
    /// test pin too; only the model stays.
    pub fn reset(&mut self) {
        *self = Ym2612 { model: self.model, ..ZERO };
        for i in 0..24 {
            self.eg_out[i] = 0x3ff;
            self.eg_level[i] = 0x3ff;
            self.eg_state[i] = EG_NUM_RELEASE;
            self.multi[i] = 1;
        }
        for i in 0..6 {
            self.pan_l[i] = 1;
            self.pan_r[i] = 1;
        }
        self.derive();
    }

    /// The C's `OPN2_SetChipType`. Nothing else in the chip changes.
    pub fn set_model(&mut self, model: Model) {
        self.model = model;
    }

    /// Which chip this is.
    pub fn model(&self) -> Model {
        self.model
    }

    /// A register may have changed: skip nothing until it has settled.
    fn unsettle(&mut self) {
        self.settle = SETTLE;
        self.pg_dirty = ALL_SLOTS;
        self.eg_frozen = 0;
        self.eg_held = 0;
    }

    /// Works out again what is kept beside the registers it comes from.
    fn derive(&mut self) {
        for slot in 0..24 {
            self.eg_rates[slot] = [self.ar[slot], self.dr[slot], self.sr[slot], (self.rr[slot] << 1) | 0x01];
        }
        self.test = (self.mode_test_21 != [0; 8] || self.mode_test_2c != [0; 8] || self.eg_custom_timer != 0) as u8;
        self.unsettle();
    }

    #[inline(always)]
    fn do_io(&mut self) {
        if (self.write_a | self.write_d | self.write_busy) == 0 {
            // Nothing written and not busy: the rest would change nothing.
            self.write_a_en = 0;
            self.write_d_en = 0;
            self.busy = 0;
            return;
        }
        // Write signal check
        self.write_a_en = ((self.write_a & 0x03) == 0x01) as u8;
        self.write_d_en = ((self.write_d & 0x03) == 0x01) as u8;
        self.write_a <<= 1;
        self.write_d <<= 1;
        // Busy counter
        self.busy = self.write_busy;
        self.write_busy_cnt = self.write_busy_cnt.wrapping_add(self.write_busy);
        self.write_busy = ((self.write_busy != 0 && (self.write_busy_cnt >> 5) == 0) || self.write_d_en != 0) as u8;
        self.write_busy_cnt &= 0x1f;
    }

    #[inline(always)]
    fn do_reg_write(&mut self, s: usize) {
        // Update registers. Once a write has settled this would only put
        // the same values in again.
        if self.settle != 0 && self.write_fm_data != 0 {
            self.do_reg_write_fm(s);
        }

        if self.write_a_en != 0 || self.write_d_en != 0 {
            self.do_reg_write_mode();
        }

        if self.write_fm_data != 0 {
            let data = (self.write_data & 0xff) as u8;
            if data != self.data {
                self.data = data;
                // Below 0x30 there is no register for it to go to.
                if (self.address & 0xf0) >= 0x30 {
                    self.unsettle();
                }
            }
        }
    }

    /// The part of the C's `OPN2_DoRegWrite` that puts the data written
    /// in the register of the operator and the channel whose step it is.
    #[inline(never)]
    fn do_reg_write_fm(&mut self, s: usize) {
        let mut slot = s % 12;
        let channel = s % 6;
        // Slot
        if OP_OFFSET[slot] == (self.address & 0x107) {
            if self.address & 0x08 != 0 {
                // OP2, OP4
                slot += 12;
            }
            match self.address & 0xf0 {
                0x30 => {
                    // DT, MULTI
                    self.multi[slot] = self.data & 0x0f;
                    if self.multi[slot] == 0 {
                        self.multi[slot] = 1;
                    } else {
                        self.multi[slot] <<= 1;
                    }
                    self.dt[slot] = (self.data >> 4) & 0x07;
                }
                0x40 => self.tl[slot] = self.data & 0x7f,
                0x50 => {
                    // KS, AR
                    self.ar[slot] = self.data & 0x1f;
                    self.ks[slot] = (self.data >> 6) & 0x03;
                }
                0x60 => {
                    // AM, DR
                    self.dr[slot] = self.data & 0x1f;
                    self.am[slot] = (self.data >> 7) & 0x01;
                }
                0x70 => self.sr[slot] = self.data & 0x1f,
                0x80 => {
                    // SL, RR
                    self.rr[slot] = self.data & 0x0f;
                    self.sl[slot] = (self.data >> 4) & 0x0f;
                    self.sl[slot] |= (self.sl[slot] + 1) & 0x10;
                }
                0x90 => self.ssg_eg[slot] = self.data & 0x0f,
                _ => {}
            }
            self.eg_rates[slot] = [self.ar[slot], self.dr[slot], self.sr[slot], (self.rr[slot] << 1) | 0x01];
        }

        // Channel
        if CH_OFFSET[channel] == (self.address & 0x103) {
            match self.address & 0xfc {
                0xa0 => {
                    self.fnum[channel] = self.data as u16 | ((self.reg_a4 as u16 & 0x07) << 8);
                    self.block[channel] = (self.reg_a4 >> 3) & 0x07;
                    self.kcode[channel] = (self.block[channel] << 2) | FN_NOTE[(self.fnum[channel] >> 7) as usize];
                }
                0xa4 => self.reg_a4 = self.data,
                0xa8 => {
                    self.fnum_3ch[channel] = self.data as u16 | ((self.reg_ac as u16 & 0x07) << 8);
                    self.block_3ch[channel] = (self.reg_ac >> 3) & 0x07;
                    self.kcode_3ch[channel] = (self.block_3ch[channel] << 2) | FN_NOTE[(self.fnum_3ch[channel] >> 7) as usize];
                }
                0xac => self.reg_ac = self.data,
                0xb0 => {
                    self.connect[channel] = self.data & 0x07;
                    self.fb[channel] = (self.data >> 3) & 0x07;
                }
                0xb4 => {
                    self.pms[channel] = self.data & 0x07;
                    self.ams[channel] = (self.data >> 4) & 0x03;
                    self.pan_l[channel] = (self.data >> 7) & 0x01;
                    self.pan_r[channel] = (self.data >> 6) & 0x01;
                }
                _ => {}
            }
        }
    }

    /// The part of the C's `OPN2_DoRegWrite` for the step that takes an
    /// address or a data byte.
    #[inline(never)]
    fn do_reg_write_mode(&mut self) {
        let mode_ch3 = self.mode_ch3;
        let test = self.test;
        // Data
        if self.write_a_en != 0 {
            self.write_fm_data = 0;
        }

        if self.write_fm_address != 0 && self.write_d_en != 0 {
            self.write_fm_data = 1;
        }

        // Address
        if self.write_a_en != 0 {
            if (self.write_data & 0xf0) != 0x00 {
                // FM Write
                self.address = self.write_data;
                self.write_fm_address = 1;
            } else {
                // SSG write
                self.write_fm_address = 0;
            }
        }

        // FM Mode
        // Data
        if self.write_d_en != 0 && (self.write_data & 0x100) == 0 {
            let data = self.write_data;
            match self.write_fm_mode_a {
                0x21 => {
                    // LSI test 1
                    for (i, bit) in self.mode_test_21.iter_mut().enumerate() {
                        *bit = ((data >> i) & 0x01) as u8;
                    }
                }
                0x22 => {
                    // LFO control
                    self.lfo_en = if (data >> 3) & 0x01 != 0 { 0x7f } else { 0 };
                    self.lfo_freq = (data & 0x07) as u8;
                }
                0x24 => {
                    // Timer A
                    self.timer_a_reg &= 0x03;
                    self.timer_a_reg |= (data & 0xff) << 2;
                }
                0x25 => {
                    self.timer_a_reg &= 0x3fc;
                    self.timer_a_reg |= data & 0x03;
                }
                0x26 => self.timer_b_reg = data & 0xff, // Timer B
                0x27 => {
                    // CSM, Timer control
                    self.mode_ch3 = ((data & 0xc0) >> 6) as u8;
                    self.mode_csm = (self.mode_ch3 == 2) as u8;
                    self.timer_a_load = (data & 0x01) as u8;
                    self.timer_a_enable = ((data >> 2) & 0x01) as u8;
                    self.timer_a_reset = ((data >> 4) & 0x01) as u8;
                    self.timer_b_load = ((data >> 1) & 0x01) as u8;
                    self.timer_b_enable = ((data >> 3) & 0x01) as u8;
                    self.timer_b_reset = ((data >> 5) & 0x01) as u8;
                }
                0x28 => {
                    // Key on/off
                    for (i, operator) in self.mode_kon_operator.iter_mut().enumerate() {
                        *operator = ((data >> (4 + i)) & 0x01) as u8;
                    }
                    if (data & 0x03) == 0x03 {
                        // Invalid address
                        self.mode_kon_channel = 0xff;
                    } else {
                        self.mode_kon_channel = ((data & 0x03) + ((data >> 2) & 1) * 3) as u8;
                    }
                }
                0x2a => {
                    // DAC data
                    self.dacdata &= 0x01;
                    self.dacdata |= ((data ^ 0x80) << 1) as i16;
                }
                0x2b => self.dacen = (data >> 7) as u8, // DAC enable
                0x2c => {
                    // LSI test 2
                    for (i, bit) in self.mode_test_2c.iter_mut().enumerate() {
                        *bit = ((data >> i) & 0x01) as u8;
                    }
                    self.dacdata &= 0x1fe;
                    self.dacdata |= self.mode_test_2c[3] as i16;
                    self.eg_custom_timer = (self.mode_test_2c[7] == 0 && self.mode_test_2c[6] != 0) as u8;
                }
                _ => {}
            }
        }

        // Address
        if self.write_a_en != 0 {
            self.write_fm_mode_a = self.write_data & 0x1ff;
        }

        // Only a register from 0x30 up, the channel 3 mode, or a test bit
        // coming or going changes what the skipped work goes by.
        self.test = (self.mode_test_21 != [0; 8] || self.mode_test_2c != [0; 8] || self.eg_custom_timer != 0) as u8;
        if (self.write_fm_data != 0 && (self.address & 0xf0) >= 0x30) || self.mode_ch3 != mode_ch3 || self.test != test {
            self.unsettle();
        }
    }

    /// The C's `OPN2_PhaseCalcIncrement`. It is only called for a slot
    /// whose increment may have changed.
    #[inline(never)]
    fn phase_calc_increment(&mut self, s: usize) {
        let chan = s % 6;
        let slot = s;
        let mut fnum = self.pg_fnum as u32;
        let fnum_h = fnum >> 4;
        let lfo = self.lfo_pm;
        let mut lfo_l = lfo & 0x0f;
        let pms = (self.pms[chan] & 0x07) as usize;
        let dt = self.dt[slot];
        let dt_l = dt & 0x03;
        let mut detune = 0;
        let mut kcode = self.pg_kcode;

        fnum <<= 1;
        // Apply LFO
        if lfo_l & 0x08 != 0 {
            lfo_l ^= 0x0f;
        }
        let lfo_l = (lfo_l & 0x07) as usize;
        let mut fm = (fnum_h >> PG_LFO_SH1[pms][lfo_l]) + (fnum_h >> PG_LFO_SH2[pms][lfo_l]);
        if pms > 5 {
            fm <<= pms - 5;
        }
        fm >>= 2;
        if lfo & 0x10 != 0 {
            fnum = fnum.wrapping_sub(fm);
        } else {
            fnum = fnum.wrapping_add(fm);
        }
        fnum &= 0xfff;

        let mut basefreq = (fnum << (self.pg_block & 0x07)) >> 2;

        // Apply detune
        if dt_l != 0 {
            if kcode > 0x1c {
                kcode = 0x1c;
            }
            let block = kcode >> 2;
            let note = kcode & 0x03;
            let sum = block + 9 + ((dt_l == 3) as u8 | (dt_l & 0x02));
            let sum_h = sum >> 1;
            let sum_l = sum & 0x01;
            detune = PG_DETUNE[((sum_l << 2) | note) as usize] >> (9 - sum_h);
        }
        if dt & 0x04 != 0 {
            basefreq = basefreq.wrapping_sub(detune);
        } else {
            basefreq = basefreq.wrapping_add(detune);
        }
        basefreq &= 0x1ffff;
        self.pg_inc[slot] = ((basefreq * self.multi[slot] as u32) >> 1) & 0xfffff;
        if self.settle == 0 {
            self.pg_dirty &= !(1 << slot);
        }
    }

    #[inline(always)]
    fn phase_generate(&mut self, s: usize, fast: bool) {
        // Mask increment
        let slot = (s + 20) % 24;
        if self.pg_reset[slot] != 0 {
            self.pg_inc[slot] = 0;
            self.pg_dirty |= 1 << slot;
        }
        // Phase step
        let slot = (s + 19) % 24;
        if self.pg_reset[slot] != 0 || (!fast && self.mode_test_21[3] != 0) {
            self.pg_phase[slot] = 0;
        }
        self.pg_phase[slot] = self.pg_phase[slot].wrapping_add(self.pg_inc[slot]) & 0xfffff;
    }

    /// The C's `OPN2_EnvelopeSSGEG`, for a slot that is not frozen.
    #[inline(never)]
    fn envelope_ssg_eg(&mut self, slot: usize) {
        let ssg_eg = self.ssg_eg[slot];
        let mut direction = 0;
        self.eg_ssg_pgrst_latch[slot] = 0;
        self.eg_ssg_repeat_latch[slot] = 0;
        self.eg_ssg_hold_up_latch[slot] = 0;
        if ssg_eg & 0x08 != 0 {
            direction = self.eg_ssg_dir[slot];
            if self.eg_level[slot] & 0x200 != 0 {
                // Reset
                if (ssg_eg & 0x03) == 0x00 {
                    self.eg_ssg_pgrst_latch[slot] = 1;
                }
                // Repeat
                if (ssg_eg & 0x01) == 0x00 {
                    self.eg_ssg_repeat_latch[slot] = 1;
                }
                // Inverse
                if (ssg_eg & 0x03) == 0x02 {
                    direction ^= 1;
                }
                if (ssg_eg & 0x03) == 0x03 {
                    direction = 1;
                }
            }
            // Hold up
            if self.eg_kon_latch[slot] != 0 && ((ssg_eg & 0x07) == 0x05 || (ssg_eg & 0x07) == 0x03) {
                self.eg_ssg_hold_up_latch[slot] = 1;
            }
            direction &= self.eg_kon[slot];
        }
        self.eg_ssg_dir[slot] = direction;
        self.eg_ssg_enable[slot] = (ssg_eg >> 3) & 0x01;
        self.eg_ssg_inv[slot] = (self.eg_ssg_dir[slot] ^ (((ssg_eg >> 2) & 0x01) & ((ssg_eg >> 3) & 0x01))) & self.eg_kon[slot];
    }

    /// The C's `OPN2_EnvelopeADSR`, but for what it leaves for the test
    /// register to read, and for a slot that is not frozen or has an
    /// increment. `sl`, `tl`, `eg_inc` and `eg_ratemax` are the C's `eg_sl[1]`,
    /// `eg_tl[1]`, `eg_inc` and `eg_ratemax`.
    #[inline(never)]
    fn envelope_adsr(&mut self, slot: usize, sl: u8, tl: u8, eg_inc: u8, eg_ratemax: u8) {
        let nkon = self.eg_kon_latch[slot] != 0;
        let okon = self.eg_kon[slot] != 0;
        let state = self.eg_state[slot];
        let mut nextstate = state;
        let mut inc: i16 = 0;

        // Reset phase generator
        self.pg_reset[slot] = ((nkon && !okon) || self.eg_ssg_pgrst_latch[slot] != 0) as u8;

        // KeyOn/Off
        let kon_event = (nkon && !okon) || (okon && self.eg_ssg_repeat_latch[slot] != 0);
        let koff_event = okon && !nkon;

        let mut level = self.eg_level[slot] as i16;
        let mut ssg_level = level;

        if self.eg_ssg_inv[slot] != 0 {
            // Inverse
            ssg_level = 512i16.wrapping_sub(level) & 0x3ff;
        }
        if koff_event {
            level = ssg_level;
        }
        let eg_off = if self.eg_ssg_enable[slot] != 0 { (level >> 9) as u8 != 0 } else { (level & 0x3f0) == 0x3f0 };
        let mut nextlevel = level;
        // The step of an attack. The C shifts a negative `int` left and
        // then right here, which gcc and every other compiler in use do on
        // the two's complement bits, as Rust does.
        let attack = |eg_inc: u8| ((!(level as i32) << (eg_inc & 0x0f)) >> 5) as i16;
        if kon_event {
            nextstate = EG_NUM_ATTACK;
            // Instant attack
            if eg_ratemax != 0 {
                nextlevel = 0;
            } else if state == EG_NUM_ATTACK && level != 0 && eg_inc != 0 && nkon {
                inc = attack(eg_inc);
            }
        } else {
            match state {
                EG_NUM_ATTACK => {
                    if level == 0 {
                        nextstate = EG_NUM_DECAY;
                    } else if eg_inc != 0 && eg_ratemax == 0 && nkon {
                        inc = attack(eg_inc);
                    }
                }
                EG_NUM_DECAY => {
                    if (level >> 4) == ((sl as i16) << 1) {
                        nextstate = EG_NUM_SUSTAIN;
                    } else if !eg_off && eg_inc != 0 {
                        inc = 1 << ((eg_inc - 1) & 0x07);
                        if self.eg_ssg_enable[slot] != 0 {
                            inc <<= 2;
                        }
                    }
                }
                EG_NUM_SUSTAIN | EG_NUM_RELEASE if !eg_off && eg_inc != 0 => {
                    inc = 1 << ((eg_inc - 1) & 0x07);
                    if self.eg_ssg_enable[slot] != 0 {
                        inc <<= 2;
                    }
                }
                _ => {}
            }
            if !nkon {
                nextstate = EG_NUM_RELEASE;
            }
        }
        if self.eg_kon_csm[slot] != 0 {
            nextlevel |= (tl as i16) << 3;
        }

        // Envelope off
        if !kon_event && self.eg_ssg_hold_up_latch[slot] == 0 && state != EG_NUM_ATTACK && eg_off {
            nextstate = EG_NUM_RELEASE;
            nextlevel = 0x3ff;
        }

        nextlevel = nextlevel.wrapping_add(inc);

        // Frozen: nothing changed this time, with no increment and nothing
        // that could make the next time differ but an increment, a key or a
        // register.
        let frozen = self.settle == 0
            && eg_inc == 0
            && nkon == okon
            && nextstate == state
            && nextlevel as u16 & 0x3ff == self.eg_level[slot]
            && (self.eg_ssg_pgrst_latch[slot]
                | self.eg_ssg_repeat_latch[slot]
                | self.eg_ssg_hold_up_latch[slot]
                | self.eg_ssg_inv[slot]
                | self.eg_ssg_enable[slot]
                | self.eg_ssg_dir[slot]
                | self.eg_kon_csm[slot])
                == 0;
        self.eg_frozen = (self.eg_frozen & !(1 << slot)) | ((frozen as u32) << slot);
        self.eg_held &= !(1 << slot);

        self.eg_kon[slot] = self.eg_kon_latch[slot];
        self.eg_level[slot] = nextlevel as u16 & 0x3ff;
        self.eg_state[slot] = nextstate;
    }

    /// The first half of the C's `OPN2_EnvelopePrepare`: the C's `eg_inc`
    /// and `eg_ratemax`, from the `eg_rate` and `eg_ksv` of the step before.
    #[inline(always)]
    fn eg_increment(&self, eg_rate: u8, eg_ksv: u8) -> (u8, u8) {
        let mut inc: u8 = 0;

        // Prepare increment
        let mut rate = (eg_rate << 1).wrapping_add(eg_ksv);

        if rate > 0x3f {
            rate = 0x3f;
        }

        if self.eg_quotient == 2 && eg_rate != 0 {
            if rate < 48 {
                let sum = ((rate >> 2) + self.eg_shift_lock) & 0x0f;
                match sum {
                    12 => inc = 1,
                    13 => inc = (rate >> 1) & 0x01,
                    14 => inc = rate & 0x01,
                    _ => {}
                }
            } else {
                inc = EG_STEPHI[(rate & 0x03) as usize][(self.eg_timer_low_lock & 0x03) as usize] + (rate >> 2) - 11;
                if inc > 4 {
                    inc = 4;
                }
            }
        }
        (inc, ((rate >> 1) == 0x1f) as u8)
    }

    /// From the second half of the C's `OPN2_EnvelopePrepare`: the C's
    /// `eg_rate` and `eg_ksv` for a slot, whose key code is `kcode`.
    #[inline(always)]
    fn eg_rate_ksv(&self, slot: usize, kcode: u8) -> (u8, u8) {
        // Prepare rate & ksv
        let mut rate_sel = self.eg_state[slot];
        // A frozen slot's key is as it was, and it has no SSG-EG.
        if (self.eg_frozen >> slot) & 1 == 0
            && ((self.eg_kon[slot] != 0 && self.eg_ssg_repeat_latch[slot] != 0) || (self.eg_kon[slot] == 0 && self.eg_kon_latch[slot] != 0))
        {
            rate_sel = EG_NUM_ATTACK;
        }
        (self.eg_rates[slot][(rate_sel & 0x03) as usize], kcode >> ((self.ks[slot] ^ 0x03) & 0x03))
    }

    /// The key code the C's `pg_kcode` has on a slot's step, while no
    /// register changes.
    #[inline(always)]
    fn kcode_of(&self, slot: usize) -> u8 {
        match (self.mode_ch3 != 0, slot) {
            (true, 2) => self.kcode_3ch[1],
            (true, 8) => self.kcode_3ch[0],
            (true, 14) => self.kcode_3ch[2],
            _ => self.kcode[slot % 6],
        }
    }

    /// From the second half of the C's `OPN2_EnvelopePrepare`: the C's
    /// `eg_lfo_am` for a slot.
    #[inline(always)]
    fn eg_lfo_am_of(&self, slot: usize) -> u8 {
        if self.am[slot] != 0 { self.lfo_am >> EG_AM_SHIFT[(self.ams[slot % 6] & 0x03) as usize] } else { 0 }
    }

    #[inline(always)]
    fn envelope_prepare(&mut self, s: usize, fast: bool) {
        let slot = s;
        (self.eg_inc, self.eg_ratemax) = self.eg_increment(self.eg_rate, self.eg_ksv);
        // In a whole sample the frequency is only latched when it is
        // needed, so the key code comes from where the latch has it from.
        let kcode = if fast { self.kcode_of(slot) } else { self.pg_kcode };
        (self.eg_rate, self.eg_ksv) = self.eg_rate_ksv(slot, kcode);
        self.eg_lfo_am = self.eg_lfo_am_of(slot);
        // Delay TL & SL value
        if !fast {
            self.eg_tl[1] = self.eg_tl[0];
            self.eg_tl[0] = self.tl[slot];
            self.eg_sl[1] = self.eg_sl[0];
            self.eg_sl[0] = self.sl[slot];
        } else if s == 23 {
            // A whole sample reads these from the registers, and leaves
            // here what its last two steps would have.
            self.eg_tl = [self.tl[23], self.tl[22]];
            self.eg_sl = [self.sl[23], self.sl[22]];
        }
    }

    #[inline(always)]
    fn envelope_generate(&mut self, s: usize, fast: bool) {
        let slot = (s + 23) % 24;
        // Held: the level out is what it was the last time.
        if (self.eg_held >> slot) & 1 != 0 {
            return;
        }

        let mut level = self.eg_level[slot];

        if self.eg_ssg_inv[slot] != 0 {
            // Inverse
            level = 512u16.wrapping_sub(level);
        }
        if !fast && self.mode_test_21[5] != 0 {
            level = 0;
        }
        level &= 0x3ff;

        // Apply AM LFO. A whole sample works it out here, but on its first
        // step, whose slot had it from the LFO as it was a step before.
        level += if fast && s != 0 { self.eg_lfo_am_of(slot) } else { self.eg_lfo_am } as u16;

        // Apply TL
        if !(self.mode_csm != 0 && s % 6 == 2 + 1) {
            let tl = if fast { self.tl[slot] } else { self.eg_tl[0] };
            level += (tl as u16) << 3;
        }
        if level > 0x3ff {
            level = 0x3ff;
        }
        self.eg_out[slot] = level;
        // A frozen slot with no tremolo gives the same until a register
        // changes or its envelope moves.
        if (self.eg_frozen >> slot) & 1 != 0 && (self.settle | self.test | self.am[slot]) == 0 {
            self.eg_held |= 1 << slot;
        }
    }

    #[inline(always)]
    fn update_lfo(&mut self) {
        let cycles = LFO_CYCLES[(self.lfo_freq & 0x07) as usize];
        if (self.lfo_quotient & cycles) == cycles {
            self.lfo_quotient = 0;
            self.lfo_cnt = self.lfo_cnt.wrapping_add(1);
        } else {
            self.lfo_quotient = self.lfo_quotient.wrapping_add(self.lfo_inc);
        }
        self.lfo_cnt &= self.lfo_en;
    }

    #[inline(always)]
    fn fm_prepare(&mut self, s: usize) {
        let mut slot = (s + 6) % 24;
        let channel = s % 6;
        let op = slot / 6;
        let connect = self.connect[channel] & 0x07;
        let prevslot = (s + 18) % 24;
        let takes = |what: usize| (FM_ALGORITHM_BITS[op][what] >> connect) & 1 != 0;

        // Calculate modulation
        let mut mod1: i16 = 0;
        let mut mod2: i16 = 0;

        if takes(0) {
            mod2 |= self.fm_op1[channel][0];
        }
        if takes(1) {
            mod1 |= self.fm_op1[channel][1];
        }
        if takes(2) {
            mod1 |= self.fm_op2[channel];
        }
        if takes(3) {
            mod2 |= self.fm_out[prevslot];
        }
        if takes(4) {
            mod1 |= self.fm_out[prevslot];
        }
        let mut modulation = mod1.wrapping_add(mod2);
        if op == 0 {
            // Feedback
            modulation >>= 10 - (self.fb[channel] & 0x07);
            if self.fb[channel] == 0 {
                modulation = 0;
            }
        } else {
            modulation >>= 1;
        }
        self.fm_mod[slot] = modulation as u16;

        slot = prevslot;
        // OP1
        if slot / 6 == 0 {
            self.fm_op1[channel][1] = self.fm_op1[channel][0];
            self.fm_op1[channel][0] = self.fm_out[slot];
        }
        // OP2
        if slot / 6 == 2 {
            self.fm_op2[channel] = self.fm_out[slot];
        }
    }

    #[inline(always)]
    fn ch_generate(&mut self, s: usize, fast: bool) {
        let slot = (s + 18) % 24;
        let channel = s % 6;
        let op = slot / 6;
        let test_dac = !fast && self.mode_test_2c[5] != 0;
        let mut acc = self.ch_acc[channel];
        let mut add = test_dac as i16;
        if op == 0 && !test_dac {
            acc = 0;
        }
        if (FM_ALGORITHM_BITS[op][5] >> (self.connect[channel] & 0x07)) & 1 != 0 && !test_dac {
            add += self.fm_out[slot] >> 5;
        }
        // Clamp
        let sum = acc.wrapping_add(add).clamp(-256, 255);

        if op == 0 || test_dac {
            self.ch_out[channel] = self.ch_acc[channel];
        }
        self.ch_acc[channel] = sum;
    }

    /// The C's `OPN2_ChOutput`. Returns the C's `mol` and `mor`.
    #[inline(always)]
    fn ch_output(&mut self, s: usize, fast: bool) -> [i16; 2] {
        let cycles = s;
        let mut channel = s % 6;
        let test_dac = !fast && self.mode_test_2c[5] != 0;
        // A whole sample keeps only what its last step leaves.
        let last = !fast || s == 23;
        if last {
            self.ch_read = self.ch_lock;
        }
        if cycles < 12 {
            // Ch 4,5,6
            channel += 1;
        }
        if (cycles & 3) == 0 {
            // On these steps (0, 4, 8, 12, 16 and 20) the channel is 1, 5, 3, 0, 4 and 2: never 6.
            if !test_dac {
                // Lock value
                self.ch_lock = self.ch_out[channel];
            }
            self.ch_lock_l = self.pan_l[channel];
            self.ch_lock_r = self.pan_r[channel];
        }
        // Ch 6
        let mut out = if ((cycles >> 2) == 1 && self.dacen != 0) || test_dac {
            sign_extend(8, self.dacdata as u32) as i16
        } else {
            self.ch_lock
        };
        let mut mol = 0;
        let mut mor = 0;

        if self.model.flags() & MODE_YM2612 != 0 {
            let out_en = (cycles & 3) == 3 || test_dac;
            // YM2612 DAC emulation(not verified)
            let mut sign = out >> 8;
            if out >= 0 {
                out += 1;
                sign += 1;
            }
            mol = if self.ch_lock_l != 0 && out_en { out } else { sign };
            mor = if self.ch_lock_r != 0 && out_en { out } else { sign };
            // Amplify signal
            mol *= 3;
            mor *= 3;
        } else {
            let out_en = (cycles & 3) != 0 || test_dac;
            if self.ch_lock_l != 0 && out_en {
                mol = out;
            }
            if self.ch_lock_r != 0 && out_en {
                mor = out;
            }
        }
        if last {
            self.mol = mol;
            self.mor = mor;
        }
        [mol, mor]
    }

    #[inline(always)]
    fn fm_generate(&mut self, s: usize, fast: bool) {
        let slot = (s + 19) % 24;
        let test = if fast { 0 } else { (self.mode_test_21[4] as i32) << 13 };
        // An envelope this far down leaves nothing after the shift below,
        // whatever the phase.
        if self.eg_out[slot] >= 0x340 && test == 0 {
            self.fm_out[slot] = 0;
            return;
        }
        // Calculate phase
        let phase = (self.fm_mod[slot] as u32).wrapping_add(self.pg_phase[slot] >> 10) & 0x3ff;
        // Apply envelope. The C limits the sum to 0x1fff here ("Transform"),
        // which the most the table and a 10-bit envelope can make, 0x1855,
        // never reaches.
        let level = LOGSIN_HALF[(phase & 0x1ff) as usize] as u32 + ((self.eg_out[slot] as u32 & 0x3ff) << 2);
        let mut output = (EXP_OUT[(level & 0xff) as usize] as u32 >> (level >> 8)) as i32;
        if test == 0 {
            // At most 0x1ffc either way, which the C's sign extension from
            // bit 13 leaves as it is.
            self.fm_out[slot] = if phase & 0x200 != 0 { -output } else { output } as i16;
            return;
        }
        if phase & 0x200 != 0 {
            output = (!output ^ test) + 1;
        } else {
            output ^= test;
        }
        self.fm_out[slot] = sign_extend(13, output as u32) as i16;
    }

    #[inline(always)]
    fn do_timer_a(&mut self, s: usize) {
        // Away from steps 1 and 2, with nothing on its way through, the
        // rest would change nothing.
        if s != 1 && s != 2 && (self.timer_a_overflow | self.timer_a_load_latch | self.timer_a_reset | self.mode_test_21[2]) == 0 {
            return;
        }
        let mut load = self.timer_a_overflow;
        if s == 2 {
            // Lock load value
            load |= (self.timer_a_load_lock == 0 && self.timer_a_load != 0) as u8;
            self.timer_a_load_lock = self.timer_a_load;
            // CSM KeyOn
            self.mode_kon_csm = if self.mode_csm != 0 { load } else { 0 };
        }
        // Load counter
        let mut time = if self.timer_a_load_latch != 0 { self.timer_a_reg } else { self.timer_a_cnt };
        self.timer_a_load_latch = load;
        // Increase counter
        if (s == 1 && self.timer_a_load_lock != 0) || self.mode_test_21[2] != 0 {
            time = time.wrapping_add(1);
        }
        // Set overflow flag
        if self.timer_a_reset != 0 {
            self.timer_a_reset = 0;
            self.timer_a_overflow_flag = 0;
        } else {
            self.timer_a_overflow_flag |= self.timer_a_overflow & self.timer_a_enable;
        }
        self.timer_a_overflow = (time >> 10) as u8;
        self.timer_a_cnt = time & 0x3ff;
    }

    #[inline(always)]
    fn do_timer_b(&mut self, s: usize) {
        // As for timer A.
        if s != 1 && s != 2 && (self.timer_b_overflow | self.timer_b_load_latch | self.timer_b_reset | self.mode_test_21[2]) == 0 {
            return;
        }
        let mut load = self.timer_b_overflow;
        if s == 2 {
            // Lock load value
            load |= (self.timer_b_load_lock == 0 && self.timer_b_load != 0) as u8;
            self.timer_b_load_lock = self.timer_b_load;
        }
        // Load counter
        let mut time = if self.timer_b_load_latch != 0 { self.timer_b_reg } else { self.timer_b_cnt };
        self.timer_b_load_latch = load;
        // Increase counter
        if s == 1 {
            self.timer_b_subcnt = self.timer_b_subcnt.wrapping_add(1);
        }
        if (self.timer_b_subcnt == 0x10 && self.timer_b_load_lock != 0) || self.mode_test_21[2] != 0 {
            time = time.wrapping_add(1);
        }
        self.timer_b_subcnt &= 0x0f;
        // Set overflow flag
        if self.timer_b_reset != 0 {
            self.timer_b_reset = 0;
            self.timer_b_overflow_flag = 0;
        } else {
            self.timer_b_overflow_flag |= self.timer_b_overflow & self.timer_b_enable;
        }
        self.timer_b_overflow = (time >> 8) as u8;
        self.timer_b_cnt = time & 0xff;
    }

    #[inline(always)]
    fn key_on(&mut self, s: usize) {
        let slot = s;
        let chan = s % 6;
        // Key On
        let mut latch = self.mode_kon[slot];
        let mut csm = 0;
        if chan == 2 && self.mode_kon_csm != 0 {
            // CSM Key On
            latch = 1;
            csm = 1;
        }
        if latch != self.eg_kon_latch[slot] || csm != 0 {
            self.eg_frozen &= !(1 << slot);
        }
        self.eg_kon_latch[slot] = latch;
        self.eg_kon_csm[slot] = csm;
        // Only the first six steps: the channel is from 0 to 5.
        if s < 6 && s == self.mode_kon_channel as usize {
            // OP1
            self.mode_kon[chan] = self.mode_kon_operator[0];
            // OP2
            self.mode_kon[chan + 12] = self.mode_kon_operator[1];
            // OP3
            self.mode_kon[chan + 6] = self.mode_kon_operator[2];
            // OP4
            self.mode_kon[chan + 18] = self.mode_kon_operator[3];
        }
    }

    /// The end of the C's `OPN2_Clock`: the frequency for the next step.
    #[inline(always)]
    fn prepare_fnum(&mut self, s: usize) {
        // Prepare fnum & block
        let next = (s % 6 + 1) % 6;
        let (fnum, block, kcode) = match (self.mode_ch3 != 0, s) {
            // Channel 3 special mode
            (true, 1) => (self.fnum_3ch[1], self.block_3ch[1], self.kcode_3ch[1]), // OP1
            (true, 7) => (self.fnum_3ch[0], self.block_3ch[0], self.kcode_3ch[0]), // OP3
            (true, 13) => (self.fnum_3ch[2], self.block_3ch[2], self.kcode_3ch[2]), // OP2
            // OP4, and every other channel
            _ => (self.fnum[next], self.block[next], self.kcode[next]),
        };
        self.pg_fnum = fnum;
        self.pg_block = block;
        self.pg_kcode = kcode;
    }

    /// The C's `OPN2_Clock` for step `s` of the 24. The chip must be at
    /// that step.
    ///
    /// With `fast`, this is a step of [`Ym2612::clock_sample`]'s whole
    /// sample: no test bit is set, nothing is being written, and every
    /// write has settled. What does not depend on the rest of the step
    /// (the write lines, the timers, the status' fade) is done for all 24
    /// steps before the first. Without `keys`, no key has changed, and the
    /// key latches are left alone. What only the next step reads, and can as
    /// well be read from the registers, is left until the last steps of
    /// the sample, which leave it as 24 single steps would.
    #[inline(always)]
    fn step(&mut self, s: usize, fast: bool, keys: bool) -> [i16; 2] {
        if !fast || s <= 1 || s == 13 {
            self.lfo_inc = self.mode_test_21[1];
            self.pg_read >>= 1;
            self.eg_read[1] >>= 1;
            self.eg_cycle = self.eg_cycle.wrapping_add(1);
            // Lock envelope generator timer value
            if s == 1 && self.eg_quotient == 2 {
                if self.eg_cycle_stop != 0 {
                    self.eg_shift_lock = 0;
                } else {
                    self.eg_shift_lock = self.eg_shift.wrapping_add(1);
                }
                self.eg_timer_low_lock = (self.eg_timer & 0x03) as u8;
            }
            // Cycle specific functions
            match s {
                0 => {
                    let lfo_pm = self.lfo_cnt >> 2;
                    if lfo_pm != self.lfo_pm {
                        self.pg_dirty = ALL_SLOTS;
                    }
                    self.lfo_pm = lfo_pm;
                    if self.lfo_cnt & 0x40 != 0 {
                        self.lfo_am = self.lfo_cnt & 0x3f;
                    } else {
                        self.lfo_am = self.lfo_cnt ^ 0x3f;
                    }
                    self.lfo_am <<= 1;
                }
                1 => {
                    self.eg_quotient = self.eg_quotient.wrapping_add(1);
                    self.eg_quotient %= 3;
                    self.eg_cycle = 0;
                    self.eg_cycle_stop = 1;
                    self.eg_shift = 0;
                    self.eg_timer_inc |= (self.eg_quotient >> 1) as u8;
                    self.eg_timer = self.eg_timer.wrapping_add(self.eg_timer_inc as u16);
                    self.eg_timer_inc = (self.eg_timer >> 12) as u8;
                    self.eg_timer &= 0xfff;
                }
                2 => {
                    self.pg_read = self.pg_phase[21] & 0x3ff;
                    self.eg_read[1] = self.eg_out[0] as u32;
                }
                13 => {
                    self.eg_cycle = 0;
                    self.eg_cycle_stop = 1;
                    self.eg_shift = 0;
                    self.eg_timer = self.eg_timer.wrapping_add(self.eg_timer_inc as u16);
                    self.eg_timer_inc = (self.eg_timer >> 12) as u8;
                    self.eg_timer &= 0xfff;
                }
                23 => self.lfo_inc |= 1,
                _ => {}
            }
            // The counter is never above 12 here: steps 1 and 13 clear it.
            let eg_cycle = self.eg_cycle & 0x0f;
            self.eg_timer &= !((self.mode_test_21[5] as u16) << eg_cycle);
            if ((self.eg_timer >> eg_cycle) | (self.pin_test_in & self.eg_custom_timer) as u16) & self.eg_cycle_stop as u16 != 0 {
                self.eg_shift = self.eg_cycle;
                self.eg_cycle_stop = 0;
            }
            if fast && s != 0 {
                // The steps up to the next of 0 and 13 look at one bit of
                // the timer each, from bit 1, for the lowest that is set.
                let last = if s == 1 { 11 } else { 10 };
                let bits = self.eg_timer & ((2 << last) - 2);
                if self.eg_cycle_stop != 0 && bits != 0 {
                    self.eg_shift = bits.trailing_zeros() as u8;
                    self.eg_cycle_stop = 0;
                }
                self.eg_cycle = last;
            }
        } else if s == 23 {
            // What the steps from 2 leave of what was read at step 2.
            self.lfo_inc = 1;
            self.pg_read = 0;
            self.eg_read[1] = 0;
        }

        if !fast {
            self.do_io();

            self.do_timer_a(s);
            self.do_timer_b(s);
        }
        if keys {
            self.key_on(s);
        }

        let out = self.ch_output(s, fast);
        self.ch_generate(s, fast);

        self.fm_prepare(s);
        self.fm_generate(s, fast);

        self.phase_generate(s, fast);
        // The increment is the same as the last time round unless
        // something it is made from has changed.
        if (self.pg_dirty >> s) & 1 != 0 {
            if fast && s != 0 {
                self.prepare_fnum(s - 1);
            }
            self.phase_calc_increment(s);
        }

        // The C's `OPN2_EnvelopeADSR`: the slot of two steps back.
        let slot = (s + 22) % 24;
        if !fast || s >= 22 {
            self.eg_read[0] = self.eg_read_inc as u32;
            self.eg_read_inc = (self.eg_inc > 0) as u8;
        }
        // A frozen slot with no increment stays as it is.
        let frozen = (self.eg_frozen >> slot) & 1 != 0;
        if fast && (2..22).contains(&s) {
            // The middle steps of a whole sample do not keep what one step
            // works out for the next two: the increment is worked out here,
            // from what has not changed since, and only if there can be one.
            if !frozen || self.eg_quotient == 2 {
                let (eg_rate, eg_ksv) = self.eg_rate_ksv(slot, self.kcode_of(slot));
                let (eg_inc, eg_ratemax) = self.eg_increment(eg_rate, eg_ksv);
                if !frozen || eg_inc != 0 {
                    self.envelope_adsr(slot, self.sl[slot], self.tl[slot], eg_inc, eg_ratemax);
                }
            }
        } else if !frozen || self.eg_inc != 0 {
            let (sl, tl) = if fast { (self.sl[slot], self.tl[slot]) } else { (self.eg_sl[1], self.eg_tl[1]) };
            self.envelope_adsr(slot, sl, tl, self.eg_inc, self.eg_ratemax);
        }
        self.envelope_generate(s, fast);
        // A frozen slot has no SSG-EG, and what this would set is 0 already.
        if (self.eg_frozen >> s) & 1 == 0 {
            self.envelope_ssg_eg(s);
        }
        // A whole sample needs this on its first step, for the slot before
        // it, and on its last four, to leave what single steps would.
        if !fast || s == 0 || s >= 20 {
            self.envelope_prepare(s, fast);
        }

        if !fast || s == 23 {
            self.prepare_fnum(s);
        }

        // With no test bit the LFO's counter moves on step 23 alone, and
        // is looked at once after that.
        if !fast || s == 0 || s == 23 {
            self.update_lfo();
        }
        if !fast {
            self.do_reg_write(s);
            self.cycles = (s + 1) % 24;

            if self.status_time != 0 {
                self.status_time -= 1;
            }
            if self.settle != 0 {
                self.settle -= 1;
            }
        }

        out
    }

    /// Six steps of a whole sample, from step `FROM`, for
    /// [`Ym2612::clock_sample`]: each adds what it gave to `sum`. Six to a
    /// function, so that which operator and channel a step works on is known
    /// when the program is built.
    #[inline(never)]
    fn step_of_sample<const FROM: usize>(&mut self, mut sum: [i32; 2], keys: bool) -> [i32; 2] {
        let [left, right] = self.step(FROM, true, keys);
        sum[0] += left as i32;
        sum[1] += right as i32;
        let [left, right] = self.step(FROM + 1, true, keys);
        sum[0] += left as i32;
        sum[1] += right as i32;
        let [left, right] = self.step(FROM + 2, true, keys);
        sum[0] += left as i32;
        sum[1] += right as i32;
        let [left, right] = self.step(FROM + 3, true, keys);
        sum[0] += left as i32;
        sum[1] += right as i32;
        let [left, right] = self.step(FROM + 4, true, keys);
        sum[0] += left as i32;
        sum[1] += right as i32;
        let [left, right] = self.step(FROM + 5, true, keys);
        sum[0] += left as i32;
        sum[1] += right as i32;
        sum
    }

    /// One step of the chip: the C's `OPN2_Clock`. Six of the chip's own
    /// clock ticks (42 master clocks on a Genesis); 24 steps make one
    /// sample.
    ///
    /// Returns what the two output pins hold for this step, left and then
    /// right, as the C's `buffer[0]` and `buffer[1]`. The chip gives one
    /// channel at a time, each for four steps, so a sample is the sum of 24
    /// steps. A step of a YM3438 is from -256 to 255. A step of a YM2612 is
    /// from -768 to 768: three times as much, with the ladder's offset.
    #[inline]
    pub fn clock(&mut self) -> [i16; 2] {
        // The step is never above 23.
        self.step(self.cycles % 24, false, true)
    }

    /// 24 steps, and the sum of what each gave, left and then right: the
    /// same as 24 calls of [`Ym2612::clock`] added up, in every case, and
    /// the chip is left as they would leave it.
    ///
    /// It is several times quicker than they are when the chip is at the
    /// first step of a sample, the last write has had a step to be taken
    /// in, the last write to a register from 0x30 up (or of the channel 3
    /// mode) was 18 steps ago or more, and no test bit is set. Otherwise it
    /// runs the 24 single steps. Nothing can be written or read between
    /// its steps, so it is for a sample with no port access in it.
    pub fn clock_sample(&mut self) -> [i32; 2] {
        let mut sum = [0i32; 2];
        let pending = self.write_fm_data != 0 && self.data != (self.write_data & 0xff) as u8;
        if self.cycles != 0 || self.settle != 0 || self.test != 0 || (self.write_a | self.write_d) & 1 != 0 || pending {
            for _ in 0..24 {
                let [left, right] = self.clock();
                sum[0] += left as i32;
                sum[1] += right as i32;
            }
            return sum;
        }
        // With nothing written the write lines only count the busy time
        // down, and once that is over they stay as they are.
        for _ in 0..24 {
            let moving = self.write_a | self.write_d | self.write_busy;
            self.do_io();
            if moving == 0 {
                break;
            }
        }
        // The timers move on steps 1 and 2, and for as long after as an
        // overflow takes to go through.
        for s in 0..24 {
            self.do_timer_a(s);
            self.do_timer_b(s);
            if s > 2 && (self.timer_a_overflow | self.timer_a_load_latch | self.timer_a_reset | self.timer_b_overflow | self.timer_b_load_latch | self.timer_b_reset) == 0 {
                break;
            }
        }
        self.status_time = self.status_time.saturating_sub(24);
        // Whether the C's `OPN2_KeyOn` would change anything: a key not yet
        // latched, a key-on write not yet in its channel, or a CSM key-on
        // (which the timer has set by now if it is going to).
        let channel = self.mode_kon_channel as usize;
        let keys = self.mode_kon != self.eg_kon_latch
            || self.eg_kon_csm != [0; 24]
            || self.mode_kon_csm != 0
            || (channel < 6 && [self.mode_kon[channel], self.mode_kon[channel + 12], self.mode_kon[channel + 6], self.mode_kon[channel + 18]] != self.mode_kon_operator);
        sum = self.step_of_sample::<0>(sum, keys);
        sum = self.step_of_sample::<6>(sum, keys);
        sum = self.step_of_sample::<12>(sum, keys);
        self.step_of_sample::<18>(sum, keys)
    }

    /// A write to one of the four ports: the C's `OPN2_Write`. Ports 0 and
    /// 2 take an address, for the first and the second half of the
    /// registers, and ports 1 and 3 take data. The chip acts on it in the
    /// steps that follow.
    #[inline]
    pub fn write(&mut self, port: u8, data: u8) {
        let port = port as u16 & 3;
        self.write_data = ((port << 7) & 0x100) | data as u16;
        if port & 1 != 0 {
            // Data
            self.write_d |= 1;
        } else {
            // Address
            self.write_a |= 1;
        }
    }

    /// The level on the test pin: the C's `OPN2_SetTestPin`.
    pub fn set_test_pin(&mut self, value: bool) {
        self.pin_test_in = value as u8;
    }

    /// What the chip puts on the test pin: the C's `OPN2_ReadTestPin`.
    pub fn test_pin(&self) -> bool {
        if self.mode_test_2c[7] == 0 {
            return false;
        }
        self.cycles == 23
    }

    #[cfg(test)]
    pub fn timer_a_runs(&self) -> bool {
        self.timer_a_load != 0
    }

    /// The interrupt pin, which either timer's flag holds: the C's `OPN2_ReadIRQPin`.
    #[inline]
    pub fn irq(&self) -> bool {
        (self.timer_a_overflow_flag | self.timer_b_overflow_flag) != 0
    }

    /// A read of one of the four ports: the C's `OPN2_Read`. The status has
    /// the busy flag in bit 7 and the two timers' flags in bits 1 and 0. A
    /// port that gives no status gives the last one read, until that fades.
    pub fn read(&mut self, port: u8) -> u8 {
        let chip_type = self.model.flags();
        if (port & 3) == 0 || chip_type & MODE_READMODE != 0 {
            if self.mode_test_21[6] != 0 {
                // Read test data
                let slot = (self.cycles + 18) % 24;
                let mut testdata = (((self.pg_read & 0x01) << 15) | ((self.eg_read[(self.mode_test_21[0] & 1) as usize] & 0x01) << 14)) as u16;
                if self.mode_test_2c[4] != 0 {
                    testdata |= self.ch_read as u16 & 0x1ff;
                } else {
                    testdata |= self.fm_out[slot] as u16 & 0x3fff;
                }
                if self.mode_test_21[7] != 0 {
                    self.status = (testdata & 0xff) as u8;
                } else {
                    self.status = (testdata >> 8) as u8;
                }
            } else {
                self.status = (self.busy << 7) | (self.timer_b_overflow_flag << 1) | self.timer_a_overflow_flag;
            }
            if chip_type & MODE_YM2612 != 0 {
                self.status_time = 300000;
            } else {
                self.status_time = 40000000;
            }
        }
        if self.status_time != 0 {
            return self.status;
        }
        0
    }

    /// Writes the whole chip but which chip it is: the console decides
    /// that, and a state does not change it.
    pub fn save_state(&self, w: &mut StateWriter) {
        w.section(*b"MYM2", 1);
        let mut copy = self.clone();
        // A writer never fails.
        let _ = copy.fields(&mut Save(w));
    }

    /// Reads what [`Ym2612::save_state`] wrote. A state that was cut short
    /// leaves the chip as it was.
    pub fn load_state(&mut self, r: &mut StateReader) -> Result<(), StateError> {
        let version = r.section(*b"MYM2")?;
        if version != 1 {
            return Err(StateError::UnsupportedVersion { section: *b"MYM2", version });
        }
        let mut chip = self.clone();
        chip.fields(&mut Load(r))?;
        // What is used to pick from a table or as a count to shift by is
        // kept inside what the chip itself could have put there, so a
        // damaged state can make wrong sound but can't stop the program.
        chip.cycles %= 24;
        chip.write_busy_cnt &= 0x1f;
        chip.timer_b_subcnt &= 0x0f;
        chip.lfo_freq &= 0x07;
        chip.pg_block &= 0x07;
        chip.eg_cycle &= 0x0f;
        chip.eg_shift &= 0x0f;
        chip.eg_shift_lock &= 0x1f;
        chip.eg_timer &= 0xfff;
        chip.eg_timer_low_lock &= 0x03;
        chip.eg_quotient %= 3;
        chip.eg_rate &= 0x1f;
        chip.eg_ksv &= 0x1f;
        chip.eg_inc = chip.eg_inc.min(4);
        chip.timer_a_cnt &= 0x3ff;
        chip.timer_a_reg &= 0x3ff;
        chip.timer_b_cnt &= 0xff;
        chip.timer_b_reg &= 0xff;
        chip.dacdata &= 0x1ff;
        for i in 0..24 {
            chip.eg_state[i] &= 0x03;
            chip.eg_level[i] &= 0x3ff;
            chip.eg_out[i] &= 0x3ff;
            chip.pg_inc[i] &= 0xfffff;
            chip.pg_phase[i] &= 0xfffff;
            chip.fm_out[i] = chip.fm_out[i].clamp(-0x2000, 0x1fff);
            chip.ks[i] &= 0x03;
            chip.ar[i] &= 0x1f;
            chip.dr[i] &= 0x1f;
            chip.sr[i] &= 0x1f;
            chip.rr[i] &= 0x0f;
            chip.sl[i] &= 0x1f;
            chip.tl[i] &= 0x7f;
            chip.dt[i] &= 0x07;
            chip.multi[i] &= 0x1f;
            chip.ssg_eg[i] &= 0x0f;
        }
        for i in 0..6 {
            chip.fnum[i] &= 0x7ff;
            chip.fnum_3ch[i] &= 0x7ff;
            chip.block[i] &= 0x07;
            chip.block_3ch[i] &= 0x07;
            chip.kcode[i] &= 0x1f;
            chip.kcode_3ch[i] &= 0x1f;
            chip.connect[i] &= 0x07;
            chip.fb[i] &= 0x07;
            chip.ams[i] &= 0x03;
            chip.pms[i] &= 0x07;
            chip.ch_acc[i] = chip.ch_acc[i].clamp(-256, 255);
            chip.ch_out[i] = chip.ch_out[i].clamp(-256, 255);
            chip.fm_op2[i] = chip.fm_op2[i].clamp(-0x2000, 0x1fff);
            chip.fm_op1[i] = chip.fm_op1[i].map(|v| v.clamp(-0x2000, 0x1fff));
        }
        chip.ch_lock = chip.ch_lock.clamp(-256, 255);
        chip.pg_fnum &= 0x7ff;
        chip.pg_kcode &= 0x1f;
        chip.eg_sl = chip.eg_sl.map(|v| v & 0x1f);
        chip.eg_tl = chip.eg_tl.map(|v| v & 0x7f);
        chip.eg_lfo_am &= 0x7f;
        chip.lfo_am &= 0x7e;
        chip.mode_test_21 = chip.mode_test_21.map(|v| v & 1);
        chip.mode_test_2c = chip.mode_test_2c.map(|v| v & 1);
        chip.busy &= 1;
        if chip.mode_kon_channel > 5 {
            chip.mode_kon_channel = 0xff;
        }
        chip.timer_a_overflow_flag &= 1;
        chip.timer_b_overflow_flag &= 1;
        chip.derive();
        *self = chip;
        Ok(())
    }

    /// Every field a state holds, in the state's order, given to `f` to
    /// write or to read. One list for both, so they can't come apart.
    fn fields(&mut self, f: &mut impl Field) -> Result<(), StateError> {
        let mut cycles = self.cycles as u8;
        f.u8s(std::slice::from_mut(&mut cycles))?;
        self.cycles = cycles as usize;
        f.i16s(&mut [&mut self.mol, &mut self.mor, &mut self.ch_lock, &mut self.ch_read, &mut self.dacdata])?;
        f.u16s(&mut [
            &mut self.write_data,
            &mut self.write_fm_mode_a,
            &mut self.address,
            &mut self.pg_fnum,
            &mut self.eg_timer,
            &mut self.eg_quotient,
            &mut self.timer_a_cnt,
            &mut self.timer_a_reg,
            &mut self.timer_b_cnt,
            &mut self.timer_b_reg,
        ])?;
        f.u32s(&mut [&mut self.pg_read, &mut self.status_time])?;
        for v in [
            &mut self.write_a,
            &mut self.write_d,
            &mut self.write_a_en,
            &mut self.write_d_en,
            &mut self.write_busy,
            &mut self.write_busy_cnt,
            &mut self.write_fm_address,
            &mut self.write_fm_data,
            &mut self.data,
            &mut self.pin_test_in,
            &mut self.busy,
            &mut self.lfo_en,
            &mut self.lfo_freq,
            &mut self.lfo_pm,
            &mut self.lfo_am,
            &mut self.lfo_cnt,
            &mut self.lfo_inc,
            &mut self.lfo_quotient,
            &mut self.pg_block,
            &mut self.pg_kcode,
            &mut self.eg_cycle,
            &mut self.eg_cycle_stop,
            &mut self.eg_shift,
            &mut self.eg_shift_lock,
            &mut self.eg_timer_low_lock,
            &mut self.eg_timer_inc,
            &mut self.eg_custom_timer,
            &mut self.eg_rate,
            &mut self.eg_ksv,
            &mut self.eg_inc,
            &mut self.eg_ratemax,
            &mut self.eg_lfo_am,
            &mut self.eg_read_inc,
            &mut self.ch_lock_l,
            &mut self.ch_lock_r,
            &mut self.timer_a_load_lock,
            &mut self.timer_a_load,
            &mut self.timer_a_enable,
            &mut self.timer_a_reset,
            &mut self.timer_a_load_latch,
            &mut self.timer_a_overflow_flag,
            &mut self.timer_a_overflow,
            &mut self.timer_b_subcnt,
            &mut self.timer_b_load_lock,
            &mut self.timer_b_load,
            &mut self.timer_b_enable,
            &mut self.timer_b_reset,
            &mut self.timer_b_load_latch,
            &mut self.timer_b_overflow_flag,
            &mut self.timer_b_overflow,
            &mut self.mode_ch3,
            &mut self.mode_kon_channel,
            &mut self.mode_csm,
            &mut self.mode_kon_csm,
            &mut self.dacen,
            &mut self.reg_a4,
            &mut self.reg_ac,
            &mut self.status,
        ] {
            f.u8s(std::slice::from_mut(v))?;
        }
        f.u8s(&mut self.eg_sl)?;
        f.u8s(&mut self.eg_tl)?;
        f.u8s(&mut self.mode_test_21)?;
        f.u8s(&mut self.mode_test_2c)?;
        f.u8s(&mut self.mode_kon_operator)?;
        for v in [
            &mut self.pg_reset,
            &mut self.eg_state,
            &mut self.eg_kon,
            &mut self.eg_kon_csm,
            &mut self.eg_kon_latch,
            &mut self.eg_ssg_enable,
            &mut self.eg_ssg_pgrst_latch,
            &mut self.eg_ssg_repeat_latch,
            &mut self.eg_ssg_hold_up_latch,
            &mut self.eg_ssg_dir,
            &mut self.eg_ssg_inv,
            &mut self.mode_kon,
            &mut self.ks,
            &mut self.ar,
            &mut self.sr,
            &mut self.dt,
            &mut self.multi,
            &mut self.sl,
            &mut self.rr,
            &mut self.dr,
            &mut self.am,
            &mut self.tl,
            &mut self.ssg_eg,
        ] {
            f.u8s(v)?;
        }
        for v in [
            &mut self.block,
            &mut self.kcode,
            &mut self.block_3ch,
            &mut self.kcode_3ch,
            &mut self.connect,
            &mut self.fb,
            &mut self.pan_l,
            &mut self.pan_r,
            &mut self.ams,
            &mut self.pms,
        ] {
            f.u8s(v)?;
        }
        for v in self.pg_inc.iter_mut().chain(&mut self.pg_phase).chain(&mut self.eg_read) {
            f.u32s(&mut [v])?;
        }
        for v in self.eg_level.iter_mut().chain(&mut self.eg_out).chain(&mut self.fm_mod).chain(&mut self.fnum).chain(&mut self.fnum_3ch) {
            f.u16s(&mut [v])?;
        }
        for v in self.fm_op1.iter_mut().flatten().chain(&mut self.fm_op2).chain(&mut self.fm_out).chain(&mut self.ch_acc).chain(&mut self.ch_out) {
            f.i16s(&mut [v])?;
        }
        Ok(())
    }
}

/// What [`Ym2612::fields`] gives each field to: a writer or a reader.
trait Field {
    fn u8s(&mut self, v: &mut [u8]) -> Result<(), StateError>;
    fn u16s(&mut self, v: &mut [&mut u16]) -> Result<(), StateError>;
    fn u32s(&mut self, v: &mut [&mut u32]) -> Result<(), StateError>;
    fn i16s(&mut self, v: &mut [&mut i16]) -> Result<(), StateError>;
}

struct Save<'a>(&'a mut StateWriter);

impl Field for Save<'_> {
    fn u8s(&mut self, v: &mut [u8]) -> Result<(), StateError> {
        self.0.bytes(v);
        Ok(())
    }
    fn u16s(&mut self, v: &mut [&mut u16]) -> Result<(), StateError> {
        v.iter().for_each(|v| self.0.u16(**v));
        Ok(())
    }
    fn u32s(&mut self, v: &mut [&mut u32]) -> Result<(), StateError> {
        v.iter().for_each(|v| self.0.u32(**v));
        Ok(())
    }
    fn i16s(&mut self, v: &mut [&mut i16]) -> Result<(), StateError> {
        v.iter().for_each(|v| self.0.u16(**v as u16));
        Ok(())
    }
}

struct Load<'a, 'b>(&'a mut StateReader<'b>);

impl Field for Load<'_, '_> {
    fn u8s(&mut self, v: &mut [u8]) -> Result<(), StateError> {
        self.0.bytes_into(v)
    }
    fn u16s(&mut self, v: &mut [&mut u16]) -> Result<(), StateError> {
        v.iter_mut().try_for_each(|v| self.0.u16().map(|read| **v = read))
    }
    fn u32s(&mut self, v: &mut [&mut u32]) -> Result<(), StateError> {
        v.iter_mut().try_for_each(|v| self.0.u32().map(|read| **v = read))
    }
    fn i16s(&mut self, v: &mut [&mut i16]) -> Result<(), StateError> {
        v.iter_mut().try_for_each(|v| self.0.u16().map(|read| **v = read as i16))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A chip with a count of what came out of it: each side's sum, and a
    /// hash of every step (FNV-1a, a step's left and then right as 16 bits).
    /// The numbers the tests expect are what the original C gave for the
    /// same writes.
    struct Run {
        chip: Ym2612,
        steps: u32,
        sums: [i64; 2],
        hash: u64,
    }

    impl Run {
        fn new(model: Model) -> Run {
            Run { chip: Ym2612::new(model), steps: 0, sums: [0; 2], hash: 0xcbf2_9ce4_8422_2325 }
        }

        fn clock(&mut self, steps: u32) {
            for _ in 0..steps {
                let out = self.chip.clock();
                for (sum, v) in self.sums.iter_mut().zip(out) {
                    *sum += v as i64;
                    self.hash = (self.hash ^ v as u16 as u64).wrapping_mul(0x0000_0100_0000_01b3);
                }
            }
            self.steps += steps;
        }

        /// A register written as a program does it: the address, two steps,
        /// the data, and 30 steps for the chip to take it.
        fn reg(&mut self, part: u8, reg: u8, value: u8) {
            self.chip.write(part * 2, reg);
            self.clock(2);
            self.chip.write(part * 2 + 1, value);
            self.clock(30);
        }

        /// The steps, sums and hash since the last call.
        fn mark(&mut self) -> (u32, [i64; 2], u64) {
            let mark = (self.steps, self.sums, self.hash);
            *self = Run { chip: self.chip.clone(), ..Run::new(Model::Ym2612) };
            mark
        }

        /// How many steps until the interrupt pin goes high.
        fn steps_to_irq(&mut self, limit: u32) -> Option<u32> {
            (1..=limit).find(|_| {
                self.clock(1);
                self.chip.irq()
            })
        }
    }

    /// The piano of Sega's own sound driver manual, without its frequency.
    const PIANO: [(u8, u8); 25] = [
        (0x30, 0x71), (0x34, 0x0d), (0x38, 0x33), (0x3c, 0x01), (0x40, 0x23), (0x44, 0x2d), (0x48, 0x26), (0x4c, 0x00), (0x50, 0x5f),
        (0x54, 0x99), (0x58, 0x5f), (0x5c, 0x94), (0x60, 0x05), (0x64, 0x05), (0x68, 0x05), (0x6c, 0x07), (0x70, 0x02), (0x74, 0x02),
        (0x78, 0x02), (0x7c, 0x02), (0x80, 0x11), (0x84, 0x11), (0x88, 0x11), (0x8c, 0xa6), (0xb0, 0x32),
    ];

    /// The piano on channel 1 on both sides, and on channel 6 on the left alone.
    fn piano(run: &mut Run) {
        for (part, offset, pan, a4, a0) in [(0, 0, 0xc0, 0x22, 0x69), (1, 2, 0x80, 0x23, 0x9c)] {
            for (reg, value) in PIANO {
                run.reg(part, reg + offset, value);
            }
            run.reg(part, 0xb4 + offset, pan);
            run.reg(part, 0xa4 + offset, a4);
            run.reg(part, 0xa0 + offset, a0);
        }
        run.reg(0, 0x28, 0xf0);
        run.reg(0, 0x28, 0xf6);
    }

    #[test]
    fn reset_state() {
        for (model, silence) in [(Model::Ym2612, 3), (Model::Ym3438, 0)] {
            let mut chip = Ym2612::new(model);
            assert_eq!(chip.model(), model);
            assert!(!chip.irq() && !chip.test_pin());
            assert_eq!(chip.read(0), 0);
            // Nothing sounds; a YM2612's ladder still gives its offset.
            for _ in 0..48 {
                assert_eq!(chip.clock(), [silence; 2]);
            }
            // A reset undoes everything but the model.
            let mut run = Run::new(model);
            run.clock(48);
            let fresh = state(&run.chip);
            piano(&mut run);
            run.chip.set_test_pin(true);
            run.chip.reset();
            run.clock(48);
            assert!(state(&run.chip) == fresh);
            assert_eq!(run.chip.model(), model);
        }
        assert_eq!(Ym2612::default().model(), Model::Ym2612);
    }

    #[test]
    fn a_note_is_what_the_c_gives() {
        let expected = [
            (Model::Ym2612, [5568, 5568], 0xe951_bffd_a4c6_efa5_u64, [-5622, 31182], 0x0f49_807e_9589_31d9_u64, [-7755, -8544], 0xf8f3_c28a_daa3_6f18_u64),
            (Model::Ym3438, [0, 0], 0x27e4_e4dd_4523_0525, [-56622, -18279], 0x7157_63c9_1290_47b4, [-22785, -23121], 0x32d4_5894_bf6f_d6e7),
        ];
        for (model, quiet, quiet_hash, held, held_hash, released, released_hash) in expected {
            let mut run = Run::new(model);
            run.clock(24);
            run.mark();
            piano(&mut run);
            // The envelopes have not come up by the time the keys are down.
            assert_eq!(run.mark(), (1856, quiet, quiet_hash), "{model:?}");
            run.clock(24 * 1000);
            assert_eq!(run.mark(), (24000, held, held_hash), "{model:?}");
            run.reg(0, 0x28, 0x00);
            run.reg(0, 0x28, 0x06);
            run.clock(24 * 300);
            assert_eq!(run.mark(), (7264, released, released_hash), "{model:?}");
        }
    }

    #[test]
    fn timers_set_their_flags_when_they_overflow() {
        for model in [Model::Ym2612, Model::Ym3438] {
            // Timer A two short of its end.
            let mut run = Run::new(model);
            run.reg(0, 0x24, 0xff);
            run.reg(0, 0x25, 0x02);
            run.reg(0, 0x27, 0x05);
            assert_eq!(run.steps_to_irq(100), Some(27));
            assert_eq!(run.chip.read(0), 0x01);

            // Timer A from 0: 1,024 samples. Loaded but not enabled, it sets no flag.
            let mut run = Run::new(model);
            run.reg(0, 0x27, 0x01);
            assert_eq!(run.steps_to_irq(24 * 1100), None);
            assert_eq!(run.chip.read(0), 0x00);
            let mut run = Run::new(model);
            run.reg(0, 0x27, 0x05);
            assert_eq!(run.steps_to_irq(26000), Some(24571));
            // The reset bit clears the flag.
            run.reg(0, 0x27, 0x10);
            assert!(!run.chip.irq());

            // Timer B one short of its end, and from 0: 256 times 16 samples.
            let mut run = Run::new(model);
            run.reg(0, 0x26, 0xff);
            run.reg(0, 0x27, 0x0a);
            assert_eq!(run.steps_to_irq(900), Some(299));
            assert_eq!(run.chip.read(0), 0x02);
            let mut run = Run::new(model);
            run.reg(0, 0x27, 0x0a);
            assert_eq!(run.steps_to_irq(99000), Some(98251));
        }
    }

    #[test]
    fn busy_for_32_steps_after_data() {
        for model in [Model::Ym2612, Model::Ym3438] {
            let mut chip = Ym2612::new(model);
            chip.write(0, 0x30);
            chip.clock();
            chip.clock();
            // An address does not make it busy.
            assert_eq!(chip.read(0), 0x00);
            chip.write(1, 0x01);
            let busy: Vec<bool> = (0..50)
                .map(|_| {
                    chip.clock();
                    chip.read(0) == 0x80
                })
                .collect();
            let expected: Vec<bool> = (0..50).map(|i| (1..33).contains(&i)).collect();
            assert_eq!(busy, expected);
        }
    }

    #[test]
    fn status_ports_and_the_fade() {
        let flagged = |model| {
            let mut run = Run::new(model);
            run.reg(0, 0x24, 0xff);
            run.reg(0, 0x25, 0x03);
            run.reg(0, 0x27, 0x05);
            run.clock(100);
            run
        };
        // A YM2612 gives its status on port 0 alone. The others give the
        // last one read there, for 300,000 steps.
        let mut run = flagged(Model::Ym2612);
        assert_eq!([1, 2, 3].map(|port| run.chip.read(port)), [0, 0, 0]);
        assert_eq!(run.chip.read(0), 0x01);
        assert_eq!(run.chip.read(1), 0x01);
        run.clock(299_999);
        assert_eq!(run.chip.read(1), 0x01);
        run.clock(1);
        assert_eq!(run.chip.read(1), 0x00);
        // A YM3438 gives it on all four.
        let mut run = flagged(Model::Ym3438);
        assert_eq!([1, 2, 3, 0].map(|port| run.chip.read(port)), [1, 1, 1, 1]);
        run.clock(300_000);
        assert_eq!(run.chip.read(3), 0x01);
    }

    #[test]
    fn dac_levels() {
        // A sample's sum with the DAC at its lowest, just under the middle, the middle, and its highest.
        for (model, levels) in [(Model::Ym2612, [-717, 45, 72, 834]), (Model::Ym3438, [-768, -6, 0, 762])] {
            let mut run = Run::new(model);
            run.reg(0, 0x2b, 0x80);
            for (value, level) in [0x00, 0x7f, 0x80, 0xff].into_iter().zip(levels) {
                run.reg(0, 0x2a, value);
                run.clock(16);
                run.mark();
                run.clock(24);
                assert_eq!(run.mark().1, [level; 2], "{model:?} {value:#04x}");
            }
            // Channel 6's panning is the DAC's: on the right alone, the left is as if silent.
            run.reg(1, 0xb6, 0x40);
            run.clock(16);
            run.mark();
            run.clock(24);
            assert_eq!(run.mark().1, [levels[2], levels[3]]);
            // Disabled, channel 6 is the FM channel again, which is silent.
            run.reg(0, 0x2b, 0x00);
            run.clock(16);
            run.mark();
            run.clock(24);
            assert_eq!(run.mark().1, [levels[2]; 2]);
        }
    }

    /// Two chips given the same writes: one runs 24 single steps where the
    /// other runs a whole sample. Their sums and their states must agree.
    #[test]
    fn a_whole_sample_is_24_steps() {
        for model in [Model::Ym2612, Model::Ym3438] {
            let mut a = Run::new(model);
            let mut b = Run::new(model);
            let mut seed = 0x9e37_79b9_u32;
            let mut random = |n: u32| {
                seed ^= seed << 13;
                seed ^= seed >> 17;
                seed ^= seed << 5;
                seed % n
            };
            for run in [&mut a, &mut b] {
                piano(run);
                // The LFO, both timers, CSM, SSG-EG on one operator, and the DAC.
                for (reg, value) in [(0x22, 0x0f), (0xb4, 0xf7), (0x60, 0x85), (0x24, 0xf8), (0x26, 0xfc), (0x27, 0x8f), (0x98, 0x0e), (0x2b, 0x80)] {
                    run.reg(0, reg, value);
                }
            }
            for sample in 0..6000 {
                let event = random(40);
                // Some steps into the sample, then a write, as a game would.
                let before = if event < 6 { random(25) } else { 0 };
                let operator = random(16) as u8;
                for run in [&mut a, &mut b] {
                    run.clock(before);
                    match event {
                        0 | 1 => run.reg(0, 0x28, [0x00, 0xf0, 0x30, 0xf2][sample % 4]),
                        2 => run.reg(sample as u8 & 1, 0x40 + operator, sample as u8 & 0x7f),
                        3 => run.reg(0, 0xa4, 0x10 + (sample as u8 & 0x1f)),
                        // A write still on its way in when the sample starts.
                        4 => run.chip.write(sample as u8 & 3, sample as u8),
                        5 => run.reg(0, 0x2a, sample as u8),
                        _ => {}
                    }
                    run.mark();
                }
                a.clock(24);
                let whole = b.chip.clock_sample();
                assert_eq!(a.mark().1, whole.map(i64::from), "{model:?} sample {sample}");
                assert_eq!((a.chip.read(0), a.chip.irq()), (b.chip.read(0), b.chip.irq()), "{model:?} sample {sample}");
                if sample % 16 == 0 || event < 6 {
                    assert!(state(&a.chip) == state(&b.chip), "{model:?} sample {sample}");
                }
            }
            assert!(state(&a.chip) == state(&b.chip));
        }
    }

    fn state(chip: &Ym2612) -> Vec<u8> {
        let mut w = StateWriter::new();
        chip.save_state(&mut w);
        w.into_bytes()
    }

    #[test]
    fn save_and_load_mid_note() {
        for model in [Model::Ym2612, Model::Ym3438] {
            let mut a = Run::new(model);
            piano(&mut a);
            a.reg(0, 0x22, 0x0b);
            a.reg(0, 0x26, 0xf0);
            a.reg(0, 0x27, 0x4f);
            a.reg(0, 0x2a, 0x35);
            // Stopped mid sample, with a write the chip has not taken yet.
            a.clock(24 * 700 + 7);
            a.chip.write(2, 0x4a);
            a.chip.clock();
            a.chip.write(3, 0x10);
            let saved = state(&a.chip);

            let mut b = Run::new(model);
            b.reg(0, 0x2b, 0x80);
            b.clock(13);
            b.chip.load_state(&mut StateReader::new(&saved)).unwrap();
            assert!(state(&b.chip) == saved);
            a.mark();
            b.mark();
            for run in [&mut a, &mut b] {
                run.clock(24 * 400);
                run.reg(0, 0x28, 0x00);
                run.clock(24 * 400);
            }
            assert_eq!(a.mark(), b.mark());
            assert_eq!((a.chip.read(0), a.chip.irq()), (b.chip.read(0), b.chip.irq()));
            assert!(state(&a.chip) == state(&b.chip));

            // A state cut short is refused and changes nothing; so is another section's.
            let before = state(&b.chip);
            assert_eq!(b.chip.load_state(&mut StateReader::new(&saved[..saved.len() - 1])), Err(StateError::UnexpectedEof));
            assert!(matches!(b.chip.load_state(&mut StateReader::new(b"MVDP\x01\x00")), Err(StateError::BadMagic { .. })));
            assert!(state(&b.chip) == before);

            // The model is not in the state.
            let mut other = Ym2612::new(if model == Model::Ym2612 { Model::Ym3438 } else { Model::Ym2612 });
            other.load_state(&mut StateReader::new(&saved)).unwrap();
            assert_ne!(other.model(), model);
        }
    }

    #[test]
    fn a_damaged_state_does_not_stop_the_program() {
        let len = state(&Ym2612::new(Model::Ym2612)).len();
        let mut seed = 0x2545_f491_u32;
        for round in 0..40 {
            let mut bytes = b"MYM2\x01\x00".to_vec();
            bytes.extend((6..len).map(|_| {
                seed ^= seed << 13;
                seed ^= seed >> 17;
                seed ^= seed << 5;
                if round == 0 { 0xff } else { seed as u8 }
            }));
            let mut chip = Ym2612::new(if round & 1 == 0 { Model::Ym2612 } else { Model::Ym3438 });
            chip.load_state(&mut StateReader::new(&bytes)).unwrap();
            for step in 0..24 * 200 {
                if step % 97 == 0 {
                    chip.write((step / 97) as u8 & 3, seed as u8);
                    chip.read(step as u8 & 3);
                }
                chip.clock();
            }
            for _ in 0..200 {
                chip.clock_sample();
            }
        }
    }

    /// Runs a script of events and writes what the chip gave, to be
    /// compared with the same script run on the original C.
    ///
    /// The script is the file named by `YM2612_SCRIPT`, the output goes to
    /// the file named by `YM2612_OUT`, and `YM2612_MODEL` is `2612` or
    /// `3438`. An event is a byte and what follows it: 0 and a 32-bit
    /// little-endian count, that many steps; 1, a port and a value, a
    /// write; 2 and a port, a read; 3 and a level, the test pin set; 4, a
    /// reset; 5, the interrupt pin read; 6, the test pin read. Each step
    /// writes its left and right as 16 bits, little-endian, and each read
    /// writes a byte.
    #[test]
    #[ignore = "needs a script; for comparing with the original C"]
    fn script() {
        use std::io::Write;
        let var = |name: &str| std::env::var(name).unwrap_or_else(|_| panic!("{name} is not set"));
        let script = std::fs::read(var("YM2612_SCRIPT")).unwrap();
        let mut out = std::io::BufWriter::new(std::fs::File::create(var("YM2612_OUT")).unwrap());
        let mut chip = Ym2612::new(if var("YM2612_MODEL") == "3438" { Model::Ym3438 } else { Model::Ym2612 });
        let mut events = script.iter().copied();
        let mut next = || events.next();
        while let Some(event) = next() {
            let mut arg = || next().expect("the script ends inside an event");
            match event {
                0 => {
                    for _ in 0..u32::from_le_bytes([arg(), arg(), arg(), arg()]) {
                        let [left, right] = chip.clock();
                        out.write_all(&left.to_le_bytes()).unwrap();
                        out.write_all(&right.to_le_bytes()).unwrap();
                    }
                }
                1 => {
                    let port = arg();
                    chip.write(port, arg());
                }
                2 => out.write_all(&[chip.read(arg())]).unwrap(),
                3 => chip.set_test_pin(arg() & 1 != 0),
                4 => chip.reset(),
                5 => out.write_all(&[chip.irq() as u8]).unwrap(),
                6 => out.write_all(&[chip.test_pin() as u8]).unwrap(),
                _ => panic!("event {event} is not one"),
            }
        }
        out.flush().unwrap();
    }

    #[test]
    #[ignore = "a speed measurement, not a check"]
    fn speed() {
        for model in [Model::Ym2612, Model::Ym3438] {
            let mut run = Run::new(model);
            // The piano on all six channels.
            for (part, offset) in [(0, 0), (0, 1), (0, 2), (1, 0), (1, 1), (1, 2)] {
                for (reg, value) in PIANO {
                    run.reg(part, reg + offset, value);
                }
                run.reg(part, 0xb4 + offset, 0xc0);
                run.reg(part, 0xa4 + offset, 0x22 + offset);
                run.reg(part, 0xa0 + offset, 0x69 + part * 0x30);
                run.reg(0, 0x28, 0xf0 | (part * 4 + offset));
            }
            let steps = 20_000_000u32;
            let start = std::time::Instant::now();
            let mut sum = 0i64;
            for _ in 0..steps {
                let [left, right] = run.chip.clock();
                sum += left as i64 + right as i64;
            }
            let seconds = start.elapsed().as_secs_f64();
            println!("{model:?}: {:.1} million steps a second (sum {sum})", steps as f64 / seconds / 1e6);
            // The same in whole samples, from the start of one: the steps so
            // far are 8 past a sample.
            run.clock(16);
            let start = std::time::Instant::now();
            let mut sum = 0i64;
            for _ in 0..steps / 24 {
                let [left, right] = run.chip.clock_sample();
                sum += left as i64 + right as i64;
            }
            let seconds = start.elapsed().as_secs_f64();
            println!("{model:?}: {:.1} million steps a second in whole samples (sum {sum})", (steps / 24 * 24) as f64 / seconds / 1e6);
        }
    }
}
