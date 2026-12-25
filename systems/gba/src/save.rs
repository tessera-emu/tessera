//! What a cartridge keeps a save in: battery-backed RAM, Flash, or a small
//! serial EEPROM.
//!
//! A cartridge doesn't say which it has. Nintendo's save libraries leave
//! their names in the game, though (`SRAM_V113`, `FLASH1M_V103`,
//! `EEPROM_V124`), and nearly every licensed game was built with one, so
//! the name is looked for ([`Kind::detect`]). The two sizes of EEPROM
//! share a name: which one a game has shows in how many address bits it
//! sends, and the machine passes that on from the length of the transfer
//! ([`Save::eeprom_transfer`]).
//!
//! The chips answer at once here: the milliseconds a real one takes to
//! erase or write aren't counted.

use tessera_core::{StateError, StateReader, StateWriter};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Kind {
    /// No library's name. It's given save RAM all the same, as homebrew
    /// expects, and a save file only once something is written.
    None,
    /// 32 KiB of RAM with a battery.
    Sram,
    /// 64 KiB of Flash.
    Flash64,
    /// 128 KiB of Flash, in two banks.
    Flash128,
    /// 512 bytes or 8 KiB, a bit at a time.
    Eeprom,
}

impl Kind {
    /// From the save library's name in the game. They sit at a word
    /// boundary.
    pub fn detect(rom: &[u8]) -> Kind {
        const NAMES: [(&[u8], Kind); 6] = [
            (b"EEPROM_V", Kind::Eeprom),
            (b"SRAM_V", Kind::Sram),
            (b"SRAM_F_V", Kind::Sram),
            (b"FLASH1M_V", Kind::Flash128),
            (b"FLASH512_V", Kind::Flash64),
            (b"FLASH_V", Kind::Flash64),
        ];
        for at in (0..rom.len()).step_by(4) {
            // All of them start with one of three letters.
            if !matches!(rom[at], b'E' | b'S' | b'F') {
                continue;
            }
            if let Some((_, kind)) = NAMES.iter().find(|(name, _)| rom[at..].starts_with(name)) {
                return *kind;
            }
        }
        Kind::None
    }

    pub fn size(self) -> usize {
        match self {
            Kind::None | Kind::Sram => 0x8000,
            Kind::Flash64 => 0x1_0000,
            Kind::Flash128 => 0x2_0000,
            Kind::Eeprom => 0x2000,
        }
    }
}

/// The three writes that start every Flash command, and what's waiting
/// for the write after.
#[derive(Clone, Copy, Default)]
struct Flash {
    step: u8,
    /// Reads give the chip's maker and kind.
    id: bool,
    /// The next command may erase.
    erase: bool,
    /// The next write is a byte of data, or picks the bank.
    write: bool,
    pick_bank: bool,
    bank: u8,
}

/// An EEPROM takes a request a bit at a time and answers the same way.
#[derive(Clone, Copy, Default)]
struct Eeprom {
    /// Address bits in a request: 6 for 512 bytes, 14 for 8 KiB, 0 until
    /// it's known.
    width: u8,
    /// The bits written so far, the first highest.
    request: u128,
    count: u8,
    /// Bits of an answer still to read, and the 8 bytes being read.
    left: u8,
    answer: u64,
    /// When the 8 bytes last written are in: until then the chip says
    /// it's busy.
    busy_until: u64,
}

/// How long an EEPROM takes over a write, in the machine's clocks: just
/// under 7 ms, the figure mGBA uses (`EEPROM_SETTLE_CYCLES`). A game's
/// save library asks until the chip says it's done, so this is how long a
/// save takes, and where in the frame the game is afterwards.
const EEPROM_WRITE: u64 = 115_000;

pub struct Save {
    pub kind: Kind,
    data: Vec<u8>,
    /// Something has been written since the game started.
    written: bool,
    /// The save file loaded was a small EEPROM's: what to take the chip
    /// for until a transfer's length says.
    small_file: bool,
    flash: Flash,
    eeprom: Eeprom,
}

impl Save {
    pub fn new(kind: Kind) -> Self {
        Self { kind, data: vec![0xFF; kind.size()], written: false, small_file: false, flash: Flash::default(), eeprom: Eeprom::default() }
    }

    /// What a save file holds, if this cartridge keeps one.
    pub fn file(&self) -> Option<Vec<u8>> {
        match self.kind {
            Kind::None => self.written.then(|| self.data.clone()),
            Kind::Eeprom => {
                let small = self.eeprom.width == 6 || self.eeprom.width == 0 && self.small_file;
                Some(self.data[..if small { 0x200 } else { 0x2000 }].to_vec())
            }
            _ => Some(self.data.clone()),
        }
    }

    pub fn load_file(&mut self, file: &[u8]) -> Result<(), String> {
        if file.is_empty() {
            return Err("the save file is empty".to_string());
        }
        // A file of another size is one from another kind of save: what
        // fits is taken, as other emulators do.
        let len = file.len().min(self.data.len());
        self.data[..len].copy_from_slice(&file[..len]);
        // Which EEPROM it is the game's transfers say; the file's length
        // is only a hint for a game that makes none.
        self.small_file = file.len() <= 0x200;
        if self.kind == Kind::None {
            self.written = true;
        }
        Ok(())
    }

    /// What the chip holds, for cheats and achievements.
    pub fn data(&self) -> &[u8] {
        &self.data
    }

    pub fn data_mut(&mut self) -> &mut [u8] {
        self.written = true;
        &mut self.data
    }

    /// A read from the save chip's part of memory.
    pub fn read(&self, addr: u32) -> u8 {
        let at = addr as usize & 0xFFFF;
        match self.kind {
            Kind::None | Kind::Sram => self.data[at & 0x7FFF],
            Kind::Flash64 | Kind::Flash128 if self.flash.id && at < 2 => {
                // Panasonic's 64 KiB chip, Sanyo's 128 KiB: the ones the
                // save libraries know best.
                let id: [u8; 2] = if self.kind == Kind::Flash64 { [0x32, 0x1B] } else { [0x62, 0x13] };
                id[at]
            }
            Kind::Flash64 | Kind::Flash128 => self.data[(self.flash.bank as usize) << 16 | at],
            // An EEPROM isn't here.
            Kind::Eeprom => 0xFF,
        }
    }

    pub fn write(&mut self, addr: u32, value: u8) {
        let at = addr as usize & 0xFFFF;
        match self.kind {
            Kind::None | Kind::Sram => {
                self.data[at & 0x7FFF] = value;
                self.written = true;
            }
            Kind::Flash64 | Kind::Flash128 => self.flash_write(at, value),
            Kind::Eeprom => {}
        }
    }

    fn flash_write(&mut self, at: usize, value: u8) {
        let f = &mut self.flash;
        let bank = (f.bank as usize) << 16;
        if std::mem::take(&mut f.write) {
            self.data[bank | at] = value;
            self.written = true;
            return;
        }
        if std::mem::take(&mut f.pick_bank) {
            if at == 0 {
                f.bank = value & 1;
            }
            return;
        }
        match (f.step, at, value) {
            (0, 0x5555, 0xAA) => f.step = 1,
            (1, 0x2AAA, 0x55) => f.step = 2,
            (2, 0x5555, command) => {
                f.step = 0;
                match command {
                    0x90 => f.id = true,
                    0xF0 => f.id = false,
                    0x80 => f.erase = true,
                    0x10 if std::mem::take(&mut f.erase) => {
                        self.data.fill(0xFF);
                        self.written = true;
                    }
                    0xA0 => f.write = true,
                    0xB0 if self.kind == Kind::Flash128 => f.pick_bank = true,
                    _ => {}
                }
            }
            // Erase one 4 KiB sector: the command goes to the sector.
            (2, _, 0x30) if std::mem::take(&mut f.erase) => {
                f.step = 0;
                let sector = bank | at & 0xF000;
                self.data[sector..sector + 0x1000].fill(0xFF);
                self.written = true;
            }
            _ => f.step = 0,
        }
    }

    /// A transfer to the EEPROM of `bits` is starting: how long it is says
    /// how many address bits this chip takes.
    pub fn eeprom_transfer(&mut self, bits: u32) {
        if self.eeprom.width == 0 {
            match bits {
                9 | 73 => self.eeprom.width = 6,
                17 | 81 => self.eeprom.width = 14,
                _ => {}
            }
        }
    }

    /// A bit written to the EEPROM. A request is two bits saying read or
    /// write, the address of 8 bytes, the 8 bytes if it's a write, and a
    /// 0 to end.
    pub fn eeprom_write(&mut self, bit: bool, now: u64) {
        let unknown = if self.small_file { 6 } else { 14 };
        let e = &mut self.eeprom;
        e.request = e.request << 1 | bit as u128;
        e.count += 1;
        let width = if e.width == 0 { unknown } else { e.width };
        if e.count < 2 {
            return;
        }
        if e.count == 2 && e.request & 2 == 0 {
            // Not a request: wait for one that starts with a 1.
            (e.request, e.count) = (0, 0);
            return;
        }
        let reading = e.request >> (e.count - 2) & 3 == 3;
        let whole = if reading { 2 + width + 1 } else { 2 + width + 64 + 1 };
        if e.count < whole {
            return;
        }
        let body = e.request >> 1;
        let at = if reading { body } else { body >> 64 } as usize & ((1 << width) - 1) & 0x3FF;
        if reading {
            e.answer = u64::from_be_bytes(self.data[at * 8..at * 8 + 8].try_into().expect("8 bytes"));
            e.left = 68;
        } else {
            self.data[at * 8..at * 8 + 8].copy_from_slice(&(body as u64).to_be_bytes());
            self.written = true;
            e.busy_until = now + EEPROM_WRITE;
        }
        (e.request, e.count) = (0, 0);
    }

    /// A bit read from the EEPROM: four of nothing and then the 64 asked
    /// for, the first highest; with nothing asked for, a 1 for "ready"
    /// once the last write is in.
    pub fn eeprom_read(&mut self, now: u64) -> bool {
        let e = &mut self.eeprom;
        if e.left == 0 {
            return now >= e.busy_until;
        }
        e.left -= 1;
        e.left < 64 && e.answer >> e.left & 1 != 0
    }

    pub fn save(&self, w: &mut StateWriter) {
        w.bytes(&self.data);
        w.bool(self.written);
        let f = &self.flash;
        for v in [f.id, f.erase, f.write, f.pick_bank] {
            w.bool(v);
        }
        w.u8(f.step);
        w.u8(f.bank);
        let e = &self.eeprom;
        for v in [e.width, e.count, e.left] {
            w.u8(v);
        }
        w.u64((e.request >> 64) as u64);
        w.u64(e.request as u64);
        w.u64(e.answer);
        w.u64(e.busy_until);
    }

    pub fn load(&mut self, r: &mut StateReader) -> Result<(), StateError> {
        r.bytes_into(&mut self.data)?;
        self.written = r.bool()?;
        let f = &mut self.flash;
        for v in [&mut f.id, &mut f.erase, &mut f.write, &mut f.pick_bank] {
            *v = r.bool()?;
        }
        f.step = r.u8()?.min(2);
        f.bank = r.u8()? & (self.kind == Kind::Flash128) as u8;
        let e = &mut self.eeprom;
        e.width = match r.u8()? {
            6 => 6,
            14 => 14,
            _ => 0,
        };
        e.count = r.u8()?.min(80);
        e.left = r.u8()?.min(68);
        e.request = (r.u64()? as u128) << 64 | r.u64()? as u128;
        e.answer = r.u64()?;
        e.busy_until = r.u64()?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_library_name_says_the_kind() {
        let rom = |name: &[u8]| {
            let mut rom = vec![0u8; 0x200];
            rom[0x100..0x100 + name.len()].copy_from_slice(name);
            rom
        };
        assert_eq!(Kind::detect(&rom(b"SRAM_V113")), Kind::Sram);
        assert_eq!(Kind::detect(&rom(b"FLASH_V126")), Kind::Flash64);
        assert_eq!(Kind::detect(&rom(b"FLASH512_V131")), Kind::Flash64);
        assert_eq!(Kind::detect(&rom(b"FLASH1M_V103")), Kind::Flash128);
        assert_eq!(Kind::detect(&rom(b"EEPROM_V124")), Kind::Eeprom);
        assert_eq!(Kind::detect(&rom(b"nothing")), Kind::None);
    }

    #[test]
    fn a_save_file_comes_back() {
        let mut save = Save::new(Kind::Sram);
        save.write(0x0E00_0123, 0x42);
        let file = save.file().unwrap();
        let mut again = Save::new(Kind::Sram);
        again.load_file(&file).unwrap();
        assert_eq!(again.read(0x0E00_0123), 0x42);
        // A cartridge with no save library has a file only once written.
        let mut none = Save::new(Kind::None);
        assert!(none.file().is_none());
        none.write(0x0E00_0000, 1);
        assert_eq!(none.file().map(|f| f.len()), Some(0x8000));
        // An EEPROM's file is as big as its chip, known from the file.
        let mut small = Save::new(Kind::Eeprom);
        small.load_file(&[7; 0x200]).unwrap();
        assert_eq!(small.file().map(|f| (f.len(), f[0])), Some((0x200, 7)));
        assert!(Save::new(Kind::Sram).load_file(&[]).is_err());
    }

    fn command(save: &mut Save, command: u8) {
        save.write(0x0E00_5555, 0xAA);
        save.write(0x0E00_2AAA, 0x55);
        save.write(0x0E00_5555, command);
    }

    #[test]
    fn flash_writes_erases_and_changes_bank() {
        let mut save = Save::new(Kind::Flash128);
        command(&mut save, 0x90);
        assert_eq!([save.read(0x0E00_0000), save.read(0x0E00_0001)], [0x62, 0x13]);
        command(&mut save, 0xF0);
        command(&mut save, 0xA0);
        save.write(0x0E00_1234, 0x42);
        assert_eq!(save.read(0x0E00_1234), 0x42);
        // The other bank has its own byte there.
        command(&mut save, 0xB0);
        save.write(0x0E00_0000, 1);
        assert_eq!(save.read(0x0E00_1234), 0xFF);
        command(&mut save, 0xB0);
        save.write(0x0E00_0000, 0);
        // Erasing its sector takes the byte and leaves the next sector.
        command(&mut save, 0xA0);
        save.write(0x0E00_2000, 7);
        command(&mut save, 0x80);
        save.write(0x0E00_5555, 0xAA);
        save.write(0x0E00_2AAA, 0x55);
        save.write(0x0E00_1000, 0x30);
        assert_eq!((save.read(0x0E00_1234), save.read(0x0E00_2000)), (0xFF, 7));
        assert_eq!(save.file().unwrap().len(), 0x2_0000);
    }

    #[test]
    fn an_eeprom_gives_back_what_it_was_sent() {
        let mut save = Save::new(Kind::Eeprom);
        save.eeprom_transfer(81);
        let send = |save: &mut Save, bits: u128, count: u32| {
            for i in (0..count).rev() {
                save.eeprom_write(bits >> i & 1 != 0, 1_000);
            }
        };
        // Write, to address 5, then the 0 that ends it.
        send(&mut save, 0b10, 2);
        send(&mut save, 5, 14);
        send(&mut save, 0x0123_4567_89AB_CDEF, 64);
        send(&mut save, 0, 1);
        // The write takes the chip a while, and it says so.
        assert!(!save.eeprom_read(1_000 + EEPROM_WRITE - 1), "busy");
        assert!(save.eeprom_read(1_000 + EEPROM_WRITE), "ready");
        send(&mut save, 0b11, 2);
        send(&mut save, 5, 14);
        send(&mut save, 0, 1);
        let mut answer = 0u128;
        for _ in 0..68 {
            answer = answer << 1 | save.eeprom_read(1_000_000) as u128;
        }
        assert_eq!(answer, 0x0123_4567_89AB_CDEF);
        let file = save.file().unwrap();
        assert_eq!((file.len(), file[40], file[47]), (0x2000, 0x01, 0xEF));
    }
}
