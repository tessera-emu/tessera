//! What the boards with more to them than bank registers have in common:
//! counters run by the CPU's clock, sound, memory of their own.

use std::fmt::Debug;

use tessera_core::{StateError, StateReader, StateWriter};

use super::Banks;
use crate::cartridge::Header;

/// How far one of the console's pulse channels swings at full volume. The
/// chips' levels are given against it, as rainwarrior measured them on a
/// Famicom (nesdev's forum, topic 17741): VRC6 +0.2 dB, MMC5 +1.0, VRC7
/// +11.3, 5B -1.3 at volume 12, and the Namco 163 by its board.
pub const PULSE: f32 = 0.148_8;

/// Where a CPU address in 0x6000 to 0x7FFF lands in cartridge RAM, on the
/// boards that do more than switch 8 KiB banks.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RamAt {
    pub at: usize,
    pub read: bool,
    pub write: bool,
}

/// What a CPU address shows on a board whose windows aren't the usual ones.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Window {
    /// A place in PRG ROM.
    Rom(usize),
    /// Cartridge RAM; what `banks` say still answers where this can't.
    Ram(RamAt),
}

/// What a board answers to a PPU read.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Fetch {
    /// Whatever the banks say.
    Banks,
    Byte(u8),
    /// A place in the pattern memory, in bytes.
    Pattern(usize),
    /// A place in CHR RAM, on a board with both.
    Ram(usize),
}

pub trait Chip: Debug + Send {
    /// Whether a write reaches one of the registers.
    fn answers(&self, addr: u16) -> bool {
        addr >= 0x8000
    }

    /// `true` if the banks may have changed.
    fn write(&mut self, header: &Header, addr: u16, v: u8) -> bool;

    fn map(&self, header: &Header, banks: &mut Banks);

    /// The board answers some reads itself.
    fn reads(&self) -> bool {
        false
    }

    fn read(&mut self, _addr: u16, _open_bus: u8) -> Option<u8> {
        None
    }

    /// Where `addr` is, if the banks don't say. Only for boards with
    /// `reads`.
    fn window(&self, _addr: u16) -> Option<Window> {
        None
    }

    /// The CPU read `v` from `addr`, on a board with `reads`, which can
    /// change it. `true` if the banks changed.
    fn after_read(&mut self, _addr: u16, _v: &mut u8) -> bool {
        false
    }

    /// Given the ROM once, for boards that need a look at it.
    fn insert(&mut self, _prg: &[u8]) {}

    /// The board starts over with the Reset button, and has been told to
    /// this often. Cartridges of many games do, to get back to their menu,
    /// and some go to the next game with each.
    fn resets(&self) -> Option<u8> {
        None
    }

    fn set_resets(&mut self, _n: u8) {}

    /// The register gets what's written ANDed with the ROM there.
    fn bus_conflicts(&self) -> bool {
        false
    }

    /// The board watches the PPU's address bus, through `ppu_address`.
    fn watches_ppu(&self) -> bool {
        false
    }

    /// `true` if the banks changed.
    fn ppu_address(&mut self, _addr: u16, _dot: u64) -> bool {
        false
    }

    /// The board does something every CPU cycle.
    fn clocked(&self) -> bool {
        false
    }

    /// One CPU cycle. `true` if the banks changed.
    fn clock(&mut self) -> bool {
        false
    }

    fn irq(&self) -> bool {
        false
    }

    /// The board makes sound, whose level now is `sound`: 1.0 is about as
    /// loud as the console's own channels all together.
    fn sounds(&self) -> bool {
        false
    }

    fn sound(&self) -> f32 {
        0.0
    }

    /// `None` where 0x6000 to 0x7FFF is what the banks say.
    fn ram(&self, _addr: u16) -> Option<RamAt> {
        None
    }

    /// The chip's own memory that a battery keeps.
    fn kept(&self) -> &[u8] {
        &[]
    }

    fn kept_mut(&mut self) -> &mut [u8] {
        &mut []
    }

    /// A write to `addr` can change it.
    fn saves(&self, _addr: u16) -> bool {
        true
    }

    /// `kept_mut` was just filled from a save file.
    fn kept_loaded(&mut self) {}

    /// The board answers the PPU's reads itself, through `fetch`.
    fn fetches(&self) -> bool {
        false
    }

    /// `true` with it if the banks changed.
    fn fetch(&mut self, _addr: u16) -> (Fetch, bool) {
        (Fetch::Banks, false)
    }

    /// The PPU is run in stretches, some time after the CPU. How many dots
    /// it can be left behind before the board could ask for an interrupt
    /// because of its reads, or notice that they stopped. `drawing`: it's
    /// reading all the time.
    fn quiet_dots(&self, _drawing: bool) -> u32 {
        u32::MAX
    }

    /// Calls of `clock` from now that leave `sound` as it is, at least, with
    /// nothing written meanwhile: the APU mixes them all at once.
    fn sound_steady(&self) -> u32 {
        0
    }

    /// `clock`, while the PPU is behind: what goes by its reads waits for
    /// `settle`.
    fn clock_owed(&mut self) -> bool {
        self.clock()
    }

    /// The PPU has caught up, after `held` calls of `clock_owed`. If it read
    /// anything meanwhile, `clocks` of them came after the last read.
    fn settle(&mut self, _clocks: Option<u32>, _held: u32) {}

    /// What a CPU read of `addr` gives or does goes by the PPU's reads.
    fn shows_ppu(&self, _addr: u16) -> bool {
        false
    }

    /// A write to a nametable; `true` if it stays in the board.
    fn nametable_write(&mut self, _addr: u16, _v: u8) -> bool {
        false
    }

    /// The game wrote `v` to the PPU's 0x2000.
    fn ppu_control(&mut self, _v: u8) {}

    /// The Disk System's adapter, which has a disk to change and keep.
    fn fds(&self) -> Option<&super::fds::Fds> {
        None
    }

    fn fds_mut(&mut self) -> Option<&mut super::fds::Fds> {
        None
    }

    fn sync(&mut self, io: &mut Io) -> Result<(), StateError>;

    fn boxed(&self) -> Box<dyn Chip>;
}

impl Clone for Box<dyn Chip> {
    fn clone(&self) -> Self {
        self.boxed()
    }
}

/// A save state being written or read: one list of fields does for both.
pub enum Io<'a, 'b> {
    Save(&'a mut StateWriter),
    Load(&'a mut StateReader<'b>),
}

impl Io<'_, '_> {
    pub fn bytes(&mut self, v: &mut [u8]) -> Result<(), StateError> {
        match self {
            Io::Save(w) => w.bytes(v),
            Io::Load(r) => r.bytes_into(v)?,
        }
        Ok(())
    }

    pub fn u8s<const N: usize>(&mut self, vs: [&mut u8; N]) -> Result<(), StateError> {
        for v in vs {
            self.bytes(std::slice::from_mut(v))?;
        }
        Ok(())
    }

    pub fn u16s<const N: usize>(&mut self, vs: [&mut u16; N]) -> Result<(), StateError> {
        for v in vs {
            match self {
                Io::Save(w) => w.u16(*v),
                Io::Load(r) => *v = r.u16()?,
            }
        }
        Ok(())
    }

    pub fn u32(&mut self, v: &mut u32) -> Result<(), StateError> {
        match self {
            Io::Save(w) => w.u32(*v),
            Io::Load(r) => *v = r.u32()?,
        }
        Ok(())
    }

    pub fn u64(&mut self, v: &mut u64) -> Result<(), StateError> {
        match self {
            Io::Save(w) => w.u64(*v),
            Io::Load(r) => *v = r.u64()?,
        }
        Ok(())
    }

    pub fn i32(&mut self, v: &mut i32) -> Result<(), StateError> {
        let mut bits = *v as u32;
        self.u32(&mut bits)?;
        *v = bits as i32;
        Ok(())
    }

    pub fn bools<const N: usize>(&mut self, vs: [&mut bool; N]) -> Result<(), StateError> {
        for v in vs {
            match self {
                Io::Save(w) => w.bool(*v),
                Io::Load(r) => *v = r.bool()?,
            }
        }
        Ok(())
    }
}
