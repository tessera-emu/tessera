//! RetroArch's Game Boy saves, for moving saves between Tessera and it.
//!
//! RetroArch writes what a core hands it, as it is: the cartridge's RAM to
//! `<game>.srm` and, for carts with a clock, the core's clock to
//! `<game>.rtc`. The RAM is the same in every core and in Tessera's `.sav`;
//! the clock is kept differently by each [`Core`]. Converting goes through
//! a [`Cartridge`], so the clock arrives in Tessera's terms and catches up
//! on the time since it was saved, as loading a save does.

use crate::cartridge::{Cartridge, Clock};

/// RetroArch's Game Boy cores.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Core {
    /// The clock is one 64-bit UNIX time: when the clock read zero.
    Gambatte,
    /// The clock is SameBoy's own 32 bytes: current and latched registers,
    /// then the UNIX time they were current at.
    SameBoy,
    /// The clock is the 48 bytes VBA-M and BGB write too, but mGBA carries
    /// on from the latched registers rather than the current ones.
    Mgba,
    /// The clock is 48 bytes of 32-bit values: current and latched
    /// registers with the day count whole, then a 32-bit UNIX time.
    Gearboy,
}

impl Core {
    pub const ALL: [Core; 4] = [Core::Gambatte, Core::SameBoy, Core::Mgba, Core::Gearboy];

    /// The core's name, which RetroArch also names its saves folder after.
    pub fn name(self) -> &'static str {
        match self {
            Core::Gambatte => "Gambatte",
            Core::SameBoy => "SameBoy",
            Core::Mgba => "mGBA",
            Core::Gearboy => "Gearboy",
        }
    }

    /// The core named `name`, in any case.
    pub fn from_name(name: &str) -> Option<Core> {
        Core::ALL.into_iter().find(|c| c.name().eq_ignore_ascii_case(name.trim()))
    }

    /// The cores whose clock file is `size` bytes long.
    pub fn by_clock_size(size: usize) -> &'static [Core] {
        match size {
            8 => &[Core::Gambatte],
            32 => &[Core::SameBoy],
            48 => &[Core::Mgba, Core::Gearboy],
            _ => &[],
        }
    }
}

/// A game's save as RetroArch keeps it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CoreSave {
    /// `<game>.srm`: the cartridge's RAM.
    pub srm: Vec<u8>,
    /// `<game>.rtc`: the clock, for carts with one the core keeps.
    pub rtc: Option<Vec<u8>>,
    /// When the files were written (UNIX seconds), if known: when the
    /// clock held what Gearboy's file says.
    pub written: Option<u64>,
}

/// Tessera's `.sav` for the game in `rom`, as `core` keeps it. Also says
/// what didn't come across.
pub fn export(rom: Vec<u8>, sav: &[u8], core: Core, now: u64) -> Result<(CoreSave, Vec<String>), String> {
    let mut cart = Cartridge::from_bytes(rom).map_err(|e| e.to_string())?;
    if !cart.header.has_battery() {
        return Err("this game doesn't save".into());
    }
    cart.load_battery_data(sav)?;
    let mut notes = Vec::new();
    let rtc = match cart.clock() {
        None => None,
        Some(clock) => {
            let rtc = clock_to_core(core, clock, now, &mut notes);
            if rtc.is_none() {
                notes.push(format!("{} doesn't keep this cartridge's clock; it starts again there", core.name()));
            }
            rtc
        }
    };
    match cart.header.cartridge_type {
        0x20 => notes.push("the MBC6 flash memory stays behind".into()),
        0xFD => notes.push(format!("{} doesn't keep the TAMA5 clock; it starts again there", core.name())),
        _ => {}
    }
    Ok((CoreSave { srm: cart.ram().to_vec(), rtc, written: Some(now) }, notes))
}

/// The game in `rom`'s save from `core` (its `.srm`, and `.rtc` if there
/// is one) as Tessera's `.sav`. Also says what didn't come across.
pub fn import(rom: Vec<u8>, save: &CoreSave, core: Core, now: u64) -> Result<(Vec<u8>, Vec<String>), String> {
    let mut cart = Cartridge::from_bytes(rom).map_err(|e| e.to_string())?;
    if !cart.header.has_battery() {
        return Err("this game doesn't save".into());
    }
    // RetroArch cuts a long file to size and fills a short one; so here.
    let mut ram = save.srm.clone();
    ram.resize(cart.ram().len(), 0xFF);
    cart.load_battery_data(&ram)?;
    let mut notes = Vec::new();
    if let Some(ours) = cart.clock() {
        match save.rtc.as_deref().map(|rtc| clock_from_core(core, ours, rtc, save.written, now)) {
            Some(Some((clock, at))) => cart.set_clock(clock, at),
            Some(None) => notes.push(format!("the clock file isn't one {} writes for this cartridge; the clock starts at zero", core.name())),
            None => notes.push("there's no clock file; the clock starts at zero".into()),
        }
    }
    let sav = cart.battery_data().ok_or("this game doesn't save")?;
    Ok((sav, notes))
}

fn u32_at(b: &[u8], i: usize) -> u32 {
    u32::from_le_bytes(b[i..i + 4].try_into().unwrap())
}

fn u64_at(b: &[u8], i: usize) -> u64 {
    u64::from_le_bytes(b[i..i + 8].try_into().unwrap())
}

/// Seconds the MBC3 registers have counted: what Gambatte keeps.
fn mbc3_seconds(r: [u8; 5]) -> u64 {
    let days = r[3] as u64 | (r[4] as u64 & 1) << 8;
    r[0] as u64 + r[1] as u64 * 60 + r[2] as u64 * 3600 + days * 86_400
}

/// The MBC3 registers after `secs` seconds from zero.
fn mbc3_from_seconds(secs: u64) -> [u8; 5] {
    let days = secs / 86_400;
    let carry = if days > 511 { 0x80 } else { 0 };
    [(secs % 60) as u8, (secs / 60 % 60) as u8, (secs / 3600 % 24) as u8, days as u8, (days >> 8 & 1) as u8 | carry]
}

fn clock_to_core(core: Core, clock: Clock, now: u64, notes: &mut Vec<String>) -> Option<Vec<u8>> {
    match (core, clock) {
        (Core::Gambatte, Clock::Mbc3(r)) => {
            if r[4] & 0x40 != 0 {
                notes.push("Gambatte doesn't keep a stopped clock; it runs again there".into());
            }
            if r[4] & 0x80 != 0 {
                notes.push("Gambatte doesn't keep the clock's day-overflow flag".into());
            }
            Some(now.saturating_sub(mbc3_seconds(r)).to_le_bytes().to_vec())
        }
        (Core::Gambatte, Clock::Huc3 { minutes, days }) => {
            let secs = minutes as u64 * 60 + days as u64 * 86_400;
            Some(now.saturating_sub(secs).to_le_bytes().to_vec())
        }
        (Core::SameBoy, Clock::Mbc3(r)) => {
            let mut out = vec![0; 32];
            out[..5].copy_from_slice(&r);
            out[5..10].copy_from_slice(&r);
            out[16..24].copy_from_slice(&now.to_le_bytes());
            Some(out)
        }
        // Current and latched both hold the time now, so it reads right
        // whichever mGBA carries on from.
        (Core::Mgba, Clock::Mbc3(r)) => {
            let mut out = Vec::with_capacity(48);
            for v in r.iter().chain(&r) {
                out.extend_from_slice(&(*v as u32).to_le_bytes());
            }
            out.extend_from_slice(&now.to_le_bytes());
            Some(out)
        }
        (Core::Gearboy, Clock::Mbc3(r)) => {
            let days = r[3] as u32 | (r[4] as u32 & 1) << 8;
            let regs = [r[0] as u32, r[1] as u32, r[2] as u32, days, r[4] as u32 & 0xC1];
            let mut out = Vec::with_capacity(48);
            for v in regs.iter().chain(&regs) {
                out.extend_from_slice(&v.to_le_bytes());
            }
            // A signed 32-bit time: right until 2038.
            out.extend_from_slice(&(now as u32).to_le_bytes());
            out.extend_from_slice(&[0; 4]);
            Some(out)
        }
        _ => None,
    }
}

/// The clock in `core`'s `rtc`, and the UNIX time it held then. `None` if
/// `rtc` isn't what `core` writes for a clock like `ours`. `written` is when
/// the file was written, if known.
fn clock_from_core(core: Core, ours: Clock, rtc: &[u8], written: Option<u64>, now: u64) -> Option<(Clock, u64)> {
    match (core, ours) {
        (Core::Gambatte, Clock::Mbc3(_)) if rtc.len() == 8 => {
            Some((Clock::Mbc3(mbc3_from_seconds(now.saturating_sub(u64_at(rtc, 0)))), now))
        }
        (Core::Gambatte, Clock::Huc3 { .. }) if rtc.len() == 8 => {
            let secs = now.saturating_sub(u64_at(rtc, 0));
            Some((Clock::Huc3 { minutes: (secs / 60 % 1440) as u32, days: (secs / 86_400) as u32 }, now))
        }
        (Core::SameBoy, Clock::Mbc3(_)) if rtc.len() >= 24 => {
            Some((Clock::Mbc3(rtc[..5].try_into().unwrap()), u64_at(rtc, 16)))
        }
        (Core::Mgba, Clock::Mbc3(_)) if rtc.len() >= 44 => {
            let latched = [5, 6, 7, 8, 9].map(|i| u32_at(rtc, i * 4) as u8);
            let at = if rtc.len() >= 48 { u64_at(rtc, 40) } else { u32_at(rtc, 40) as u64 };
            Some((Clock::Mbc3(latched), at))
        }
        (Core::Gearboy, Clock::Mbc3(_)) if rtc.len() >= 44 => {
            let days = u32_at(rtc, 12);
            let control = u32_at(rtc, 16) as u8;
            let regs = [u32_at(rtc, 0) as u8, u32_at(rtc, 4) as u8, u32_at(rtc, 8) as u8, days as u8, control & 0xC0 | (days >> 8 & 1) as u8];
            // Gearboy's clock runs only while Gearboy does, and its time
            // field stays as it found it: the registers are the time when
            // the file was written.
            Some((Clock::Mbc3(regs), written.unwrap_or(now)))
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A 32 KB MBC3 cart with a clock, like Pokémon Crystal; `kind` 0x10
    /// (clock, RAM and battery), 0x13 (no clock) or 0xFE (HuC-3).
    fn rom(kind: u8) -> Vec<u8> {
        let mut rom = vec![0; 0x8000 * 4];
        rom[0x147] = kind;
        rom[0x148] = 2;
        rom[0x149] = 3;
        rom
    }

    const NOW: u64 = 1_900_000_000;

    fn sav_with_clock(regs: [u8; 5]) -> Vec<u8> {
        let mut cart = Cartridge::from_bytes(rom(0x10)).unwrap();
        cart.ram_mut()[0] = 0x42;
        cart.ram_mut()[0x7FFF] = 0x24;
        cart.set_clock(Clock::Mbc3(regs), crate::cartridge::unix_now());
        cart.battery_data().unwrap()
    }

    fn clock_of(sav: &[u8]) -> [u8; 5] {
        let mut cart = Cartridge::from_bytes(rom(0x10)).unwrap();
        cart.load_battery_data(sav).unwrap();
        match cart.clock() {
            Some(Clock::Mbc3(r)) => r,
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn every_core_round_trips_the_ram_and_clock() {
        // 3 days, 5:06:07, with day bit 8 set.
        let regs = [7, 6, 5, 3, 1];
        let sav = sav_with_clock(regs);
        for core in Core::ALL {
            let now = crate::cartridge::unix_now();
            let (save, notes) = export(rom(0x10), &sav, core, now).unwrap();
            assert!(notes.is_empty(), "{core:?}: {notes:?}");
            assert_eq!(save.srm.len(), 0x8000);
            assert_eq!((save.srm[0], save.srm[0x7FFF]), (0x42, 0x24));
            let rtc = save.rtc.as_ref().expect("a clock file");
            assert!(Core::by_clock_size(rtc.len()).contains(&core), "{core:?}: {} bytes", rtc.len());
            let (back, notes) = import(rom(0x10), &save, core, now).unwrap();
            assert!(notes.is_empty(), "{core:?}: {notes:?}");
            assert_eq!(&back[..0x8000], &sav[..0x8000], "{core:?}");
            // A second may tick by between the two reads of the time.
            let got = clock_of(&back);
            assert!(got == regs || got == [8, 6, 5, 3, 1], "{core:?}: {got:?}");
        }
    }

    #[test]
    fn a_clock_from_a_core_catches_up_on_the_time_since() {
        let now = crate::cartridge::unix_now();
        let regs = [0, 0, 10, 0, 0];
        let sav = sav_with_clock(regs);
        // The game was saved in the core two hours ago.
        for core in Core::ALL {
            let (save, _) = export(rom(0x10), &sav, core, now - 2 * 3600).unwrap();
            let (back, _) = import(rom(0x10), &save, core, now).unwrap();
            assert_eq!(clock_of(&back)[2], 12, "{core:?}");
        }
    }

    #[test]
    fn mgba_carries_on_from_the_latched_registers() {
        let mut rtc = Vec::new();
        // Current 12:00 at save time; latched 10:00 at the time written.
        for v in [0u32, 0, 12, 0, 0, 0, 0, 10, 0, 0] {
            rtc.extend_from_slice(&v.to_le_bytes());
        }
        rtc.extend_from_slice(&(NOW - 3600).to_le_bytes());
        let (clock, at) = clock_from_core(Core::Mgba, Clock::Mbc3([0; 5]), &rtc, None, NOW).unwrap();
        assert_eq!((clock, at), (Clock::Mbc3([0, 0, 10, 0, 0]), NOW - 3600));
        // A 44-byte block, with a 32-bit time.
        let (_, at) = clock_from_core(Core::Mgba, Clock::Mbc3([0; 5]), &rtc[..44], None, NOW).unwrap();
        assert_eq!(at, NOW - 3600);
    }

    #[test]
    fn gearboy_keeps_the_whole_day_count_and_flags() {
        let mut notes = Vec::new();
        // Day 300 (bit 8 set), stopped, carry set.
        let rtc = clock_to_core(Core::Gearboy, Clock::Mbc3([1, 2, 3, 44, 0xC1]), NOW, &mut notes).unwrap();
        assert_eq!(rtc.len(), 48);
        assert_eq!(u32_at(&rtc, 12), 300);
        assert_eq!(u32_at(&rtc, 16), 0xC1);
        assert_eq!(u32_at(&rtc, 40), NOW as u32);
        let (clock, _) = clock_from_core(Core::Gearboy, Clock::Mbc3([0; 5]), &rtc, None, NOW).unwrap();
        assert_eq!(clock, Clock::Mbc3([1, 2, 3, 44, 0xC1]));
    }

    #[test]
    fn gearboy_counts_from_when_its_file_was_written() {
        // As Gearboy left Crystal's clock: sent at 0:25:37 with its time
        // field T, run 30 seconds to 0:26:07 and saved, the field still T.
        let t = NOW - 600;
        let mut rtc = Vec::new();
        for v in [7u32, 26, 0, 0, 0, 37, 25, 0, 0, 0, t as u32, 0] {
            rtc.extend_from_slice(&v.to_le_bytes());
        }
        let written = t + 31;
        let (clock, at) = clock_from_core(Core::Gearboy, Clock::Mbc3([0; 5]), &rtc, Some(written), NOW).unwrap();
        assert_eq!((clock, at), (Clock::Mbc3([7, 26, 0, 0, 0]), written));
        // Not knowing when, the registers are taken as now.
        let (_, at) = clock_from_core(Core::Gearboy, Clock::Mbc3([0; 5]), &rtc, None, NOW).unwrap();
        assert_eq!(at, NOW);
    }

    #[test]
    fn gambatte_keeps_when_the_clock_read_zero() {
        let mut notes = Vec::new();
        let rtc = clock_to_core(Core::Gambatte, Clock::Mbc3([30, 0, 1, 2, 0]), NOW, &mut notes).unwrap();
        assert_eq!(u64_at(&rtc, 0), NOW - (30 + 3600 + 2 * 86_400));
        assert!(notes.is_empty());
        let (clock, at) = clock_from_core(Core::Gambatte, Clock::Mbc3([0; 5]), &rtc, None, NOW + 60).unwrap();
        assert_eq!((clock, at), (Clock::Mbc3([30, 1, 1, 2, 0]), NOW + 60));
        // A stopped clock, or one past day 511, can't be kept there.
        clock_to_core(Core::Gambatte, Clock::Mbc3([0, 0, 0, 0, 0xC0]), NOW, &mut notes);
        assert_eq!(notes.len(), 2);
        // Over 511 days: the carry flag, as the cart sets it.
        let rtc = (NOW - 600 * 86_400).to_le_bytes();
        let (clock, _) = clock_from_core(Core::Gambatte, Clock::Mbc3([0; 5]), &rtc, None, NOW).unwrap();
        assert_eq!(clock, Clock::Mbc3([0, 0, 0, (600 - 512) as u8, 0x80]));
    }

    #[test]
    fn sameboy_layout() {
        let mut notes = Vec::new();
        let rtc = clock_to_core(Core::SameBoy, Clock::Mbc3([1, 2, 3, 4, 0x41]), NOW, &mut notes).unwrap();
        assert_eq!(rtc.len(), 32);
        assert_eq!(&rtc[..10], &[1, 2, 3, 4, 0x41, 1, 2, 3, 4, 0x41]);
        assert_eq!(u64_at(&rtc, 16), NOW);
    }

    #[test]
    fn huc3_clocks_go_to_gambatte_only() {
        let mut cart = Cartridge::from_bytes(rom(0xFE)).unwrap();
        cart.set_clock(Clock::Huc3 { minutes: 90, days: 3 }, crate::cartridge::unix_now());
        let sav = cart.battery_data().unwrap();
        let now = crate::cartridge::unix_now();
        let (save, notes) = export(rom(0xFE), &sav, Core::Gambatte, now).unwrap();
        assert!(notes.is_empty(), "{notes:?}");
        assert_eq!(u64_at(save.rtc.as_ref().unwrap(), 0), now - 90 * 60 - 3 * 86_400);
        let (back, _) = import(rom(0xFE), &save, Core::Gambatte, now).unwrap();
        let mut again = Cartridge::from_bytes(rom(0xFE)).unwrap();
        again.load_battery_data(&back).unwrap();
        assert_eq!(again.clock(), Some(Clock::Huc3 { minutes: 90, days: 3 }));

        let (save, notes) = export(rom(0xFE), &sav, Core::Mgba, now).unwrap();
        assert_eq!(save.rtc, None);
        assert_eq!(notes.len(), 1, "{notes:?}");
    }

    #[test]
    fn saves_without_a_clock_are_just_the_ram() {
        let mut cart = Cartridge::from_bytes(rom(0x13)).unwrap();
        cart.ram_mut()[5] = 9;
        let sav = cart.battery_data().unwrap();
        let (save, notes) = export(rom(0x13), &sav, Core::SameBoy, NOW).unwrap();
        assert_eq!((save.srm.as_slice(), save.rtc.as_ref(), notes.len()), (sav.as_slice(), None, 0));
        // A long or short file is cut or filled, as RetroArch does.
        let mut long = save.clone();
        long.srm.extend_from_slice(&[1; 100]);
        assert_eq!(import(rom(0x13), &long, Core::Mgba, NOW).unwrap().0, sav);
        let short = CoreSave { srm: sav[..16].to_vec(), rtc: None, written: None };
        let (back, _) = import(rom(0x13), &short, Core::Mgba, NOW).unwrap();
        assert_eq!((back[5], back[16], back.len()), (9, 0xFF, sav.len()));
        // A game with no battery has nothing to move.
        assert!(export(rom(0x01), &sav, Core::Mgba, NOW).is_err());
    }
}
