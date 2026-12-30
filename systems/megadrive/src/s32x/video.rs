//! The 32X's picture: two frames of memory, one shown while the other is
//! drawn, its registers, its palette, where the beam is, and its dots put
//! together with the console's.
//!
//! When things happen in a line, which of it games count on, and how the
//! two pictures line up are from jgenesis, by jsgroth.

use tessera_core::{Framebuffer, StateError, StateReader, StateWriter};

use super::adapter::Adapter;

/// Master clocks in a line of the picture.
pub const LINE: u64 = 3420;
const FRAME: usize = 0x2_0000;
const WIDTH: usize = 320;
/// Beside the console's narrow picture, which doesn't line up with this
/// one, each dot is four across and each of the console's five. This one
/// starts so far in.
const NARROW: usize = 13;

/// What happens in a line, in order, by its master clock: the registers
/// are taken for the line to come, its picture begins, it ends, and in the
/// last of the picture's lines the blank starts.
const LATCH: u64 = 28;
pub const START: u64 = 280;
const END: u64 = START + 320 * 8;
const BLANK: u64 = END + 22 * 8;
const EVENTS: [u64; 4] = [LATCH, START, END, BLANK];

/// The frame memory is refreshed for 40 SH-2 cycles from a line's end.
/// *Metal Head* waits to see it.
const REFRESH: u64 = 40 * 7 / 3;

#[derive(Clone)]
pub struct Video {
    pub pal: bool,
    /// The two frames, as one memory, and which is on the screen.
    frames: Box<[u8; 2 * FRAME]>,
    shown: usize,
    /// The one asked for, which waits for the blank.
    wanted: usize,
    palette: Box<[u8; 512]>,
    /// The mode's register, and as the line took it, with the shift in
    /// bit 8.
    mode: u16,
    latched: u16,
    shift: u16,
    fill_length: u16,
    fill_at: u16,
    /// The master clock at which the last fill is done.
    fill_done: u64,
    /// When the queue for writes to the frame memory is empty again, and
    /// the last write into it, in SH-2 cycles.
    writes_done: u64,
    wrote: u64,
    /// The master clock at which the present line began, its number, and
    /// which of its [`EVENTS`] is next.
    line_at: u64,
    line: u16,
    event: usize,
    pub blank: bool,
    /// Lines to an interrupt, how many there are between two, and whether
    /// they go on through the blank.
    lines_left: u8,
    pub every: u8,
    every_new: bool,
    pub in_blank: bool,
    /// The dots of the lines drawn: a color, whose top bit says it goes
    /// over the console's. Whether there was one in any of them. Not part
    /// of a saved state.
    dots: Box<[u16; WIDTH * 240]>,
    drawn_any: bool,
    /// Both pictures together.
    pub picture: Framebuffer,
}

impl Video {
    pub fn new(pal: bool) -> Video {
        Video {
            pal,
            frames: Box::new([0; 2 * FRAME]),
            shown: 0,
            wanted: 0,
            palette: Box::new([0; 512]),
            mode: 0,
            latched: 0,
            shift: 0,
            fill_length: 0,
            fill_at: 0,
            fill_done: 0,
            writes_done: 0,
            wrote: 0,
            line_at: 0,
            line: 0,
            event: 0,
            blank: false,
            lines_left: 0,
            every: 0,
            every_new: false,
            in_blank: false,
            dots: Box::new([0; WIDTH * 240]),
            drawn_any: false,
            picture: Framebuffer::new(WIDTH as u32, 224),
        }
    }

    // ----- the beam -----------------------------------------------------------

    fn lines(&self) -> u16 {
        if self.pal { 313 } else { 262 }
    }

    /// The console's own picture begins its next frame at this clock,
    /// which the 32X follows.
    pub fn follow(&mut self, clock: u64) {
        let start = clock.saturating_sub(START);
        let to_go = (start.saturating_sub(self.line_at) + LINE / 2) / LINE;
        // While it's in the same stretch of lines, only the clock moves.
        if self.blank && to_go > 0 && to_go < u64::from(self.lines()) {
            self.line_at = start - to_go * LINE;
            self.line = self.lines() - to_go as u16;
        }
    }

    /// The master clock at which something happens next.
    pub fn next(&self) -> u64 {
        self.line_at + EVENTS[self.event]
    }

    /// It has happened.
    pub fn pass(&mut self, adapter: &mut Adapter) {
        let height = if self.latched & 0x40 != 0 { 240 } else { 224 };
        let last = self.lines() - 1;
        match self.event {
            0 => {
                self.latched = self.mode | self.shift << 8;
                if self.latched & 3 == 0 {
                    self.shown = self.wanted;
                }
            }
            1 => {
                if self.every_new && (self.in_blank || self.line <= height) {
                    self.lines_left = self.every;
                    self.every_new = false;
                }
                if self.line < height {
                    self.draw_line();
                }
            }
            2 => {
                if !self.blank || self.line == last || self.in_blank {
                    if self.lines_left == 0 {
                        self.lines_left = self.every;
                        adapter.line_end();
                    } else {
                        self.lines_left -= 1;
                    }
                }
            }
            _ => {
                if self.line == height - 1 || (self.line == 239 && !self.blank) {
                    self.blank = true;
                    self.shown = self.wanted;
                    adapter.blank(true);
                } else if self.line == last {
                    self.blank = false;
                    adapter.blank(false);
                }
                self.event = 0;
                self.line_at += LINE;
                self.line = if self.line >= last { 0 } else { self.line + 1 };
                return;
            }
        }
        self.event += 1;
    }

    /// Lines between two interrupts, which counts from the next line on.
    pub fn set_every(&mut self, lines: u8) {
        self.every = lines;
        self.every_new = true;
    }

    // ----- the picture ----------------------------------------------------------

    /// The line's dots, from the frame shown.
    fn draw_line(&mut self) {
        let line = self.line as usize;
        let out = &mut self.dots[line * WIDTH..][..WIDTH];
        let mode = self.latched & 3;
        self.drawn_any = mode != 0 || line > 0 && self.drawn_any;
        if mode == 0 {
            return out.fill(0);
        }
        let (words, _) = self.frames[self.shown * FRAME..][..FRAME].as_chunks::<2>();
        let word = |at: usize| u16::from_be_bytes(words[at & 0xFFFF]);
        let color = |i: u8| u16::from_be_bytes([self.palette[i as usize * 2], self.palette[i as usize * 2 + 1]]);
        // The other way round, the dots whose top bit is clear go over.
        let turn = (self.latched & 0x80) << 8;
        // The first word of all is where the line is. It starts a dot
        // later if asked, but not from the last word of 256: so Sega's
        // manual says, and so it is.
        let start = word(line) as usize;
        let late = usize::from(self.latched & 0x100 != 0 && start & 0xFF != 0xFF);
        match mode {
            1 => {
                for (x, dot) in out.iter_mut().enumerate() {
                    let x = x + late;
                    *dot = color(word(start + x / 2).to_be_bytes()[x & 1]) ^ turn;
                }
            }
            2 => {
                for (x, dot) in out.iter_mut().enumerate() {
                    *dot = word(start + x + late) ^ turn;
                }
            }
            _ => {
                let (mut at, mut x, mut late) = (start, 0, late);
                while x < WIDTH {
                    let [more, i] = word(at).to_be_bytes();
                    let end = (x + more as usize + 1 - late).min(WIDTH);
                    out[x..end].fill(color(i) ^ turn);
                    (at, x, late) = (at + 1, end, 0);
                }
            }
        }
    }

    /// Put these dots over and under the console's picture, whose backdrop
    /// has no alpha.
    pub fn show(&mut self, console: &Framebuffer) {
        let (width, height) = (console.width as usize, console.height as usize);
        // Interlaced, a line goes on two.
        let twice = usize::from(height > 240);
        let narrow = self.drawn_any && width < WIDTH;
        let across = if narrow { WIDTH * 4 } else { width };
        let picture = &mut self.picture;
        if (picture.width as usize, picture.height as usize) != (across, height) {
            *picture = Framebuffer::new(across as u32, height as u32);
        }
        let (out, _) = picture.pixels.as_chunks_mut::<4>();
        let (console, _) = console.pixels.as_chunks::<4>();
        for (y, (out, console)) in out.chunks_exact_mut(across).zip(console.chunks_exact(width)).enumerate() {
            let dots = &self.dots[(y >> twice) * WIDTH..][..WIDTH];
            let mix = |console: [u8; 4], dot: u16| {
                if dot & 0x8000 != 0 || console[3] == 0 {
                    let part = |shift: u16| {
                        let v = (dot >> shift & 31) as u8;
                        v << 3 | v >> 2
                    };
                    [part(0), part(5), part(10), 255]
                } else {
                    console
                }
            };
            let alone = |c: [u8; 4]| [c[0], c[1], c[2], 255];
            if !self.drawn_any {
                out.iter_mut().zip(console).for_each(|(out, &c)| *out = alone(c));
            } else if narrow {
                for (x, out) in out.iter_mut().enumerate() {
                    let c = console[x * width / across];
                    *out = if x < NARROW { alone(c) } else { mix(c, dots[(x - NARROW) / 4]) };
                }
            } else {
                out.iter_mut().zip(console).zip(dots).for_each(|((out, &c), &dot)| *out = mix(c, dot));
            }
        }
    }

    // ----- the registers and the palette --------------------------------------

    /// From 0xA15180 for the 68000 and 0x4100 for the SH-2s, at the master
    /// clock `now`.
    pub fn read(&self, reg: u32, now: u64) -> u16 {
        match reg & 0xE {
            0x0 => u16::from(!self.pal) << 15 | self.mode,
            0x2 => self.shift,
            0x4 => self.fill_length,
            0x6 => self.fill_at,
            0xA => {
                let across = (now + LINE - self.line_at) % LINE;
                let between = !(START..END).contains(&across);
                let busy = now < self.fill_done || (END..END + REFRESH).contains(&across);
                u16::from(self.blank) << 15 | u16::from(between) << 14 | u16::from(self.blank || between) << 13 | u16::from(busy) << 1 | self.shown as u16
            }
            _ => 0,
        }
    }

    /// Whether the last register reads the same from one master clock to
    /// another, if nothing is written.
    pub fn steady(&self, from: u64, to: u64) -> bool {
        let line = from + LINE - self.line_at;
        let from_line = from - line % LINE;
        from >= self.fill_done && ![START, END, END + REFRESH, LINE].iter().any(|&at| (from + 1..=to).contains(&(from_line + at)))
    }

    pub fn write(&mut self, reg: u32, value: u16, now: u64) {
        match reg & 0xE {
            0x0 => self.mode = value & 0xC3,
            0x2 => self.shift = value & 1,
            0x4 => self.fill_length = value & 0xFF,
            0x6 => self.fill_at = value,
            0x8 => self.fill(value, now),
            0xA => {
                self.wanted = usize::from(value & 1);
                if self.blank || self.latched & 3 == 0 {
                    self.shown = self.wanted;
                }
            }
            _ => {}
        }
    }

    /// Fill words of the frame being drawn, within a run of 256. It takes
    /// the time Sega's manual gives: Mortal Kombat II goes wrong if it's
    /// over too soon.
    fn fill(&mut self, value: u16, now: u64) {
        let words = u64::from(self.fill_length) + 1;
        for _ in 0..words {
            let at = self.drawn(u32::from(self.fill_at) * 2);
            self.frames[at..at + 2].copy_from_slice(&value.to_be_bytes());
            self.fill_at = self.fill_at & 0xFF00 | self.fill_at.wrapping_add(1) & 0xFF;
        }
        self.fill_done = now + (7 + 3 * words) * 7 / 3;
    }

    pub fn read_palette(&self, addr: u32) -> u16 {
        let at = addr as usize & 0x1FE;
        u16::from_be_bytes([self.palette[at], self.palette[at + 1]])
    }

    pub fn write_palette(&mut self, addr: u32, value: u16) {
        let at = addr as usize & 0x1FE;
        self.palette[at..at + 2].copy_from_slice(&value.to_be_bytes());
    }

    // ----- the frame being drawn ----------------------------------------------

    #[inline]
    fn drawn(&self, addr: u32) -> usize {
        (self.shown ^ 1) * FRAME + (addr as usize & (FRAME - 1))
    }

    #[inline]
    pub fn read_frame(&self, addr: u32) -> u16 {
        let at = self.drawn(addr & !1);
        u16::from_be_bytes([self.frames[at], self.frames[at + 1]])
    }

    /// A byte of nothing is never written, at either of its places.
    #[inline]
    pub fn write_frame8(&mut self, addr: u32, value: u8) {
        if value != 0 {
            let at = self.drawn(addr);
            self.frames[at] = value;
        }
    }

    /// At the second place, neither is either half of a word.
    #[inline]
    pub fn write_frame16(&mut self, addr: u32, value: u16) {
        let [high, low] = value.to_be_bytes();
        if addr & FRAME as u32 != 0 {
            self.write_frame8(addr & !1, high);
            self.write_frame8(addr | 1, low);
        } else {
            let at = self.drawn(addr & !1);
            self.frames[at..at + 2].copy_from_slice(&[high, low]);
        }
    }

    /// The cycles a write takes an SH-2 at its cycle `now`: one, unless the
    /// last was within three, or there are four before it still waiting,
    /// each of which takes five.
    #[inline]
    pub fn write_time(&mut self, now: u64) -> u32 {
        let spaced = (self.wrote + 3).saturating_sub(now);
        let queued = self.writes_done.saturating_sub(now + 4 * 5);
        // Another SH-2 can be at an earlier cycle: it goes ahead.
        let wait = if now < self.wrote { 1 } else { spaced.max(queued).clamp(1, 5) };
        self.wrote = self.wrote.max(now + wait - 1);
        self.writes_done = self.writes_done.max(now) + 5;
        wait as u32
    }

    /// Both frames, one after the other.
    pub fn frames(&self) -> &[u8] {
        &self.frames[..]
    }

    /// The registers, in a line for a developer.
    pub fn describe(&self) -> String {
        let filled = self.frames.chunks(FRAME).map(|f| f.iter().filter(|b| **b != 0).count());
        format!("mode {:04X}, frame {} shown, bytes drawn {:?}, palette {}", self.mode, self.shown, filled.collect::<Vec<_>>(), self.palette.iter().filter(|b| **b != 0).count())
    }

    pub fn save_state(&self, w: &mut StateWriter) {
        w.bytes(&self.frames[..]);
        w.bytes(&self.palette[..]);
        for v in [self.shown as u8, self.wanted as u8, self.event as u8, self.lines_left, self.every] {
            w.u8(v);
        }
        for v in [self.mode, self.latched, self.shift, self.fill_length, self.fill_at, self.line] {
            w.u16(v);
        }
        for v in [self.fill_done, self.writes_done, self.wrote, self.line_at] {
            w.u64(v);
        }
        for v in [self.blank, self.every_new, self.in_blank] {
            w.bool(v);
        }
    }

    pub fn load_state(&mut self, r: &mut StateReader) -> Result<(), StateError> {
        r.bytes_into(&mut self.frames[..])?;
        r.bytes_into(&mut self.palette[..])?;
        self.shown = usize::from(r.u8()? & 1);
        self.wanted = usize::from(r.u8()? & 1);
        self.event = usize::from(r.u8()? & 3);
        self.lines_left = r.u8()?;
        self.every = r.u8()?;
        for v in [&mut self.mode, &mut self.latched, &mut self.shift, &mut self.fill_length, &mut self.fill_at, &mut self.line] {
            *v = r.u16()?;
        }
        self.fill_length &= 0xFF;
        for v in [&mut self.fill_done, &mut self.writes_done, &mut self.wrote, &mut self.line_at] {
            *v = r.u64()?;
        }
        for v in [&mut self.blank, &mut self.every_new, &mut self.in_blank] {
            *v = r.bool()?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Run the beam to a line's event.
    fn to(v: &mut Video, a: &mut Adapter, line: u16, event: usize) {
        while (v.line, v.event) != (line, event) {
            v.pass(a);
        }
    }

    #[test]
    fn the_frames_change_places_at_the_blank() {
        let (mut v, mut a) = (Video::new(false), Adapter::new());
        v.write(0, 2, 0);
        to(&mut v, &mut a, 0, 1);
        v.write_frame16(0x10, 0x1234);
        v.write_frame16(0x2_0010, 0x5600);
        v.write_frame8(0x10, 0);
        assert_eq!(v.read_frame(0x10), 0x5634, "nothing doesn't write over, but at the first place in a word");
        v.write(0xA, 1, 0);
        assert_eq!((v.read(0xA, 0) & 1, v.read_frame(0x10)), (0, 0x5634));
        to(&mut v, &mut a, 224, 0);
        assert_eq!((v.read(0xA, v.line_at + 1000), v.read_frame(0x10)), (0xA001, 0));
        // In the blank, at once.
        v.write(0xA, 0, 0);
        assert_eq!(v.read_frame(0x10), 0x5634);
        assert_eq!(v.line_at, 224 * LINE);
        to(&mut v, &mut a, 0, 0);
        assert_eq!((v.blank, v.line_at), (false, 262 * LINE));
    }

    #[test]
    fn each_kind_of_line_goes_over_and_under_the_consoles() {
        let (mut v, mut a) = (Video::new(false), Adapter::new());
        let mut console = Framebuffer::new(320, 224);
        // Its first dot shows, and the rest are backdrop.
        console.pixels.fill(0);
        console.pixels[..4].copy_from_slice(&[9, 9, 9, 255]);
        let mut shown = |mode: u16, shift: u16, words: &[u16]| {
            v.frames.fill(0);
            for frame in 0..2 {
                for (i, w) in [0x100].iter().chain(words).enumerate() {
                    let at = frame * FRAME + if i == 0 { 0 } else { 0x200 + (i - 1) * 2 };
                    v.frames[at..at + 2].copy_from_slice(&w.to_be_bytes());
                }
            }
            v.write_palette(2, 0x001F);
            v.write_palette(4, 0x8000 | 31 << 5);
            v.write(0, mode, 0);
            v.write(2, shift, 0);
            to(&mut v, &mut a, 0, 0);
            to(&mut v, &mut a, 200, 0);
            v.show(&console);
            [0, 1, 2].map(|x| [v.picture.pixels[x * 4], v.picture.pixels[x * 4 + 1], v.picture.pixels[x * 4 + 2]])
        };
        let (own, red, green, black) = ([9, 9, 9], [255, 0, 0], [0, 255, 0], [0, 0, 0]);
        assert_eq!(shown(1, 0, &[0x0102, 0x0100]), [own, green, red]);
        assert_eq!(shown(0x81, 0, &[0x0102, 0x0100]), [red, green, red], "the other way round");
        assert_eq!(shown(1, 1, &[0x0102, 0x0100]), [green, red, black], "a dot late");
        assert_eq!(shown(2, 0, &[0x801F, 0x001F, 0x7C00]), [red, red, [0, 0, 255]]);
        assert_eq!(shown(3, 0, &[0x0101, 0x0002]), [own, red, green]);
        assert_eq!(shown(0, 0, &[]), [own, black, black]);
        // Beside the narrow picture both keep every dot.
        console = Framebuffer::new(256, 224);
        console.pixels.fill(0);
        v.write(0, 2, 0);
        to(&mut v, &mut a, 0, 0);
        to(&mut v, &mut a, 200, 0);
        v.frames[..].fill(0);
        v.show(&console);
        assert_eq!((v.picture.width, v.picture.height, v.picture.pixels.len()), (1280, 224, 1280 * 224 * 4));
    }

    #[test]
    fn a_fill_stays_in_its_run_and_takes_its_time() {
        let mut v = Video::new(false);
        v.write(4, 3, 0);
        v.write(6, 0x12FE, 0);
        v.write(8, 0xABCD, 1000);
        assert_eq!([0x12FE, 0x12FF, 0x1200, 0x1201, 0x1202, 0x1300].map(|w| v.read_frame(w * 2)), [0xABCD, 0xABCD, 0xABCD, 0xABCD, 0, 0]);
        assert_eq!((v.read(6, 0), v.read(0xA, 1043) & 2, v.read(0xA, 1044) & 2), (0x1202, 2, 0));
    }

    #[test]
    fn interrupts_come_every_so_many_lines_of_the_picture() {
        let (mut v, mut a) = (Video::new(false), Adapter::new());
        a.write_sh2(0, 4, 0);
        let count = |v: &mut Video, a: &mut Adapter| {
            let mut lines = Vec::new();
            for _ in 0..262 * 4 {
                let line = v.line;
                v.pass(a);
                if a.level(0) == 10 {
                    a.write_sh2(0x18, 0, 0);
                    lines.push(line);
                }
            }
            lines
        };
        assert_eq!(count(&mut v, &mut a).len(), 225, "each of the picture's, and the one before it");
        (v.every, v.every_new) = (99, true);
        assert_eq!(count(&mut v, &mut a), [99, 199]);
        v.in_blank = true;
        assert!(count(&mut v, &mut a).len() >= 2);
    }

    #[test]
    fn the_queue_for_writes_fills() {
        let mut v = Video::new(false);
        let mut now = 100;
        let times: Vec<u32> = (0..12)
            .map(|_| {
                let time = v.write_time(now);
                now += u64::from(time);
                time
            })
            .collect();
        assert_eq!((times[0], times[11]), (1, 5), "{times:?}");
        assert_eq!(v.write_time(now + 100), 1);
    }
}
