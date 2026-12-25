//! The BIOS's calls, for when the handheld's own BIOS isn't there.
//!
//! A game asks the BIOS for things with `SWI`: a division, a block of
//! memory copied, graphics unpacked, a wait for the next frame. With no
//! BIOS file the machine answers them here, in the moment the `SWI` is
//! taken, and goes back to the game. With the file, none of this runs.
//!
//! It answers what a call is documented to give (GBATEK's "BIOS
//! Functions"), not how long the handheld's BIOS takes over it: memory is
//! read and written a bus cycle at a time, and the arithmetic takes no time
//! at all. The two waits for an interrupt are the exception: they run as
//! code in the BIOS's memory (`WAIT` in `lib.rs`), because a game's
//! interrupt handler can see where it interrupted. The sine table is worked out, not copied, and may be one step
//! out from the handheld's in places. The sound driver's calls do nothing:
//! games carry their own copy of it. Multiboot waits for the link cable.
//!
//! The arctangent's steps and constants are as mGBA's has them
//! (MPL-2.0).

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

/// The header of packed data: how long it is unpacked, in bytes.
fn unpacked_len(bus: &mut Bus, src: u32) -> usize {
    (r32(bus, src) >> 8) as usize
}

/// Put unpacked data where the game asked, in units of `unit` bytes.
fn put(bus: &mut Bus, dst: u32, data: &[u8], unit: usize) {
    for (i, chunk) in data.chunks(unit).enumerate() {
        let mut bytes = [0u8; 4];
        bytes[..chunk.len()].copy_from_slice(chunk);
        let at = dst.wrapping_add((i * unit) as u32);
        let access = if i == 0 { Access::N } else { Access::S };
        match unit {
            1 => bus.write8(at, bytes[0], access),
            2 => bus.write16(at, u16::from_le_bytes([bytes[0], bytes[1]]), access),
            _ => bus.write32(at, u32::from_le_bytes(bytes), access),
        }
    }
}

/// The sine of an angle in 256ths of a turn, in 2.14 fixed point.
fn sine(angle: u32) -> i32 {
    (((angle & 0xFF) as f64 * std::f64::consts::TAU / 256.0).sin() * 16384.0).round() as i32
}

fn cosine(angle: u32) -> i32 {
    sine(angle + 64)
}

fn div(cpu: &mut Cpu, number: i32, by: i32) {
    // By zero the handheld's BIOS never answers. This gives what its loop
    // would have left, so a game that does it by mistake goes on.
    let (quotient, rest) = if by == 0 { (if number < 0 { -1 } else { 1 }, number) } else { (number.wrapping_div(by), number.wrapping_rem(by)) };
    cpu.r[0] = quotient as u32;
    cpu.r[1] = rest as u32;
    cpu.r[3] = quotient.unsigned_abs();
}

fn sqrt(n: u32) -> u32 {
    let mut root = (n as f64).sqrt() as u32;
    while root as u64 * root as u64 > n as u64 {
        root -= 1;
    }
    while (root as u64 + 1) * (root as u64 + 1) <= n as u64 {
        root += 1;
    }
    root
}

/// The arctangent of a 1.14 fixed-point tangent, and the two numbers the
/// BIOS leaves in R1 and R3.
fn arctan(tan: i32) -> (i32, i32, i32) {
    let a = -(tan.wrapping_mul(tan) >> 14);
    let mut b = (0xA9i32.wrapping_mul(a) >> 14) + 0x390;
    for add in [0x91C, 0xFC0, 0x16B6, 0x2081, 0x3651, 0xA2F9] {
        b = (b.wrapping_mul(a) >> 14) + add;
    }
    (tan.wrapping_mul(b) >> 16, a, b)
}

/// The angle of the point (x, y): a full turn is 0x10000.
fn arctan2(x: i32, y: i32) -> u32 {
    let ratio = |a: i32, b: i32| arctan(((a as i64) << 14).checked_div(b as i64).unwrap_or(0) as i32).0;
    let angle = if y == 0 {
        if x >= 0 { 0 } else { 0x8000 }
    } else if x == 0 {
        if y >= 0 { 0x4000 } else { 0xC000 }
    } else if y >= 0 {
        if x >= 0 {
            if x >= y { ratio(y, x) } else { 0x4000 - ratio(x, y) }
        } else if -(x as i64) >= y as i64 {
            ratio(y, x) + 0x8000
        } else {
            0x4000 - ratio(x, y)
        }
    } else if x <= 0 {
        if -(x as i64) > -(y as i64) { ratio(y, x) + 0x8000 } else { 0xC000 - ratio(x, y) }
    } else if x as i64 >= -(y as i64) {
        ratio(y, x) + 0x1_0000
    } else {
        0xC000 - ratio(x, y)
    };
    angle as u32 & 0xFFFF
}

/// `CpuSet` and `CpuFastSet`: copy, or fill with the first unit.
fn copy(bus: &mut Bus, src: u32, dst: u32, count: u32, fill: bool, wide: bool) {
    let (unit, mask) = if wide { (4, !3) } else { (2, !1) };
    let (src, dst) = (src & mask, dst & mask);
    let mut value = 0;
    for i in 0..count {
        let access = if i == 0 { Access::N } else { Access::S };
        if i == 0 || !fill {
            let from = src.wrapping_add(i * unit);
            value = if wide { bus.read32(from, access) } else { bus.read16(from, access) as u32 };
        }
        let to = dst.wrapping_add(i * unit);
        if wide {
            bus.write32(to, value, access);
        } else {
            bus.write16(to, value as u16, access);
        }
    }
}

fn lz77(bus: &mut Bus, src: u32) -> Vec<u8> {
    let len = unpacked_len(bus, src);
    let mut at = src.wrapping_add(4);
    let mut next = |bus: &mut Bus| {
        let byte = r8(bus, at);
        at = at.wrapping_add(1);
        byte
    };
    let mut out = Vec::with_capacity(len);
    while out.len() < len {
        let flags = next(bus);
        for bit in (0..8).rev() {
            if out.len() >= len {
                break;
            }
            if flags >> bit & 1 == 0 {
                out.push(next(bus));
                continue;
            }
            // Bytes that came before: how many, and how far back.
            let (a, b) = (next(bus) as usize, next(bus) as usize);
            let back = ((a & 0xF) << 8 | b) + 1;
            for _ in 0..(a >> 4) + 3 {
                if out.len() >= len {
                    break;
                }
                out.push(if back <= out.len() { out[out.len() - back] } else { 0 });
            }
        }
    }
    out
}

fn run_length(bus: &mut Bus, src: u32) -> Vec<u8> {
    let len = unpacked_len(bus, src);
    let mut at = src.wrapping_add(4);
    let mut out = Vec::with_capacity(len);
    while out.len() < len {
        let flag = r8(bus, at);
        at = at.wrapping_add(1);
        if flag & 0x80 != 0 {
            let byte = r8(bus, at);
            at = at.wrapping_add(1);
            out.extend(std::iter::repeat_n(byte, (flag as usize & 0x7F) + 3));
        } else {
            for _ in 0..(flag & 0x7F) + 1 {
                out.push(r8(bus, at));
                at = at.wrapping_add(1);
            }
        }
    }
    out.truncate(len);
    out
}

/// Each unit is the one before plus a difference.
fn differences(bus: &mut Bus, src: u32, unit: usize) -> Vec<u8> {
    let len = unpacked_len(bus, src);
    let mut out = Vec::with_capacity(len);
    let mut sum = 0u16;
    for i in 0..(len / unit) as u32 {
        let at = src.wrapping_add(4 + i * unit as u32);
        sum = sum.wrapping_add(if unit == 1 { r8(bus, at) as u16 } else { r16(bus, at) });
        out.extend_from_slice(&sum.to_le_bytes()[..unit]);
    }
    out
}

/// Huffman-coded data: a tree of two-way nodes, then the bits that walk it,
/// 32 at a time from the top one.
fn huffman(bus: &mut Bus, src: u32) -> Vec<u8> {
    let header = r32(bus, src);
    let (width, len) = (header & 0xF, (header >> 8) as usize);
    let width = if width == 0 { 8 } else { width };
    let tree = src.wrapping_add(5);
    let mut bits_at = src.wrapping_add(4 + (r8(bus, src.wrapping_add(4)) as u32 + 1) * 2);
    let mut out = Vec::with_capacity(len + 4);
    let (mut word, mut filled) = (0u32, 0);
    let mut node = tree;
    'unpack: while out.len() < len {
        let mut bits = r32(bus, bits_at);
        bits_at = bits_at.wrapping_add(4);
        for _ in 0..32 {
            let here = r8(bus, node);
            let right = bits >> 31 != 0;
            bits <<= 1;
            let child = (node & !1).wrapping_add((here as u32 & 0x3F) * 2 + 2 + right as u32);
            let leaf = here & if right { 0x40 } else { 0x80 } != 0;
            if !leaf {
                node = child;
                continue;
            }
            word |= (r8(bus, child) as u32) << filled;
            filled += width;
            node = tree;
            if filled >= 32 {
                out.extend_from_slice(&word.to_le_bytes());
                (word, filled) = (0, 0);
                if out.len() >= len {
                    break 'unpack;
                }
            }
        }
    }
    out
}

/// Spread packed units out to wider ones, as a 1-bit font to 4-bit tiles.
fn bit_unpack(bus: &mut Bus, src: u32, dst: u32, info: u32) {
    let len = r16(bus, info) as u32;
    let (from, to) = (r8(bus, info.wrapping_add(2)) as u32, r8(bus, info.wrapping_add(3)) as u32);
    let offset = r32(bus, info.wrapping_add(4));
    let (offset, zeros_too) = (offset & 0x7FFF_FFFF, offset >> 31 != 0);
    if !matches!(from, 1 | 2 | 4 | 8) || !matches!(to, 1 | 2 | 4 | 8 | 16 | 32) {
        return;
    }
    let mut out = Vec::new();
    let (mut word, mut filled) = (0u32, 0);
    for i in 0..len {
        let byte = r8(bus, src.wrapping_add(i)) as u32;
        for shift in (0..8).step_by(from as usize) {
            let mut unit = byte >> shift & ((1 << from) - 1);
            if unit != 0 || zeros_too {
                unit = unit.wrapping_add(offset);
            }
            word |= unit.checked_shl(filled).unwrap_or(0);
            filled += to;
            if filled >= 32 {
                out.extend_from_slice(&word.to_le_bytes());
                (word, filled) = (0, 0);
            }
        }
    }
    if filled > 0 {
        out.extend_from_slice(&word.to_le_bytes());
    }
    put(bus, dst, &out, 4);
}

/// The numbers a rotated and scaled background wants, from where its
/// center is and how it's turned.
fn bg_affine(bus: &mut Bus, mut src: u32, mut dst: u32, count: u32) {
    for _ in 0..count {
        let (center_x, center_y) = (r32(bus, src) as i32, r32(bus, src.wrapping_add(4)) as i32);
        let (screen_x, screen_y) = (r16(bus, src.wrapping_add(8)) as i16 as i32, r16(bus, src.wrapping_add(10)) as i16 as i32);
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
        src = src.wrapping_add(20);
        dst = dst.wrapping_add(16);
    }
}

/// The same for sprites: four numbers each, `step` bytes apart.
fn obj_affine(bus: &mut Bus, mut src: u32, mut dst: u32, count: u32, step: u32) {
    for _ in 0..count {
        let (scale_x, scale_y) = (r16(bus, src) as i16 as i32, r16(bus, src.wrapping_add(2)) as i16 as i32);
        let angle = r16(bus, src.wrapping_add(4)) as u32 >> 8;
        let (sin, cos) = (sine(angle), cosine(angle));
        let numbers = [(scale_x * cos) >> 14, -((scale_x * sin) >> 14), (scale_y * sin) >> 14, (scale_y * cos) >> 14];
        for v in numbers {
            bus.write16(dst, v as u16, Access::N);
            dst = dst.wrapping_add(step);
        }
        src = src.wrapping_add(8);
    }
}

/// `RegisterRamReset`: clear the memory and registers `what` names.
fn reset_memory(bus: &mut Bus, what: u32) {
    let zeros = |bus: &mut Bus, from: u32, to: u32| {
        for reg in (from..to).step_by(2) {
            bus.write16(0x0400_0000 + reg, 0, Access::N);
        }
    };
    // The screen goes blank first, whatever is asked.
    bus.write16(0x0400_0000, 0x0080, Access::N);
    if what & 0x01 != 0 {
        bus.ewram.fill(0);
    }
    if what & 0x02 != 0 {
        // All but the top, where the stacks and the BIOS's own notes are.
        bus.iwram[..0x7E00].fill(0);
    }
    bus.ppu.sync(bus.now);
    if what & 0x04 != 0 {
        bus.ppu.palette.fill(0);
    }
    if what & 0x08 != 0 {
        bus.ppu.vram.fill(0);
    }
    if what & 0x10 != 0 {
        bus.ppu.oam.fill(0);
    }
    if what & 0x20 != 0 {
        zeros(bus, 0x120, 0x12C);
        bus.write16(0x0400_0134, 0x8000, Access::N);
        zeros(bus, 0x140, 0x142);
        zeros(bus, 0x150, 0x15A);
    }
    if what & 0x40 != 0 {
        zeros(bus, 0x60, 0x88);
        bus.write16(0x0400_0088, 0x0200, Access::N);
        zeros(bus, 0x90, 0xA8);
    }
    if what & 0x80 != 0 {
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
    let [a, b, c, d] = [cpu.r[0], cpu.r[1], cpu.r[2], cpu.r[3]];
    // Asked to unpack from where there's no memory, the handheld's BIOS
    // reads a header and writes nothing (measured by running it here with
    // a source of 0xFFFFFFFF, which two games pass it).
    if (0x10..=0x18).contains(&number) && !(0x0200_0000..0x1000_0000).contains(&a) {
        cpu.r[0] = a.wrapping_add(4);
        return Outcome::Return;
    }
    match number {
        0x00 | 0x26 => {
            soft_reset(cpu, bus);
            return Outcome::Jumped;
        }
        0x01 => reset_memory(bus, a),
        0x02 => bus.write8(0x0400_0301, 0, Access::N),
        0x03 => bus.write8(0x0400_0301, 0x80, Access::N),
        0x04 => return Outcome::Wait,
        // The end of a frame, and not one that's already gone by.
        0x05 => {
            (cpu.r[0], cpu.r[1]) = (1, 1);
            return Outcome::Wait;
        }
        0x06 => div(cpu, a as i32, b as i32),
        0x07 => div(cpu, b as i32, a as i32),
        0x08 => cpu.r[0] = sqrt(a),
        0x09 => {
            let (angle, r1, r3) = arctan(a as i32);
            (cpu.r[0], cpu.r[1], cpu.r[3]) = (angle as u32, r1 as u32, r3 as u32);
        }
        0x0A => {
            cpu.r[0] = arctan2(a as i32, b as i32);
            cpu.r[3] = 0x170;
        }
        0x0B => copy(bus, a, b, c & 0x1F_FFFF, c & 1 << 24 != 0, c & 1 << 26 != 0),
        // Eight words at a time: a count that isn't a multiple is rounded up.
        0x0C => copy(bus, a, b, (c & 0x1F_FFFF).div_ceil(8) * 8, c & 1 << 24 != 0, true),
        // The sum of the handheld's BIOS, which a game may check.
        0x0D => cpu.r[0] = 0xBAAE_187F,
        0x0E => bg_affine(bus, a, b, c),
        0x0F => obj_affine(bus, a, b, c, d),
        0x10 => bit_unpack(bus, a, b, c),
        0x11 | 0x12 => {
            let data = lz77(bus, a);
            put(bus, b, &data, if number == 0x11 { 1 } else { 2 });
        }
        0x13 => {
            let data = huffman(bus, a);
            put(bus, b, &data, 4);
        }
        0x14 | 0x15 => {
            let data = run_length(bus, a);
            put(bus, b, &data, if number == 0x14 { 1 } else { 2 });
        }
        0x16 | 0x17 => {
            let data = differences(bus, a, 1);
            put(bus, b, &data, if number == 0x16 { 1 } else { 2 });
        }
        0x18 => {
            let data = differences(bus, a, 2);
            put(bus, b, &data, 2);
        }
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
            assert_eq!(sqrt(n), root, "{n}");
        }
    }

    #[test]
    fn angles_come_out_in_sixteenths_of_a_turn() {
        // A tangent of 1 is an eighth of a turn, 0x2000 of 0x10000: the
        // BIOS's sum comes one short.
        assert_eq!(arctan(0x4000).0, 0x1FFF);
        assert_eq!(arctan(0).0, 0);
        assert_eq!(arctan2(100, 0), 0);
        assert_eq!(arctan2(0, 100), 0x4000);
        assert_eq!(arctan2(-100, 0), 0x8000);
        assert_eq!(arctan2(0, -100), 0xC000);
        assert_eq!(arctan2(100, 100), 0x1FFF);
        assert_eq!(arctan2(-100, -100), 0xA001);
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
        assert_eq!(call(&mut cpu, &mut bus, 0x06), Outcome::Return);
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
