//! The console: the processor, and everything it's wired to.

use tessera_core::disc::{self, Disc, SECTOR_BYTES};
use tessera_core::{
    BiosFile, Framebuffer, InputState, MemoryRegion, SettingDef, StateError, StateReader,
    StateWriter, System, SystemInfo,
};
use tessera_cpu::huc6280::{Bus, Cpu, IRQ1, IRQ2, OnChip};

use crate::base::{self, MemoryBase};
use crate::card::Card;
use crate::cd::{self, Cd};
use crate::pads::{self, Kind, Pads};
use crate::psg::Psg;
use crate::state::Io;
use crate::video::{Chip, Video};
use crate::{
    BETTER_ON_SUPERGRAFX, BUTTONS, CD_BIOS, CD_INFO, CD_SETTINGS, GAMES_EXPRESS_SECTOR, INFO,
    SETTINGS, THREE_BUTTONS, is_games_express,
};

/// The game couldn't be started.
#[derive(Debug, PartialEq, Eq)]
pub enum LoadError {
    Empty,
}

impl std::fmt::Display for LoadError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            LoadError::Empty => write!(f, "the file is empty"),
        }
    }
}

impl std::error::Error for LoadError {}

/// The memory games save in, which came with the CD unit. The program opens
/// it first, so that nothing is written there by mistake.
#[derive(Clone)]
struct Saves {
    data: [u8; 0x800],
    open: bool,
}

impl Saves {
    /// Empty, as a System Card leaves it: its name, where it ends and where
    /// the next save goes. Cards that save count on that.
    fn new() -> Saves {
        let mut data = [0; 0x800];
        data[..8].copy_from_slice(b"HUBM\x00\x88\x10\x80");
        Saves { data, open: false }
    }

    fn read(&self, addr: u32) -> u8 {
        match self.data.get(addr as usize & 0x1FFF) {
            Some(v) if self.open => *v,
            _ => 0xFF,
        }
    }

    fn write(&mut self, addr: u32, v: u8) {
        if let Some(to) = self.data.get_mut(addr as usize & 0x1FFF)
            && self.open
        {
            *to = v;
        }
    }
}

/// Everything but the processor.
struct Wires {
    card: Card,
    /// 8 KB, or the SuperGrafx's 32.
    ram: Vec<u8>,
    chip: OnChip,
    video: Video,
    /// A block move is under way.
    block: bool,
    psg: Psg,
    pads: Pads,
    saves: Saves,
    cd: Option<Box<Cd>>,
    /// Plugged in where there's a CD: only its games know it.
    base: Option<MemoryBase>,
}

impl Wires {
    fn new(card: Card, supergrafx: bool) -> Wires {
        Wires {
            card,
            ram: vec![0; if supergrafx { 0x8000 } else { 0x2000 }],
            chip: OnChip::default(),
            video: Video::new(supergrafx),
            block: false,
            psg: Psg::new(),
            pads: Pads::new(Kind::Two),
            saves: Saves::new(),
            cd: None,
            base: None,
        }
    }

    /// The processor looks at the picture chip's interrupt a little before
    /// its cycle ends.
    #[inline]
    fn ask(&mut self) {
        let before = if self.chip.fast { 1 } else { 4 };
        if self.video.asks(self.video.now - before) {
            self.chip.asked |= IRQ1;
        } else {
            self.chip.asked &= !IRQ1;
        }
    }

    fn put_cd(&mut self, disc: Option<Box<dyn Disc>>, super_card: bool) {
        let now = u64::from(self.video.clock());
        self.cd = Some(Box::new(Cd::new(disc, super_card, now)));
        self.psg.beside = cd::CONSOLE;
        self.base.get_or_insert_with(MemoryBase::new);
    }

    fn ask_for_cd(&mut self) {
        if self.cd.as_ref().is_some_and(|cd| cd.asks()) {
            self.chip.asked |= IRQ2;
        } else {
            self.chip.asked &= !IRQ2;
        }
    }

    fn cycle_clocks(&self) -> i32 {
        if self.chip.fast { 3 } else { 12 }
    }

    /// The processor stands still until the picture chip's memory is done
    /// with what it asked for before.
    fn wait(&mut self, chip: Chip, addr: u32, write: bool) {
        while self.video.waits(chip, addr, write, self.chip.fast) {
            self.cycle();
        }
    }

    fn read_register(&mut self, addr: u32) -> u8 {
        match addr >> 10 & 7 {
            0 => match self.video.chip(addr) {
                Some(chip) => {
                    self.wait(chip, addr, false);
                    let v = self.video.read_picture(chip, addr, self.chip.fast);
                    self.ask();
                    v
                }
                None => self.video.read_rules(addr),
            },
            1 => self.video.read_color(addr, self.cycle_clocks(), self.block),
            2 => self.chip.last,
            3 => self.chip.read_timer(),
            4 => {
                // As an American console, which every game takes, with the
                // CD unit: a card looks for that before it saves.
                let base = self.base.as_ref().and_then(|b| b.read());
                self.chip.last = 0x30 | base.unwrap_or(self.pads.read());
                self.chip.last
            }
            5 => self.chip.read_interrupts(addr),
            6 => {
                if addr & 0x3FF == 3 {
                    self.saves.open = false;
                }
                let Some(cd) = &mut self.cd else {
                    return 0xFF;
                };
                let v = cd.read(addr);
                self.ask_for_cd();
                v
            }
            _ => 0xFF,
        }
    }

    fn write_picture(&mut self, chip: Chip, addr: u32, v: u8) {
        self.wait(chip, addr, true);
        self.video.write_picture(chip, addr, v, self.chip.fast);
        self.ask();
    }

    fn write_register(&mut self, addr: u32, v: u8) {
        match addr >> 10 & 7 {
            0 => match self.video.chip(addr) {
                Some(chip) => self.write_picture(chip, addr, v),
                None => self.video.write_rules(addr, v, self.chip.fast),
            },
            1 => {
                self.video
                    .write_color(addr, v, self.cycle_clocks(), self.block);
                self.ask();
            }
            2 => {
                self.chip.last = v;
                self.psg.write(addr, v, self.video.clock());
            }
            3 => self.chip.write_timer(addr, v),
            4 => {
                self.chip.last = v;
                self.pads.write(v, self.video.clock());
                if let Some(base) = &mut self.base {
                    base.write(v);
                }
            }
            5 => self.chip.write_interrupts(addr, v),
            6 => {
                if addr & 0x3FF == 7 {
                    self.saves.open = v & 0x80 != 0;
                }
                if let Some(cd) = &mut self.cd {
                    cd.write(addr, v);
                    self.ask_for_cd();
                }
            }
            _ => {}
        }
    }
}

impl Bus for Wires {
    #[inline]
    fn cycle(&mut self) {
        let clocks = self.chip.cycle();
        self.video.now += clocks as i32;
        if let Some(cd) = &mut self.cd
            && cd.pass(clocks)
        {
            self.ask_for_cd();
        }
        if self.video.now >= self.video.next {
            self.video.run(self.video.now);
        }
        self.ask();
    }

    #[inline]
    fn read(&mut self, addr: u32) -> u8 {
        match addr >> 13 {
            0x20..=0x87 if self.cd.is_some() => {
                self.cd.as_mut().map_or(0xFF, |cd| cd.read_ram(addr))
            }
            0..=0x7F => self.card.read(addr),
            0xF7 => self.saves.read(addr),
            0xF8..=0xFB => self.ram[addr as usize & (self.ram.len() - 1)],
            0xFF => self.read_register(addr),
            _ => 0xFF,
        }
    }

    #[inline]
    fn write(&mut self, addr: u32, v: u8) {
        match addr >> 13 {
            0x20..=0x87 if self.cd.is_some() => {
                if let Some(cd) = &mut self.cd {
                    cd.write_ram(addr, v);
                }
            }
            0..=0x7F => self.card.write(addr, v),
            0xF7 => self.saves.write(addr, v),
            0xF8..=0xFB => {
                let at = addr as usize & (self.ram.len() - 1);
                self.ram[at] = v;
            }
            0xFF => self.write_register(addr, v),
            _ => {}
        }
    }

    fn send(&mut self, addr: u32, v: u8) {
        self.write_picture(self.video.sent_to(), addr, v);
    }

    #[inline]
    fn interrupts(&self) -> u8 {
        self.chip.interrupts()
    }

    fn set_speed(&mut self, fast: bool) {
        self.chip.fast = fast;
    }

    fn block_move(&mut self, on: bool) {
        self.block = on;
    }
}

/// A PC Engine with a card in it.
pub struct PcEngine {
    cpu: Cpu,
    wires: Wires,
    /// The pads the game wants, and the ones the player chose.
    wanted: Kind,
    chosen: Option<Kind>,
    /// Whether the game wants a SuperGrafx, and what the player chose.
    wants_supergrafx: bool,
    supergrafx: Option<bool>,
    /// The CD add-on is there, and the System Cards found for it, by their
    /// place in [`CD_BIOS`], the better first.
    has_cd: bool,
    /// The disc is Games Express's, and starts from their card only.
    games_express: bool,
    system_cards: Vec<(usize, Card)>,
}

/// The Games Express card's place in [`CD_BIOS`].
const EXPRESS: usize = 3;

const STATE: [u8; 4] = *b"PCE ";
const STATE_VERSION: u16 = 2;

impl PcEngine {
    /// `crc32` is the [`card`](crate::card)'s, by which some games are known.
    /// `supergrafx` is [`is_supergrafx`](crate::is_supergrafx)'s.
    pub fn new(file: &[u8], crc32: u32, supergrafx: bool) -> Result<PcEngine, LoadError> {
        let card = Card::new(file).ok_or(LoadError::Empty)?;
        let wanted = if card.is_large() {
            Kind::Six
        } else {
            pads::wanted(crc32)
        };
        let mut console = PcEngine {
            cpu: Cpu::new(),
            wires: Wires::new(card, false),
            wanted,
            chosen: None,
            wants_supergrafx: supergrafx || BETTER_ON_SUPERGRAFX.contains(&crc32),
            supergrafx: None,
            has_cd: false,
            games_express: false,
            system_cards: Vec::new(),
        };
        console.reset();
        Ok(console)
    }

    /// One with the CD add-on, and a disc in it. It starts once it's given a
    /// System Card ([`System::load_bios`]).
    pub fn with_disc(mut disc: Box<dyn Disc>) -> PcEngine {
        let mut sector = [0; SECTOR_BYTES];
        let games_express = disc.read_sector(GAMES_EXPRESS_SECTOR, &mut sector).is_ok()
            && disc::user_data(&sector).is_some_and(is_games_express);
        // Nothing in the slot: the processor reads 0xFF.
        let card = Card::new(&[0xFF; 0x2000]).expect("it isn't empty");
        let mut console = PcEngine {
            cpu: Cpu::new(),
            wires: Wires::new(card, false),
            wanted: Kind::Two,
            chosen: None,
            wants_supergrafx: false,
            supergrafx: None,
            has_cd: true,
            games_express,
            system_cards: Vec::new(),
        };
        console.wires.cd = Some(Box::new(Cd::new(Some(disc), true, 0)));
        console.reset();
        console
    }

    fn is_supergrafx(&self) -> bool {
        self.wires.ram.len() > 0x2000
    }

    /// Switch the console off and on, as one or the other.
    fn power(&mut self, supergrafx: bool) {
        let card = self.system_card().map(|(_, card)| card);
        let mut wires = Wires::new(card.unwrap_or(&self.wires.card).clone(), supergrafx);
        wires.card.reset();
        wires.saves.data = self.wires.saves.data;
        wires.pads.kind = self.chosen.unwrap_or(self.wanted);
        if self.has_cd {
            // Only the newest System Card has memory on it. Games Express's
            // goes in a Duo, which has as much inside.
            let super_card = self
                .system_card()
                .is_none_or(|(i, _)| *i == 0 || *i == EXPRESS);
            wires.put_cd(self.take_disc(), super_card);
            if let (Some(now), Some(was)) = (&mut wires.base, &mut self.wires.base) {
                now.ram = std::mem::take(&mut was.ram);
            }
        }
        self.wires = wires;
        self.cpu = Cpu::new();
        self.cpu.reset(&mut self.wires);
    }

    /// The best card there is for the disc.
    fn system_card(&self) -> Option<&(usize, Card)> {
        let fits = |i: usize| (i == EXPRESS) == self.games_express;
        self.system_cards.iter().find(|(i, _)| fits(*i))
    }

    fn take_disc(&mut self) -> Option<Box<dyn Disc>> {
        self.wires.cd.as_mut().and_then(|cd| cd.take_disc())
    }

    fn region(&self, region: &str) -> Option<&[u8]> {
        match region {
            "ram" => Some(&self.wires.ram),
            "saves" => Some(&self.wires.saves.data),
            "cd" => self.wires.cd.as_ref().map(|cd| &cd.ram[..]),
            _ => None,
        }
    }

    fn region_mut(&mut self, region: &str) -> Option<&mut [u8]> {
        match region {
            "ram" => Some(&mut self.wires.ram),
            "saves" => Some(&mut self.wires.saves.data),
            "cd" => self.wires.cd.as_mut().map(|cd| &mut cd.ram[..]),
            _ => None,
        }
    }
}

impl System for PcEngine {
    fn info(&self) -> SystemInfo {
        // Six buttons for the games that know them, the first two for the
        // rest: a gamepad on the screen shows as many.
        let buttons = match self.wires.pads.kind {
            Kind::Six => INFO.buttons,
            Kind::Two | Kind::Mouse => BUTTONS,
            Kind::ThreeSelect | Kind::ThreeRun => THREE_BUTTONS,
        };
        SystemInfo {
            buttons,
            ..if self.has_cd { CD_INFO } else { INFO }
        }
    }

    fn run_frame(&mut self, input: &InputState) {
        self.run_frame_with(&[Some(*input)]);
    }

    fn run_frame_with(&mut self, inputs: &[Option<InputState>]) {
        let wires = &mut self.wires;
        let height = wires.video.framebuffer.height as f32;
        wires.pads.press(inputs, (256.0, height));
        wires.video.frame = false;
        while !wires.video.frame {
            self.cpu.step(wires);
        }
        wires.psg.run(wires.video.clock());
        if let Some(cd) = &mut wires.cd {
            // Both make a sample at the same clocks.
            let out = wires.psg.out.as_chunks_mut::<2>().0.iter_mut();
            for (o, v) in out.rev().zip(cd.out.drain(..).rev()) {
                *o = [o[0] + v[0], o[1] + v[1]].map(|v| v.clamp(-1.0, 1.0));
            }
        }
    }

    fn light_gun(&self) -> bool {
        self.wires.pads.kind == Kind::Mouse
    }

    fn own_pointer(&self) -> bool {
        self.light_gun()
    }

    fn framebuffer(&self) -> &Framebuffer {
        &self.wires.video.framebuffer
    }

    fn pixel_aspect(&self) -> f32 {
        INFO.pixel_aspect * self.wires.video.pixel_clocks as f32 / 4.0
    }

    fn drain_audio(&mut self, out: &mut Vec<f32>) {
        out.append(&mut self.wires.psg.out);
    }

    fn save_state(&self, w: &mut StateWriter) {
        let wires = &self.wires;
        w.section(STATE, STATE_VERSION);
        w.bool(self.is_supergrafx());
        self.cpu.save_state(w);
        wires.chip.save_state(w);
        w.bytes(&wires.ram);
        w.bool(wires.block);
        w.bytes(&wires.saves.data);
        w.bool(wires.saves.open);
        wires.card.save_state(w);
        wires.video.save_state(w);
        // Writing never fails.
        let _ = wires.psg.clone().fields(&mut Io::Save(w));
        let _ = wires.pads.clone().fields(&mut Io::Save(w));
        if let Some(cd) = &wires.cd {
            w.bool(cd.ram.len() > 0x1_0000);
            let _ = cd.save(&mut Io::Save(w));
            if let Some(base) = &wires.base {
                let _ = base.clone().fields(&mut Io::Save(w));
            }
        }
    }

    fn load_state(&mut self, r: &mut StateReader) -> Result<(), StateError> {
        let version = r.section(STATE)?;
        if !(1..=STATE_VERSION).contains(&version) {
            return Err(StateError::UnsupportedVersion {
                section: STATE,
                version,
            });
        }
        // The console it was saved on, whatever is chosen now.
        let supergrafx = version > 1 && r.bool()?;
        if supergrafx != self.is_supergrafx() {
            self.power(supergrafx);
        }
        self.cpu = Cpu::load_state(r)?;
        let wires = &mut self.wires;
        wires.chip = OnChip::load_state(r)?;
        r.bytes_into(&mut wires.ram)?;
        wires.block = r.bool()?;
        r.bytes_into(&mut wires.saves.data)?;
        wires.saves.open = r.bool()?;
        wires.card.load_state(r)?;
        wires.video.load_state(r)?;
        wires.psg.fields(&mut Io::Load(r))?;
        wires.pads.fields(&mut Io::Load(r))?;
        if self.has_cd {
            let super_card = r.bool()?;
            let disc = self.take_disc();
            self.wires.put_cd(disc, super_card);
            if let Some(cd) = &mut self.wires.cd {
                cd.fields(&mut Io::Load(r))?;
            }
            if let Some(base) = &mut self.wires.base {
                base.fields(&mut Io::Load(r))?;
            }
        }
        self.wires.ask_for_cd();
        Ok(())
    }

    fn reset(&mut self) {
        self.power(self.supergrafx.unwrap_or(self.wants_supergrafx));
    }

    fn battery_save(&self) -> Option<Vec<u8>> {
        // The Memory Base 128's after the console's own, once it has any.
        let base = self.wires.base.as_ref().map_or(&[][..], |b| &b.ram);
        Some([&self.wires.saves.data[..], base].concat())
    }

    fn load_battery_save(&mut self, data: &[u8]) -> Result<(), String> {
        let saves = &mut self.wires.saves.data;
        if let Some(base) = &mut self.wires.base
            && data.len() == saves.len() + base::SIZE
        {
            base.ram = data[saves.len()..].to_vec();
        }
        // Some emulators' files are longer, and blank past the memory's end.
        let Some(data) = data.get(..saves.len()) else {
            return Err(format!(
                "the save is {} bytes, not {}",
                data.len(),
                saves.len()
            ));
        };
        saves.copy_from_slice(data);
        Ok(())
    }

    fn bios_files(&self) -> &'static [BiosFile] {
        if self.has_cd { CD_BIOS } else { &[] }
    }

    fn load_bios(&mut self, file_name: &str, data: &[u8]) -> Result<(), String> {
        let files = self.bios_files();
        let Some(i) = files.iter().position(|f| f.file_name == file_name) else {
            return Err(format!(
                "{file_name} is not a firmware file for this system"
            ));
        };
        let card = Card::new(data).ok_or_else(|| format!("{file_name} is empty"))?;
        let was = self.system_card().map(|(i, _)| *i);
        self.system_cards.retain(|(n, _)| *n != i);
        self.system_cards.push((i, card));
        self.system_cards.sort_by_key(|(i, _)| *i);
        let now = self.system_card().map(|(i, _)| *i);
        if now != was || now == Some(i) {
            self.reset();
        }
        Ok(())
    }

    fn missing_firmware(&self) -> Option<&'static str> {
        let card = if self.games_express {
            "the Games Express card (gexpress.pce)"
        } else {
            "a System Card (syscard3.pce)"
        };
        (self.has_cd && self.system_card().is_none()).then_some(card)
    }

    fn settings(&self) -> &'static [SettingDef] {
        if self.has_cd { CD_SETTINGS } else { SETTINGS }
    }

    fn apply_setting(&mut self, key: &str, value: &str) -> Result<(), String> {
        let unknown = || Err(format!("no {key} {value:?}"));
        if key == "console" {
            self.supergrafx = match value {
                "auto" => None,
                "turbografx" => Some(false),
                "supergrafx" => Some(true),
                _ => return unknown(),
            };
            if self.supergrafx.unwrap_or(self.wants_supergrafx) != self.is_supergrafx() {
                self.reset();
            }
            return Ok(());
        }
        if key != "controllers" {
            return Err(format!("unknown setting {key:?}"));
        }
        self.chosen = match value {
            "auto" => None,
            "two" => Some(Kind::Two),
            "select" => Some(Kind::ThreeSelect),
            "run" => Some(Kind::ThreeRun),
            "six" => Some(Kind::Six),
            "mouse" => Some(Kind::Mouse),
            _ => return unknown(),
        };
        self.wires.pads.kind = self.chosen.unwrap_or(self.wanted);
        Ok(())
    }

    fn memory_regions(&self) -> Vec<MemoryRegion> {
        // Where most games have the memory, and where the saves are by
        // their place on the bus.
        [
            ("ram", "Work RAM", 0x2000),
            ("saves", "Saves", 0x1E_E000),
            ("cd", "CD RAM", 0x0D_0000),
        ]
        .into_iter()
        .filter(|(id, ..)| self.region(id).is_some())
        .map(|(id, name, guest_base)| MemoryRegion {
            id,
            name,
            size: self.region(id).map_or(0, <[u8]>::len),
            guest_base,
            writable: true,
        })
        .collect()
    }

    fn read_memory(&self, region: &str, offset: usize, buf: &mut [u8]) -> bool {
        match self
            .region(region)
            .and_then(|r| r.get(offset..offset + buf.len()))
        {
            Some(bytes) => {
                buf.copy_from_slice(bytes);
                true
            }
            None => false,
        }
    }

    fn write_memory(&mut self, region: &str, offset: usize, data: &[u8]) -> bool {
        match self
            .region_mut(region)
            .and_then(|r| r.get_mut(offset..offset + data.len()))
        {
            Some(bytes) => {
                bytes.copy_from_slice(data);
                true
            }
            None => false,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A card that keeps the picture chip, the sound and the interrupts
    /// busy: it writes a counting byte to its registers in turn.
    fn busy(supergrafx: bool) -> PcEngine {
        #[rustfmt::skip]
        let program = [
            0x78, 0xD4,             // SEI, CSH
            0xA9, 0xFF, 0x53, 0x01, // the registers at 0
            0xA9, 0xF8, 0x53, 0x02, // the memory at 0x2000
            0xA2, 0xFF, 0x9A,       // LDX #FF, TXS
            0xA0, 0x12,             // LDY #12
            // loop: each picture register in turn
            0x98, 0x29, 0x1F,       // TYA, AND #1F
            0x03, 0x05,             // ST0 #5
            0x13, 0xCF,             // ST1 #CF: everything on
            0x8D, 0x00, 0x00,       // STA 0000
            0x8E, 0x02, 0x00,       // STX 0002
            0x8C, 0x03, 0x00,       // STY 0003
            0x8E, 0x04, 0x04,       // STX 0404
            0x8C, 0x00, 0x08,       // STY 0800
            0x8E, 0x04, 0x08,       // STX 0804
            0x8E, 0x06, 0x08,       // STX 0806
            0x8E, 0x02, 0x08,       // STX 0802
            0x9D, 0x00, 0x20,       // STA 2000,X
            0xAD, 0x00, 0x00,       // LDA 0000
            0xAD, 0x00, 0x10,       // LDA 1000
            0xE8, 0xD0, 0xD4,       // INX, BNE loop
            0xC8, 0x80, 0xD1,       // INY, BRA loop
        ];
        let mut card = vec![0xEA; 0x2000];
        card[..program.len()].copy_from_slice(&program);
        card[0x1FFE..].copy_from_slice(&[0x00, 0xE0]);
        PcEngine::new(&card, 0, supergrafx).unwrap()
    }

    fn state(console: &PcEngine) -> Vec<u8> {
        let mut w = StateWriter::new();
        console.save_state(&mut w);
        w.into_bytes()
    }

    fn heard(console: &mut PcEngine) -> Vec<f32> {
        let mut out = Vec::new();
        console.drain_audio(&mut out);
        out
    }

    #[test]
    fn a_state_goes_on_as_the_game_did() {
        // The other starts as the other console, and becomes this one.
        for supergrafx in [false, true] {
            let mut one = busy(supergrafx);
            let mut other = busy(!supergrafx);
            for _ in 0..40 {
                one.run_frame(&InputState::default());
                heard(&mut one);
                let saved = state(&one);
                other.load_state(&mut StateReader::new(&saved)).unwrap();
                let again = state(&other);
                let differs = saved.iter().zip(&again).position(|(a, b)| a != b);
                assert_eq!((again.len(), differs), (saved.len(), None));
            }
            for _ in 0..20 {
                one.run_frame(&InputState::default());
                other.run_frame(&InputState::default());
                assert!(one.framebuffer().pixels == other.framebuffer().pixels);
                assert!(heard(&mut one) == heard(&mut other));
            }
            assert!(state(&one) == state(&other));
        }
    }

    /// Whatever a damaged state says, the console runs on or says no.
    #[test]
    fn a_damaged_state_does_no_harm() {
        for supergrafx in [false, true] {
            let mut console = busy(supergrafx);
            for _ in 0..5 {
                console.run_frame(&InputState::default());
            }
            let good = state(&console);
            // Past the memory, whose bytes can be anything already.
            let mut random = 1u32;
            let mut next = |below: usize| {
                random ^= random << 13;
                random ^= random >> 17;
                random ^= random << 5;
                random as usize % below
            };
            for round in 0..300 {
                let mut bad = good.clone();
                for _ in 0..1 + round % 40 {
                    let at = 7 + next(bad.len() - 7);
                    bad[at] = next(256) as u8;
                }
                // And the few fields that matter most, near the end.
                for _ in 0..round % 8 {
                    let from = bad.len() - 12_000;
                    let at = from + next(12_000);
                    bad[at] = [0, 0x7F, 0x80, 0xFF][next(4)];
                }
                if console.load_state(&mut StateReader::new(&bad)).is_ok() {
                    console.run_frame(&InputState::default());
                    console.run_frame(&InputState::default());
                    heard(&mut console);
                }
            }
            for len in (0..good.len()).step_by(997) {
                assert!(
                    console
                        .load_state(&mut StateReader::new(&good[..len]))
                        .is_err()
                );
            }
        }
    }

    #[test]
    fn saves_are_only_there_when_asked_for() {
        let mut console = busy(false);
        let wires = &mut console.wires;
        const AT: u32 = 0xF7 << 13;
        const CD: u32 = 0xFF << 13 | 0x1800;
        wires.write(AT + 0x10, 7);
        assert_eq!(wires.read(AT), 0xFF);
        wires.write(CD + 7, 0x80);
        wires.write(AT + 0x10, 7);
        assert_eq!(
            [0, 0x10, 0x800].map(|i| wires.read(AT + i)),
            [b'H', 7, 0xFF]
        );
        wires.read(CD + 3);
        assert_eq!(wires.read(AT), 0xFF);
        let saved = console.battery_save().unwrap();
        let mut other = busy(false);
        other.load_battery_save(&saved).unwrap();
        other.reset();
        assert_eq!(other.battery_save().unwrap(), saved);
        assert!(other.load_battery_save(&saved[1..]).is_err());
    }
}
