//! CPU front ends shared across systems.
//!
//! Each family is implemented once and reused by every console that has it:
//!
//! | Module    | Used by                                         | Status  |
//! |-----------|-------------------------------------------------|---------|
//! | `sm83`    | Game Boy / Game Boy Color                       | started |
//! | `mos6502` | NES                                             | started |
//! | `huc6280` | PC Engine / TurboGrafx-16                       | started |
//! | `wdc65816`| SNES, and the SA-1 in some of its cartridges    | started |
//! | `spc700`  | SNES (its sound unit)                           | started |
//! | `z80`     | Genesis (its sound); later the Master System    | started |
//! | `m68k`    | Genesis, Saturn (sub), Neo Geo                  | started |
//! | `mips`    | PS1 (R3000A); later N64, PS2 (EE + IOP), PSP    | started |
//! | `arm7tdmi`| GBA; later the DS (its second CPU)              | started |
//! | `sh2`     | 32X; later the Saturn, and Dreamcast (SH-4)     | started |
//! | `sh7604`  | 32X; later the Saturn (the SH-2's own chip)     | started |
//! | `ppc`     | GameCube, Wii, Wii U, Xbox 360, PS3 PPU         | planned |
//! | `x86`     | Original Xbox                                   | planned |
//!
//! Older CPUs run as interpreters. From PS1 onward, front ends will also
//! lower guest code into the shared IR in `tessera-jit` for recompilation.

pub mod arm7tdmi;
pub mod huc6280;
pub mod m68k;
pub mod mips;
pub mod mos6502;
pub mod sh2;
pub mod sh7604;
pub mod sm83;
pub mod spc700;
pub mod wdc65816;
pub mod z80;
