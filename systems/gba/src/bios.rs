//! The BIOS's calls, for when the handheld's own BIOS isn't there.
//!
//! A game asks the BIOS for things with `SWI`: a division, a block of
//! memory copied, graphics unpacked, a wait for the next frame. With no
//! BIOS file the machine answers them here, in the moment the `SWI` is
//! taken, and goes back to the game. With the file, none of this runs.
//!
//! It answers what a call is documented to give (GBATEK's "BIOS
//! Functions"), and what the handheld's BIOS is seen to give where that
//! says nothing. The calls also take the cycles the handheld's BIOS
//! takes over them, and leave its registers: both are held to that BIOS
//! by two tests in `lib.rs`. A call reads and writes memory in the
//! BIOS's order and sizes, which is part of its time; the rest is
//! counted. The call is answered at once and its time spent after, in
//! code in the BIOS's memory that an interrupt can come into (`BURN`
//! there). `Halt` and the two waits for an interrupt run as code in the
//! BIOS's memory (`HALT` and `WAIT` in `lib.rs`), because a game's
//! interrupt handler can see where it interrupted. The sine table is
//! worked out, not copied. The sound driver's calls do nothing: nearly
//! every game carries its own copy of it. Multiboot waits for the link
//! cable.
//!
//! The arctangent's steps and constants, and the shape of the square
//! root's loops, are as mGBA's has them (MPL-2.0).

use tessera_cpu::arm7tdmi::{Access, ArmBus, Cpu, MODE_IRQ, MODE_SVC, MODE_SYS};

use crate::bus::Bus;

/// What the machine does once a call is answered.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Outcome {
    /// Back to the instruction after the `SWI`.
    Return,
    /// A wait for an interrupt: the registers are set for it, and it goes
    /// on in the code the machine keeps in the BIOS's memory.
    Wait,
    /// A sleep until any interrupt, which goes on in that code too.
    Halt,
    /// Back to the instruction after the `SWI`, this many cycles after
    /// the `SWI` was reached.
    Takes(u32),
    /// The call went somewhere itself.
    Jumped,
}

fn r8(bus: &mut Bus, addr: u32) -> u8 {
    bus.read8(addr, Access::N)
}

fn r16(bus: &mut Bus, addr: u32) -> u16 {
    bus.read16(addr, Access::N)
}

fn r32(bus: &mut Bus, addr: u32) -> u32 {
    bus.read32(addr, Access::N)
}

/// The sine of an angle in 256ths of a turn, in 2.14 fixed point.
fn sine(angle: u32) -> i32 {
    // Cut short, not rounded, as the handheld's table is.
    (((angle & 0xFF) as f64 * std::f64::consts::TAU / 256.0).sin() * 16384.0) as i32
}

fn cosine(angle: u32) -> i32 {
    sine(angle + 64)
}

// How long each call takes is the handheld's BIOS's own time for it,
// measured by running that BIOS in this machine beside ours (the tests
// `our_bios_answers_as_the_handhelds_does` and
// `our_bios_unpacks_as_the_handhelds_does`) and matched cycle for cycle:
// a call's fixed cost, and what its loops add. The loops' shapes for the
// square root and the arctangent are as mGBA has them (MPL-2.0).

/// The cycles the BIOS's division loops add: it doubles the divisor up to
/// the number, then takes it away a bit at a time.
fn div_loops(number: i32, by: i32) -> u32 {
    let (half, mut divisor) = (number.unsigned_abs() >> 1, by.unsigned_abs());
    let (mut tries, mut doublings) = (0, 0);
    loop {
        tries += 1;
        let lower = divisor < half;
        if divisor <= half && divisor != 0 {
            divisor = divisor.wrapping_shl(1);
            doublings += 1;
        }
        if !lower || divisor == 0 {
            break;
        }
    }
    5 * tries + 8 * doublings
}

/// Leaves the quotient, the rest and the quotient's size, and gives the
/// cycles it took.
fn div(cpu: &mut Cpu, number: i32, by: i32) -> u32 {
    // By zero the handheld's BIOS never answers. This gives what its loop
    // would have left, so a game that does it by mistake goes on.
    let (quotient, rest) = if by == 0 { (if number < 0 { -1 } else { 1 }, number) } else { (number.wrapping_div(by), number.wrapping_rem(by)) };
    cpu.r[0] = quotient as u32;
    cpu.r[1] = rest as u32;
    cpu.r[3] = quotient.unsigned_abs();
    65 + div_loops(number, by)
}

/// The root, what the BIOS leaves in R1 and R3, and the cycles: its
/// guesses halve their way down from a power of two.
fn sqrt(x: u32) -> (u32, u32, u32, u32) {
    if x == 0 {
        return (0, 0, 1, 99);
    }
    let mut cycles = 46 + 15;
    let (mut upper, mut bound) = (x, 1u32);
    while bound < upper {
        upper >>= 1;
        bound <<= 1;
        cycles += 6;
    }
    loop {
        cycles += 6;
        upper = x;
        let (mut times, mut lower) = (0u32, bound);
        loop {
            cycles += 5;
            let was = lower;
            if lower <= upper >> 1 {
                lower <<= 1;
            }
            if was >= upper >> 1 {
                break;
            }
        }
        loop {
            cycles += 8;
            times <<= 1;
            if upper >= lower {
                times += 1;
                upper -= lower;
            }
            if lower == bound {
                break;
            }
            lower >>= 1;
        }
        let next = (bound + times) >> 1;
        if next >= bound {
            return (bound, next, times, cycles);
        }
        bound = next;
    }
}

/// The cycles a multiplication waits, by the size of what it's by.
fn mul_wait(by: i32) -> u32 {
    match by as u32 {
        r if r & 0xFFFF_FF00 == 0 || r & 0xFFFF_FF00 == 0xFFFF_FF00 => 1,
        r if r & 0xFFFF_0000 == 0 || r & 0xFFFF_0000 == 0xFFFF_0000 => 2,
        r if r & 0xFF00_0000 == 0 || r & 0xFF00_0000 == 0xFF00_0000 => 3,
        _ => 4,
    }
}

/// The arctangent of a 1.14 fixed-point tangent, the two numbers the
/// BIOS leaves in R1 and R3, and the cycles its multiplications wait.
fn arctan(tan: i32) -> (i32, i32, i32, u32) {
    let a = -(tan.wrapping_mul(tan) >> 14);
    let mut b = (0xA9i32.wrapping_mul(a) >> 14) + 0x390;
    let mut waits = 2 * mul_wait(tan) + 1;
    for add in [0x91C, 0xFB6, 0x16AA, 0x2081, 0x3651, 0xA2F9] {
        waits += mul_wait(b);
        b = (b.wrapping_mul(a) >> 14).wrapping_add(add);
    }
    (tan.wrapping_mul(b) >> 16, a, b, waits)
}

/// The angle of the point (x, y), a full turn being 0x10000; what's left
/// in R1; and the cycles.
fn arctan2(x: i32, y: i32) -> (u32, i32, u32) {
    if y == 0 {
        return if x >= 0 { (0, y, 74) } else { (0x8000, y, 77) };
    }
    if x == 0 {
        return if y >= 0 { (0x4000, y, 79) } else { (0xC000, y, 81) };
    }
    // Which eighth of the turn: the tangent is of the smaller over the
    // larger, and each has its own way through the BIOS.
    let (flat, add, negate, path) = if y >= 0 {
        if x >= 0 {
            if x >= y { (true, 0, false, 0) } else { (false, 0x4000, true, 1) }
        } else if x.wrapping_neg() >= y {
            (true, 0x8000, false, 2)
        } else {
            (false, 0x4000, true, 3)
        }
    } else if x <= 0 {
        if x.wrapping_neg() > y.wrapping_neg() { (true, 0x8000, false, 4) } else { (false, 0xC000, true, 5) }
    } else if x >= y.wrapping_neg() {
        (true, 0x1_0000, false, 6)
    } else {
        (false, 0xC000, true, 7)
    };
    let (over, under) = if flat { (y, x) } else { (x, y) };
    let top = over.wrapping_shl(14);
    let (angle, a, _, waits) = arctan(top.wrapping_div(under));
    let angle = if negate { add - angle } else { add + angle };
    const PATHS: [u32; 8] = [163, 165, 166, 167, 168, 166, 166, 170];
    (angle as u32 & 0xFFFF, a, PATHS[path] + div_loops(top, under) + waits)
}

/// The BIOS won't copy itself out: nothing is moved when what's asked for
/// starts or ends in its memory.
fn from_the_bios(src: u32, len: u32) -> bool {
    src & 0x0E00_0000 == 0 || src.wrapping_add(len) & 0x0E00_0000 == 0
}

/// `CpuSet`: copy units of 16 or 32 bits, or fill with the first. The
/// registers are left as the BIOS's loops leave them, and the cycles
/// given are the BIOS's own, the memory's being counted as it's used.
fn cpu_set(cpu: &mut Cpu, bus: &mut Bus) -> u32 {
    let [src, dst, how] = [cpu.r[0], cpu.r[1], cpu.r[2]];
    let (count, fill, wide) = (how & 0x1F_FFFF, how & 1 << 24 != 0, how & 1 << 26 != 0);
    cpu.r[3] = 0x170;
    if count == 0 {
        return 83;
    }
    if from_the_bios(src, count * if wide { 4 } else { 2 }) {
        return 85;
    }
    if wide {
        let mut value = 0;
        for i in 0..count {
            if i == 0 || !fill {
                value = bus.read32(src.wrapping_add(i * 4), Access::N);
            }
            bus.write32(dst.wrapping_add(i * 4), value, Access::N);
        }
        cpu.r[0] = src.wrapping_add(if fill { 4 } else { count * 4 });
        cpu.r[1] = dst.wrapping_add(count * 4);
        return 95 + count * if fill { 6 } else { 8 };
    }
    // A halfword from an odd address comes turned round, as the CPU
    // loads one: what's kept of it is its high byte.
    let load = |bus: &mut Bus, at: u32| {
        let value = bus.read16(at, Access::N);
        if at & 1 != 0 { value >> 8 } else { value }
    };
    let mut value = 0;
    for i in 0..count {
        if i == 0 || !fill {
            value = load(bus, src.wrapping_add(i * 2));
        }
        bus.write16(dst.wrapping_add(i * 2), value, Access::N);
    }
    97 + count * if fill { 7 } else { 9 }
}

/// `CpuFastSet`: the same in blocks of eight words, a count that isn't a
/// multiple of eight rounded up.
fn cpu_fast_set(cpu: &mut Cpu, bus: &mut Bus) -> u32 {
    let [src, dst, how] = [cpu.r[0], cpu.r[1], cpu.r[2]];
    let (blocks, fill) = ((how & 0x1F_FFFF).div_ceil(8), how & 1 << 24 != 0);
    if blocks == 0 {
        cpu.r[3] = 0;
        return 85;
    }
    if from_the_bios(src, blocks * 32) {
        cpu.r[3] = 0;
        return 87;
    }
    let seq = |i: u32| if i == 0 { Access::N } else { Access::S };
    let mut words = [0; 8];
    if fill {
        words = [bus.read32(src, Access::N); 8];
    }
    for block in 0..blocks {
        if !fill {
            for (i, word) in words.iter_mut().enumerate() {
                *word = bus.read32(src.wrapping_add(block * 32 + i as u32 * 4), seq(i as u32));
            }
        }
        for (i, word) in words.iter().enumerate() {
            bus.write32(dst.wrapping_add(block * 32 + i as u32 * 4), *word, seq(i as u32));
        }
    }
    // The second of the eight registers the BIOS moves a block through.
    cpu.r[3] = words[1];
    cpu.r[1] = dst.wrapping_add(blocks * 32);
    if fill {
        return 103 + blocks * 5;
    }
    cpu.r[0] = src.wrapping_add(blocks * 32);
    94 + blocks * 7
}

/// Where the `SWI` sits in the BIOS's memory that [`reset_memory`] comes
/// back through.
pub const RESET_AT: u32 = 0x3A0;

/// Unpacked bytes on their way to memory: a byte at a time, or for video
/// memory two at a time, the first kept until the second comes.
struct Out {
    at: u32,
    count: u32,
    pairs: bool,
    kept: u8,
}

impl Out {
    fn new(at: u32, pairs: bool) -> Self {
        Self { at, count: 0, pairs, kept: 0 }
    }

    fn put(&mut self, bus: &mut Bus, byte: u8) {
        let at = self.at.wrapping_add(self.count);
        if !self.pairs {
            bus.write8(at, byte, Access::N);
        } else if self.count & 1 == 0 {
            self.kept = byte;
        } else {
            bus.write16(at.wrapping_sub(1), u16::from_le_bytes([self.kept, byte]), Access::N);
        }
        self.count += 1;
    }

    /// Where the next write would go: an odd byte left over isn't written.
    fn end(&self) -> u32 {
        self.at.wrapping_add(if self.pairs { self.count & !1 } else { self.count })
    }
}

/// `LZ77UnComp`: bytes as they are, or a run of bytes that came before.
/// A run is read back from memory, so for video memory, where a byte
/// waits for its pair, one that reaches the byte before it reads what
/// was there. A run goes on past the length the header gives.
fn lz77(cpu: &mut Cpu, bus: &mut Bus, pairs: bool) -> u32 {
    let (mut src, dst) = (cpu.r[0], cpu.r[1]);
    let mut left = (r32(bus, src) >> 8) as i32;
    src = src.wrapping_add(4);
    fn take(bus: &mut Bus, src: &mut u32) -> u8 {
        let byte = r8(bus, *src);
        *src = src.wrapping_add(1);
        byte
    }
    let mut out = Out::new(dst, pairs);
    let (byte_takes, run_takes, each_takes) = if pairs { (20, 25, 21) } else { (16, 22, 7) };
    let mut cycles = if pairs { 89 } else { 79 } + (left > 0) as u32;
    while left > 0 {
        let flags = take(bus, &mut src);
        cycles += 9;
        for bit in (0..8).rev() {
            if left <= 0 {
                break;
            }
            if flags >> bit & 1 == 0 {
                let byte = take(bus, &mut src);
                out.put(bus, byte);
                cycles += byte_takes;
                left -= 1;
                continue;
            }
            // The first byte of a run is read twice: once for how many,
            // once for how far back.
            let a = r8(bus, src) as u32;
            let (a, b) = (a | take(bus, &mut src) as u32, take(bus, &mut src) as u32);
            let back = ((a & 0xF) << 8 | b) + 1;
            cycles += run_takes;
            for _ in 0..(a >> 4) + 3 {
                let byte = r8(bus, dst.wrapping_add(out.count).wrapping_sub(back));
                out.put(bus, byte);
                cycles += each_takes;
                left -= 1;
            }
        }
    }
    (cpu.r[0], cpu.r[1]) = (src, out.end());
    cpu.r[3] = if pairs && out.count & 1 != 0 { out.kept as u32 } else { 0 };
    cycles
}

/// `RLUnComp`: runs of one byte, and stretches of bytes as they are.
fn run_length(cpu: &mut Cpu, bus: &mut Bus, pairs: bool) -> u32 {
    let (mut src, dst) = (cpu.r[0], cpu.r[1]);
    let mut left = (r32(bus, src) >> 8) as i32;
    src = src.wrapping_add(4);
    let mut out = Out::new(dst, pairs);
    let (run_takes, run_each, raw_takes, raw_each) = if pairs { (27, 15, 20, 15) } else { (17, 6, 12, 9) };
    let mut cycles = match (pairs, left > 0) {
        (false, false) => 89,
        (false, true) => 93,
        (true, false) => 92,
        (true, true) => 97,
    };
    while left > 0 {
        let flag = r8(bus, src);
        src = src.wrapping_add(1);
        if flag & 0x80 != 0 {
            let byte = r8(bus, src);
            src = src.wrapping_add(1);
            cycles += run_takes;
            for _ in 0..(flag as u32 & 0x7F) + 3 {
                out.put(bus, byte);
                cycles += run_each;
                left -= 1;
            }
        } else {
            cycles += raw_takes;
            for _ in 0..(flag as u32 & 0x7F) + 1 {
                let byte = r8(bus, src);
                src = src.wrapping_add(1);
                out.put(bus, byte);
                cycles += raw_each;
                left -= 1;
            }
        }
    }
    // A pair written takes a cycle more than the write.
    if pairs {
        cycles += out.count / 2;
    }
    (cpu.r[0], cpu.r[1], cpu.r[3]) = (src, out.end(), 0x170);
    cycles
}

/// `Diff8bitUnFilter`, to work RAM or to video memory, and
/// `Diff16bitUnFilter`: each unit is the one before plus a difference.
fn differences(cpu: &mut Cpu, bus: &mut Bus, number: u8) -> u32 {
    let (src, dst) = (cpu.r[0], cpu.r[1]);
    let len = r32(bus, src) >> 8;
    let from = src.wrapping_add(4);
    cpu.r[3] = 0x170;
    match number {
        0x16 => {
            let mut sum = 0u8;
            for i in 0..len {
                sum = sum.wrapping_add(r8(bus, from.wrapping_add(i)));
                bus.write8(dst.wrapping_add(i), sum, Access::N);
            }
            (cpu.r[0], cpu.r[1]) = (from.wrapping_add(len), dst.wrapping_add(len));
            if len == 0 { 82 } else { 80 + 11 * len }
        }
        // Two bytes to a write: an odd one at the end is read and dropped.
        0x17 => {
            let mut sum = 0u8;
            let mut pair = [0u8; 2];
            for i in 0..len {
                sum = sum.wrapping_add(r8(bus, from.wrapping_add(i)));
                pair[i as usize & 1] = sum;
                if i & 1 != 0 {
                    bus.write16(dst.wrapping_add(i - 1), u16::from_le_bytes(pair), Access::N);
                }
            }
            (cpu.r[0], cpu.r[1]) = (from.wrapping_add(len), dst.wrapping_add(len & !1));
            if len == 0 { 89 } else { 82 + 36 * (len / 2) + 16 * (len & 1) }
        }
        _ => {
            let units = len.div_ceil(2);
            let (mut sum, mut last) = (0u16, 0xBA4);
            for i in 0..units {
                let diff = r16(bus, from.wrapping_add(i * 2));
                if i > 0 {
                    last = diff as u32;
                }
                sum = sum.wrapping_add(diff);
                bus.write16(dst.wrapping_add(i * 2), sum, Access::N);
            }
            (cpu.r[0], cpu.r[1], cpu.r[3]) = (from.wrapping_add(units * 2), dst.wrapping_add(units * 2), last);
            if len == 0 { 82 } else { 80 + 11 * units }
        }
    }
}

/// `HuffUnComp`: a tree of two-way nodes, then the bits that walk it, 32
/// at a time from the top one. What the leaves hold fills words from the
/// bottom.
fn huffman(cpu: &mut Cpu, bus: &mut Bus) -> u32 {
    let (src, dst) = (cpu.r[0], cpu.r[1]);
    let header = r32(bus, src);
    let (width, len) = (header & 0xF, header >> 8);
    let tree = src.wrapping_add(5);
    let mut bits_at = src.wrapping_add(4 + (r8(bus, src.wrapping_add(4)) as u32 + 1) * 2);
    let (mut word, mut filled, mut written) = (0u32, 0, 0);
    let mut node = tree;
    let mut cycles = if len == 0 { 114 } else { 108 };
    cpu.r[3] = 0;
    if len != 0 {
        r8(bus, tree);
    }
    'unpack: while written < len {
        let mut bits = r32(bus, bits_at);
        bits_at = bits_at.wrapping_add(4);
        cycles += 9;
        for _ in 0..32 {
            // A node is read where it's stepped to, and again to step on.
            r8(bus, node);
            let here = r8(bus, node);
            cycles += 25;
            let right = bits >> 31 != 0;
            bits <<= 1;
            let child = (node & !1).wrapping_add((here as u32 & 0x3F) * 2 + 2 + right as u32);
            let leaf = here & if right { 0x40 } else { 0x80 } != 0;
            if !leaf {
                node = child;
                continue;
            }
            cycles += 14;
            word = word.checked_shr(width).unwrap_or(0) | (r8(bus, child) as u32).checked_shl(32 - width).unwrap_or(0);
            filled += width;
            node = tree;
            if filled >= 32 {
                bus.write32(dst.wrapping_add(written), word, Access::N);
                written += 4;
                cpu.r[3] = word;
                (word, filled) = (0, 0);
                if written >= len {
                    break 'unpack;
                }
            }
        }
    }
    (cpu.r[0], cpu.r[1]) = (bits_at, dst.wrapping_add(written));
    cycles
}

/// `BitUnPack`: spread packed units out to wider ones, as a 1-bit font to
/// 4-bit tiles. Words are written as they fill: what's left in a word
/// that didn't fill is not.
fn bit_unpack(cpu: &mut Cpu, bus: &mut Bus) -> u32 {
    let [src, dst, info] = [cpu.r[0], cpu.r[1], cpu.r[2]];
    let len = r16(bus, info) as u32;
    // From where a game has no memory, or running on into it: nothing.
    if src & 0x0E00_0000 == 0 || src.wrapping_add(len) & 0x0E00_0000 == 0 {
        return 92;
    }
    if len == 0 {
        return 90;
    }
    let (from, to) = (r8(bus, info.wrapping_add(2)) as u32, r8(bus, info.wrapping_add(3)) as u32);
    // Two words are read of what the game asks, where one would do.
    r32(bus, info);
    let offset = r32(bus, info.wrapping_add(4));
    let (offset, zeros_too) = (offset & 0x7FFF_FFFF, offset >> 31 != 0);
    // A width of nothing: the handheld's BIOS would never come back.
    if from == 0 {
        return 110;
    }
    let mut cycles = 110;
    let (mut word, mut filled, mut words) = (0u32, 0, 0);
    for i in 0..len {
        let byte = r8(bus, src.wrapping_add(i)) as u32;
        cycles += 12;
        for shift in (0..8).step_by(from as usize) {
            let mut unit = byte >> shift & 1u32.checked_shl(from).map_or(!0, |m| m - 1);
            cycles += 22;
            if unit != 0 || zeros_too {
                unit = unit.wrapping_add(offset);
                cycles += 2;
            }
            word |= unit << filled;
            filled += to;
            if filled >= 32 {
                bus.write32(dst.wrapping_add(words * 4), word, Access::N);
                words += 1;
                cycles += 1;
                (word, filled) = (0, 0);
            }
        }
    }
    (cpu.r[0], cpu.r[1], cpu.r[3]) = (src.wrapping_add(len), dst.wrapping_add(words * 4), filled);
    cycles
}

/// `BgAffineSet`: the numbers a rotated and scaled background wants, from
/// where its center is and how it's turned.
fn bg_affine(cpu: &mut Cpu, bus: &mut Bus) -> u32 {
    let [mut src, mut dst, count] = [cpu.r[0], cpu.r[1], cpu.r[2]];
    let mut cycles = 74;
    cpu.r[3] = 0;
    for _ in 0..count {
        // Three words in one load: the center, and both of where on the
        // screen it goes.
        let (center_x, center_y) = (r32(bus, src) as i32, bus.read32(src.wrapping_add(4), Access::S) as i32);
        let screen = bus.read32(src.wrapping_add(8), Access::S);
        let (screen_x, screen_y) = (screen as i16 as i32, (screen >> 16) as i16 as i32);
        let (scale_x, scale_y) = (r16(bus, src.wrapping_add(12)) as i16 as i32, r16(bus, src.wrapping_add(14)) as i16 as i32);
        let angle = r16(bus, src.wrapping_add(16)) as u32 >> 8;
        let (sin, cos) = (sine(angle), cosine(angle));
        let (a, b) = ((scale_x * cos) >> 14, -((scale_x * sin) >> 14));
        let (c, d) = ((scale_y * sin) >> 14, (scale_y * cos) >> 14);
        for (i, v) in [a, b, c, d].into_iter().enumerate() {
            bus.write16(dst.wrapping_add(i as u32 * 2), v as u16, Access::N);
        }
        let x = center_x.wrapping_sub(a.wrapping_mul(screen_x)).wrapping_sub(b.wrapping_mul(screen_y));
        let y = center_y.wrapping_sub(c.wrapping_mul(screen_x)).wrapping_sub(d.wrapping_mul(screen_y));
        bus.write32(dst.wrapping_add(8), x as u32, Access::N);
        bus.write32(dst.wrapping_add(12), y as u32, Access::N);
        // Eight multiplications: four by a scale, and four by where on
        // the screen, which it takes away as it goes.
        cycles += 56 + 2 * (mul_wait(scale_x) + mul_wait(scale_y) + mul_wait(-screen_x)) + mul_wait(-screen_y) + mul_wait(screen_y);
        cpu.r[3] = a as i16 as u32;
        src = src.wrapping_add(20);
        dst = dst.wrapping_add(16);
    }
    (cpu.r[0], cpu.r[1]) = (src, dst);
    cycles
}

/// `ObjAffineSet`: the same for sprites, four numbers each, `step` bytes
/// apart.
fn obj_affine(cpu: &mut Cpu, bus: &mut Bus) -> u32 {
    let [mut src, mut dst, count, step] = [cpu.r[0], cpu.r[1], cpu.r[2], cpu.r[3]];
    let mut cycles = 66;
    for _ in 0..count {
        let (scale_x, scale_y) = (r16(bus, src) as i16 as i32, r16(bus, src.wrapping_add(2)) as i16 as i32);
        let angle = r16(bus, src.wrapping_add(4)) as u32 >> 8;
        let (sin, cos) = (sine(angle), cosine(angle));
        let numbers = [(scale_x * cos) >> 14, -((scale_x * sin) >> 14), (scale_y * sin) >> 14, (scale_y * cos) >> 14];
        for v in numbers {
            bus.write16(dst, v as u16, Access::N);
            dst = dst.wrapping_add(step);
        }
        cycles += 37 + 2 * (mul_wait(scale_x) + mul_wait(scale_y));
        src = src.wrapping_add(8);
    }
    (cpu.r[0], cpu.r[1]) = (src, dst);
    cycles
}

/// `RegisterRamReset`: clear the memory and registers R0 names.
///
/// It's most of half a million cycles when both work RAMs are asked for,
/// with interrupts on, and a game's interrupt handler is often in the
/// memory being cleared: so the parts are cleared a call at a time, in
/// the BIOS's order, each followed by its own time. Until the last part
/// the call comes back to a `SWI` of the BIOS's own (at [`RESET_AT`]),
/// with what's left to do in R0 and what was first asked above it; where
/// the game goes on, and its flags, wait on the stack.
fn reset_memory(cpu: &mut Cpu, bus: &mut Bus) -> u32 {
    let going_on = cpu.r[14] == RESET_AT + 4;
    let (asked, what) = if going_on { (cpu.r[0] >> 8 & 0xFF, cpu.r[0] & 0xFF) } else { (cpu.r[0] & 0xFF, cpu.r[0] & 0xFF) };
    let zeros = |bus: &mut Bus, from: u32, to: u32| {
        for reg in (from..to).step_by(2) {
            bus.write16(0x0400_0000 + reg, 0, Access::N);
        }
    };
    let mut cycles = 0;
    if !going_on {
        // The screen goes blank first, whatever is asked.
        bus.write16(0x0400_0000, 0x0080, Access::N);
        cycles = 185;
    }
    // What each part takes of the handheld's BIOS, less the writes made
    // here.
    let part = what.trailing_zeros();
    if part < 8 {
        cycles += [434_240, 13_168, 736, 64_576, 480, 141, 170, 321][part as usize];
    }
    bus.ppu.sync(bus.now);
    match part {
        0 => bus.ewram.fill(0),
        // All but the top, where the stacks and the BIOS's own notes are.
        1 => bus.iwram[..0x7E00].fill(0),
        2 => bus.ppu.palette.fill(0),
        3 => bus.ppu.vram.fill(0),
        4 => bus.ppu.oam.fill(0),
        5 => {
            zeros(bus, 0x120, 0x12C);
            bus.write16(0x0400_0134, 0x8000, Access::N);
            zeros(bus, 0x140, 0x142);
            zeros(bus, 0x150, 0x15A);
        }
        6 => {
            zeros(bus, 0x60, 0x88);
            bus.write16(0x0400_0088, 0x0200, Access::N);
            zeros(bus, 0x90, 0xA8);
        }
        7 => {
            zeros(bus, 0x04, 0x60);
            zeros(bus, 0xB0, 0xE0);
            zeros(bus, 0x100, 0x110);
            zeros(bus, 0x130, 0x134);
            zeros(bus, 0x200, 0x202);
            bus.write16(0x0400_0202, 0xFFFF, Access::N);
            zeros(bus, 0x204, 0x20A);
            // A rotated background starts unturned and unscaled.
            for reg in [0x20, 0x26, 0x30, 0x36] {
                bus.write16(0x0400_0000 + reg, 0x0100, Access::N);
            }
        }
        _ => {}
    }
    let left = what & what.wrapping_sub(1);
    if left != 0 {
        if !going_on {
            cpu.r[13] = cpu.r[13].wrapping_sub(8);
            bus.write32(cpu.r[13], cpu.r[14], Access::N);
            bus.write32(cpu.r[13].wrapping_add(4), cpu.spsr(), Access::N);
            // The BIOS's `SWI` runs in supervisor mode, with interrupts
            // as the game had them.
            cpu.set_spsr(cpu.spsr() & 0x80 | MODE_SVC);
            // The four cycles the stack takes, here and at the end.
            cycles -= 4;
        }
        cpu.r[14] = RESET_AT;
        cpu.r[0] = asked << 8 | left;
        return cycles;
    }
    if going_on {
        cpu.r[14] = bus.read32(cpu.r[13], Access::N);
        let flags = bus.read32(cpu.r[13].wrapping_add(4), Access::N);
        cpu.set_spsr(flags);
        cpu.r[13] = cpu.r[13].wrapping_add(8);
    }
    cpu.r[0] = match asked {
        0 => 0,
        0x80 => 0x100,
        _ => 0x0300_7EE0,
    };
    cpu.r[1] = if asked & 0x02 != 0 { 0x0300_7E00 } else { 0x0300_0000 };
    cpu.r[3] = 0x170;
    cycles
}

/// `SoftReset`: the stacks and the top of memory as the BIOS leaves them,
/// then on to the game, or to a program sent down the link cable.
fn soft_reset(cpu: &mut Cpu, bus: &mut Bus) {
    let to_ram = bus.iwram[0x7FFA] != 0;
    bus.iwram[0x7E00..].fill(0);
    for (mode, stack) in [(MODE_SVC, 0x0300_7FE0), (MODE_IRQ, 0x0300_7FA0), (MODE_SYS, 0x0300_7F00)] {
        cpu.set_cpsr(mode);
        cpu.r[13] = stack;
        cpu.r[14] = 0;
    }
    cpu.r[..13].fill(0);
    cpu.jump(bus, if to_ram { 0x0200_0000 } else { 0x0800_0000 });
}

/// Answer call `number`, with the registers as the game left them.
pub fn call(cpu: &mut Cpu, bus: &mut Bus, number: u8) -> Outcome {
    let [a, b, c] = [cpu.r[0], cpu.r[1], cpu.r[2]];
    // Asked to unpack from where a game has no memory, the handheld's
    // BIOS writes nothing (two games pass it 0xFFFFFFFF). Most of the
    // calls have read the header by then, and look at where that left
    // them.
    let nowhere = |at: u32| at & 0x0E00_0000 == 0;
    match number {
        0x13 if nowhere(a) => return Outcome::Takes(90),
        0x11 | 0x12 | 0x14..=0x18 if nowhere(a.wrapping_add(4)) => {
            r32(bus, a);
            cpu.r[0] = a.wrapping_add(4);
            cpu.r[3] = match number {
                0x11 | 0x12 => cpu.r[3],
                0x18 => 0xBA4,
                _ => 0x170,
            };
            return Outcome::Takes([81, 91, 0, 91, 94, 84, 91, 84][number as usize - 0x11]);
        }
        _ => {}
    }
    match number {
        0x00 | 0x26 => {
            soft_reset(cpu, bus);
            return Outcome::Jumped;
        }
        0x01 => return Outcome::Takes(reset_memory(cpu, bus)),
        0x02 => {
            bus.stall(14);
            return Outcome::Halt;
        }
        0x03 => bus.write8(0x0400_0301, 0x80, Access::N),
        // The time the BIOS takes to get as far as our wait's first
        // instruction: a cycle more when there's a look to come first.
        0x04 => {
            bus.stall(if a == 0 { 13 } else { 12 });
            return Outcome::Wait;
        }
        // The end of a frame, and not one that's already gone by.
        0x05 => {
            (cpu.r[0], cpu.r[1]) = (1, 1);
            bus.stall(14);
            return Outcome::Wait;
        }
        0x06 => {
            let cycles = div(cpu, a as i32, b as i32);
            return Outcome::Takes(cycles);
        }
        0x07 => {
            let cycles = div(cpu, b as i32, a as i32);
            return Outcome::Takes(cycles + 3);
        }
        0x08 => {
            let (root, r1, r3, cycles) = sqrt(a);
            (cpu.r[0], cpu.r[1], cpu.r[3]) = (root, r1, r3);
            return Outcome::Takes(cycles);
        }
        0x09 => {
            let (angle, r1, r3, waits) = arctan(a as i32);
            (cpu.r[0], cpu.r[1], cpu.r[3]) = (angle as u32, r1 as u32, r3 as u32);
            return Outcome::Takes(84 + waits);
        }
        0x0A => {
            let (angle, r1, cycles) = arctan2(a as i32, b as i32);
            (cpu.r[0], cpu.r[1], cpu.r[3]) = (angle, r1 as u32, 0x170);
            return Outcome::Takes(cycles);
        }
        0x0B => {
            let cycles = cpu_set(cpu, bus);
            return Outcome::Takes(cycles);
        }
        0x0C => {
            let cycles = cpu_fast_set(cpu, bus);
            return Outcome::Takes(cycles);
        }
        // The sum of the handheld's BIOS, which a game may check.
        0x0D => {
            (cpu.r[0], cpu.r[1], cpu.r[3]) = (0xBAAE_187F, 1, 0x4000);
            return Outcome::Takes(41_011);
        }
        0x0E => return Outcome::Takes(bg_affine(cpu, bus)),
        0x0F => return Outcome::Takes(obj_affine(cpu, bus)),
        0x10 => return Outcome::Takes(bit_unpack(cpu, bus)),
        0x11 | 0x12 => return Outcome::Takes(lz77(cpu, bus, number == 0x12)),
        0x13 => return Outcome::Takes(huffman(cpu, bus)),
        0x14 | 0x15 => return Outcome::Takes(run_length(cpu, bus, number == 0x15)),
        0x16..=0x18 => return Outcome::Takes(differences(cpu, bus, number)),
        0x19 => bus.write16(0x0400_0088, if a != 0 { 0x0200 } else { 0 }, Access::N),
        0x1F => {
            // A sample's rate, moved by a number of semitones.
            let rate = r32(bus, a.wrapping_add(4)) as f64;
            let semitones = (180.0 - (b & 0xFF) as f64 - (c & 0xFF) as f64 / 256.0) / 12.0;
            cpu.r[0] = (rate / 2f64.powf(semitones)) as u32;
        }
        // Multiboot with nothing to send ([`crate::multiboot`] sends).
        0x25 => cpu.r[0] = 1,
        0x27 => bus.write8(0x0400_0301, c as u8, Access::N),
        // The sound driver, which games bring their own copy of, and
        // numbers no call has.
        _ => {}
    }
    Outcome::Return
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn square_roots_round_down() {
        for (n, root) in [(0, 0), (1, 1), (3, 1), (4, 2), (99, 9), (100, 10), (0xFFFF_FFFF, 0xFFFF)] {
            assert_eq!(sqrt(n).0, root, "{n}");
        }
    }

    #[test]
    fn angles_come_out_in_sixteenths_of_a_turn() {
        // A tangent of 1 is an eighth of a turn, 0x2000 of 0x10000: the
        // BIOS's sum comes one short.
        assert_eq!(arctan(0x4000).0, 0x2000);
        assert_eq!(arctan(0).0, 0);
        assert_eq!(arctan2(100, 0).0, 0);
        assert_eq!(arctan2(0, 100).0, 0x4000);
        assert_eq!(arctan2(-100, 0).0, 0x8000);
        assert_eq!(arctan2(0, -100).0, 0xC000);
        assert_eq!(arctan2(100, 100).0, 0x2000);
        assert_eq!(arctan2(-100, -100).0, 0xA000);
        assert_eq!((sine(0), sine(64), cosine(0), sine(192)), (0, 16384, 16384, -16384));
    }

    fn machine() -> (Cpu, Bus) {
        (Cpu::new(), Bus::new(vec![0; 0x200]))
    }

    fn load(bus: &mut Bus, at: usize, bytes: &[u8]) {
        bus.ewram[at..at + bytes.len()].copy_from_slice(bytes);
    }

    #[test]
    fn division_gives_quotient_rest_and_size() {
        let (mut cpu, mut bus) = machine();
        (cpu.r[0], cpu.r[1]) = (-7i32 as u32, 2);
        assert!(matches!(call(&mut cpu, &mut bus, 0x06), Outcome::Takes(_)));
        assert_eq!((cpu.r[0] as i32, cpu.r[1] as i32, cpu.r[3]), (-3, -1, 3));
        // `DivArm` takes them the other way round.
        (cpu.r[0], cpu.r[1]) = (5, 100);
        call(&mut cpu, &mut bus, 0x07);
        assert_eq!((cpu.r[0], cpu.r[1]), (20, 0));
    }

    #[test]
    fn memory_is_copied_and_filled() {
        let (mut cpu, mut bus) = machine();
        load(&mut bus, 0, &[1, 2, 3, 4, 5, 6, 7, 8]);
        // Three 16-bit units.
        (cpu.r[0], cpu.r[1], cpu.r[2]) = (0x0200_0000, 0x0200_0100, 3);
        call(&mut cpu, &mut bus, 0x0B);
        assert_eq!(bus.ewram[0x100..0x108], [1, 2, 3, 4, 5, 6, 0, 0]);
        // Filled with one 32-bit word, a block of eight at a time.
        (cpu.r[0], cpu.r[1], cpu.r[2]) = (0x0200_0000, 0x0200_0200, 1 | 1 << 24);
        call(&mut cpu, &mut bus, 0x0C);
        assert_eq!(bus.ewram[0x200..0x204], [1, 2, 3, 4]);
        assert_eq!(bus.ewram[0x21C..0x224], [1, 2, 3, 4, 0, 0, 0, 0]);
    }

    #[test]
    fn packed_data_unpacks() {
        let (mut cpu, mut bus) = machine();
        let mut unpack = |number: u8, packed: &[u8]| {
            load(&mut bus, 0, packed);
            bus.ewram[0x1000..0x1020].fill(0xEE);
            (cpu.r[0], cpu.r[1]) = (0x0200_0000, 0x0200_1000);
            call(&mut cpu, &mut bus, number);
            bus.ewram[0x1000..0x1008].to_vec()
        };
        // Two bytes as they are, then six more of the same two.
        let lz = [0x10, 8, 0, 0, 0b0010_0000, b'a', b'b', 0x30, 0x01];
        assert_eq!(unpack(0x11, &lz), b"abababab");
        assert_eq!(unpack(0x12, &lz), b"abababab");
        // Five of one byte, then three as they are.
        let rl = [0x30, 8, 0, 0, 0x82, 7, 0x02, 1, 2, 3];
        assert_eq!(unpack(0x14, &rl), [7, 7, 7, 7, 7, 1, 2, 3]);
        let diff = [0x81, 4, 0, 0, 10, 1, 1, 0xFF];
        assert_eq!(unpack(0x16, &diff)[..4], [10, 11, 12, 11]);
        let wide = [0x82, 4, 0, 0, 0x00, 0x10, 0x01, 0x00];
        assert_eq!(unpack(0x18, &wide)[..4], [0x00, 0x10, 0x01, 0x10]);
        // A tree of two leaves, 0x11 to the left and 0x22 to the right,
        // and the bits 0101...: eight bytes.
        let huff = [0x28, 8, 0, 0, 1, 0xC0, 0x11, 0x22, 0x55, 0x55, 0x55, 0x55, 0x55, 0x55, 0x55, 0x55];
        assert_eq!(unpack(0x13, &huff), [0x11, 0x22, 0x11, 0x22, 0x11, 0x22, 0x11, 0x22]);
    }

    #[test]
    fn nothing_is_unpacked_from_nowhere() {
        let (mut cpu, mut bus) = machine();
        bus.ewram[0x1000..0x1004].fill(0xEE);
        (cpu.r[0], cpu.r[1]) = (0xFFFF_FFFF, 0x0200_1000);
        call(&mut cpu, &mut bus, 0x11);
        assert_eq!((cpu.r[0], cpu.r[1]), (3, 0x0200_1000));
        assert_eq!(bus.ewram[0x1000..0x1004], [0xEE; 4]);
    }

    #[test]
    fn one_bit_units_spread_to_four() {
        let (mut cpu, mut bus) = machine();
        load(&mut bus, 0, &[0b1000_0101]);
        // One byte, from 1 bit to 4, and 2 added to every bit that's set.
        load(&mut bus, 0x10, &[1, 0, 1, 4, 2, 0, 0, 0]);
        (cpu.r[0], cpu.r[1], cpu.r[2]) = (0x0200_0000, 0x0200_1000, 0x0200_0010);
        call(&mut cpu, &mut bus, 0x10);
        assert_eq!(bus.ewram[0x1000..0x1004], [0x03, 0x03, 0x00, 0x30]);
    }
}
