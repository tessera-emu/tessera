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
//! This first form keeps every value in memory. A register allocator over
//! it comes later (docs/systems/psx/plan.md, step 6).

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

impl Block {
    pub fn label(&mut self) -> Label {
        self.labels += 1;
        Label(self.labels - 1)
    }

    pub fn push(&mut self, op: Op) {
        self.ops.push(op);
    }
}
