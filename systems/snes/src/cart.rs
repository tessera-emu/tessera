//! The cartridge: its ROM, its save memory, and where the board's wiring
//! puts each in the processor's 24 bits of address. The boards with no
//! chip of their own, the Super FX's, the SA-1's, those with one of
//! NEC's signal processors, the OBC1's, the S-DD1's and the CX4's, the
//! SPC7110's, the ST018's, and those with a clock.

use std::time::{SystemTime, UNIX_EPOCH};

use tessera_core::{StateError, StateReader, StateWriter};

use crate::cx4::{self, Cx4};
use crate::header::{Chip, Header, Map};
use crate::necdsp::{Kind, NecDsp};
use crate::bsmemory::Pack;
use crate::mcc::Bsx;
use crate::obc1::Obc1;
use crate::rtc::{self, EpsonRtc, Srtc};
use crate::sa1::{Pak, Sa1};
use crate::sdd1::Sdd1;
use crate::spc7110::Spc7110;
use crate::st018::{self, St018};
use crate::superfx::{Memory, SuperFx};

#[derive(Clone)]
pub struct Cart {
    pub header: Header,
    rom: Vec<u8>,
    pub ram: Vec<u8>,
    /// Cheats' changes to the ROM: where, and the byte that was there.
    patched: Vec<(usize, u8)>,
    /// The Super FX, in a cartridge that has one.
    pub fx: Option<Box<SuperFx>>,
    pub sa1: Option<Box<Sa1>>,
    /// A DSP or one of Seta's chips, and how the board wires it.
    pub dsp: Option<Box<NecDsp>>,
    dsp_board: DspBoard,
    /// A board with a slot for a Satellaview memory pack, and the pack
    /// in it. The SA-1's board has the pack as more of its ROM, read
    /// only: `rom` is then the cartridge's own 4 MiB and the pack's
    /// after, and `own_rom` the cartridge's as its file has it.
    slot: Option<Slot>,
    slot_pack: Option<Pack>,
    slot_file: Vec<u8>,
    own_rom: Vec<u8>,
    pub obc1: Option<Obc1>,
    pub sdd1: Option<Box<Sdd1>>,
    pub cx4: Option<Box<Cx4>>,
    pub srtc: Option<Srtc>,
    pub spc7110: Option<Box<Spc7110>>,
    pub st018: Option<Box<St018>>,
    /// The BS-X cartridge's board: the Satellaview's own cartridge.
    pub bsx: Option<Box<Bsx>>,
    /// Whether this is a Satellaview download started by itself, with no
    /// town before it: the ROM is the BS-X cartridge's, once its file
    /// comes, and the console hands over to the download when that
    /// cartridge's program has set the machine up.
    straight: bool,
    /// Whether that download is a script, which the BS-X cartridge's
    /// program runs and never hands over to: it starts in the town, with
    /// the pack in the slot, to be picked from the menu of the house.
    script: bool,
    /// Whether one of those seven is there, for the console's bus to ask
    /// about each address.
    pub(crate) hooked: bool,
    /// The time a clock in the cartridge is saved and loaded at, in
    /// place of the real one (seconds since 1970): for tests.
    pub time: Option<u64>,
}

/// The boards a NEC chip came on, which differ in where the console finds
/// the chip.
#[derive(Clone, Copy, PartialEq)]
enum DspBoard {
    /// LoROM with no save memory: `$30-$3F:8000-FFFF`.
    Lo,
    /// LoROM with save memory and more than 1 MiB of ROM: `$60-$6F:0000-7FFF`.
    LoRam,
    /// LoROM with save memory and less ROM: `$20-$3F:8000-FFFF`.
    LoRamSmall,
    /// HiROM: `$00-$1F:6000-7FFF`.
    Hi,
    /// Seta's: `$60-$67:0000-3FFF`, and the chip's memory at `$68-$6F`.
    Seta,
}

/// The boards that have a slot for a memory pack beside their ROM.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Slot {
    /// LoROM: the pack at `$C0-$EF`, in banks of 32 KiB.
    Lo,
    /// HiROM: the pack over `$20-$3F:8000-FFFF` and at `$60-$7D`, in
    /// both halves.
    Hi,
    /// The SA-1's: the pack is the megabytes its bank registers call 4
    /// to 7.
    Sa1,
}

/// What of a NEC chip an address reaches.
#[derive(Clone, Copy, PartialEq, Debug)]
pub(crate) enum DspPort {
    Data,
    Status,
    /// A byte of the chip's memory.
    Ram(u32),
}

/// Why a file can't be played.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NotAGame;

impl std::fmt::Display for NotAGame {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("the file has no Super Nintendo header")
    }
}

impl std::error::Error for NotAGame {}

impl Cart {
    /// From a game's file, with or without a copier's header.
    pub fn from_bytes(file: &[u8]) -> Result<Self, NotAGame> {
        let header = Header::parse(file).ok_or(NotAGame)?;
        let mut rom = file[header.copier..].to_vec();
        // Which NEC chip isn't in the header: the few games that don't
        // have a DSP-1B are known by name, as bsnes knows them.
        let kind = match (header.chip, header.title.trim()) {
            (Some(Chip::Dsp), "PILOTWINGS") => Some(Kind::Dsp1),
            (Some(Chip::Dsp), "DUNGEON MASTER") => Some(Kind::Dsp2),
            (Some(Chip::Dsp), "SDｶﾞﾝﾀﾞﾑGX") => Some(Kind::Dsp3),
            (Some(Chip::Dsp), "PLANETS CHAMP TG3000" | "TOP GEAR 3000") => Some(Kind::Dsp4),
            (Some(Chip::Dsp), _) => Some(Kind::Dsp1b),
            (Some(Chip::Seta), "2DAN MORITA SHOUGI") => Some(Kind::St011),
            (Some(Chip::Seta), _) => Some(Kind::St010),
            _ => None,
        };
        let mut dsp = kind.map(|kind| Box::new(NecDsp::new(kind, crate::bus::Bus::chip_clock(header.is_pal()))));
        // Some files have the chip's program after the game's.
        if let (Some(kind), Some(dsp)) = (kind, &mut dsp) {
            let size = kind.file_size();
            if rom.len() > size && rom.len() % if kind.large() { 0x1_0000 } else { 0x8000 } == size {
                let program = rom.split_off(rom.len() - size);
                dsp.set_program(kind, &program).expect("it is the size asked for");
            }
        }
        let dsp_board = match (kind, header.map) {
            (Some(kind), _) if kind.large() => DspBoard::Seta,
            (_, Map::LoRom) if header.ram == 0 => DspBoard::Lo,
            (_, Map::LoRom) if rom.len() <= 0x10_0000 => DspBoard::LoRamSmall,
            (_, Map::LoRom) => DspBoard::LoRam,
            _ => DspBoard::Hi,
        };
        // Save memory starts as a new battery leaves it. Seta's chips
        // keep the save in their own memory.
        let obc1 = (header.chip == Some(Chip::Obc1)).then(Obc1::default);
        let sdd1 = (header.chip == Some(Chip::Sdd1)).then(Box::<Sdd1>::default);
        let mut cx4 = (header.chip == Some(Chip::Cx4)).then(|| Box::new(Cx4::new(crate::bus::Bus::chip_clock(header.is_pal()))));
        // The CX4's table, too, may come after the game.
        if let Some(cx4) = &mut cx4
            && rom.len() & 0x7FFF == cx4::TABLE_BYTES
        {
            let table = rom.split_off(rom.len() - cx4::TABLE_BYTES);
            cx4.set_table(&table).expect("it is the size asked for");
        }
        // The OBC1's sprite table is in the memory, whatever the header
        // says of it.
        let rate = crate::bus::Bus::chip_clock(header.is_pal());
        let srtc = (header.chip == Some(Chip::Srtc)).then(|| Srtc::new(rate));
        // The SPC7110's board has Epson's clock too when the header's
        // byte ends in 9.
        let spc7110 = (header.chip == Some(Chip::Spc7110)).then(|| Box::new(Spc7110::new(rom.len(), (header.kind & 0x0F == 9).then(|| EpsonRtc::new(rate)))));
        let mut st018 = (header.chip == Some(Chip::St018)).then(|| Box::new(St018::new(rate)));
        // The ST018's program and data, too, may come after the game.
        let st018_file = st018::PROGRAM_BYTES + st018::DATA_BYTES;
        if let Some(st018) = &mut st018
            && rom.len() > st018_file
            && rom.len() & 0x3_FFFF == st018_file
        {
            let file = rom.split_off(rom.len() - st018_file);
            st018.set_program(&file).expect("it is the size asked for");
        }
        let ram = vec![0xFF; if dsp_board == DspBoard::Seta { 0 } else if obc1.is_some() { header.ram.max(0x2000) } else { header.ram }];
        let fx = (header.chip == Some(Chip::SuperFx)).then(|| Box::new(SuperFx::new(crate::bus::Bus::chip_clock(header.is_pal()), !header.mario_chip())));
        let sa1 = (header.chip == Some(Chip::Sa1)).then(|| Box::new(Sa1::new(header.is_pal())));
        // The BS-X cartridge is known by its code, as bsnes knows it.
        // The header says only that there is a chip.
        let bsx = (header.code == "ZBSJ").then(|| Box::new(Bsx::new(rate)));
        let hooked = obc1.is_some() || sdd1.is_some() || cx4.is_some() || srtc.is_some() || spc7110.is_some() || st018.is_some() || bsx.is_some();
        // Their codes say so: `Z`, two letters, `J`.
        let slot = match (matches!(header.code.as_bytes(), [b'Z', _, _, b'J']), header.chip, header.map) {
            (true, None, Map::LoRom) => Some(Slot::Lo),
            (true, None, _) => Some(Slot::Hi),
            (true, Some(Chip::Sa1), _) => Some(Slot::Sa1),
            _ => None,
        };
        let mut cart = Self { header, rom, ram, patched: Vec::new(), fx, sa1, dsp, dsp_board, slot, slot_pack: None, slot_file: Vec::new(), own_rom: Vec::new(), obc1, sdd1, cx4, srtc, spc7110, st018, bsx, straight: false, script: false, hooked, time: None };
        if let Some(obc1) = &mut cart.obc1 {
            obc1.power(&cart.ram);
        }
        Ok(cart)
    }

    /// From a Satellaview download, as a memory pack held it: the pack
    /// in the BS-X cartridge's slot, with the machine as that cartridge
    /// leaves it on starting the pack's first download. It plays once
    /// the cartridge's own file is given ([`Self::set_chip_file`]):
    /// downloads call on its program.
    pub fn for_pack(file: &[u8]) -> Result<Self, NotAGame> {
        let pack = crate::PackHeader::parse(file).ok_or(NotAGame)?;
        // The cartridge's own: 32 KiB of save memory and a battery.
        let header = Header { title: pack.title.clone(), code: String::new(), map: pack.map, fast: pack.fast, chip: None, kind: 0, ram: 0x8000, battery: true, country: 0, version: 0, valid: pack.valid, copier: 0 };
        let bsx = Bsx::started(crate::bus::Bus::chip_clock(false), file, pack.map != Map::LoRom, pack.to_psram, pack.blocks);
        Ok(Self { header, rom: Vec::new(), ram: vec![0xFF; 0x8000], patched: Vec::new(), fx: None, sa1: None, dsp: None, dsp_board: DspBoard::Hi, slot: None, slot_pack: None, slot_file: Vec::new(), own_rom: Vec::new(), obc1: None, sdd1: None, cx4: None, srtc: None, spc7110: None, st018: None, bsx: Some(Box::new(bsx)), straight: true, script: pack.script, hooked: true, time: None })
    }

    /// Whether this is a download to start by itself, with the BS-X
    /// cartridge's program there to set the machine up first.
    pub(crate) fn starts_straight(&self) -> bool {
        self.straight && !self.script && !self.rom.is_empty()
    }

    /// The BS-X cartridge from its file, with a download's pack in its
    /// slot: started in the town, as the hardware did.
    pub fn town_with_pack(bios: &[u8], file: &[u8]) -> Result<Self, NotAGame> {
        let mut cart = Self::from_bytes(bios).ok().filter(|cart| cart.bsx.is_some()).ok_or(NotAGame)?;
        cart.set_pack(Some(file));
        Ok(cart)
    }

    /// Whether the cartridge's chip, if it has one, is one this core has.
    pub fn playable(&self) -> bool {
        self.header.chip != Some(Chip::Other) || self.bsx.is_some()
    }

    /// Put a Satellaview memory pack in the cartridge's slot, or take it
    /// out: whether the cartridge has a slot.
    pub fn set_pack(&mut self, file: Option<&[u8]>) -> bool {
        if let Some(bsx) = &mut self.bsx {
            bsx.set_pack(file);
            return true;
        }
        match self.slot {
            Some(Slot::Sa1) => {
                if self.own_rom.is_empty() {
                    self.own_rom = std::mem::take(&mut self.rom);
                }
                self.rom = match file {
                    None => self.own_rom.clone(),
                    Some(file) => {
                        let pack = Pack::flash(file);
                        let own = (0..0x40_0000).map(|at| self.own_rom[Self::mirror(at, self.own_rom.len())]);
                        own.chain((0..0x40_0000u32).map(|at| pack.read(at, 0))).collect()
                    }
                };
            }
            Some(_) => {
                // The board holds the pack's pin, so a game can write
                // what it makes there.
                self.slot_pack = file.map(|file| {
                    let mut pack = Pack::flash(file);
                    pack.set_writable(true);
                    pack
                });
            }
            None => return false,
        }
        self.slot_file = file.map_or(Vec::new(), <[u8]>::to_vec);
        true
    }

    /// Whether the cartridge has a slot for a memory pack.
    pub fn has_slot(&self) -> bool {
        self.bsx.is_some() || self.slot.is_some()
    }

    /// Whether a memory pack is in the slot.
    pub fn has_pack(&self) -> bool {
        !self.slot_file.is_empty() || self.bsx.as_ref().is_some_and(|bsx| bsx.pack.is_some())
    }

    /// The memory pack in the slot, if there is one that can be written.
    pub fn pack(&self) -> Option<&Pack> {
        self.slot_pack.as_ref().or_else(|| self.bsx.as_ref()?.pack.as_ref())
    }

    fn pack_mut(&mut self) -> Option<&mut Pack> {
        match &mut self.slot_pack {
            Some(pack) => Some(pack),
            None => self.bsx.as_mut()?.pack.as_mut(),
        }
    }

    /// Where in the pack one of the slot's addresses is. The LoROM
    /// board has it in banks of 32 KiB as it has its ROM, each bank's
    /// two halves the same, which is where *Sound Novel Tsukuru* looks
    /// for each block's header (`$C0:FFDA`, `$C4:FFDA`, and on): with
    /// the pack laid out end to end, as bsnes has it, the game says no
    /// pack is in. The HiROM board has it end to end.
    fn in_pack(&self, bank: u8, addr: u16) -> u32 {
        if self.slot == Some(Slot::Lo) {
            return (bank as u32 & 0x3F) << 15 | addr as u32 & 0x7FFF;
        }
        (bank as u32) << 16 | addr as u32
    }

    /// Whether an address is the slot's, on a board that has one beside
    /// its ROM.
    fn in_slot(&self, bank: u8, addr: u16) -> bool {
        let low = bank & 0x7F;
        match self.slot {
            Some(Slot::Lo) => (0xC0..=0xEF).contains(&bank),
            Some(Slot::Hi) => (0x20..=0x3F).contains(&low) && addr >= 0x8000 || (0x60..=0x7D).contains(&low) || bank >= 0xFE,
            _ => false,
        }
    }

    /// The chip's program, if the cartridge has a chip that needs one and
    /// doesn't have it yet: what to ask the player for.
    pub fn missing_program(&self) -> Option<&'static str> {
        if self.straight && self.rom.is_empty() {
            return Some("BS-X.bin");
        }

        if self.cx4.as_ref().is_some_and(|cx4| !cx4.loaded()) {
            return Some("cx4.rom");
        }
        if self.st018.as_ref().is_some_and(|st018| !st018.loaded()) {
            return Some("st018.rom");
        }
        self.dsp.as_ref().filter(|dsp| !dsp.loaded()).map(|dsp| dsp.kind().wanted())
    }

    /// Offer the cartridge a chip's file by its name among the core's
    /// firmware files: whether it took it. A DSP-1 takes the other
    /// revision's program until its own comes.
    pub fn set_chip_file(&mut self, file_name: &str, data: &[u8]) -> Result<bool, String> {
        // The BS-X cartridge's program, for a download to call.
        if file_name == "BS-X.bin" {
            if !self.straight {
                return Ok(false);
            }
            if !Self::from_bytes(data).is_ok_and(|cart| cart.bsx.is_some()) {
                return Err("the file isn't the BS-X cartridge".into());
            }
            self.rom = data.to_vec();
            return Ok(true);
        }
        if let Some(cx4) = &mut self.cx4
            && file_name == "cx4.rom"
        {
            cx4.set_table(data)?;
            return Ok(true);
        }
        if let Some(st018) = &mut self.st018
            && file_name == "st018.rom"
        {
            st018.set_program(data)?;
            return Ok(true);
        }
        let (Some(dsp), Some(kind)) = (&mut self.dsp, Kind::from_file_name(file_name)) else { return Ok(false) };
        let want = dsp.kind();
        let stand_in = matches!((kind, want), (Kind::Dsp1, Kind::Dsp1b) | (Kind::Dsp1b, Kind::Dsp1)) && !dsp.loaded();
        if kind != want && !stand_in {
            return Ok(false);
        }
        dsp.set_program(kind, data)?;
        Ok(true)
    }

    /// What the battery keeps, if there is one.
    pub fn battery_save(&self) -> Option<Vec<u8>> {
        if !self.header.battery {
            return None;
        }
        let mut save = match &self.dsp {
            Some(dsp) if self.dsp_board == DspBoard::Seta => dsp.ram_bytes(),
            _ if !self.ram.is_empty() => self.ram.clone(),
            _ => return None,
        };
        // A clock's time comes after the memory, with the time of saving.
        let now = self.now();
        if let Some(srtc) = &self.srtc {
            save.extend(srtc.saved(now));
        }
        if let Some(rtc) = self.spc7110.as_ref().and_then(|chip| chip.rtc.as_ref()) {
            save.extend(rtc.saved(now));
        }
        // And what was written to a memory pack.
        if let Some(pack) = self.pack().and_then(|pack| pack.save()) {
            save.extend(pack);
        }
        Some(save)
    }

    fn now(&self) -> u64 {
        self.time.unwrap_or_else(|| SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs()))
    }

    pub fn load_battery_save(&mut self, data: &[u8]) -> Result<(), String> {
        if let Some(dsp) = &mut self.dsp
            && self.dsp_board == DspBoard::Seta
        {
            return dsp.set_ram_bytes(data);
        }
        // A memory pack's part comes after the cartridge's: a save
        // without it is from before the pack was written to.
        let kept = self.ram.len();
        let data = match self.pack_mut() {
            Some(pack) if data.len() > kept => {
                if !pack.load_save(&data[kept..]) {
                    return Err(format!("the save is {} bytes, which isn't the cartridge's {kept} and this memory pack's", data.len()));
                }
                &data[..kept]
            }
            _ => data,
        };
        // A save from before the clock was kept, or from an emulator
        // that keeps it elsewhere, leaves the clock as it is.
        let now = self.now();
        let clocked = self.srtc.is_some() || self.spc7110.as_ref().is_some_and(|chip| chip.rtc.is_some());
        let data = match data.split_last_chunk::<{ rtc::SAVED }>() {
            Some((memory, clock)) if clocked && memory.len() == self.ram.len() => {
                if let Some(srtc) = &mut self.srtc {
                    srtc.restore(clock, now);
                }
                if let Some(rtc) = self.spc7110.as_mut().and_then(|chip| chip.rtc.as_mut()) {
                    rtc.restore(clock, now);
                }
                memory
            }
            _ => data,
        };
        if data.len() != self.ram.len() {
            return Err(format!("the save is {} bytes and the cartridge keeps {}", data.len(), self.ram.len()));
        }
        self.ram.copy_from_slice(data);
        // The OBC1 keeps its settings there.
        if let Some(obc1) = &mut self.obc1 {
            obc1.power(&self.ram);
        }
        Ok(())
    }

    /// What of the NEC chip the console's address reaches, if anything.
    pub(crate) fn dsp_port(&self, addr: u32) -> Option<DspPort> {
        let (low, a) = ((addr >> 16) as u8 & 0x7F, addr as u16);
        let halves = |upper: bool| Some(if upper { DspPort::Status } else { DspPort::Data });
        match self.dsp_board {
            DspBoard::Lo if (0x30..=0x3F).contains(&low) && a >= 0x8000 => halves(a >= 0xC000),
            DspBoard::LoRamSmall if (0x20..=0x3F).contains(&low) && a >= 0x8000 => halves(a >= 0xC000),
            DspBoard::LoRam if (0x60..=0x6F).contains(&low) && a < 0x8000 => halves(a >= 0x4000),
            DspBoard::Hi if low <= 0x1F && (0x6000..=0x7FFF).contains(&a) => halves(a >= 0x7000),
            DspBoard::Seta if (0x60..=0x67).contains(&low) && a < 0x4000 => halves(a & 1 != 0),
            DspBoard::Seta if (0x68..=0x6F).contains(&low) && a < 0x8000 => Some(DspPort::Ram(a as u32 & 0xFFF)),
            _ => None,
        }
    }

    pub(crate) fn dsp_read(&mut self, port: DspPort) -> u8 {
        let dsp = self.dsp.as_mut().expect("asked only of a cartridge with the chip");
        match port {
            DspPort::Data => dsp.read_dr(),
            DspPort::Status => dsp.read_sr(),
            DspPort::Ram(at) => dsp.read_ram(at),
        }
    }

    pub(crate) fn dsp_write(&mut self, port: DspPort, value: u8) {
        let dsp = self.dsp.as_mut().expect("asked only of a cartridge with the chip");
        match port {
            DspPort::Data => dsp.write_dr(value),
            // Nothing of the status register is the console's to write.
            DspPort::Status => {}
            DspPort::Ram(at) => dsp.write_ram(at, value),
        }
    }

    /// The power coming on, or the reset button, as the chip sees it.
    pub fn power(&mut self) {
        if let Some(fx) = &mut self.fx {
            fx.power();
        }
        if let Some(sa1) = &mut self.sa1 {
            sa1.power();
        }
        if let Some(dsp) = &mut self.dsp {
            dsp.power();
        }
        if let Some(obc1) = &mut self.obc1 {
            obc1.power(&self.ram);
        }
        if let Some(sdd1) = &mut self.sdd1 {
            sdd1.power();
        }
        if let Some(cx4) = &mut self.cx4 {
            cx4.power();
        }
        if let Some(srtc) = &mut self.srtc {
            srtc.power();
        }
        if let Some(spc7110) = &mut self.spc7110 {
            spc7110.power();
        }
        if let Some(st018) = &mut self.st018 {
            st018.power();
        }
        if let Some(bsx) = &mut self.bsx {
            bsx.power();
        }
        if let Some(pack) = &mut self.slot_pack {
            pack.power();
            pack.set_writable(true);
        }
    }

    /// Whether the chip must be brought up to the console's time before
    /// this address is read or written: the CX4's own addresses, and the
    /// ROM while it runs, which it can take from the console.
    pub(crate) fn wants_sync(&self, addr: u32) -> bool {
        let near = addr & 0x40_0000 == 0;
        // A pack that is erasing keeps time.
        if let Some(bsx) = &self.bsx {
            return bsx.pack.is_some() && (addr & 0x40_8000 != 0);
        }
        if self.spc7110.is_some() {
            // Its registers, and the clock's beside them.
            return near && addr & 0xFF80 == 0x4800 || addr >> 16 & 0xF7 == 0x50;
        }
        if self.st018.is_some() {
            return near && addr & 0xFF00 == 0x3800;
        }
        self.cx4.as_ref().is_some_and(|cx4| addr & 0x40_0000 == 0 && (addr & 0xE000 == 0x6000 || addr & 0x8000 != 0 && cx4.running()))
    }

    /// The console's read on a board with an OBC1, an S-DD1 or a CX4, if
    /// the chip answers at the address: `mdr` is what the bus last
    /// carried.
    pub(crate) fn chip_read(&mut self, addr: u32, mdr: u8) -> Option<u8> {
        let (bank, a) = ((addr >> 16) as u8, addr as u16);
        let near = bank & 0x40 == 0;
        if self.bsx.is_some() {
            let now = self.now();
            return self.bsx.as_mut()?.read(addr, &self.rom, &self.ram, mdr, now);
        }
        if let Some(srtc) = &mut self.srtc {
            return (near && a & 0xFFFE == 0x2800).then(|| srtc.read(a, mdr));
        }
        if let Some(spc7110) = &mut self.spc7110 {
            return spc7110.read(addr, &self.rom, &self.ram, mdr);
        }
        if let Some(st018) = &mut self.st018 {
            return (near && a & 0xFF00 == 0x3800).then(|| st018.read(a));
        }
        if let Some(obc1) = &self.obc1 {
            return Self::obc1_has(bank, a).then(|| obc1.read(a, &self.ram));
        }
        if let Some(sdd1) = &mut self.sdd1 {
            if bank >= 0xC0 {
                return Some(sdd1.read_far(addr, &self.rom));
            }
            // Between the registers, the board gives a byte of the ROM.
            return (near && (0x4800..=0x480F).contains(&a)).then(|| sdd1.read_io(a).unwrap_or(self.rom[Self::mirror(a as usize, self.rom.len())]));
        }
        let cx4 = self.cx4.as_ref().filter(|_| near)?;
        match a {
            0x6000..=0x7FFF => Some(if a & 0xC00 != 0xC00 { cx4.read_data(a) } else { cx4.read_io(a) }),
            // While the chip has the ROM, the console finds only the
            // chip's own vectors there.
            0x8000..=0xFFFF if cx4.busy() => Some(if bank & 0x7F == 0 && a >= 0xFFC0 { cx4.read_io(0x7F40 | a & 0x3F) } else { mdr }),
            _ => None,
        }
    }

    /// The console's write on such a board: whether the chip took it.
    pub(crate) fn chip_write(&mut self, addr: u32, value: u8) -> bool {
        let (bank, a) = ((addr >> 16) as u8, addr as u16);
        let near = bank & 0x40 == 0;
        if let Some(bsx) = &mut self.bsx {
            return bsx.write(addr, value, &mut self.ram);
        }
        if let Some(srtc) = &mut self.srtc {
            if near && a & 0xFFFE == 0x2800 {
                srtc.write(a, value);
                return true;
            }
        } else if let Some(spc7110) = &mut self.spc7110 {
            return spc7110.write(addr, value, &self.rom, &mut self.ram);
        } else if let Some(st018) = &mut self.st018 {
            if near && a & 0xFF00 == 0x3800 {
                st018.write(a, value);
                return true;
            }
        } else if let Some(obc1) = &mut self.obc1 {
            if Self::obc1_has(bank, a) {
                obc1.write(a, value, &mut self.ram);
                return true;
            }
        } else if let Some(sdd1) = &mut self.sdd1 {
            match a {
                // The chip listens as the console sets up a transfer.
                0x4300..=0x437F if near => sdd1.dma_write(a, value),
                0x4800..=0x480F if near => {
                    sdd1.write_io(a, value);
                    return true;
                }
                _ => {}
            }
        } else if let Some(cx4) = &mut self.cx4
            && near
            && (0x6000..=0x7FFF).contains(&a)
        {
            if a & 0xC00 != 0xC00 { cx4.write_data(a, value) } else { cx4.write_io(a, value) }
            return true;
        }
        false
    }

    /// Whether an address is the OBC1's: `$6000` to `$7FFF` below the
    /// ROM, and that and the top of banks `$70` and `$71`.
    fn obc1_has(bank: u8, a: u16) -> bool {
        let window = (0x6000..=0x7FFF).contains(&a);
        bank & 0x40 == 0 && window || bank & 0x7E == 0x70 && (window || a >= 0xE000)
    }

    /// Whether the cartridge has a processor of its own, which runs
    /// beside the console's.
    pub(crate) fn has_processor(&self) -> bool {
        self.fx.is_some() || self.sa1.is_some() || self.dsp.is_some() || self.cx4.is_some() || self.srtc.is_some() || self.spc7110.is_some() || self.st018.is_some() || self.pack().is_some()
    }

    /// The console's clock went on: the chip's goes on with it. `mar` is
    /// the address the console's bus last carried.
    pub(crate) fn run_chip(&mut self, clocks: u64, mar: u32) {
        if let Some(fx) = &mut self.fx {
            fx.run(clocks, &mut Memory::new(&self.rom, &mut self.ram));
        }
        if let Some(sa1) = &mut self.sa1 {
            sa1.run(clocks, mar, &mut Pak { rom: &self.rom, ram: &mut self.ram });
        }
        if let Some(dsp) = &mut self.dsp {
            dsp.run(clocks);
        }
        if let Some(cx4) = &mut self.cx4 {
            cx4.run(clocks, &mut cx4::Mem { rom: &self.rom, ram: &mut self.ram });
        }
        if let Some(srtc) = &mut self.srtc {
            srtc.run(clocks);
        }
        if let Some(spc7110) = &mut self.spc7110 {
            spc7110.run(clocks, &self.rom);
        }
        if let Some(st018) = &mut self.st018 {
            st018.run(clocks);
        }
        if let Some(bsx) = &mut self.bsx {
            bsx.run(clocks);
        }
        if let Some(pack) = &mut self.slot_pack {
            pack.step(clocks, crate::bus::Bus::chip_clock(self.header.is_pal()) as u64);
        }
    }

    /// Whether the chip is asking the console for an interrupt.
    pub(crate) fn irq(&mut self) -> bool {
        if let Some(sa1) = &mut self.sa1 {
            return sa1.irq(&mut Pak { rom: &self.rom, ram: &mut self.ram });
        }
        self.fx.as_ref().is_some_and(|fx| fx.irq()) || self.cx4.as_ref().is_some_and(|cx4| cx4.irq())
    }

    /// Have the chip done with all the console's time so far: before
    /// anything looks at the memory it shares.
    pub(crate) fn settle(&mut self) {
        if let Some(sa1) = &mut self.sa1 {
            sa1.catch_up(&mut Pak { rom: &self.rom, ram: &mut self.ram });
        }
    }

    /// The console's region changed, and its clock with it.
    pub(crate) fn set_region(&mut self, pal: bool) {
        if let Some(fx) = &mut self.fx {
            fx.set_console_rate(crate::bus::Bus::chip_clock(pal));
        }
        if let Some(sa1) = &mut self.sa1 {
            sa1.set_pal(pal);
        }
        if let Some(dsp) = &mut self.dsp {
            dsp.set_console_rate(crate::bus::Bus::chip_clock(pal));
        }
        if let Some(cx4) = &mut self.cx4 {
            cx4.set_console_rate(crate::bus::Bus::chip_clock(pal));
        }
        if let Some(srtc) = &mut self.srtc {
            srtc.set_console_rate(crate::bus::Bus::chip_clock(pal));
        }
        if let Some(rtc) = self.spc7110.as_mut().and_then(|chip| chip.rtc.as_mut()) {
            rtc.set_console_rate(crate::bus::Bus::chip_clock(pal));
        }
        if let Some(st018) = &mut self.st018 {
            st018.set_console_rate(crate::bus::Bus::chip_clock(pal));
        }
        if let Some(bsx) = &mut self.bsx {
            bsx.set_rate(crate::bus::Bus::chip_clock(pal));
        }
    }

    /// The console's read on an SA-1's board, if the address is the
    /// cartridge's: `mdr`, what the bus last carried, where nothing
    /// answers.
    pub(crate) fn sa1_read(&mut self, addr: u32, mdr: u8) -> Option<u8> {
        let sa1 = self.sa1.as_mut()?;
        Some(sa1.read(addr, &mut Pak { rom: &self.rom, ram: &mut self.ram })?.unwrap_or(mdr))
    }

    /// The console's write on an SA-1's board: whether the address was
    /// the cartridge's.
    pub(crate) fn sa1_write(&mut self, addr: u32, value: u8) -> bool {
        match &mut self.sa1 {
            Some(sa1) => sa1.write(addr, value, &mut Pak { rom: &self.rom, ram: &mut self.ram }),
            None => false,
        }
    }

    /// The Super FX's board, as bsnes has it: the ROM in the lower banks
    /// as a LoROM and whole from `$40`, the RAM's first 8 KiB at `$6000`
    /// and all of it at `$70`.
    fn place_fx(&self, bank: u8, addr: u16) -> Option<(bool, usize)> {
        let rom = |at: usize| Some((false, Self::mirror(at, self.rom.len())));
        let ram = |at: usize| (!self.ram.is_empty()).then(|| (true, at % self.ram.len()));
        match (bank & 0x7F, addr) {
            (0x00..=0x3F, 0x8000..=0xFFFF) => rom((bank as usize) << 15 | addr as usize & 0x7FFF),
            (0x00..=0x3F, 0x6000..=0x7FFF) => ram(addr as usize & 0x1FFF),
            (0x40..=0x5F, _) => rom((bank as usize) << 16 | addr as usize),
            (0x70..=0x71, _) => ram((bank as usize & 1) << 16 | addr as usize),
            _ => None,
        }
    }

    pub(crate) fn save_state(&self, w: &mut StateWriter) {
        if let Some(fx) = &self.fx {
            fx.save_state(w);
        }
        if let Some(sa1) = &self.sa1 {
            sa1.save_state(w);
        }
        if let Some(dsp) = &self.dsp {
            dsp.save_state(w);
        }
        if let Some(obc1) = &self.obc1 {
            obc1.save_state(w);
        }
        if let Some(sdd1) = &self.sdd1 {
            sdd1.save_state(w);
        }
        if let Some(cx4) = &self.cx4 {
            cx4.save_state(w);
        }
        if let Some(srtc) = &self.srtc {
            srtc.save_state(w);
        }
        if let Some(spc7110) = &self.spc7110 {
            spc7110.save_state(w);
        }
        if let Some(st018) = &self.st018 {
            st018.save_state(w);
        }
        if let Some(bsx) = &self.bsx {
            bsx.save_state(w);
        }
        if let Some(pack) = &self.slot_pack {
            pack.save_state(w);
        }
    }

    pub(crate) fn load_state(&mut self, r: &mut StateReader) -> Result<(), StateError> {
        if let Some(fx) = &mut self.fx {
            fx.load_state(r)?;
        }
        if let Some(sa1) = &mut self.sa1 {
            sa1.load_state(r)?;
        }
        if let Some(dsp) = &mut self.dsp {
            dsp.load_state(r)?;
        }
        if let Some(obc1) = &mut self.obc1 {
            obc1.load_state(r)?;
        }
        if let Some(sdd1) = &mut self.sdd1 {
            sdd1.load_state(r)?;
        }
        if let Some(cx4) = &mut self.cx4 {
            cx4.load_state(r)?;
        }
        if let Some(srtc) = &mut self.srtc {
            srtc.load_state(r)?;
        }
        if let Some(spc7110) = &mut self.spc7110 {
            spc7110.load_state(r)?;
        }
        if let Some(st018) = &mut self.st018 {
            st018.load_state(r)?;
        }
        if let Some(bsx) = &mut self.bsx {
            bsx.load_state(r)?;
        }
        if let Some(pack) = &mut self.slot_pack {
            pack.load_state(r, &self.slot_file)?;
        }
        Ok(())
    }

    /// Where an address past the ROM's end lands: each smaller piece of a
    /// ROM that isn't a power of two is repeated to fill the space.
    pub(crate) fn mirror(mut addr: usize, mut size: usize) -> usize {
        if size == 0 {
            return 0;
        }
        let (mut base, mut mask) = (0, 1 << 23);
        while addr >= size {
            while addr & mask == 0 {
                mask >>= 1;
            }
            addr -= mask;
            if size > mask {
                size -= mask;
                base += mask;
            }
            mask >>= 1;
        }
        base + addr
    }

    /// Where in the ROM or the save memory an address is, if anywhere.
    pub(crate) fn place(&self, bank: u8, addr: u16) -> Option<(bool, usize)> {
        if self.fx.is_some() {
            return self.place_fx(bank, addr);
        }
        if self.sa1.is_some() {
            // The chip does its own wiring.
            return None;
        }
        // The slot's banks are the pack's, or nothing's.
        if self.in_slot(bank, addr) {
            return None;
        }
        let rom = |at: usize| Some((false, Self::mirror(at, self.rom.len())));
        let low = bank & 0x7F;
        let lower = |at: usize| rom((low as usize) << 15 | at & 0x7FFF);
        let kept = |at: usize| (!self.ram.is_empty()).then(|| (true, at % self.ram.len()));
        // The OBC1 stands before the memory, and the ROM is only under
        // the lower banks.
        if self.obc1.is_some() {
            return if low < 0x40 && addr >= 0x8000 { lower(addr as usize) } else { None };
        }
        if let Some(sdd1) = &self.sdd1 {
            if let Some(at) = sdd1.place(bank, addr) {
                return rom(at);
            }
            return match (bank, addr) {
                (0x00..=0x3F | 0x80..=0xBF, 0x6000..=0x7FFF) => kept((low as usize) << 13 | addr as usize & 0x1FFF),
                (0x70..=0x73, _) => kept((bank as usize - 0x70) << 15 | addr as usize & 0x7FFF),
                _ => None,
            };
        }
        // The SPC7110 answers for all of its board itself, and so does
        // the BS-X cartridge.
        if self.spc7110.is_some() || self.bsx.is_some() {
            return None;
        }
        // The ST018's board: the ROM in the upper half of every bank and
        // again below it from bank `$40`, the save memory from `$70`.
        if self.st018.is_some() {
            return match (low, addr) {
                (0x70..=0x7D, _) => kept((low as usize - 0x70) << 16 | addr as usize),
                (0x7E..=0x7F, _) if bank < 0x80 => None,
                (_, 0x8000..=0xFFFF) => lower(addr as usize),
                (0x40..=0x6F, _) => lower(addr as usize),
                _ => None,
            };
        }
        if self.cx4.is_some() {
            return match (bank, addr) {
                (0x00..=0x3F | 0x80..=0xBF, 0x8000..=0xFFFF) => lower(addr as usize),
                (0x70..=0x77, 0x0000..=0x7FFF) => kept((bank as usize - 0x70) << 15 | addr as usize),
                _ => None,
            };
        }
        // The LoROM boards with a NEC chip wire the ROM to the upper half
        // of fewer banks than others do, and nothing below it.
        if self.dsp.is_some() && self.header.map == Map::LoRom {
            let saves = (0x70..=if bank < 0x80 { 0x7D } else { 0x7F }).contains(&low) && !self.ram.is_empty();
            let reach = match self.dsp_board {
                DspBoard::Seta => 0x7F,
                DspBoard::LoRam => 0x3F,
                _ => 0x1F,
            };
            return match self.dsp_board {
                // The small board's save memory has the whole bank.
                DspBoard::LoRamSmall if saves => Some((true, ((low as usize - 0x70) << 16 | addr as usize) % self.ram.len())),
                _ if addr >= 0x8000 && low <= reach && bank != 0x7E && bank != 0x7F => rom((low as usize) << 15 | addr as usize & 0x7FFF),
                DspBoard::LoRam if saves && addr < 0x8000 => Some((true, ((low as usize - 0x70) << 15 | addr as usize) % self.ram.len())),
                _ => None,
            };
        }
        match self.header.map {
            Map::LoRom => {
                if addr < 0x8000 {
                    if low >= 0x70 && !self.ram.is_empty() {
                        return Some((true, ((low as usize - 0x70) << 15 | addr as usize) % self.ram.len()));
                    }
                    if low < 0x40 {
                        return None;
                    }
                }
                if self.slot.is_some() {
                    // A megabyte to each 32 banks: the first, the second,
                    // the third, and the second again. The banks above
                    // are the memory pack's.
                    let base = match bank {
                        0x00..=0x1F => 0x00_0000,
                        0x80..=0x9F => 0x20_0000,
                        0x20..=0x3F | 0xA0..=0xBF => 0x10_0000,
                        _ => return None,
                    };
                    return rom(base | (low as usize & 0x1F) << 15 | addr as usize & 0x7FFF);
                }
                rom((low as usize) << 15 | addr as usize & 0x7FFF)
            }
            Map::HiRom | Map::ExHiRom => {
                if low < 0x40 && addr < 0x8000 {
                    if addr >= 0x6000 && low >= 0x20 && !self.ram.is_empty() {
                        return Some((true, ((low as usize & 0x1F) << 13 | addr as usize & 0x1FFF) % self.ram.len()));
                    }
                    return None;
                }
                // A ROM past 4 MiB has its second half in the lower banks.
                let far = if self.header.map == Map::ExHiRom && bank < 0x80 { 0x40_0000 } else { 0 };
                rom(far | (low as usize & 0x3F) << 16 | addr as usize)
            }
        }
    }

    /// Have the ROM read as these bytes at these places, and as itself
    /// everywhere else.
    pub(crate) fn set_rom_patches(&mut self, patches: &[(usize, u8)]) {
        for (at, old) in self.patched.drain(..).rev() {
            self.rom[at] = old;
        }
        for &(at, value) in patches {
            self.patched.push((at, self.rom[at]));
            self.rom[at] = value;
        }
    }

    pub fn read(&self, bank: u8, addr: u16) -> Option<u8> {
        if let Some(pack) = &self.slot_pack
            && self.in_slot(bank, addr)
        {
            return Some(pack.read(self.in_pack(bank, addr), 0));
        }
        let (ram, at) = self.place(bank, addr)?;
        // While the chip runs with the ROM or the RAM, the console finds
        // the chip's own vectors in the one and nothing in the other.
        if let Some(fx) = &self.fx {
            if ram && fx.has_ram() {
                return None;
            }
            if !ram && fx.has_rom() {
                return Some(SuperFx::vector(at));
            }
        }
        Some(if ram { self.ram[at] } else { self.rom[at] })
    }

    pub fn write(&mut self, bank: u8, addr: u16, value: u8) {
        if self.slot_pack.is_some() && self.in_slot(bank, addr) {
            let at = self.in_pack(bank, addr);
            if let Some(pack) = &mut self.slot_pack {
                pack.write(at, value);
            }
            return;
        }
        if let Some((true, at)) = self.place(bank, addr) {
            self.ram[at] = value;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_rom_that_is_not_a_power_of_two_repeats_its_last_piece() {
        // 3 units of a quarter: the fourth quarter is the third again.
        assert_eq!(Cart::mirror(0x30_0000, 0x30_0000), 0x20_0000);
        assert_eq!(Cart::mirror(0x40_0000, 0x30_0000), 0);
        assert_eq!(Cart::mirror(0x12_3456, 0x10_0000), 0x02_3456);
    }

    /// A game's file with this title, map, kind of cartridge and save
    /// memory, and `sub` where the header names a chip more closely.
    fn game(len: usize, title: &[u8], map: u8, kind: u8, ram: u8, sub: u8) -> Vec<u8> {
        let at = if map & 1 == 0 { 0x7FC0 } else { 0xFFC0 };
        let mut rom = vec![0u8; len];
        rom[at..at + 21].fill(b' ');
        rom[at..at + title.len()].copy_from_slice(title);
        rom[at - 1] = sub;
        rom[at + 0x15] = map;
        rom[at + 0x16] = kind;
        rom[at + 0x17] = 0x0A;
        rom[at + 0x18] = ram;
        rom[at + 0x19] = 0x01;
        rom[at + 0x3C..at + 0x3E].copy_from_slice(&0x8000u16.to_le_bytes());
        rom[if at == 0x7FC0 { 0 } else { 0x8000 }] = 0x78;
        let sum = rom.iter().fold(0u16, |s, &b| s.wrapping_add(b as u16)).wrapping_add(0x1FE);
        rom[at + 0x1C..at + 0x1E].copy_from_slice(&(!sum).to_le_bytes());
        rom[at + 0x1E..at + 0x20].copy_from_slice(&sum.to_le_bytes());
        rom
    }

    /// A pack that says in each byte which of its sixteen blocks it is.
    fn pack() -> Vec<u8> {
        (0..0x10_0000u32).map(|i| 0xA0 | (i >> 16) as u8).collect()
    }

    #[test]
    fn a_pack_in_a_lorom_slot_is_in_the_upper_banks() {
        let mut file = game(0x30_0000, b"DERBY STALLION 96", 0x30, 0x02, 5, 0);
        file[0x7FDA] = 0x33;
        file[0x7FB2..0x7FB6].copy_from_slice(b"ZDBJ");
        let mut cart = Cart::from_bytes(&file).unwrap();
        assert!(cart.has_slot() && cart.pack().is_none() && cart.read(0xC3, 0x0000).is_none());
        assert!(cart.set_pack(Some(&pack())));
        // In banks of 32 KiB, each bank's halves the same: two banks to
        // each of the pack's blocks of 64 KiB.
        assert_eq!((cart.read(0xC3, 0x0000), cart.read(0xC3, 0x8000), cart.read(0xC6, 0xFFDA), cart.read(0xDF, 0xFFFF)), (Some(0xA1), Some(0xA1), Some(0xA3), Some(0xAF)));
        assert_eq!((cart.read(0xE0, 0x8000), cart.read(0xEF, 0xFFFF), cart.read(0xF0, 0x8000)), (Some(0xA0), Some(0xA7), cart.read(0x70, 0x8000)));
        assert_eq!(cart.read(0x80, 0x8000), Some(file[0x20_0000]));
        // The game can write to it: the board holds the pin.
        cart.write(0xC0, 0x0000, 0x10);
        cart.write(0xC6, 0x0000, 0x21);
        cart.write(0xC0, 0x0000, 0xFF);
        assert_eq!(cart.read(0xC6, 0x0000), Some(0x21));
        // What was written is kept with the save, and comes back.
        let save = cart.battery_save().unwrap();
        assert_eq!(save.len(), cart.ram.len() + 0x10_0000 + 16 * 5);
        let mut other = Cart::from_bytes(&file).unwrap();
        other.set_pack(Some(&pack()));
        other.load_battery_save(&save).unwrap();
        assert_eq!(other.read(0xC6, 0x0000), Some(0x21));
        // And a state has it.
        let mut w = StateWriter::new();
        cart.save_state(&mut w);
        let bytes = w.into_bytes();
        let mut third = Cart::from_bytes(&file).unwrap();
        third.set_pack(Some(&pack()));
        third.load_state(&mut StateReader::new(&bytes)).unwrap();
        assert_eq!(third.read(0xC6, 0x0000), Some(0x21));
        // With the pack out, nothing is there again.
        cart.set_pack(None);
        assert_eq!(cart.read(0xC3, 0x0000), None);
    }

    #[test]
    fn a_pack_in_a_hirom_slot_is_over_the_lower_banks_upper_halves() {
        let mut file = game(0x10_0000, b"SAME GAME", 0x31, 0x02, 5, 0);
        file[0xFFDA] = 0x33;
        file[0xFFB2..0xFFB6].copy_from_slice(b"ZS5J");
        let mut cart = Cart::from_bytes(&file).unwrap();
        assert_eq!(cart.slot, Some(Slot::Hi));
        // Without a pack nothing is there, where a plain board has ROM.
        assert_eq!((cart.read(0x20, 0x8000), cart.read(0x60, 0x0000), cart.read(0xE0, 0x0000)), (None, None, None));
        assert!(cart.read(0x00, 0x8000).is_some() && cart.read(0xC0, 0x0000).is_some() && cart.read(0x40, 0x0000).is_some());
        cart.set_pack(Some(&pack()));
        assert_eq!((cart.read(0x20, 0x8000), cart.read(0xA5, 0xFFFF), cart.read(0x63, 0x0000), cart.read(0xEF, 0x1234)), (Some(0xA0), Some(0xA5), Some(0xA3), Some(0xAF)));
        // The save memory keeps its place below the pack.
        cart.write(0x20, 0x6000, 0x55);
        assert_eq!((cart.read(0x20, 0x6000), cart.read(0x1F, 0x8000).is_some()), (Some(0x55), true));
    }

    #[test]
    fn a_pack_in_an_sa1_slot_is_four_more_megabytes_of_rom() {
        let mut file = game(0x20_0000, b"SD GUNDAM G NEXT", 0x23, 0x35, 5, 0);
        file[0xFFDA] = 0x33;
        file[0xFFB2..0xFFB6].copy_from_slice(b"ZX3J");
        let mut cart = Cart::from_bytes(&file).unwrap();
        assert_eq!((cart.slot, cart.rom.len()), (Some(Slot::Sa1), 0x20_0000));
        cart.set_pack(Some(&pack()));
        assert_eq!(cart.rom.len(), 0x80_0000);
        // Its own ROM twice over, then the pack four times.
        assert!(cart.rom[..0x20_0000] == file[..] && cart.rom[0x20_0000..0x40_0000] == file[..]);
        assert_eq!((cart.rom[0x40_0000], cart.rom[0x4F_FFFF], cart.rom[0x73_0000]), (0xA0, 0xAF, 0xA3));
        cart.set_pack(None);
        assert!(cart.rom == file);
    }

    #[test]
    fn a_cartridge_with_a_slot_has_its_third_megabyte_in_the_upper_banks() {
        // Derby Stallion 96's header: a later one, with the code `ZDBJ`.
        let mut file = game(0x30_0000, b"DERBY STALLION 96", 0x30, 0x02, 5, 0);
        file[0x7FDA] = 0x33;
        file[0x7FB2..0x7FB6].copy_from_slice(b"ZDBJ");
        let cart = Cart::from_bytes(&file).unwrap();
        assert_eq!(cart.slot, Some(Slot::Lo));
        let rom = |bank, addr| cart.place(bank, addr).map(|(_, at)| at);
        assert_eq!((rom(0x00, 0x8000), rom(0x1F, 0xFFFF)), (Some(0), Some(0x0F_FFFF)));
        assert_eq!((rom(0x20, 0x8000), rom(0xA0, 0x8000)), (Some(0x10_0000), Some(0x10_0000)));
        assert_eq!((rom(0x80, 0x8000), rom(0x9F, 0xFFFF)), (Some(0x20_0000), Some(0x2F_FFFF)));
        // The memory pack's banks, with no pack in; the save memory.
        assert_eq!((rom(0xC0, 0x8000), rom(0x40, 0x8000)), (None, None));
        assert_eq!(cart.place(0x70, 0x0000), Some((true, 0)));

        // The same file with a plain code is wired the plain way.
        file[0x7FB2..0x7FB6].copy_from_slice(b"ADBJ");
        let cart = Cart::from_bytes(&file).unwrap();
        assert_eq!(cart.place(0x80, 0x8000), Some((false, 0)));
    }

    #[test]
    fn an_obc1_stands_before_the_memory() {
        let mut cart = Cart::from_bytes(&game(0x10_0000, b"METAL COMBAT", 0x30, 0x25, 3, 0)).unwrap();
        assert!(cart.playable() && cart.hooked && !cart.has_processor());
        // The ROM is under the lower banks only, and the memory is
        // reached through the chip alone.
        assert_eq!((cart.place(0x80, 0x8000), cart.place(0x40, 0x8000), cart.place(0x70, 0x0000)), (Some((false, 0)), None, None));
        assert_eq!(cart.chip_read(0x00_8000, 0), None);
        // Sprite 2 of the table at $1C00, from two of the chip's places.
        assert!(cart.chip_write(0x00_7FF5, 0) && cart.chip_write(0x00_7FF6, 2));
        assert!(cart.chip_write(0x71_FFF1, 0x5A));
        assert_eq!((cart.ram[0x1C09], cart.chip_read(0x80_7C09, 0), cart.chip_read(0x70_7FF1, 0)), (0x5A, Some(0x5A), Some(0x5A)));
        // A save brings the chip's settings back with it.
        let mut save = cart.battery_save().unwrap();
        (save[0x1FF6], save[0x1C0D]) = (3, 0xA5);
        cart.load_battery_save(&save).unwrap();
        assert_eq!(cart.ram[0x1C0D], 0xA5);
        assert_eq!(cart.chip_read(0x00_7FF1, 0), Some(cart.ram[0x1C0D]));
    }

    #[test]
    fn an_s_dd1_shows_the_rom_a_megabyte_at_a_time() {
        let mut file = game(0x40_0000, b"STREET FIGHTER ALPHA2", 0x30, 0x45, 0, 0);
        (file[0x10_0000], file[0x30_0123], file[0x4802]) = (0x11, 0x33, 0x77);
        let mut cart = Cart::from_bytes(&file).unwrap();
        assert!(cart.playable() && cart.hooked);
        // Each quarter of the upper banks starts on its own megabyte.
        assert_eq!((cart.chip_read(0xD0_0000, 0), cart.chip_read(0xF0_0123, 0)), (Some(0x11), Some(0x33)));
        assert!(cart.chip_write(0x00_4804, 3));
        assert_eq!((cart.chip_read(0xC0_0123, 0), cart.chip_read(0x00_4804, 0)), (Some(0x33), Some(3)));
        // Between the registers, the ROM's own byte at that number.
        assert_eq!(cart.chip_read(0x00_4802, 0), Some(0x77));
        // The lower banks' second megabyte, and the first in its place.
        assert_eq!(cart.read(0x20, 0x8000), Some(0x11));
        assert!(cart.chip_write(0x00_4805, 0x81));
        assert_eq!(cart.read(0x20, 0x8000), Some(file[0]));
        // A transfer the chip is armed for reads unpacked bytes, as many
        // as the console said, and then the chip stands down.
        for (addr, value) in [(0x4302, 0x00), (0x4303, 0x00), (0x4304, 0xE0), (0x4305, 4), (0x4306, 0)] {
            assert!(!cart.chip_write(addr, value), "the console's own register too");
        }
        cart.chip_write(0x00_4800, 1);
        cart.chip_write(0x00_4801, 1);
        for _ in 0..4 {
            cart.chip_read(0xE0_0000, 0);
        }
        assert_eq!(cart.chip_read(0x00_4801, 0), Some(0));
        assert_eq!(cart.chip_read(0xE0_0000, 0), Some(file[0x20_0000]));
    }

    #[test]
    fn a_cx4_asks_for_its_table() {
        let file = game(0x10_0000, b"MEGAMAN X2", 0x20, 0xF3, 0, 0x10);
        let mut cart = Cart::from_bytes(&file).unwrap();
        assert!(cart.playable() && cart.has_processor());
        assert_eq!(cart.missing_program(), Some("cx4.rom"));
        assert!(cart.set_chip_file("cx4.rom", &[0; 0x400]).is_err());
        assert_eq!(cart.set_chip_file("dsp1.rom", &[0; 0x2000]), Ok(false));
        assert_eq!(cart.set_chip_file("cx4.rom", &[0; 0xC00]), Ok(true));
        assert_eq!(cart.missing_program(), None);
        // Its memory and its registers are below the ROM.
        assert!(cart.chip_write(0x00_6123, 0x42) && cart.chip_write(0x80_7F49, 0x99));
        assert_eq!((cart.chip_read(0x80_7123, 0), cart.chip_read(0x00_6F49, 0)), (Some(0x42), Some(0x99)));
        assert_eq!(cart.chip_read(0x00_8000, 0), None, "the ROM is the console's while the chip is idle");
        // A file with the table after the game needs nothing more.
        let mut with = file.clone();
        with.extend([0u8; 0xC00]);
        assert_eq!(Cart::from_bytes(&with).unwrap().missing_program(), None);
    }

    #[test]
    fn a_clock_is_kept_after_the_save_memory() {
        let mut cart = Cart::from_bytes(&game(0x10_0000, b"DAIKAIJYUMONOGATARI2", 0x31, 0x55, 3, 0)).unwrap();
        assert!(cart.playable() && cart.hooked && cart.has_processor());
        cart.time = Some(1_000);
        // Start setting the time, and give the seconds: 30.
        for value in [0x0E, 0x04, 0x0D, 0x0E, 0x00, 0, 3] {
            assert!(cart.chip_write(0x00_2801, value));
        }
        assert!(!cart.chip_write(0x00_2802, 0) && cart.chip_read(0x40_2800, 0).is_none());
        let save = cart.battery_save().unwrap();
        assert_eq!((save.len(), save[0x2000], save[0x2008]), (0x2000 + rtc::SAVED, 0x30, 0xE8));
        // Loaded 95 seconds later, the clock has gone on by as much.
        cart.time = Some(1_095);
        cart.load_battery_save(&save).unwrap();
        cart.time = Some(2_000);
        let later = cart.battery_save().unwrap();
        assert_eq!((later[0x2000], later[0x2001]), (0x05, 0x02), "2 minutes and 5 seconds");
        // A save with the memory alone is taken too, and the clock left.
        cart.load_battery_save(&save[..0x2000]).unwrap();
        assert_eq!(cart.battery_save().unwrap()[0x2000..0x2002], [0x05, 0x02]);
        assert!(cart.load_battery_save(&save[..0x1000]).is_err());
        // The chip counts the console's seconds.
        cart.run_chip(3 * crate::bus::Bus::chip_clock(false) as u64, 0);
        assert_eq!(cart.battery_save().unwrap()[0x2000], 0x08);
    }

    #[test]
    fn an_spc7110_answers_for_its_whole_board() {
        let mut file = game(0x20_0000, b"MOMOTETSU HAPPY", 0x3A, 0xF5, 3, 0);
        file[0x10_0000] = 0x77;
        let mut cart = Cart::from_bytes(&file).unwrap();
        assert!(cart.playable() && cart.hooked && cart.has_processor());
        assert!(cart.spc7110.as_ref().unwrap().rtc.is_none());
        // The ROM is the chip's to give: the program, then the data.
        assert_eq!((cart.place(0xC0, 0), cart.place(0x00, 0x8000)), (None, None));
        assert_eq!((cart.chip_read(0xC0_7FD5, 0), cart.chip_read(0xD0_0000, 0), cart.chip_read(0x7E_0000, 0)), (Some(0x3A), Some(0x77), None));
        // A multiplication, through the console's side: 6 times 7.
        for (register, value) in [(0x4820, 6), (0x4821, 0), (0x4824, 7), (0x4825, 0)] {
            assert!(cart.wants_sync(register) && cart.chip_write(register, value));
        }
        cart.run_chip(31, 0);
        assert_eq!((cart.chip_read(0x00_4828, 0), cart.chip_read(0x00_482F, 0)), (Some(42), Some(0x01)));
        assert_eq!(cart.battery_save().unwrap().len(), 0x2000, "no clock on this board");
        // The board with the clock, which is at $4840.
        file[0x7FD6] = 0xF9;
        let mut cart = Cart::from_bytes(&file).unwrap();
        cart.time = Some(77);
        assert!(cart.chip_write(0x00_4840, 1));
        assert_eq!((cart.chip_read(0x00_4840, 0), cart.chip_read(0x00_4842, 0)), (Some(1), Some(0x80)));
        let save = cart.battery_save().unwrap();
        assert_eq!((save.len(), save[0x2000], save[0x2008]), (0x2000 + rtc::SAVED, 0x80, 77), "a flat battery's clock");
        cart.load_battery_save(&save).unwrap();
        // A state brings the chip and its clock back.
        let mut w = StateWriter::new();
        cart.save_state(&mut w);
        let bytes = w.into_bytes();
        let mut other = Cart::from_bytes(&file).unwrap();
        other.load_state(&mut StateReader::new(&bytes)).unwrap();
        assert!(other.spc7110 == cart.spc7110);
    }

    #[test]
    fn an_st018_asks_for_its_file() {
        let file = game(0x10_0000, b"2DAN MORITA SHOUGI2", 0x30, 0xF5, 3, 0x02);
        let mut cart = Cart::from_bytes(&file).unwrap();
        assert!(cart.playable() && cart.hooked && cart.has_processor());
        assert_eq!(cart.missing_program(), Some("st018.rom"));
        assert!(cart.set_chip_file("st018.rom", &[0; 0x2_0000]).is_err());
        assert_eq!(cart.set_chip_file("cx4.rom", &[0; 0xC00]), Ok(false));
        assert_eq!(cart.set_chip_file("st018.rom", &[0; 0x2_8000]), Ok(true));
        assert_eq!(cart.missing_program(), None);
        // The chip is at $3800 below the ROM, and comes out of reset.
        assert!(cart.wants_sync(0x80_3804) && !cart.wants_sync(0x40_3804));
        assert_eq!((cart.chip_read(0x00_3804, 0xFF), cart.chip_read(0x00_3900, 0xFF)), (Some(0), None));
        cart.run_chip(70_000, 0);
        assert_eq!(cart.chip_read(0x80_3804, 0), Some(0x80));
        // The ROM in every bank's upper half and under it from $40, and
        // the save memory in whole banks.
        assert_eq!((cart.place(0x01, 0x8000), cart.place(0x41, 0x0000), cart.place(0x01, 0x0000)), (Some((false, 0x8000)), Some((false, 0x8000)), None));
        assert_eq!((cart.place(0x70, 0x2001), cart.place(0xF0, 0x8001)), (Some((true, 1)), Some((true, 1))));
        // A file with the chip's after the game needs nothing more.
        let mut with = file.clone();
        with.extend([0u8; 0x2_8000]);
        let with = Cart::from_bytes(&with).unwrap();
        assert_eq!((with.missing_program(), with.rom.len()), (None, 0x10_0000));
    }

    #[test]
    fn which_nec_chip_goes_by_the_games_name() {
        let kind = |title: &[u8], kind, sub| Cart::from_bytes(&game(0x8_0000, title, 0x20, kind, 0, sub)).unwrap().dsp.map(|d| d.kind());
        assert_eq!(kind(b"SUPER MARIO KART", 0x05, 0), Some(Kind::Dsp1b));
        assert_eq!(kind(b"PILOTWINGS", 0x03, 0), Some(Kind::Dsp1));
        assert_eq!(kind(b"DUNGEON MASTER", 0x05, 0), Some(Kind::Dsp2));
        assert_eq!(kind(b"SD\xB6\xDE\xDD\xC0\xDE\xD1GX", 0x05, 0), Some(Kind::Dsp3));
        assert_eq!(kind(b"TOP GEAR 3000", 0x03, 0), Some(Kind::Dsp4));
        assert_eq!(kind(b"F1 ROC II", 0xF6, 0x01), Some(Kind::St010));
        assert_eq!(kind(b"2DAN MORITA SHOUGI", 0xF6, 0x01), Some(Kind::St011));
        assert_eq!(kind(b"SUPER TEST WORLD", 0x02, 0), None);
    }

    #[test]
    fn each_board_puts_the_nec_chip_somewhere_else() {
        let cart = |len, map, kind, ram, sub| Cart::from_bytes(&game(len, b"A GAME", map, kind, ram, sub)).unwrap();
        let (data, status) = (Some(DspPort::Data), Some(DspPort::Status));
        // LoROM with no save memory.
        let lo = cart(0x8_0000, 0x20, 0x03, 0, 0);
        assert_eq!((lo.dsp_port(0x30_8000), lo.dsp_port(0xBF_C000), lo.dsp_port(0x20_8000), lo.dsp_port(0x30_6000)), (data, status, None, None));
        // The ROM is wired to the first 32 banks only.
        assert_eq!((lo.place(0x1F, 0x8000), lo.place(0x20, 0x8000), lo.place(0x40, 0x0000)), (Some((false, 0x7_8000)), None, None));
        // With save memory, by how much ROM there is.
        let small = cart(0x8_0000, 0x20, 0x05, 3, 0);
        assert_eq!((small.dsp_port(0x20_8000), small.dsp_port(0x3F_FFFF), small.dsp_port(0x60_0000)), (data, status, None));
        assert_eq!((small.place(0x70, 0x0123), small.place(0x70, 0x8123)), (Some((true, 0x0123)), Some((true, 0x0123))));
        let large = cart(0x20_0000, 0x20, 0x05, 3, 0);
        assert_eq!((large.dsp_port(0x60_0000), large.dsp_port(0xEF_4000), large.dsp_port(0x20_8000)), (data, status, None));
        assert_eq!((large.place(0x70, 0x0123), large.place(0x3F, 0x8000)), (Some((true, 0x0123)), Some((false, 0x1F_8000))));
        // HiROM.
        let hi = cart(0x10_0000, 0x21, 0x03, 0, 0);
        assert_eq!((hi.dsp_port(0x00_6000), hi.dsp_port(0x9F_7000), hi.dsp_port(0x20_6000)), (data, status, None));
        // Seta's: the registers by the address's last bit, and the
        // chip's memory beside them.
        let seta = cart(0x10_0000, 0x30, 0xF6, 0, 0x01);
        assert_eq!((seta.dsp_port(0x60_0000), seta.dsp_port(0xE7_0001), seta.dsp_port(0x68_1021)), (data, status, Some(DspPort::Ram(0x021))));
        assert_eq!(seta.dsp_port(0x60_4000), None);
    }

    #[test]
    fn a_chips_file_is_taken_by_the_game_it_is_for() {
        let file = vec![0u8; 0x2000];
        let mut kart = Cart::from_bytes(&game(0x8_0000, b"SUPER MARIO KART", 0x20, 0x05, 1, 0)).unwrap();
        assert!(kart.missing_program().unwrap().contains("dsp1b.rom"));
        assert_eq!(kart.set_chip_file("dsp2.rom", &file), Ok(false));
        assert_eq!(kart.set_chip_file("st010.rom", &vec![0; 0xD000]), Ok(false));
        // The other revision's will do, until its own comes.
        assert_eq!(kart.set_chip_file("dsp1.rom", &file), Ok(true));
        assert_eq!(kart.missing_program(), None);
        assert_eq!(kart.set_chip_file("dsp1b.rom", &file), Ok(true));
        assert_eq!(kart.set_chip_file("dsp1.rom", &file), Ok(false));
        assert!(kart.set_chip_file("dsp1b.rom", &file[..0x1000]).is_err());
        // A game with no such chip wants none of them.
        let mut plain = Cart::from_bytes(&game(0x8_0000, b"A GAME", 0x20, 0x02, 1, 0)).unwrap();
        assert_eq!((plain.missing_program(), plain.set_chip_file("dsp1.rom", &file)), (None, Ok(false)));
    }

    #[test]
    fn a_program_after_the_game_is_the_chips() {
        let mut file = game(0x8_0000, b"A GAME", 0x20, 0x03, 0, 0);
        file.extend_from_slice(&[0x12; 0x2000]);
        let cart = Cart::from_bytes(&file).unwrap();
        assert_eq!((cart.rom.len(), cart.missing_program()), (0x8_0000, None));
    }

    #[test]
    fn a_seta_game_saves_the_chips_memory() {
        let mut cart = Cart::from_bytes(&game(0x10_0000, b"F1 ROC II", 0x30, 0xF6, 0, 0x01)).unwrap();
        cart.dsp_write(DspPort::Ram(0x021), 0x5A);
        let save = cart.battery_save().unwrap();
        assert_eq!((save.len(), save[0x021]), (0x1000, 0x5A));
        let mut other = Cart::from_bytes(&game(0x10_0000, b"F1 ROC II", 0x30, 0xF6, 0, 0x01)).unwrap();
        other.load_battery_save(&save).unwrap();
        assert_eq!(other.dsp_read(DspPort::Ram(0x021)), 0x5A);
        assert!(other.load_battery_save(&save[..0x800]).is_err());
    }
}
