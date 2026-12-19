//! The IR: what a compiled block does, in terms every guest's front end can
//! say and every host's lowering can emit.
//!
//! A block works on two pointers it's given: the guest's **state** (its
//! registers, as the interpreter keeps them) and a **context** the front end
//! defines, which starts with the countdown: an `i32` of cycles left before
//! the block must hand time to the rest of the machine. Values are 32 bits,
//! in slots of the state named by their byte offset; flags are bytes.
//!
//! Anything more than moving and computing values is a call to a host
//! function, `f(context, argument) -> u32`, which the block branches on.
//! Control flow is labels and jumps within the block, so slow paths can sit
//! out of the way at its end.
//!
//! This first form keeps every value in the state's memory. A register
//! allocator over it comes later (docs/systems/psx/plan.md, step 6).

/// A 32-bit value in the state, by byte offset.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Slot(pub u32);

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
}

/// A place in the block to jump to; the front end numbers them from 0.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Label(pub u32);

/// A host function a block calls: given the context and the call's
/// argument, it returns a value the block branches on.
pub type Helper = unsafe extern "C" fn(*mut u8, usize) -> u32;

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
    /// Take `n` cycles from the countdown; at 0 or below, jump to `to`.
    Countdown { n: u32, to: Label },
    /// Call `f(context, arg)`, then jump to `to` when its result is 0
    /// (`when_zero`) or isn't.
    Call { f: Helper, arg: usize, to: Label, when_zero: bool },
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
