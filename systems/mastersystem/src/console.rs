//! The console: the Z80's bus, the ports, and what a frontend asks for.

use std::fmt;

use tessera_chips::opll::{Kind, Opll};
use tessera_chips::sn76489::{Maker, Psg};
use tessera_core::{
    BiosFile, Button, CheatFormat, Framebuffer, InputState, MemoryRegion, SettingDef, StateError,
    StateReader, StateWriter, System, SystemInfo,
};
use tessera_cpu::z80;

use crate::cart::Cart;
use crate::cheats::{self, Cheat};
use crate::ext::Ext;
use crate::games::{self, Device, Trait};
use crate::header::{Header, without_copier};
use crate::vdp::Vdp;
use crate::{
    AUDIO_RATE_PAL, BIOS, CLOCKS_PER_LINE, FRAME_RATE_PAL, GAME_GEAR_INFO, GAME_GEAR_SETTINGS,
    INFO, Model, PIXEL_ASPECT_PAL, SETTINGS,
};

/// Clocks in a step of the sound chip, and in a sample.
const PSG_STEP: u32 = 16;
const SAMPLE: u32 = 72;
/// What a full voice of the FM chip is beside one of the other's, whose
/// waves go from nothing to 8,191: about as loud.
const FM_LEVEL: i32 = 2;
/// The console's output lets through 20 Hz and up, about.
const HIGH_PASS: f32 = 0.0025;

#[derive(Debug, PartialEq, Eq)]
pub enum LoadError {
    Empty,
    TooLarge(usize),
}

impl fmt::Display for LoadError {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        match self {
            LoadError::Empty => write!(f, "the file is empty"),
            LoadError::TooLarge(size) => write!(
                f,
                "{} KB is more than any cartridge for this console has",
                size / 1024
            ),
        }
    }
}

impl std::error::Error for LoadError {}

/// Where the console was sold.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Region {
    Americas,
    Japan,
    Europe,
}

/// The first controller port's plug.
#[derive(Default)]
struct Plug {
    /// Where the player points, in dots of the picture, and where they last
    /// did.
    at: Option<(u32, u32)>,
    /// How far the trackball rolled, and what it's telling.
    rolled: (i32, i32),
    telling: [u8; 2],
    /// Which half of a number the paddle gives next, or of the two the
    /// trackball does; and the lines since the trackball was asked.
    next: u8,
    asked: u8,
}

pub(crate) struct Wires {
    cart: Cart,
    /// The console's own ROM, if the player has it, and which 16 KB of it
    /// are in each third of the addresses.
    boot: Vec<u8>,
    boot_banks: [u8; 3],
    /// The console's 8 KB.
    ram: [u8; 0x2000],
    vdp: Vdp,
    psg: Psg,
    fm: Option<Opll>,
    /// Which of the two chips are heard: bit 0 the FM, and both with bit 1.
    fm_heard: u8,
    /// A Game Gear's own ports are there.
    small: bool,
    game_gear: bool,
    japan: bool,
    /// The two controller ports, a bit 0 while its button is down; and a
    /// Game Gear's Start button.
    pads: [u8; 2],
    start: bool,
    device: Device,
    plug: Plug,
    /// The ports' own lines, as port $3F sets them, and what of the console
    /// is on, as port $3E does.
    lines: u8,
    enabled: u8,
    /// A Game Gear's socket for the cable, and which voices are left and
    /// right.
    pub(crate) ext: Ext,
    stereo: u8,
    /// The 3-D glasses: whether only one eye's pictures are shown.
    glasses: bool,
    /// Clocks since the power came on.
    pub(crate) time: u64,
    to_line: u32,
    to_step: u32,
    to_sample: u32,
    /// What both chips hold now, left and right; the sample being added
    /// up, and the filter's memory.
    now: [i32; 2],
    sum: [i32; 2],
    level: [f32; 2],
    out: Vec<f32>,
    pub(crate) frame: bool,
}

impl Wires {
    /// How far into its line the beam is.
    fn beam(&self) -> u32 {
        CLOCKS_PER_LINE - self.to_line
    }

    /// Time goes by for the chips.
    #[inline]
    fn run(&mut self, mut clocks: u32) {
        self.time += u64::from(clocks);
        while clocks > 0 {
            let until = clocks
                .min(self.to_line)
                .min(self.to_step)
                .min(self.to_sample);
            clocks -= until;
            self.to_line -= until;
            self.to_step -= until;
            self.to_sample -= until;
            for (sum, now) in self.sum.iter_mut().zip(self.now) {
                *sum += now * until as i32;
            }
            if self.to_line == 0 {
                self.to_line = CLOCKS_PER_LINE;
                self.frame |= self.vdp.next_line();
                self.look();
            }
            if self.to_step == 0 {
                self.to_step = PSG_STEP;
                self.psg.step();
                self.mix();
            }
            if self.to_sample == 0 {
                self.to_sample = SAMPLE;
                if let Some(fm) = &mut self.fm {
                    fm.sample();
                }
                self.sample();
                self.mix();
            }
        }
    }

    fn mix(&mut self) {
        let voices = self.psg.voices();
        let heard = self.fm.is_none() || matches!(self.fm_heard & 3, 0 | 3);
        self.now = [4, 0].map(|side| {
            (0..4)
                .filter(|voice| heard && self.stereo >> (side + voice) & 1 != 0)
                .map(|voice| voices[voice])
                .sum()
        });
        if let Some(fm) = &self.fm
            && self.fm_heard & 1 != 0
        {
            let fm = fm.output() * FM_LEVEL;
            self.now.iter_mut().for_each(|now| *now += fm);
        }
    }

    fn sample(&mut self) {
        for (sum, level) in self.sum.iter_mut().zip(&mut self.level) {
            let sample = std::mem::take(sum) as f32 / SAMPLE as f32 / 32768.0;
            *level += (sample - *level) * HIGH_PASS;
            self.out.push((sample - *level).clamp(-1.0, 1.0));
        }
    }

    /// The light gun sees a spot some lines high go by, and the trackball
    /// starts over when it hasn't been asked for a while.
    fn look(&mut self) {
        if self.device == Device::LightPhaser
            && let Some((x, y)) = self.plug.at
            && (self.vdp.line() as u32).abs_diff(y) <= GUN_LINES
        {
            self.vdp.hold_dot(x + GUN_LATE);
        }
        self.plug.asked = self.plug.asked.saturating_add(1);
        if self.device == Device::SportsPad && self.plug.asked == SPORTS_WAIT {
            self.plug.next = 3;
        }
    }

    /// Whether the light gun sees the beam now.
    fn seen(&self) -> bool {
        let Some((x, y)) = self.plug.at else {
            return false;
        };
        let dot = (self.beam() * 3 / 2).wrapping_sub(24 + x);
        self.device == Device::LightPhaser
            && (self.vdp.line() as u32).abs_diff(y) <= GUN_LINES
            && dot < GUN_DOTS
    }

    // ----- memory ----------------------------------------------------------

    /// What's below $C000 isn't the cartridge alone: the console has its
    /// own ROM, which is on, or has the cartridge off.
    fn booting(&self) -> bool {
        !self.boot.is_empty() && self.enabled & if self.game_gear { 8 } else { 0x48 } != 8
    }

    /// What's there then: a Game Gear's first kilobyte is its own ROM, and
    /// a Master System has whatever is switched on, both at once or
    /// nothing if it comes to that.
    #[cold]
    fn read_boot(&mut self, addr: u16) -> u8 {
        if self.game_gear {
            return match self.boot.get(usize::from(addr)) {
                Some(&value) => value,
                None => self.cart.read(addr),
            };
        }
        let bank = if addr < 0x400 {
            0
        } else {
            self.boot_banks[usize::from(addr >> 14)]
        };
        let at = usize::from(bank) * 0x4000 + usize::from(addr & 0x3FFF);
        let value = if self.enabled & 8 == 0 {
            self.boot[at % self.boot.len()]
        } else {
            0xFF
        };
        if self.enabled & 0x40 == 0 {
            value & self.cart.read(addr)
        } else {
            value
        }
    }

    fn read_memory(&mut self, addr: u16) -> u8 {
        if addr < 0xC000 {
            if self.booting() {
                return self.read_boot(addr);
            }
            self.cart.read(addr)
        } else {
            self.ram[usize::from(addr) & 0x1FFF]
        }
    }

    // ----- ports -----------------------------------------------------------

    /// What a line of the first or second port that this console drives
    /// reads as. A Japanese one's TH lines don't: they read as the other
    /// of what was asked, which is how games tell.
    fn driven(&self, direction: u8, level: u8) -> Option<bool> {
        (self.lines & direction == 0).then_some((self.lines & level != 0) != self.japan)
    }

    /// A Japanese console with no FM chip, which to a game is a Mark III.
    fn mark_iii(&self) -> bool {
        self.japan && self.fm.is_none()
    }

    fn read_first(&mut self) -> u8 {
        let mut value = self.pads[0];
        match self.device {
            Device::Paddle => {
                // It gives the halves of where it is in turn, by itself,
                // and says which on the second button's line.
                self.plug.next ^= 1;
                let at = self.plug.telling[0];
                value = value & 0xD0
                    | if self.plug.next == 1 {
                        at >> 4 | 0x20
                    } else {
                        at & 0xF
                    };
            }
            Device::SportsPad if self.mark_iii() => {
                // It tells everything in turn, by itself, and which half of
                // a number it is on the first button's line.
                let [x, y] = self.plug.telling;
                value = value & 0xC0
                    | match self.time / SPORTS_TURN % 5 {
                        0 => x >> 4,
                        1 => 0x10 | x & 0xF,
                        2 => y >> 4,
                        3 => 0x10 | y & 0xF,
                        _ => 0x3C | value >> 4 & 3,
                    };
            }
            Device::SportsPad => {
                let number = self.plug.telling[usize::from(self.plug.next >> 1 & 1)];
                let half = if self.plug.next & 1 == 0 {
                    number >> 4
                } else {
                    number & 0xF
                };
                value = value & 0xF0 | half;
            }
            Device::Pad | Device::LightPhaser => {}
        }
        if self.lines & 1 == 0 && !self.japan {
            value = value & !0x20 | (self.lines & 0x10) << 1;
        }
        value
    }

    fn read_second(&self) -> u8 {
        let first = self.driven(0x02, 0x20).unwrap_or(!self.seen());
        let second = self.driven(0x08, 0x80).unwrap_or(true);
        let mut value = self.pads[1] & 0x3F | u8::from(first) << 6 | u8::from(second) << 7;
        if self.lines & 4 == 0 && !self.japan {
            value = value & !8 | (self.lines & 0x40) >> 3;
        }
        value
    }

    fn write_lines(&mut self, value: u8) {
        let was = std::mem::replace(&mut self.lines, value);
        // The beam's place is held when a TH line this drives moves.
        let level = |lines: u8| [0x02, 0x08].map(|d| lines & d != 0 || lines & (d << 4) != 0);
        let moved = level(was)[0] != level(value)[0];
        if level(was) != level(value) {
            self.vdp.hold_across(self.beam());
        }
        if self.device == Device::SportsPad && moved {
            self.plug.next = (self.plug.next + 1) & 3;
            self.plug.asked = 0;
            if self.plug.next == 0 {
                let rolled = std::mem::take(&mut self.plug.rolled);
                self.plug.telling = [rolled.0, rolled.1].map(|n| n.clamp(-128, 127) as u8);
            }
        }
    }

    fn read_small(&mut self, port: u8) -> u8 {
        match port {
            0 => u8::from(!self.start) << 7 | u8::from(!self.japan) << 6,
            1..=5 => self.ext.read(port),
            _ => 0xFF,
        }
    }
}

/// How many lines either side of where it's aimed the light gun sees, how
/// long for, and how late: the picture's games take that off again.
const GUN_LINES: u32 = 4;
const GUN_DOTS: u32 = 64;
const GUN_LATE: u32 = 32;
/// Lines the trackball waits before it starts over.
const SPORTS_WAIT: u8 = 8;
/// Clocks a Japanese one gives each of its five numbers: MAME's guess, a
/// 20,000th of a second.
const SPORTS_TURN: u64 = 179;

impl z80::Bus for Wires {
    fn fetch(&mut self, addr: u16, _refresh: u16) -> u8 {
        self.run(4);
        self.read_memory(addr)
    }

    fn read(&mut self, addr: u16) -> u8 {
        self.run(3);
        self.read_memory(addr)
    }

    fn write(&mut self, addr: u16, value: u8) {
        self.run(3);
        if self.booting() && !self.game_gear {
            if addr >= 0xFFFD && self.enabled & 8 == 0 {
                self.boot_banks[usize::from(addr - 0xFFFD)] = value;
            }
            if self.enabled & 0x40 == 0 {
                self.cart.write(addr, value);
            }
        } else {
            self.cart.write(addr, value);
        }
        if addr >= 0xC000 {
            self.ram[usize::from(addr) & 0x1FFF] = value;
            if self.glasses && (0xFFF8..=0xFFFB).contains(&addr) {
                self.vdp.shown = value & 1 != 0;
            }
        }
    }

    // The two top address lines choose the chip and the bottom one which
    // of its ports.
    fn input(&mut self, port: u16) -> u8 {
        self.run(4);
        let port = port as u8;
        match (port & 0xC0, port & 1) {
            (0x00, _) if self.small => self.read_small(port),
            (0x40, 0) => self.vdp.line_port(),
            (0x40, _) => self.vdp.across_port(),
            (0x80, 0) => self.vdp.read_data(),
            (0x80, _) => {
                let beam = self.beam();
                self.vdp.read_status(beam)
            }
            (0xC0, _) if port == 0xF2 && self.fm.is_some() => self.fm_heard,
            (0xC0, _) if self.small && !matches!(port, 0xC0 | 0xC1 | 0xDC | 0xDD) => 0xFF,
            // The controllers' chip is off.
            (0xC0, _) if self.enabled & 4 != 0 && !self.small => 0xFF,
            (0xC0, 0) => self.read_first(),
            (0xC0, _) => self.read_second(),
            _ => 0xFF,
        }
    }

    fn output(&mut self, port: u16, value: u8) {
        self.run(4);
        let port = port as u8;
        match (port & 0xC0, port & 1) {
            (0x00, _) if self.small && port < 7 => {
                if port == 6 {
                    self.stereo = value;
                    self.mix();
                } else {
                    self.ext.write(port, value, self.time);
                }
            }
            (0x00, 0) => self.enabled = value,
            (0x00, _) => self.write_lines(value),
            (0x40, _) => {
                self.psg.write(value);
                self.mix();
            }
            (0x80, 0) => {
                let beam = self.beam();
                self.vdp.write_data(value, beam);
            }
            (0x80, _) => {
                let beam = self.beam();
                self.vdp.write_control(value, beam);
            }
            _ => match (&mut self.fm, port) {
                (Some(fm), 0xF0) => fm.select(value),
                (Some(fm), 0xF1) => fm.write(value),
                (Some(_), 0xF2) => {
                    self.fm_heard = value & 3;
                    self.mix();
                }
                _ => {}
            },
        }
    }

    fn idle(&mut self, t: u32) {
        self.run(t);
    }

    fn acknowledge(&mut self, _refresh: u16) -> u8 {
        self.run(6);
        0xFF
    }
}

/// A Master System or a Game Gear with a cartridge in it.
pub struct Console {
    cpu: z80::Cpu,
    pub(crate) wires: Wires,
    /// The consoles' own ROMs the player has, by [`BIOS`]'s order.
    /// They're used only if the player asks.
    boots: [Vec<u8>; 4],
    boot_first: bool,
    game_gear: bool,
    crc32: u32,
    header: Option<Header>,
    /// The settings: `None` for what the game says.
    region: Option<Region>,
    device: Option<Device>,
    fm: Option<bool>,
    one_eye: bool,
    model: Option<Model>,
    /// The Pause button is down, which counts as it goes down.
    pause: bool,
    /// Where the trackball's player last pointed, as shares of the picture.
    pointed: Option<(f32, f32)>,
    ram_cheats: Vec<(u16, u8)>,
}

/// Version 1 had no boot ROM and no cable.
const STATE_VERSION: u16 = 2;

impl Console {
    /// A console with this game in it, switched on. `crc32` is that of the
    /// game without a copier's header, which the few that need something
    /// of their own are known by.
    pub fn new(file: &[u8], crc32: u32, game_gear: bool) -> Result<Console, LoadError> {
        let rom = without_copier(file);
        if rom.is_empty() {
            return Err(LoadError::Empty);
        }
        if rom.len() > 0x40_0000 {
            return Err(LoadError::TooLarge(rom.len()));
        }
        let header = Header::parse(rom);
        let mut console = Console {
            cpu: started(),
            wires: wires(Cart::new(rom, crc32)),
            boots: Default::default(),
            boot_first: false,
            game_gear,
            crc32,
            header,
            region: None,
            device: None,
            fm: None,
            one_eye: true,
            model: None,
            pause: false,
            pointed: None,
            ram_cheats: Vec::new(),
        };
        console.power();
        Ok(console)
    }

    /// The game's file as the checksum should have it.
    pub fn game(file: &[u8]) -> &[u8] {
        without_copier(file)
    }

    fn found_region(&self) -> Region {
        self.region.unwrap_or_else(|| {
            if games::is(self.crc32, Trait::Fifty) {
                Region::Europe
            } else if games::is(self.crc32, Trait::Japanese) {
                Region::Japan
            } else {
                match self.header {
                    Some(header) if !header.japanese() => Region::Americas,
                    // An overseas console wouldn't start it.
                    None if self.game_gear => Region::Americas,
                    _ => Region::Japan,
                }
            }
        })
    }

    /// Switch on again.
    fn power(&mut self) {
        let cart = std::mem::replace(&mut self.wires.cart, Cart::new(&[], 0));
        let ext = Ext::new(self.wires.ext.linked);
        self.wires = wires(cart);
        self.cpu = started();
        self.pause = false;
        self.pointed = None;
        let region = self.found_region();
        // The Americas' and Europe's are the same: either will do.
        let boots = match region {
            _ if self.game_gear => [3, 3],
            Region::Americas => [0, 1],
            Region::Europe => [1, 0],
            Region::Japan => [2, 2],
        };
        let boot = boots
            .into_iter()
            .find(|&i| self.boot_first && !self.boots[i].is_empty());
        let wires = &mut self.wires;
        wires.ext = ext;
        wires.game_gear = self.game_gear;
        wires.cart.power();
        wires.small = self.game_gear && !games::is(self.crc32, Trait::AsMasterSystem);
        let pal = region == Region::Europe && !self.game_gear;
        wires.vdp = Vdp::new(Model::Later, wires.small, pal);
        // The Mark III's memory comes up full of this, which a few games
        // sold for it alone go wrong without.
        if region == Region::Japan && !self.game_gear {
            wires.ram.fill(0xF0);
        }
        if let Some(boot) = boot {
            wires.boot = self.boots[boot].clone();
            // Its own ROM, the memory and the controllers.
            wires.enabled = 0xE3;
            self.cpu = z80::Cpu::new();
        } else {
            // What the console's own ROM leaves: which slot it started.
            wires.ram[0] = wires.enabled;
        }
        self.fit();
    }

    /// Make the console what the settings say, without switching it off.
    fn fit(&mut self) {
        let region = self.found_region();
        let device = match self.device {
            _ if self.game_gear => Device::Pad,
            Some(device) => device,
            None => games::device(self.crc32),
        };
        let wires = &mut self.wires;
        wires.japan = region == Region::Japan;
        wires
            .vdp
            .set_pal(region == Region::Europe && !self.game_gear);
        wires.vdp.set_model(
            self.model
                .unwrap_or(if games::is(self.crc32, Trait::FirstChip) {
                    Model::First
                } else {
                    Model::Later
                }),
        );
        wires.glasses = self.one_eye && games::is(self.crc32, Trait::Glasses);
        if !wires.glasses {
            wires.vdp.shown = true;
        }
        if wires.device != device {
            wires.device = device;
            wires.plug = Plug::default();
        }
        // No Game Gear game expects the FM chip, whichever console it's on.
        let japans = wires.japan && !self.header.is_some_and(|h| h.console >= 5);
        let fm = !self.game_gear && self.fm.unwrap_or(japans);
        if fm != wires.fm.is_some() {
            wires.fm = fm.then(|| Opll::new(Kind::Ym2413));
            wires.fm_heard = 0;
            wires.mix();
        }
    }

    /// Hand the ports what the players hold, before a frame.
    fn press(&mut self, inputs: &[Option<InputState>]) {
        const PAD: [Button; 6] = [
            Button::Up,
            Button::Down,
            Button::Left,
            Button::Right,
            Button::South,
            Button::East,
        ];
        let input = |player: usize| inputs.get(player).copied().flatten().unwrap_or_default();
        let bits = |player: usize| {
            let input = input(player);
            PAD.iter()
                .enumerate()
                .map(|(i, b)| u16::from(input.is_pressed(*b)) << i)
                .sum::<u16>()
        };
        let first = input(0);
        let mut held = bits(0) | bits(1) << 6;
        let wires = &mut self.wires;
        let height = wires.vdp.height() as f32;
        match wires.device {
            Device::Pad => {}
            Device::LightPhaser => {
                let inside = |share: f32| (0.0..1.0).contains(&share);
                let at = first.gun.at.filter(|&(x, y)| inside(x) && inside(y));
                wires.plug.at = at.map(|(x, y)| ((x * 256.0) as u32, (y * height) as u32));
                // The trigger is the first button's line. The player's pad
                // is in the second port, for the games that use both, and
                // answers on the first too: Laser Ghost goes by which one
                // it hears from and then listens to that one alone.
                held |= (held & 0x3F) << 6 | u16::from(first.gun.trigger) << 4;
            }
            Device::Paddle => {
                if let Some((x, _)) = first.gun.at {
                    wires.plug.telling[0] = (x.clamp(0.0, 1.0) * 255.0) as u8;
                }
                held |= u16::from(first.gun.trigger) << 4;
            }
            Device::SportsPad => {
                let dots = |share: f32, size: f32| (share * size) as i32;
                let now = first.gun.at.or(self.pointed);
                if let (Some(before), Some(now)) = (self.pointed, now) {
                    let rolled = &mut wires.plug.rolled;
                    rolled.0 += dots(before.0, 256.0) - dots(now.0, 256.0);
                    rolled.1 += dots(before.1, height) - dots(now.1, height);
                    if wires.mark_iii() {
                        // It says where it's got to, the other way round.
                        let rolled = std::mem::take(&mut wires.plug.rolled);
                        let [x, y] = &mut wires.plug.telling;
                        *x = x.wrapping_sub(rolled.0 as u8);
                        *y = y.wrapping_sub(rolled.1 as u8);
                    }
                }
                self.pointed = now;
                held |= u16::from(first.gun.trigger) << 4;
            }
        }
        wires.pads = (!held).to_le_bytes();

        let start = first.is_pressed(Button::Start);
        wires.start = start;
        if start && !self.pause && !wires.small {
            self.cpu.nmi(wires);
        }
        self.pause = start;
    }

    /// What the player holds, and the cheats, before a frame's worth of
    /// [`Console::step`]s.
    pub(crate) fn begin(&mut self, inputs: &[Option<InputState>]) {
        self.press(inputs);
        for &(at, value) in &self.ram_cheats {
            self.wires.ram[usize::from(at)] = value;
        }
    }

    /// An instruction, or an interrupt.
    #[inline]
    pub(crate) fn step(&mut self) {
        if !(self.wires.vdp.interrupts() && self.cpu.interrupt(&mut self.wires)) {
            self.cpu.step(&mut self.wires);
        }
        if self.wires.small && self.wires.ext.interrupt(self.wires.time) {
            self.cpu.nmi(&mut self.wires);
        }
    }

    fn region(&self, id: &str) -> Option<&[u8]> {
        match id {
            "wram" => Some(&self.wires.ram),
            "cartram" => Some(&self.wires.cart.ram),
            "vram" => Some(self.wires.vdp.vram()),
            _ => None,
        }
    }
}

/// The processor as the console's own ROM leaves it.
fn started() -> z80::Cpu {
    z80::Cpu {
        sp: 0xDFF0,
        ..z80::Cpu::new()
    }
}

/// The boot ROMs a Game Gear or a Master System can use.
pub fn bios_files(game_gear: bool) -> &'static [BiosFile] {
    let (theirs, small) = BIOS.split_at(3);
    if game_gear { small } else { theirs }
}

/// A console with nothing decided: [`Console::power`] does.
fn wires(cart: Cart) -> Wires {
    Wires {
        cart,
        boot: Vec::new(),
        boot_banks: [0, 1, 2],
        ram: [0; 0x2000],
        vdp: Vdp::new(Model::Later, false, false),
        psg: Psg::new(Maker::Sega),
        fm: None,
        fm_heard: 0,
        small: false,
        game_gear: false,
        japan: false,
        pads: [0xFF; 2],
        start: false,
        device: Device::Pad,
        plug: Plug::default(),
        lines: 0xFF,
        // The cartridge, the memory and the controllers.
        enabled: 0xAB,
        ext: Ext::new(false),
        stereo: 0xFF,
        glasses: false,
        time: 0,
        to_line: CLOCKS_PER_LINE,
        to_step: PSG_STEP,
        to_sample: SAMPLE,
        now: [0; 2],
        sum: [0; 2],
        level: [0.0; 2],
        out: Vec::with_capacity(4096),
        frame: false,
    }
}

impl System for Console {
    fn info(&self) -> SystemInfo {
        if self.game_gear {
            // A Master System's picture is squeezed onto its screen.
            return if self.wires.small {
                GAME_GEAR_INFO
            } else {
                SystemInfo {
                    pixel_aspect: INFO.pixel_aspect,
                    ..GAME_GEAR_INFO
                }
            };
        }
        let players = if self.wires.device == Device::LightPhaser {
            1
        } else {
            2
        };
        let info = SystemInfo { players, ..INFO };
        if self.wires.vdp.pal() {
            SystemInfo {
                frame_rate: FRAME_RATE_PAL,
                audio_sample_rate: AUDIO_RATE_PAL,
                pixel_aspect: PIXEL_ASPECT_PAL,
                ..info
            }
        } else {
            info
        }
    }

    fn run_frame(&mut self, input: &InputState) {
        self.run_frame_with(&[Some(*input)]);
    }

    fn run_frame_with(&mut self, inputs: &[Option<InputState>]) {
        self.begin(inputs);
        self.wires.frame = false;
        while !self.wires.frame {
            self.step();
        }
    }

    fn light_gun(&self) -> bool {
        self.wires.device != Device::Pad
    }

    fn framebuffer(&self) -> &Framebuffer {
        self.wires.vdp.framebuffer()
    }

    fn drain_audio(&mut self, out: &mut Vec<f32>) {
        out.append(&mut self.wires.out);
    }

    fn save_state(&self, w: &mut StateWriter) {
        let wires = &self.wires;
        w.section(*b"SMS ", STATE_VERSION);
        self.cpu.save_state(w);
        w.bool(self.pause);
        w.bytes(&wires.ram);
        w.u32(wires.to_line);
        w.u32(wires.to_step);
        w.u32(wires.to_sample);
        for side in 0..2 {
            w.u32(wires.sum[side] as u32);
            w.u32(wires.level[side].to_bits());
        }
        w.u8(wires.lines);
        w.u8(wires.enabled);
        wires.ext.save_state(w);
        w.bytes(&wires.boot_banks);
        w.u64(wires.time);
        w.u8(wires.stereo);
        w.bytes(&wires.plug.telling);
        w.u32(wires.plug.rolled.0 as u32);
        w.u32(wires.plug.rolled.1 as u32);
        w.u8(wires.plug.next);
        w.u8(wires.plug.asked);
        wires.cart.save_state(w);
        wires.vdp.save_state(w);
        wires.psg.save_state(w);
        w.u8(wires.fm_heard);
        w.bool(wires.fm.is_some());
        if let Some(fm) = &wires.fm {
            fm.save_state(w);
        }
    }

    fn load_state(&mut self, r: &mut StateReader) -> Result<(), StateError> {
        let version = r.section(*b"SMS ")?;
        if !(1..=STATE_VERSION).contains(&version) {
            return Err(StateError::UnsupportedVersion {
                section: *b"SMS ",
                version,
            });
        }
        self.cpu = z80::Cpu::load_state(r)?;
        self.pause = r.bool()?;
        let wires = &mut self.wires;
        r.bytes_into(&mut wires.ram)?;
        wires.to_line = r.u32()?.clamp(1, CLOCKS_PER_LINE);
        wires.to_step = r.u32()?.clamp(1, PSG_STEP);
        wires.to_sample = r.u32()?.clamp(1, SAMPLE);
        for side in 0..2 {
            wires.sum[side] = r.u32()? as i32;
            wires.level[side] = f32::from_bits(r.u32()?);
        }
        wires.lines = r.u8()?;
        wires.enabled = r.u8()?;
        wires.ext.load_state(r, version)?;
        if version > 1 {
            r.bytes_into(&mut wires.boot_banks)?;
            wires.time = r.u64()?;
        }
        wires.stereo = r.u8()?;
        r.bytes_into(&mut wires.plug.telling)?;
        wires.plug.rolled = (r.u32()? as i32, r.u32()? as i32);
        wires.plug.next = r.u8()? & 3;
        wires.plug.asked = r.u8()?;
        wires.out.clear();
        wires.cart.load_state(r)?;
        wires.vdp.load_state(r)?;
        wires.psg.load_state(r)?;
        wires.fm_heard = r.u8()? & 3;
        // The FM chip is there or not as it was, whatever the setting says
        // now: the game looked as it started.
        wires.fm = r.bool()?.then(|| Opll::new(Kind::Ym2413));
        if let Some(fm) = &mut wires.fm {
            fm.load_state(r)?;
        }
        wires.mix();
        Ok(())
    }

    fn reset(&mut self) {
        self.power();
    }

    fn diagnostics(&self) -> Vec<String> {
        let cart = &self.wires.cart;
        vec![
            format!(
                "cartridge: {} KB, {:?}",
                cart.rom().len() / 1024,
                cart.board
            ),
            format!(
                "Z80: {:04X}{}",
                self.cpu.pc,
                if self.cpu.halted && !self.cpu.iff1 {
                    " (halted for good)"
                } else {
                    ""
                }
            ),
        ]
    }

    fn battery_save(&self) -> Option<Vec<u8>> {
        self.wires.cart.battery_save()
    }

    fn load_battery_save(&mut self, data: &[u8]) -> Result<(), String> {
        self.wires.cart.load_battery_save(data)
    }

    fn memory_regions(&self) -> Vec<MemoryRegion> {
        let region = |id, name, size, guest_base| MemoryRegion {
            id,
            name,
            size,
            guest_base,
            writable: true,
        };
        let mut regions = vec![
            region("wram", "Work RAM", 0x2000, 0xC000),
            region("vram", "Video RAM", 0x4000, 0x1_0000),
        ];
        if self.wires.cart.ram_used {
            regions.push(region("cartram", "Cartridge RAM", 0x4000, 0x8000));
        }
        regions
    }

    fn read_memory(&self, region: &str, offset: usize, buf: &mut [u8]) -> bool {
        let bytes = self
            .region(region)
            .and_then(|r| r.get(offset..offset.checked_add(buf.len())?));
        bytes.map(|bytes| buf.copy_from_slice(bytes)).is_some()
    }

    fn write_memory(&mut self, region: &str, offset: usize, data: &[u8]) -> bool {
        let bytes = match region {
            "wram" => &mut self.wires.ram[..],
            "cartram" => &mut self.wires.cart.ram[..],
            "vram" => self.wires.vdp.vram_mut(),
            _ => return false,
        };
        let place = offset
            .checked_add(data.len())
            .and_then(|end| bytes.get_mut(offset..end));
        place.map(|place| place.copy_from_slice(data)).is_some()
    }

    fn cheat_formats(&self) -> &'static [CheatFormat] {
        &[
            CheatFormat {
                name: "Game Genie",
                example: "XXX-XXX-XXX",
            },
            CheatFormat {
                name: "Pro Action Replay",
                example: "00XX-XXXX",
            },
        ]
    }

    fn check_cheat(&self, code: &str) -> Result<(), String> {
        cheats::parse(code).map(|_| ())
    }

    fn set_cheats(&mut self, codes: &[String]) -> Result<(), String> {
        let cheats = codes
            .iter()
            .map(|c| cheats::parse(c))
            .collect::<Result<Vec<_>, _>>()?;
        self.wires.cart.patches.clear();
        self.ram_cheats.clear();
        for cheat in cheats {
            match cheat {
                Cheat::Rom(at, new, old) => self.wires.cart.patches.push((at, new, old)),
                Cheat::Ram(at, value) => self.ram_cheats.push((at, value)),
            }
        }
        Ok(())
    }

    fn bios_files(&self) -> &'static [BiosFile] {
        bios_files(self.game_gear)
    }

    fn load_bios(&mut self, file_name: &str, data: &[u8]) -> Result<(), String> {
        let Some(which) = BIOS.iter().position(|b| b.file_name == file_name) else {
            return Err(format!(
                "{file_name} is not a firmware file for this system"
            ));
        };
        let right = if which == 3 {
            data.len() == 0x400
        } else {
            (0x2000..=0x4_0000).contains(&data.len()) && data.len().is_power_of_two()
        };
        if !right {
            return Err(format!("{file_name} isn't a boot ROM's size"));
        }
        self.boots[which] = data.to_vec();
        if self.boot_first {
            self.power();
        }
        Ok(())
    }

    fn settings(&self) -> &'static [SettingDef] {
        if self.game_gear {
            GAME_GEAR_SETTINGS
        } else {
            SETTINGS
        }
    }

    fn apply_setting(&mut self, key: &str, value: &str) -> Result<(), String> {
        let unknown = || format!("no {key} {value:?}");
        match key {
            "region" => {
                self.region = match value {
                    "auto" => None,
                    "americas" => Some(Region::Americas),
                    "japan" => Some(Region::Japan),
                    "europe" if !self.game_gear => Some(Region::Europe),
                    _ => return Err(unknown()),
                }
            }
            "boot_rom" => {
                self.boot_first = match value {
                    "true" => true,
                    "false" => false,
                    _ => return Err(unknown()),
                }
            }
            _ if self.game_gear => return Err(format!("unknown setting {key:?}")),
            "controllers" => {
                self.device = match value {
                    "auto" => None,
                    "pad" => Some(Device::Pad),
                    "phaser" => Some(Device::LightPhaser),
                    "paddle" => Some(Device::Paddle),
                    "sports" => Some(Device::SportsPad),
                    _ => return Err(unknown()),
                }
            }
            "fm" => {
                self.fm = match value {
                    "auto" => None,
                    "on" => Some(true),
                    "off" => Some(false),
                    _ => return Err(unknown()),
                }
            }
            "glasses" => match value {
                "one" | "both" => self.one_eye = value == "one",
                _ => return Err(unknown()),
            },
            "chip" => {
                self.model = match value {
                    "auto" => None,
                    "later" => Some(Model::Later),
                    "first" => Some(Model::First),
                    _ => return Err(unknown()),
                };
            }
            _ => return Err(format!("unknown setting {key:?}")),
        }
        // Whatever hasn't begun starts on the console chosen.
        if self.wires.time == 0 && (self.boot_first || key == "boot_rom") {
            self.power();
        } else {
            self.fit();
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// This program, with an export header unless `japan`.
    fn rom(program: &[u8], japan: bool) -> Vec<u8> {
        let mut rom = program.to_vec();
        rom.resize(0x8000, 0);
        rom[0x7FF0..0x7FF8].copy_from_slice(b"TMR SEGA");
        rom[0x7FFF] = if japan { 0x30 } else { 0x40 };
        rom
    }

    fn console(program: &[u8]) -> Console {
        Console::new(&rom(program, false), 0, false).unwrap()
    }

    fn state(console: &Console) -> Vec<u8> {
        let mut w = StateWriter::new();
        console.save_state(&mut w);
        w.into_bytes()
    }

    fn held(buttons: &[Button]) -> InputState {
        let mut input = InputState::default();
        buttons.iter().for_each(|b| input.set(*b, true));
        input
    }

    /// The frame's interrupt counted at $C000, the Pause button at $C001,
    /// and a tone.
    fn busy(japan: bool) -> Console {
        let mut rom = rom(&[0xF3, 0xED, 0x56, 0xC3, 0x00, 0x01], japan);
        // PUSH AF; IN A,($BF); LD A,($C000); INC A; LD ($C000),A; POP AF; EI; RET
        rom[0x38..0x38 + 13].copy_from_slice(&[
            0xF5, 0xDB, 0xBF, 0x3A, 0x00, 0xC0, 0x3C, 0x32, 0x00, 0xC0, 0xF1, 0xFB, 0xC9,
        ]);
        rom[0x66..0x66 + 11].copy_from_slice(&[
            0xF5, 0x3A, 0x01, 0xC0, 0x3C, 0x32, 0x01, 0xC0, 0xF1, 0xED, 0x45,
        ]);
        let main = [
            // Both counts at nothing, register 1 = $E0.
            0xAF, 0x32, 0x00, 0xC0, 0x32, 0x01, 0xC0, 0x3E, 0xE0, 0xD3, 0xBF, 0x3E, 0x81, 0xD3,
            0xBF, // A tone of period $0FE.
            0x3E, 0x8E, 0xD3, 0x7F, 0x3E, 0x0F, 0xD3, 0x7F, 0x3E, 0x90, 0xD3, 0x7F, 0xFB, 0x23,
            0x22, 0x10, 0xC0, 0x18, 0xFA,
        ];
        rom[0x100..0x100 + main.len()].copy_from_slice(&main);
        Console::new(&rom, 0, false).unwrap()
    }

    #[test]
    fn a_frame_is_an_interrupt_and_pause_another() {
        let mut console = busy(false);
        for frame in 0..41 {
            console.run_frame(&if frame % 20 > 9 {
                held(&[Button::Start])
            } else {
                InputState::default()
            });
        }
        assert_eq!(console.wires.ram[..2], [40, 2]);
    }

    #[test]
    fn the_sound_comes_at_the_rate_it_says_and_at_its_pitch() {
        for region in ["americas", "europe"] {
            let mut console = busy(false);
            console.apply_setting("region", region).unwrap();
            let mut sound = Vec::new();
            (0..10).for_each(|_| console.run_frame(&InputState::default()));
            console.drain_audio(&mut sound);
            sound.clear();
            (0..100).for_each(|_| console.run_frame(&InputState::default()));
            console.drain_audio(&mut sound);
            let info = console.info();
            let seconds = 100.0 / info.frame_rate;
            let rate = sound.len() as f64 / 2.0 / seconds;
            assert!(
                (rate / f64::from(info.audio_sample_rate) - 1.0).abs() < 0.001,
                "{region}: {rate}"
            );
            let left: Vec<f32> = sound.iter().copied().step_by(2).collect();
            let ups = left
                .windows(2)
                .filter(|w| w[0] <= 0.0 && w[1] > 0.0)
                .count() as f64
                / seconds;
            assert!((ups - 440.4).abs() < 5.0, "{region}: {ups}");
        }
    }

    #[test]
    fn a_console_tells_where_it_was_sold() {
        // OUT ($3F),$F5; IN A,($DD); LD ($C000),A; OUT ($3F),$55; the same
        // at $C001; HALT
        let program = [
            0x3E, 0xF5, 0xD3, 0x3F, 0xDB, 0xDD, 0x32, 0x00, 0xC0, 0x3E, 0x55, 0xD3, 0x3F, 0xDB,
            0xDD, 0x32, 0x01, 0xC0, 0xF3, 0x76,
        ];
        let mut read = Vec::new();
        for japan in [false, true] {
            let mut console = Console::new(&rom(&program, japan), 0, false).unwrap();
            console.run_frame(&InputState::default());
            read.push([0, 1].map(|i| console.wires.ram[i] & 0xC0));
            assert_eq!(console.wires.fm.is_some(), japan);
            assert!(console.diagnostics()[1].contains("halted"));
        }
        assert_eq!(read, [[0xC0, 0], [0, 0xC0]]);
    }

    #[test]
    fn the_game_gears_own_ports() {
        // IN A,(0); LD ($C000),A; OUT (6),$F0; JR back
        let program = [
            0xDB, 0x00, 0x32, 0x00, 0xC0, 0x3E, 0xF0, 0xD3, 0x06, 0x18, 0xF5,
        ];
        let mut console = Console::new(&rom(&program, false), 0, true).unwrap();
        console.run_frame(&InputState::default());
        assert_eq!((console.wires.ram[0], console.wires.stereo), (0xC0, 0xF0));
        console.run_frame(&held(&[Button::Start]));
        assert_eq!(console.wires.ram[0], 0x40);
        // One side only.
        for value in [0x8E, 0x0F, 0x90] {
            console.wires.psg.write(value);
        }
        let mut sound = Vec::new();
        console.drain_audio(&mut sound);
        sound.clear();
        console.run_frame(&InputState::default());
        console.drain_audio(&mut sound);
        let loud = |side: usize| sound[side..].iter().step_by(2).any(|s| s.abs() > 0.05);
        assert_eq!((loud(0), loud(1)), (true, false));
    }

    #[test]
    fn the_light_phaser_sees_where_it_points() {
        // Wait for TH to go low, then keep the line and how far across.
        // IN A,($DD); AND $40; JR NZ,back; IN A,($7E); LD ($C000),A;
        // IN A,($7F); LD ($C001),A; IN A,($DC); LD ($C002),A; HALT
        let mut console = console(&[
            0xDB, 0xDD, 0xE6, 0x40, 0x20, 0xFA, 0xDB, 0x7E, 0x32, 0x00, 0xC0, 0xDB, 0x7F, 0x32,
            0x01, 0xC0, 0xDB, 0xDC, 0x32, 0x02, 0xC0, 0xF3, 0x76,
        ]);
        console.apply_setting("controllers", "phaser").unwrap();
        assert!(console.light_gun());
        let mut input = InputState::default();
        input.gun.at = Some((0.5, 0.5));
        input.gun.trigger = true;
        console.run_frame(&InputState::default());
        assert!(!console.cpu.halted);
        console.run_frame(&input);
        console.run_frame(&input);
        let ram = &console.wires.ram;
        assert!((92..=100).contains(&ram[0]), "{}", ram[0]);
        // Two dots to a count, and GUN_LATE.
        assert!((80..=84).contains(&ram[1]), "{}", ram[1]);
        assert_eq!(ram[2] & 0x3F, 0x2F);
    }

    #[test]
    fn with_the_light_phaser_the_pad_is_in_both_ports() {
        let mut console = console(&[0x18, 0xFE]);
        console.apply_setting("controllers", "phaser").unwrap();
        console.run_frame(&held(&[Button::Left, Button::East]));
        assert_eq!(
            !u16::from_le_bytes(console.wires.pads) & 0xFFF,
            0x24 | 0x24 << 6
        );
        let mut input = InputState::default();
        input.gun.trigger = true;
        console.run_frame(&input);
        assert_eq!(!u16::from_le_bytes(console.wires.pads) & 0xFFF, 0x10);
    }

    #[test]
    fn a_state_goes_on_as_it_would_have() {
        let mut one = busy(true);
        for frame in 0..60 {
            let mut two = busy(true);
            two.load_state(&mut StateReader::new(&state(&one))).unwrap();
            let input = if frame % 7 == 0 {
                held(&[Button::Start])
            } else {
                InputState::default()
            };
            let mut sound = [Vec::new(), Vec::new()];
            for (console, sound) in [&mut one, &mut two].into_iter().zip(&mut sound) {
                console.wires.out.clear();
                console.run_frame(&input);
                console.drain_audio(sound);
            }
            assert_eq!(state(&one), state(&two), "{frame}");
            assert_eq!(sound[0], sound[1]);
            assert_eq!(one.framebuffer().pixels, two.framebuffer().pixels);
        }
    }

    #[test]
    fn what_isnt_a_state_or_a_game_is_an_error() {
        assert_eq!(Console::new(&[], 0, false).err(), Some(LoadError::Empty));
        let mut console = busy(true);
        let good = state(&console);
        for cut in (0..good.len()).step_by(499) {
            assert!(
                console
                    .load_state(&mut StateReader::new(&good[..cut]))
                    .is_err()
            );
        }
        for i in (0..good.len()).step_by(37) {
            let mut bad = good.clone();
            bad[i] ^= 0xFF;
            let _ = console.load_state(&mut StateReader::new(&bad));
            console.run_frame(&InputState::default());
        }
        for def in SETTINGS {
            assert!(console.apply_setting(def.key, "nothing").is_err());
            console.apply_setting(def.key, def.default).unwrap();
        }
    }

    /// A boot ROM that looks for a cartridge: it notes the first byte it
    /// sees with the cartridge off and with it on, then starts the game.
    fn boot_rom() -> Vec<u8> {
        let mut boot = vec![0xFF; 0x2000];
        // LD HL,$0100; LD DE,$C100; LD BC,$20; LDIR; JP $C100
        boot[..14].copy_from_slice(&[
            0x21, 0x00, 0x01, 0x11, 0x00, 0xC1, 0x01, 0x20, 0x00, 0xED, 0xB0, 0xC3, 0x00, 0xC1,
        ]);
        let search = [
            // Everything off, then the cartridge alone, reading $0000.
            0x3E, 0xEB, 0xD3, 0x3E, 0x3A, 0x00, 0x00, 0x32, 0x00, 0xC0, 0x3E, 0xAB, 0xD3, 0x3E,
            0x3A, 0x00, 0x00, 0x32, 0x01, 0xC0, 0xC3, 0x00, 0x00,
        ];
        boot[0x100..0x100 + search.len()].copy_from_slice(&search);
        boot
    }

    #[test]
    fn the_boot_rom_runs_first_when_its_wanted() {
        // INC C; JR -3, which the boot ROM never does.
        let game = rom(&[0x0C, 0x18, 0xFD], false);
        let boot = boot_rom();
        for region in ["auto", "europe"] {
            let mut console = Console::new(&game, 0, false).unwrap();
            console.load_bios("bios_U.sms", &boot).unwrap();
            assert_eq!(console.wires.boot.len(), 0, "not unless it's asked for");
            console.apply_setting("region", region).unwrap();
            console.apply_setting("boot_rom", "true").unwrap();
            console.run_frame(&InputState::default());
            assert_eq!(console.wires.ram[..2], [0xFF, 0x0C]);
            assert!(console.cpu.pc < 3, "the game is running");
        }
        // Japan's console has another, and without it starts as before.
        let mut console = Console::new(&game, 0, false).unwrap();
        console.load_bios("bios_U.sms", &boot).unwrap();
        console.apply_setting("boot_rom", "true").unwrap();
        console.apply_setting("region", "japan").unwrap();
        assert!(console.wires.boot.is_empty());
        for (name, size) in [
            ("bios_U.sms", 0x2001),
            ("bios.gg", 0x2000),
            ("else", 0x2000),
        ] {
            assert!(console.load_bios(name, &vec![0; size]).is_err());
        }
    }

    #[test]
    fn a_game_gears_boot_rom_is_its_first_kilobyte() {
        let mut game = rom(&[0x0C, 0x18, 0xFD], false);
        game[0x400] = 0x77;
        // LD A,($0400); LD ($C000),A; LD A,$A8; and into the game from RAM.
        let mut boot = vec![0; 0x400];
        boot[..19].copy_from_slice(&[
            0x3A, 0x00, 0x04, 0x32, 0x00, 0xC0, 0x21, 0xD3, 0x3E, 0x22, 0x10, 0xC0, 0x21, 0xC7,
            0x00, 0x22, 0x12, 0xC0, 0x3E,
        ]);
        boot[19..23].copy_from_slice(&[0xA8, 0xC3, 0x10, 0xC0]);
        let mut console = Console::new(&game, 0, true).unwrap();
        console.load_bios("bios.gg", &boot).unwrap();
        console.apply_setting("boot_rom", "true").unwrap();
        console.run_frame(&InputState::default());
        assert_eq!(console.wires.ram[0], 0x77);
        assert!(console.cpu.pc < 3);
    }

    #[test]
    fn a_mark_iiis_trackball_tells_by_itself() {
        let mut console = Console::new(&rom(&[0x18, 0xFE], true), 0, false).unwrap();
        console.apply_setting("controllers", "sports").unwrap();
        console.apply_setting("fm", "off").unwrap();
        let mut input = held(&[Button::South]);
        for x in [0.5, 0.5 + 18.0 / 256.0] {
            input.gun.at = Some((x, 0.5));
            console.run_frame(&input);
        }
        let told = [0, 1, 2, 3, 4].map(|turn| {
            console.wires.time = turn * SPORTS_TURN;
            console.wires.read_first() & 0x3F
        });
        // 18 across, none down, and the first button held.
        assert_eq!(told, [0x01, 0x12, 0x00, 0x10, 0x3E]);
    }
}
