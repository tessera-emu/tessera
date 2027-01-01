//! The picture chip, Hudson's HuC6270: a background and 64 sprites from
//! 64 KB of memory it shares with the processor.
//!
//! It runs by events: when one of its counters is done, when it takes a
//! register, when its memory has room for the processor. Between two of
//! them nothing changes, so a line costs a handful of steps and a look at
//! each pixel. The background's words are read as they're needed, but never
//! later than the chip reads them, so a program that changes them partway
//! through a line sees what a console shows.
//!
//! All of it follows the guide to the hardware by the author of Geargrafx,
//! who measured it on consoles
//! ([Turbo Tests](https://github.com/drhelius/turbo-tests/wiki)): a clock
//! here is one of the console's, from the start of the line's sync, and a
//! dot is counted from there too.

use crate::dots::Dots;
use crate::state::{Done, Io};

/// The status, and what each asks the processor's attention for.
const HIT: u8 = 0x01;
const OVERFLOW: u8 = 0x02;
const RASTER: u8 = 0x04;
const TABLE_DONE: u8 = 0x08;
const COPY_DONE: u8 = 0x10;
const BLANK: u8 = 0x20;
const BUSY: u8 = 0x40;

/// The control register's layers.
const SPRITES: u16 = 0x40;
const BACKGROUND: u16 = 0x80;

/// The copies' control register.
const TABLE_ASKS: u16 = 0x01;
const COPY_ASKS: u16 = 0x02;
const SOURCE_DOWN: u16 = 0x04;
const TARGET_DOWN: u16 = 0x08;
const TABLE_REPEATS: u16 = 0x10;

const NEVER: i32 = i32::MAX;
/// Dots from a pixel's place in the display part to its way out.
pub const DELAY: i32 = 31;
/// The most pixels in a row, and room for a tile past its end.
const WIDEST: usize = 1024;
/// A sprite pixel in front of the background.
const FRONT: u16 = 0x8000;

/// What happens at one time runs in this order.
#[derive(Clone, Copy, PartialEq)]
#[repr(usize)]
enum What {
    /// The next row's number is compared, its sprites are found, and they
    /// are read.
    Compare,
    /// The sync cuts short what's left of the line before.
    Cut,
    /// One of the line's four parts ends.
    Part,
    /// What a row needs is taken, a dot before the display part.
    Before,
    /// The scroll is taken, and what follows it.
    After,
    /// The sprites' table is copied.
    Table,
    /// Words are copied within the memory.
    Copy,
    /// The processor's turn at the memory.
    Turn,
    /// Sprite 0 touches another.
    Touch,
}

const KINDS: usize = 9;

#[derive(Clone, Copy, PartialEq)]
enum Edge {
    Control,
    Pixel,
    /// A copy's, which reads as at dot 2 when it falls just after the rest
    /// near the sync.
    Copy,
    CopyPixel,
    /// Only a clock counts.
    None,
}

#[derive(Clone, Copy)]
struct Event {
    dot: i32,
    edge: Edge,
    /// Clocks from the edge.
    off: i32,
    /// The clock it's at, or never in this line.
    at: i32,
}

impl Event {
    const NONE: Event = Event {
        dot: 0,
        edge: Edge::None,
        off: 0,
        at: NEVER,
    };

    fn new(dots: &Dots, dot: i32, edge: Edge, off: i32) -> Event {
        let mut e = Event {
            dot,
            edge,
            off,
            at: NEVER,
        };
        e.place(dots);
        e
    }

    fn place(&mut self, dots: &Dots) {
        if self.edge == Edge::None || self.dot < 0 {
            return;
        }
        let copy = matches!(self.edge, Edge::Copy | Edge::CopyPixel);
        let dot = if copy && self.dot == 2 + dots.left {
            2
        } else {
            self.dot
        };
        self.at = if dot >= dots.total {
            NEVER
        } else if matches!(self.edge, Edge::Control | Edge::Copy) {
            dots.control(dot) + self.off
        } else {
            dots.pixel(dot) + self.off
        };
    }
}

/// The parts of a line, and of a frame.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Part {
    /// The sync's, whose end only counts if no sync comes before.
    Sync,
    Start,
    Display,
    End,
}

/// What the processor asked the memory for.
#[derive(Clone, Copy, PartialEq)]
enum Request {
    None,
    /// It hasn't had its turn. The clock it came at.
    Waits(i32),
    /// Its turn came, and the processor may go on at the event's clock.
    Runs,
}

/// The copy within the memory.
#[derive(Clone, Copy, PartialEq)]
enum Copying {
    Idle,
    Waits,
    /// Which step of a word comes next.
    Runs(u8),
}

/// A line of sprites.
#[derive(Clone)]
struct Sprites {
    /// 32 pixels are left of the picture.
    pixels: [u16; WIDEST + 64],
    /// Where sprite 0 touches another, a bit each.
    touches: [u64; (WIDEST + 64) / 64],
    any: bool,
    touched: bool,
    overflow: bool,
}

impl Sprites {
    fn new() -> Sprites {
        Sprites {
            pixels: [0; WIDEST + 64],
            touches: [0; (WIDEST + 64) / 64],
            any: false,
            touched: false,
            overflow: false,
        }
    }

    fn fields(&mut self, io: &mut Io) -> Done {
        io.bool(&mut self.any)?;
        io.bool(&mut self.touched)?;
        io.bool(&mut self.overflow)?;
        // Only what's there: a blank one is found blank again.
        if io.loads() {
            self.pixels.fill(0);
            self.touches.fill(0);
        }
        if self.any {
            io.words(&mut self.pixels)?;
        }
        if self.touched {
            for t in &mut self.touches {
                let mut halves = [*t as u32, (*t >> 32) as u32];
                io.u32(&mut halves[0])?;
                io.u32(&mut halves[1])?;
                *t = u64::from(halves[0]) | u64::from(halves[1]) << 32;
            }
        }
        Ok(())
    }

    fn clear(&mut self) {
        if self.any {
            self.pixels.fill(0);
        }
        if self.touched {
            self.touches.fill(0);
        }
        self.any = false;
        self.touched = false;
        self.overflow = false;
    }
}

/// A row's part of a sprite, 16 pixels wide.
#[derive(Clone, Copy, Default)]
struct Cell {
    first: bool,
    x: u16,
    /// Where its row is in memory.
    addr: u16,
    /// The third word of its entry in the table, and the fourth.
    high: bool,
    look: u16,
}

/// The row on its way out.
#[derive(Clone)]
pub struct Row {
    /// There is one, and not all of it is out.
    pub on: bool,
    /// The first dot of its display part, and its pixels.
    pub dot: i32,
    pub width: i32,
    layers: u16,
    /// The frame's memory went to the copies, and the screen is empty.
    burst: bool,
    /// The background's line, its first column, and the pixel in that.
    y: u16,
    column: u16,
    fine: u16,
    /// Two planes only: 0 none, 1 the first two, 2 the others.
    planes: u8,
    size: u8,
    /// Columns read so far: their place in the map, and both words.
    maps: i32,
    lows: i32,
    highs: i32,
    map: [u16; WIDEST / 8 + 1],
    low: [u16; WIDEST / 8 + 1],
    /// The background's pixels, from the first column's first.
    pixels: [u8; WIDEST + 8],
}

impl Row {
    fn fields(&mut self, io: &mut Io) -> Done {
        io.bool(&mut self.on)?;
        io.u8(&mut self.planes)?;
        // The rest is found as the next one starts.
        if !self.on {
            return Ok(());
        }
        io.when(&mut self.dot)?;
        io.i32(&mut self.width)?;
        for v in [
            &mut self.layers,
            &mut self.y,
            &mut self.column,
            &mut self.fine,
        ] {
            io.u16(v)?;
        }
        io.bool(&mut self.burst)?;
        io.u8(&mut self.size)?;
        for v in [&mut self.maps, &mut self.lows, &mut self.highs] {
            io.i32(v)?;
            *v = (*v).clamp(0, self.map.len() as i32);
        }
        self.width = self.width.clamp(0, WIDEST as i32);
        self.fine &= 7;
        io.words(&mut self.map)?;
        io.words(&mut self.low)?;
        io.bytes(&mut self.pixels)
    }

    fn columns(&self) -> i32 {
        (self.width + i32::from(self.fine) + 7) / 8
    }
}

/// Eight bits as eight bytes, the highest first.
const SPREAD: [u64; 256] = {
    let mut table = [0; 256];
    let mut i = 0;
    while i < 256 {
        let mut bit = 0;
        while bit < 8 {
            if i >> (7 - bit) & 1 != 0 {
                table[i] |= 1 << (bit * 8);
            }
            bit += 1;
        }
        i += 1;
    }
    table
};

#[derive(Clone)]
pub struct Vdc {
    /// Clocks from the end of the processor's access to the memory until it
    /// may go on.
    release: i32,
    pub vram: Box<[u16; 0x8000]>,
    table: [u16; 256],

    // The registers.
    select: u8,
    write_to: u16,
    read_from: u16,
    low: u8,
    buffer: u16,
    control: u16,
    compare: u16,
    scroll_x: u16,
    scroll_y: u16,
    mode: u16,
    hsr: u16,
    hdr: u16,
    vsr: u16,
    vdr: u16,
    vcr: u16,
    copies: u16,
    source: u16,
    target: u16,
    length: u16,
    table_from: u16,

    flags: u8,
    /// When each flag was set.
    since: [i32; 6],
    events: [Event; KINDS],
    /// The first event's clock.
    pub next: i32,

    // The line's parts.
    part: Part,
    /// The first dot of the display part, and the first after it.
    from: i32,
    to: i32,
    /// The part before the display was too short for the background to
    /// start again.
    short: bool,
    /// Which event of [`What::Compare`] and [`What::After`] comes next.
    compare_step: u8,
    after_step: u8,

    // The frame's.
    vertical: Part,
    lines: u16,
    /// The sync came, and the next line starts its part.
    sync: bool,
    /// This line shows a row, and so did the last.
    row_line: bool,
    was_row: bool,
    /// The next row is the picture's first.
    first: bool,
    burst: bool,
    /// The memory, sprite and map modes, for the whole frame.
    frame_mode: u16,

    // The rows.
    number: u16,
    restart: bool,
    advanced: bool,
    matched: bool,
    /// Until when the match can still ask.
    match_until: i32,
    reload: bool,
    reloading: bool,
    layers: u16,
    y: u16,
    column: u16,
    pub row: Row,
    sprites: Sprites,
    next_sprites: Sprites,
    cells: [Cell; 16],
    cell_count: usize,
    /// Touches count from this clock on.
    touch_from: i32,

    // Who has the memory.
    request: Request,
    reading: bool,
    request_at: u16,
    request_data: u16,
    /// The dots the background's reads take, after the first and up to the
    /// second, and the sprites'.
    background: (i32, i32),
    sprites_busy: (i32, i32),

    // The copies.
    table_asked: bool,
    /// From which dot on the table has the memory.
    table_busy: Option<i32>,
    table_step: u8,
    /// Until when the table's end can still ask.
    done_until: i32,
    copying: Copying,
    /// From which dot on the copy has the memory.
    copy_busy: Option<i32>,
    copy_last: bool,
    copy_word: (u16, u16, u16),
    copy_data: u16,
    /// How many more words may start.
    copy_words: Option<u8>,
    /// A copy asked for starts now, and not at the end of the picture.
    copy_open: bool,
    /// One asked for is lost.
    copy_lost: bool,
}

impl Vdc {
    pub fn new(dots: &Dots, release: i32) -> Vdc {
        let mut vdc = Vdc {
            release,
            vram: vec![0; 0x8000].try_into().unwrap(),
            table: [0; 256],
            select: 0,
            write_to: 0,
            read_from: 0,
            low: 0,
            buffer: 0,
            control: 0,
            compare: 0,
            scroll_x: 0,
            scroll_y: 0,
            mode: 0,
            hsr: 0x0202,
            hdr: 0x031F,
            vsr: 0x1702,
            vdr: 0x00DF,
            vcr: 0x000C,
            copies: 0,
            source: 0,
            target: 0,
            length: 0,
            table_from: 0,
            flags: 0,
            since: [0; 6],
            events: [Event::NONE; KINDS],
            next: 0,
            part: Part::Sync,
            from: 0,
            to: 0,
            short: false,
            compare_step: 0,
            after_step: 0,
            vertical: Part::Sync,
            lines: 2,
            sync: false,
            row_line: false,
            was_row: false,
            first: false,
            burst: true,
            frame_mode: 0,
            number: 0,
            restart: false,
            advanced: false,
            matched: false,
            match_until: -1,
            reload: false,
            reloading: false,
            layers: 0,
            y: 0,
            column: 0,
            row: Row {
                on: false,
                dot: 0,
                width: 0,
                layers: 0,
                burst: true,
                y: 0,
                column: 0,
                fine: 0,
                planes: 0,
                size: 0,
                maps: 0,
                lows: 0,
                highs: 0,
                map: [0; WIDEST / 8 + 1],
                low: [0; WIDEST / 8 + 1],
                pixels: [0; WIDEST + 8],
            },
            sprites: Sprites::new(),
            next_sprites: Sprites::new(),
            cells: [Cell::default(); 16],
            cell_count: 0,
            touch_from: 0,
            request: Request::None,
            reading: false,
            request_at: 0,
            request_data: 0,
            background: (NEVER, NEVER),
            sprites_busy: (0, 0),
            table_asked: false,
            table_busy: None,
            table_step: 0,
            done_until: -1,
            copying: Copying::Idle,
            copy_busy: None,
            copy_last: false,
            copy_word: (0, 0, 0),
            copy_data: 0,
            copy_words: None,
            copy_open: true,
            copy_lost: false,
        };
        vdc.start_line(dots, 0);
        vdc
    }

    /// All of it, but for what [`Vdc::next`] is found from.
    pub fn fields(&mut self, io: &mut Io) -> Done {
        io.words(&mut self.vram[..])?;
        io.words(&mut self.table)?;
        io.u8(&mut self.select)?;
        io.u8(&mut self.low)?;
        for v in [
            &mut self.write_to,
            &mut self.read_from,
            &mut self.buffer,
            &mut self.control,
            &mut self.compare,
            &mut self.scroll_x,
            &mut self.scroll_y,
            &mut self.mode,
            &mut self.hsr,
            &mut self.hdr,
            &mut self.vsr,
            &mut self.vdr,
            &mut self.vcr,
            &mut self.copies,
            &mut self.source,
            &mut self.target,
            &mut self.length,
            &mut self.table_from,
            &mut self.lines,
            &mut self.frame_mode,
            &mut self.number,
            &mut self.layers,
            &mut self.y,
            &mut self.column,
            &mut self.request_at,
            &mut self.request_data,
            &mut self.copy_word.0,
            &mut self.copy_word.1,
            &mut self.copy_word.2,
            &mut self.copy_data,
        ] {
            io.u16(v)?;
        }
        for v in [
            &mut self.short,
            &mut self.sync,
            &mut self.row_line,
            &mut self.was_row,
            &mut self.first,
            &mut self.burst,
            &mut self.restart,
            &mut self.advanced,
            &mut self.matched,
            &mut self.reload,
            &mut self.reloading,
            &mut self.reading,
            &mut self.table_asked,
            &mut self.copy_last,
            &mut self.copy_open,
            &mut self.copy_lost,
        ] {
            io.bool(v)?;
        }
        for v in [
            &mut self.from,
            &mut self.to,
            &mut self.match_until,
            &mut self.touch_from,
            &mut self.background.0,
            &mut self.background.1,
            &mut self.sprites_busy.0,
            &mut self.sprites_busy.1,
            &mut self.done_until,
        ]
        .into_iter()
        .chain(&mut self.since)
        {
            io.when(v)?;
        }
        io.u8(&mut self.flags)?;
        self.flags &= 0x3F;
        io.u8(&mut self.compare_step)?;
        io.u8(&mut self.after_step)?;
        io.u8(&mut self.table_step)?;
        const PARTS: [Part; 4] = [Part::Sync, Part::Start, Part::Display, Part::End];
        io.one_of(&mut self.part, &PARTS)?;
        io.one_of(&mut self.vertical, &PARTS)?;
        for e in &mut self.events {
            io.when(&mut e.dot)?;
            const EDGES: [Edge; 5] = [
                Edge::None,
                Edge::Control,
                Edge::Pixel,
                Edge::Copy,
                Edge::CopyPixel,
            ];
            io.one_of(&mut e.edge, &EDGES)?;
            io.when(&mut e.off)?;
            io.when(&mut e.at)?;
        }
        io.maybe(&mut self.table_busy)?;
        io.maybe(&mut self.copy_busy)?;
        let mut words = self.copy_words.map(i32::from);
        io.maybe(&mut words)?;
        self.copy_words = words.map(|n| n as u8);
        // What it's doing, and the step or the clock.
        let (mut what, mut at) = match self.request {
            Request::None => (0, 0),
            Request::Waits(at) => (1, at),
            Request::Runs => (2, 0),
        };
        io.u8(&mut what)?;
        io.when(&mut at)?;
        self.request = match what {
            1 => Request::Waits(at),
            2 => Request::Runs,
            _ => Request::None,
        };
        let (mut what, mut step) = match self.copying {
            Copying::Idle => (0, 0),
            Copying::Waits => (1, 0),
            Copying::Runs(step) => (2, step),
        };
        io.u8(&mut what)?;
        io.u8(&mut step)?;
        self.copying = match what {
            1 => Copying::Waits,
            2 => Copying::Runs(step),
            _ => Copying::Idle,
        };
        for c in &mut self.cells {
            io.bool(&mut c.first)?;
            io.bool(&mut c.high)?;
            io.u16(&mut c.x)?;
            io.u16(&mut c.addr)?;
            io.u16(&mut c.look)?;
            c.x = c.x.min(0x40F);
        }
        io.place(&mut self.cell_count, 16)?;
        self.row.fields(io)?;
        self.sprites.fields(io)?;
        self.next_sprites.fields(io)?;
        self.find_next();
        Ok(())
    }

    /// Whether the next event starts a row.
    #[inline]
    pub fn starts_row(&self) -> bool {
        self.after_step == 0 && self.at(What::After) == self.next
    }

    /// Whether it had asked for its interrupt by `clock`.
    #[inline]
    pub fn asks(&self, clock: i32) -> bool {
        self.flags != 0 && (0..6).any(|i| self.flags >> i & 1 != 0 && self.since[i] <= clock)
    }

    fn flag(&mut self, flag: u8, at: i32) {
        if self.flags & flag == 0 {
            self.flags |= flag;
            self.since[flag.trailing_zeros() as usize] = at;
        }
    }

    // ----- events --------------------------------------------------------------

    fn set(&mut self, what: What, event: Event) {
        self.events[what as usize] = event;
    }

    fn clear(&mut self, what: What) {
        self.events[what as usize] = Event::NONE;
    }

    fn at(&self, what: What) -> i32 {
        self.events[what as usize].at
    }

    fn find_next(&mut self) {
        self.next = self.events.iter().map(|e| e.at).min().unwrap_or(NEVER);
    }

    /// What's due at `at`, the first event's clock.
    pub fn step(&mut self, dots: &Dots) {
        let at = self.next;
        let i = self.events.iter().position(|e| e.at == at).unwrap_or(0);
        let event = std::mem::replace(&mut self.events[i], Event::NONE);
        match i {
            i if i == What::Compare as usize => self.compare_row(dots, event),
            i if i == What::Cut as usize => self.cut(dots, event.dot),
            i if i == What::Part as usize => self.next_part(dots, event),
            i if i == What::Before as usize => self.before_row(),
            i if i == What::After as usize => self.after_start(dots, event),
            i if i == What::Table as usize => self.copy_table(dots, event),
            i if i == What::Copy as usize => self.copy_step(dots, event),
            i if i == What::Turn as usize => self.turn(dots, event),
            _ => self.touch(dots, event.at),
        }
        self.find_next();
    }

    /// The dots changed their length.
    pub fn replace(&mut self, dots: &Dots) {
        for e in &mut self.events {
            e.place(dots);
        }
        self.find_turn(dots);
        self.find_next();
    }

    /// A line of so many dots is over, and `line` clocks.
    pub fn next_line(&mut self, dots: &Dots, total: i32, line: i32) {
        for (i, e) in self.events.iter_mut().enumerate() {
            if e.at != NEVER {
                e.at -= line;
                if e.edge != Edge::None {
                    e.dot -= total;
                }
                continue;
            }
            if e.edge == Edge::None {
                continue;
            }
            // The parts count on through the sync's first dots, and what's
            // left after those is cut.
            let past = e.dot - total;
            let last = match i {
                i if i == What::Part as usize => 3,
                i if i == What::Before as usize => 2,
                _ => NEVER,
            };
            if past > last {
                *e = Event::NONE;
                continue;
            }
            e.dot = if last == NEVER {
                dots.carry(e.dot, total)
            } else {
                past
            };
            e.place(dots);
        }
        let carry = |dot: i32| {
            if dot == NEVER {
                NEVER
            } else {
                dots.carry(dot, total)
            }
        };
        self.background = (carry(self.background.0), carry(self.background.1));
        self.sprites_busy = (carry(self.sprites_busy.0), carry(self.sprites_busy.1));
        self.table_busy = self.table_busy.map(carry);
        self.copy_busy = self.copy_busy.map(carry);
        self.from -= total;
        self.to -= total;
        for clock in [
            &mut self.match_until,
            &mut self.done_until,
            &mut self.touch_from,
        ]
        .into_iter()
        .chain(&mut self.since)
        {
            *clock = clock.saturating_sub(line);
        }
        if let Request::Waits(at) = &mut self.request {
            *at -= line;
        }
        self.start_line(dots, if dots.left == 7 { 18 } else { 10 });
        self.find_turn(dots);
        self.find_next();
    }

    fn start_line(&mut self, dots: &Dots, dot: i32) {
        self.set(What::Cut, Event::new(dots, dot, Edge::Control, 0));
        self.find_next();
    }

    /// The frame's sync starts.
    pub fn next_frame(&mut self) {
        self.sync = true;
        self.restart = false;
    }

    // ----- the parts of a line -------------------------------------------------

    fn start_part(&mut self, dots: &Dots, dot: i32) {
        self.part = Part::Start;
        self.from = dot + 8 * (i32::from(self.hsr >> 8 & 0x7F) + 1);
        self.set(What::Part, Event::new(dots, self.from, Edge::Control, 0));
        self.set(
            What::Before,
            Event::new(dots, self.from - 1, Edge::Control, 0),
        );
        // The background's reads for a row that will show. When they end
        // isn't known until the row starts.
        if self.vertical == Part::Display && !self.burst {
            let still = self.background.1 != NEVER && self.background.1 > dot;
            let from = if still {
                self.background.0
            } else {
                self.from + 2
            };
            self.background = (from, NEVER);
        } else {
            self.background = (NEVER, NEVER);
        }
        self.find_turn(dots);
    }

    fn cut(&mut self, dots: &Dots, dot: i32) {
        let cut = self.part == Part::Display;
        if cut {
            self.end_display(dots, dot);
        }
        self.short = cut && self.hsr >> 8 & 0x7F < 2;
        self.start_part(dots, dot);
    }

    fn end_display(&mut self, dots: &Dots, dot: i32) {
        self.to = dot;
        self.compare_step = 0;
        let compare = dots.later(dot, 16);
        self.set(What::Compare, Event::new(dots, compare, Edge::Control, 0));
    }

    fn next_part(&mut self, dots: &Dots, event: Event) {
        let dot = event.dot;
        let length = |v: u16| 8 * (i32::from(v) + 1);
        match self.part {
            Part::Start => {
                self.part = Part::Display;
                self.to = dot + length(self.hdr & 0x7F);
                self.set(What::Part, Event::new(dots, self.to, Edge::Control, 0));
                // A row that starts too soon takes the comparison of the
                // one before with it.
                if self.at(What::Compare) != NEVER && self.compare_step == 0 {
                    self.clear(What::Compare);
                }
                self.row_line = self.vertical == Part::Display;
                self.next_vertical();
                if self.reloading {
                    self.reload = false;
                }
                self.copy_lost = false;
                if self.row_line && !self.burst {
                    self.background.1 = self.to + 18;
                }
                self.after_step = 0;
                self.set(What::After, Event::new(dots, dot, Edge::Pixel, 0));
                self.find_turn(dots);
            }
            Part::Display => {
                self.part = Part::End;
                let end = dot + length(self.hdr >> 8 & 0x7F);
                self.set(What::Part, Event::new(dots, end, Edge::Control, 0));
                self.end_display(dots, dot);
            }
            Part::End => {
                self.part = Part::Sync;
                let end = dot + length(self.hsr & 0x1F);
                self.set(What::Part, Event::new(dots, end, Edge::Control, 0));
            }
            Part::Sync => {
                self.short = false;
                self.start_part(dots, dot);
            }
        }
    }

    /// The part of the frame the next line is in, and the lines after it.
    fn vertical_after(&self) -> (Part, u16) {
        if self.sync {
            return (Part::Sync, self.vsr & 0x1F);
        }
        if self.lines > 0 {
            return (self.vertical, self.lines - 1);
        }
        match self.vertical {
            Part::Sync => (Part::Start, self.vsr >> 8),
            Part::Start => (Part::Display, self.vdr & 0x1FF),
            Part::Display => (Part::End, self.vcr & 0xFF),
            Part::End => (Part::Sync, self.vsr & 0x1F),
        }
    }

    fn next_vertical(&mut self) {
        let was = self.vertical;
        (self.vertical, self.lines) = self.vertical_after();
        self.sync = false;
        if self.vertical == Part::Display && was != Part::Display {
            self.first = true;
        }
    }

    fn before_row(&mut self) {
        if self.vertical_after() == (Part::Sync, 0) {
            self.burst = self.control & (BACKGROUND | SPRITES) == 0;
        }
        if self.vertical == Part::Display {
            self.layers = self.control & (BACKGROUND | SPRITES);
            self.row.planes = match (self.frame_mode & 3, self.mode & 0x80) {
                (3, 0) => 1,
                (3, _) => 2,
                _ => 0,
            };
            self.reloading = self.reload;
        }
    }

    fn after_start(&mut self, dots: &Dots, event: Event) {
        let next = |step| dots.later(event.dot, step);
        match self.after_step {
            0 => {
                self.after_step = if self.row_line {
                    self.start_row(dots, event.dot);
                    2
                } else {
                    1
                };
                if self.row_line {
                    if self.sprites.overflow {
                        self.set(What::After, Event::new(dots, next(9), Edge::Control, 0));
                    }
                } else if self.was_row {
                    self.start_blank(dots, event.dot);
                    self.set(What::After, Event::new(dots, next(6), Edge::Pixel, 0));
                }
                self.was_row = self.row_line;
            }
            1 => {
                self.frame_mode = self.mode & 0x7F;
                if self.control & 0x08 != 0 {
                    self.flag(BLANK, event.at);
                }
            }
            _ => {
                if self.control & 0x02 != 0 {
                    self.flag(OVERFLOW, event.at);
                }
            }
        }
    }

    fn start_row(&mut self, dots: &Dots, dot: i32) {
        std::mem::swap(&mut self.sprites, &mut self.next_sprites);
        self.next_sprites.clear();
        if self.burst || self.layers & SPRITES == 0 {
            self.sprites.clear();
        }
        // Too short a time without a picture leaves the background where
        // it was, but for the pixel within its first tile.
        if self.short {
            let on = (dots.total - dots.left) as u16 / 8;
            self.column = self.column.wrapping_add(on);
        } else {
            self.column = self.scroll_x >> 3;
            if self.first {
                self.y = self.scroll_y;
                self.first = false;
            } else if self.reloading {
                self.y = self.scroll_y.wrapping_add(1);
            } else if self.advanced {
                self.y = self.y.wrapping_add(1);
            }
        }
        self.reloading = false;
        self.advanced = false;
        let row = &mut self.row;
        row.on = true;
        row.dot = dot;
        row.width = (self.to - dot).clamp(0, WIDEST as i32);
        row.layers = self.layers;
        row.burst = self.burst;
        row.y = self.y;
        row.column = self.column;
        row.fine = self.scroll_x & 7;
        row.size = (self.frame_mode >> 4 & 7) as u8;
        (row.maps, row.lows, row.highs) = (0, 0, 0);
        self.touch_from = i32::MIN;
        self.find_touch(dots);
    }

    // ----- the rows ------------------------------------------------------------

    fn compare_row(&mut self, dots: &Dots, event: Event) {
        let next = dots.later(event.dot, 1);
        match self.compare_step {
            0 => {
                if self.restart {
                    self.number = 0;
                } else {
                    self.number = (self.number + 1) & 0x3FF;
                }
                self.advanced = true;
                self.restart = self.vertical == Part::Start && self.lines == 0;
                self.matched = (self.number + 64) & 0x3FF == self.compare & 0x3FF;
                if self.vertical == Part::Display && !self.row_line && !self.burst {
                    self.stop_copy(event.dot);
                    self.copy_open = false;
                    self.copy_lost = true;
                }
                self.compare_step = 1;
                self.set(What::Compare, Event::new(dots, next, Edge::Control, 0));
            }
            1 => {
                if self.matched {
                    self.match_until = event.at + dots.length - 2;
                    if self.control & 0x04 != 0 {
                        self.flag(RASTER, event.at);
                    }
                }
                self.next_sprites.clear();
                self.cell_count = 0;
                if self.vertical == Part::Display && !self.burst {
                    self.find_sprites(dots);
                    self.compare_step = 2;
                    self.set(What::Compare, Event::new(dots, next, Edge::Pixel, 0));
                    self.find_turn(dots);
                }
            }
            _ => self.read_sprites(),
        }
    }

    /// The sprites in the row that's next, up to as many as there's time to
    /// read.
    fn find_sprites(&mut self, dots: &Dots) {
        let dots_each = match self.frame_mode >> 2 & 3 {
            0 | 1 => 4,
            2 => 8,
            _ => 16,
        };
        let display = 8 * (i32::from(self.hdr & 0x7F) + 1);
        let free = (dots.total / 8 * 8 - (display + 16)).max(0);
        let limit = (free / dots_each).min(16) as usize;
        let row = self.number + 64;
        let mut count = 0;
        'all: for (i, s) in self.table.as_chunks::<4>().0.iter().enumerate() {
            let line = row.wrapping_sub(s[0] & 0x3FF);
            if line >= 64 {
                continue;
            }
            let look = s[3];
            let height: u16 = match look >> 12 & 3 {
                0 => 16,
                1 => 32,
                _ => 64,
            };
            if line >= height {
                continue;
            }
            let line = if look & 0x8000 != 0 {
                height - 1 - line
            } else {
                line
            };
            let wide = look >> 8 & 1;
            // A large sprite starts at a multiple of its size.
            let number = s[2] >> 1 & 0x3FF & !(wide | (height / 16 - 1) << 1);
            for side in 0..=wide {
                if count == limit {
                    self.next_sprites.overflow = true;
                    break 'all;
                }
                let column = if look & 0x0800 != 0 {
                    wide - side
                } else {
                    side
                };
                self.cells[count] = Cell {
                    first: i == 0,
                    x: (s[1] & 0x3FF) + side * 16,
                    addr: number * 64 + column * 64 + line / 16 * 128 + line % 16,
                    high: s[2] & 1 != 0,
                    look,
                };
                count += 1;
            }
        }
        self.cell_count = count;
        let from = self.to + 18;
        self.sprites_busy = (from, from + count as i32 * dots_each);
    }

    fn read_sprites(&mut self) {
        let two = self.frame_mode >> 2 & 3 == 1;
        let line = &mut self.next_sprites;
        for cell in &self.cells[..self.cell_count] {
            let word = |plane: u16| {
                let word = self.vram[usize::from((cell.addr + plane * 16) & 0x7FFF)];
                if cell.look & 0x0800 != 0 {
                    word.reverse_bits()
                } else {
                    word
                }
            };
            let planes = match (two, cell.high) {
                (false, _) => [word(0), word(1), word(2), word(3)],
                (true, false) => [word(0), word(1), 0, 0],
                (true, true) => [word(2), word(3), 0, 0],
            };
            if planes == [0; 4] {
                continue;
            }
            line.any = true;
            let color =
                0x100 | (cell.look & 0x0F) << 4 | if cell.look & 0x80 != 0 { FRONT } else { 0 };
            for i in 0..16 {
                let bit = |p: u16| p >> (15 - i) & 1;
                let v = bit(planes[0])
                    | bit(planes[1]) << 1
                    | bit(planes[2]) << 2
                    | bit(planes[3]) << 3;
                if v == 0 {
                    continue;
                }
                let x = usize::from(cell.x) + i;
                let there = &mut line.pixels[x];
                if *there == 0 {
                    // Bit 14: it's sprite 0's.
                    *there = color | v | u16::from(cell.first) << 14;
                } else if *there & 0x4000 != 0 && !cell.first {
                    line.touches[x / 64] |= 1 << (x % 64);
                    line.touched = true;
                }
            }
        }
    }

    /// Wait for sprite 0's next touch, if anyone wants to know.
    fn find_touch(&mut self, dots: &Dots) {
        self.clear(What::Touch);
        if !self.row.on || !self.sprites.touched || self.control & 1 == 0 || self.flags & HIT != 0 {
            return;
        }
        for (i, bits) in self.sprites.touches.iter().enumerate() {
            let mut bits = *bits;
            while bits != 0 {
                let x = (i * 64) as i32 + bits.trailing_zeros() as i32 - 32;
                bits &= bits - 1;
                if !(0..self.row.width).contains(&x) {
                    continue;
                }
                let e = Event::new(dots, self.row.dot + DELAY + x, Edge::Pixel, 0);
                if e.at >= self.touch_from {
                    return self.set(What::Touch, e);
                }
            }
        }
    }

    fn touch(&mut self, _dots: &Dots, at: i32) {
        self.flag(HIT, at);
    }

    /// Read the row's background as far as the chip has by dot `until`.
    pub fn read_row(&mut self, until: i32) {
        let row = &mut self.row;
        if row.burst || row.layers & BACKGROUND == 0 {
            return;
        }
        let columns = row.columns();
        // How many of the words read every eight dots, the first at `lead`.
        let by = |lead: i32| ((until - row.dot - lead + 7).div_euclid(8)).clamp(0, columns);
        let (maps, lows, highs) = (by(4), by(16), by(18));
        let (across, down) = (
            [31, 63, 127, 127][usize::from(row.size & 3)],
            if row.size & 4 != 0 { 63 } else { 31 },
        );
        let line = (row.y >> 3 & down) * (across + 1);
        for i in row.maps..maps {
            let column = row.column.wrapping_add(i as u16) & across;
            row.map[i as usize] = self.vram[usize::from(line + column)];
        }
        row.maps = row.maps.max(maps);
        let word = |map: u16, second: u16| {
            self.vram[usize::from((map & 0x7FF) * 16 + (row.y & 7) + second * 8) & 0x7FFF]
        };
        for i in row.lows as usize..lows.max(row.lows) as usize {
            row.low[i] = match row.planes {
                2 => 0,
                _ => word(row.map[i], 0),
            };
        }
        row.lows = row.lows.max(lows);
        for i in row.highs as usize..highs.max(row.highs) as usize {
            let map = row.map[i];
            let low = row.low[i];
            let high = match row.planes {
                1 => 0,
                _ => word(map, 1),
            };
            let spread = |v: u16| SPREAD[usize::from(v & 0xFF)];
            let pixels = spread(low)
                | (spread(low >> 8) << 1)
                | (spread(high) << 2)
                | (spread(high >> 8) << 3)
                | (u64::from(map >> 12) * 0x1010_1010_1010_1010);
            row.pixels[i * 8..i * 8 + 8].copy_from_slice(&pixels.to_le_bytes());
        }
        row.highs = row.highs.max(highs);
    }

    /// The row's pixels from `from` on, as the color chip gets them.
    pub fn pixels(&self, from: usize, out: &mut [u16]) {
        let row = &self.row;
        if row.burst {
            return out.fill(0x100);
        }
        if row.layers & BACKGROUND == 0 {
            out.fill(0);
        } else {
            let from = from + usize::from(row.fine);
            for (o, p) in out.iter_mut().zip(&row.pixels[from..]) {
                *o = if p & 0x0F == 0 { 0 } else { u16::from(*p) };
            }
        }
        if self.sprites.any {
            for (o, s) in out.iter_mut().zip(&self.sprites.pixels[from + 32..]) {
                if *s != 0 && (*s & FRONT != 0 || *o == 0) {
                    *o = s & 0x1FF;
                }
            }
        }
    }

    // ----- the memory's turns --------------------------------------------------

    /// The processor may not have its access end at `clock`: it waits for
    /// the one before.
    #[inline]
    pub fn blocks(&self, clock: i32) -> bool {
        match self.request {
            Request::None => false,
            Request::Waits(_) => true,
            Request::Runs => self.at(What::Turn) > clock,
        }
    }

    /// Whether a port's access waits for the memory.
    #[inline]
    pub fn waits(&self, port: u32, write: bool) -> bool {
        self.request != Request::None
            && port & 2 != 0
            && (self.select == 2 || write && self.select < 2)
    }

    fn ask(&mut self, dots: &Dots, at: i32) {
        self.request = Request::Waits(at);
        self.find_turn(dots);
        self.find_next();
    }

    /// Find the dot in this line whose turn the request that waits gets.
    fn find_turn(&mut self, dots: &Dots) {
        let Request::Waits(at) = self.request else {
            return;
        };
        self.clear(What::Turn);
        // The sprites' and the copies' places in the modes that read ahead.
        let mode = self.frame_mode & 3;
        let ahead = if mode == 3 { 4 } else { 0 };
        let first = dots.at(at + 3 - dots.half()).max(0);
        for dot in first..dots.total {
            let phase = dots.phase(dot);
            if phase & 1 != 0 || !dots.active(dot) || dots.pixel(dot) - 3 < at {
                continue;
            }
            if self.table_busy.is_some_and(|b| dot >= b) || self.copy_busy.is_some_and(|b| dot >= b)
            {
                return;
            }
            let to = dots.later(dot, ahead);
            let free = if to > self.background.0 && to <= self.background.1 {
                match mode {
                    0 => true,
                    3 => false,
                    _ => phase == 6,
                }
            } else if to > self.sprites_busy.0 && to <= self.sprites_busy.1 {
                false
            } else {
                mode != 3 || phase & 3 == 2
            };
            if free {
                self.set(What::Turn, Event::new(dots, dot, Edge::Pixel, -3));
                return;
            }
        }
    }

    fn turn(&mut self, dots: &Dots, event: Event) {
        if self.request == Request::Runs {
            self.request = Request::None;
            return;
        }
        let mode = self.frame_mode & 3;
        let time = if self.reading {
            self.buffer = self.vram[usize::from(self.read_from & 0x7FFF)];
            self.read_from = self.read_from.wrapping_add(self.step_by());
            [4, 5, 5, 9][usize::from(mode)]
        } else {
            if self.row.on {
                self.read_row(event.dot);
            }
            self.store(self.request_at, self.request_data);
            if mode == 3 { 7 } else { 3 }
        };
        self.request = Request::Runs;
        let done = dots.later(event.dot, time);
        self.set(
            What::Turn,
            Event::new(dots, done, Edge::Pixel, self.release),
        );
    }

    fn step_by(&self) -> u16 {
        [1, 32, 64, 128][usize::from(self.control >> 11 & 3)]
    }

    /// The memory ends halfway through the addresses.
    #[inline]
    fn store(&mut self, addr: u16, value: u16) {
        if addr < 0x8000 {
            self.vram[usize::from(addr)] = value;
        }
    }

    // ----- the copies ----------------------------------------------------------

    /// Dots for a word.
    fn word_dots(&self) -> i32 {
        if self.frame_mode & 3 == 3 { 8 } else { 4 }
    }

    /// The first dot from `dot` on where a copy's word can start.
    fn word_from(&self, dots: &Dots, dot: i32) -> i32 {
        let long = self.word_dots() == 8;
        let mut dot = dot;
        loop {
            // Past the line's end the eights go on as if there were no
            // rest: the event is carried over.
            let phase = if dot < dots.total {
                dots.phase(dot)
            } else {
                (dot - dots.total + (dots.total & 7) - 2) & 7
            };
            let active = dot >= dots.total || dots.active(dot);
            if active && if long { phase == 1 } else { phase & 3 == 3 } {
                return dot;
            }
            dot += 1;
        }
    }

    fn start_blank(&mut self, dots: &Dots, dot: i32) {
        self.copy_open = true;
        let first = self.word_from(dots, dot);
        if self.table_asked || self.copies & TABLE_REPEATS != 0 {
            self.table_asked = false;
            self.table_busy = Some(first);
            self.table_step = 0;
            self.stop_copy(dot);
            let from = dots.later(dot, 8);
            self.set(What::Table, Event::new(dots, from, Edge::CopyPixel, 0));
        } else if self.copying == Copying::Waits {
            self.start_copy(dots, first);
        }
        self.find_turn(dots);
    }

    fn copy_table(&mut self, dots: &Dots, event: Event) {
        match self.table_step {
            0 => {
                for (i, word) in self.table.iter_mut().enumerate() {
                    *word = self.vram[usize::from(self.table_from.wrapping_add(i as u16) & 0x7FFF)];
                }
                self.table_step = 1;
                // Counted from the first word, which started before this.
                let word = self.word_dots();
                let since = event.dot - self.table_busy.unwrap_or(event.dot);
                let since = if since > 8 { since - dots.left } else { since };
                let done = dots.later(event.dot, 256 * word + word / 2 + 2 - since);
                self.set(What::Table, Event::new(dots, done, Edge::Copy, 0));
            }
            1 => {
                self.done_until = event.at + 4 * dots.length;
                if self.copies & TABLE_ASKS != 0 {
                    self.flag(TABLE_DONE, event.at);
                }
                self.table_busy = None;
                if self.copying == Copying::Waits {
                    let first = self.word_from(dots, event.dot);
                    self.start_copy(dots, first);
                }
                self.release(dots, event.at);
            }
            _ => self.flag(TABLE_DONE, event.at),
        }
    }

    fn start_copy(&mut self, dots: &Dots, dot: i32) {
        self.copying = Copying::Runs(0);
        self.copy_busy = Some(dot);
        self.copy_words = None;
        self.copy_last = false;
        let take = dots.later(dot, self.word_dots() / 2 + 1);
        self.set(What::Copy, Event::new(dots, take, Edge::CopyPixel, 0));
        self.find_turn(dots);
    }

    /// No word starts after `dot`: the picture needs the memory, or the
    /// sprites' table goes first.
    fn stop_copy(&mut self, dot: i32) {
        if let Copying::Runs(step) = self.copying {
            // A word in its last steps has the next one started already.
            let started = match step {
                0 => self.copy_busy.is_some_and(|b| b <= dot),
                1 => false,
                _ => true,
            };
            self.copy_words = Some(started.into());
        }
    }

    /// The memory is free from `clock` on.
    fn release(&mut self, dots: &Dots, clock: i32) {
        if let Request::Waits(at) = &mut self.request {
            *at = (*at).max(clock - 2);
        }
        self.find_turn(dots);
    }

    fn copy_step(&mut self, dots: &Dots, event: Event) {
        let half = self.word_dots() / 2;
        let next = |v: &mut Vdc, step, dots_on, edge, off| {
            v.copying = Copying::Runs(step);
            let dot = dots.later(event.dot, dots_on);
            v.set(What::Copy, Event::new(dots, dot, edge, off));
        };
        let Copying::Runs(step) = self.copying else {
            return;
        };
        match step {
            0 => {
                if self.copy_last {
                    return next(self, 4, 1, Edge::Copy, 0);
                }
                if self.copy_words == Some(0) {
                    self.copying = if self.table_busy.is_some() {
                        Copying::Waits
                    } else {
                        Copying::Idle
                    };
                    self.copy_busy = None;
                    self.release(dots, event.at);
                    return;
                }
                self.copy_words = self.copy_words.map(|n| n - 1);
                self.copy_word = (self.source, 0, self.length);
                self.copy_data = self.vram[usize::from(self.source & 0x7FFF)];
                next(self, 1, half - 1, Edge::CopyPixel, -1);
            }
            1 => {
                self.source = step_to(self.copy_word.0, self.copies & SOURCE_DOWN != 0);
                next(self, 2, 1, Edge::CopyPixel, 0);
            }
            2 => {
                self.copy_word.1 = self.target;
                next(self, 3, half - 1, Edge::CopyPixel, -1);
            }
            3 => {
                self.store(self.copy_word.1, self.copy_data);
                self.target = step_to(self.copy_word.1, self.copies & TARGET_DOWN != 0);
                self.copy_last = self.copy_word.2 == 0;
                self.length = self.copy_word.2.wrapping_sub(1);
                next(self, 0, 1, Edge::CopyPixel, 0);
            }
            _ => {
                self.copying = Copying::Idle;
                self.copy_busy = None;
                if self.copies & COPY_ASKS != 0 {
                    self.flag(COPY_DONE, event.at);
                }
                self.release(dots, event.at);
            }
        }
    }

    // ----- the ports -----------------------------------------------------------

    /// The status, as it was at `sample`, for a read that ends at `end`.
    pub fn status(&mut self, dots: &Dots, sample: i32, end: i32) -> u8 {
        let mut seen = 0;
        for i in 0..6 {
            if self.flags >> i & 1 != 0 && self.since[i] <= sample {
                seen |= 1 << i;
            }
        }
        self.flags &= !seen;
        if seen & HIT != 0 {
            self.touch_from = end + 1;
            self.find_touch(dots);
        }
        if seen & TABLE_DONE != 0 && end + 1 < self.done_until && self.copies & TABLE_ASKS != 0 {
            self.table_step = 2;
            let mut again = Event::NONE;
            again.at = end + 1;
            self.set(What::Table, again);
        }
        self.find_next();
        // The memory was done before the processor may go on.
        let busy = match self.request {
            Request::None => false,
            Request::Waits(_) => true,
            Request::Runs => self.at(What::Turn).saturating_sub(self.release) > sample,
        };
        seen | if busy { BUSY } else { 0 }
    }

    /// The low byte of the word read ahead, or the high one, which asks for
    /// the next at `ask`.
    pub fn read(&mut self, dots: &Dots, high: bool, ask: i32) -> u8 {
        let [low, top] = self.buffer.to_le_bytes();
        if !high {
            return low;
        }
        if self.select == 2 {
            self.reading = true;
            self.ask(dots, ask);
        }
        top
    }

    pub fn select(&mut self, value: u8) {
        self.select = value & 0x1F;
    }

    /// The first part of a write that ends at `end`: what's in time until
    /// the very clock it's taken at. It's called once all before that clock
    /// is done, and [`Vdc::write`] once all two clocks later is.
    pub fn write_early(&mut self, dots: &Dots, high: bool, value: u8, end: i32) {
        let value = u16::from(value);
        match (self.select, high) {
            (0x05, false) => {
                let on = value & !self.control;
                self.control = self.control & !0x0A | value & 0x0F;
                if on & 0x04 != 0 && end <= self.match_until {
                    self.flag(RASTER, end);
                }
                if on & 0x01 != 0 {
                    self.touch_from = self.touch_from.max(end + 2 - dots.half());
                    self.find_touch(dots);
                }
            }
            (0x09, false) => self.mode = self.mode & 0x80 | value & 0x7F,
            (0x0F, false) => {
                self.copies = self.copies & !0x12 | value & 0x13;
                if value & TABLE_ASKS != 0 && end <= self.done_until - 2 {
                    self.flag(TABLE_DONE, end);
                }
            }
            (0x13, true) if self.table_busy.is_none() => self.table_asked = true,
            _ => {}
        }
        self.find_next();
    }

    pub fn write(&mut self, dots: &Dots, high: bool, value: u8, end: i32) {
        let set = |to: &mut u16| {
            let [low, top] = to.to_le_bytes();
            *to = u16::from_le_bytes(if high { [low, value] } else { [value, top] });
        };
        match self.select {
            0x00 => set(&mut self.write_to),
            0x01 => {
                set(&mut self.read_from);
                if high {
                    self.reading = true;
                    self.ask(dots, end);
                }
            }
            0x02 if high => {
                self.request_at = self.write_to;
                self.request_data = u16::from_le_bytes([self.low, value]);
                self.write_to = self.write_to.wrapping_add(self.step_by());
                self.reading = false;
                self.ask(dots, end);
            }
            0x02 => self.low = value,
            0x05 => {
                set(&mut self.control);
                self.find_touch(dots);
            }
            0x06 => set(&mut self.compare),
            0x07 => set(&mut self.scroll_x),
            0x08 => {
                set(&mut self.scroll_y);
                self.scroll_y &= 0x1FF;
                self.reload = true;
            }
            0x09 => set(&mut self.mode),
            0x0A => set(&mut self.hsr),
            0x0B => set(&mut self.hdr),
            0x0C => set(&mut self.vsr),
            0x0D => set(&mut self.vdr),
            0x0E => set(&mut self.vcr),
            0x0F => set(&mut self.copies),
            0x10 => set(&mut self.source),
            0x11 => set(&mut self.target),
            0x12 => {
                set(&mut self.length);
                match self.copying {
                    Copying::Idle if high && !self.copy_lost => {
                        self.copying = Copying::Waits;
                        if self.copy_open && self.table_busy.is_none() {
                            // The first word that starts three clocks later.
                            let mut dot = dots.at(end + 2).max(-1) + 1;
                            while dots.control(dot) < end + 3 {
                                dot += 1;
                            }
                            let first = self.word_from(dots, dot);
                            self.start_copy(dots, first);
                        }
                    }
                    // Just after the last word, the same copy goes on.
                    Copying::Runs(0) if high => self.copy_last = false,
                    _ => {}
                }
            }
            0x13 => set(&mut self.table_from),
            _ => {}
        }
        self.find_next();
    }
}

fn step_to(addr: u16, down: bool) -> u16 {
    if down {
        addr.wrapping_sub(1)
    } else {
        addr.wrapping_add(1)
    }
}
