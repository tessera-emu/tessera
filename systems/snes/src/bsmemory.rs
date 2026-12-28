//! A Satellaview memory pack: a megabyte of flash memory that the BS-X
//! cartridge, or a game with a slot, reads downloads from and writes them
//! to.
//!
//! The chip is Sharp's LH28F800SUT: sixteen blocks of 64 KiB, each locked
//! or not and each erased as a whole, which takes 300 ms; a write can only
//! clear bits. It is spoken to by commands written to any address of it,
//! which change what a read then gives: the memory, the chip's identity,
//! one of its two page buffers, or its status. A few packs were sold as
//! plain ROM, which answers no command.
//!
//! After bsnes's (`sfc/slot/bsmemory`, GPL-3.0-or-later), whose notes say
//! what was measured on a pack and what is guessed.

use tessera_core::{StateError, StateReader, StateWriter};

/// A pack as sold: a megabyte. A shorter file is the front of one.
pub const SIZE: usize = 0x10_0000;
/// A block: what is erased at once.
const BLOCK: usize = 0x1_0000;
/// The chip's own clock counts microseconds: this many to erase a block,
/// and this many between its looks at what there is to do.
const ERASE: u64 = 300_000;
const IDLE: u64 = 10_000;

/// What a read gives.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Mode {
    Flash,
    Chip,
    Page,
    CompatibleStatus,
    ExtendedStatus,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
struct Block {
    /// How many times it has been erased, which the chip counts.
    erased: u32,
    /// Locked for good, until it is next erased.
    locked: bool,
    /// Waiting to be erased, or being erased.
    erasing: bool,
    // Its status register. `seen_locked` is what the register says of the
    // lock, which is set at power on and only then asked of the chip.
    vpp_low: bool,
    queue_full: bool,
    aborted: bool,
    failed: bool,
    seen_locked: bool,
    ready: bool,
}

impl Block {
    fn status(&self) -> u8 {
        (self.vpp_low as u8) << 2 | (self.queue_full as u8) << 3 | (self.aborted as u8) << 4 | (self.failed as u8) << 5 | (!self.seen_locked as u8) << 6 | (self.ready as u8) << 7
    }

    fn power(&mut self) {
        *self = Block { erased: self.erased, locked: self.locked, erasing: false, vpp_low: false, queue_full: false, aborted: false, failed: false, seen_locked: true, ready: true };
    }
}

#[derive(Clone)]
pub struct Pack {
    /// A pack of plain ROM, which only reads.
    rom: bool,
    data: Vec<u8>,
    /// The pin that lets a locked block be written: the cartridge's to set.
    writable: bool,
    vendor: u16,
    device: u16,
    serial: u64,
    /// The two page buffers, and which is the one in use.
    pages: [[u8; 256]; 2],
    page: bool,
    blocks: Vec<Block>,
    // The status register the older chips had.
    vpp_low: bool,
    write_failed: bool,
    erase_failed: bool,
    ready: bool,
    // The chip's own.
    sleeping: bool,
    failed: bool,
    all_ready: bool,
    mode: Mode,
    ready_busy: u8,
    /// A command as far as it has been written: up to four writes.
    queue: [Option<(u32, u8)>; 4],
    /// Time since the chip last looked at what there is to do, in
    /// millionths of a tick of the console's clock, and how long until it
    /// looks again.
    time: u64,
    wait: u64,
    /// The block whose erasing ends at the next look.
    ending: Option<u8>,
    /// Whether anything has been written or erased since it was made.
    changed: bool,
}

impl Pack {
    /// A flash pack holding `file`, filled out to a megabyte with erased
    /// memory if it is the front of one.
    pub fn flash(file: &[u8]) -> Self {
        let mut data = file.to_vec();
        if data.len() < SIZE {
            data.resize(SIZE, 0xFF);
        }
        // What the buffers hold after the power was off is noise: here the
        // same noise every time.
        let mut seed = 0x2545_F491_4F6C_DD1Du64;
        let mut pages = [[0u8; 256]; 2];
        for byte in pages.iter_mut().flatten() {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            *byte = seed as u8;
        }
        let count = data.len() / BLOCK;
        let mut pack = Self {
            rom: false,
            // The LH28F800SU's, and the 16-megabit chip's for anything
            // larger.
            vendor: 0x00B0,
            device: if data.len() == SIZE { 0x66A8 } else { 0x6688 },
            // Every pack's was its own.
            serial: 0x0001_2345_6789,
            data,
            writable: false,
            pages,
            page: false,
            blocks: vec![Block { erased: 1, locked: true, erasing: false, vpp_low: false, queue_full: false, aborted: false, failed: false, seen_locked: true, ready: true }; count],
            vpp_low: false,
            write_failed: false,
            erase_failed: false,
            ready: true,
            sleeping: false,
            failed: false,
            all_ready: true,
            mode: Mode::Flash,
            ready_busy: 3,
            queue: [None; 4],
            time: 0,
            wait: 0,
            ending: None,
            changed: false,
        };
        pack.power();
        pack
    }

    /// A pack of plain ROM holding `file`.
    pub fn rom(file: &[u8]) -> Self {
        let mut pack = Self::flash(file);
        pack.rom = true;
        pack.data = file.to_vec();
        pack
    }

    /// The power coming on: nothing is being erased, the status registers
    /// are clear, and a read gives the memory.
    pub fn power(&mut self) {
        for block in &mut self.blocks {
            block.power();
        }
        (self.vpp_low, self.write_failed, self.erase_failed, self.ready) = (false, false, false, true);
        (self.page, self.sleeping, self.failed, self.all_ready) = (false, false, false, true);
        self.mode = Mode::Flash;
        self.ready_busy = 3;
        self.queue = [None; 4];
        (self.time, self.wait, self.ending) = (0, 0, None);
    }

    pub fn len(&self) -> usize {
        self.data.len()
    }

    pub fn is_empty(&self) -> bool {
        self.data.is_empty()
    }

    /// The memory as it stands.
    pub fn data(&self) -> &[u8] {
        &self.data
    }

    /// Whether anything in it was written or erased.
    pub fn changed(&self) -> bool {
        self.changed
    }

    /// The cartridge's pin: a locked block is written and erased all the
    /// same while it is held.
    pub fn set_writable(&mut self, writable: bool) {
        self.writable = !self.rom && writable;
    }

    fn count(&self) -> usize {
        self.blocks.len()
    }

    /// The block an address is in.
    fn block(&self, addr: u32) -> usize {
        (addr as usize >> 16) & (self.count() - 1)
    }

    fn compatible_status(&self) -> u8 {
        (self.vpp_low as u8) << 3 | (self.write_failed as u8) << 4 | (self.erase_failed as u8) << 5 | (self.ready as u8) << 7
    }

    fn global_status(&self) -> u8 {
        // A page buffer is always ready and always to be had.
        self.page as u8 | 1 << 1 | 1 << 2 | (self.sleeping as u8) << 4 | (self.failed as u8) << 5 | (self.all_ready as u8) << 7
    }

    /// Time passing: `ticks` of the console's clock, of which there are
    /// `frequency` a second.
    pub fn step(&mut self, ticks: u64, frequency: u64) {
        if self.rom {
            return;
        }
        self.time += ticks * 1_000_000;
        while self.time >= self.wait {
            self.time -= self.wait;
            self.look(frequency);
        }
    }

    /// The chip looking at what there is to do: end the erasing that was
    /// under way, start the next, or say it is ready.
    fn look(&mut self, frequency: u64) {
        if let Some(id) = self.ending.take() {
            let id = id as usize;
            self.blocks[id].erasing = false;
            // Nothing says so when a locked block isn't erased.
            if self.writable || !self.blocks[id].seen_locked {
                self.data[id * BLOCK..(id + 1) * BLOCK].fill(0xFF);
                let block = &mut self.blocks[id];
                block.erased += 1;
                (block.locked, block.seen_locked) = (false, false);
                self.changed = true;
            }
        }
        if let Some(id) = self.blocks.iter().position(|b| b.erasing) {
            self.ending = Some(id as u8);
            self.wait = ERASE * frequency;
            return;
        }
        for block in &mut self.blocks {
            block.ready = true;
        }
        (self.ready, self.all_ready) = (true, true);
        self.wait = IDLE * frequency;
    }

    pub fn read(&self, addr: u32, open: u8) -> u8 {
        if self.data.is_empty() {
            return open;
        }
        if self.rom {
            return self.data[addr as usize % self.data.len()];
        }
        match self.mode {
            // The maker and the chip once each, then two bytes nobody has
            // explained.
            Mode::Chip => match addr {
                0 => self.vendor as u8,
                1 => self.device as u8,
                _ if addr & 7 == 2 => 0x63,
                _ => 0x20,
            },
            Mode::Page => self.pages[self.page as usize][addr as usize & 0xFF],
            Mode::CompatibleStatus => self.compatible_status(),
            Mode::ExtendedStatus => match addr & 0xFFFF {
                2 => self.blocks[self.block(addr)].status(),
                4 => self.global_status(),
                _ => 0,
            },
            Mode::Flash => self.data[(self.block(addr) * BLOCK) | (addr as usize & 0xFFFF)],
        }
    }

    pub fn write(&mut self, addr: u32, value: u8) {
        if self.data.is_empty() || self.rom {
            return;
        }
        if let Some(free) = self.queue.iter_mut().find(|q| q.is_none()) {
            *free = Some((addr & 0xFF_FFFF, value));
        }
        let queue = self.queue;
        let size = queue.iter().flatten().count();
        let at = |i: usize| queue[i].map_or(0, |q| q.0);
        let data = |i: usize| queue[i].map_or(0, |q| q.1);
        // A sixteen-bit number in a command comes low byte first at an
        // even address and high byte first at an odd one.
        let word = || if at(1) & 1 == 0 { data(1) as u16 | (data(2) as u16) << 8 } else { data(2) as u16 | (data(1) as u16) << 8 };
        // Most commands that change the memory want this after them.
        let confirmed = data(1) == 0xD0;
        match data(0) {
            // Write the page buffer to the memory: the count less one, in
            // two writes, the second of them to where it goes.
            0x0C => {
                if size < 3 {
                    return;
                }
                let (count, to) = (word() as u32, at(2));
                for addr in to..=to + count {
                    let byte = self.pages[self.page as usize][addr as usize & 0xFF];
                    self.program(addr, byte);
                }
                self.page ^= true;
                self.mode = Mode::CompatibleStatus;
            }
            // Write a byte.
            0x10 | 0x40 => {
                if size < 2 {
                    return;
                }
                self.program(at(1), data(1));
                self.mode = Mode::CompatibleStatus;
            }
            // Erase a block.
            0x20 => {
                if size < 2 {
                    return;
                }
                if confirmed {
                    self.erase(self.block(at(1)));
                    self.mode = Mode::CompatibleStatus;
                } else {
                    self.fail();
                }
            }
            // What the pack is, into the page buffer: "MP", its size and
            // its serial number. Not in the data sheet of the chip without
            // the suffix.
            0x38 => {
                if size < 2 {
                    return;
                }
                if confirmed {
                    let serial = self.serial.to_be_bytes();
                    let kind = 0x10 | (self.data.len() >> 10).trailing_zeros() as u8 & 15;
                    let page = &mut self.pages[self.page as usize];
                    for (i, byte) in [0x4D, 0x50, 0x04, kind].into_iter().chain(serial[2..].iter().copied()).enumerate() {
                        page[i * 2] = byte;
                    }
                    self.page ^= true;
                } else {
                    self.fail();
                }
            }
            // Clear the status registers of what went wrong.
            0x50 => {
                for block in &mut self.blocks {
                    (block.vpp_low, block.failed) = (false, false);
                }
                (self.vpp_low, self.write_failed, self.erase_failed, self.failed) = (false, false, false, false);
            }
            0x70 => self.mode = Mode::CompatibleStatus,
            0x71 => self.mode = Mode::ExtendedStatus,
            // The other page buffer.
            0x72 => self.page ^= true,
            // A byte into the page buffer.
            0x74 => {
                if size < 2 {
                    return;
                }
                self.pages[self.page as usize][at(1) as usize & 0xFF] = data(1);
            }
            0x75 => self.mode = Mode::Page,
            // Lock a block, which the pin has to allow.
            0x77 => {
                if size < 2 {
                    return;
                }
                let id = self.block(at(1));
                if !confirmed {
                    self.fail();
                } else if self.writable {
                    (self.blocks[id].locked, self.blocks[id].seen_locked) = (true, true);
                } else {
                    self.blocks[id].failed = true;
                    self.fail();
                }
            }
            // Abort and sleep, neither of which is known to be left again
            // but by the power going off.
            0x80 | 0xF0 => self.sleeping = true,
            0x90 => self.mode = Mode::Chip,
            // What the ready pin does, which nothing is wired to.
            0x96 => {
                if size < 2 {
                    return;
                }
                if let 1..=4 = data(1) {
                    self.ready_busy = data(1) - 1;
                }
            }
            // Ask the chip which blocks are locked.
            0x97 => {
                if size < 2 {
                    return;
                }
                if confirmed {
                    for block in &mut self.blocks {
                        block.seen_locked = block.locked;
                    }
                } else {
                    self.fail();
                }
            }
            // How often each block has been erased, into the page buffer.
            0x99 => {
                if size < 2 {
                    return;
                }
                if confirmed {
                    let page = &mut self.pages[self.page as usize];
                    (page[6], page[7]) = (0x06, 0x00);
                    for (id, block) in self.blocks.iter().enumerate() {
                        // Measured for the sixteen blocks of this chip,
                        // guessed for more.
                        let at = (id & 3) * 0x08 + (id >> 2 & 3) * 0x40 + (id >> 4 & 1) * 0x20 + (id >> 5 & 1) * 0x04;
                        for (i, byte) in (1 << 31 | block.erased).to_le_bytes().into_iter().enumerate() {
                            page[(at + i) & 0xFF] = byte;
                        }
                    }
                    self.page ^= true;
                } else {
                    self.fail();
                }
            }
            // Erase every block, one after another.
            0xA7 => {
                if size < 2 {
                    return;
                }
                if confirmed {
                    for id in 0..self.count() {
                        self.erase(id);
                    }
                    self.mode = Mode::CompatibleStatus;
                } else {
                    self.fail();
                }
            }
            // Hold an erase and go on with it: not done, but answered.
            0xB0 => {
                if size < 2 {
                    return;
                }
                if confirmed {
                    self.mode = Mode::CompatibleStatus;
                } else {
                    self.fail();
                }
            }
            // Bytes into the page buffer one after another: the count less
            // one, low byte first, then each byte at its address.
            0xE0 => {
                if size < 4 {
                    return;
                }
                let count = data(1) as u16 | (data(2) as u16) << 8;
                self.pages[self.page as usize][at(3) as usize & 0xFF] = data(3);
                if count != 0 {
                    // The command goes on: the count is kept in the queue.
                    let [low, high] = (count - 1).to_le_bytes();
                    self.queue = [queue[0], Some((at(1), low)), Some((at(2), high)), None];
                    return;
                }
            }
            // Write two bytes, to an even address and the odd one after.
            0xFB => {
                if size < 3 {
                    return;
                }
                let (value, to) = (word(), at(2));
                self.program(to, value as u8);
                self.program(to ^ 1, (value >> 8) as u8);
                self.mode = Mode::CompatibleStatus;
            }
            0xFF => self.mode = Mode::Flash,
            _ => {}
        }
        self.queue = [None; 4];
    }

    /// A byte written to the memory, which can clear its bits and not set
    /// them.
    fn program(&mut self, addr: u32, value: u8) {
        let id = self.block(addr);
        if !self.writable && self.blocks[id].seen_locked {
            self.blocks[id].failed = true;
            self.fail();
            return;
        }
        self.data[(id * BLOCK) | (addr as usize & 0xFFFF)] &= value;
        self.changed = true;
    }

    /// A block asked to be erased: it is, when its turn comes and its time
    /// has passed, locked or not until then.
    fn erase(&mut self, id: usize) {
        self.blocks[id].erasing = true;
        self.blocks[id].ready = false;
        (self.ready, self.all_ready) = (false, false);
    }

    /// Something refused. The data sheet has one bit for a write and one
    /// for an erase; the chip sets both.
    fn fail(&mut self) {
        (self.write_failed, self.erase_failed, self.failed) = (true, true, true);
    }

    /// What a save keeps of a pack: its memory, and after it how often
    /// each block was erased and whether it is locked. `None` for a pack
    /// that is as its file was.
    pub fn save(&self) -> Option<Vec<u8>> {
        if !self.changed {
            return None;
        }
        let mut save = self.data.clone();
        for block in &self.blocks {
            save.extend(block.erased.to_le_bytes());
            save.push(block.locked as u8);
        }
        Some(save)
    }

    /// Take a save back. One of another length isn't this pack's.
    pub fn load_save(&mut self, save: &[u8]) -> bool {
        if save.len() != self.data.len() + self.count() * 5 {
            return false;
        }
        let (data, blocks) = save.split_at(self.data.len());
        self.data.copy_from_slice(data);
        for (block, &[a, b, c, d, locked]) in self.blocks.iter_mut().zip(blocks.as_chunks::<5>().0) {
            block.erased = u32::from_le_bytes([a, b, c, d]);
            block.locked = locked != 0;
        }
        self.changed = true;
        true
    }

    pub fn save_state(&self, w: &mut StateWriter) {
        w.bool(self.writable);
        w.bytes(&self.pages[0]);
        w.bytes(&self.pages[1]);
        w.bool(self.page);
        for b in &self.blocks {
            w.u32(b.erased);
            w.u8(b.locked as u8 | (b.erasing as u8) << 1 | (b.vpp_low as u8) << 2 | (b.queue_full as u8) << 3 | (b.aborted as u8) << 4 | (b.failed as u8) << 5 | (b.seen_locked as u8) << 6 | (b.ready as u8) << 7);
        }
        w.u8(self.vpp_low as u8 | (self.write_failed as u8) << 1 | (self.erase_failed as u8) << 2 | (self.ready as u8) << 3 | (self.sleeping as u8) << 4 | (self.failed as u8) << 5 | (self.all_ready as u8) << 6);
        w.u8(self.mode as u8);
        w.u8(self.ready_busy);
        for q in self.queue {
            w.bool(q.is_some());
            w.u32(q.map_or(0, |q| q.0));
            w.u8(q.map_or(0, |q| q.1));
        }
        w.u64(self.time);
        w.u64(self.wait);
        w.u8(self.ending.unwrap_or(0xFF));
        // The memory only once it differs from the file's.
        w.bool(self.changed);
        if self.changed {
            w.bytes(&self.data);
        }
    }

    /// Load a state made by this pack. `file` is the pack as it was put
    /// in, for a state from before anything was written.
    pub fn load_state(&mut self, r: &mut StateReader, file: &[u8]) -> Result<(), StateError> {
        self.writable = r.bool()?;
        r.bytes_into(&mut self.pages[0])?;
        r.bytes_into(&mut self.pages[1])?;
        self.page = r.bool()?;
        for b in &mut self.blocks {
            b.erased = r.u32()?;
            let bits = r.u8()?;
            let bit = |n: u8| bits >> n & 1 != 0;
            (b.locked, b.erasing, b.vpp_low, b.queue_full) = (bit(0), bit(1), bit(2), bit(3));
            (b.aborted, b.failed, b.seen_locked, b.ready) = (bit(4), bit(5), bit(6), bit(7));
        }
        let bits = r.u8()?;
        let bit = |n: u8| bits >> n & 1 != 0;
        (self.vpp_low, self.write_failed, self.erase_failed, self.ready) = (bit(0), bit(1), bit(2), bit(3));
        (self.sleeping, self.failed, self.all_ready) = (bit(4), bit(5), bit(6));
        self.mode = match r.u8()? {
            0 => Mode::Flash,
            1 => Mode::Chip,
            2 => Mode::Page,
            3 => Mode::CompatibleStatus,
            _ => Mode::ExtendedStatus,
        };
        self.ready_busy = r.u8()? & 3;
        for q in &mut self.queue {
            let (there, addr, value) = (r.bool()?, r.u32()?, r.u8()?);
            *q = there.then_some((addr, value));
        }
        self.time = r.u64()?;
        self.wait = r.u64()?;
        self.ending = Some(r.u8()?).filter(|&id| (id as usize) < self.blocks.len());
        self.changed = r.bool()?;
        if self.changed {
            r.bytes_into(&mut self.data)?;
        } else {
            let len = self.data.len();
            self.data.fill(0xFF);
            let front = file.len().min(len);
            self.data[..front].copy_from_slice(&file[..front]);
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The console's clock, ticks a second.
    const HZ: u64 = 21_477_272;

    /// A pack of counting bytes, with the pin held so it can be written.
    fn pack() -> Pack {
        let file: Vec<u8> = (0..SIZE as u32).map(|i| (i ^ (i >> 8)) as u8).collect();
        let mut pack = Pack::flash(&file);
        pack.set_writable(true);
        pack
    }

    /// Milliseconds going by.
    fn pass(pack: &mut Pack, ms: u64) {
        pack.step(HZ * ms / 1000, HZ);
    }

    #[test]
    fn a_read_gives_the_memory_until_a_command_asks_for_something_else() {
        let mut p = pack();
        assert_eq!((p.read(0x12345, 0), p.read(0xF_FFFF, 0)), (0x45 ^ 0x23, 0xFF ^ 0xFF));
        // Past the pack's end is the pack again.
        assert_eq!(p.read(0x31_2345, 0), p.read(0x1_2345, 0));
        p.write(0, 0x90);
        assert_eq!([0, 1, 2, 3, 10, 11].map(|a| p.read(a, 0)), [0xB0, 0xA8, 0x63, 0x20, 0x63, 0x20]);
        p.write(0, 0xFF);
        assert_eq!(p.read(0x12345, 0), 0x45 ^ 0x23);
    }

    #[test]
    fn a_write_clears_bits_and_never_sets_them() {
        let mut p = pack();
        let was = p.read(0x2_0010, 0);
        p.write(0, 0x10);
        p.write(0x2_0010, 0x0F);
        // The status is read until memory is asked for again.
        assert_eq!(p.read(0x2_0010, 0), 0x80);
        p.write(0, 0xFF);
        assert_eq!(p.read(0x2_0010, 0), was & 0x0F);
        p.write(0, 0x40);
        p.write(0x2_0010, 0xFF);
        p.write(0, 0xFF);
        assert_eq!(p.read(0x2_0010, 0), was & 0x0F);
        assert!(p.changed());
    }

    #[test]
    fn a_locked_block_refuses_a_write_unless_the_pin_is_held() {
        let mut p = pack();
        p.set_writable(false);
        let was = p.read(0x3_0000, 0);
        p.write(0, 0x10);
        p.write(0x3_0000, 0);
        // Both failure bits, and ready.
        assert_eq!(p.read(0, 0), 0xB0);
        p.write(0, 0x71);
        assert_eq!((p.read(0x3_0002, 0), p.read(0x4_0002, 0), p.read(4, 0)), (0xA0, 0x80, 0xA6));
        // Clearing the status clears what went wrong.
        p.write(0, 0x50);
        assert_eq!((p.read(0x3_0002, 0), p.read(4, 0)), (0x80, 0x86));
        p.write(0, 0xFF);
        assert_eq!(p.read(0x3_0000, 0), was);
        assert!(!p.changed());
    }

    #[test]
    fn a_block_takes_300_ms_to_erase() {
        let mut p = pack();
        pass(&mut p, 5);
        p.write(0, 0x20);
        p.write(0x5_1234, 0xD0);
        assert_eq!(p.read(0, 0), 0x00);
        // The chip sees the command at its next look, 10 ms after its
        // last, and is done 300 ms after that.
        pass(&mut p, 304);
        assert_eq!(p.read(0, 0), 0x00);
        p.write(0, 0xFF);
        assert_eq!(p.read(0x5_0001, 0), 0x01);
        pass(&mut p, 2);
        assert_eq!(p.read(0x5_0001, 0), 0xFF);
        assert!((0x5_0000..0x6_0000).step_by(0x101).all(|a| p.read(a, 0) == 0xFF));
        assert_eq!((p.read(0x4_FFFF, 0), p.read(0x6_0000, 0)), (0xFF ^ 0xFF, 0x00));
        p.write(0, 0x70);
        assert_eq!(p.read(0, 0), 0x80);
        // It is unlocked now, and has been erased once more.
        p.write(0, 0x71);
        assert_eq!(p.read(0x5_0002, 0), 0xC0);
        assert_eq!(p.blocks[5].erased, 2);
    }

    #[test]
    fn a_locked_block_isnt_erased_and_nothing_says_so() {
        let mut p = pack();
        p.set_writable(false);
        p.write(0, 0x20);
        p.write(0x5_0000, 0xD0);
        pass(&mut p, 400);
        assert_eq!(p.read(0, 0), 0x80);
        p.write(0, 0xFF);
        assert_eq!(p.read(0x5_0001, 0), 0x01);
        assert_eq!(p.blocks[5].erased, 1);
    }

    #[test]
    fn an_erase_wants_its_second_byte() {
        let mut p = pack();
        p.write(0, 0x20);
        p.write(0x5_0000, 0x00);
        p.write(0, 0x70);
        assert_eq!(p.read(0, 0), 0xB0);
        pass(&mut p, 400);
        p.write(0, 0xFF);
        assert_eq!(p.read(0x5_0001, 0), 0x01);
    }

    #[test]
    fn every_block_is_erased_in_turn() {
        let mut p = pack();
        p.write(0, 0xA7);
        p.write(0, 0xD0);
        // Two are done after 620 ms, and the rest wait.
        pass(&mut p, 620);
        p.write(0, 0xFF);
        assert_eq!((p.read(0x0_0001, 0), p.read(0x1_0001, 0), p.read(0x2_0001, 0)), (0xFF, 0xFF, 0x01));
        pass(&mut p, 16 * 300);
        assert!((0..SIZE as u32).step_by(0x1001).all(|a| p.read(a, 0) == 0xFF));
        p.write(0, 0x70);
        assert_eq!(p.read(0, 0), 0x80);
    }

    #[test]
    fn a_page_is_filled_and_written_to_the_memory() {
        let mut p = pack();
        // Erase block 2 so anything can be written to it.
        p.write(0, 0x20);
        p.write(0x2_0000, 0xD0);
        pass(&mut p, 400);
        // Four bytes one after another: the count less one, then each.
        p.write(0, 0xE0);
        p.write(0, 3);
        p.write(0, 0);
        for (i, byte) in [0xDE, 0xAD, 0xBE, 0xEF].into_iter().enumerate() {
            p.write(0x10 + i as u32, byte);
        }
        // And one more by itself.
        p.write(0, 0x74);
        p.write(0x14, 0x55);
        p.write(0, 0x75);
        assert_eq!([0x10, 0x11, 0x12, 0x13, 0x14].map(|a| p.read(a, 0)), [0xDE, 0xAD, 0xBE, 0xEF, 0x55]);
        // Five bytes of it to the memory, where the address says.
        p.write(0, 0x0C);
        p.write(0x2_0010, 4);
        p.write(0x2_0010, 0);
        assert_eq!(p.read(0, 0), 0x80);
        p.write(0, 0xFF);
        assert_eq!([0x2_0010, 0x2_0011, 0x2_0012, 0x2_0013, 0x2_0014, 0x2_0015].map(|a| p.read(a, 0)), [0xDE, 0xAD, 0xBE, 0xEF, 0x55, 0xFF]);
        // The other buffer is the one in use after.
        p.write(0, 0x71);
        assert_eq!(p.read(4, 0) & 1, 1);
    }

    #[test]
    fn a_word_goes_to_an_even_address_and_the_odd_one_after() {
        let mut p = pack();
        p.write(0, 0x20);
        p.write(0, 0xD0);
        pass(&mut p, 400);
        // Low byte first at an even address, high byte first at an odd
        // one; either way the low byte lands where the last write was.
        p.write(0, 0xFB);
        p.write(0x100, 0x34);
        p.write(0x100, 0x12);
        p.write(0, 0xFB);
        p.write(0x201, 0x12);
        p.write(0x201, 0x34);
        p.write(0, 0xFF);
        assert_eq!([0x100, 0x101, 0x200, 0x201].map(|a| p.read(a, 0)), [0x34, 0x12, 0x12, 0x34]);
    }

    #[test]
    fn the_pack_says_what_it_is() {
        let mut p = pack();
        p.write(0, 0x38);
        p.write(0, 0xD0);
        // It's in the buffer that was in use: swap back to read it.
        p.write(0, 0x72);
        p.write(0, 0x75);
        assert_eq!([0, 2, 4, 6, 8, 10, 12, 14, 16, 18].map(|a| p.read(a, 0)), [0x4D, 0x50, 0x04, 0x1A, 0x00, 0x01, 0x23, 0x45, 0x67, 0x89]);
    }

    #[test]
    fn the_chip_counts_how_often_each_block_was_erased() {
        let mut p = pack();
        p.write(0, 0x20);
        p.write(0x6_0000, 0xD0);
        pass(&mut p, 400);
        p.write(0, 0x99);
        p.write(0, 0xD0);
        p.write(0, 0x72);
        p.write(0, 0x75);
        // Block 6 is the third of the second four: at 0x40 + 2 * 8.
        assert_eq!([0x50, 0x51, 0x52, 0x53].map(|a| p.read(a, 0)), [2, 0, 0, 0x80]);
        assert_eq!([0x00, 0x03, 0x06, 0x07].map(|a| p.read(a, 0)), [1, 0x80, 0x06, 0x00]);
    }

    #[test]
    fn a_lock_is_seen_when_the_chip_is_asked() {
        let mut p = pack();
        p.write(0, 0x20);
        p.write(0x1_0000, 0xD0);
        pass(&mut p, 400);
        p.write(0, 0x77);
        p.write(0x1_0000, 0xD0);
        p.write(0, 0x71);
        assert_eq!(p.read(0x1_0002, 0), 0x80);
        // The power going off and on shows every block locked until the
        // chip is asked; then the ones never erased are, and so is this.
        p.blocks[2].locked = false;
        p.power();
        assert!(p.blocks[2].seen_locked);
        p.write(0, 0x97);
        p.write(0, 0xD0);
        p.write(0, 0x71);
        assert_eq!((p.read(0x1_0002, 0), p.read(0x2_0002, 0)), (0x80, 0xC0));
        // Without the pin a lock is refused.
        p.set_writable(false);
        p.write(0, 0x77);
        p.write(0x2_0000, 0xD0);
        assert_eq!(p.read(0x2_0002, 0), 0xE0);
    }

    #[test]
    fn a_rom_pack_answers_no_command() {
        let file: Vec<u8> = (0..0x8_0000u32).map(|i| i as u8).collect();
        let mut p = Pack::rom(&file);
        p.set_writable(true);
        p.write(0, 0x90);
        p.write(0, 0x10);
        p.write(0x55, 0);
        assert_eq!((p.read(0, 0), p.read(0x55, 0), p.read(0x8_0055, 0), p.len()), (0, 0x55, 0x55, 0x8_0000));
        assert_eq!(p.save(), None);
    }

    #[test]
    fn the_front_of_a_pack_is_filled_out_with_erased_memory() {
        let p = Pack::flash(&[0x12; 0x2_0000]);
        assert_eq!((p.len(), p.read(0x1_FFFF, 0), p.read(0x2_0000, 0), p.read(0xF_FFFF, 0)), (SIZE, 0x12, 0xFF, 0xFF));
    }

    #[test]
    fn what_was_written_is_kept_and_given_back() {
        let mut p = pack();
        assert_eq!(p.save(), None);
        p.write(0, 0x20);
        p.write(0x7_0000, 0xD0);
        pass(&mut p, 400);
        p.write(0, 0x10);
        p.write(0x7_0003, 0x5A);
        let save = p.save().unwrap();
        assert_eq!(save.len(), SIZE + 16 * 5);
        let mut other = pack();
        assert!(other.load_save(&save));
        assert_eq!((other.read(0x7_0003, 0), other.read(0x7_0004, 0), other.blocks[7].erased, other.blocks[7].locked), (0x5A, 0xFF, 2, false));
        assert!(!other.load_save(&save[1..]));
    }

    #[test]
    fn a_state_goes_on_as_the_pack_did() {
        let file: Vec<u8> = (0..SIZE as u32).map(|i| (i ^ (i >> 8)) as u8).collect();
        let mut p = pack();
        // Part way into a command and an erase.
        p.write(0, 0x20);
        p.write(0x3_0000, 0xD0);
        pass(&mut p, 100);
        p.write(0, 0xE0);
        p.write(0, 1);
        let mut w = StateWriter::new();
        p.save_state(&mut w);
        let bytes = w.into_bytes();
        let mut q = Pack::flash(&file);
        q.load_state(&mut StateReader::new(&bytes), &file).unwrap();
        for pack in [&mut p, &mut q] {
            pack.write(0, 0);
            pack.write(0x20, 0x11);
            pack.write(0x21, 0x22);
            pass(pack, 300);
            pack.write(0, 0x10);
            pack.write(0x3_0005, 0x77);
            pack.write(0, 0xFF);
        }
        assert!(p.data == q.data && p.pages == q.pages && p.blocks == q.blocks);
        assert_eq!((q.read(0x3_0005, 0), q.read(0x3_0006, 0)), (0x77, 0xFF));
        // A state from before anything was written has the file's memory.
        let fresh = Pack::flash(&file);
        let mut w = StateWriter::new();
        fresh.save_state(&mut w);
        let bytes = w.into_bytes();
        q.load_state(&mut StateReader::new(&bytes), &file).unwrap();
        assert!(q.data == file && !q.changed());
    }
}
