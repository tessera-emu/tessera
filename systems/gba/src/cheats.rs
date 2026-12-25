//! Cheat codes: GameShark (v1 and v2, also sold as Action Replay), Pro
//! Action Replay v3, CodeBreaker, and plain `address:value` lines.
//!
//! A cheat is several lines that belong together: one line can say how the
//! next is read, a condition covers the lines after it, and each cheat has
//! its own encryption, which a line of it can change. So a cheat is read
//! whole ([`parse`]) into a list of steps, and the steps run once a frame
//! ([`Cheat::run`]).
//!
//! What each code means, the ciphers and their tables, and how the steps
//! run follow mGBA (`src/gba/cheats.c`, `src/gba/cheats/gameshark.c`,
//! `parv3.c`, `codebreaker.c` and `src/core/cheats.c`; © Jeffrey Pfau,
//! MPL-2.0), which this was written from. Left out, as there: the codes
//! the list under [`parse`] names. Different from mGBA: a "master code"
//! is read and does nothing, because the steps run at the end of every
//! frame and not where the game is hooked; and a code that waits for the
//! cheat device's own button never fires, there being no such button.

/// What a step does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Op {
    Assign,
    /// Through the pointer at the address.
    Indirect,
    And,
    Add,
    Or,
    IfEq,
    IfNe,
    IfLt,
    IfGt,
    IfLe,
    IfGe,
    IfUlt,
    IfUgt,
    IfAnd,
    IfNand,
    IfButton,
    Never,
}

/// One step of a cheat.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Step {
    pub op: Op,
    /// Bytes: 1, 2 or 4. Anything else and the step does nothing.
    pub width: u8,
    pub address: u32,
    pub operand: u32,
    /// For a write, how many times; for a condition, how many steps after
    /// it are skipped when it's false.
    pub repeat: u32,
    /// For a condition with an "else": how many steps that part has.
    pub negative_repeat: u32,
    /// Added to the address and the operand after each time.
    pub address_offset: u32,
    pub operand_offset: u32,
}

impl Step {
    fn new(op: Op, width: u8, address: u32, operand: u32) -> Self {
        Self { op, width, address, operand, repeat: 1, negative_repeat: 0, address_offset: 0, operand_offset: 0 }
    }
}

/// A change to the cartridge's ROM.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Patch {
    pub address: u32,
    pub width: u8,
    pub value: u32,
}

/// A cheat, read.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Cheat {
    pub steps: Vec<Step>,
    pub patches: Vec<Patch>,
}

/// The memory a cheat reads and writes.
pub trait Memory {
    fn read(&mut self, address: u32, width: u8) -> u32;
    fn write(&mut self, address: u32, width: u8, value: u32);
}

impl Cheat {
    /// Run the steps once.
    pub fn run(&self, memory: &mut impl Memory) {
        let (mut i, mut else_at, mut end_at) = (0, 0, 0);
        while i < self.steps.len() {
            let step = self.steps[i];
            let (mut address, mut operand) = (step.address, step.operand);
            let mut condition = true;
            let (mut covered, mut otherwise) = (0, 0);
            let mut times = step.repeat;
            while times > 0 {
                times -= 1;
                let mut value = None;
                let mut test = |met: bool| {
                    condition = met;
                    covered = step.repeat as usize;
                    otherwise = step.negative_repeat as usize;
                };
                let w = step.width;
                match step.op {
                    Op::Assign => value = Some(operand),
                    Op::Indirect => {
                        address = memory.read(address, 4).wrapping_add(step.address_offset);
                        value = Some(operand);
                    }
                    Op::And => value = Some(memory.read(address, w) & operand),
                    Op::Add => value = Some(memory.read(address, w).wrapping_add(operand)),
                    Op::Or => value = Some(memory.read(address, w) | operand),
                    Op::IfEq => test(memory.read(address, w) == operand),
                    Op::IfNe => test(memory.read(address, w) != operand),
                    Op::IfLt => test((memory.read(address, w) as i32) < operand as i32),
                    Op::IfGt => test(memory.read(address, w) as i32 > operand as i32),
                    Op::IfLe => test(memory.read(address, w) as i32 <= operand as i32),
                    Op::IfGe => test(memory.read(address, w) as i32 >= operand as i32),
                    Op::IfUlt => test(memory.read(address, w) < operand),
                    Op::IfUgt => test(memory.read(address, w) > operand),
                    Op::IfAnd => test(memory.read(address, w) & operand != 0),
                    Op::IfNand => test(memory.read(address, w) & operand == 0),
                    Op::IfButton | Op::Never => test(false),
                }
                if let Some(value) = value {
                    memory.write(address, w, value);
                } else {
                    // A condition is looked at once.
                    times = 0;
                }
                address = address.wrapping_add(step.address_offset);
                operand = operand.wrapping_add(step.operand_offset);
            }
            // The end of a "then" part with an "else" after it: over it.
            if else_at != 0 && i == else_at {
                i = end_at;
                end_at = 0;
            }
            if covered > 0 && !condition {
                i += covered;
            } else if otherwise > 0 {
                else_at = i + covered;
                end_at = else_at + otherwise;
            }
            i += 1;
        }
    }
}

// ---- The ciphers ----

const GS_SEEDS: [u32; 4] = [0x09F4_FBBD, 0x9681_884A, 0x3520_27E9, 0xF3DE_E5A7];
const PAR_SEEDS: [u32; 4] = [0x7AA9_648F, 0x7FAE_6994, 0xC0EF_AAD5, 0x4271_2C57];

/// GameShark's and Action Replay's cipher, TEA with their keys.
fn decrypt(seeds: &[u32; 4], mut op1: u32, mut op2: u32) -> (u32, u32) {
    let mut sum: u32 = 0xC6EF_3720;
    for _ in 0..32 {
        let mix = |v: u32, a: u32, b: u32| (v << 4).wrapping_add(a) ^ v.wrapping_add(sum) ^ (v >> 5).wrapping_add(b);
        op2 = op2.wrapping_sub(mix(op1, seeds[2], seeds[3]));
        op1 = op1.wrapping_sub(mix(op2, seeds[0], seeds[1]));
        sum = sum.wrapping_sub(0x9E37_79B9);
    }
    (op1, op2)
}

/// New keys, from a `DEADFACE` line.
fn reseed(seeds: &mut [u32; 4], params: u32, t1: &[u8; 256], t2: &[u8; 256]) {
    let (s0, s1) = ((params >> 8) as usize, (params & 0xFF) as usize);
    for (y, seed) in seeds.iter_mut().enumerate() {
        for x in 0..4 {
            let z = t1[(s0 + x) & 0xFF].wrapping_add(t2[(s1 + y) & 0xFF]);
            *seed = *seed << 8 | z as u32;
        }
    }
}

#[rustfmt::skip]
const GS_T1: [u8; 256] = [
    0x31, 0x1C, 0x23, 0xE5, 0x89, 0x8E, 0xA1, 0x37, 0x74, 0x6D, 0x67, 0xFC, 0x1F, 0xC0, 0xB1, 0x94,
    0x3B, 0x05, 0x56, 0x86, 0x00, 0x24, 0xF0, 0x17, 0x72, 0xA2, 0x3D, 0x1B, 0xE3, 0x17, 0xC5, 0x0B,
    0xB9, 0xE2, 0xBD, 0x58, 0x71, 0x1B, 0x2C, 0xFF, 0xE4, 0xC9, 0x4C, 0x5E, 0xC9, 0x55, 0x33, 0x45,
    0x7C, 0x3F, 0xB2, 0x51, 0xFE, 0x10, 0x7E, 0x75, 0x3C, 0x90, 0x8D, 0xDA, 0x94, 0x38, 0xC3, 0xE9,
    0x95, 0xEA, 0xCE, 0xA6, 0x06, 0xE0, 0x4F, 0x3F, 0x2A, 0xE3, 0x3A, 0xE4, 0x43, 0xBD, 0x7F, 0xDA,
    0x55, 0xF0, 0xEA, 0xCB, 0x2C, 0xA8, 0x47, 0x61, 0xA0, 0xEF, 0xCB, 0x13, 0x18, 0x20, 0xAF, 0x3E,
    0x4D, 0x9E, 0x1E, 0x77, 0x51, 0xC5, 0x51, 0x20, 0xCF, 0x21, 0xF9, 0x39, 0x94, 0xDE, 0xDD, 0x79,
    0x4E, 0x80, 0xC4, 0x9D, 0x94, 0xD5, 0x95, 0x01, 0x27, 0x27, 0xBD, 0x6D, 0x78, 0xB5, 0xD1, 0x31,
    0x6A, 0x65, 0x74, 0x74, 0x58, 0xB3, 0x7C, 0xC9, 0x5A, 0xED, 0x50, 0x03, 0xC4, 0xA2, 0x94, 0x4B,
    0xF0, 0x58, 0x09, 0x6F, 0x3E, 0x7D, 0xAE, 0x7D, 0x58, 0xA0, 0x2C, 0x91, 0xBB, 0xE1, 0x70, 0xEB,
    0x73, 0xA6, 0x9A, 0x44, 0x25, 0x90, 0x16, 0x62, 0x53, 0xAE, 0x08, 0xEB, 0xDC, 0xF0, 0xEE, 0x77,
    0xC2, 0xDE, 0x81, 0xE8, 0x30, 0x89, 0xDB, 0xFE, 0xBC, 0xC2, 0xDF, 0x26, 0xE9, 0x8B, 0xD6, 0x93,
    0xF0, 0xCB, 0x56, 0x90, 0xC0, 0x46, 0x68, 0x15, 0x43, 0xCB, 0xE9, 0x98, 0xE3, 0xAF, 0x31, 0x25,
    0x4D, 0x7B, 0xF3, 0xB1, 0x74, 0xE2, 0x64, 0xAC, 0xD9, 0xF6, 0xA0, 0xD5, 0x0B, 0x9B, 0x49, 0x52,
    0x69, 0x3B, 0x71, 0x00, 0x2F, 0xBB, 0xBA, 0x08, 0xB1, 0xAE, 0xBB, 0xB3, 0xE1, 0xC9, 0xA6, 0x7F,
    0x17, 0x97, 0x28, 0x72, 0x12, 0x6E, 0x91, 0xAE, 0x3A, 0xA2, 0x35, 0x46, 0x27, 0xF8, 0x12, 0x50,
];

#[rustfmt::skip]
const GS_T2: [u8; 256] = [
    0xD8, 0x65, 0x04, 0xC2, 0x65, 0xD5, 0xB0, 0x0C, 0xDF, 0x9D, 0xF0, 0xC3, 0x9A, 0x17, 0xC9, 0xA6,
    0xE1, 0xAC, 0x0D, 0x14, 0x2F, 0x3C, 0x2C, 0x87, 0xA2, 0xBF, 0x4D, 0x5F, 0xAC, 0x2D, 0x9D, 0xE1,
    0x0C, 0x9C, 0xE7, 0x7F, 0xFC, 0xA8, 0x66, 0x59, 0xAC, 0x18, 0xD7, 0x05, 0xF0, 0xBF, 0xD1, 0x8B,
    0x35, 0x9F, 0x59, 0xB4, 0xBA, 0x55, 0xB2, 0x85, 0xFD, 0xB1, 0x72, 0x06, 0x73, 0xA4, 0xDB, 0x48,
    0x7B, 0x5F, 0x67, 0xA5, 0x95, 0xB9, 0xA5, 0x4A, 0xCF, 0xD1, 0x44, 0xF3, 0x81, 0xF5, 0x6D, 0xF6,
    0x3A, 0xC3, 0x57, 0x83, 0xFA, 0x8E, 0x15, 0x2A, 0xA2, 0x04, 0xB2, 0x9D, 0xA8, 0x0D, 0x7F, 0xB8,
    0x0F, 0xF6, 0xAC, 0xBE, 0x97, 0xCE, 0x16, 0xE6, 0x31, 0x10, 0x60, 0x16, 0xB5, 0x83, 0x45, 0xEE,
    0xD7, 0x5F, 0x2C, 0x08, 0x58, 0xB1, 0xFD, 0x7E, 0x79, 0x00, 0x34, 0xAD, 0xB5, 0x31, 0x34, 0x39,
    0xAF, 0xA8, 0xDD, 0x52, 0x6A, 0xB0, 0x60, 0x35, 0xB8, 0x1D, 0x52, 0xF5, 0xF5, 0x30, 0x00, 0x7B,
    0xF4, 0xBA, 0x03, 0xCB, 0x3A, 0x84, 0x14, 0x8A, 0x6A, 0xEF, 0x21, 0xBD, 0x01, 0xD8, 0xA0, 0xD4,
    0x43, 0xBE, 0x23, 0xE7, 0x76, 0x27, 0x2C, 0x3F, 0x4D, 0x3F, 0x43, 0x18, 0xA7, 0xC3, 0x47, 0xA5,
    0x7A, 0x1D, 0x02, 0x55, 0x09, 0xD1, 0xFF, 0x55, 0x5E, 0x17, 0xA0, 0x56, 0xF4, 0xC9, 0x6B, 0x90,
    0xB4, 0x80, 0xA5, 0x07, 0x22, 0xFB, 0x22, 0x0D, 0xD9, 0xC0, 0x5B, 0x08, 0x35, 0x05, 0xC1, 0x75,
    0x4F, 0xD0, 0x51, 0x2D, 0x2E, 0x5E, 0x69, 0xE7, 0x3B, 0xC2, 0xDA, 0xFF, 0xF6, 0xCE, 0x3E, 0x76,
    0xE8, 0x36, 0x8C, 0x39, 0xD8, 0xF3, 0xE9, 0xA6, 0x42, 0xE6, 0xC1, 0x4C, 0x05, 0xBE, 0x17, 0xF2,
    0x5C, 0x1B, 0x19, 0xDB, 0x0F, 0xF3, 0xF8, 0x49, 0xEB, 0x36, 0xF6, 0x40, 0x6F, 0xAD, 0xC1, 0x8C,
];

#[rustfmt::skip]
const PAR_T1: [u8; 256] = [
    0xD0, 0xFF, 0xBA, 0xE5, 0xC1, 0xC7, 0xDB, 0x5B, 0x16, 0xE3, 0x6E, 0x26, 0x62, 0x31, 0x2E, 0x2A,
    0xD1, 0xBB, 0x4A, 0xE6, 0xAE, 0x2F, 0x0A, 0x90, 0x29, 0x90, 0xB6, 0x67, 0x58, 0x2A, 0xB4, 0x45,
    0x7B, 0xCB, 0xF0, 0x73, 0x84, 0x30, 0x81, 0xC2, 0xD7, 0xBE, 0x89, 0xD7, 0x4E, 0x73, 0x5C, 0xC7,
    0x80, 0x1B, 0xE5, 0xE4, 0x43, 0xC7, 0x46, 0xD6, 0x6F, 0x7B, 0xBF, 0xED, 0xE5, 0x27, 0xD1, 0xB5,
    0xD0, 0xD8, 0xA3, 0xCB, 0x2B, 0x30, 0xA4, 0xF0, 0x84, 0x14, 0x72, 0x5C, 0xFF, 0xA4, 0xFB, 0x54,
    0x9D, 0x70, 0xE2, 0xFF, 0xBE, 0xE8, 0x24, 0x76, 0xE5, 0x15, 0xFB, 0x1A, 0xBC, 0x87, 0x02, 0x2A,
    0x58, 0x8F, 0x9A, 0x95, 0xBD, 0xAE, 0x8D, 0x0C, 0xA5, 0x4C, 0xF2, 0x5C, 0x7D, 0xAD, 0x51, 0xFB,
    0xB1, 0x22, 0x07, 0xE0, 0x29, 0x7C, 0xEB, 0x98, 0x14, 0xC6, 0x31, 0x97, 0xE4, 0x34, 0x8F, 0xCC,
    0x99, 0x56, 0x9F, 0x78, 0x43, 0x91, 0x85, 0x3F, 0xC2, 0xD0, 0xD1, 0x80, 0xD1, 0x77, 0xA7, 0xE2,
    0x43, 0x99, 0x1D, 0x2F, 0x8B, 0x6A, 0xE4, 0x66, 0x82, 0xF7, 0x2B, 0x0B, 0x65, 0x14, 0xC0, 0xC2,
    0x1D, 0x96, 0x78, 0x1C, 0xC4, 0xC3, 0xD2, 0xB1, 0x64, 0x07, 0xD7, 0x6F, 0x02, 0xE9, 0x44, 0x31,
    0xDB, 0x3C, 0xEB, 0x93, 0xED, 0x9A, 0x57, 0x05, 0xB9, 0x0E, 0xAF, 0x1F, 0x48, 0x11, 0xDC, 0x35,
    0x6C, 0xB8, 0xEE, 0x2A, 0x48, 0x2B, 0xBC, 0x89, 0x12, 0x59, 0xCB, 0xD1, 0x18, 0xEA, 0x72, 0x11,
    0x01, 0x75, 0x3B, 0xB5, 0x56, 0xF4, 0x8B, 0xA0, 0x41, 0x75, 0x86, 0x7B, 0x94, 0x12, 0x2D, 0x4C,
    0x0C, 0x22, 0xC9, 0x4A, 0xD8, 0xB1, 0x8D, 0xF0, 0x55, 0x2E, 0x77, 0x50, 0x1C, 0x64, 0x77, 0xAA,
    0x3E, 0xAC, 0xD3, 0x3D, 0xCE, 0x60, 0xCA, 0x5D, 0xA0, 0x92, 0x78, 0xC6, 0x51, 0xFE, 0xF9, 0x30,
];

#[rustfmt::skip]
const PAR_T2: [u8; 256] = [
    0xAA, 0xAF, 0xF0, 0x72, 0x90, 0xF7, 0x71, 0x27, 0x06, 0x11, 0xEB, 0x9C, 0x37, 0x12, 0x72, 0xAA,
    0x65, 0xBC, 0x0D, 0x4A, 0x76, 0xF6, 0x5C, 0xAA, 0xB0, 0x7A, 0x7D, 0x81, 0xC1, 0xCE, 0x2F, 0x9F,
    0x02, 0x75, 0x38, 0xC8, 0xFC, 0x66, 0x05, 0xC2, 0x2C, 0xBD, 0x91, 0xAD, 0x03, 0xB1, 0x88, 0x93,
    0x31, 0xC6, 0xAB, 0x40, 0x23, 0x43, 0x76, 0x54, 0xCA, 0xE7, 0x00, 0x96, 0x9F, 0xD8, 0x24, 0x8B,
    0xE4, 0xDC, 0xDE, 0x48, 0x2C, 0xCB, 0xF7, 0x84, 0x1D, 0x45, 0xE5, 0xF1, 0x75, 0xA0, 0xED, 0xCD,
    0x4B, 0x24, 0x8A, 0xB3, 0x98, 0x7B, 0x12, 0xB8, 0xF5, 0x63, 0x97, 0xB3, 0xA6, 0xA6, 0x0B, 0xDC,
    0xD8, 0x4C, 0xA8, 0x99, 0x27, 0x0F, 0x8F, 0x94, 0x63, 0x0F, 0xB0, 0x11, 0x94, 0xC7, 0xE9, 0x7F,
    0x3B, 0x40, 0x72, 0x4C, 0xDB, 0x84, 0x78, 0xFE, 0xB8, 0x56, 0x08, 0x80, 0xDF, 0x20, 0x2F, 0xB9,
    0x66, 0x2D, 0x60, 0x63, 0xF5, 0x18, 0x15, 0x1B, 0x86, 0x85, 0xB9, 0xB4, 0x68, 0x0E, 0xC6, 0xD1,
    0x8A, 0x81, 0x2B, 0xB3, 0xF6, 0x48, 0xF0, 0x4F, 0x9C, 0x28, 0x1C, 0xA4, 0x51, 0x2F, 0xD7, 0x4B,
    0x17, 0xE7, 0xCC, 0x50, 0x9F, 0xD0, 0xD1, 0x40, 0x0C, 0x0D, 0xCA, 0x83, 0xFA, 0x5E, 0xCA, 0xEC,
    0xBF, 0x4E, 0x7C, 0x8F, 0xF0, 0xAE, 0xC2, 0xD3, 0x28, 0x41, 0x9B, 0xC8, 0x04, 0xB9, 0x4A, 0xBA,
    0x72, 0xE2, 0xB5, 0x06, 0x2C, 0x1E, 0x0B, 0x2C, 0x7F, 0x11, 0xA9, 0x26, 0x51, 0x9D, 0x3F, 0xF8,
    0x62, 0x11, 0x2E, 0x89, 0xD2, 0x9D, 0x35, 0xB1, 0xE4, 0x0A, 0x4D, 0x93, 0x01, 0xA7, 0xD1, 0x2D,
    0x00, 0x87, 0xE2, 0x2D, 0xA4, 0xE9, 0x0A, 0x06, 0x66, 0xF8, 0x1F, 0x44, 0x75, 0xB5, 0x6B, 0x1C,
    0xFC, 0x31, 0x09, 0x48, 0xA3, 0xFF, 0x92, 0x12, 0x58, 0xE9, 0xFA, 0xAE, 0x4F, 0xE2, 0xB4, 0xCC,
];

/// CodeBreaker's cipher, set up by a cheat's `9` line.
#[derive(Clone)]
struct CodeBreaker {
    master: u32,
    seeds: [u32; 4],
    table: [u8; 48],
    rng: u32,
}

impl CodeBreaker {
    fn rand(&mut self) -> u32 {
        let next = |s: u32| s.wrapping_mul(0x41C6_4E6D).wrapping_add(0x3039);
        let roll = next(self.rng);
        let roll2 = next(roll);
        let roll3 = next(roll2);
        self.rng = roll3;
        (roll << 14 & 0xC000_0000) | (roll2 >> 1 & 0x3FFF_8000) | (roll3 >> 16 & 0x7FFF)
    }

    /// A place in the table: the next number, brought under 48 by a long
    /// division done the device's way.
    fn swap_index(&mut self) -> usize {
        let mut roll = self.rand();
        let mut count: u32 = 0x30;
        if roll == count {
            roll = 0;
        }
        if roll < count {
            return roll as usize;
        }
        let mut bit: u32 = 1;
        while count < 0x1000_0000 && count < roll {
            count <<= 4;
            bit <<= 4;
        }
        while count < 0x8000_0000 && count < roll {
            count <<= 1;
            bit <<= 1;
        }
        let mut mask;
        loop {
            mask = 0;
            if roll >= count {
                roll -= count;
            }
            for n in 1..4 {
                if roll >= count >> n {
                    roll -= count >> n;
                    mask |= bit.rotate_right(n);
                }
            }
            if roll == 0 || bit >> 4 == 0 {
                break;
            }
            bit >>= 4;
            count >>= 4;
        }
        mask &= 0xE000_0000;
        if mask == 0 || bit & 7 == 0 {
            return roll as usize;
        }
        for n in (1..4).rev() {
            if mask & bit.rotate_right(n) != 0 {
                roll += count >> n;
            }
        }
        roll as usize
    }

    fn reseed(&mut self, op1: u32, op2: u16) {
        self.rng = (op2 as u32 & 0xFF) ^ 0x1111;
        self.table = std::array::from_fn(|i| i as u8);
        for _ in 0..0x50 {
            let (x, y) = (self.swap_index(), self.swap_index());
            self.table.swap(x % 48, y % 48);
        }
        self.rng = 0x4EFA_D1C3;
        for _ in 0..(op1 >> 24 & 0xF) {
            self.rng = self.rand();
        }
        self.seeds[2] = self.rand();
        self.seeds[3] = self.rand();
        self.rng = (op2 as u32 >> 8) ^ 0xF254;
        for _ in 0..(op2 >> 8) {
            self.rng = self.rand();
        }
        self.seeds[0] = self.rand();
        self.seeds[1] = self.rand();
        self.master = op1;
    }

    fn decrypt(&self, op1: u32, op2: u16) -> (u32, u16) {
        let load = |op1: u32, op2: u16| {
            let (a, b) = (op1.to_be_bytes(), op2.to_be_bytes());
            [a[0], a[1], a[2], a[3], b[0], b[1]]
        };
        let store = |b: [u8; 6]| (u32::from_be_bytes([b[0], b[1], b[2], b[3]]), u16::from_be_bytes([b[4], b[5]]));
        let mut b = load(op1, op2);
        for i in (0..48).rev() {
            let (off_x, bit_x) = (i >> 3, i & 7);
            let (off_y, bit_y) = ((self.table[i] >> 3) as usize, self.table[i] & 7);
            let x = b[off_x] >> bit_x & 1;
            let y = b[off_y] >> bit_y & 1;
            b[off_x] = b[off_x] & !(1 << bit_x) | y << bit_x;
            b[off_y] = b[off_y] & !(1 << bit_y) | x << bit_y;
        }
        let (op1, op2) = store(b);
        let mut b = load(op1 ^ self.seeds[0], op2 ^ self.seeds[1] as u16);
        let m = self.master;
        for i in 0..5 {
            b[i] ^= (m >> 8) as u8 ^ b[i + 1];
        }
        b[5] ^= (m >> 8) as u8;
        for i in (1..6).rev() {
            b[i] ^= m as u8 ^ b[i - 1];
        }
        b[0] ^= m as u8;
        let (op1, op2) = store(b);
        (op1 ^ self.seeds[2], op2 ^ self.seeds[3] as u16)
    }
}

// ---- Telling GameShark from Action Replay ----

/// How likely an address is one a cheat would name.
fn real_address(address: u32) -> i32 {
    let offset = address & 0x00FF_FFFF;
    let within = |size: u32, inside: i32, outside: i32| if offset > size { outside } else { inside };
    match address >> 24 {
        0x0 => -0x80,
        0x2 => within(0x4_0000, 0x20, -0x40),
        0x3 => within(0x8000, 0x20, -0x40),
        0x4 => within(0x400, 0x10, -0x80),
        0x5 | 0x7 => within(0x400, -0x8, -0x80),
        0x6 => within(0x1_8000, -0x8, -0x80),
        0x8..=0xD => -0x8,
        0xE | 0xF => within(0x1_0000, -0x8, -0x80),
        _ => -0xC0,
    }
}

fn gameshark_score(op1: u32, op2: u32) -> i32 {
    if op2 == 0x001D_C0DE {
        return 0x100;
    }
    let address = op1 & 0x0FFF_FFFF;
    let unless = |bits: u32| if bits != 0 { 0x10 } else { 0x20 };
    match op1 >> 28 {
        0x0 => unless(op2 & 0xFFFF_FF00) + real_address(address),
        0x1 => unless(op2 & 0xFFFF_0000) + real_address(address),
        0x2 => 0x20 + real_address(address),
        0x6 => unless(op2 & 0xCFFF_0000),
        0x8 => 0x10,
        0xD => unless(op2 & 0xFFCF_0000) + real_address(address),
        0xE => unless(op1 & 0x0F00_0000) + real_address(op2),
        0xF => unless(op2 & 0xFFFF_0000),
        _ => -0x40,
    }
}

fn par_address(x: u32) -> u32 {
    (x & 0xF_FFFF) | (x << 4 & 0x0F00_0000)
}

fn par_score(op1: u32, op2: u32) -> i32 {
    if op2 == 0x001D_C0DE || (op1 == 0xDEAD_FACE && op2 & 0xFFFF_0000 == 0) {
        return 0x100;
    }
    if op1 == 0 {
        return 0x40
            + match op2 >> 24 & 0xFE {
                0x80 | 0x82 | 0x84 => real_address(par_address(op2)),
                0x18 | 0x1A | 0x1C | 0x1E => 0,
                0x00 | 0x08 | 0x10 | 0x12 | 0x14 | 0x40 | 0x60 => {
                    if op2 & 0x0100_0000 != 0 {
                        -0x40
                    } else {
                        0
                    }
                }
                _ => -0x40,
            };
    }
    // In bits here, as mGBA scores it.
    let width = (op1 & 0x0600_0000) >> 22;
    let too_wide = |op2: u32| if op2 & !((1u32 << width) - 1) != 0 { -0x10 } else { 0 };
    if op1 & 0x3800_0000 != 0 {
        if width >= 24 {
            return 0;
        }
        return 0x20 + too_wide(op2);
    }
    match op1 >> 30 {
        3 => 0x20,
        _ if op1 & 0x0100_0000 != 0 => 0,
        2 => 0x20 + too_wide(op2) + real_address(par_address(op1)),
        _ => 0x20 + real_address(par_address(op1)),
    }
}

// ---- Reading a cheat ----

#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    GameShark { encrypted: bool },
    ActionReplay { encrypted: bool },
}

struct Reader {
    cheat: Cheat,
    kind: Option<Kind>,
    gs_seeds: [u32; 4],
    par_seeds: [u32; 4],
    cb: CodeBreaker,
    /// The step the next line finishes.
    unfinished: Option<usize>,
    /// Addresses a GameShark list still has to come.
    list_left: u32,
    /// The ROM patch whose value the next line is.
    patch_waits: bool,
    /// The condition an Action Replay block began with.
    block: Option<usize>,
}

fn mask(width: u8) -> u32 {
    match width {
        1 => 0xFF,
        2 => 0xFFFF,
        _ => 0xFFFF_FFFF,
    }
}

const ROM: u32 = 0x0800_0000;
const UNSUPPORTED: &str = "This kind of code isn't supported";

impl Reader {
    fn push(&mut self, step: Step) -> usize {
        self.cheat.steps.push(step);
        self.cheat.steps.len() - 1
    }

    fn gameshark(&mut self, op1: u32, op2: u32) -> Result<(), String> {
        if let Some(head) = self.unfinished {
            // A list's addresses, two to a line.
            let operand = self.cheat.steps[head].operand;
            for address in [op1, op2] {
                if self.list_left > 0 {
                    self.push(Step::new(Op::Assign, 4, address, operand));
                    self.list_left -= 1;
                }
            }
            if self.list_left == 0 {
                self.unfinished = None;
            }
            return Ok(());
        }
        let address = op1 & 0x0FFF_FFFF;
        match op1 >> 28 {
            0x0 => _ = self.push(Step::new(Op::Assign, 1, address, op2)),
            0x1 => _ = self.push(Step::new(Op::Assign, 2, address, op2)),
            0x2 => _ = self.push(Step::new(Op::Assign, 4, address, op2)),
            0x3 => {
                self.list_left = (op1 & 0xFFFF).saturating_sub(1);
                self.unfinished = Some(self.push(Step::new(Op::Assign, 4, op2, op2)));
            }
            0x6 => self.cheat.patches.push(Patch { address: ROM | (op1 & 0xFF_FFFF) << 1, width: 2, value: op2 }),
            0x8 => {
                let width = match op1 & 0x00F0_0000 {
                    0x0010_0000 => 1,
                    0x0020_0000 => 2,
                    _ => return Err(UNSUPPORTED.into()),
                };
                self.push(Step::new(Op::IfButton, 0, 0, 0));
                self.push(Step::new(Op::Assign, width, op1 & 0x0F0F_FFFF, op2));
            }
            0xD if op1 == 0xDEAD_FACE => reseed(&mut self.gs_seeds, op2, &GS_T1, &GS_T2),
            0xD => {
                let op = match op2 >> 20 {
                    0 => Op::IfEq,
                    1 => Op::IfNe,
                    2 => Op::IfLe,
                    3 => Op::IfGe,
                    _ => return Err(UNSUPPORTED.into()),
                };
                self.push(Step::new(op, 2, address, op2 & 0xFFFF));
            }
            0xE => {
                let at = self.push(Step::new(Op::IfEq, 2, op2 & 0x0FFF_FFFF, op1 & 0xFFFF));
                self.cheat.steps[at].repeat = op1 >> 16 & 0xFF;
            }
            // The master code.
            0xF => {}
            _ => return Err(UNSUPPORTED.into()),
        }
        Ok(())
    }

    fn end_block(&mut self) {
        if let Some(at) = self.block.take() {
            let size = (self.cheat.steps.len() - at - 1) as u32;
            let head = &mut self.cheat.steps[at];
            if head.repeat != 0 {
                head.negative_repeat = size - head.repeat;
            } else {
                head.repeat = size;
            }
        }
    }

    fn action_replay(&mut self, op1: u32, op2: u32) -> Result<(), String> {
        if std::mem::take(&mut self.patch_waits) {
            self.cheat.patches.last_mut().expect("a patch waits").value = op1;
            return Ok(());
        }
        if let Some(at) = self.unfinished.take() {
            let after_button = at > 0 && self.cheat.steps[at - 1].op == Op::IfButton;
            let step = &mut self.cheat.steps[at];
            step.operand = op1 & mask(step.width);
            if !after_button {
                step.operand_offset = op2 >> 24;
                step.repeat = op2 >> 16 & 0xFF;
                step.address_offset = (op2 & 0xFFFF) * step.width as u32;
            }
            return Ok(());
        }
        if op2 == 0x001D_C0DE {
            return Ok(());
        }
        if op1 == 0 {
            return self.action_replay_other(op2);
        }
        if op1 == 0xDEAD_FACE {
            reseed(&mut self.par_seeds, op2, &PAR_T1, &PAR_T2);
            return Ok(());
        }
        if op1 >> 24 == 0xC4 {
            // The master code.
            return Ok(());
        }
        let width = 1u8 << (op1 >> 25 & 3);
        let address = par_address(op1);
        if op1 & 0x3800_0000 != 0 {
            let op = match op1 >> 27 & 7 {
                1 => Op::IfEq,
                2 => Op::IfNe,
                3 => Op::IfLt,
                4 => Op::IfGt,
                5 => Op::IfUlt,
                6 => Op::IfUgt,
                _ => Op::IfAnd,
            };
            let mut step = Step::new(op, width, address, op2 & mask(width));
            if width > 4 {
                (step.op, step.width) = (Op::Never, 0);
            }
            match op1 >> 30 {
                0 => step.repeat = 1,
                1 => step.repeat = 2,
                2 => {
                    self.end_block();
                    step.repeat = 0;
                    self.block = Some(self.cheat.steps.len());
                }
                _ => return Err(UNSUPPORTED.into()),
            }
            self.push(step);
            return Ok(());
        }
        let mut step = Step::new(Op::Assign, width, address, op2 & mask(width));
        match op1 >> 30 {
            0 => {
                step.address_offset = width as u32;
                if width < 4 {
                    step.repeat = (op2 >> (width * 8)) + 1;
                }
            }
            1 => {
                step.op = Op::Indirect;
                if width < 4 {
                    step.address_offset = (op2 >> (width * 8)) * width as u32;
                }
            }
            2 => step.op = Op::Add,
            _ => {
                step.width = (op1 >> 24 & 1) as u8 + 1;
                step.address = 0x0400_0000 | (op1 & 0x00FF_FFFF);
                step.operand = op2 & mask(step.width);
            }
        }
        if op1 & 0x0100_0000 != 0 && op1 & 0xFE00_0000 != 0xC600_0000 {
            return Err(UNSUPPORTED.into());
        }
        self.push(step);
        Ok(())
    }

    /// Action Replay's codes that begin with eight zeros.
    fn action_replay_other(&mut self, op2: u32) -> Result<(), String> {
        let value_next = |reader: &mut Self, width: u8| {
            let at = reader.push(Step::new(Op::Assign, width, par_address(op2), 0));
            reader.unfinished = Some(at);
        };
        match op2 >> 24 {
            0x08 => return Err(UNSUPPORTED.into()),
            kind @ (0x10 | 0x12 | 0x14) => {
                self.push(Step::new(Op::IfButton, 0, 0, 0));
                value_next(self, 1 << ((kind - 0x10) / 2));
            }
            0x18 | 0x1A | 0x1C | 0x1E => {
                self.cheat.patches.push(Patch { address: ROM | (op2 & 0xFF_FFFF) << 1, width: 2, value: 0 });
                self.patch_waits = true;
            }
            0x40 | 0x60 if self.block.is_none() => return Err("This code ends a condition that no code began".into()),
            0x40 => self.end_block(),
            0x60 => {
                let at = self.block.expect("a block is open");
                self.cheat.steps[at].repeat = (self.cheat.steps.len() - at - 1) as u32;
            }
            kind @ (0x80 | 0x82 | 0x84) => value_next(self, 1 << ((kind - 0x80) / 2)),
            _ => {}
        }
        Ok(())
    }

    fn codebreaker(&mut self, op1: u32, op2: u16) -> Result<(), String> {
        let (op1, op2) = if self.cb.master != 0 { self.cb.decrypt(op1, op2) } else { (op1, op2) };
        if let Some(at) = self.unfinished.take() {
            let step = &mut self.cheat.steps[at];
            step.repeat = op1 & 0xFFFF;
            step.address_offset = op2 as u32;
            step.operand_offset = op1 >> 16;
            return Ok(());
        }
        let address = op1 & 0x0FFF_FFFF;
        let step = |op, width| Step::new(op, width, address, op2 as u32);
        match op1 >> 28 {
            // The game's id, and the master code.
            0x0 | 0x1 => {}
            0x2 => _ = self.push(step(Op::Or, 2)),
            0x3 => _ = self.push(step(Op::Assign, 1)),
            0x4 => self.unfinished = Some(self.push(step(Op::Assign, 2))),
            0x6 => _ = self.push(step(Op::And, 2)),
            0x7 => _ = self.push(step(Op::IfEq, 2)),
            0x8 => _ = self.push(step(Op::Assign, 2)),
            0x9 => self.cb.reseed(op1, op2),
            0xA => _ = self.push(step(Op::IfNe, 2)),
            0xB => _ = self.push(step(Op::IfGt, 2)),
            0xC => _ = self.push(step(Op::IfLt, 2)),
            // The buttons, which read low when held.
            0xD if address == 0x20 => _ = self.push(Step::new(Op::IfNand, 2, 0x0400_0130, op2 as u32)),
            0xE => _ = self.push(step(Op::Add, 2)),
            0xF => _ = self.push(step(Op::IfAnd, 2)),
            _ => return Err(UNSUPPORTED.into()),
        }
        Ok(())
    }

    /// A line of two eight-digit numbers: GameShark or Action Replay,
    /// settled by a cheat's first line.
    fn pair(&mut self, op1: u32, op2: u32) -> Result<(), String> {
        let kind = *self.kind.get_or_insert_with(|| {
            let (g1, g2) = decrypt(&GS_SEEDS, op1, op2);
            let (p1, p2) = decrypt(&PAR_SEEDS, op1, op2);
            let choices = [
                (Kind::GameShark { encrypted: true }, gameshark_score(g1, g2)),
                (Kind::ActionReplay { encrypted: true }, par_score(p1, p2)),
                (Kind::GameShark { encrypted: false }, gameshark_score(op1, op2)),
                (Kind::ActionReplay { encrypted: false }, par_score(op1, op2)),
            ];
            // The first of the likeliest.
            choices.iter().rev().max_by_key(|c| c.1).expect("four choices").0
        });
        match kind {
            Kind::GameShark { encrypted } => {
                let (op1, op2) = if encrypted { decrypt(&self.gs_seeds, op1, op2) } else { (op1, op2) };
                self.gameshark(op1, op2)
            }
            Kind::ActionReplay { encrypted } => {
                let (op1, op2) = if encrypted { decrypt(&self.par_seeds, op1, op2) } else { (op1, op2) };
                self.action_replay(op1, op2)
            }
        }
    }

    fn line(&mut self, line: &str) -> Result<(), String> {
        const SHAPE: &str = "A code is XXXXXXXX YYYYYYYY, XXXXXXXX YYYY or address:value";
        let hex = |s: &str| u32::from_str_radix(s, 16).map_err(|_| SHAPE.to_string());
        if let Some((address, value)) = line.split_once(':') {
            let (address, value) = (address.trim(), value.trim());
            if address.is_empty() || address.len() > 8 || !matches!(value.len(), 2 | 4 | 8) {
                return Err(SHAPE.into());
            }
            let (address, width, value) = (hex(address)?, (value.len() / 2) as u8, hex(value)?);
            if (ROM..0x0E00_0000).contains(&address) {
                self.cheat.patches.push(Patch { address, width, value });
            } else {
                self.push(Step::new(Op::Assign, width, address, value));
            }
            return Ok(());
        }
        let digits: String = line.chars().filter(|c| !c.is_whitespace()).collect();
        if !digits.is_ascii() {
            return Err(SHAPE.into());
        }
        match digits.len() {
            12 => self.codebreaker(hex(&digits[..8])?, hex(&digits[8..])? as u16),
            16 => self.pair(hex(&digits[..8])?, hex(&digits[8..])?),
            _ => Err(SHAPE.into()),
        }
    }
}

/// Read a cheat from its lines.
///
/// Not read, and refused: GameShark's types 4, 5, 7, 9, A, B and C and its
/// button codes other than a byte's or a halfword's; Action Replay's
/// slowdown and its conditions that turn codes off; CodeBreaker's list of
/// values (type 5) and its special conditions other than the buttons'.
pub fn parse<S: AsRef<str>>(lines: &[S]) -> Result<Cheat, String> {
    let mut reader = Reader {
        cheat: Cheat::default(),
        kind: None,
        gs_seeds: GS_SEEDS,
        par_seeds: PAR_SEEDS,
        cb: CodeBreaker { master: 0, seeds: [0; 4], table: [0; 48], rng: 0 },
        unfinished: None,
        list_left: 0,
        patch_waits: false,
        block: None,
    };
    // A code's two halves may come apart: RetroArch's cheat files split
    // them like any two codes.
    let parts: Vec<&str> = lines.iter().flat_map(|l| l.as_ref().split_whitespace()).collect();
    let mut i = 0;
    while i < parts.len() {
        let half = |p: &str, lengths: &[usize]| lengths.contains(&p.len()) && !p.contains(':');
        let code = match parts.get(i + 1) {
            Some(second) if half(parts[i], &[8]) && half(second, &[4, 8]) => format!("{} {second}", parts[i]),
            _ => parts[i].to_string(),
        };
        i += code.split(' ').count();
        reader.line(&code).map_err(|e| format!("{code}: {e}"))?;
    }
    if reader.unfinished.is_some() || reader.patch_waits {
        return Err("The last code needs another line after it".into());
    }
    reader.end_block();
    Ok(reader.cheat)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeMap;

    #[derive(Default)]
    struct Ram(BTreeMap<u32, u8>);

    impl Memory for Ram {
        fn read(&mut self, address: u32, width: u8) -> u32 {
            (0..width as u32).fold(0, |v, i| v | (*self.0.get(&(address + i)).unwrap_or(&0) as u32) << (i * 8))
        }
        fn write(&mut self, address: u32, width: u8, value: u32) {
            for i in 0..width as u32 {
                self.0.insert(address + i, (value >> (i * 8)) as u8);
            }
        }
    }

    /// The cipher the other way, to make codes for the tests.
    fn encrypt(seeds: &[u32; 4], mut op1: u32, mut op2: u32) -> String {
        let mut sum: u32 = 0;
        for _ in 0..32 {
            sum = sum.wrapping_add(0x9E37_79B9);
            let mix = |v: u32, a: u32, b: u32| (v << 4).wrapping_add(a) ^ v.wrapping_add(sum) ^ (v >> 5).wrapping_add(b);
            op1 = op1.wrapping_add(mix(op2, seeds[0], seeds[1]));
            op2 = op2.wrapping_add(mix(op1, seeds[2], seeds[3]));
        }
        format!("{op1:08X} {op2:08X}")
    }

    fn run(lines: &[&str], ram: &mut Ram) {
        parse(lines).unwrap().run(ram);
    }

    #[test]
    fn plain_lines_write_memory_and_patch_the_cartridge() {
        let cheat = parse(&["02000010:7F", "03000020:1234", "080000A0:DEADBEEF"]).unwrap();
        assert_eq!(cheat.patches, [Patch { address: 0x0800_00A0, width: 4, value: 0xDEAD_BEEF }]);
        let mut ram = Ram::default();
        cheat.run(&mut ram);
        assert_eq!((ram.read(0x0200_0010, 1), ram.read(0x0300_0020, 2)), (0x7F, 0x1234));
        for bad in ["02000010:7", "02000010:123456", ":12", "0200001000:12", "xyz", "0200 0010"] {
            assert!(parse(&[bad]).is_err(), "{bad}");
        }
    }

    #[test]
    fn a_published_cheat_reads_as_it_should() {
        // Pokémon Emerald's master code and a code for an item, as they
        // are passed around: Action Replay v3, encrypted. The master code
        // holds the game's code, "BPEE", and Action Replay's mark.
        assert_eq!(decrypt(&PAR_SEEDS, 0xA86C_DBA5, 0x19BA_49B3), (0x4545_5042, 0x001D_C0DE));
        let item = Step { address_offset: 2, ..Step::new(Op::Assign, 2, 0x0202_5EE0, 0x44) };
        let together = parse(&["D8BAE4D9 4864DCE5", "A86CDBA5 19BA49B3", "BFF956FA 2F9EC50D"]).unwrap();
        assert_eq!(together.steps, [item]);
        // And as a RetroArch cheat file has them, every half by itself.
        let apart = parse(&["D8BAE4D9", "4864DCE5", "A86CDBA5", "19BA49B3", "BFF956FA", "2F9EC50D"]).unwrap();
        assert_eq!(apart, together);
        assert_eq!(parse(&["82000100", "03E7"]).unwrap(), parse(&["82000100 03E7"]).unwrap());
        assert!(parse(&["D8BAE4D9"]).is_err(), "half a code");
    }

    #[test]
    fn the_cipher_undoes_itself() {
        for seeds in [GS_SEEDS, PAR_SEEDS] {
            let code = encrypt(&seeds, 0x1234_5678, 0x9ABC_DEF0);
            let (a, b) = code.split_once(' ').unwrap();
            let pair = (u32::from_str_radix(a, 16).unwrap(), u32::from_str_radix(b, 16).unwrap());
            assert_eq!(decrypt(&seeds, pair.0, pair.1), (0x1234_5678, 0x9ABC_DEF0));
        }
    }

    #[test]
    fn a_gameshark_code_is_found_encrypted_or_not() {
        // A halfword to work RAM, and a byte: type 1 and type 0.
        for (plain, at, width, value) in [((0x1200_0100, 0x0000_03E7), 0x0200_0100, 2, 0x3E7), ((0x0300_0040, 0x63), 0x0300_0040, 1, 0x63)] {
            let raw = format!("{:08X} {:08X}", plain.0, plain.1);
            let encrypted = encrypt(&GS_SEEDS, plain.0, plain.1);
            for code in [raw, encrypted] {
                let mut ram = Ram::default();
                run(&[&code], &mut ram);
                assert_eq!(ram.read(at, width), value, "{code}");
            }
        }
    }

    #[test]
    fn gameshark_conditions_cover_the_codes_after_them() {
        // If the halfword at 0x02000000 is 5, write; type E covers two.
        let lines = ["D2000000 00000005", "02000010 00000011", "E0020007 02000002", "02000020 00000022", "02000021 00000033"];
        let mut ram = Ram::default();
        run(&lines, &mut ram);
        assert!(ram.0.is_empty(), "neither condition holds");
        ram.write(0x0200_0000, 2, 5);
        ram.write(0x0200_0002, 2, 7);
        run(&lines, &mut ram);
        assert_eq!((ram.read(0x0200_0010, 1), ram.read(0x0200_0020, 2)), (0x11, 0x3322));
    }

    #[test]
    fn a_gameshark_list_takes_its_addresses_from_the_next_lines() {
        // A plain write first: a list alone doesn't look like GameShark.
        let first = "02000010 00000011";
        let cheat = parse(&[first, "30000004 00000063", "02000100 02000200", "02000300 00000000"]).unwrap();
        let wrote: Vec<u32> = cheat.steps.iter().skip(2).map(|s| s.address).collect();
        assert_eq!(wrote, [0x0200_0100, 0x0200_0200, 0x0200_0300]);
        assert!(cheat.steps.iter().skip(1).all(|s| s.operand == 0x63 && s.width == 4));
        assert!(parse(&[first, "30000004 00000063"]).is_err(), "its addresses are missing");
    }

    #[test]
    fn an_action_replay_code_is_found_and_fills() {
        // Bytes of 0x09 at 0x02000100, four times over (the count is one
        // less, in the value's second byte).
        let plain = (0x0020_0100, 0x0000_0309);
        for code in [format!("{:08X} {:08X}", plain.0, plain.1), encrypt(&PAR_SEEDS, plain.0, plain.1)] {
            let mut ram = Ram::default();
            run(&[&code], &mut ram);
            assert_eq!(ram.read(0x0200_0100, 4), 0x0909_0909, "{code}");
            assert_eq!(ram.read(0x0200_0104, 1), 0);
        }
    }

    #[test]
    fn action_replay_blocks_have_an_else() {
        // If the byte at 0x02000000 is 1 then ... else ... endif.
        // A plain write first settles that it's Action Replay.
        let lines = ["00200012 000000CC", "88200000 00000001", "00200010 000000AA", "00000000 60000000", "00200011 000000BB", "00000000 40000000"];
        let cheat = parse(&lines).unwrap();
        assert_eq!((cheat.steps[1].repeat, cheat.steps[1].negative_repeat), (1, 1));
        let mut ram = Ram::default();
        cheat.run(&mut ram);
        assert_eq!((ram.read(0x0200_0010, 1), ram.read(0x0200_0011, 1), ram.read(0x0200_0012, 1)), (0, 0xBB, 0xCC));
        let mut ram = Ram::default();
        ram.write(0x0200_0000, 1, 1);
        cheat.run(&mut ram);
        assert_eq!((ram.read(0x0200_0010, 1), ram.read(0x0200_0011, 1), ram.read(0x0200_0012, 1)), (0xAA, 0, 0xCC));
        assert!(parse(&["00200012 000000CC", "00000000 40000000"]).is_err(), "no block to end");
    }

    #[test]
    fn action_replay_patches_and_fills_take_a_second_line() {
        let cheat = parse(&["00000000 18000123", "0000E3A0 00000000", "00000000 82200100", "00001234 01030002"]).unwrap();
        assert_eq!(cheat.patches, [Patch { address: 0x0800_0246, width: 2, value: 0xE3A0 }]);
        let mut ram = Ram::default();
        cheat.run(&mut ram);
        // Three halfwords, four bytes apart, each one more than the last.
        assert_eq!((ram.read(0x0200_0100, 2), ram.read(0x0200_0104, 2), ram.read(0x0200_0108, 2)), (0x1234, 0x1235, 0x1236));
        assert!(parse(&["00000000 18000123"]).is_err(), "the value is missing");
    }

    #[test]
    fn codebreaker_codes_write_fill_and_test() {
        let lines = ["82000100 03E7", "32000200 0063", "42000300 0001", "00020003 0004", "72000100 03E7", "82000400 BEEF", "A2000100 03E7", "82000500 DEAD"];
        let mut ram = Ram::default();
        run(&lines, &mut ram);
        assert_eq!((ram.read(0x0200_0100, 2), ram.read(0x0200_0200, 1)), (0x3E7, 0x63));
        assert_eq!((ram.read(0x0200_0300, 2), ram.read(0x0200_0304, 2), ram.read(0x0200_0308, 2)), (1, 3, 5));
        assert_eq!((ram.read(0x0200_0400, 2), ram.read(0x0200_0500, 2)), (0xBEEF, 0), "equal, so not unequal");
    }

    #[test]
    fn codebreaker_button_codes_read_the_buttons() {
        let lines = ["D0000020 0003", "82000100 0001"];
        let mut ram = Ram::default();
        ram.write(0x0400_0130, 2, 0x3FF);
        run(&lines, &mut ram);
        assert_eq!(ram.read(0x0200_0100, 2), 0, "nothing held");
        ram.write(0x0400_0130, 2, 0x3FC);
        run(&lines, &mut ram);
        assert_eq!(ram.read(0x0200_0100, 2), 1, "A and B held");
    }

    #[test]
    fn codebreaker_encryption_changes_what_follows() {
        // After a seed line the same text reads as something else, and
        // the scramble can be undone bit for bit.
        let mut cb = CodeBreaker { master: 0, seeds: [0; 4], table: [0; 48], rng: 0 };
        cb.reseed(0x9123_4567, 0x89AB);
        let mut sorted = cb.table;
        sorted.sort_unstable();
        assert!(sorted.iter().enumerate().all(|(i, &v)| v as usize == i), "the table stays a shuffle of 0..48");
        assert_ne!(cb.decrypt(0x8200_0100, 0x03E7), (0x8200_0100, 0x03E7));
        assert_eq!(cb.decrypt(0x8200_0100, 0x03E7), cb.decrypt(0x8200_0100, 0x03E7));
    }

    #[test]
    fn unsupported_codes_say_so() {
        for code in ["00000000 08000000", "52000100 0004"] {
            let e = parse(&[code]).unwrap_err();
            assert!(e.contains("isn't supported"), "{code}: {e}");
        }
        let e = parse(&["02000010 00000011", "42000100 00000001"]).unwrap_err();
        assert!(e.contains("isn't supported"), "a GameShark type 4: {e}");
    }
}
