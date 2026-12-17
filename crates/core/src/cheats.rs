//! Cheats every system has: RAM patches written as `C123=05`, an address
//! and the bytes to keep there, through the system's memory regions.
//!
//! Codes in a console's own formats (Game Genie, GameShark) belong to the
//! system: see [`System::check_cheat`] and [`System::set_cheats`].

use crate::System;

/// A code format a system reads, for the screen that asks for one.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CheatFormat {
    /// e.g. `"Game Genie"`.
    pub name: &'static str,
    /// What one looks like, e.g. `"ABC-DEF-GHI"`.
    pub example: &'static str,
}

/// Bytes kept at a guest address, rewritten every frame.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RamPatch {
    pub addr: u64,
    pub bytes: Vec<u8>,
}

impl RamPatch {
    /// Read `C123=05` or `C123=05FF`. `None` if it isn't this format.
    pub fn parse(code: &str) -> Option<Result<Self, String>> {
        let (addr, bytes) = code.split_once('=')?;
        let parse = || {
            let addr = u64::from_str_radix(addr.trim().trim_start_matches('$'), 16).ok()?;
            let hex = bytes.trim();
            if hex.is_empty() || hex.len() % 2 != 0 || !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
                return None;
            }
            let bytes = (0..hex.len()).step_by(2).map(|i| u8::from_str_radix(&hex[i..i + 2], 16).ok());
            Some(Self { addr, bytes: bytes.collect::<Option<_>>()? })
        };
        Some(parse().ok_or_else(|| "A memory cheat is an address and its value, like C123=05".into()))
    }

    /// Where it goes: the region and the offset in it.
    pub fn place(&self, system: &dyn System) -> Option<(&'static str, usize)> {
        system.memory_regions().iter().filter(|r| r.writable).find_map(|r| {
            let offset = usize::try_from(self.addr.checked_sub(r.guest_base)?).ok()?;
            (offset.checked_add(self.bytes.len())? <= r.size).then_some((r.id, offset))
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ram_patches_parse() {
        assert_eq!(RamPatch::parse("C123=05"), Some(Ok(RamPatch { addr: 0xC123, bytes: vec![5] })));
        assert_eq!(RamPatch::parse(" $c123 = 05ff "), Some(Ok(RamPatch { addr: 0xC123, bytes: vec![5, 0xFF] })));
        assert!(RamPatch::parse("010238CD").is_none(), "another format");
        for bad in ["C123=", "C123=5", "=05", "C123=+5", "xyz=05"] {
            assert!(RamPatch::parse(bad).unwrap().is_err(), "{bad:?}");
        }
    }
}
