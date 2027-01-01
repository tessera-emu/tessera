//! When each dot of a line starts, in the console's clocks from the start of
//! the line's sync.
//!
//! The color chip divides the clock by 4, 3 or 2 for a dot, and stretches
//! one near the sync so the next line's dots fall in the same place.

use crate::CLOCKS_PER_LINE;
use crate::state::{Done, Io};

const LINE: i32 = CLOCKS_PER_LINE as i32;

/// Clocks in a dot, by the control register's low two bits.
const LENGTHS: [i32; 4] = [4, 3, 2, 2];

#[derive(Debug, Clone)]
pub struct Dots {
    /// The control register's low two bits.
    choice: u8,
    /// A SuperGrafx's, which cuts the dot short at every write to the
    /// register.
    cuts: bool,
    /// Clocks in a dot.
    pub length: i32,
    /// Where the first three dots start.
    first: [i32; 3],
    /// Where a dot 0 would start for the third dot and the rest to be where
    /// they are.
    origin: i32,
    /// The divider's count as the line started.
    count: i32,
    /// Dots in this line.
    pub total: i32,
    /// Dots left over after the previous line's last eight. The picture
    /// chip's memory rests for as many from dot 2 on.
    pub left: i32,
}

impl Dots {
    pub fn new(cuts: bool) -> Dots {
        let mut dots = Dots {
            cuts,
            choice: 0,
            length: 4,
            first: [0; 3],
            origin: 0,
            count: 3,
            total: 0,
            left: 5,
        };
        dots.begin(0, None);
        dots
    }

    /// Step the divider through the start of the line until the third dot
    /// starts, changing to `change` at clock `at`.
    fn begin(&mut self, at: i32, change: Option<u8>) {
        let mut count = self.count;
        let mut dot = 0;
        let mut clock = 0;
        while dot < 3 {
            clock += 1;
            if clock == at
                && let Some(new) = change
            {
                if clock == 5 && self.choice == 2 && count & 1 == 1 {
                    count = 3;
                }
                self.choice = new;
                if self.cuts && count != 0 {
                    count = 3;
                }
            }
            let held = match self.choice {
                0 => count == 3,
                1 => count < 2,
                2 => count & 1 == 1,
                _ => false,
            };
            if clock == 5 && held {
                continue;
            }
            if count == LENGTHS[usize::from(self.choice)] - 1 || count == 3 {
                count = 0;
                self.first[dot] = clock;
                dot += 1;
            } else {
                count += 1;
            }
        }
        self.settle(2, self.first[2]);
    }

    /// Dot `n` starts at `clock`, and the rest follow.
    fn settle(&mut self, n: i32, clock: i32) {
        self.length = LENGTHS[usize::from(self.choice)];
        self.origin = clock - n * self.length;
        // One that starts with the next sync is still this line's.
        self.total = (LINE - self.origin).div_euclid(self.length) + 1;
    }

    pub fn fields(&mut self, io: &mut Io) -> Done {
        io.u8(&mut self.choice)?;
        self.first.iter_mut().try_for_each(|v| io.i32(v))?;
        io.i32(&mut self.origin)?;
        io.i32(&mut self.count)?;
        io.i32(&mut self.left)?;
        self.choice &= 3;
        self.first.iter_mut().for_each(|v| *v = (*v).clamp(0, 32));
        self.count = self.count.clamp(0, 3);
        self.left = self.left.clamp(0, 7);
        self.settle(0, self.origin.clamp(-32, 64));
        Ok(())
    }

    /// The next line starts.
    pub fn next_line(&mut self) {
        self.count = LINE - self.start(self.total - 1);
        self.left = self.total & 7;
        self.begin(0, None);
    }

    /// The program chose another length, which counts from clock `at` on.
    pub fn choose(&mut self, choice: u8, at: i32) {
        if choice == self.choice && !self.cuts {
            return;
        }
        if at <= self.first[2] {
            return self.begin(at.max(1), Some(choice));
        }
        let since = at - 1 - self.origin;
        let dot = since.div_euclid(self.length);
        let mut count = since.rem_euclid(self.length);
        if self.cuts && count != 0 {
            count = 3;
        }
        self.choice = choice;
        let mut clock = at;
        while count != LENGTHS[usize::from(choice)] - 1 && count != 3 {
            count += 1;
            clock += 1;
        }
        self.settle(dot + 1, clock);
    }

    /// Where a dot starts.
    #[inline]
    pub fn start(&self, dot: i32) -> i32 {
        if dot < 2 {
            self.first[dot.max(0) as usize]
        } else {
            self.origin + dot * self.length
        }
    }

    /// When the picture chip's counters step in a dot.
    #[inline]
    pub fn control(&self, dot: i32) -> i32 {
        self.start(dot) + i32::from(self.length == 3)
    }

    /// When it takes or gives a pixel in a dot.
    #[inline]
    pub fn pixel(&self, dot: i32) -> i32 {
        self.start(dot) + self.half()
    }

    /// Half a dot, rounded up.
    #[inline]
    pub fn half(&self) -> i32 {
        (self.length + 1) / 2
    }

    /// The last dot whose [`Dots::start`] is at `clock` or before.
    #[inline]
    pub fn at(&self, clock: i32) -> i32 {
        if clock >= self.first[2] {
            (clock - self.origin).div_euclid(self.length)
        } else {
            self.first.iter().filter(|s| **s <= clock).count() as i32 - 1
        }
    }

    /// `n` dots later, not counting those the memory rests for. It may be
    /// past the line's end: [`Dots::carry`].
    #[inline]
    pub fn later(&self, dot: i32, n: i32) -> i32 {
        let to = dot + n;
        if dot < 2 && to >= 2 {
            to + self.left
        } else {
            to
        }
    }

    /// What a dot past the end of a line of `total` is in this one, the
    /// next, not counting the dots the memory rests for.
    #[inline]
    pub fn carry(&self, dot: i32, total: i32) -> i32 {
        let dot = dot - total;
        if dot < 2 { dot } else { dot + self.left }
    }

    /// Whether the memory works in this dot.
    #[inline]
    pub fn active(&self, dot: i32) -> bool {
        dot < 2 || dot >= 2 + self.left
    }

    /// Which of eight dots it is, as the memory counts them.
    #[inline]
    pub fn phase(&self, dot: i32) -> i32 {
        (if dot < 2 {
            dot + self.left - 2
        } else {
            dot - 2
        }) & 7
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The guide's tables: "The long dot near sync" and "When does a dot
    /// take effect?".
    #[test]
    fn dots_stay_in_place_from_line_to_line() {
        for (choice, first, total, left) in [
            (0, [1, 6, 10], 341, 5),
            (1, [2, 5, 8], 455, 7),
            (2, [1, 3, 6], 682, 2),
        ] {
            let mut dots = Dots::new(false);
            dots.choose(choice, 700);
            for _ in 0..4 {
                dots.next_line();
            }
            for _ in 0..3 {
                assert_eq!((dots.first, dots.total, dots.left), (first, total, left));
                assert_eq!(dots.start(100), 2 + 100 * dots.length);
                dots.next_line();
            }
        }
        // With the fourth choice nothing is stretched.
        let mut dots = Dots::new(false);
        dots.choose(3, 700);
        dots.next_line();
        dots.next_line();
        let one = dots.first[0];
        dots.next_line();
        assert_eq!(dots.first[0] + one, 3);
    }

    /// "CoreGrafx" of "When a write takes effect".
    #[test]
    fn a_change_finishes_the_dot() {
        let mut dots = Dots::new(false);
        dots.choose(2, 269);
        assert_eq!((dots.start(67), dots.start(68)), (270, 272));
    }
}
