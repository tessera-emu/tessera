//! The IR: what a compiled block does, in terms every guest's front end can
//! say and every host's lowering can emit.
//!
//! A block works on two pointers it's given: the guest's **state** (its
//! registers, as the interpreter keeps them) and a **context** the front end
//! defines, which starts with the countdown: an `i32` of cycles left before
//! the block must hand time to the rest of the machine. Values are 32 bits,
//! in slots of the state or the context named by their byte offset (the
//! context's hold the front end's own values: temporaries, timing); flags
//! are bytes of the state.
//!
//! Guest memory the front end can reach directly is a host pointer in the
//! context, read and written at an index under a mask. Anything else is a
//! call to a host function, `f(context, argument) -> u32`, which the block
//! branches on. Control flow is labels and jumps within the block, so slow
//! paths can sit out of the way at its end.
//!
//! Memory is where every value lives. A lowering may also keep a slot a
//! block reads often in a host register ([`cached`]): loaded when the
//! block's body starts and again after every call, and written to memory
//! as well as the register, so memory is always right for whatever reads
//! it (calls, the next block, the machine).

/// A 32-bit value, by byte offset in the state or the context.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Slot {
    State(u32),
    Ctx(u32),
}

/// A byte in the state, by byte offset.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Byte(pub u32);

/// An operand: a slot or a constant.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Src {
    Slot(Slot),
    Imm(u32),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Alu {
    Add,
    Sub,
    And,
    Or,
    Xor,
    Nor,
    /// Shifts take the amount modulo 32.
    Shl,
    Shr,
    Sar,
}

/// A comparison: signed unless it says so.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Cond {
    Eq,
    Ne,
    Lt,
    Le,
    Gt,
    Ge,
    LtU,
    GeU,
}

/// A place in the block to jump to; the front end numbers them from 0.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Label(pub u32);

/// A host function a block calls: given the context and the call's
/// argument, it returns a value the block branches on.
pub type Helper = unsafe extern "C" fn(*mut u8, usize) -> u32;

/// A host function that finds where a block goes on: given the context and
/// the [`ChainCell`] of the [`Op::Chain`] calling it, the address of another
/// block's body (past its entry), or 0. It may fill the cell in.
pub type Linker = unsafe extern "C" fn(*mut u8, usize) -> usize;

/// Where an [`Op::Chain`] last went on to, for it to go there again without
/// calling its linker: while the state's `key` slot and `byte` match, and
/// the context's generation does (the front end changes it when a block
/// goes, which ends every cell). The linker fills it in.
#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct ChainCell {
    pub key: u32,
    pub byte: u32,
    pub generation: u32,
    pub to: usize,
}

impl ChainCell {
    /// A cell that matches nothing until it's filled in: no generation is
    /// `u32::MAX`.
    pub const EMPTY: Self = Self { key: 0, byte: 0, generation: u32::MAX, to: 0 };
}

#[derive(Debug, Clone, Copy)]
pub enum Op {
    /// `dst = a op b`.
    Alu { op: Alu, dst: Slot, a: Src, b: Src },
    /// `dst = src`.
    Mov { dst: Slot, src: Src },
    /// `dst = a cond b`, as 0 or 1.
    Set { cond: Cond, dst: Slot, a: Src, b: Src },
    /// The same into a byte.
    SetByte { cond: Cond, dst: Byte, a: Src, b: Src },
    /// `dst = value`, a byte.
    StoreByte { dst: Byte, value: u8 },
    /// Jump to `to` when `a cond b`.
    Branch { cond: Cond, a: Src, b: Src, to: Label },
    /// Jump to `to` when a byte isn't 0.
    BranchByte { byte: Byte, to: Label },
    Jump(Label),
    Label(Label),
    /// `dst = memory[index & mask]`, `size` bytes (1, 2 or 4), extended by
    /// sign if `signed`, where memory is the host pointer at `ptr` in the
    /// context.
    Load { size: u8, signed: bool, dst: Slot, ptr: u32, index: Slot, mask: u32 },
    /// `memory[index & mask] = value`, the low `size` bytes.
    Store { size: u8, ptr: u32, index: Slot, mask: u32, value: Src },
    /// `dst = src` with its low `size` bytes (2 or 4) in the other order,
    /// extended by sign if `signed`: guest memory may be big-endian.
    Swap { size: u8, signed: bool, dst: Slot, src: Slot },
    /// `dst` = the low half of `a * b`, and `high` the high one.
    Mul { signed: bool, dst: Slot, high: Option<Slot>, a: Src, b: Src },
    /// Jump to `to` when `(a & mask) == value` (`eq`) or isn't.
    BranchMasked { a: Slot, mask: u32, value: u32, eq: bool, to: Label },
    /// `dst` = where in the SH-2's cache the byte at `addr` is, if it's in
    /// the line used last of those with its number (`tessera_cpu::sh7604::
    /// Last`, 64 of them at the host pointer at `ptr` in the context);
    /// jump to `miss` if not.
    Lookup { ptr: u32, addr: Slot, dst: Slot, miss: Label },
    /// Take the mark off the line with the number `addr` has.
    Unmark { ptr: u32, addr: Slot },
    /// Jump to `to` unless the word at `offset` from the host pointer at
    /// `ptr` in the context is the one at the host address `cell`.
    Same { ptr: u32, offset: u32, cell: usize, to: Label },
    /// Take `n` cycles from the countdown; at 0 or below, jump to `to`.
    Countdown { n: u32, to: Label },
    /// Call `f(context, arg)`, then jump to `to` when its result is 0
    /// (`when_zero`) or isn't.
    Call { f: Helper, arg: usize, to: Label, when_zero: bool },
    /// Jump to `to` when `(memory[offset] & mask) cond value`, `size` bytes
    /// (1 or 4) read without sign, where memory is the host pointer at `ptr`
    /// in the context.
    Test { size: u8, ptr: u32, offset: u32, mask: u32, cond: Cond, value: u32, to: Label },
    /// Go on in another block, with the same state and context: where
    /// `cell` (a [`ChainCell`]) says, if it matches the state's `key` slot
    /// and `byte` and the context's `generation`; else where `f(context,
    /// cell)` says, if it gives an address. If neither, go on.
    Chain { f: Linker, cell: usize, key: Slot, byte: Byte, generation: Slot },
    /// Leave the block.
    Return,
}

/// A block's code, and how many labels it numbered.
#[derive(Debug, Clone, Default)]
pub struct Block {
    pub ops: Vec<Op>,
    pub labels: u32,
}

/// The countdown, the context's first slot.
pub const COUNTDOWN: Slot = Slot::Ctx(0);

/// The slots of `block` worth keeping in host registers, most read first,
/// at most `max`: those read at least twice, [`Op::Countdown`] reading
/// [`COUNTDOWN`]. Not a state slot a byte of the block overlaps.
pub fn cached(block: &Block, max: usize) -> Vec<Slot> {
    let mut reads: Vec<(Slot, u32)> = Vec::new();
    let mut read = |s: Src| {
        if let Src::Slot(s) = s {
            match reads.iter_mut().find(|r| r.0 == s) {
                Some(r) => r.1 += 1,
                None => reads.push((s, 1)),
            }
        }
    };
    let mut bytes = Vec::new();
    for op in &block.ops {
        match *op {
            Op::Alu { a, b, .. } | Op::Set { a, b, .. } | Op::Branch { a, b, .. } => {
                read(a);
                read(b);
            }
            Op::SetByte { dst, a, b, .. } => {
                read(a);
                read(b);
                bytes.push(dst.0);
            }
            Op::Mov { src, .. } => read(src),
            Op::Mul { a, b, .. } => {
                read(a);
                read(b);
            }
            Op::Swap { src: s, .. } | Op::BranchMasked { a: s, .. } | Op::Lookup { addr: s, .. } | Op::Unmark { addr: s, .. } => read(Src::Slot(s)),
            Op::Load { index, .. } => read(Src::Slot(index)),
            Op::Store { index, value, .. } => {
                read(Src::Slot(index));
                read(value);
            }
            Op::StoreByte { dst, .. } => bytes.push(dst.0),
            Op::BranchByte { byte, .. } => bytes.push(byte.0),
            Op::Chain { byte, .. } => bytes.push(byte.0),
            Op::Countdown { .. } => read(Src::Slot(COUNTDOWN)),
            Op::Jump(_) | Op::Label(_) | Op::Call { .. } | Op::Test { .. } | Op::Same { .. } | Op::Return => {}
        }
    }
    reads.retain(|&(s, n)| {
        n >= 2
            && match s {
                Slot::Ctx(_) => true,
                Slot::State(o) => !bytes.iter().any(|&b| (o..o + 4).contains(&b)),
            }
    });
    // Most read first; ties by place, so the same block lowers the same.
    reads.sort_by_key(|&(s, n)| {
        let at = match s {
            Slot::State(o) => o,
            Slot::Ctx(o) => 1 << 31 | o,
        };
        (std::cmp::Reverse(n), at)
    });
    reads.into_iter().take(max).map(|(s, _)| s).collect()
}

impl Block {
    pub fn label(&mut self) -> Label {
        self.labels += 1;
        Label(self.labels - 1)
    }

    pub fn push(&mut self, op: Op) {
        self.ops.push(op);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cached_takes_what_is_read_twice_most_read_first() {
        let (r1, r2, r3, flag) = (Slot::State(4), Slot::State(8), Slot::State(12), Slot::State(16));
        let mut b = Block::default();
        let l = b.label();
        b.push(Op::Alu { op: Alu::Add, dst: r1, a: Src::Slot(r2), b: Src::Slot(r2) });
        b.push(Op::Mov { dst: r3, src: Src::Slot(r2) });
        b.push(Op::Alu { op: Alu::Or, dst: r2, a: Src::Slot(r1), b: Src::Slot(r1) });
        b.push(Op::Mov { dst: r1, src: Src::Slot(r3) });
        // Read twice, but a byte of it is written too.
        b.push(Op::Branch { cond: Cond::Eq, a: Src::Slot(flag), b: Src::Slot(flag), to: l });
        b.push(Op::StoreByte { dst: Byte(17), value: 1 });
        b.push(Op::Countdown { n: 1, to: l });
        b.push(Op::Countdown { n: 1, to: l });
        b.push(Op::Label(l));
        b.push(Op::Return);
        assert_eq!(cached(&b, 8), vec![r2, r1, COUNTDOWN]);
        assert_eq!(cached(&b, 1), vec![r2]);
    }
}
