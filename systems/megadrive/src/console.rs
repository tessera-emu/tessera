//! The console: the 68000, and the bus with everything else on it.

use tessera_core::{BiosFile, Button, CheatFormat, Framebuffer, InputState, MemoryRegion, SettingDef, StateError, StateReader, StateWriter, System, SystemInfo};
use tessera_core::disc::{SECTOR_BYTES, user_data};
use tessera_cpu::m68k;

use crate::sound::LOW_PASS;
use crate::bus::Bus;
use crate::cart::Cart;
use crate::cheats::{self, Cheat};
use crate::header::{Header, plain};
use crate::io::{Device, Port};
use crate::ym2612::Model;
use crate::{AUDIO_RATE_PAL, BIOS, FRAME_RATE_PAL, INFO, MASTER_CLOCK, MASTER_CLOCK_PAL, BIOS_WITH_CD, PATCH_FILE, SEGA_32X_BIOS, SEGA_32X_INFO, SEGA_32X_SETTINGS, SEGA_CD_BIOS_SIZE, SEGA_CD_INFO, SETTINGS};

/// Which console a game is played on.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Region {
    /// By the game's header: the Americas if it names them or names
    /// nothing, then Japan, then Europe.
    #[default]
    Auto,
    /// A Genesis: 60 Hz, sold outside Japan.
    Americas,
    /// A Mega Drive from Japan: 60 Hz.
    Japan,
    /// A Mega Drive from Europe: 50 Hz.
    Europe,
}

impl Region {
    fn of(self, header: Option<&Header>) -> Region {
        match (self, header.map(|h| h.regions)) {
            (Region::Auto, Some(r)) if !r.americas && r.japan => Region::Japan,
            (Region::Auto, Some(r)) if !r.americas && r.europe => Region::Europe,
            (Region::Auto, _) => Region::Americas,
            (region, _) => region,
        }
    }
}

/// A game couldn't be started.
#[derive(Debug, PartialEq, Eq)]
pub enum LoadError {
    /// The file is too short to hold the 68000's first two vectors.
    TooShort,
    /// The file isn't as long as a Sega CD's BIOS.
    NotABios,
}

impl std::fmt::Display for LoadError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            LoadError::TooShort => write!(f, "the file is too short to be a Genesis game"),
            LoadError::NotABios => write!(f, "a Sega CD's BIOS is {} KB, and the file isn't", SEGA_CD_BIOS_SIZE / 1024),
        }
    }
}

impl std::error::Error for LoadError {}

/// What the player has plugged in.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Controllers {
    /// Two six-button pads, or three-button ones for the few games the
    /// later pad confuses.
    #[default]
    Auto,
    SixButton,
    ThreeButton,
    /// Sega's tap in the first port, and a pad in the second.
    Tap,
    /// Electronic Arts' 4 Way Play.
    FourWay,
    Mouse,
    Menacer,
    Justifier,
}

/// Games that go wrong with a six-button pad, by product code: from
/// BlastEm's `rom.db`.
const THREE_BUTTON: &[&str] = &["00001122", "00004016", "MK-1304", "T-103026", "T-113106", "T-119106", "T-48036", "T-49116", "T-49186", "T-83056"];
/// Games that want the mouse in the first port, where the others have it
/// in the second.
const MOUSE_FIRST: &[&str] = &["MK-1552", "T-130016", MY_PAINT];
/// A disc, and the BIOS that starts it wants a pad there.
const MY_PAINT: &str = "T-109015";
/// Games that take half of what the mouse says each time they ask, and
/// lose the odd one: a slow hand wouldn't move *Busytown*'s pointer at all.
const MOUSE_HALVED: &[&str] = &["MK-1552"];

impl Controllers {
    /// What is in each port, for the game with this product code.
    fn ports(self, product: &str) -> [Device; 2] {
        let pad = if THREE_BUTTON.contains(&product) { Device::ThreeButton } else { Device::SixButton };
        match self {
            Controllers::Auto => [pad; 2],
            Controllers::SixButton => [Device::SixButton; 2],
            Controllers::ThreeButton => [Device::ThreeButton; 2],
            Controllers::Tap => [Device::Tap, pad],
            Controllers::FourWay => [Device::FourWay, Device::FourWaySelect],
            Controllers::Mouse if MOUSE_FIRST.contains(&product) && product != MY_PAINT => [Device::Mouse, pad],
            Controllers::Mouse => [pad, Device::Mouse],
            Controllers::Menacer => [pad, Device::Menacer],
            Controllers::Justifier => [pad, Device::Justifier],
        }
    }

    fn points(self) -> bool {
        matches!(self, Controllers::Mouse | Controllers::Menacer | Controllers::Justifier)
    }
}

/// A Genesis or Mega Drive with a cartridge in it.
pub struct Genesis {
    cpu: m68k::Cpu,
    bus: Bus,
    /// The console chosen, and the one that came to.
    choice: Region,
    region: Region,
    header: Option<Header>,
    controllers: Controllers,
    /// The later console's sound: a cleaner chip, and no filter after it.
    later: bool,
    /// The boot ROM, and whether to start with it.
    boot: Option<Vec<u8>>,
    boot_first: bool,
    /// *Sonic & Knuckles* as it came, what is on top of it, and the ROM
    /// it puts over the end of *Sonic the Hedgehog 2*.
    knuckles: Option<Vec<u8>>,
    top: Option<Vec<u8>>,
    patch: Option<Vec<u8>>,
    /// Cheats that keep something in the console's memory.
    ram_cheats: Vec<Cheat>,
    /// The disc a cartridge came with, until there is a drive for it.
    disc: Option<Box<dyn tessera_core::Disc>>,
    comes_with_disc: bool,
    /// Where the mouse's player last pointed, as shares of the picture.
    pointed: Option<(f32, f32)>,
}

impl Genesis {
    /// A console with this cartridge in it, switched on. `file` is the
    /// game as it came, a copier's layout included.
    pub fn new(file: &[u8], choice: Region) -> Result<Genesis, LoadError> {
        let header = Header::parse(file);
        let rom = plain(file);
        if rom.len() < 8 {
            return Err(LoadError::TooShort);
        }
        let region = choice.of(header.as_ref());
        let mut console = Genesis {
            cpu: m68k::Cpu::default(),
            bus: Bus::new(Cart::new(&rom), region == Region::Europe, region != Region::Japan, [Device::Nothing; 2]),
            choice,
            region,
            header,
            controllers: Controllers::Auto,
            later: false,
            boot: None,
            boot_first: false,
            knuckles: Cart::is_knuckles(&rom).then(|| rom.to_vec()),
            top: None,
            patch: None,
            ram_cheats: Vec::new(),
            disc: None,
            comes_with_disc: false,
            pointed: None,
        };
        console.plug(Controllers::Auto);
        console.cpu.reset(&mut console.bus);
        Ok(console)
    }

    /// A console with a Sega CD under it and no cartridge, switched on:
    /// it starts from `bios`, the drive's own, which is of one region as
    /// the console must be. The drive is empty until a disc is put in.
    pub fn sega_cd(bios: &[u8], choice: Region) -> Result<Genesis, LoadError> {
        if bios.len() != SEGA_CD_BIOS_SIZE {
            return Err(LoadError::NotABios);
        }
        let mut bios = bios.to_vec();
        // Some copies have each pair of bytes the other way round.
        if &bios[0x100..0x104] == b"ESAG" {
            bios.as_chunks_mut::<2>().0.iter_mut().for_each(|pair| pair.swap(0, 1));
        }
        let region = choice.of(None);
        let rate = if region == Region::Europe { MASTER_CLOCK_PAL } else { MASTER_CLOCK };
        let mut console = Genesis {
            cpu: m68k::Cpu::default(),
            bus: Bus::new(Cart::sega_cd(&bios, rate as u64), region == Region::Europe, region != Region::Japan, [Device::Nothing; 2]),
            choice,
            region,
            header: None,
            controllers: Controllers::Auto,
            later: false,
            boot: None,
            boot_first: false,
            knuckles: None,
            top: None,
            patch: None,
            ram_cheats: Vec::new(),
            disc: None,
            comes_with_disc: false,
            pointed: None,
        };
        console.plug(Controllers::Auto);
        console.cpu.reset(&mut console.bus);
        Ok(console)
    }

    /// A disc goes into the Sega CD's drive, or the one there comes out,
    /// as if the lid had been opened and shut. The one that was there is
    /// handed back. Without the drive, the disc comes straight back.
    pub fn insert_disc(&mut self, disc: Option<Box<dyn tessera_core::Disc>>) -> Option<Box<dyn tessera_core::Disc>> {
        if !self.bus.wires.memory.cart.is_sega_cd() {
            return disc;
        }
        let mut disc = disc;
        if let Some(disc) = &mut disc {
            let mut sector = [0; SECTOR_BYTES];
            let start = disc.tracks().first().map_or(0, |t| t.start);
            let read = disc.read_sector(start, &mut sector);
            self.header = read.ok().and_then(|()| Header::parse(user_data(&sector)?));
            self.plug(self.controllers);
        }
        self.bus.wires.memory.cart.insert_disc(disc)
    }

    /// This cartridge comes with a disc: once there is a Sega CD's BIOS,
    /// the drive is beside it with the disc in ("Mode 1"). Without one the
    /// console has no drive, which such a game is made to find.
    pub fn with_disc(mut self, disc: Box<dyn tessera_core::Disc>) -> Genesis {
        self.disc = Some(disc);
        self.comes_with_disc = true;
        self
    }

    /// The Sega CD's lid is opened and the disc taken out: the drive says
    /// it is open until a disc goes in, or none does.
    pub fn open_lid(&mut self) -> Option<Box<dyn tessera_core::Disc>> {
        self.bus.wires.memory.cart.open_lid()
    }

    /// The console the game is being played on, once `Auto` is settled.
    pub fn region(&self) -> Region {
        self.region
    }

    /// Change consoles. Most games look only as they start.
    fn set_region(&mut self, choice: Region) {
        self.choice = choice;
        self.region = choice.of(self.header.as_ref());
        let wires = &mut self.bus.wires;
        wires.overseas = self.region != Region::Japan;
        let pal = self.region == Region::Europe;
        if wires.vdp.pal() != pal {
            wires.vdp.set_pal(pal);
            if let Some(s32x) = wires.memory.cart.s32x_mut() {
                s32x.set_pal(pal);
            }
            wires.memory.cart.set_rate(if pal { MASTER_CLOCK_PAL } else { MASTER_CLOCK } as u64);
        }
    }

    /// Plug controllers into the two ports on the front.
    pub fn plug(&mut self, controllers: Controllers) {
        self.controllers = controllers;
        let devices = controllers.ports(self.header.as_ref().map_or("", Header::product));
        for (port, device) in self.bus.wires.ports.iter_mut().zip(devices) {
            // Plugged in afresh, it starts as it would.
            if port.device() != device {
                *port = Port::new(device);
            }
        }
        self.pointed = None;
    }

    /// The 68000's 64 KB, for tests and cheats to read.
    pub fn ram(&self) -> &[u8] {
        &self.bus.wires.memory.ram[..]
    }

    /// Switch on with this cartridge in, everything else as it was set.
    fn power(&mut self, mut cart: Cart) {
        cart.set_boot(self.boot.clone().filter(|_| self.boot_first));
        cart.power();
        self.bus = Bus::new(cart, self.region == Region::Europe, self.region != Region::Japan, [Device::Nothing; 2]);
        self.set_sound(self.later);
        self.plug(self.controllers);
        self.cpu = m68k::Cpu::default();
        self.cpu.reset(&mut self.bus);
    }

    /// The first console's sound, or the later one's.
    fn set_sound(&mut self, later: bool) {
        self.later = later;
        let wires = &mut self.bus.wires;
        wires.sound.run_to(wires.clock);
        wires.sound.fm.set_model(if later { Model::Ym3438 } else { Model::Ym2612 });
        wires.sound.filter = !later;
    }

    /// Put *Sonic & Knuckles* back together with what is on top of it.
    fn lock_on(&mut self) {
        let Some(knuckles) = &self.knuckles else { return };
        let rom = match &self.top {
            Some(top) => Cart::locked_on(knuckles, top, self.patch.as_deref()),
            None => knuckles.clone(),
        };
        let mut cart = Cart::new(&rom);
        cart.take_cd(&mut self.bus.wires.memory.cart);
        self.power(cart);
    }

    /// *My Paint* has the mouse in the first port, once the BIOS, which
    /// runs from its own ROM, has started it.
    fn hand_over_mouse(&mut self) {
        let started = self.cpu.pc & 0xFF_FFFF >= 0x20_0000;
        let wires = &mut self.bus.wires;
        if started && wires.ports[1].device() == Device::Mouse && self.header.as_ref().is_some_and(|h| h.product() == MY_PAINT) {
            wires.ports[0].swap(Device::Mouse);
            wires.ports[1].swap(Device::SixButton);
        }
    }

    /// Hand the ports what the players hold, before a frame.
    fn press(&mut self, inputs: &[Option<InputState>]) {
        let input = |n: usize| inputs.get(n).and_then(Option::as_ref);
        let first = input(0).copied().unwrap_or_default();
        let held = |b: Button| u8::from(first.is_pressed(b));
        let wires = &mut self.bus.wires;
        if let Some(pads) = &mut wires.memory.cart.pads {
            pads[0].press(input(2));
            pads[1].press(input(3));
        }
        // Twice the lines when the picture is interlaced.
        let height = wires.vdp.framebuffer().height;
        let height = if height > 240 { height / 2 } else { height } as f32;
        let one = matches!(wires.ports[0].device(), Device::Tap | Device::FourWay);
        for (n, port) in wires.ports[..2].iter_mut().enumerate() {
            match port.device() {
                Device::Tap | Device::FourWay => {
                    for (i, pad) in port.pads.iter_mut().enumerate() {
                        pad.press(input(i));
                    }
                }
                Device::Mouse => {
                    let at = first.gun.at;
                    if let (Some(before), Some(now)) = (self.pointed, at.or(self.pointed)) {
                        // Dots gone since, counted from the picture's edge
                        // so that none are lost.
                        let dots = |share: f32, size: f32| (share * size) as i32;
                        // The game's pointer may have further to go: a
                        // stick held at the picture's edge goes on, about
                        // as fast as it crosses it, and so does a mouse
                        // that left the picture there.
                        let on = |now: f32, stick: f32| match () {
                            _ if now <= 0.0 && stick < 0.0 || now >= 0.999 && stick > 0.0 => (stick * 4.4) as i32,
                            _ if at.is_none() && now < 0.05 => -4,
                            _ if at.is_none() && now > 0.95 => 4,
                            _ => 0,
                        };
                        let right = dots(now.0, 320.0) - dots(before.0, 320.0) + on(now.0, first.right_stick.0);
                        let down = dots(now.1, height) - dots(before.1, height) + on(now.1, first.right_stick.1);
                        let halved = self.header.as_ref().is_some_and(|h| MOUSE_HALVED.contains(&h.product()));
                        let times = if halved { 2 } else { 1 };
                        // It counts to 255, and what is past that is lost:
                        // most of all what no game was there to ask for.
                        port.gone.0 = (port.gone.0 + right * times).clamp(-255, 255);
                        port.gone.1 = (port.gone.1 - down * times).clamp(-255, 255);
                    }
                    self.pointed = at.or(self.pointed);
                    port.buttons = u8::from(first.gun.trigger) | held(Button::South) | held(Button::East) << 1 | held(Button::West) << 2 | held(Button::Start) << 3;
                }
                Device::Menacer | Device::Justifier => {
                    port.buttons = held(Button::South) | (u8::from(first.gun.trigger) | held(Button::West)) << 1 | held(Button::East) << 2 | held(Button::Start) << 3;
                    let inside = |share: f32| (0.0..1.0).contains(&share);
                    let product = self.header.as_ref().map_or("", Header::product);
                    let off = if product == LOST_GOLD { LOST_GOLD_OFF } else { (0.0, 0.0) };
                    wires.gun_at = first.gun.at.filter(|&(x, y)| inside(x) && inside(y)).map_or(u64::MAX, |(x, y)| {
                        let (x, y) = (x + off.0 / 320.0, y + off.1 / height);
                        let (delay, wide) = match port.device() {
                            Device::Menacer if product.starts_with(LASER_GAMES) => MENACER_LASER,
                            Device::Menacer => MENACER,
                            _ if wires.vdp.holds_counters() => JUSTIFIER,
                            _ if wires.memory.cart.is_sega_cd() => JUSTIFIER_LIVE_CD,
                            _ => JUSTIFIER_LIVE,
                        };
                        wires.vdp.beam_at((y * height) as u64, x * wide) + delay
                    });
                }
                _ => port.pads[0].press(input(if one { 4 } else { n })),
            }
        }
    }

    fn write_ram_cheats(&mut self) {
        let ram = &mut self.bus.wires.memory.ram;
        for cheat in &self.ram_cheats {
            match *cheat {
                Cheat::Word(at, value) => ram[at as usize..at as usize + 2].copy_from_slice(&value.to_be_bytes()),
                Cheat::Byte(at, value) => ram[at as usize] = value,
                Cheat::Rom(..) => {}
            }
        }
    }
}

/// How long after the beam passes each light gun says so, in master clocks,
/// and how much of the picture's width its games take that width to be.
/// Neither is measured: they are what the games take off again. The
/// Menacer pack starts at 78 counts and *Body Count* at 72, eight dots
/// each for nine; *Lethal Enforcers II* starts at 24. The picture's edge
/// is at 12.
const MENACER: (u64, f32) = (68 * 16, 8.0 / 9.0);
/// American Laser Games' discs (*Mad Dog McCree*, *Crime Patrol*, *Who Shot
/// Johnny Rock?*) take off less, and count the width whole.
const LASER_GAMES: &str = "T-111";
const MENACER_LASER: (u64, f32) = (MENACER.0 - 360, 1.0);
/// *Mad Dog II* takes off this many dots and lines more than they do until
/// it is calibrated, by measure of where its shots fell.
const LOST_GOLD: &str = "T-111065";
const LOST_GOLD_OFF: (f32, f32) = (15.0, 18.0);
const JUSTIFIER: (u64, f32) = (12 * 20, 1.0);
/// *Lethal Enforcers*, the first, doesn't have the counters held: it reads
/// them running, after a wait of its own, and leaves the rest to its
/// calibration screen. With this its shots fall around the aim without it.
const JUSTIFIER_LIVE: (u64, f32) = (21 * 20, 1.0);
/// The same game on a Sega CD gets there later by a jump of 12 processor
/// cycles: the BIOS's interrupts go through one in RAM.
const JUSTIFIER_LIVE_CD: (u64, f32) = (JUSTIFIER_LIVE.0 - 12 * 7, 1.0);

/// 2 has the cartridge in it, and what is plugged in; 3 the clocks the Z80
/// is owed.
const STATE_VERSION: u16 = 3;

impl System for Genesis {
    fn info(&self) -> SystemInfo {
        let players = match self.controllers {
            _ if self.bus.wires.memory.cart.pads.is_some() => 4,
            Controllers::Tap => 5,
            Controllers::FourWay => 4,
            Controllers::Menacer | Controllers::Justifier => 1,
            _ => 2,
        };
        let info = SystemInfo { players, ..if self.bus.wires.memory.cart.is_sega_cd() { SEGA_CD_INFO } else if self.bus.wires.memory.cart.has_32x() { SEGA_32X_INFO } else { INFO } };
        if self.bus.wires.vdp.pal() { SystemInfo { frame_rate: FRAME_RATE_PAL, audio_sample_rate: AUDIO_RATE_PAL, ..info } } else { info }
    }

    fn run_frame(&mut self, input: &InputState) {
        self.run_frame_with(&[Some(*input)]);
    }

    fn run_frame_with(&mut self, inputs: &[Option<InputState>]) {
        self.hand_over_mouse();
        self.press(inputs);
        self.write_ram_cheats();
        self.bus.wires.frame = false;
        while !self.bus.wires.frame {
            let level = self.bus.wires.seen;
            if level != 0 {
                self.cpu.interrupt(&mut self.bus, level);
            }
            self.cpu.step(&mut self.bus);
        }
        // A DMA can have held the 68000 since the Z80 was last run, and
        // the sound chips mustn't get ahead of what the Z80 has to write.
        self.bus.run_z80();
        let wires = &mut self.bus.wires;
        wires.sound.run_to(wires.clock);
    }

    fn light_gun(&self) -> bool {
        self.controllers.points()
    }

    fn own_pointer(&self) -> bool {
        self.controllers == Controllers::Mouse
    }

    fn framebuffer(&self) -> &Framebuffer {
        let wires = &self.bus.wires;
        wires.memory.cart.picture().unwrap_or_else(|| wires.vdp.framebuffer())
    }

    fn pixel_aspect(&self) -> f32 {
        // Fewer pixels across the same screen, or twice the lines.
        let frame = self.framebuffer();
        INFO.pixel_aspect * 320.0 / frame.width as f32 * if frame.height > 240 { 2.0 } else { 1.0 }
    }

    fn drain_audio(&mut self, out: &mut Vec<f32>) {
        let wires = &mut self.bus.wires;
        wires.sound.run_to(wires.clock);
        let from = out.len();
        wires.sound.drain(out);
        wires.memory.cart.mix(&mut out[from..], wires.sound.filter.then_some(LOW_PASS), wires.clock);
    }

    fn save_state(&self, w: &mut StateWriter) {
        w.section(*b"MD68", STATE_VERSION);
        self.cpu.save_state(w);
        self.bus.save_state(w);
    }

    fn load_state(&mut self, r: &mut StateReader) -> Result<(), StateError> {
        let version = r.section(*b"MD68")?;
        if version != STATE_VERSION {
            return Err(StateError::UnsupportedVersion { section: *b"MD68", version });
        }
        // The mouse may have changed ports since.
        self.plug(self.controllers);
        self.cpu = m68k::Cpu::load_state(r)?;
        self.bus.load_state(r)
    }

    fn reset(&mut self) {
        // Taken out and put back, not copied: a disc can't be in two.
        let cart = std::mem::replace(&mut self.bus.wires.memory.cart, Cart::new(&[]));
        self.power(cart);
    }

    fn soft_reset(&mut self) {
        self.bus.reset();
        self.cpu.reset(&mut self.bus);
    }

    fn diagnostics(&self) -> Vec<String> {
        let header = self.header.as_ref();
        vec![
            format!("cartridge: {} ({}), {}", header.map_or("", |h| &h.title), header.map_or("", |h| &h.serial), self.bus.wires.memory.cart.describe()),
            format!("console: {:?}, {:?}", self.region, self.bus.wires.ports.map(|p| p.device())),
            format!("68000: {:06X}{}", self.cpu.pc, if self.cpu.halted { " (halted)" } else { "" }),
        ]
        .into_iter()
        .chain(self.bus.wires.memory.cart.drive())
        .collect()
    }

    fn battery_save(&self) -> Option<Vec<u8>> {
        self.bus.wires.memory.cart.battery_save()
    }

    fn load_battery_save(&mut self, data: &[u8]) -> Result<(), String> {
        self.bus.wires.memory.cart.load_battery_save(data)
    }

    fn memory_regions(&self) -> Vec<MemoryRegion> {
        let mut regions = vec![MemoryRegion { id: "wram", name: "Work RAM", size: 0x1_0000, guest_base: 0xFF_0000, writable: true }];
        // The Sega CD's and the 32X's, where their own processors have them.
        let cart = &self.bus.wires.memory.cart;
        for (id, name, guest_base) in [("prg", "Program RAM", 0), ("word", "Word RAM", 0x08_0000), ("sdram", "32X RAM", 0x0600_0000), ("frame", "32X frames", 0x0400_0000)] {
            if let Some(memory) = cart.cd_memory(id) {
                regions.push(MemoryRegion { id, name, size: memory.len(), guest_base, writable: id != "frame" });
            }
        }
        regions
    }

    fn read_memory(&self, region: &str, offset: usize, buf: &mut [u8]) -> bool {
        let memory = if region == "wram" { Some(self.ram()) } else { self.bus.wires.memory.cart.cd_memory(region) };
        match memory.and_then(|m| m.get(offset..offset.checked_add(buf.len())?)) {
            Some(bytes) => {
                buf.copy_from_slice(bytes);
                true
            }
            None => false,
        }
    }

    fn write_memory(&mut self, region: &str, offset: usize, data: &[u8]) -> bool {
        let memory = &mut self.bus.wires.memory;
        let memory = if region == "wram" { Some(&mut memory.ram[..]) } else { memory.cart.cd_memory_mut(region) };
        match memory.and_then(|m| m.get_mut(offset..offset.checked_add(data.len())?)) {
            Some(bytes) => {
                bytes.copy_from_slice(data);
                true
            }
            None => false,
        }
    }

    fn cheat_formats(&self) -> &'static [CheatFormat] {
        &[CheatFormat { name: "Game Genie", example: "RFAA-A6VR" }, CheatFormat { name: "Pro Action Replay", example: "FFFE12:0063" }]
    }

    fn check_cheat(&self, code: &str) -> Result<(), String> {
        cheats::parse(code).map(|_| ())
    }

    fn set_cheats(&mut self, codes: &[String]) -> Result<(), String> {
        let cheats = codes.iter().map(|c| cheats::parse(c)).collect::<Result<Vec<_>, _>>()?;
        let (rom, ram): (Vec<_>, Vec<_>) = cheats.into_iter().partition(|c| matches!(c, Cheat::Rom(..)));
        let words: Vec<_> = rom.iter().filter_map(|c| if let Cheat::Rom(at, value) = *c { Some((at, value)) } else { None }).collect();
        self.bus.wires.memory.cart.set_patches(&words);
        self.ram_cheats = ram;
        Ok(())
    }

    fn settings(&self) -> &'static [SettingDef] {
        if self.bus.wires.memory.cart.has_32x() { SEGA_32X_SETTINGS } else { SETTINGS }
    }

    fn apply_setting(&mut self, key: &str, value: &str) -> Result<(), String> {
        match (key, value) {
            ("region", _) => self.set_region(match value {
                "auto" => Region::Auto,
                "americas" => Region::Americas,
                "japan" => Region::Japan,
                "europe" => Region::Europe,
                _ => return Err(format!("no region {value:?}")),
            }),
            ("controllers", _) => {
                let controllers = match value {
                    "auto" => Controllers::Auto,
                    "six" => Controllers::SixButton,
                    "three" => Controllers::ThreeButton,
                    "tap" => Controllers::Tap,
                    "four_way" => Controllers::FourWay,
                    "mouse" => Controllers::Mouse,
                    "menacer" => Controllers::Menacer,
                    "justifier" => Controllers::Justifier,
                    _ => return Err(format!("no controllers {value:?}")),
                };
                self.plug(controllers);
            }
            ("sound", "first" | "later") => self.set_sound(value == "later"),
            ("sound", _) => return Err(format!("no sound {value:?}")),
            ("boot_rom", "true" | "false") => {
                self.boot_first = value == "true";
                // It counts the next time the power goes on, or now for a
                // game that hasn't begun.
                if self.bus.wires.vdp.clock() == 0 {
                    self.reset();
                }
            }
            ("boot_rom", _) => return Err(format!("boot_rom is true or false, not {value:?}")),
            ("recompiler", "true" | "false") => match self.bus.wires.memory.cart.s32x_mut() {
                Some(s32x) => s32x.use_recompiler(value == "true"),
                None => return Err("only a 32X has a recompiler".into()),
            },
            ("recompiler", _) => return Err(format!("recompiler is true or false, not {value:?}")),
            ("memory_cart", "true" | "false") if self.bus.wires.memory.cart.set_memory_cart(value == "true") => {}
            ("memory_cart", "true" | "false") => return Err("only a Sega CD takes its memory cartridge".into()),
            ("memory_cart", _) => return Err(format!("memory_cart is true or false, not {value:?}")),
            _ => return Err(format!("unknown setting {key:?}")),
        }
        Ok(())
    }

    fn bios_files(&self) -> &'static [BiosFile] {
        if self.bus.wires.memory.cart.has_32x() {
            SEGA_32X_BIOS
        } else if self.comes_with_disc {
            BIOS_WITH_CD
        } else {
            BIOS
        }
    }

    fn load_bios(&mut self, file_name: &str, data: &[u8]) -> Result<(), String> {
        let wanted = self.bios_files().iter().find(|b| b.file_name == file_name).ok_or_else(|| format!("{file_name} is not a firmware file for this system"))?;
        if data.len() != wanted.size {
            return Err(format!("{file_name} is {} bytes, not {}", wanted.size, data.len()));
        }
        if let Some(s32x) = self.bus.wires.memory.cart.s32x_mut() {
            let which = SEGA_32X_BIOS.iter().position(|b| b.file_name == file_name).unwrap_or(0);
            // They're used once all three are there.
            if s32x.set_boot(which, data) {
                self.reset();
            }
        } else if file_name == PATCH_FILE {
            self.patch = Some(data.to_vec());
            if self.top.is_some() {
                self.lock_on();
            }
        } else if wanted.size == SEGA_CD_BIOS_SIZE {
            // The first will do: the drive goes by no region here, where
            // the BIOS doesn't start the disc.
            if let Some(disc) = self.disc.take() {
                let rate = if self.region == Region::Europe { MASTER_CLOCK_PAL } else { MASTER_CLOCK };
                let cart = &mut self.bus.wires.memory.cart;
                cart.attach_cd(data, rate as u64);
                cart.insert_disc(Some(disc));
                self.reset();
            }
        } else {
            self.boot = Some(data.to_vec());
            if self.boot_first {
                self.reset();
            }
        }
        Ok(())
    }

    fn slot(&self) -> Option<&'static str> {
        self.knuckles.is_some().then_some("Locked-on game")
    }

    fn set_slot(&mut self, file: Option<&[u8]>) -> Result<(), String> {
        if self.knuckles.is_none() {
            return Err("this game's cartridge has no slot".into());
        }
        let top = file.map(|f| plain(f).into_owned());
        if top.as_ref().is_some_and(|rom| rom.len() < 0x200 || rom.len() > 0x20_0000) {
            return Err("only a game of up to 2 MB fits on top".into());
        }
        self.top = top;
        self.lock_on();
        Ok(())
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// A cartridge of 1 MB with battery memory, whose program is `code`.
    fn cartridge(code: &[u16]) -> Vec<u8> {
        let mut rom = vec![0; 0x10_0000];
        rom[..8].copy_from_slice(&[0, 0xFF, 0, 0, 0, 0, 2, 0]);
        rom[0x100..0x110].copy_from_slice(b"SEGA GENESIS    ");
        rom[0x180..0x18E].copy_from_slice(b"GM 00000000-00");
        rom[0x1B0..0x1BC].copy_from_slice(b"RA\xF8\x20\x00\x20\x00\x01\x00\x20\x3F\xFF");
        for (i, w) in code.iter().enumerate() {
            rom[0x200 + i * 2..0x202 + i * 2].copy_from_slice(&w.to_be_bytes());
        }
        rom
    }

    fn started(code: &[u16]) -> Genesis {
        Genesis::new(&cartridge(code), Region::Auto).unwrap()
    }

    fn run(console: &mut Genesis, frames: usize) {
        for _ in 0..frames {
            console.run_frame(&InputState::default());
        }
    }

    #[test]
    fn a_cartridge_finds_the_drive_beside_it() {
        // Read the BIOS at $400100 and its interrupt vector, copy a word
        // of the cartridge to the shared memory and back, and stay.
        let code = [0x33F9, 0x0040, 0x0100, 0x00FF, 0x0000, 0x33F9, 0x0040, 0x0072, 0x00FF, 0x0002, 0x33F9, 0x0000, 0x0100, 0x0060, 0x0010, 0x33F9, 0x0060, 0x0010, 0x00FF, 0x0004, 0x60FE];
        let mut bios = vec![0; SEGA_CD_BIOS_SIZE];
        bios[0x100..0x102].copy_from_slice(b"CD");
        let plain = started(&code);
        assert!(plain.bios_files().iter().all(|b| b.size != SEGA_CD_BIOS_SIZE));
        let mut c = started(&code).with_disc(Box::new(crate::cd::Made::new()));
        run(&mut c, 2);
        assert_ne!(c.bus.wires.memory.ram[..2], *b"CD", "no BIOS, no drive");
        assert_eq!(c.info().id, plain.info().id);
        c.load_bios("bios_CD_U.bin", &bios).unwrap();
        for _ in 0..2 {
            run(&mut c, 2);
            assert_eq!(c.bus.wires.memory.ram[..6], *b"CD\xFF\xFFSE");
            assert_eq!(c.info().id, plain.info().id, "still a Genesis game");
            assert!(c.bus.wires.memory.cart.drive().is_some_and(|d| !d.contains("no disc")), "the disc is in");
            assert_eq!(c.battery_save().map(|s| s.len()), plain.battery_save().map(|s| s.len()), "the cartridge's own save");
            c.reset();
        }
    }

    #[test]
    fn a_32x_game_with_a_cheat_in_it_still_finds_its_sum() {
        // Go on from memory; switch the 32X on; stop there.
        let code = [0x41F9, 0x0000, 0x021C, 0x43F9, 0x00FF, 0x0000, 0x303C, 0x003F, 0x32D8, 0x51C8, 0xFFFC, 0x4EF9, 0x00FF, 0x0000, 0x33FC, 0x8003, 0x00A1, 0x5100, 0x60FE];
        let mut rom = cartridge(&code);
        rom[0x3C0..0x3D0].copy_from_slice(b"MARS CHECK MODE ");
        rom[0x18E..0x190].copy_from_slice(&[0xBE, 0xEF]);
        let mut c = Genesis::new(&rom, Region::Auto).unwrap();
        c.set_cheats(&["000800:1234".into()]).unwrap();
        run(&mut c, 15);
        assert!(c.diagnostics().iter().any(|l| l.contains("4D5F, 4F4B, 535F, 4F4B, BEEF")), "{:?}", c.diagnostics());
    }

    #[test]
    fn a_32x_starts_both_its_processors_and_answers() {
        // Go on from memory, since the cartridge moves; switch the 32X on;
        // wait for M_OK, leave a message, and keep the answer.
        let mut code = vec![0x41F9, 0x0000, 0x021C, 0x43F9, 0x00FF, 0x0000, 0x303C, 0x003F, 0x32D8, 0x51C8, 0xFFFC, 0x4EF9, 0x00FF, 0x0000];
        code.extend([0x33FC, 0x8003, 0x00A1, 0x5100, 0x0CB9, 0x4D5F, 0x4F4B, 0x00A1, 0x5120, 0x66F4, 0x33FC, 0x1234, 0x00A1, 0x5128]);
        code.extend([0x3039, 0x00A1, 0x512A, 0x67F8, 0x33C0, 0x00FF, 0x0100, 0x60FE]);
        let mut rom = cartridge(&code);
        rom[0x3C0..0x3D0].copy_from_slice(b"MARS CHECK MODE ");
        for (i, v) in [0x1000u32, 0, 0x200, 0x0600_0000, 0x0600_0100].into_iter().enumerate() {
            rom[0x3D4 + i * 4..0x3D8 + i * 4].copy_from_slice(&v.to_be_bytes());
        }
        // The master adds one to the message, and answers with that and
        // draws it; the slave passes the message on.
        let master = [0xC514u16, 0x2008, 0x89FC, 0x7001, 0xC115, 0xD102, 0x2101, 0xAFFE, 0x0009, 0x0009, 0x2400, 0x0200];
        let slave = [0xC514u16, 0x2008, 0x89FC, 0xC116, 0xAFFE, 0x0009];
        for (at, program) in [(0x1000, &master[..]), (0x1100, &slave[..])] {
            for (i, w) in program.iter().enumerate() {
                rom[at + i * 2..at + i * 2 + 2].copy_from_slice(&w.to_be_bytes());
            }
        }
        let mut c = Genesis::new(&rom, Region::Auto).unwrap();
        assert_eq!(c.info().id, SEGA_32X_INFO.id);
        assert!(c.settings().iter().all(|s| s.key != "boot_rom"));
        run(&mut c, 5);
        assert_eq!(c.bus.wires.memory.ram[0x100..0x102], [0, 0], "not started yet");
        let mut again = Genesis::new(&rom, Region::Auto).unwrap();
        let state = |c: &Genesis| {
            let mut w = tessera_core::StateWriter::new();
            c.save_state(&mut w);
            w.into_bytes()
        };
        again.load_state(&mut tessera_core::StateReader::new(&state(&c))).unwrap();
        for c in [&mut c, &mut again] {
            run(c, 15);
            assert_eq!(c.bus.wires.memory.ram[0x100..0x102], [0x12, 0x35]);
            let mut frames = vec![0; 0x4_0000];
            assert!(c.read_memory("frame", 0, &mut frames));
            assert!([0x200, 0x2_0200].iter().any(|&at| frames[at..at + 2] == [0x12, 0x35]), "drawn");
            assert!(c.diagnostics().iter().any(|l| l.contains("1234, 1235, 1234")), "both answered: {:?}", c.diagnostics());
        }
        assert!(state(&c) == state(&again), "a state goes on as the game would have");
    }

    #[test]
    fn a_mouse_goes_as_far_as_the_player_points_and_on_at_the_edge() {
        let gone = |code: &[u8; 14], moves: &[(Option<(f32, f32)>, f32)]| {
            let mut rom = cartridge(&[0x60FE]);
            rom[0x180..0x18E].copy_from_slice(code);
            let mut console = Genesis::new(&rom, Region::Auto).unwrap();
            console.apply_setting("controllers", "mouse").unwrap();
            assert!(console.own_pointer());
            for &(at, stick) in moves {
                let mut input = InputState::default();
                input.gun.at = at;
                input.right_stick.0 = stick;
                console.run_frame(&input);
            }
            console.bus.wires.ports.iter().find(|p| p.device() == Device::Mouse).unwrap().gone
        };
        let (any, busytown) = (b"GM 00000000-00", b"GM MK-1552 -00");
        let middle = (Some((0.5, 0.5)), 0.0);
        // Right and up, one way and back, in a picture of 192 lines until
        // a game asks for more.
        assert_eq!(gone(any, &[middle, (Some((0.525, 0.25)), 0.0)]), (8, 48));
        assert_eq!(gone(busytown, &[middle, (Some((0.525, 0.25)), 0.0)]), (16, 96));
        assert_eq!(gone(any, &[middle, (Some((0.525, 0.25)), 0.0), middle]), (0, 0));
        // A stick held at the edge, let go; a mouse that left there, and
        // one that left from the middle.
        let edge = |stick| (Some((0.0, 0.5)), stick);
        assert_eq!(gone(any, &[edge(0.0), edge(-1.0), edge(0.0)]), (-4, 0));
        assert_eq!(gone(any, &[edge(0.0), (None, 0.0), (None, 0.0)]), (-8, 0));
        assert_eq!(gone(any, &[middle, (None, 0.0)]), (0, 0));
    }

    /// A branch to itself.
    const STAY: u16 = 0x60FE;

    /// A BIOS that stops the second processor, gives it a program that
    /// sends 0x77 back, lets it go, and waits for the answer. It puts that
    /// in the first byte of the console's memory and the version register
    /// in the second.
    pub(crate) fn bios() -> Vec<u8> {
        let mut rom = vec![0; crate::SEGA_CD_BIOS_SIZE];
        rom[..8].copy_from_slice(&[0, 0xFF, 0, 0, 0, 0, 2, 0]);
        let code: &[u16] = &[
            0x13FC, 0x0002, 0x00A1, 0x2001, // MOVE.B #2,$A12001
            0x23FC, 0x0000, 0x1000, 0x0002, 0x0000, // MOVE.L #$1000,$020000
            0x23FC, 0x0000, 0x0400, 0x0002, 0x0004, // MOVE.L #$400,$020004
            0x23FC, 0x13FC, 0x0077, 0x0002, 0x0400, // MOVE.B #$77,$FF800F
            0x23FC, 0x00FF, 0x800F, 0x0002, 0x0404,
            0x33FC, STAY, 0x0002, 0x0408,
            0x13FC, 0x0001, 0x00A1, 0x2001, // MOVE.B #1,$A12001
            0x1039, 0x00A1, 0x200F, // MOVE.B $A1200F,D0
            0x67F8, // BEQ back
            0x13C0, 0x00FF, 0x0000, // MOVE.B D0,$FF0000
            0x13F9, 0x00A1, 0x0001, 0x00FF, 0x0001, // MOVE.B $A10001,$FF0001
            STAY,
        ];
        for (i, w) in code.iter().enumerate() {
            rom[0x200 + i * 2..0x202 + i * 2].copy_from_slice(&w.to_be_bytes());
        }
        rom
    }

    #[test]
    fn a_sega_cd_runs_two_processors_and_a_state_keeps_both() {
        let mut console = Genesis::sega_cd(&bios(), Region::Americas).unwrap();
        assert_eq!(console.info().id, "segacd");
        run(&mut console, 2);
        // The answer came, and the expansion port's bit says something is in it.
        assert_eq!((console.ram()[0], console.ram()[1] & 0x20), (0x77, 0));
        assert!(console.diagnostics().iter().any(|line| line.starts_with("second 68000: 000408")), "{:?}", console.diagnostics());
        // The same BIOS with its bytes in pairs the other way round.
        let mut swapped = bios();
        swapped[0x100..0x104].copy_from_slice(b"ESAG");
        swapped[0x200..0x300].as_chunks_mut::<2>().0.iter_mut().for_each(|pair| pair.swap(0, 1));
        swapped[..8].copy_from_slice(&[0xFF, 0, 0, 0, 0, 0, 0, 2]);
        let mut other = Genesis::sega_cd(&swapped, Region::Japan).unwrap();
        run(&mut other, 2);
        assert_eq!(other.ram()[0], 0x77);
        // A state taken part way goes on to the same place.
        let mut first = Genesis::sega_cd(&bios(), Region::Europe).unwrap();
        run(&mut first, 1);
        let kept = state(&first);
        let mut second = Genesis::sega_cd(&bios(), Region::Europe).unwrap();
        second.load_state(&mut StateReader::new(&kept)).unwrap();
        run(&mut first, 3);
        run(&mut second, 3);
        assert!(state(&first) == state(&second));
        assert!(Genesis::sega_cd(&[0; 0x800], Region::Auto).is_err());
        // With no drive, the bit is set.
        let mut plain = started(&[0x13F9, 0x00A1, 0x0001, 0x00FF, 0x0001, STAY]);
        run(&mut plain, 1);
        assert_eq!(plain.ram()[1] & 0x20, 0x20);
    }

    fn state(console: &Genesis) -> Vec<u8> {
        let mut w = StateWriter::new();
        console.save_state(&mut w);
        w.into_bytes()
    }

    #[test]
    fn the_sound_comes_at_the_rate_it_says() {
        for region in [Region::Americas, Region::Europe] {
            let mut console = Genesis::new(&cartridge(&[STAY]), region).unwrap();
            let mut sound = Vec::new();
            // The first frame after power-on is a short one.
            run(&mut console, 1);
            console.drain_audio(&mut sound);
            sound.clear();
            run(&mut console, 100);
            console.drain_audio(&mut sound);
            let info = console.info();
            let rate = sound.len() as f64 / 2.0 / 100.0 * info.frame_rate;
            assert!((rate / f64::from(info.audio_sample_rate) - 1.0).abs() < 0.001, "{region:?}: {rate}");
        }
    }

    #[test]
    fn a_game_saves_and_the_save_outlasts_the_power() {
        // MOVE.B #$12,$200001
        let mut console = started(&[0x13FC, 0x0012, 0x0020, 0x0001, STAY]);
        run(&mut console, 1);
        let save = console.battery_save().unwrap();
        assert_eq!((save.len(), save[1]), (0x4000, 0x12));
        let mut other = started(&[STAY]);
        other.load_battery_save(&save).unwrap();
        other.reset();
        assert_eq!(other.battery_save(), Some(save));
    }

    #[test]
    fn a_dma_at_the_end_of_a_frame_doesnt_merge_the_z80s_writes() {
        // LD IX,$4000; LD (IX),$27; LD (IX+1),$05: timer A on. Then for
        // ever: LD A,($8000), which holds the 68000 as well; LD (IX),$27;
        // LD (IX),$2A; LD (IX+1),$80. Were the last two to arrive
        // together, the $80 would go to $27 and stop the timer.
        let z80 = [
            0xDD, 0x21, 0x00, 0x40, 0xDD, 0x36, 0, 0x27, 0xDD, 0x36, 1, 0x05, 0x3A, 0x00, 0x80, 0xDD, 0x36, 0, 0x27, 0xDD, 0x36, 0, 0x2A, 0xDD, 0x36, 1, 0x80, 0x18, 0xEF,
        ];
        // Take the Z80's bus, with its reset let go.
        let mut code = vec![0x33FC, 0x0100, 0x00A1, 0x1100, 0x33FC, 0x0100, 0x00A1, 0x1200];
        for (at, byte) in z80.into_iter().enumerate() {
            code.extend([0x13FC, byte, 0x00A0, at as u16]);
        }
        code.extend([0x33FC, 0x0000, 0x00A1, 0x1200, 0x33FC, 0x0100, 0x00A1, 0x1200, 0x33FC, 0x0000, 0x00A1, 0x1100]);
        // The picture and DMA on, $1000 words from the start of the ROM,
        // over and over.
        let again = code.len();
        for register in [0x8154, 0x8F02, 0x9300, 0x9410, 0x9500, 0x9600, 0x9700, 0x4000, 0x0080] {
            code.extend([0x33FC, register, 0x00C0, 0x0004]);
        }
        code.push(0x6000);
        code.push(((again as i32 - code.len() as i32) * 2) as u16);
        let mut console = started(&code);
        run(&mut console, 120);
        assert!(console.bus.wires.sound.fm.timer_a_runs());
    }

    #[test]
    fn the_z80_lets_go_in_the_middle_of_an_instruction() {
        // The Z80: INC (IX+1), 23 clocks, for ever.
        let mut code = vec![0x33FC, 0x0100, 0x00A1, 0x1100, 0x33FC, 0x0100, 0x00A1, 0x1200];
        for (at, byte) in [0xDD, 0x34, 0x01, 0x18, 0xFB].into_iter().enumerate() {
            code.extend([0x13FC, byte, 0x00A0, at as u16]);
        }
        code.extend([0x33FC, 0x0000, 0x00A1, 0x1200, 0x33FC, 0x0100, 0x00A1, 0x1200]);
        // Over and over: count at $FF0004, let the Z80 go, ask for its bus,
        // look at once, and count at $FF0000 if it still has it.
        code.extend([0x52B9, 0x00FF, 0x0004, 0x33FC, 0x0000, 0x00A1, 0x1100, 0x4E71, 0x33FC, 0x0100, 0x00A1, 0x1100]);
        code.extend([0x0839, 0x0000, 0x00A1, 0x1100, 0x67DE, 0x52B9, 0x00FF, 0x0000, 0x60D6]);
        let mut console = started(&code);
        run(&mut console, 20);
        let count = |at: usize| u32::from_be_bytes(console.ram()[at..at + 4].try_into().unwrap());
        assert!(count(4) > 10_000, "{}", count(4));
        assert_eq!(count(0), 0);
    }

    #[test]
    fn a_state_goes_on_as_it_would_have() {
        // Count in memory for ever: ADDQ.L #1,$FF0000; BRA back.
        let mut console = started(&[0x52B9, 0x00FF, 0x0000, 0x60F8]);
        console.apply_setting("controllers", "tap").unwrap();
        run(&mut console, 3);
        let saved = state(&console);
        run(&mut console, 5);
        let after = state(&console);
        let mut other = started(&[0x52B9, 0x00FF, 0x0000, 0x60F8]);
        other.apply_setting("controllers", "tap").unwrap();
        other.load_state(&mut StateReader::new(&saved)).unwrap();
        run(&mut other, 5);
        assert!(state(&other) == after);
        // One from before the cartridge was in it is refused.
        let mut old = StateWriter::new();
        old.section(*b"MD68", 1);
        assert!(matches!(other.load_state(&mut StateReader::new(&old.into_bytes())), Err(StateError::UnsupportedVersion { .. })));
    }

    #[test]
    fn a_state_keeps_an_interrupt_on_its_way() {
        // The vertical interrupt on, and a count of every length of
        // instruction; the interrupt counts too. A frame ends as the
        // interrupt comes up.
        let mut rom = cartridge(&[0x33FC, 0x8164, 0x00C0, 0x0004, 0x46FC, 0x2000, 0x52B9, 0x00FF, 0x0000, 0x4E71, 0x60F6, 0x52B9, 0x00FF, 0x0004, 0x4E73]);
        rom[0x78..0x7C].copy_from_slice(&0x216u32.to_be_bytes());
        let start = || Genesis::new(&rom, Region::Auto).unwrap();
        let mut console = start();
        for _ in 0..50 {
            let mut other = start();
            other.load_state(&mut StateReader::new(&state(&console))).unwrap();
            run(&mut console, 1);
            run(&mut other, 1);
            assert!(state(&other) == state(&console));
        }
        assert!(console.ram()[7] > 40);
    }

    #[test]
    fn a_setting_changes_the_console() {
        // MOVE.B $A10001,$FF0000, for ever.
        let mut console = started(&[0x13F9, 0x00A1, 0x0001, 0x00FF, 0x0000, 0x60F4]);
        let mut version = |region: &str| {
            console.apply_setting("region", region).unwrap();
            run(&mut console, 2);
            (console.ram()[0], console.info().frame_rate < 55.0)
        };
        assert_eq!(version("auto"), (0xA0, false));
        assert_eq!(version("japan"), (0x20, false));
        assert_eq!(version("europe"), (0xE0, true));
        for def in SETTINGS {
            let tessera_core::SettingKind::Choice(choices) = def.kind else { continue };
            for (value, _) in choices {
                console.apply_setting(def.key, value).unwrap();
                run(&mut console, 1);
            }
            assert!(console.apply_setting(def.key, "nonsense").is_err());
        }
        console.apply_setting("controllers", "tap").unwrap();
        assert_eq!((console.info().players, console.light_gun()), (5, false));
        console.apply_setting("controllers", "menacer").unwrap();
        assert_eq!((console.info().players, console.light_gun()), (1, true));
    }

    #[test]
    fn cheats_change_the_rom_and_hold_memory() {
        // MOVE.W $000300,$FF0002, for ever.
        let mut console = started(&[0x33F9, 0x0000, 0x0300, 0x00FF, 0x0002, 0x60F4]);
        console.set_cheats(&["000300:BEEF".into(), "FF0010:1234".into(), "FF0013:56".into()]).unwrap();
        run(&mut console, 2);
        assert_eq!((console.ram()[2..4].to_vec(), console.ram()[0x10..0x14].to_vec()), (vec![0xBE, 0xEF], vec![0x12, 0x34, 0, 0x56]));
        console.set_cheats(&[]).unwrap();
        run(&mut console, 1);
        assert_eq!(console.ram()[2..4], [0, 0]);
        assert!(console.set_cheats(&["nonsense".into()]).is_err());
    }

    #[test]
    fn the_boot_rom_runs_first_when_its_wanted() {
        // In the boot ROM: a stack, a start at $10, MOVE.W #$55AA,$FF0000,
        // then stay.
        let mut boot = vec![0; crate::BOOT_ROM_SIZE];
        boot[..8].copy_from_slice(&[0, 0xFF, 0, 0, 0, 0, 0, 0x10]);
        for (i, w) in [0x33FCu16, 0x55AA, 0x00FF, 0x0000, STAY].iter().enumerate() {
            boot[0x10 + i * 2..0x12 + i * 2].copy_from_slice(&w.to_be_bytes());
        }
        let mut console = started(&[STAY]);
        console.load_bios("bios_MD.bin", &boot).unwrap();
        run(&mut console, 1);
        assert_eq!(console.ram()[0], 0);
        console.apply_setting("boot_rom", "true").unwrap();
        console.reset();
        run(&mut console, 1);
        assert_eq!(console.ram()[..2], [0x55, 0xAA]);
        assert!(console.load_bios("bios_MD.bin", &boot[1..]).is_err());
    }

    #[test]
    fn a_light_gun_latches_the_beam() {
        // The picture on, 40 cells across, the counters held when latched;
        // the second port's TH an input that interrupts and its TR low, for
        // the first Justifier; then read the counters into memory for ever.
        let look = |mode: u16, gun: &str, x: f32, y: f32| {
            let mut console = started(&[
                0x33FC, mode, 0x00C0, 0x0004, 0x33FC, 0x8144, 0x00C0, 0x0004, 0x33FC, 0x8C81, 0x00C0, 0x0004, // the video chip
                0x13FC, 0x00A0, 0x00A1, 0x000B, // MOVE.B #$A0,$A1000B
                0x33F9, 0x00C0, 0x0008, 0x00FF, 0x0000, 0x60F4,
            ]);
            let mut input = InputState::default();
            console.apply_setting("controllers", gun).unwrap();
            input.gun.at = Some((x, y));
            for _ in 0..4 {
                console.run_frame(&input);
            }
            console.press(&[Some(input)]);
            (console.ram()[0], console.ram()[1], console.bus.wires.gun_at)
        };
        let seen = |gun: &str, x: f32, y: f32| {
            let (line, across, _) = look(0x8006, gun, x, y);
            (line, across)
        };
        // The counter goes by two dots, from 12 at the picture's edge, and
        // the Justifier is 15 late.
        assert_eq!(seen("justifier", 0.1, 0.5), (112, 12 + 15 + 16));
        assert_eq!(seen("justifier", 0.8, 0.25), (56, 12 + 15 + 128));
        assert_eq!(seen("menacer", 0.1, 0.5), (112, 12 + 68 + 14));
        // A game that reads the counters running gets it later still.
        let (held, live) = (look(0x8006, "justifier", 0.1, 0.5).2, look(0x8004, "justifier", 0.1, 0.5).2);
        assert_eq!(live - held, 9 * 20);
    }

    #[test]
    fn a_light_gun_latches_the_beam_while_a_dma_holds_the_processor() {
        // The same, with 4 KB sent to the video chip over and over, which
        // takes most of a frame each time.
        let mut console = started(&[
            0x33FC, 0x8006, 0x00C0, 0x0004, 0x33FC, 0x8154, 0x00C0, 0x0004, 0x33FC, 0x8C81, 0x00C0, 0x0004, 0x33FC, 0x8F02, 0x00C0, 0x0004, // the video chip
            0x13FC, 0x00A0, 0x00A1, 0x000B, // MOVE.B #$A0,$A1000B
            0x23FC, 0x9300, 0x9408, 0x00C0, 0x0004, 0x23FC, 0x9500, 0x9600, 0x00C0, 0x0004, 0x33FC, 0x9700, 0x00C0, 0x0004, // how much, and from where
            0x23FC, 0x4000, 0x0080, 0x00C0, 0x0004, // and go
            0x33F9, 0x00C0, 0x0008, 0x00FF, 0x0000, 0x60CE,
        ]);
        console.apply_setting("controllers", "menacer").unwrap();
        let mut input = InputState::default();
        input.gun.at = Some((0.1, 0.5));
        for _ in 0..8 {
            console.run_frame(&input);
        }
        assert_eq!(console.ram()[0], 112);
        assert_eq!(console.ram()[1], 12 + 68 + 14);
    }

    #[test]
    fn a_game_goes_on_top_of_sonic_and_knuckles() {
        let mut knuckles = cartridge(&[STAY]);
        knuckles.resize(0x20_0000, 0);
        knuckles[0x180..0x18E].copy_from_slice(b"GM MK-1563 -00");
        knuckles[0x1B0..0x1BC].fill(b' ');
        let mut console = Genesis::new(&knuckles, Region::Auto).unwrap();
        assert!(console.slot().is_some() && console.battery_save().is_none());
        let mut top = cartridge(&[0x1234]);
        console.set_slot(Some(&top)).unwrap();
        assert_eq!(console.bus.wires.memory.cart.word(0x20_0200), 0x1234);
        // The other game's memory comes with it.
        assert!(console.battery_save().is_some());
        // *Sonic 2* has more ROM put over its end.
        top[0x183..0x18B].copy_from_slice(b"00001051");
        console.load_bios(PATCH_FILE, &[0x77; crate::cart::PATCH_SIZE]).unwrap();
        console.set_slot(Some(&top)).unwrap();
        assert_eq!(console.bus.wires.memory.cart.word(0x30_0000), 0x7777);
        console.set_slot(None).unwrap();
        assert!(console.battery_save().is_none());
        assert!(started(&[STAY]).set_slot(None).is_err());
    }

    #[test]
    fn a_j_cart_has_the_third_and_fourth_players() {
        let mut rom = cartridge(&[STAY]);
        rom[0x180..0x18E].copy_from_slice(b"GM T-120096-00");
        let mut console = Genesis::new(&rom, Region::Auto).unwrap();
        assert_eq!(console.info().players, 4);
        let held = |b: Button| Some(InputState::from_bits(1 << b as u32));
        console.run_frame_with(&[None, None, held(Button::Up), held(Button::South)]);
        let cart = &mut console.bus.wires.memory.cart;
        assert_eq!(cart.word(0x38_FFFE), 0x2F7E);
        cart.write_word(0x38_FFFE, 0);
        assert_eq!(cart.word(0x38_FFFE), 0x3332);
    }
}
