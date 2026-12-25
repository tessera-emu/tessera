//! The Super Game Boy: what its Super Nintendo side does with a Game Boy
//! game, done directly rather than by running the console. Games send it
//! commands through the joypad register, in packets of 16 bytes a bit at a
//! time, and pictures of data through the screen: palettes for the four
//! shades, which palette each 8x8 cell of the screen takes, and a border
//! around it. Behavior follows Pan Docs and SameBoy's `Core/sgb.c`.
//!
//! Not done: the Super Nintendo's sound effects, the code and data some
//! games upload to it, and the built-in borders (its ROM has them).

use tessera_core::{Framebuffer, StateError, StateReader, StateWriter};

use crate::cartridge::Cartridge;
use crate::{SCREEN_H, SCREEN_W};

/// The picture with a border, and where the game's screen is in it.
const BORDER_W: u32 = 256;
const BORDER_H: u32 = 224;
const GAME_X: u32 = 48;
const GAME_Y: u32 = 40;

const PIXELS: usize = (SCREEN_W * SCREEN_H) as usize;
/// The screen in 8x8 cells, which the attribute map gives palettes.
const CELLS_W: usize = 20;
const CELLS_H: usize = 18;
/// An attribute file:        self.players = r.u8()?.clamp(1, 4);bits for each cell.
const ATTR_FILE: usize = CELLS_W * CELLS_H / 4;
const ATTR_FILES: usize = 45;

const PACKET: usize = 16;
/// A command is up to 7 packets.
const MAX_COMMAND: usize = 7 * PACKET;

/// Frames from a data transfer's command until the picture is read.
const TRANSFER_FRAMES: u8 = 3;
/// Frames a new border takes to show (SameBoy's measurement), and within
/// them, where the old one starts fading out and the new one fading in.
const BORDER_FRAMES: u8 = 105;
const FADE_OUT: u8 = 64;
const FADE_IN: u8 = 32;

/// The palettes the Super Game Boy has built in (1-A to 4-H), as BGR555.
const PALETTES: [[u16; 4]; 32] = [
    [0x67BF, 0x265B, 0x10B5, 0x2866], // 1-A, the default
    [0x637B, 0x3AD9, 0x0956, 0x0000],
    [0x7F1F, 0x2A7D, 0x30F3, 0x4CE7],
    [0x57FF, 0x2618, 0x001F, 0x006A],
    [0x5B7F, 0x3F0F, 0x222D, 0x10EB],
    [0x7FBB, 0x2A3C, 0x0015, 0x0900],
    [0x2800, 0x7680, 0x01EF, 0x2FFF],
    [0x73BF, 0x46FF, 0x0110, 0x0066],
    [0x533E, 0x2638, 0x01E5, 0x0000], // 2-A
    [0x7FFF, 0x2BBF, 0x00DF, 0x2C0A],
    [0x7F1F, 0x463D, 0x74CF, 0x4CA5],
    [0x53FF, 0x03E0, 0x00DF, 0x2800],
    [0x433F, 0x72D2, 0x3045, 0x0822],
    [0x7FFA, 0x2A5F, 0x0014, 0x0003],
    [0x1EED, 0x215C, 0x42FC, 0x0060],
    [0x7FFF, 0x5EF7, 0x39CE, 0x0000],
    [0x4F5F, 0x630E, 0x159F, 0x3126], // 3-A
    [0x637B, 0x121C, 0x0140, 0x0840],
    [0x66BC, 0x3FFF, 0x7EE0, 0x2C84],
    [0x5FFE, 0x3EBC, 0x0321, 0x0000],
    [0x63FF, 0x36DC, 0x11F6, 0x392A],
    [0x65EF, 0x7DBF, 0x035F, 0x2108],
    [0x2B6C, 0x7FFF, 0x1CD9, 0x0007],
    [0x53FC, 0x1F2F, 0x0E29, 0x0061],
    [0x36BE, 0x7EAF, 0x681A, 0x3C00], // 4-A
    [0x7BBE, 0x329D, 0x1DE8, 0x0423],
    [0x739F, 0x6A9B, 0x7293, 0x0001],
    [0x5FFF, 0x6732, 0x3DA9, 0x2481],
    [0x577F, 0x3EBC, 0x456F, 0x1880],
    [0x6B57, 0x6E1B, 0x5010, 0x0007],
    [0x0F96, 0x2C97, 0x0045, 0x3200],
    [0x67FF, 0x2F17, 0x2230, 0x1548],
];

/// Nintendo's earlier games, by title, and the built-in palette (from 1)
/// each gets.
const GAME_PALETTES: [(&str, usize); 26] = [
    ("ZELDA", 5),
    ("SUPER MARIOLAND", 6),
    ("MARIOLAND2", 0x14),
    ("SUPERMARIOLAND3", 2),
    ("KIRBY DREAM LAND", 0xB),
    ("HOSHINOKA-BI", 0xB),
    ("KIRBY'S PINBALL", 3),
    ("YOSSY NO TAMAGO", 0xC),
    ("MARIO & YOSHI", 0xC),
    ("YOSSY NO COOKIE", 4),
    ("YOSHI'S COOKIE", 4),
    ("DR.MARIO", 0x12),
    ("TETRIS", 0x11),
    ("YAKUMAN", 0x13),
    ("METROID2", 0x1F),
    ("KAERUNOTAMENI", 9),
    ("GOLF", 0x18),
    ("ALLEY WAY", 0x16),
    ("BASEBALL", 0xF),
    ("TENNIS", 0x17),
    ("F1RACE", 0x1E),
    ("KID ICARUS", 0xE),
    ("QIX", 0x19),
    ("SOLARSTRIKER", 7),
    ("X", 0x1C),
    ("GBWARS", 0x15),
];

/// What a data transfer through the screen carries.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Transfer {
    LowTiles,
    HighTiles,
    Border,
    Palettes,
    Attributes,
}

const TRANSFERS: [Transfer; 5] = [Transfer::LowTiles, Transfer::HighTiles, Transfer::Border, Transfer::Palettes, Transfer::Attributes];

/// A border: 256 tiles of 4 bits a pixel, a 32x32 map of them (28 rows
/// show), and four palettes of 16 colors.
#[derive(Clone)]
struct Border {
    tiles: Box<[u8; 0x2000]>,
    /// The map (0x800 bytes), then the palettes (0x80), little-endian.
    map: Box<[u8; 0x880]>,
}

impl Border {
    fn new() -> Self {
        Self { tiles: Box::new([0; 0x2000]), map: Box::new([0; 0x880]) }
    }

    fn word(&self, at: usize) -> u16 {
        u16::from_le_bytes([self.map[at], self.map[at + 1]])
    }
}

pub struct Sgb {
    /// The game says it supports the Super Game Boy, so its commands count.
    enabled: bool,
    command: [u8; MAX_COMMAND],
    /// Bits of the command received.
    bits: usize,
    /// Both select lines have been high since the last bit: ready for one.
    ready: bool,
    /// A packet's 128 bits are in; its stop bit is next.
    stop_next: bool,
    /// Joypads in use (1, 2 or 4; see MLT_REQ), and the one being read.
    players: u8,
    player: u8,
    /// The four screen palettes, as BGR555.
    palettes: [u16; 16],
    attributes: [u8; CELLS_W * CELLS_H],
    /// The 512 palettes and 45 attribute files games transfer.
    stored_palettes: Box<[u8; 0x1000]>,
    attribute_files: Box<[u8; 0xFE0]>,
    transfer: Option<Transfer>,
    transfer_in: u8,
    /// MASK_EN: 0 shows the screen, 1 freezes it, 2 is black, 3 color 0.
    mask: u8,
    border: Border,
    pending: Border,
    /// A border has arrived, so the picture has one.
    has_border: bool,
    /// Frames left until a new border shows in full.
    border_in: u8,
    /// The shades on show, kept while the screen is frozen or off.
    shades: Box<[u8; PIXELS]>,
    frame: Framebuffer,
    /// The backdrop color the border in `frame` was drawn on, or `None` if
    /// it has to be drawn.
    drawn_on: Option<[u8; 4]>,
    /// Where the border covers the screen.
    covered: Box<[bool; PIXELS]>,
}

/// The counter and dot where the Super Game Boy 2's boot ROM starts the
/// game, on line 153. It sends the header to the Super Nintendo, a 0 bit
/// taking an M-cycle longer than a 1, then waits for VBlank in a loop of 8
/// M-cycles: so it ends on one of 8, by how many bits were set.
pub fn hand_off(cart: Option<&Cartridge>) -> (u16, u8, u32) {
    let mut ones = 0;
    for packet in 0..6u16 {
        let mut sum = 0u8;
        for i in 0..14 {
            let a = 0x104 + packet * 14 + i;
            let byte = if a < 0x150 { cart.map_or(0xFF, |c| c.read(a)) } else { 0 };
            sum = sum.wrapping_add(byte);
            ones += byte.count_ones();
        }
        ones += sum.count_ones() + (0xF1 + packet as u8 * 2).count_ones();
    }
    let late = 4 * (HAND_OFF_ONES.wrapping_sub(ones) % 8);
    (0xD844 + late as u16, 153, 139 + late)
}

/// The six packets of the header as the boot ROM builds them at 0xC000,
/// where they stay: a command byte, the sum of the 14 bytes that follow, and
/// those bytes of the header from 0x104 on (zeros past 0x14F).
pub fn header_packets(cart: Option<&Cartridge>) -> [u8; 0x60] {
    let mut out = [0; 0x60];
    for (p, packet) in out.as_chunks_mut::<16>().0.iter_mut().enumerate() {
        packet[0] = 0xF1 + p as u8 * 2;
        for i in 0..14 {
            let a = 0x104 + (p * 14 + i) as u16;
            packet[2 + i] = if a < 0x150 { cart.map_or(0xFF, |c| c.read(a)) } else { 0 };
            packet[1] = packet[1].wrapping_add(packet[2 + i]);
        }
    }
    out
}

/// The number of set bits (modulo 8) with which the boot ROM ends earliest.
const HAND_OFF_ONES: u32 = 4;

impl Sgb {
    pub fn new(cart: Option<&Cartridge>) -> Self {
        let header = |a: u16| cart.map_or(0, |c| c.read(a));
        // Its flag, with a licensee code that says the header has one.
        let enabled = header(0x146) == 3 && header(0x14B) == 0x33;
        let mut palettes = [0; 16];
        let mut pick = PALETTES[0];
        if !enabled {
            let title: Vec<u8> = (0x134..0x144).map(header).collect();
            let named = |name: &str| title.iter().copied().eq(name.bytes().chain(std::iter::repeat(0)).take(16));
            if let Some((_, n)) = GAME_PALETTES.iter().find(|(name, _)| named(name)) {
                pick = PALETTES[n - 1];
            }
        }
        palettes[..4].copy_from_slice(&pick);
        Self {
            enabled,
            command: [0; MAX_COMMAND],
            bits: 0,
            ready: false,
            stop_next: false,
            players: 1,
            player: 0,
            palettes,
            attributes: [0; CELLS_W * CELLS_H],
            stored_palettes: Box::new([0; 0x1000]),
            attribute_files: Box::new([0; 0xFE0]),
            transfer: None,
            transfer_in: 0,
            mask: 0,
            border: Border::new(),
            pending: Border::new(),
            has_border: false,
            border_in: 0,
            shades: Box::new([0; PIXELS]),
            frame: Framebuffer::new(SCREEN_W, SCREEN_H),
            drawn_on: None,
            covered: Box::new([false; PIXELS]),
        }
    }

    pub fn frame(&self) -> &Framebuffer {
        &self.frame
    }

    /// The joypad being read, from 0.
    pub fn player(&self) -> u8 {
        self.player
    }

    /// A write to the joypad register, whose select bits (4 and 5) were
    /// `old`. A packet is both low to start, then each bit as one of them
    /// low (bit 4 for a 0, bit 5 for a 1) and both high again.
    pub fn joypad_write(&mut self, old: u8, value: u8) {
        if !self.enabled {
            return;
        }
        let (old, new) = (old >> 4 & 3, value >> 4 & 3);
        // With more than one joypad, deselecting the buttons moves on to
        // the next.
        if new & 2 != 0 && old & 2 == 0 && self.players & 1 == 0 {
            self.player = (self.player + 1) & (self.players - 1);
        }
        match (old, new) {
            (0, 3) => self.ready = true,
            (1 | 2, 3) if self.ready => self.receive(old == 1),
            (_, 0) => {
                self.ready = false;
                if !self.bits.is_multiple_of(PACKET * 8) || self.bits == 0 || self.stop_next {
                    self.clear_command();
                }
            }
            _ => {}
        }
    }

    fn clear_command(&mut self) {
        self.command = [0; MAX_COMMAND];
        self.bits = 0;
        self.stop_next = false;
    }

    /// A bit of a packet, or the stop bit after one.
    fn receive(&mut self, bit: bool) {
        if self.stop_next {
            // The boot ROM's packets, with the header (0xF1 to 0xFB), are
            // one long whatever their length bits say.
            let boot = self.command[0] & 0xF1 == 0xF1;
            let packets = if boot { 1 } else { (self.command[0] & 7).max(1) as usize };
            if self.bits == packets * PACKET * 8 {
                if !boot {
                    self.run_command();
                }
                self.clear_command();
            }
            self.ready = false;
            self.stop_next = false;
        } else if self.bits < MAX_COMMAND * 8 {
            self.command[self.bits / 8] |= (bit as u8) << (self.bits & 7);
            self.bits += 1;
            self.stop_next = self.bits.is_multiple_of(PACKET * 8);
        }
    }

    fn run_command(&mut self) {
        let c = self.command;
        if c[0] & 7 == 0 {
            return;
        }
        match c[0] >> 3 {
            0x00 => self.set_palettes(0, 1), // PAL01
            0x01 => self.set_palettes(2, 3), // PAL23
            0x02 => self.set_palettes(0, 3), // PAL03
            0x03 => self.set_palettes(1, 2), // PAL12
            0x04 => self.attribute_blocks(),
            0x05 => self.attribute_lines(),
            0x06 => self.attribute_divide(),
            0x07 => self.attribute_cells(),
            0x0A => {
                // PAL_SET: the four palettes from the 512 stored.
                for p in 0..4 {
                    let n = u16::from_le_bytes([c[1 + p * 2], c[2 + p * 2]]) as usize & 0x1FF;
                    for i in 0..4 {
                        let at = (n * 4 + i) * 2;
                        self.palettes[p * 4 + i] = u16::from_le_bytes([self.stored_palettes[at], self.stored_palettes[at + 1]]);
                    }
                }
                self.share_color_0(self.palettes[0]);
                if c[9] & 0x80 != 0 {
                    self.load_attribute_file(c[9] & 0x3F);
                }
                if c[9] & 0x40 != 0 {
                    self.mask = 0;
                }
            }
            0x0B => self.start_transfer(Transfer::Palettes), // PAL_TRN
            0x11 => {
                // MLT_REQ: 1, 2 or 4 joypads. The invalid 3 moves on a
                // joypad once and then stays.
                self.players = (c[1] & 3) + 1;
                if self.players == 3 {
                    self.player += 1;
                }
                self.player &= self.players - 1;
            }
            0x13 => self.start_transfer(if c[1] & 1 != 0 { Transfer::HighTiles } else { Transfer::LowTiles }), // CHR_TRN
            0x14 => self.start_transfer(Transfer::Border), // PCT_TRN
            0x15 => self.start_transfer(Transfer::Attributes), // ATTR_TRN
            0x16 => {
                // ATTR_SET
                self.load_attribute_file(c[1] & 0x3F);
                if c[1] & 0x40 != 0 {
                    self.mask = 0;
                }
            }
            0x17 => self.mask = c[1] & 3, // MASK_EN
            // Sounds, and code and data for the Super Nintendo.
            _ => {}
        }
    }

    fn start_transfer(&mut self, transfer: Transfer) {
        self.transfer = Some(transfer);
        self.transfer_in = TRANSFER_FRAMES;
    }

    /// Color 0 is the same in all four palettes.
    fn share_color_0(&mut self, color: u16) {
        for p in 0..4 {
            self.palettes[p * 4] = color;
        }
    }

    /// PAL01 and the like: color 0, then colors 1-3 of two palettes.
    fn set_palettes(&mut self, first: usize, second: usize) {
        let color = |i: usize| u16::from_le_bytes([self.command[1 + i * 2], self.command[2 + i * 2]]);
        let colors: [u16; 7] = std::array::from_fn(color);
        self.share_color_0(colors[0]);
        self.palettes[first * 4 + 1..first * 4 + 4].copy_from_slice(&colors[1..4]);
        self.palettes[second * 4 + 1..second * 4 + 4].copy_from_slice(&colors[4..7]);
    }

    fn load_attribute_file(&mut self, n: u8) {
        let n = n as usize;
        if n >= ATTR_FILES {
            return;
        }
        let file = &self.attribute_files[n * ATTR_FILE..][..ATTR_FILE];
        for (i, cell) in self.attributes.iter_mut().enumerate() {
            *cell = file[i / 4] >> (6 - i % 4 * 2) & 3;
        }
    }

    /// ATTR_BLK: palettes for the inside, edge and outside of rectangles.
    fn attribute_blocks(&mut self) {
        let count = self.command[1] as usize;
        if count > 18 {
            return;
        }
        for i in 0..count {
            let d: [u8; 6] = self.command[2 + i * 6..][..6].try_into().unwrap();
            let on = |bit: u8, shift: u8| (d[0] & bit != 0).then_some(d[1] >> shift & 3);
            let (inside, edge, outside) = (on(1, 0), on(2, 2), on(4, 4));
            // The edge goes with the inside or the outside when only that
            // one is set.
            let edge = edge.or(match (inside, outside) {
                (Some(p), None) | (None, Some(p)) => Some(p),
                _ => None,
            });
            let [left, top, right, bottom] = [2, 3, 4, 5].map(|i| d[i] as usize & 0x1F);
            for y in 0..CELLS_H {
                for x in 0..CELLS_W {
                    let palette = if x < left || x > right || y < top || y > bottom {
                        outside
                    } else if x > left && x < right && y > top && y < bottom {
                        inside
                    } else {
                        edge
                    };
                    if let Some(p) = palette {
                        self.attributes[x + y * CELLS_W] = p;
                    }
                }
            }
        }
    }

    /// ATTR_LIN: palettes for whole rows and columns.
    fn attribute_lines(&mut self) {
        let count = self.command[1] as usize;
        if count > MAX_COMMAND - 2 {
            return;
        }
        for i in 0..count {
            let d = self.command[2 + i];
            let (palette, line) = (d >> 5 & 3, (d & 0x1F) as usize);
            if d & 0x80 != 0 && line < CELLS_H {
                self.attributes[line * CELLS_W..][..CELLS_W].fill(palette);
            } else if d & 0x80 == 0 && line < CELLS_W {
                for y in 0..CELLS_H {
                    self.attributes[line + y * CELLS_W] = palette;
                }
            }
        }
    }

    /// ATTR_DIV: palettes for the screen's two sides and the line between.
    fn attribute_divide(&mut self) {
        let (d, line) = (self.command[1], (self.command[2] & 0x1F) as usize);
        for (i, cell) in self.attributes.iter_mut().enumerate() {
            let at = if d & 0x40 != 0 { i / CELLS_W } else { i % CELLS_W };
            *cell = match at.cmp(&line) {
                std::cmp::Ordering::Less => d >> 2 & 3,
                std::cmp::Ordering::Equal => d >> 4 & 3,
                std::cmp::Ordering::Greater => d & 3,
            };
        }
    }

    /// ATTR_CHR: palettes cell by cell, along rows or down columns.
    fn attribute_cells(&mut self) {
        let c = self.command;
        let (mut x, mut y) = (c[1] as usize, c[2] as usize);
        if x >= CELLS_W || y >= CELLS_H {
            return;
        }
        let count = (u16::from_le_bytes([c[3], c[4]]) as usize).min((MAX_COMMAND - 6) * 4);
        for i in 0..count {
            self.attributes[x + y * CELLS_W] = c[6 + i / 4] >> (6 - i % 4 * 2) & 3;
            if c[5] & 1 != 0 {
                y += 1;
                if y == CELLS_H {
                    (x, y) = (x + 1, 0);
                }
            } else {
                x += 1;
                if x == CELLS_W {
                    (x, y) = (0, y + 1);
                }
            }
            if x == CELLS_W || y == CELLS_H {
                break;
            }
        }
    }

    /// A frame has passed: take the PPU's `shades` if it drew one (the
    /// screen was on), do what's due, and draw the picture.
    pub fn end_frame(&mut self, shades: Option<&[u8; PIXELS]>, show_border: bool) {
        if self.transfer_in > 0 {
            self.transfer_in -= 1;
            if self.transfer_in == 0
                && let Some(transfer) = self.transfer.take()
            {
                self.read_transfer(transfer, shades);
            }
        }
        if let Some(shades) = shades
            && self.mask != 1
        {
            *self.shades = *shades;
        }
        if self.border_in > 0 {
            self.border_in -= 1;
            if self.border_in <= FADE_OUT {
                self.drawn_on = None;
            }
            if self.border_in == FADE_IN {
                self.border = self.pending.clone();
                self.has_border = true;
            }
        }
        self.draw(show_border);
    }

    /// Read data off the screen: its tiles in order, as they'd be in VRAM.
    fn read_transfer(&mut self, transfer: Transfer, shades: Option<&[u8; PIXELS]>) {
        let shades = shades.unwrap_or(&self.shades);
        let out: &mut [u8] = match transfer {
            Transfer::LowTiles => &mut self.pending.tiles[..0x1000],
            Transfer::HighTiles => &mut self.pending.tiles[0x1000..],
            Transfer::Border => &mut self.pending.map[..],
            Transfer::Palettes => &mut self.stored_palettes[..],
            Transfer::Attributes => &mut self.attribute_files[..],
        };
        for (i, bytes) in out.as_chunks_mut::<2>().0.iter_mut().enumerate() {
            let (tile, row) = (i / 8, i % 8);
            let at = (tile / CELLS_W * 8 + row) * SCREEN_W as usize + tile % CELLS_W * 8;
            *bytes = [0; 2];
            for &shade in &shades[at..at + 8] {
                bytes[0] = bytes[0] << 1 | shade & 1;
                bytes[1] = bytes[1] << 1 | shade >> 1 & 1;
            }
        }
        if transfer == Transfer::Border {
            self.border_in = BORDER_FRAMES;
        }
    }

    /// Draw the picture: the screen in its colors, in the border if there
    /// is one to show.
    pub fn draw(&mut self, show_border: bool) {
        let bordered = show_border && self.has_border;
        let (w, h) = if bordered { (BORDER_W, BORDER_H) } else { (SCREEN_W, SCREEN_H) };
        if (self.frame.width, self.frame.height) != (w, h) {
            self.frame = Framebuffer::new(w, h);
            self.drawn_on = None;
        }
        let colors = self.palettes.map(|c| rgba(c, 0));
        if bordered && self.drawn_on != Some(colors[0]) {
            self.draw_border(colors[0]);
            self.drawn_on = Some(colors[0]);
        }
        let (left, top) = if bordered { (GAME_X, GAME_Y) } else { (0, 0) };
        for y in 0..SCREEN_H {
            for x in 0..SCREEN_W {
                let i = (x + y * SCREEN_W) as usize;
                // The border's own pixels go over the screen.
                if bordered && self.covered[i] {
                    continue;
                }
                let color = match self.mask {
                    2 => [0, 0, 0, 0xFF],
                    3 => colors[0],
                    _ => {
                        let palette = self.attributes[(x / 8 + y / 8 * CELLS_W as u32) as usize];
                        colors[(palette * 4 + self.shades[i]) as usize]
                    }
                };
                self.frame.set_pixel(left + x, top + y, color);
            }
        }
    }

    fn draw_border(&mut self, backdrop: [u8; 4]) {
        let fade = match self.border_in {
            n if n > FADE_IN && n <= FADE_OUT => FADE_OUT - n,
            n if n <= FADE_IN => n,
            _ => 0,
        };
        let colors: [[u8; 4]; 64] = std::array::from_fn(|i| rgba(self.border.word(0x800 + i * 2), fade as u16));
        for y in 0..BORDER_H {
            for x in 0..BORDER_W {
                let pixel = self.border_pixel(x, y);
                self.frame.set_pixel(x, y, pixel.map_or(backdrop, |i| colors[i]));
                if (GAME_X..GAME_X + SCREEN_W).contains(&x) && (GAME_Y..GAME_Y + SCREEN_H).contains(&y) {
                    self.covered[(x - GAME_X + (y - GAME_Y) * SCREEN_W) as usize] = pixel.is_some();
                }
            }
        }
    }

    /// The border's color (palette and all) at a pixel, if it has one there.
    fn border_pixel(&self, x: u32, y: u32) -> Option<usize> {
        let entry = self.border.word((x / 8 + y / 8 * 32) as usize * 2);
        // The Super Nintendo has room for 1024 tiles; the border has 256.
        if entry & 0x300 != 0 {
            return None;
        }
        let row = if entry & 0x8000 != 0 { 7 - y % 8 } else { y % 8 } as usize;
        let bit = if entry & 0x4000 != 0 { x % 8 } else { 7 - x % 8 };
        let tile = &self.border.tiles[(entry & 0xFF) as usize * 32..][..32];
        let plane = |at: usize| (tile[row * 2 + at] >> bit & 1) as usize;
        let color = plane(0) | plane(1) << 1 | plane(16) << 2 | plane(17) << 3;
        (color != 0).then_some((entry >> 10 & 3) as usize * 16 + color)
    }

    pub fn save(&self, w: &mut StateWriter) {
        w.bool(self.enabled);
        w.bytes(&self.command);
        w.u16(self.bits as u16);
        w.bool(self.ready);
        w.bool(self.stop_next);
        w.u8(self.players);
        w.u8(self.player);
        for &c in &self.palettes {
            w.u16(c);
        }
        w.bytes(&self.attributes);
        w.bytes(&self.stored_palettes[..]);
        w.bytes(&self.attribute_files[..]);
        w.u8(self.transfer.map_or(0xFF, |t| t as u8));
        w.u8(self.transfer_in);
        w.u8(self.mask);
        for b in [&self.border, &self.pending] {
            w.bytes(&b.tiles[..]);
            w.bytes(&b.map[..]);
        }
        w.bool(self.has_border);
        w.u8(self.border_in);
        w.bytes(&self.shades[..]);
    }

    pub fn load(&mut self, r: &mut StateReader) -> Result<(), StateError> {
        self.enabled = r.bool()?;
        r.bytes_into(&mut self.command)?;
        self.bits = (r.u16()? as usize).min(MAX_COMMAND * 8);
        self.ready = r.bool()?;
        self.stop_next = r.bool()?;
        self.players = match r.u8()? {
            n @ (1 | 2 | 4) => n,
            _ => 1,
        };
        self.player = r.u8()? & (self.players - 1);
        for c in &mut self.palettes {
            *c = r.u16()?;
        }
        r.bytes_into(&mut self.attributes)?;
        r.bytes_into(&mut self.stored_palettes[..])?;
        r.bytes_into(&mut self.attribute_files[..])?;
        self.transfer = TRANSFERS.get(r.u8()? as usize).copied();
        self.transfer_in = r.u8()?;
        self.mask = r.u8()? & 3;
        for b in [&mut self.border, &mut self.pending] {
            r.bytes_into(&mut b.tiles[..])?;
            r.bytes_into(&mut b.map[..])?;
        }
        self.has_border = r.bool()?;
        self.border_in = r.u8()?;
        r.bytes_into(&mut self.shades[..])?;
        self.drawn_on = None;
        // What indexes other tables, kept in range.
        self.attributes.iter_mut().chain(&mut self.shades[..]).for_each(|v| *v &= 3);
        Ok(())
    }
}

/// A BGR555 color, darkened by `fade` steps of 31.
fn rgba(color: u16, fade: u16) -> [u8; 4] {
    let channel = |shift: u16| {
        let c = (color >> shift & 0x1F).saturating_sub(fade) as u8;
        c << 3 | c >> 2
    };
    [channel(0), channel(5), channel(10), 0xFF]
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A game that says it supports the Super Game Boy, or doesn't.
    fn cart(title: &str, sgb: bool) -> Cartridge {
        let mut rom = vec![0u8; 0x8000];
        rom[0x134..0x134 + title.len()].copy_from_slice(title.as_bytes());
        if sgb {
            rom[0x146] = 3;
            rom[0x14B] = 0x33;
        }
        rom[0x14D] = rom[0x134..0x14D].iter().fold(0u8, |a, &b| a.wrapping_sub(b).wrapping_sub(1));
        Cartridge::from_bytes(rom).unwrap()
    }

    /// Send a command as games do, through the joypad register.
    fn send(s: &mut Sgb, command: &[u8]) {
        let mut select = 0x30;
        let mut write = |v: u8| {
            s.joypad_write(select, v);
            select = v;
        };
        for packet in command.chunks(PACKET) {
            write(0x00);
            write(0x30);
            for i in 0..PACKET * 8 {
                let byte = packet.get(i / 8).copied().unwrap_or(0);
                write(if byte >> (i % 8) & 1 != 0 { 0x10 } else { 0x20 });
                write(0x30);
            }
            write(0x20); // the stop bit
            write(0x30);
        }
    }

    /// A screen that carries `data` as tiles.
    fn screen_of(data: &[u8]) -> Box<[u8; PIXELS]> {
        let mut shades = Box::new([0u8; PIXELS]);
        for (i, b) in data.chunks(2).enumerate() {
            let (tile, row) = (i / 8, i % 8);
            for x in 0..8 {
                let at = (tile / 20 * 8 + row) * 160 + tile % 20 * 8 + x;
                shades[at] = (b[0] >> (7 - x) & 1) | (b[1] >> (7 - x) & 1) << 1;
            }
        }
        shades
    }

    fn transfer(s: &mut Sgb, command: &[u8], data: &[u8]) {
        send(s, command);
        for _ in 0..TRANSFER_FRAMES {
            s.end_frame(Some(&screen_of(data)), true);
        }
    }

    fn pixel(s: &Sgb, x: u32, y: u32) -> [u8; 4] {
        let i = ((x + y * s.frame.width) * 4) as usize;
        s.frame.pixels[i..i + 4].try_into().unwrap()
    }

    const RED: u16 = 0x001F;
    const GREEN: u16 = 0x03E0;
    const BLUE: u16 = 0x7C00;

    #[test]
    fn games_without_support_are_ignored_but_get_a_palette() {
        let mut s = Sgb::new(Some(&cart("TETRIS", false)));
        assert_eq!(s.palettes[..4], PALETTES[0x10]);
        send(&mut s, &[0x01, 1, 2, 3, 4]);
        assert_eq!(s.palettes[..4], PALETTES[0x10]);
        assert_eq!(Sgb::new(Some(&cart("HOMEBREW", false))).palettes[..4], PALETTES[0]);
    }

    #[test]
    fn palettes_and_blocks_color_the_screen() {
        let mut s = Sgb::new(Some(&cart("GAME", true)));
        let mut pal01 = vec![0x01];
        for c in [0x7FFF, RED, RED, RED, GREEN, BLUE, BLUE] {
            pal01.extend(u16::to_le_bytes(c));
        }
        send(&mut s, &pal01);
        // Cells 2-5 by 1-3: palette 1 inside and on the edge.
        send(&mut s, &[0x21, 1, 0b001, 0b01, 2, 1, 5, 3]);
        let shades = Box::new([1u8; PIXELS]);
        s.end_frame(Some(&shades), true);
        assert_eq!((s.frame.width, s.frame.height), (160, 144), "no border yet");
        assert_eq!(pixel(&s, 0, 0), [0xFF, 0, 0, 0xFF]);
        assert_eq!(pixel(&s, 16, 8), [0, 0xFF, 0, 0xFF], "the block's corner");
        assert_eq!(pixel(&s, 47, 31), [0, 0xFF, 0, 0xFF]);
        assert_eq!(pixel(&s, 48, 31), [0xFF, 0, 0, 0xFF], "past it");
        // Color 0 is shared.
        assert!((0..4).all(|p| s.palettes[p * 4] == 0x7FFF));
    }

    #[test]
    fn lines_divisions_and_cells_set_attributes() {
        let mut s = Sgb::new(Some(&cart("GAME", true)));
        send(&mut s, &[0x29, 2, 0x80 | 1 << 5 | 3, 2 << 5 | 4]);
        assert_eq!((s.attributes[3 * 20], s.attributes[4], s.attributes[0]), (1, 2, 0));
        send(&mut s, &[0x31, 0x40 | 3 << 4 | 1 << 2 | 2, 9]);
        assert_eq!([8, 9, 10].map(|y| s.attributes[y * 20]), [1, 3, 2]);
        // Five cells from (19, 0), along rows.
        send(&mut s, &[0x39, 19, 0, 5, 0, 0, 0b01_10_11_00, 0b01_000000]);
        assert_eq!(s.attributes[19], 1);
        assert_eq!(s.attributes[20..24], [2, 3, 0, 1]);
    }

    #[test]
    fn masks_hold_or_hide_the_screen() {
        let mut s = Sgb::new(Some(&cart("GAME", true)));
        let (ones, twos) = (Box::new([1u8; PIXELS]), Box::new([2u8; PIXELS]));
        s.end_frame(Some(&ones), true);
        let before = pixel(&s, 5, 5);
        send(&mut s, &[0xB9, 1]);
        s.end_frame(Some(&twos), true);
        assert_eq!(pixel(&s, 5, 5), before, "frozen");
        send(&mut s, &[0xB9, 2]);
        s.end_frame(Some(&twos), true);
        assert_eq!(pixel(&s, 5, 5), [0, 0, 0, 0xFF]);
        send(&mut s, &[0xB9, 0]);
        s.end_frame(Some(&twos), true);
        assert_ne!(pixel(&s, 5, 5), before);
        // With the screen off, the last picture stays.
        let before = pixel(&s, 5, 5);
        s.end_frame(None, true);
        assert_eq!(pixel(&s, 5, 5), before);
    }

    #[test]
    fn stored_palettes_and_attribute_files_load_from_the_screen() {
        let mut s = Sgb::new(Some(&cart("GAME", true)));
        let mut palettes = vec![0u8; 0x1000];
        palettes[300 * 8 + 2..300 * 8 + 4].copy_from_slice(&RED.to_le_bytes());
        transfer(&mut s, &[0x59], &palettes);
        let mut files = vec![0u8; 0xFE0];
        files[2 * ATTR_FILE] = 0b11_10_01_00;
        transfer(&mut s, &[0xA9], &files);
        // PAL_SET: palette 300 as the second, attribute file 2, unmask.
        s.mask = 2;
        send(&mut s, &[0x51, 0, 0, (300 & 0xFF) as u8, 1, 0, 0, 0, 0, 0xC0 | 2]);
        assert_eq!(s.palettes[5], RED);
        assert_eq!(s.attributes[..5], [3, 2, 1, 0, 0]);
        assert_eq!(s.mask, 0);
    }

    #[test]
    fn a_border_frames_the_screen_once_it_arrives() {
        let mut s = Sgb::new(Some(&cart("GAME", true)));
        // Tile 1 solid in color 1; the map uses it at the top left and, in
        // palette 1, over the screen's first cell.
        let mut tiles = vec![0u8; 0x1000];
        for row in 0..8 {
            tiles[32 + row * 2] = 0xFF;
        }
        transfer(&mut s, &[0x99, 0], &tiles);
        let mut map = vec![0u8; 0x880];
        map[..2].copy_from_slice(&0x1001u16.to_le_bytes());
        map[(5 * 32 + 6) * 2..][..2].copy_from_slice(&0x1401u16.to_le_bytes());
        map[0x802..0x804].copy_from_slice(&RED.to_le_bytes());
        map[0x822..0x824].copy_from_slice(&BLUE.to_le_bytes());
        transfer(&mut s, &[0xA1], &map);
        let shades = Box::new([0u8; PIXELS]);
        for _ in 0..BORDER_FRAMES {
            s.end_frame(Some(&shades), true);
        }
        assert_eq!((s.frame.width, s.frame.height), (256, 224));
        assert_eq!(pixel(&s, 0, 0), [0xFF, 0, 0, 0xFF]);
        let backdrop = rgba(PALETTES[0][0], 0);
        assert_eq!(pixel(&s, 8, 0), backdrop, "clear tiles show the backdrop");
        assert_eq!(pixel(&s, 48, 40), [0, 0, 0xFF, 0xFF], "the border over the screen");
        assert_eq!(pixel(&s, 56, 40), backdrop, "the screen's color 0");

        // Saved and loaded, it looks the same, with and without the border.
        let mut w = StateWriter::new();
        s.save(&mut w);
        let mut other = Sgb::new(None);
        other.load(&mut StateReader::new(&w.into_bytes())).unwrap();
        other.draw(true);
        assert_eq!(other.frame.pixels, s.frame.pixels);
        other.draw(false);
        assert_eq!((other.frame.width, other.frame.height), (160, 144));
    }

    #[test]
    fn joypads_take_turns() {
        let mut s = Sgb::new(Some(&cart("GAME", true)));
        let next = |s: &mut Sgb| {
            s.joypad_write(0x30, 0x20);
            s.joypad_write(0x20, 0x10);
            s.joypad_write(0x10, 0x30);
            s.player()
        };
        assert_eq!(next(&mut s), 0);
        send(&mut s, &[0x89, 3]);
        let first = s.player();
        let seen: Vec<u8> = (0..4).map(|_| next(&mut s)).collect();
        assert_eq!(seen, [1, 2, 3, 0].map(|n| (first + n) % 4));
        send(&mut s, &[0x89, 0]);
        assert_eq!(next(&mut s), 0);
    }
}
