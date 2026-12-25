//! The Wireless Adapter: what a machine's serial port talks to when no
//! cable is in it, and games link without one.
//!
//! The adapter is a small computer with a radio. A game logs in to it
//! (each sends the other "NINTENDO" a piece at a time), then sends it
//! commands of thirty-two-bit words in Normal mode: host a room, look for
//! rooms, join one, send to and receive from the others in it. After some
//! commands the game hands the adapter the clock and waits, and the
//! adapter tells it when something has come.
//!
//! This is the adapter's end of the wire, and what it knows of the air.
//! The air itself is [`crate::link`]: it brings each adapter what the
//! others broadcast and send ([`Adapter::dirty`] asks it to).
//!
//! Written from two accounts of the protocol, with no code of either:
//! the Wireless Adapter notes in *gba-link-connection* by Rodrigo Alfonso
//! (<https://github.com/afska/gba-link-connection>, its `wireless_adapter` notes),
//! and GBATEK's "GBA Wireless Adapter". What the wire must do at each step
//! is what the games' own driver waits for.
//!
//! Not here: the adapter's own program, which a machine with no cartridge
//! downloads from it to pick a game to download. It's Nintendo's, and
//! there's no stand-in for it.

use std::collections::VecDeque;

use tessera_core::{StateError, StateReader, StateWriter};

use super::serial::Mode;
use super::{Bus, Event};

const SIODATA32: u32 = 0x120;
const SIOCNT: u32 = 0x128;
const BUSY: u16 = 0x80;
const INTERNAL: u16 = 1;
const FAST: u16 = 2;

/// What either end sends when it has nothing to say.
const NOTHING: u32 = 0x8000_0000;
const HEADER: u32 = 0x9966_0000;
/// "NINTENDO", and the adapter's kind.
const KEY: [u16; 5] = [0x494E, 0x544E, 0x4E45, 0x4F44, 0x8001];
/// The adapter's own clock is 2 MHz: a word takes this long, and it
/// leaves this long between two.
const WORD: u64 = 32 * 8;
const GAP: u64 = 700;
const FRAME: u64 = 280_896;
/// The most that can be in a room besides its host.
pub const CLIENTS: usize = 4;

// What the adapter is doing.
const IDLE: u8 = 0;
const HOST: u8 = 1;
const OPEN: u8 = 2;
const SEARCHING: u8 = 3;
const CONNECTING: u8 = 4;
const CLIENT: u8 = 5;

// The adapter's commands to the game, while it has the clock.
const TIMED_OUT: u32 = HEADER | 0x27;
const DATA: u32 = HEADER | 0x28;
const GONE: u32 = HEADER | 0x129;

/// A room another adapter hears of.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub struct Room {
    pub id: u16,
    /// The next place in it, or 0xFF when there's none.
    pub slot: u8,
    pub says: [u32; 6],
}

#[derive(Clone, PartialEq, Eq, Debug, Default)]
pub struct Adapter {
    /// Tells this adapter's numbers from another's made at the same time.
    pub seed: u16,
    /// The line the game reads as `SI`.
    pub si: bool,
    /// The login: how far through "NINTENDO" this end is, and whether
    /// the game is too. Until then nothing is a command: the game's first
    /// word is whatever its register last held.
    key: u8,
    known: bool,
    /// A command being taken: its number, how many words it has, those
    /// that have come, and whether they all have.
    command: u8,
    want: u8,
    words: Vec<u32>,
    taking: bool,
    answering: bool,
    /// The word the next transfer brings the game, and those after it.
    out: u32,
    queue: VecDeque<u32>,
    /// The game has handed over the clock; when the wait gives up; and
    /// what the adapter has to tell it, word by word.
    pub waiting: bool,
    deadline: u64,
    tell: Option<u32>,
    telling: VecDeque<u32>,

    // ---- The radio ----
    /// The air has something to do for this adapter.
    pub dirty: bool,
    pub state: u8,
    pub id: u16,
    config: u32,
    pub says: [u32; 6],
    /// A host's: who's in each place of its room (0: no one).
    pub clients: [u16; CLIENTS],
    /// A client's: the room asked for, then the one it's in and where.
    pub wants: u16,
    pub host: u16,
    pub slot: u8,
    pub joined: bool,
    /// The rooms heard while searching.
    pub rooms: Vec<Room>,
    /// What this adapter last gave to send, and whether the host's has
    /// yet to go out.
    pub sending: Vec<u8>,
    pub sent: bool,
    /// What has come: from the host, or from each place of the room.
    pub from_host: Vec<u8>,
    pub from: [Vec<u8>; CLIENTS],
    /// Something came that the game hasn't been told of.
    fresh: bool,
}

impl Adapter {
    pub fn new(seed: u16) -> Self {
        Self { seed, out: 0, ..Self::default() }
    }

    /// The reset line: back to before the login.
    fn reset(&mut self) {
        *self = Self { seed: self.seed, dirty: true, ..Self::default() };
    }

    /// The radio as it is before any command.
    fn quiet(&mut self) {
        let wire = Self { seed: self.seed, si: self.si, key: self.key, known: self.known, dirty: true, ..Self::default() };
        *self = Self { command: self.command, want: self.want, taking: self.taking, ..wire };
    }

    /// How many can join a room this adapter hosts.
    pub fn places(&self) -> usize {
        CLIENTS - (self.config >> 16 & 3) as usize
    }

    /// The next free place, or 0xFF.
    pub fn next_place(&self) -> u8 {
        let free = (0..self.places()).find(|&i| self.clients[i] == 0);
        free.filter(|_| self.state == OPEN).map_or(0xFF, |i| i as u8)
    }

    pub fn hosting(&self) -> bool {
        self.state == OPEN || self.state == HOST
    }

    pub fn open(&self) -> bool {
        self.state == OPEN
    }

    pub fn searching(&self) -> bool {
        self.state == SEARCHING
    }

    pub fn connecting(&self) -> bool {
        self.state == CONNECTING && !self.joined
    }

    /// A number for this adapter that no other has.
    fn number(&mut self, now: u64) {
        let mixed = (now ^ now >> 11 ^ now >> 23) as u16;
        self.id = (mixed.wrapping_mul(0x9E37) ^ self.seed.wrapping_mul(0x4F1B)) | 0x100 | (self.seed & 3) << 4 | 1;
    }

    /// The game clocked a word out, and this is what it gets back; the
    /// word it sent decides the next.
    fn exchange(&mut self, word: u32, now: u64) -> u32 {
        let back = self.out;
        if self.answering {
            // The acknowledgement has gone, then what follows it.
            match self.queue.pop_front() {
                Some(next) => self.out = next,
                None => {
                    (self.answering, self.out) = (false, NOTHING);
                    if matches!(self.command, 0x25 | 0x27 | 0x35 | 0x37) {
                        self.wait(now);
                    }
                }
            }
        } else if self.taking {
            self.words.push(word);
            self.out = NOTHING;
            if self.words.len() == self.want as usize {
                self.answer(now);
            }
        } else if self.known && word >> 16 == HEADER >> 16 {
            (self.command, self.want, self.taking) = (word as u8, (word >> 8) as u8, true);
            self.words.clear();
            self.out = NOTHING;
            if self.want == 0 {
                self.answer(now);
            }
        } else if self.known {
            self.out = NOTHING;
        } else {
            // The login: each end sends its piece of the key in one half
            // and the other's last piece, inverted, in the other.
            let last = self.key as usize == KEY.len() - 1;
            if (word >> 16) as u16 == !KEY[self.key as usize] && !last {
                self.key += 1;
            }
            self.out = (KEY[self.key as usize] as u32) << 16 | (!word & 0xFFFF);
            // The game's last piece, as it gets the adapter's: each knows
            // the other now, and what comes next is a command.
            if word as u16 == KEY[KEY.len() - 1] && last {
                (self.known, self.out) = (true, NOTHING);
            }
        }
        back
    }

    /// A command has all its words: do it, and line up the answer.
    fn answer(&mut self, now: u64) {
        self.taking = false;
        self.answering = true;
        let command = self.command;
        let words = std::mem::take(&mut self.words);
        match self.run(command, &words, now) {
            Some(reply) => {
                self.out = HEADER | (reply.len() as u32) << 8 | (command | 0x80) as u32;
                self.queue = reply.into();
            }
            None => {
                // Not a command, or not one for now.
                self.out = HEADER | 0x1EE;
                self.queue = [if (0x10..=0x3D).contains(&command) { 1 } else { 2 }].into();
                self.command = 0xEE;
            }
        }
    }

    /// Those in the room: the place and the number of each.
    fn list(&self) -> Vec<u32> {
        (0..CLIENTS).filter(|&i| self.clients[i] != 0).map(|i| (i as u32) << 16 | self.clients[i] as u32).collect()
    }

    fn run(&mut self, command: u8, words: &[u32], now: u64) -> Option<Vec<u32>> {
        let first = words.first().copied().unwrap_or(0);
        let mut reply = Vec::new();
        match command {
            0x10 => self.quiet(),
            // How well each is heard: all of them perfectly.
            0x11 => {
                let heard = |i: usize| if self.hosting() { self.clients[i] != 0 } else { self.joined && self.slot as usize == i };
                reply.push((0..CLIENTS).filter(|&i| heard(i)).fold(0, |all, i| all | 0xFF << (8 * i)));
            }
            0x12 => reply.push(0x0083_0117),
            0x13 => {
                let place = if self.joined { 1 << self.slot } else { 0 };
                let id = if self.state == IDLE { 0 } else { self.id as u32 };
                reply.push(id | place << 16 | (self.state as u32) << 24);
            }
            0x14 => {
                reply.push(self.next_place() as u32);
                reply.extend(self.list());
            }
            0x15 => {
                if self.hosting() {
                    reply.extend(self.says);
                    reply.push(self.config);
                } else {
                    reply.extend([0; 6]);
                }
                reply.push(0x101);
            }
            0x16 if words.len() == 6 => {
                self.says.copy_from_slice(words);
                self.dirty = true;
            }
            // Two radio channels to choose from; the third choice is none.
            0x17 if first >> 22 & 3 != 2 => self.config = first,
            0x19 => {
                if !self.hosting() {
                    self.number(now);
                }
                (self.state, self.dirty) = (OPEN, true);
            }
            0x1A if self.state == OPEN => reply = self.list(),
            0x1B if self.hosting() => {
                (self.state, self.dirty) = (HOST, true);
                reply = self.list();
            }
            0x1C => {
                (self.state, self.dirty) = (SEARCHING, true);
                self.rooms.clear();
            }
            0x1D | 0x1E if self.state == SEARCHING => {
                for room in self.rooms.iter().take(4) {
                    reply.push(room.id as u32 | (room.slot as u32) << 16);
                    reply.extend(room.says);
                }
                if command == 0x1E {
                    self.state = IDLE;
                }
            }
            0x1F => {
                self.number(now);
                (self.state, self.wants, self.joined, self.dirty) = (CONNECTING, first as u16, false, true);
            }
            0x20 | 0x21 if self.state == CONNECTING || self.state == CLIENT => {
                if self.joined {
                    reply.push((self.slot as u32) << 16 | self.id as u32);
                    if command == 0x21 {
                        self.state = CLIENT;
                    }
                } else {
                    reply.push(0x0100_0000);
                    if command == 0x21 {
                        (self.state, self.dirty) = (IDLE, true);
                    }
                }
            }
            0x24 | 0x25 => {
                // How many bytes, by who sends: the host in the low bits,
                // each place of the room in five of its own.
                let count = if self.hosting() { first & 0x7F } else { first >> (8 + 5 * self.slot as u32) & 0x1F } as usize;
                let bytes = words.iter().skip(1).flat_map(|w| w.to_le_bytes());
                self.sending = bytes.chain(std::iter::repeat(0)).take(count).collect();
                if self.hosting() {
                    (self.sent, self.dirty, self.fresh) = (true, true, false);
                }
            }
            0x26 => {
                let mut bytes = Vec::new();
                let mut head = 0;
                if self.hosting() {
                    for (i, from) in self.from.iter_mut().enumerate() {
                        head |= (from.len() as u32 & 0x1F) << (8 + 5 * i);
                        bytes.append(from);
                    }
                } else {
                    head = self.from_host.len() as u32 & 0x7F;
                    bytes.append(&mut self.from_host);
                }
                reply.push(head);
                reply.extend(bytes.chunks(4).map(|four| four.iter().rev().fold(0, |word, b| word << 8 | *b as u32)));
                self.fresh = false;
            }
            0x27 | 0x35 => {}
            // The host's last, again.
            0x37 => {
                if self.hosting() {
                    (self.sent, self.dirty) = (true, true);
                }
            }
            0x30 => {
                if self.hosting() {
                    for i in (0..CLIENTS).filter(|i| first >> i & 1 != 0) {
                        self.clients[i] = 0;
                        self.from[i].clear();
                    }
                } else if self.joined && (first >> self.slot & 1 != 0) {
                    (self.joined, self.state) = (false, IDLE);
                }
                self.dirty = true;
            }
            0x3D => self.reset(),
            0x18 | 0x31..=0x34 | 0x36 | 0x38 | 0x39 => {}
            _ => return None,
        }
        Some(reply)
    }

    /// The game hands over the clock and waits to be told something.
    fn wait(&mut self, now: u64) {
        self.waiting = true;
        let frames = (self.config & 0xFF) as u64;
        self.deadline = if frames == 0 { u64::MAX } else { now + frames * FRAME };
        // What came before the game began to wait, it's told of at once:
        // a host's packet has been round its room by now, and a host
        // with no one in its room has nothing to wait for.
        let alone = self.hosting() && self.sent && self.clients == [0; CLIENTS];
        self.tell = (self.fresh || alone).then_some(DATA);
        self.sent &= !alone;
    }

    /// The air brought something: the game is told, now or when it waits.
    pub fn came(&mut self) {
        self.fresh = true;
        if self.waiting {
            self.tell = Some(DATA);
        }
    }

    /// A host's packet has been to everyone in its room.
    pub fn went(&mut self) {
        (self.sent, self.fresh) = (false, true);
        if self.waiting {
            self.tell = Some(DATA);
        }
    }

    /// The room is gone, or this adapter is put out of it.
    pub fn dropped(&mut self) {
        (self.joined, self.state) = (false, IDLE);
        if self.waiting {
            self.tell = Some(GONE);
        }
    }

    /// With the clock: the next word for the game, if there's anything
    /// to tell it. `word` is what the game sent with the last.
    fn clock(&mut self, now: u64) -> Option<u32> {
        if self.telling.is_empty() {
            if self.tell.is_none() && now >= self.deadline {
                self.tell = Some(TIMED_OUT);
            }
            let command = self.tell.take()?;
            self.telling.push_back(command);
            if command == GONE {
                // Which place, and that it was lost and not sent away.
                self.telling.push_back(0x100 | 1 << self.slot);
            }
            // And a word for the game to answer with.
            self.telling.push_back(NOTHING);
            if command == DATA {
                self.fresh = false;
            }
        }
        self.telling.pop_front()
    }

    pub fn save(&self, w: &mut StateWriter) {
        w.u16(self.seed);
        for flag in [self.si, self.known, self.taking, self.answering, self.waiting, self.joined, self.sent, self.fresh] {
            w.bool(flag);
        }
        for byte in [self.key, self.command, self.want, self.state, self.slot] {
            w.u8(byte);
        }
        for half in [self.id, self.wants, self.host] {
            w.u16(half);
        }
        w.u32(self.out);
        w.u32(self.config);
        w.u64(self.deadline);
        w.u32(self.tell.unwrap_or(0));
        let lists: [Vec<u32>; 4] = [self.words.clone(), self.queue.iter().copied().collect(), self.telling.iter().copied().collect(), self.says.to_vec()];
        for list in lists {
            w.u32(list.len() as u32);
            list.into_iter().for_each(|word| w.u32(word));
        }
        self.clients.into_iter().for_each(|id| w.u16(id));
        for bytes in [&self.sending, &self.from_host].into_iter().chain(&self.from) {
            w.u32(bytes.len() as u32);
            bytes.iter().for_each(|b| w.u8(*b));
        }
    }

    pub fn load(r: &mut StateReader) -> Result<Self, StateError> {
        let mut a = Self::new(r.u16()?);
        for flag in [&mut a.si, &mut a.known, &mut a.taking, &mut a.answering, &mut a.waiting, &mut a.joined, &mut a.sent, &mut a.fresh] {
            *flag = r.bool()?;
        }
        for byte in [&mut a.key, &mut a.command, &mut a.want, &mut a.state, &mut a.slot] {
            *byte = r.u8()?;
        }
        a.key = a.key.min(KEY.len() as u8 - 1);
        a.slot &= 3;
        for half in [&mut a.id, &mut a.wants, &mut a.host] {
            *half = r.u16()?;
        }
        a.out = r.u32()?;
        a.config = r.u32()?;
        a.deadline = r.u64()?;
        a.tell = Some(r.u32()?).filter(|t| *t != 0);
        let mut lists: [Vec<u32>; 4] = Default::default();
        for list in &mut lists {
            for _ in 0..r.u32()?.min(256) {
                list.push(r.u32()?);
            }
        }
        let [words, queue, telling, says] = lists;
        (a.words, a.queue, a.telling) = (words, queue.into(), telling.into());
        for (to, from) in a.says.iter_mut().zip(says) {
            *to = from;
        }
        for id in &mut a.clients {
            *id = r.u16()?;
        }
        let mut bytes: [Vec<u8>; 2 + CLIENTS] = Default::default();
        for list in &mut bytes {
            for _ in 0..r.u32()?.min(256) {
                list.push(r.u8()?);
            }
        }
        let [sending, from_host, from @ ..] = bytes;
        (a.sending, a.from_host, a.from) = (sending, from_host, from);
        // The air looks at everything again.
        a.dirty = true;
        Ok(a)
    }
}

impl Bus {
    /// `RCNT` was written with an adapter on the port: its reset line is
    /// the data line, held high as a plain pin.
    pub(super) fn adapter_pins(&mut self, rcnt: u16) {
        if let Some(a) = self.adapter.as_mut().filter(|_| rcnt & 0xC022 == 0x8022) {
            a.reset();
        }
    }

    /// `SIOCNT` was written in Normal 32-bit mode with an adapter on the
    /// port: `raised` its own data line, or `starts` a transfer.
    pub(super) fn adapter_wrote(&mut self, cnt: u16, raised: bool, starts: bool) {
        let (now, word) = (self.now, self.stored(SIODATA32) as u32 | (self.stored(SIODATA32 + 2) as u32) << 16);
        let Some(a) = self.adapter.as_mut() else { return };
        // Each word is acknowledged on the two data lines. With the
        // game's clock, the adapter's goes up after a word and down when
        // the game's goes up; with the adapter's, the other way about.
        if raised {
            a.si = cnt & INTERNAL == 0;
        }
        if !starts {
            return;
        }
        if cnt & INTERNAL == 0 {
            // Armed for the adapter's clock: it sends when it has cause.
            self.add(now + GAP, Event::Adapter);
            return;
        }
        let back = a.exchange(word, now);
        a.si = true;
        let wake = a.waiting.then_some(a.deadline);
        let cycles = 32 * if cnt & FAST != 0 { 8 } else { 64 };
        self.serial_receive(cycles, [back as u16, (back >> 16) as u16, 0xFFFF, 0xFFFF]);
        if let Some(deadline) = wake.filter(|d| *d != u64::MAX) {
            self.add(deadline, Event::Adapter);
        }
    }

    /// Have the adapter look at whether it has something to tell a game
    /// that waits for it.
    pub fn adapter_wake(&mut self) {
        if self.adapter.as_ref().is_some_and(|a| a.waiting) {
            self.add(self.now + GAP, Event::Adapter);
        }
    }

    /// The adapter's turn with the clock.
    pub(super) fn adapter_clock(&mut self) {
        let cnt = self.stored(SIOCNT);
        let armed = self.serial_mode() == Mode::Normal32 && cnt & (BUSY | INTERNAL) == BUSY && !self.serial_under_way();
        let now = self.now;
        let Some(a) = self.adapter.as_mut().filter(|a| a.waiting && armed) else { return };
        let last = a.telling.len() == 1;
        let Some(word) = a.clock(now) else { return };
        a.si = false;
        if last {
            // The game has its answer in; the clock is its own again.
            a.waiting = false;
        }
        self.serial_receive(WORD, [word as u16, (word >> 16) as u16, 0xFFFF, 0xFFFF]);
    }
}
