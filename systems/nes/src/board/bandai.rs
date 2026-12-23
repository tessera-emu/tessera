//! Bandai's FCG boards (16, 153, 157, 159), most of which save in a little
//! serial memory instead of RAM. Behavior checked against Mesen's (GPL-3.0,
//! github.com/SourMesen/Mesen2). The Datach's barcode reader (157) isn't
//! here, so its games start but can't be given a card.

use tessera_core::StateError;

use super::chip::{Chip, Io};
use super::{Banks, arrangement, last_16k, sync_option};
use crate::cartridge::Header;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Mode {
    Idle,
    /// The 24C02's first byte: which chip, and whether it's a read.
    Chip,
    Address,
    Read,
    Write,
    /// The memory says it got a byte, and then does what's next.
    Ack,
    /// It waits to hear that a byte it sent arrived.
    WaitAck,
}

const MODES: [Mode; 7] = [
    Mode::Idle,
    Mode::Chip,
    Mode::Address,
    Mode::Read,
    Mode::Write,
    Mode::Ack,
    Mode::WaitAck,
];

/// A 24C01 (128 bytes) or 24C02 (256): a clock line, a data line, and a
/// bit at a time.
#[derive(Debug, Clone)]
struct Eeprom {
    data: Vec<u8>,
    mode: Mode,
    next: Mode,
    chip: u8,
    address: u8,
    byte: u8,
    count: u8,
    out: bool,
    clock: bool,
    line: bool,
}

impl Eeprom {
    fn new(size: usize) -> Self {
        Self {
            data: vec![0; size],
            mode: Mode::Idle,
            next: Mode::Idle,
            chip: 0,
            address: 0,
            byte: 0,
            count: 0,
            out: false,
            clock: false,
            line: false,
        }
    }

    fn small(&self) -> bool {
        self.data.len() == 128
    }

    fn at(&self) -> usize {
        self.address as usize & (self.data.len() - 1)
    }

    /// The 24C01 sends bytes lowest bit first, the 24C02 highest first.
    fn bit(&self) -> u8 {
        let n = self.count & 7;
        1 << if self.small() { n } else { 7 - n }
    }

    fn set(&mut self, clock: bool, line: bool) {
        let (was_clock, was_line) = (self.clock, self.line);
        self.clock = clock;
        self.line = line;
        if was_clock && clock && line != was_line {
            // The data line moves while the clock is high: down starts,
            // up stops.
            self.out = true;
            self.count = 0;
            self.mode = match (line, self.small()) {
                (true, _) => Mode::Idle,
                (false, true) => Mode::Address,
                (false, false) => Mode::Chip,
            };
        } else if clock && !was_clock {
            self.rise(line);
        } else if !clock && was_clock {
            self.fall();
        }
    }

    fn rise(&mut self, line: bool) {
        let small = self.small();
        let bit = self.bit();
        let put = |v: &mut u8| *v = *v & !bit | if line { bit } else { 0 };
        match self.mode {
            Mode::Ack => self.out = false,
            Mode::WaitAck => {
                if !line {
                    self.next = if small { Mode::Idle } else { Mode::Read };
                    self.byte = self.data[self.at()];
                }
            }
            Mode::Idle => {}
            _ if self.count >= 8 => {}
            Mode::Address if small && self.count == 7 => {
                self.next = if line { Mode::Read } else { Mode::Write };
                self.byte = self.data[self.at()];
                self.count += 1;
            }
            mode => {
                match mode {
                    Mode::Chip => put(&mut self.chip),
                    Mode::Address => put(&mut self.address),
                    Mode::Write => put(&mut self.byte),
                    _ => self.out = self.byte & bit != 0,
                }
                self.count += 1;
            }
        }
    }

    fn fall(&mut self) {
        match self.mode {
            Mode::Ack | Mode::WaitAck => {
                // The small one stays waiting until it's stopped.
                if self.mode == Mode::Ack || !self.small() {
                    self.mode = self.next;
                    self.count = 0;
                    self.out = true;
                }
            }
            _ if self.count < 8 => {}
            Mode::Chip if self.chip & 0xA0 == 0xA0 => {
                self.next = if self.chip & 1 != 0 {
                    self.byte = self.data[self.at()];
                    Mode::Read
                } else {
                    Mode::Address
                };
                self.acknowledge();
            }
            Mode::Chip => {
                self.mode = Mode::Idle;
                self.count = 0;
                self.out = true;
            }
            Mode::Address => {
                if !self.small() {
                    self.next = Mode::Write;
                }
                self.acknowledge();
            }
            Mode::Read => {
                self.mode = Mode::WaitAck;
                self.address = self.address.wrapping_add(1);
            }
            Mode::Write => {
                let at = self.at();
                self.data[at] = self.byte;
                self.address = self.address.wrapping_add(1);
                self.next = if self.small() {
                    Mode::Idle
                } else {
                    Mode::Write
                };
                self.acknowledge();
            }
            Mode::Idle => {}
        }
    }

    fn acknowledge(&mut self) {
        self.mode = Mode::Ack;
        self.count = 0;
        self.out = true;
    }

    fn sync(&mut self, io: &mut Io) -> Result<(), StateError> {
        io.bytes(&mut self.data)?;
        let mut modes = [self.mode as u8, self.next as u8];
        io.bytes(&mut modes)?;
        [self.mode, self.next] = modes.map(|m| MODES[m as usize % MODES.len()]);
        io.u8s([
            &mut self.chip,
            &mut self.address,
            &mut self.byte,
            &mut self.count,
        ])?;
        io.bools([&mut self.out, &mut self.clock, &mut self.line])
    }
}

#[derive(Debug, Clone)]
pub struct Fcg {
    mapper: u16,
    submapper: u8,
    prg: u8,
    chr: [u8; 8],
    mirroring: Option<u8>,
    ram: bool,
    counter: u16,
    reload: u16,
    enabled: bool,
    irq: bool,
    eeprom: Option<Eeprom>,
    /// The Datach's cartridges can have one besides the machine's.
    second: Option<Eeprom>,
    /// Both memories' bytes one after the other, for the save file.
    kept: Vec<u8>,
}

impl Fcg {
    pub fn new(header: &Header) -> Self {
        let size = match (header.mapper, header.submapper) {
            (157, _) => 256,
            (159, _) => 128,
            (16, 0) => 256,
            (16, 5) if header.eeprom >= 256 => 256,
            _ => 0,
        };
        let second = header.mapper == 157 && header.eeprom == 128;
        Self {
            mapper: header.mapper,
            submapper: header.submapper,
            prg: 0,
            chr: [0; 8],
            mirroring: None,
            ram: false,
            counter: 0,
            reload: 0,
            enabled: false,
            irq: false,
            eeprom: (size > 0).then(|| Eeprom::new(size)),
            second: second.then(|| Eeprom::new(128)),
            kept: vec![0; size + if second { 128 } else { 0 }],
        }
    }

    fn memories(&mut self) -> impl Iterator<Item = &mut Eeprom> {
        self.eeprom.iter_mut().chain(&mut self.second)
    }

    fn keep(&mut self) {
        let all: Vec<u8> = self.memories().flat_map(|e| e.data.clone()).collect();
        self.kept.copy_from_slice(&all);
    }
}

impl Chip for Fcg {
    fn answers(&self, addr: u16) -> bool {
        match (self.mapper, self.submapper) {
            (16, 4) => (0x6000..0x8000).contains(&addr),
            (16, 0) => addr >= 0x6000,
            _ => addr >= 0x8000,
        }
    }

    fn reads(&self) -> bool {
        self.mapper != 153
    }

    fn read(&mut self, addr: u16, open_bus: u8) -> Option<u8> {
        if !(0x6000..0x8000).contains(&addr) {
            return None;
        }
        let bit = self.eeprom.is_some() && self.memories().all(|e| e.out);
        Some(open_bus & 0xE7 | (bit as u8) << 4)
    }

    fn write(&mut self, _: &Header, addr: u16, v: u8) -> bool {
        // The older board has no copy of the counter to load it from.
        let direct = self.mapper == 16 && self.submapper == 4;
        let count = if direct {
            &mut self.counter
        } else {
            &mut self.reload
        };
        match addr & 0x0F {
            r @ 0..=7 => {
                self.chr[r as usize] = v;
                if r < 4
                    && let Some(e) = &mut self.second
                {
                    let line = e.line;
                    e.set(v & 8 != 0, line);
                }
            }
            8 => self.prg = v & 0x0F,
            9 => self.mirroring = Some(v & 3),
            10 => {
                self.enabled = v & 1 != 0;
                self.irq = false;
                if !direct {
                    self.counter = self.reload;
                }
            }
            11 => *count = *count & 0xFF00 | v as u16,
            12 => *count = *count & 0x00FF | (v as u16) << 8,
            13 if self.mapper == 153 => self.ram = v & 0x20 != 0,
            13 => {
                if let Some(e) = &mut self.eeprom {
                    e.set(v & 0x20 != 0, v & 0x40 != 0);
                }
                if let Some(e) = &mut self.second {
                    let clock = e.clock;
                    e.set(clock, v & 0x40 != 0);
                }
                self.keep();
                return false;
            }
            _ => {}
        }
        true
    }

    fn map(&self, header: &Header, b: &mut Banks) {
        // Famicom Jump II's 512 KiB takes a bit from the CHR registers,
        // which have no CHR ROM to pick from.
        let outer = if self.mapper == 153 || header.prg_rom >= 0x80000 {
            self.chr.iter().fold(0, |bits, r| bits | r & 1) as u32 * 16
        } else {
            0
        };
        b.prg_16k(0, outer | self.prg as u32);
        b.prg_16k(1, outer | last_16k(header) & 0x0F);
        if header.chr_rom > 0 && self.mapper != 153 {
            b.chr = self.chr.map(u32::from);
        }
        if let Some(m) = self.mirroring {
            b.nametables = arrangement(m);
        }
        b.ram_read = self.ram;
        b.ram_write = self.ram;
    }

    fn clocked(&self) -> bool {
        true
    }

    fn clock(&mut self) -> bool {
        if self.enabled {
            self.irq |= self.counter == 0;
            self.counter = self.counter.wrapping_sub(1);
        }
        false
    }

    fn irq(&self) -> bool {
        self.irq
    }

    fn kept(&self) -> &[u8] {
        &self.kept
    }

    fn kept_mut(&mut self) -> &mut [u8] {
        &mut self.kept
    }

    fn sync(&mut self, io: &mut Io) -> Result<(), StateError> {
        io.u8s([&mut self.prg])?;
        io.bytes(&mut self.chr)?;
        sync_option(io, &mut self.mirroring)?;
        io.u16s([&mut self.counter, &mut self.reload])?;
        io.bools([&mut self.ram, &mut self.enabled, &mut self.irq])?;
        for e in self.memories() {
            e.sync(io)?;
        }
        self.keep();
        Ok(())
    }

    /// The save file's bytes go back into the memories.
    fn kept_loaded(&mut self) {
        let kept = self.kept.clone();
        let mut rest = &kept[..];
        for e in self.memories() {
            let (mine, more) = rest.split_at(e.data.len());
            e.data.copy_from_slice(mine);
            rest = more;
        }
    }

    fn boxed(&self) -> Box<dyn Chip> {
        Box::new(self.clone())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn start(e: &mut Eeprom) {
        e.set(false, true);
        e.set(true, true);
        e.set(true, false);
        e.set(false, false);
    }

    fn stop(e: &mut Eeprom) {
        e.set(false, false);
        e.set(true, false);
        e.set(true, true);
    }

    fn send(e: &mut Eeprom, v: u8) {
        for i in 0..8 {
            let line = v & 0x80 >> i != 0;
            e.set(false, line);
            e.set(true, line);
            e.set(false, line);
        }
        e.set(true, true);
        assert!(!e.out, "it says it got the byte");
        e.set(false, true);
    }

    fn receive(e: &mut Eeprom) -> u8 {
        (0..8).fold(0, |v, _| {
            e.set(true, true);
            let bit = e.out;
            e.set(false, true);
            v << 1 | bit as u8
        })
    }

    #[test]
    fn a_24c02_keeps_what_it_is_sent() {
        let mut e = Eeprom::new(256);
        start(&mut e);
        for v in [0xA0, 0x12, 0x5A, 0xC3] {
            send(&mut e, v);
        }
        stop(&mut e);
        assert_eq!(e.data[0x12..0x14], [0x5A, 0xC3]);
        start(&mut e);
        send(&mut e, 0xA0);
        send(&mut e, 0x13);
        start(&mut e);
        send(&mut e, 0xA1);
        assert_eq!(receive(&mut e), 0xC3);
    }
}
