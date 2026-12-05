//! Cycle-timestamped event scheduler.
//!
//! Every system keeps a master clock in its own native cycle unit. Instead of
//! ticking every component each cycle, components schedule events ("VBlank at
//! cycle N", "timer overflow at cycle M") and the main loop runs the CPU until
//! the next event is due. This is what makes accurate-but-fast emulation
//! possible from the Game Boy up through multi-core consoles.

use std::cmp::Reverse;
use std::collections::BinaryHeap;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
struct Entry<E> {
    at: u64,
    /// Insertion order, so events due on the same cycle fire FIFO.
    seq: u64,
    event: E,
}

#[derive(Debug, Clone)]
pub struct Scheduler<E: Ord + Copy> {
    now: u64,
    seq: u64,
    queue: BinaryHeap<Reverse<Entry<E>>>,
}

impl<E: Ord + Copy> Default for Scheduler<E> {
    fn default() -> Self {
        Self::new()
    }
}

impl<E: Ord + Copy> Scheduler<E> {
    pub fn new() -> Self {
        Self { now: 0, seq: 0, queue: BinaryHeap::new() }
    }

    /// Current master-clock timestamp.
    pub fn now(&self) -> u64 {
        self.now
    }

    /// Schedule `event` at an absolute timestamp.
    pub fn schedule_at(&mut self, at: u64, event: E) {
        self.seq += 1;
        self.queue.push(Reverse(Entry { at, seq: self.seq, event }));
    }

    /// Schedule `event` `delta` cycles from now.
    pub fn schedule_in(&mut self, delta: u64, event: E) {
        self.schedule_at(self.now + delta, event);
    }

    /// Remove every pending instance of `event`.
    pub fn cancel(&mut self, event: E) {
        self.queue.retain(|Reverse(e)| e.event != event);
    }

    /// Timestamp of the next pending event, if any.
    pub fn next_event_at(&self) -> Option<u64> {
        self.queue.peek().map(|Reverse(e)| e.at)
    }

    /// Cycles until the next event (0 if one is already due).
    pub fn cycles_until_next(&self) -> Option<u64> {
        self.next_event_at().map(|at| at.saturating_sub(self.now))
    }

    pub fn advance(&mut self, cycles: u64) {
        self.now += cycles;
    }

    /// Pop the next event that is due at or before `now`, returning
    /// `(scheduled_timestamp, event)`. The timestamp lets handlers
    /// reschedule relative to when the event *should* have fired, so
    /// lateness never accumulates as drift.
    pub fn pop_due(&mut self) -> Option<(u64, E)> {
        match self.queue.peek() {
            Some(Reverse(e)) if e.at <= self.now => {
                let Reverse(e) = self.queue.pop().unwrap();
                Some((e.at, e.event))
            }
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
    enum Ev {
        A,
        B,
    }

    #[test]
    fn fires_in_time_then_fifo_order() {
        let mut s = Scheduler::new();
        s.schedule_in(10, Ev::B);
        s.schedule_in(5, Ev::A);
        s.schedule_in(10, Ev::A);
        assert_eq!(s.cycles_until_next(), Some(5));
        assert_eq!(s.pop_due(), None);
        s.advance(10);
        assert_eq!(s.pop_due(), Some((5, Ev::A)));
        assert_eq!(s.pop_due(), Some((10, Ev::B)));
        assert_eq!(s.pop_due(), Some((10, Ev::A)));
        assert_eq!(s.pop_due(), None);
    }

    #[test]
    fn cancel_removes_event() {
        let mut s = Scheduler::new();
        s.schedule_in(1, Ev::A);
        s.schedule_in(2, Ev::B);
        s.cancel(Ev::A);
        s.advance(5);
        assert_eq!(s.pop_due(), Some((2, Ev::B)));
        assert_eq!(s.pop_due(), None);
    }
}
