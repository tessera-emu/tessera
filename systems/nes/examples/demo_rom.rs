//! Writes a small NROM test cartridge of Tessera's own, for trying the NES
//! in the app without anyone else's game:
//!
//!     cargo run -p tessera-nes --example demo_rom -- test-roms/nes/tessera-demo.nes
//!
//! A tiled, colored background; a sprite the D-pad moves; A beeps (pulse
//! 1); Start counts presses in battery RAM at 0x6000, whose low bits pick
//! the background palette, so a battery save shows on screen.

use std::collections::HashMap;

/// Just enough of an assembler: bytes, labels, and fix-ups for branches
/// and absolute addresses.
struct Asm {
    origin: u16,
    code: Vec<u8>,
    labels: HashMap<&'static str, u16>,
    branches: Vec<(usize, &'static str)>,
    absolutes: Vec<(usize, &'static str)>,
}

impl Asm {
    fn new(origin: u16) -> Self {
        Self {
            origin,
            code: Vec::new(),
            labels: HashMap::new(),
            branches: Vec::new(),
            absolutes: Vec::new(),
        }
    }

    fn here(&self) -> u16 {
        self.origin + self.code.len() as u16
    }

    fn label(&mut self, name: &'static str) {
        self.labels.insert(name, self.here());
    }

    fn op(&mut self, bytes: &[u8]) {
        self.code.extend_from_slice(bytes);
    }

    /// An instruction with a 16-bit address.
    fn abs(&mut self, opcode: u8, addr: u16) {
        self.op(&[opcode, addr as u8, (addr >> 8) as u8]);
    }

    fn abs_label(&mut self, opcode: u8, label: &'static str) {
        self.code.push(opcode);
        self.absolutes.push((self.code.len(), label));
        self.code.extend_from_slice(&[0, 0]);
    }

    fn branch(&mut self, opcode: u8, label: &'static str) {
        self.code.push(opcode);
        self.branches.push((self.code.len(), label));
        self.code.push(0);
    }

    fn finish(mut self) -> (Vec<u8>, HashMap<&'static str, u16>) {
        for (at, label) in &self.branches {
            let target = self.labels[label] as i32;
            let next = (self.origin as usize + at + 1) as i32;
            let offset = target - next;
            assert!((-128..=127).contains(&offset), "branch to {label} too far");
            self.code[*at] = offset as i8 as u8;
        }
        for (at, label) in &self.absolutes {
            let addr = self.labels[label];
            self.code[*at] = addr as u8;
            self.code[at + 1] = (addr >> 8) as u8;
        }
        (self.code, self.labels)
    }
}

const LDA_IMM: u8 = 0xA9;
const LDA_ABS: u8 = 0xAD;
const LDA_ZP: u8 = 0xA5;
const STA_ABS: u8 = 0x8D;
const STA_ZP: u8 = 0x85;
const BIT_ABS: u8 = 0x2C;
const BPL: u8 = 0x10;
const BNE: u8 = 0xD0;
const BEQ: u8 = 0xF0;
const JMP: u8 = 0x4C;

fn program() -> (Vec<u8>, HashMap<&'static str, u16>) {
    let mut a = Asm::new(0xC000);
    a.label("reset");
    a.op(&[0x78, 0xD8, 0xA2, 0xFF, 0x9A]); // SEI CLD LDX #$FF TXS
    a.op(&[LDA_IMM, 0x40]);
    a.abs(STA_ABS, 0x4017); // no frame IRQ
    a.op(&[LDA_IMM, 0x00]);
    a.abs(STA_ABS, 0x2000);
    a.abs(STA_ABS, 0x2001);
    for wait in ["vblank1", "vblank2"] {
        a.label(wait);
        a.abs(BIT_ABS, 0x2002);
        a.branch(BPL, wait);
    }
    // Background: four stripes of tiles 0-3, attributes too, 1 KiB.
    a.op(&[LDA_IMM, 0x20]);
    a.abs(STA_ABS, 0x2006);
    a.op(&[LDA_IMM, 0x00]);
    a.abs(STA_ABS, 0x2006);
    a.op(&[0xA0, 0x04, 0xA2, 0x00]); // LDY #4 LDX #0
    a.label("fill");
    a.op(&[0x8A, 0x4A, 0x4A, 0x29, 0x03]); // TXA LSR LSR AND #3
    a.abs(STA_ABS, 0x2007);
    a.op(&[0xE8]); // INX
    a.branch(BNE, "fill");
    a.op(&[0x88]); // DEY
    a.branch(BNE, "fill");
    // The sprite starts in the middle.
    a.op(&[LDA_IMM, 124, STA_ZP, 0x00, LDA_IMM, 112, STA_ZP, 0x01]);
    a.op(&[LDA_IMM, 0x80]);
    a.abs(STA_ABS, 0x2000); // NMI on
    a.op(&[LDA_IMM, 0x1E]);
    a.abs(STA_ABS, 0x2001); // background and sprites
    a.label("forever");
    a.abs_label(JMP, "forever");

    a.label("nmi");
    // Palette: the background's from the counter's low two bits.
    a.op(&[LDA_IMM, 0x3F]);
    a.abs(STA_ABS, 0x2006);
    a.op(&[LDA_IMM, 0x00]);
    a.abs(STA_ABS, 0x2006);
    a.abs(LDA_ABS, 0x6000);
    a.op(&[0x29, 0x03, 0x0A, 0x0A, 0x0A, 0x0A, 0xAA]); // AND #3, ASL x4, TAX
    a.op(&[0xA0, 0x10]); // LDY #16
    a.label("palette");
    a.abs_label(0xBD, "palettes"); // LDA palettes,X
    a.abs(STA_ABS, 0x2007);
    a.op(&[0xE8, 0x88]); // INX DEY
    a.branch(BNE, "palette");
    // Sprite palette 0.
    for v in [0x0F, 0x16, 0x27, 0x30] {
        a.op(&[LDA_IMM, v]);
        a.abs(STA_ABS, 0x2007);
    }
    // The sprite, through OAM DMA from 0x0200.
    a.op(&[LDA_ZP, 0x01]);
    a.abs(STA_ABS, 0x0200);
    a.op(&[LDA_IMM, 0x04]);
    a.abs(STA_ABS, 0x0201);
    a.op(&[LDA_IMM, 0x00]);
    a.abs(STA_ABS, 0x0202);
    a.op(&[LDA_ZP, 0x00]);
    a.abs(STA_ABS, 0x0203);
    a.op(&[LDA_IMM, 0x00]);
    a.abs(STA_ABS, 0x2003);
    a.op(&[LDA_IMM, 0x02]);
    a.abs(STA_ABS, 0x4014);
    a.op(&[LDA_IMM, 0x00]);
    a.abs(STA_ABS, 0x2005);
    a.abs(STA_ABS, 0x2005);
    // The 0x2006 writes left nametable 3 in t; back to 0.
    a.op(&[LDA_IMM, 0x80]);
    a.abs(STA_ABS, 0x2000);
    // The pad, A in bit 7 down to Right in bit 0; last frame's in 0x03.
    a.op(&[LDA_ZP, 0x02, STA_ZP, 0x03]);
    a.op(&[LDA_IMM, 0x01]);
    a.abs(STA_ABS, 0x4016);
    a.op(&[LDA_IMM, 0x00]);
    a.abs(STA_ABS, 0x4016);
    a.op(&[0xA2, 0x08]); // LDX #8
    a.label("read");
    a.abs(LDA_ABS, 0x4016);
    a.op(&[0x4A, 0x26, 0x02, 0xCA]); // LSR, ROL $02, DEX
    a.branch(BNE, "read");
    for (bit, op, zp, skip) in [
        (0x01, 0xE6, 0x00, "right"),
        (0x02, 0xC6, 0x00, "left"),
        (0x04, 0xE6, 0x01, "down"),
        (0x08, 0xC6, 0x01, "up"),
    ] {
        a.op(&[LDA_ZP, 0x02, 0x29, bit]);
        a.branch(BEQ, skip);
        a.op(&[op, zp]); // INC or DEC
        a.label(skip);
    }
    // A: a short beep.
    a.op(&[LDA_ZP, 0x02, 0x29, 0x80]);
    a.branch(BEQ, "no_a");
    a.op(&[LDA_IMM, 0x01]);
    a.abs(STA_ABS, 0x4015);
    a.op(&[LDA_IMM, 0x9F]);
    a.abs(STA_ABS, 0x4000);
    a.op(&[LDA_IMM, 0xFD]);
    a.abs(STA_ABS, 0x4002);
    a.op(&[LDA_IMM, 0x00]);
    a.abs(STA_ABS, 0x4003);
    a.label("no_a");
    // Start, newly pressed: count it in battery RAM.
    a.op(&[LDA_ZP, 0x03, 0x29, 0x10]);
    a.branch(BNE, "no_start");
    a.op(&[LDA_ZP, 0x02, 0x29, 0x10]);
    a.branch(BEQ, "no_start");
    a.abs(0xEE, 0x6000); // INC $6000
    a.label("no_start");
    a.op(&[0x40]); // RTI

    a.label("palettes");
    for set in [
        [0x0F, 0x11, 0x21, 0x31],
        [0x0F, 0x16, 0x26, 0x36],
        [0x0F, 0x19, 0x29, 0x39],
        [0x0F, 0x14, 0x24, 0x34],
    ] {
        // Four background palettes, each from the set, shifted.
        for p in 0..4 {
            a.op(&[
                set[0],
                set[1 + p % 3],
                set[1 + (p + 1) % 3],
                set[1 + (p + 2) % 3],
            ]);
        }
    }
    a.finish()
}

fn chr() -> Vec<u8> {
    let mut chr = vec![0u8; 0x2000];
    let mut tile = |n: usize, lo: [u8; 8], hi: [u8; 8]| {
        chr[n * 16..n * 16 + 8].copy_from_slice(&lo);
        chr[n * 16 + 8..n * 16 + 16].copy_from_slice(&hi);
    };
    tile(0, [0; 8], [0; 8]);
    tile(1, [0xFF; 8], [0; 8]);
    tile(
        2,
        [0xAA, 0x55, 0xAA, 0x55, 0xAA, 0x55, 0xAA, 0x55],
        [0xFF; 8],
    );
    tile(
        3,
        [0xF0, 0xF0, 0xF0, 0xF0, 0x0F, 0x0F, 0x0F, 0x0F],
        [0xFF, 0x81, 0x81, 0x81, 0x81, 0x81, 0x81, 0xFF],
    );
    // The sprite: a face, colors 1 to 3.
    tile(
        4,
        [0x3C, 0x42, 0xA5, 0x81, 0xA5, 0x99, 0x42, 0x3C],
        [0x3C, 0x7E, 0xFF, 0xFF, 0xFF, 0xFF, 0x7E, 0x3C],
    );
    chr
}

fn main() {
    let out = std::env::args()
        .nth(1)
        .unwrap_or_else(|| "tessera-demo.nes".into());
    let (code, labels) = program();
    let mut prg = vec![0xEA; 0x4000];
    prg[..code.len()].copy_from_slice(&code);
    let vectors = [labels["nmi"], labels["reset"], labels["reset"]];
    for (i, v) in vectors.iter().enumerate() {
        prg[0x3FFA + i * 2..][..2].copy_from_slice(&v.to_le_bytes());
    }
    // iNES: one 16 KiB PRG bank, one 8 KiB CHR bank, NROM, battery.
    let mut rom = vec![
        b'N', b'E', b'S', 0x1A, 1, 1, 0x02, 0, 0, 0, 0, 0, 0, 0, 0, 0,
    ];
    rom.extend(prg);
    rom.extend(chr());
    std::fs::write(&out, rom).expect("write the ROM");
    println!("wrote {out} ({} bytes of code)", code.len());
}
