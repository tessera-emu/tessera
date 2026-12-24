//! The Famicom Disk System: the RAM adapter that sits in the cartridge slot,
//! and the drive on its cable.
//!
//! The adapter has 32 KiB of RAM from 0x6000, where the BIOS at 0xE000 loads
//! a disk's files, 8 KiB for the patterns, a timer, the drive's registers
//! and a sound channel. A disk side goes by the head once from the outside
//! in, a byte about every 150 CPU cycles, and games read and write it as it
//! does.
//!
//! The drive and the sound channel follow Mesen's (`Fds.cpp`, `FdsAudio.cpp`,
//! `ModChannel.h`, `BaseFdsChannel.h`, `FdsLoader.cpp`; GPL-3.0).

use std::sync::Arc;

use tessera_core::StateError;

use super::chip::{Chip, Io, PULSE};
use super::{Banks, PRG_RAM};
use crate::cartridge::{Header, Mirroring};

/// The bytes of a side in a `.fds` file.
pub const SIDE: usize = 65_500;

/// Cycles from the head's return to the outside until it reads again.
const REWIND: u32 = 50_000;
/// Cycles a byte takes to go by. Mesen has 149: at 150, Ai Senshi Nicol's
/// NMI lands between two writes of a PPU address.
const BYTE: u32 = 149;
/// Cycles with no disk in while sides are changed: about a second.
const SWAP: u32 = 1_800_000;

/// A side as the head finds it: the file's blocks, each after a gap and a
/// start mark and with its checksum after, as the BIOS expects them. `.fds`
/// files leave those out.
fn with_gaps(side: &[u8]) -> Vec<u8> {
    let at = |i: usize| side.get(i).copied().unwrap_or(0) as usize;
    // 28,300 bits of gap before the first block.
    let mut out = vec![0; 28_300 / 8];
    let mut i = 0;
    while i < SIDE {
        let len = match at(i) {
            // The disk's header, the number of files, and a file's header.
            1 => 56,
            2 => 2,
            3 => 16,
            // A file, as long as its header said.
            4 => 1 + (at(i.wrapping_sub(3)) | at(i.wrapping_sub(2)) << 8),
            // Something else: the rest of the side as it is.
            _ => {
                out.push(0x80);
                out.extend_from_slice(side.get(i..).unwrap_or_default());
                break;
            }
        };
        if i + len >= side.len() {
            break;
        }
        out.push(0x80);
        out.extend_from_slice(&side[i..i + len]);
        // The checksum isn't in the file; the BIOS doesn't look at it.
        out.extend_from_slice(&[0x4D, 0x62]);
        // 976 bits of gap after a block.
        out.resize(out.len() + 976 / 8, 0);
        i += len;
    }
    out.resize(out.len().max(SIDE), 0);
    out
}

/// The sides in a `.fds` file, with or without its header.
pub fn sides(data: &[u8]) -> Option<Vec<&[u8]>> {
    let data = match data.strip_prefix(b"FDS\x1A") {
        Some(_) => data.get(16..)?,
        None => data,
    };
    let sides: Vec<&[u8]> = data.as_chunks::<SIDE>().0.iter().map(|s| &s[..]).collect();
    (!sides.is_empty() && sides.len() <= 16 && sides[0].starts_with(b"\x01*NINTENDO-HVC*")).then_some(sides)
}

/// An envelope: the volume's, and the modulator's.
#[derive(Clone, Default)]
struct Envelope {
    speed: u8,
    gain: u8,
    off: bool,
    up: bool,
    frequency: u16,
    timer: u32,
    /// 0x408A, which the BIOS sets to 0xE8.
    master: u8,
}

impl Envelope {
    fn write(&mut self, reg: u16, v: u8) {
        match reg & 3 {
            0 => {
                self.speed = v & 0x3F;
                self.up = v & 0x40 != 0;
                self.off = v & 0x80 != 0;
                self.restart();
                if self.off {
                    self.gain = self.speed;
                }
            }
            2 => self.frequency = self.frequency & 0x0F00 | v as u16,
            3 => self.frequency = self.frequency & 0x00FF | (v as u16 & 0x0F) << 8,
            _ => {}
        }
    }

    fn restart(&mut self) {
        self.timer = 8 * (self.speed as u32 + 1) * self.master as u32;
    }

    fn runs(&self) -> bool {
        !self.off && self.master > 0
    }

    /// `true` when the gain was stepped.
    fn tick(&mut self) -> bool {
        if !self.runs() {
            return false;
        }
        self.timer = self.timer.wrapping_sub(1);
        if self.timer != 0 {
            return false;
        }
        self.restart();
        if self.up && self.gain < 32 {
            self.gain += 1;
        } else if !self.up && self.gain > 0 {
            self.gain -= 1;
        }
        true
    }

    /// Calls of `tick` that leave the gain alone.
    fn steady(&self) -> u32 {
        if self.runs() {
            self.timer.wrapping_sub(1)
        } else {
            u32::MAX
        }
    }

    fn sync(&mut self, io: &mut Io) -> Result<(), StateError> {
        io.u8s([&mut self.speed, &mut self.gain, &mut self.master])?;
        self.speed &= 0x3F;
        self.gain &= 0x3F;
        io.bools([&mut self.off, &mut self.up])?;
        io.u16s([&mut self.frequency])?;
        self.frequency &= 0x0FFF;
        io.u32(&mut self.timer)
    }
}

/// The sound channel: 64 steps of a wave the game writes, with a second
/// table bending its pitch.
#[derive(Clone)]
struct Sound {
    wave: [u8; 64],
    wave_write: bool,
    volume: Envelope,
    bend: Envelope,
    no_envelopes: bool,
    halted: bool,
    master_volume: u8,
    wave_sum: u16,
    wave_at: u8,
    out: u8,
    // The modulator.
    counter: i8,
    bend_off: bool,
    table: [u8; 64],
    table_at: u8,
    bend_sum: u16,
    bent: i32,
}

impl Sound {
    fn new() -> Self {
        let envelope = Envelope {
            master: 0xE8,
            ..Envelope::default()
        };
        Self {
            wave: [0; 64],
            wave_write: false,
            volume: envelope.clone(),
            bend: envelope,
            no_envelopes: false,
            halted: false,
            master_volume: 0,
            wave_sum: 0,
            wave_at: 0,
            out: 0,
            counter: 0,
            bend_off: false,
            table: [0; 64],
            table_at: 0,
            bend_sum: 0,
            bent: 0,
        }
    }

    fn set_counter(&mut self, v: i32) {
        // Seven bits, signed.
        self.counter = ((v + 64).rem_euclid(128) - 64) as i8;
    }

    /// How far the modulator bends the pitch, as the NESdev wiki works it
    /// out.
    fn bend_pitch(&mut self) {
        let counter = self.counter as i32;
        let mut t = counter * self.bend.gain as i32;
        let rest = t & 0xF;
        t >>= 4;
        if rest > 0 && t & 0x80 == 0 {
            t += if counter < 0 { -1 } else { 2 };
        }
        if t >= 192 {
            t -= 256;
        } else if t < -64 {
            t += 256;
        }
        t *= self.volume.frequency as i32;
        let rest = t & 0x3F;
        t >>= 6;
        if rest >= 32 {
            t += 1;
        }
        self.bent = t;
    }

    fn bends(&self) -> bool {
        !self.bend_off && self.bend.frequency > 0
    }

    /// What the wave moves on by each cycle.
    fn pitch(&self) -> i32 {
        self.volume.frequency as i32 + self.bent
    }

    /// What goes out, by where the wave is now. It holds while the wave can
    /// be written.
    fn level(&self) -> u8 {
        if self.wave_write {
            return self.out;
        }
        const VOLUMES: [u32; 4] = [36, 24, 17, 14];
        let level = self.volume.gain.min(32) as u32 * VOLUMES[self.master_volume as usize & 3];
        (self.wave[self.wave_at as usize & 63] as u32 * level / 1152) as u8
    }

    /// One CPU cycle.
    fn clock(&mut self) {
        if !self.halted && !self.no_envelopes {
            self.volume.tick();
            if self.bend.tick() {
                self.bend_pitch();
            }
        }
        if self.bends() {
            let (sum, over) = self.bend_sum.overflowing_add(self.bend.frequency);
            self.bend_sum = sum;
            if over {
                const STEPS: [i32; 8] = [0, 1, 2, 4, 0, -4, -2, -1];
                let step = self.table[self.table_at as usize & 63] as usize & 7;
                // The fifth sets it back to the middle.
                let to = if step == 4 { 0 } else { self.counter as i32 + STEPS[step] };
                self.set_counter(to);
                self.table_at = (self.table_at + 1) & 63;
                self.bend_pitch();
            }
        }
        self.out = self.level();
        let pitch = self.pitch();
        if !self.halted && pitch > 0 {
            let (sum, over) = self.wave_sum.overflowing_add(pitch as u16);
            self.wave_sum = sum;
            if over {
                self.wave_at = (self.wave_at + 1) & 63;
            }
        }
    }

    /// Calls of `clock` that leave `out` as it is.
    fn steady(&self) -> u32 {
        // What a step would show next cycle is worked out from this one's.
        let until = |sum: u16, by: i32| match by {
            1.. => (0x1_0000 - sum as u32).div_ceil(by as u32) - 1,
            _ => u32::MAX,
        };
        // The wave's last step shows on the next cycle.
        if self.level() != self.out {
            return 0;
        }
        let mut n = u32::MAX;
        if !self.halted && !self.no_envelopes {
            n = n.min(self.volume.steady()).min(self.bend.steady());
        }
        if self.bends() {
            n = n.min(until(self.bend_sum, self.bend.frequency as i32));
        }
        if !self.halted {
            n = n.min(until(self.wave_sum, self.pitch()));
        }
        n
    }

    fn read(&self, addr: u16, open_bus: u8) -> Option<u8> {
        let v = match addr {
            // With writing off, wherever the wave is shows everywhere.
            0x4040..=0x407F if self.wave_write => self.wave[addr as usize & 63],
            0x4040..=0x407F => self.wave[self.wave_at as usize & 63],
            0x4090 => self.volume.gain,
            0x4092 => self.bend.gain,
            _ => return None,
        };
        Some(open_bus & 0xC0 | v)
    }

    fn write(&mut self, addr: u16, v: u8) {
        match addr {
            0x4040..=0x407F if self.wave_write => self.wave[addr as usize & 63] = v & 0x3F,
            0x4080 | 0x4082 => {
                self.volume.write(addr, v);
                self.bend_pitch();
            }
            0x4083 => {
                self.no_envelopes = v & 0x40 != 0;
                self.halted = v & 0x80 != 0;
                if self.halted {
                    self.wave_at = 0;
                }
                if self.no_envelopes {
                    self.volume.restart();
                    self.bend.restart();
                }
                self.volume.write(addr, v);
                self.bend_pitch();
            }
            0x4084 => {
                self.bend.write(addr, v);
                self.bend_pitch();
            }
            0x4085 => {
                self.set_counter((v & 0x7F) as i32);
                self.bend_pitch();
            }
            0x4086 => self.bend.write(addr, v),
            0x4087 => {
                self.bend.write(addr, v);
                self.bend_off = v & 0x80 != 0;
                if self.bend_off {
                    self.bend_sum = 0;
                }
            }
            // Only with the modulator off: two steps of its table at once.
            0x4088 if self.bend_off => {
                let at = self.table_at as usize;
                self.table[at & 63] = v & 7;
                self.table[(at + 1) & 63] = v & 7;
                self.table_at = (self.table_at + 2) & 63;
            }
            0x4089 => {
                self.master_volume = v & 3;
                self.wave_write = v & 0x80 != 0;
            }
            0x408A => {
                self.volume.master = v;
                self.bend.master = v;
            }
            _ => {}
        }
    }

    fn sync(&mut self, io: &mut Io) -> Result<(), StateError> {
        io.bytes(&mut self.wave)?;
        io.bytes(&mut self.table)?;
        self.volume.sync(io)?;
        self.bend.sync(io)?;
        io.bools([
            &mut self.wave_write,
            &mut self.no_envelopes,
            &mut self.halted,
            &mut self.bend_off,
        ])?;
        let mut counter = self.counter as u8;
        io.u8s([
            &mut self.master_volume,
            &mut self.wave_at,
            &mut self.out,
            &mut self.table_at,
            &mut counter,
        ])?;
        self.set_counter(counter as i8 as i32);
        io.u16s([&mut self.wave_sum, &mut self.bend_sum])?;
        io.i32(&mut self.bent)?;
        for v in self.wave.iter_mut() {
            *v &= 0x3F;
        }
        self.out = self.out.min(63);
        self.bent = self.bent.clamp(-0x4000, 0x4000);
        Ok(())
    }
}

#[derive(Clone)]
pub struct Fds {
    // The timer.
    reload: u16,
    counter: u16,
    timer_on: bool,
    repeats: bool,
    timer_irq: bool,
    /// 0x4023: the drive's registers and the sound's can be switched off.
    disk_regs: bool,
    sound_regs: bool,
    // 0x4025.
    motor: bool,
    reset_transfer: bool,
    reading: bool,
    horizontal: bool,
    crc_control: bool,
    ready: bool,
    irq_each_byte: bool,
    write_data: u8,
    read_data: u8,
    /// 0x4026, read back at 0x4033.
    port: u8,
    disk_irq: bool,
    transferred: bool,
    end_of_head: bool,
    /// The side in the drive.
    side: Option<u8>,
    /// The side going in, and the cycles until it's there.
    swap: Option<(u8, u32)>,
    /// Where the head is on the side, in bytes.
    position: u32,
    delay: u32,
    crc: u16,
    crc_control_before: bool,
    gap_ended: bool,
    scanning: bool,
    /// Every side as the head finds it, one after another.
    disk: Vec<u8>,
    /// Where each side starts in `disk`, and the end of the last.
    starts: Vec<usize>,
    /// The disk as the file has it, which states are kept as changes to.
    file: Arc<[u8]>,
    /// The game wrote to the disk since this was last asked.
    changed: bool,
    sound: Sound,
}

impl Fds {
    pub fn new() -> Self {
        Self {
            reload: 0,
            counter: 0,
            timer_on: false,
            repeats: false,
            timer_irq: false,
            disk_regs: true,
            sound_regs: true,
            motor: false,
            reset_transfer: false,
            reading: false,
            horizontal: false,
            crc_control: false,
            ready: false,
            irq_each_byte: false,
            write_data: 0,
            read_data: 0,
            port: 0,
            disk_irq: false,
            transferred: false,
            end_of_head: false,
            side: None,
            swap: None,
            position: 0,
            delay: 0,
            crc: 0,
            crc_control_before: false,
            gap_ended: true,
            scanning: false,
            disk: Vec::new(),
            starts: vec![0],
            file: Arc::from([]),
            changed: false,
            sound: Sound::new(),
        }
    }

    /// The disk goes in, its first side up.
    pub fn insert(&mut self, sides: &[&[u8]]) {
        self.disk.clear();
        self.starts = vec![0];
        for side in sides {
            self.disk.extend(with_gaps(side));
            self.starts.push(self.disk.len());
        }
        self.file = Arc::from(&self.disk[..]);
        self.side = (!sides.is_empty()).then_some(0);
    }

    /// The console is switched off and on: the disk stays as it is.
    pub fn power(&mut self) {
        let side = self.swap.map(|s| s.0).or(self.side);
        let fresh = Self {
            disk: std::mem::take(&mut self.disk),
            starts: std::mem::take(&mut self.starts),
            file: self.file.clone(),
            changed: self.changed,
            side,
            ..Self::new()
        };
        *self = fresh;
    }

    pub fn sides(&self) -> usize {
        self.starts.len() - 1
    }

    /// The side in the drive, or on its way in.
    pub fn side(&self) -> Option<usize> {
        self.swap.map(|s| s.0).or(self.side).map(usize::from)
    }

    /// The disk comes out, and goes back in a moment later with `side` up.
    pub fn turn_to(&mut self, side: usize) {
        if side < self.sides() {
            self.side = None;
            self.swap = Some((side as u8, SWAP));
        }
    }

    /// Everything on the disk, as it is now: what a save file holds.
    pub fn disk(&self) -> &[u8] {
        &self.disk
    }

    /// `false` if `data` isn't this disk's.
    pub fn load_disk(&mut self, data: &[u8]) -> bool {
        if data.len() != self.disk.len() {
            return false;
        }
        self.disk.copy_from_slice(data);
        true
    }

    pub fn take_changed(&mut self) -> bool {
        std::mem::take(&mut self.changed)
    }

    fn side_bytes(&self) -> Option<std::ops::Range<usize>> {
        let side = self.side? as usize;
        Some(self.starts[side]..self.starts[side + 1])
    }

    fn add_to_crc(&mut self, v: u8) {
        self.crc ^= v as u16;
        for _ in 0..8 {
            let carry = self.crc & 1 != 0;
            self.crc >>= 1;
            if carry {
                self.crc ^= 0x8408;
            }
        }
    }

    fn clock_timer(&mut self) {
        if !self.timer_on {
            return;
        }
        if self.counter == 0 {
            self.timer_irq = true;
            self.counter = self.reload;
            self.timer_on = self.repeats;
        } else {
            self.counter -= 1;
        }
    }

    /// A cycle of the drive.
    fn clock_drive(&mut self) {
        if let Some((side, left)) = &mut self.swap {
            *left -= 1;
            if *left == 0 {
                self.side = Some(*side);
                self.swap = None;
            }
        }
        let Some(bytes) = self.side_bytes().filter(|_| self.motor) else {
            // No disk, or it isn't turning: the head goes back to the start.
            self.end_of_head = true;
            self.scanning = false;
            return;
        };
        if self.reset_transfer && !self.scanning {
            return;
        }
        if self.end_of_head {
            self.delay = REWIND;
            self.end_of_head = false;
            self.position = 0;
            self.gap_ended = false;
            return;
        }
        if self.delay > 0 {
            self.delay -= 1;
            return;
        }
        self.scanning = true;
        let at = bytes.start + self.position as usize;
        let mut irq = self.irq_each_byte;
        if self.reading {
            let v = self.disk[at];
            if !self.crc_control_before {
                self.add_to_crc(v);
            }
            if !self.ready {
                self.gap_ended = false;
                self.crc = 0;
            } else if v != 0 && !self.gap_ended {
                // The mark that ends a gap comes without an interrupt.
                self.gap_ended = true;
                irq = false;
            }
            if self.gap_ended {
                self.transferred = true;
                self.read_data = v;
                self.disk_irq |= irq;
            }
        } else {
            let mut v = 0;
            if !self.crc_control {
                self.transferred = true;
                v = self.write_data;
                self.disk_irq |= irq;
            }
            if !self.ready {
                v = 0;
                self.crc = 0;
            }
            if !self.crc_control {
                self.add_to_crc(v);
            } else {
                v = self.crc as u8;
                self.crc >>= 8;
            }
            if self.disk[at] != v {
                self.disk[at] = v;
                self.changed = true;
            }
            self.gap_ended = false;
        }
        self.crc_control_before = self.crc_control;
        self.position += 1;
        if self.position as usize >= bytes.len() {
            self.motor = false;
            // Kosodate Gokko's copier waits for an interrupt about when the
            // head reaches the end.
            self.disk_irq |= self.irq_each_byte;
        } else {
            self.delay = BYTE;
        }
    }
}

impl std::fmt::Debug for Fds {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Fds")
            .field("side", &self.side)
            .field("position", &self.position)
            .field("motor", &self.motor)
            .finish_non_exhaustive()
    }
}

impl Chip for Fds {
    fn answers(&self, addr: u16) -> bool {
        (0x4020..0x4100).contains(&addr)
    }

    fn write(&mut self, _: &Header, addr: u16, v: u8) -> bool {
        if !self.disk_regs && (0x4024..=0x4026).contains(&addr) || !self.sound_regs && addr >= 0x4040 {
            return false;
        }
        match addr {
            0x4020 => self.reload = self.reload & 0xFF00 | v as u16,
            0x4021 => self.reload = self.reload & 0x00FF | (v as u16) << 8,
            0x4022 => {
                self.repeats = v & 1 != 0;
                self.timer_on = v & 2 != 0 && self.disk_regs;
                if self.timer_on {
                    self.counter = self.reload;
                } else {
                    self.timer_irq = false;
                }
            }
            0x4023 => {
                self.disk_regs = v & 1 != 0;
                self.sound_regs = v & 2 != 0;
                if !self.disk_regs {
                    self.timer_on = false;
                    self.timer_irq = false;
                    self.disk_irq = false;
                }
            }
            0x4024 => {
                self.write_data = v;
                self.transferred = false;
                self.disk_irq = false;
            }
            0x4025 => {
                self.motor = v & 0x01 != 0;
                self.reset_transfer = v & 0x02 != 0;
                self.reading = v & 0x04 != 0;
                let horizontal = v & 0x08 != 0;
                self.crc_control = v & 0x10 != 0;
                self.ready = v & 0x40 != 0;
                self.irq_each_byte = v & 0x80 != 0;
                self.disk_irq = false;
                return std::mem::replace(&mut self.horizontal, horizontal) != horizontal;
            }
            0x4026 => self.port = v,
            0x4040.. => self.sound.write(addr, v),
            _ => {}
        }
        false
    }

    fn map(&self, _: &Header, b: &mut Banks) {
        // RAM from 0x6000 to 0xDFFF, then the BIOS.
        b.ram = 0;
        b.prg = [PRG_RAM | 1, PRG_RAM | 2, PRG_RAM | 3, 0];
        b.nametables = if self.horizontal {
            Mirroring::Horizontal.pages()
        } else {
            Mirroring::Vertical.pages()
        };
    }

    fn reads(&self) -> bool {
        true
    }

    fn read(&mut self, addr: u16, open_bus: u8) -> Option<u8> {
        if self.sound_regs && addr >= 0x4040 {
            return self.sound.read(addr, open_bus);
        }
        if !self.disk_regs {
            return None;
        }
        let out = self.side.is_none();
        match addr {
            0x4030 => {
                let v = open_bus & 0x24
                    | self.timer_irq as u8
                    | (self.transferred as u8) << 1
                    | (self.horizontal as u8) << 3;
                self.transferred = false;
                self.timer_irq = false;
                self.disk_irq = false;
                Some(v)
            }
            0x4031 => {
                self.transferred = false;
                self.disk_irq = false;
                Some(self.read_data)
            }
            // No disk, not ready, and can't be written.
            0x4032 => Some(open_bus & 0xF8 | out as u8 | ((out || !self.scanning) as u8) << 1 | (out as u8) << 2),
            // The battery is always good.
            0x4033 => Some(self.port),
            _ => None,
        }
    }

    fn clocked(&self) -> bool {
        true
    }

    fn clock(&mut self) -> bool {
        self.clock_timer();
        self.sound.clock();
        self.clock_drive();
        false
    }

    fn irq(&self) -> bool {
        self.timer_irq || self.disk_irq
    }

    fn sounds(&self) -> bool {
        true
    }

    fn sound(&self) -> f32 {
        // At its loudest, about 2.4 times a pulse channel.
        self.sound.out as f32 * (2.4 * PULSE / 63.0)
    }

    fn sound_steady(&self) -> u32 {
        self.sound.steady()
    }

    fn fds(&self) -> Option<&Fds> {
        Some(self)
    }

    fn fds_mut(&mut self) -> Option<&mut Fds> {
        Some(self)
    }

    fn sync(&mut self, io: &mut Io) -> Result<(), StateError> {
        io.u16s([&mut self.reload, &mut self.counter, &mut self.crc])?;
        io.bools([
            &mut self.timer_on,
            &mut self.repeats,
            &mut self.timer_irq,
            &mut self.disk_regs,
            &mut self.sound_regs,
            &mut self.motor,
            &mut self.reset_transfer,
            &mut self.reading,
            &mut self.horizontal,
            &mut self.crc_control,
            &mut self.ready,
            &mut self.irq_each_byte,
            &mut self.disk_irq,
            &mut self.transferred,
            &mut self.end_of_head,
            &mut self.crc_control_before,
            &mut self.gap_ended,
            &mut self.scanning,
        ])?;
        io.u8s([&mut self.write_data, &mut self.read_data, &mut self.port])?;
        // 0xFF for no side.
        let sides = self.sides();
        let side_in = |v: u8| (v as usize) < sides;
        let (mut side, mut to) = (self.side.unwrap_or(0xFF), self.swap.map_or(0xFF, |s| s.0));
        let mut left = self.swap.map_or(0, |s| s.1);
        io.u8s([&mut side, &mut to])?;
        io.u32(&mut left)?;
        self.side = side_in(side).then_some(side);
        self.swap = side_in(to).then_some((to, left.clamp(1, SWAP)));
        io.u32(&mut self.position)?;
        io.u32(&mut self.delay)?;
        let len = self.side_bytes().map_or(0, |b| b.len() as u32);
        self.position = self.position.min(len.saturating_sub(1));
        self.delay = self.delay.min(REWIND);
        self.sound.sync(io)?;
        // The disk, as what's different from the file: a place, a length
        // and the bytes, until a length of none.
        match io {
            Io::Save(w) => {
                let mut i = 0;
                while i < self.disk.len() {
                    if self.disk[i] == self.file[i] {
                        i += 1;
                        continue;
                    }
                    let from = i;
                    while i < self.disk.len() && i - from < 0xFFFF && self.disk[i] != self.file[i] {
                        i += 1;
                    }
                    w.u32(from as u32);
                    w.u16((i - from) as u16);
                    w.bytes(&self.disk[from..i]);
                }
                w.u32(0);
                w.u16(0);
            }
            Io::Load(r) => {
                let mut disk = self.file.to_vec();
                loop {
                    let (from, len) = (r.u32()? as usize, r.u16()? as usize);
                    if len == 0 {
                        break;
                    }
                    let to = disk.get_mut(from..from + len).ok_or(StateError::UnexpectedEof)?;
                    r.bytes_into(to)?;
                }
                // A state from before the last save has an older disk.
                self.changed |= disk != self.disk;
                self.disk = disk;
            }
        }
        Ok(())
    }

    fn boxed(&self) -> Box<dyn Chip> {
        Box::new(self.clone())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A side with a header, two files and nothing after.
    fn side() -> Vec<u8> {
        let mut s = vec![1];
        s.extend_from_slice(b"*NINTENDO-HVC*");
        s.resize(56, 0);
        s.extend_from_slice(&[2, 2]);
        for (n, len) in [(0u8, 300usize), (1, 40)] {
            let mut header = [0u8; 16];
            (header[0], header[1]) = (3, n);
            header[13..15].copy_from_slice(&(len as u16).to_le_bytes());
            s.extend_from_slice(&header);
            s.push(4);
            s.extend((0..len).map(|i| (i as u8) ^ n.wrapping_mul(0x55) | 1));
        }
        s.resize(SIDE, 0);
        s
    }

    #[test]
    fn a_file_is_cut_into_sides() {
        let one = side();
        let mut file = b"FDS\x1A\x02".to_vec();
        file.resize(16, 0);
        file.extend_from_slice(&one);
        file.extend_from_slice(&one);
        assert_eq!(sides(&file).map(|s| s.len()), Some(2));
        assert_eq!(sides(&file[16..]).map(|s| s.len()), Some(2));
        assert_eq!(sides(&file[16..16 + SIDE + 9]).map(|s| s.len()), Some(1));
        assert!(sides(&file[17..]).is_none());
        assert!(sides(&[]).is_none());
    }

    #[test]
    fn blocks_get_their_gaps_marks_and_checksums() {
        let gapped = with_gaps(&side());
        let first = 28_300 / 8;
        assert!(gapped[..first].iter().all(|&b| b == 0));
        assert_eq!(&gapped[first..first + 3], &[0x80, 1, b'*']);
        // The header's 56 bytes, the checksum's two, then the gap.
        let next = first + 1 + 56 + 2 + 976 / 8;
        assert_eq!(&gapped[next..next + 3], &[0x80, 2, 2]);
        assert!(gapped.len() >= SIDE);
    }

    /// The drive reads what the game asks for back as it was in the file,
    /// a byte at a time, and says when each is there.
    #[test]
    fn the_head_hands_over_each_block() {
        let header = Header::disk();
        let mut fds = Fds::new();
        let one = side();
        fds.insert(&[&one]);
        // The motor on, reading, with the transfer held in reset.
        fds.write(&header, 0x4025, 0x2F);
        fds.write(&header, 0x4025, 0x2D);
        let mut read = Vec::new();
        for _ in 0..REWIND + 20 * 4000 * BYTE {
            fds.clock();
            // Past the gap, each block's bytes are wanted.
            if fds.read(0x4032, 0).unwrap() & 2 == 0 && !fds.ready {
                fds.write(&header, 0x4025, 0x6D);
            }
            if fds.read(0x4030, 0).unwrap() & 2 != 0 {
                read.push(fds.read(0x4031, 0).unwrap());
                if read.len() == 57 {
                    break;
                }
            }
        }
        // The mark, then the block.
        assert_eq!((read[0], &read[1..]), (0x80, &one[..56]));
    }

    #[test]
    fn the_sound_holds_as_long_as_it_says() {
        let header = Header::disk();
        let mut seed = 3u32;
        let mut random = || {
            seed ^= seed << 13;
            seed ^= seed >> 17;
            seed ^= seed << 5;
            seed
        };
        let mut fds = Fds::new();
        fds.write(&header, 0x4089, 0x80);
        for i in 0..64 {
            fds.write(&header, 0x4040 + i, random() as u8);
        }
        fds.write(&header, 0x4089, 0);
        let (mut changes, mut held) = (0, 0u32);
        for _ in 0..600_000 {
            if random() % 700 == 0 {
                let reg = [0x4080, 0x4082, 0x4083, 0x4084, 0x4085, 0x4086, 0x4087, 0x4088, 0x408A][random() as usize % 9];
                let v = match reg {
                    // Mostly playing, with the modulator on.
                    0x4083 | 0x4087 => random() as u8 & if random() % 8 == 0 { 0xFF } else { 0x0F },
                    0x4080 | 0x4084 => random() as u8 & 0x7F,
                    _ => random() as u8,
                };
                fds.write(&header, reg, v);
                held = 0;
            }
            let before = fds.sound();
            if held == 0 {
                fds.clock();
                held = fds.sound_steady();
            } else {
                if held != u32::MAX {
                    held -= 1;
                }
                fds.clock();
                assert!(fds.sound() == before);
            }
            changes += (fds.sound() != before) as u32;
        }
        assert!(changes > 1000, "{changes} changes");
    }

    #[test]
    fn a_state_keeps_what_was_written_to_the_disk() {
        use tessera_core::{StateReader, StateWriter};
        let mut fds = Fds::new();
        let one = side();
        fds.insert(&[&one, &one]);
        let clean = fds.clone();
        let at = fds.disk.len() - 5000;
        fds.disk[at..at + 3].copy_from_slice(&[9, 8, 7]);
        fds.disk[10] = 0x33;
        fds.turn_to(1);
        let mut w = StateWriter::new();
        fds.sync(&mut Io::Save(&mut w)).unwrap();
        let bytes = w.into_bytes();
        assert!(bytes.len() < 1000, "only the changes: {} bytes", bytes.len());
        let mut back = clean;
        back.sync(&mut Io::Load(&mut StateReader::new(&bytes))).unwrap();
        assert!(back.disk == fds.disk && back.side() == Some(1) && back.changed);
    }
}
