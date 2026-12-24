//! Nintendo's MMC5 (5). It watches the PPU's reads to know where on the
//! screen it is, which gives it separate pattern banks for large sprites, a
//! palette and bank for every tile, a split screen and a line counter.
//! After Mesen's (GPL-3.0, github.com/SourMesen/Mesen2).

use tessera_core::StateError;

use super::chip::{Chip, Fetch, Io, PULSE};
use super::{Banks, PRG_RAM, VRAM};
use crate::apu::Pulse;
use crate::cartridge::Header;

/// Which of a line's nametable reads are made for sprites, two for each.
const SPRITES: std::ops::Range<u8> = 32..48;
/// CPU cycles between the pulses' envelope and length steps, 240 Hz.
const QUARTER: u16 = 7457;
/// CPU cycles without a PPU read that mean it has stopped drawing.
const IDLE: u8 = 3;

#[derive(Debug, Clone)]
pub struct Mmc5 {
    prg_mode: u8,
    chr_mode: u8,
    protect: [u8; 2],
    prg: [u8; 5],
    /// Eight banks for the background and small sprites, four for the
    /// background with large ones.
    chr: [u16; 12],
    chr_high: u8,
    /// The register written last is of the first eight.
    last_first: bool,
    /// The first eight are the ones showing.
    showing_first: bool,
    tables: u8,
    fill: [u8; 2],
    ram_mode: u8,
    ram: [u8; 0x400],
    product: [u8; 2],
    /// Split screen: where, its scroll and its bank.
    split: [u8; 3],
    in_split: bool,
    split_tile: u16,
    large_sprites: bool,

    line_target: u8,
    line: u8,
    irq_enabled: bool,
    irq_pending: bool,
    in_frame: bool,
    about_to: bool,
    /// Cycles left before no PPU reads means it has stopped drawing.
    idle: u8,
    last_read: u16,
    repeats: u8,
    /// Nametable reads this line.
    tile: u8,
    tile_at: u16,
    tile_reads: u8,
    tile_bank: u16,

    pulses: [Pulse; 2],
    odd: bool,
    quarter: u16,
    pcm: u8,
    pcm_reads: bool,
}

impl Mmc5 {
    pub fn new() -> Self {
        Self {
            prg_mode: 3,
            chr_mode: 0,
            protect: [0; 2],
            prg: [0, 0, 0, 0, 0xFF],
            chr: [0; 12],
            chr_high: 0,
            last_first: true,
            showing_first: true,
            tables: 0,
            fill: [0; 2],
            ram_mode: 0,
            ram: [0; 0x400],
            product: [0; 2],
            split: [0; 3],
            in_split: false,
            split_tile: 0,
            large_sprites: false,
            line_target: 0,
            line: 0,
            irq_enabled: false,
            irq_pending: false,
            in_frame: false,
            about_to: false,
            idle: 0,
            last_read: 0,
            repeats: 0,
            tile: 0,
            tile_at: 0,
            tile_reads: 0,
            tile_bank: 0,
            pulses: [Pulse::mmc5(), Pulse::mmc5()],
            odd: false,
            quarter: QUARTER,
            pcm: 0,
            pcm_reads: false,
        }
    }

    /// Work out again which pattern banks show. `true` if that changed.
    fn pick_banks(&mut self) -> bool {
        if !self.large_sprites {
            self.last_first = true;
        }
        let first = !self.large_sprites
            || SPRITES.contains(&self.tile)
            || !self.in_frame && self.last_first;
        std::mem::replace(&mut self.showing_first, first) != first
    }

    /// A PRG register's window as a bank: RAM with bit 7 clear.
    fn prg_bank(&self, header: &Header, reg: usize) -> u32 {
        let v = self.prg[reg] as u32;
        if reg != 4 && v & 0x80 == 0 {
            PRG_RAM | ram_bank(header, v)
        } else {
            v & 0x7F
        }
    }

    /// Two of the same nametable read in a row and then another: a new
    /// line has begun.
    fn watch_lines(&mut self, addr: u16) {
        if self.repeats >= 2 {
            if !self.in_frame && !self.about_to {
                self.about_to = true;
                self.line = 0;
            } else {
                self.line = self.line.wrapping_add(1);
                self.irq_pending |= self.line == self.line_target;
            }
        } else if (0x2000..0x3000).contains(&addr) && self.last_read == addr {
            self.repeats += 1;
            if self.repeats >= 2 {
                self.tile = 0;
            }
        }
        if self.last_read != addr {
            self.repeats = 0;
        }
    }

    /// The split screen's answer, if the read is inside it.
    fn split_fetch(&mut self, addr: u16, is_tile: bool) -> Option<Fetch> {
        let [control, scroll, bank] = self.split;
        // The last two tiles read on a line are the next line's first.
        let line = self.line as u16 + (self.tile > SPRITES.end) as u16;
        let y = (line + scroll as u16) % 240;
        if addr < 0x2000 {
            let at = (bank as usize) << 12 | (addr & 0xFF8 | y & 7) as usize;
            return self.in_split.then_some(Fetch::Pattern(at));
        }
        if is_tile {
            let column = (self.tile as u16 + 2) % (SPRITES.end as u16 + 2);
            if column == 0 {
                self.in_split = control & 0x40 == 0;
            }
            if column == control as u16 & 0x1F && self.tile < SPRITES.end + 2 {
                self.in_split = !self.in_split;
            } else if column > 32 {
                self.in_split = false;
            }
            return self.in_split.then(|| {
                self.split_tile = (y & 0xF8) << 2 | column & 0x1F;
                Fetch::Byte(self.ram[self.split_tile as usize])
            });
        }
        self.in_split.then(|| {
            let t = self.split_tile;
            let at = 0x3C0 | (t & 0x380) >> 4 | (t & 0x1F) >> 2;
            Fetch::Byte((self.ram[at as usize & 0x3FF] >> (t >> 4 & 4 | t & 2) & 3) * 0x55)
        })
    }

    /// A palette and a 4 KiB bank for each tile, from the chip's RAM.
    fn tile_fetch(&mut self, addr: u16, is_tile: bool) -> Option<Fetch> {
        if is_tile {
            self.tile_at = addr & 0x3FF;
            self.tile_reads = 3;
            return None;
        }
        if self.tile_reads == 0 {
            return None;
        }
        self.tile_reads -= 1;
        if self.tile_reads == 2 {
            let v = self.ram[self.tile_at as usize & 0x3FF];
            self.tile_bank = v as u16 & 0x3F | (self.chr_high as u16) << 6;
            return Some(Fetch::Byte((v >> 6) * 0x55));
        }
        Some(Fetch::Pattern(
            (self.tile_bank as usize) << 12 | addr as usize & 0xFFF,
        ))
    }
}

/// An 8 KiB bank of cartridge RAM. The boards with 16 KiB have two chips,
/// told apart by bit 2.
fn ram_bank(header: &Header, v: u32) -> u32 {
    match header.prg_ram {
        0x4000 => v >> 2 & 1,
        0x1_0000.. => v & 0x0F,
        _ => v & 7,
    }
}

impl Chip for Mmc5 {
    fn answers(&self, addr: u16) -> bool {
        (0x5000..0x6000).contains(&addr)
    }

    fn reads(&self) -> bool {
        true
    }

    fn read(&mut self, addr: u16, _: u8) -> Option<u8> {
        let product = self.product[0] as u16 * self.product[1] as u16;
        match addr {
            0x5010 => Some(0),
            0x5015 => Some(self.pulses[0].playing() as u8 | (self.pulses[1].playing() as u8) << 1),
            0x5204 => {
                let pending = std::mem::take(&mut self.irq_pending);
                Some((pending as u8) << 7 | (self.in_frame as u8) << 6)
            }
            0x5205 => Some(product as u8),
            0x5206 => Some((product >> 8) as u8),
            0x5C00..=0x5FFF if self.ram_mode >= 2 => Some(self.ram[addr as usize & 0x3FF]),
            // Taking the NMI means drawing is over.
            0xFFFA | 0xFFFB => {
                self.in_frame = false;
                self.last_read = 0;
                self.line = 0;
                self.irq_pending = false;
                None
            }
            _ => None,
        }
    }

    fn write(&mut self, _: &Header, addr: u16, v: u8) -> bool {
        match addr {
            0x5000..=0x5007 => {
                self.pulses[(addr as usize >> 2) & 1].write(addr, v);
                return false;
            }
            0x5010 => self.pcm_reads = v & 1 != 0,
            0x5011 => {
                if !self.pcm_reads && v != 0 {
                    self.pcm = v;
                }
                return false;
            }
            0x5015 => {
                for (i, p) in self.pulses.iter_mut().enumerate() {
                    p.enable(v & 1 << i != 0);
                }
                return false;
            }
            0x5100 => self.prg_mode = v & 3,
            0x5101 => self.chr_mode = v & 3,
            0x5102..=0x5103 => self.protect[addr as usize - 0x5102] = v & 3,
            0x5104 => self.ram_mode = v & 3,
            0x5105 => self.tables = v,
            0x5106 => self.fill[0] = v,
            0x5107 => self.fill[1] = (v & 3) * 0x55,
            0x5113..=0x5117 => self.prg[addr as usize - 0x5113] = v,
            0x5120..=0x512B => {
                let reg = addr as usize - 0x5120;
                self.chr[reg] = v as u16 | (self.chr_high as u16) << 8;
                self.last_first = reg < 8;
            }
            0x5130 => self.chr_high = v & 3,
            0x5200..=0x5202 => self.split[addr as usize - 0x5200] = v,
            0x5203 => self.line_target = v,
            0x5204 => self.irq_enabled = v & 0x80 != 0,
            0x5205..=0x5206 => self.product[addr as usize - 0x5205] = v,
            0x5C00..=0x5FFF => {
                // As a nametable it can only be written while drawing.
                let v = if self.ram_mode < 2 && !self.in_frame {
                    0
                } else {
                    v
                };
                if self.ram_mode < 3 {
                    self.ram[addr as usize & 0x3FF] = v;
                }
                return false;
            }
            _ => return false,
        }
        self.pick_banks();
        true
    }

    fn map(&self, header: &Header, b: &mut Banks) {
        let pair = |bank: u32| [bank & !1, bank | 1];
        let r = |reg: usize| self.prg_bank(header, reg);
        b.prg = match self.prg_mode {
            0 => {
                let v = r(4) & !3;
                [v, v + 1, v + 2, v + 3]
            }
            1 => {
                let ([a, b], [c, d]) = (pair(r(2)), pair(r(4)));
                [a, b, c, d]
            }
            2 => {
                let [a, b] = pair(r(2));
                [a, b, r(3), r(4)]
            }
            _ => [r(1), r(2), r(3), r(4)],
        };
        b.ram = ram_bank(header, self.prg[0] as u32);
        b.ram_write = self.protect == [2, 1];
        let group = 8 >> self.chr_mode;
        b.chr = std::array::from_fn(|i| {
            // Each register covers a group and is the one at its end.
            let reg = i / group * group + group - 1;
            let reg = if self.showing_first { reg } else { 8 + reg % 4 };
            self.chr[reg] as u32 * group as u32 + (i % group) as u32
        });
        // The other two kinds are answered in `fetch`.
        b.nametables = std::array::from_fn(|i| VRAM | (self.tables >> (i * 2)) as u32 & 1);
    }

    fn fetches(&self) -> bool {
        true
    }

    fn fetch(&mut self, addr: u16) -> (Fetch, bool) {
        let is_table = (0x2000..0x3000).contains(&addr);
        let is_tile = is_table && addr & 0x3FF < 0x3C0;
        let mut changed = false;
        if is_tile {
            self.tile = self.tile.saturating_add(1);
            self.in_frame |= std::mem::take(&mut self.about_to);
            if self.in_frame {
                changed = self.pick_banks();
            }
        }
        self.watch_lines(addr);
        self.idle = IDLE;
        self.last_read = addr;
        if self.ram_mode < 2 && self.in_frame {
            let background = !SPRITES.contains(&self.tile);
            let mut found = None;
            if self.split[0] & 0x80 != 0 {
                found = self.split_fetch(addr, is_tile);
            }
            if found.is_none() && self.ram_mode == 1 && background {
                found = self.tile_fetch(addr, is_tile);
            }
            if let Some(found) = found {
                return (found, changed);
            }
        }
        if is_table {
            let at = addr as usize & 0x3FF;
            match self.tables >> (addr >> 9 & 6) & 3 {
                2 if self.ram_mode < 2 => return (Fetch::Byte(self.ram[at]), changed),
                2 => return (Fetch::Byte(0), changed),
                3 => return (Fetch::Byte(self.fill[(at >= 0x3C0) as usize]), changed),
                _ => {}
            }
        }
        (Fetch::Banks, changed)
    }

    fn nametable_write(&mut self, addr: u16, v: u8) -> bool {
        match self.tables >> (addr >> 9 & 6) & 3 {
            2 => {
                if self.ram_mode < 2 {
                    self.ram[addr as usize & 0x3FF] = v;
                }
                true
            }
            3 => true,
            _ => false,
        }
    }

    fn ppu_control(&mut self, v: u8) {
        self.large_sprites = v & 0x20 != 0;
    }

    fn clocked(&self) -> bool {
        true
    }

    fn clock(&mut self) -> bool {
        self.clock_owed();
        if self.idle > 0 {
            self.idle -= 1;
            if self.idle == 0 {
                self.in_frame = false;
                return self.pick_banks();
            }
        }
        false
    }

    fn quiet_dots(&self, drawing: bool) -> u32 {
        if !drawing {
            // Until it has noticed.
            return if self.idle == 0 { u32::MAX } else { 1 };
        }
        if !self.in_frame {
            return 1;
        }
        if !self.irq_enabled || self.irq_pending {
            return u32::MAX;
        }
        // The lines to the one it waits for, less the one under way. A line
        // is 341 dots, or once a frame 340.
        let lines = self.line_target.wrapping_sub(self.line).wrapping_sub(1);
        1 + lines as u32 * 340
    }

    fn shows_ppu(&self, addr: u16) -> bool {
        matches!(addr, 0x5000..=0x5FFF | 0xFFFA | 0xFFFB)
    }

    /// While drawing the PPU never goes long enough without a read to seem
    /// to have stopped, and `quiet_dots` sees to it that it's up to date
    /// when it does stop.
    fn settle(&mut self, clocks: Option<u32>, held: u32) {
        let (from, clocks) = clocks.map_or((self.idle, held), |c| (IDLE, c));
        self.idle = from.saturating_sub(clocks.min(IDLE as u32) as u8);
    }

    fn clock_owed(&mut self) -> bool {
        self.odd = !self.odd;
        if self.odd {
            for p in &mut self.pulses {
                p.clock_timer();
            }
        }
        self.quarter -= 1;
        if self.quarter == 0 {
            self.quarter = QUARTER;
            for p in &mut self.pulses {
                p.clock_quarter();
                p.clock_half();
            }
        }
        false
    }

    fn irq(&self) -> bool {
        self.irq_pending && self.irq_enabled
    }

    fn sounds(&self) -> bool {
        true
    }

    fn sound_steady(&self) -> u32 {
        // The envelopes and lengths, then the pulses' steps, every other
        // cycle.
        let mut n = self.quarter as u32 - 1;
        for p in &self.pulses {
            let calls = p.steady();
            if calls != u32::MAX {
                n = n.min(calls * 2 + self.odd as u32);
            }
        }
        n
    }

    fn sound(&self) -> f32 {
        let pulses = self.pulses[0].output() + self.pulses[1].output();
        (pulses as f32 + self.pcm as f32) * (1.122 * PULSE / 15.0)
    }

    fn sync(&mut self, io: &mut Io) -> Result<(), StateError> {
        io.bytes(&mut self.protect)?;
        io.bytes(&mut self.prg)?;
        io.u16s(self.chr.each_mut())?;
        io.bytes(&mut self.fill)?;
        io.bytes(&mut self.ram)?;
        io.bytes(&mut self.product)?;
        io.bytes(&mut self.split)?;
        io.u8s([
            &mut self.prg_mode,
            &mut self.chr_mode,
            &mut self.chr_high,
            &mut self.tables,
            &mut self.ram_mode,
            &mut self.line_target,
            &mut self.line,
            &mut self.idle,
            &mut self.repeats,
            &mut self.tile,
            &mut self.tile_reads,
            &mut self.pcm,
        ])?;
        self.prg_mode &= 3;
        self.chr_mode &= 3;
        io.u16s([
            &mut self.split_tile,
            &mut self.last_read,
            &mut self.tile_at,
            &mut self.tile_bank,
            &mut self.quarter,
        ])?;
        self.split_tile &= 0x3FF;
        self.quarter = self.quarter.clamp(1, QUARTER);
        io.bools([
            &mut self.last_first,
            &mut self.showing_first,
            &mut self.in_split,
            &mut self.large_sprites,
            &mut self.irq_enabled,
            &mut self.irq_pending,
            &mut self.in_frame,
            &mut self.about_to,
            &mut self.odd,
            &mut self.pcm_reads,
        ])?;
        for p in &mut self.pulses {
            match io {
                Io::Save(w) => p.save(w),
                Io::Load(r) => p.load(r)?,
            }
        }
        Ok(())
    }

    fn boxed(&self) -> Box<dyn Chip> {
        Box::new(self.clone())
    }
}
