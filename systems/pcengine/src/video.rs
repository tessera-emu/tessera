//! The color chip, Hudson's HuC6260, and the picture it makes: it counts
//! the dots, lines and frames for the picture chip, whose pixels it turns
//! into colors.

use tessera_core::{Framebuffer, StateReader, StateWriter};

use crate::CLOCKS_PER_LINE;
use crate::dots::Dots;
use crate::state::{Done, Io};
use crate::vdc::{DELAY, Vdc};

const LINE: i32 = CLOCKS_PER_LINE as i32;
/// The most lines in a frame.
const LINES: usize = 264;
/// Room for a line's pixels: no line has more dots.
const STRIDE: usize = 704;
/// What's outside of the picture has this color.
const BORDER: usize = 0x100;

/// The lines a TV shows of the picture, and the ones most games use.
const TALL: std::ops::Range<usize> = 17..257;
const USUAL: std::ops::Range<usize> = 25..249;

/// A line as it was drawn.
#[derive(Clone, Copy, Default)]
struct Line {
    /// The clock its first pixel comes out at, its pixels, and the clocks
    /// each takes. Empty without pixels.
    start: i32,
    width: usize,
    length: i32,
    border: u16,
}

impl Line {
    fn fields(&mut self, io: &mut Io) -> Done {
        io.i32(&mut self.start)?;
        io.place(&mut self.width, STRIDE)?;
        io.i32(&mut self.length)?;
        io.u16(&mut self.border)?;
        self.start = self.start.clamp(0, 2 * LINE);
        // An empty line has none.
        if self.width > 0 {
            self.length = self.length.clamp(2, 4);
        }
        Ok(())
    }
}

pub struct Video {
    pub vdc: Vdc,
    dots: Dots,
    /// The clock, from the start of the line's sync.
    pub now: i32,
    /// The clock the line started at, from the power's start.
    since: u32,
    /// When something happens next. Until then only [`Video::now`] has to
    /// be kept.
    pub next: i32,
    line: usize,
    lines: usize,
    /// When the frame's length is looked at.
    look_at: i32,
    /// The control register's bit for a frame of 263 lines.
    long: bool,

    pub palette: [u16; 512],
    index: usize,

    /// Pixels of the row colored so far, and the last color.
    colored: usize,
    held: u16,
    picture: Vec<u16>,
    shown: [Line; LINES],
    /// The first dot of the line's first row, and how far after it this
    /// one's is.
    base: i32,
    offset: usize,
    /// The first line that isn't in the framebuffer yet.
    top: usize,
    /// The frame is done, and is in the framebuffer.
    pub frame: bool,
    pub framebuffer: Framebuffer,
    /// The clocks each of its pixels takes.
    pub pixel_clocks: i32,
}

impl Video {
    pub fn new() -> Video {
        let dots = Dots::new();
        let mut video = Video {
            vdc: Vdc::new(&dots),
            dots,
            now: 0,
            since: 0,
            next: 0,
            line: 0,
            lines: 262,
            look_at: i32::MAX,
            long: false,
            palette: [0; 512],
            index: 0,
            colored: 0,
            held: 0,
            picture: vec![0; STRIDE * LINES],
            shown: [Line::default(); LINES],
            base: 0,
            offset: 0,
            top: 0,
            frame: false,
            framebuffer: Framebuffer::new(256, 224),
            pixel_clocks: 4,
        };
        video.find_next();
        // The program starts at any moment of the frame. Maniac Pro
        // Wrestling stays black as it first makes its save, unless it's one
        // of about a third of them, and this is in the middle of those.
        while video.line < 60 {
            video.now = LINE;
            video.run(LINE);
        }
        video
    }

    /// The console's clock, from the power's start.
    pub fn clock(&self) -> u32 {
        self.since.wrapping_add_signed(self.now)
    }

    pub fn save_state(&self, w: &mut StateWriter) {
        // All but the pictures, which are large.
        let mut fields = Video {
            vdc: self.vdc.clone(),
            dots: self.dots.clone(),
            picture: Vec::new(),
            framebuffer: Framebuffer::new(0, 0),
            ..*self
        };
        // Writing never fails.
        let _ = fields.fields(&mut Io::Save(w));
        for line in self.begun() {
            let mut l = self.shown[line];
            let _ = l.fields(&mut Io::Save(w));
            let at = line * STRIDE;
            for p in &self.picture[at..at + l.width] {
                w.u16(*p);
            }
        }
    }

    /// The picture on the screen stays, until the next is done.
    pub fn load_state(&mut self, r: &mut StateReader) -> Done {
        self.fields(&mut Io::Load(r))?;
        self.shown.fill(Line::default());
        for line in self.begun() {
            let mut l = Line::default();
            l.fields(&mut Io::Load(r))?;
            let at = line * STRIDE;
            for p in &mut self.picture[at..at + l.width] {
                *p = r.u16()?;
            }
            self.shown[line] = l;
        }
        self.frame = false;
        self.find_next();
        Ok(())
    }

    /// The lines of the frame that's begun: few, between two frames.
    fn begun(&self) -> impl Iterator<Item = usize> + use<> {
        let (top, line, lines) = (self.top, self.line, self.lines);
        let count = (line + lines - top) % lines + 1;
        (top..top + count).map(move |l| l % lines)
    }

    fn fields(&mut self, io: &mut Io) -> Done {
        self.vdc.fields(io)?;
        self.dots.fields(io)?;
        io.when(&mut self.now)?;
        io.u32(&mut self.since)?;
        io.one_of(&mut self.lines, &[262, 263, 264])?;
        io.place(&mut self.line, self.lines - 1)?;
        io.place(&mut self.top, self.lines - 1)?;
        io.when(&mut self.look_at)?;
        io.bool(&mut self.long)?;
        io.words(&mut self.palette)?;
        self.palette.iter_mut().for_each(|c| *c &= 0x1FF);
        io.place(&mut self.index, 511)?;
        io.place(&mut self.colored, STRIDE)?;
        io.u16(&mut self.held)?;
        io.when(&mut self.base)?;
        io.place(&mut self.offset, STRIDE)
    }

    fn find_next(&mut self) {
        self.next = self.vdc.next.min(self.look_at).min(LINE);
    }

    /// Everything until clock `until`, that clock's included. A line's end
    /// takes its clocks off [`Video::now`].
    pub fn run(&mut self, mut until: i32) {
        while self.next <= until {
            if self.next == LINE {
                self.next_line();
                until -= LINE;
            } else if self.look_at == self.next {
                self.look_at = i32::MAX;
                self.lines = match (self.line, self.long) {
                    (255, false) => 262,
                    (255, true) => 263,
                    (_, false) => 264,
                    _ => self.lines,
                };
            } else {
                let row = self.vdc.starts_row();
                if row && self.vdc.row.on {
                    self.finish_row();
                }
                self.vdc.step(&self.dots);
                if row && self.vdc.row.on {
                    self.start_row();
                }
            }
            self.find_next();
        }
    }

    fn start_row(&mut self) {
        // The first pixel's way through this chip takes three dots, about.
        let row = &self.vdc.row;
        self.colored = 0;
        self.held = self.palette[BORDER];
        let line = &mut self.shown[self.line];
        if line.width == 0 {
            self.base = row.dot;
            line.length = self.dots.length;
            line.start = self.dots.start(row.dot + DELAY) + [6, 11, 14][line.length as usize - 2];
        }
        // A line cut into narrow pictures has several.
        self.offset = (row.dot - self.base).clamp(0, STRIDE as i32) as usize;
        let at = self.line * STRIDE;
        let end = (self.offset + row.width as usize).clamp(line.width, STRIDE);
        self.picture[at + line.width..at + end].fill(self.held);
        line.width = end;
    }

    fn next_line(&mut self) {
        if self.vdc.row.on {
            self.finish_row();
        }
        self.shown[self.line].border = self.palette[BORDER];
        self.now -= LINE;
        self.since = self.since.wrapping_add(LINE as u32);
        self.line += 1;
        if self.line == self.lines {
            self.line = 0;
        }
        let total = self.dots.total;
        self.dots.next_line();
        self.vdc.next_line(&self.dots, total, LINE);
        if self.line == self.lines - 3 {
            self.vdc.next_frame();
            self.show();
            self.top = self.line;
            self.frame = true;
        }
        self.shown[self.line] = Line::default();
        // The frame's length is taken at clock 28 of these lines, and a
        // write gets here two clocks before it would be done.
        if self.line == 255 || self.line == 256 && self.lines == 263 {
            self.look_at = 30;
        }
    }

    // ----- colors --------------------------------------------------------------

    /// How many of the row's pixels there's room for.
    fn fits(&self) -> usize {
        (self.vdc.row.width as usize).min(STRIDE - self.offset)
    }

    /// Color the row's pixels up to `to`.
    fn color(&mut self, to: usize) {
        let row = &self.vdc.row;
        let to = to.min(self.fits());
        if !row.on || to <= self.colored {
            return;
        }
        self.vdc.read_row(self.vdc.row.dot + DELAY + to as i32);
        let from = self.colored;
        let at = self.line * STRIDE + self.offset;
        let out = &mut self.picture[at + from..at + to];
        self.vdc.pixels(from, out);
        for p in out.iter_mut() {
            *p = self.palette[usize::from(*p & 0x1FF)];
        }
        self.held = out[out.len() - 1];
        self.colored = to;
    }

    fn finish_row(&mut self) {
        self.color(STRIDE);
        self.vdc.row.on = false;
    }

    /// The processor has the palette between two clocks, and the pixels on
    /// their way through it in that time repeat the one before.
    fn hold(&mut self, from: i32, to: i32) {
        if !self.vdc.row.on {
            return;
        }
        let length = self.dots.length;
        let first = self.vdc.row.dot + DELAY;
        // Clocks from a dot's start until its pixel can be lost, and until
        // it's out.
        let (enters, leaves) = [(1, 6), (3, 11), (4, 14)][length as usize - 2];
        let count = |clock: i32| (clock - self.dots.start(first)).div_euclid(length) + 1;
        let out = count(from - leaves).max(0) as usize;
        let lost = count(to - 1 - enters).max(0) as usize;
        self.color(out);
        let lost = lost.min(self.fits());
        if lost > self.colored {
            let at = self.line * STRIDE + self.offset;
            self.picture[at + self.colored..at + lost].fill(self.held);
            self.colored = lost;
        }
    }

    // ----- the ports -----------------------------------------------------------

    /// A read of the color chip, in a cycle that ends now and before one
    /// more. `cycle` is its clocks, and `block` says a block move reads.
    pub fn read_color(&mut self, port: u32, cycle: i32, block: bool) -> u8 {
        let end = self.now + cycle;
        self.hold(end - if block { 3 } else { 2 } * cycle, end);
        match port & 7 {
            4 => self.palette[self.index] as u8,
            5 => {
                let v = self.palette[self.index] >> 8;
                self.index = (self.index + 1) & 0x1FF;
                0xFE | v as u8
            }
            _ => 0xFF,
        }
    }

    pub fn write_color(&mut self, port: u32, value: u8, cycle: i32, block: bool) {
        let end = self.now + cycle;
        if block {
            self.hold(end - 3 * cycle, end + 2 * cycle);
        } else {
            self.hold(end - 2 * cycle, end);
        }
        let color = self.palette[self.index];
        match port & 7 {
            0 => {
                self.long = value & 4 != 0;
                self.run(self.now + 1);
                self.dots.choose(value & 3, self.now + 2);
                self.vdc.replace(&self.dots);
                self.find_next();
            }
            2 => self.index = self.index & 0x100 | usize::from(value),
            3 => self.index = self.index & 0xFF | usize::from(value & 1) << 8,
            4 => self.palette[self.index] = color & 0x100 | u16::from(value),
            5 => {
                self.palette[self.index] = color & 0xFF | u16::from(value & 1) << 8;
                self.index = (self.index + 1) & 0x1FF;
            }
            _ => {}
        }
    }

    /// Whether the processor's access at a port of the picture chip has to
    /// wait a cycle, so as not to end too soon.
    #[inline]
    pub fn waits(&self, port: u32, write: bool, fast: bool) -> bool {
        self.vdc.waits(port, write) && self.vdc.blocks(self.now + if fast { 3 } else { 9 })
    }

    pub fn read_picture(&mut self, port: u32, fast: bool) -> u8 {
        let v = match port & 3 {
            0 => {
                let (sample, end) = if fast { (1, 3) } else { (7, 12) };
                self.vdc
                    .status(&self.dots, self.now - sample, self.now + end)
            }
            1 => 0,
            port => {
                let ask = self.now + 2;
                self.vdc.read(&self.dots, port == 3, ask)
            }
        };
        self.find_next();
        v
    }

    pub fn write_picture(&mut self, port: u32, value: u8, fast: bool) {
        // Where a fast write that gets here at the same time would end.
        let end = if fast { 3 } else { 9 };
        match port & 3 {
            0 => self.vdc.select(value),
            1 => {}
            port => {
                let high = port == 3;
                self.run(self.now + end - 1);
                self.vdc
                    .write_early(&self.dots, high, value, self.now + end);
                self.find_next();
                self.run(self.now + end + 1);
                self.vdc.write(&self.dots, high, value, self.now + end);
            }
        }
        self.find_next();
    }

    // ----- the picture ---------------------------------------------------------

    /// Put the frame together: as wide as the game drew it, each of its
    /// lines where it was.
    fn show(&mut self) {
        let drawn = |l: &&Line| l.width > 0;
        let tall = self.shown[TALL].iter().filter(drawn).count() > USUAL.len();
        let lines = &self.shown[if tall { TALL } else { USUAL }];
        let first = if tall { TALL.start } else { USUAL.start };
        let rows = || lines.iter().filter(drawn);
        let Some(one) = rows().next() else {
            // Nothing but the border.
            let width = self.framebuffer.width as usize * 4;
            let height = self.framebuffer.height as usize;
            for (out, line) in self
                .framebuffer
                .pixels
                .chunks_exact_mut(width)
                .zip(self.shown[if height == TALL.len() { TALL } else { USUAL }].iter())
            {
                let color = rgba(line.border);
                out.as_chunks_mut::<4>()
                    .0
                    .iter_mut()
                    .for_each(|p| p.copy_from_slice(&color));
            }
            return;
        };
        // A pixel as long as every line's dots can be cut into.
        let unit = if rows().all(|l| l.length == one.length) {
            one.length
        } else if rows().all(|l| l.length != 3) {
            2
        } else {
            1
        };
        let from = rows().map(|l| l.start).min().unwrap_or(0);
        let to = rows()
            .map(|l| l.start + l.width as i32 * l.length)
            .max()
            .unwrap_or(0);
        let width = ((to - from) / unit) as usize;
        if (width, lines.len())
            != (
                self.framebuffer.width as usize,
                self.framebuffer.height as usize,
            )
        {
            self.framebuffer = Framebuffer::new(width as u32, lines.len() as u32);
        }
        self.pixel_clocks = unit;
        for (i, (out, line)) in self
            .framebuffer
            .pixels
            .chunks_exact_mut(width * 4)
            .zip(lines)
            .enumerate()
        {
            let border = rgba(line.border);
            let pixels = &self.picture[(first + i) * STRIDE..][..line.width];
            if line.width == width && line.length == unit {
                for (o, p) in out.as_chunks_mut::<4>().0.iter_mut().zip(pixels) {
                    o.copy_from_slice(&rgba(*p));
                }
                continue;
            }
            for (x, o) in out.as_chunks_mut::<4>().0.iter_mut().enumerate() {
                let clock = from + x as i32 * unit - line.start;
                let color = if clock < 0 || line.width == 0 {
                    border
                } else {
                    pixels
                        .get((clock / line.length) as usize)
                        .map_or(border, |p| rgba(*p))
                };
                o.copy_from_slice(&color);
            }
        }
    }
}

/// A color of nine bits: green, red and blue, three each.
#[inline]
fn rgba(color: u16) -> [u8; 4] {
    const LEVELS: [u8; 8] = [0, 36, 73, 109, 146, 182, 219, 255];
    let level = |shift: u16| LEVELS[usize::from(color >> shift & 7)];
    [level(3), level(6), level(0), 0xFF]
}
