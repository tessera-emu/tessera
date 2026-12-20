//! The IR lowered to ARM64 with dynasm-rs.
//!
//! The state pointer lives in x19 and the context in x20, both kept across
//! calls (AAPCS64, Apple's and Windows' alike). w9 to w13 are scratch, and
//! x16 holds what's called; x18 is left alone, as Apple and Windows keep it
//! for the platform. Every slot is read from and written to memory: no
//! allocation yet, as on x86-64.

// dynasm's registers chosen at run time (`W(r)`, `X(r)`) convert their
// number with `.into()`, even from the type it wants.
#![allow(clippy::useless_conversion)]

use crate::ir::{Alu, Block, Cond, Op, Slot, Src};
use dynasmrt::{DynamicLabel, DynasmApi, DynasmLabelApi, VecAssembler, dynasm};

type Asm = VecAssembler<dynasmrt::aarch64::Aarch64Relocation>;

/// What a lowered block is: called with the state and the context.
pub type Entry = unsafe extern "C" fn(*mut u8, *mut u8);

macro_rules! a64 {
    ($a:expr; $($t:tt)*) => { dynasm!($a ; .arch aarch64 ; $($t)*) };
}

const STATE: u8 = 19;
const CTX: u8 = 20;
const W9: u8 = 9;
const W10: u8 = 10;

/// A slot's base register and offset: a 32-bit load or store reaches it
/// directly, scaled by 4, up to 16 KB in.
fn place(s: Slot) -> Result<(u8, u32), String> {
    let (base, o) = match s {
        Slot::State(o) => (STATE, o),
        Slot::Ctx(o) => (CTX, o),
    };
    if !o.is_multiple_of(4) || o >= 4 << 12 {
        return Err(format!("slot offset {o} out of reach"));
    }
    Ok((base, o))
}

/// A byte of the state, reached unscaled up to 4 KB in.
fn byte(o: u32) -> Result<u32, String> {
    if o >= 1 << 12 { Err(format!("byte offset {o} out of reach")) } else { Ok(o) }
}

/// Register `r` = a constant.
fn imm(a: &mut Asm, r: u8, v: u32) {
    a64!(a; movz W(r), v & 0xFFFF);
    if v >> 16 != 0 {
        a64!(a; movk W(r), v >> 16, lsl 16);
    }
}

/// Register `r` = a 64-bit constant.
fn imm64(a: &mut Asm, r: u8, v: u64) {
    a64!(a; movz X(r), (v & 0xFFFF) as u32);
    for shift in [16, 32, 48] {
        let part = (v >> shift & 0xFFFF) as u32;
        if part != 0 {
            match shift {
                16 => a64!(a; movk X(r), part, lsl 16),
                32 => a64!(a; movk X(r), part, lsl 32),
                _ => a64!(a; movk X(r), part, lsl 48),
            }
        }
    }
}

/// Register `r` = src.
fn get(a: &mut Asm, r: u8, src: Src) -> Result<(), String> {
    match src {
        Src::Slot(s) => {
            let (b, o) = place(s)?;
            a64!(a; ldr W(r), [X(b), o]);
        }
        Src::Imm(v) => imm(a, r, v),
    }
    Ok(())
}

/// slot = w9.
fn put(a: &mut Asm, s: Slot) -> Result<(), String> {
    let (b, o) = place(s)?;
    a64!(a; str w9, [X(b), o]);
    Ok(())
}

/// The flags of `x - b`, with x in w9.
fn compare(a: &mut Asm, x: Src, b: Src) -> Result<(), String> {
    get(a, W9, x)?;
    match b {
        Src::Imm(v) if v < 1 << 12 => a64!(a; cmp w9, v),
        _ => {
            get(a, W10, b)?;
            a64!(a; cmp w9, w10);
        }
    }
    Ok(())
}

/// w9 = the condition, from the flags.
fn set(a: &mut Asm, cond: Cond) {
    match cond {
        Cond::Eq => a64!(a; cset w9, eq),
        Cond::Ne => a64!(a; cset w9, ne),
        Cond::Lt => a64!(a; cset w9, lt),
        Cond::Le => a64!(a; cset w9, le),
        Cond::Gt => a64!(a; cset w9, gt),
        Cond::Ge => a64!(a; cset w9, ge),
        Cond::LtU => a64!(a; cset w9, lo),
        Cond::GeU => a64!(a; cset w9, hs),
    }
}

fn jump_if(a: &mut Asm, cond: Cond, l: DynamicLabel) {
    match cond {
        Cond::Eq => a64!(a; b.eq =>l),
        Cond::Ne => a64!(a; b.ne =>l),
        Cond::Lt => a64!(a; b.lt =>l),
        Cond::Le => a64!(a; b.le =>l),
        Cond::Gt => a64!(a; b.gt =>l),
        Cond::Ge => a64!(a; b.ge =>l),
        Cond::LtU => a64!(a; b.lo =>l),
        Cond::GeU => a64!(a; b.hs =>l),
    }
}

/// x11 = the memory pointer at `ptr` in the context, x12 = index & mask.
fn address(a: &mut Asm, ptr: u32, index: Slot, mask: u32) -> Result<(), String> {
    if !ptr.is_multiple_of(8) || ptr >= 8 << 12 {
        return Err(format!("pointer offset {ptr} out of reach"));
    }
    let (b, o) = place(index)?;
    a64!(a
        ; ldr x11, [x20, ptr]
        ; ldr w12, [X(b), o]
    );
    // Low ones are a logical immediate; anything else goes through w13.
    if mask != 0 && mask != u32::MAX && mask & mask.wrapping_add(1) == 0 {
        a64!(a; and w12, w12, mask);
    } else {
        imm(a, 13, mask);
        a64!(a; and w12, w12, w13);
    }
    Ok(())
}

/// Call `f(context, arg)`, its result in x0.
fn call(a: &mut Asm, f: usize, arg: usize) {
    a64!(a; mov x0, x20);
    imm64(a, 1, arg as u64);
    imm64(a, 16, f as u64);
    a64!(a; blr x16);
}

/// Lower a block: its code, and where its body starts, past the entry,
/// for [`Op::Chain`] to go on to.
pub fn lower(block: &Block) -> Result<(Vec<u8>, usize), String> {
    let mut a = Asm::new(0);
    let labels: Vec<DynamicLabel> = (0..block.labels).map(|_| a.new_dynamic_label()).collect();
    // The frame record and the two pointers: 32 bytes keep the stack
    // 16-byte aligned for calls.
    a64!(a
        ; stp x29, x30, [sp, -32]!
        ; stp x19, x20, [sp, 16]
        ; mov x29, sp
        ; mov x19, x0
        ; mov x20, x1
    );
    let body = a.offset().0;
    for op in &block.ops {
        match *op {
            Op::Alu { op, dst, a: x, b } => {
                get(&mut a, W9, x)?;
                match (op, b) {
                    (Alu::Shl | Alu::Shr | Alu::Sar, Src::Imm(n)) => {
                        let n = n & 31;
                        match op {
                            Alu::Shl => a64!(a; lsl w9, w9, n),
                            Alu::Shr => a64!(a; lsr w9, w9, n),
                            _ => a64!(a; asr w9, w9, n),
                        }
                    }
                    (Alu::Add, Src::Imm(v)) if v < 1 << 12 => a64!(a; add w9, w9, v),
                    (Alu::Sub, Src::Imm(v)) if v < 1 << 12 => a64!(a; sub w9, w9, v),
                    (_, b) => {
                        get(&mut a, W10, b)?;
                        // The register shifts take the amount modulo 32,
                        // as the IR says.
                        match op {
                            Alu::Add => a64!(a; add w9, w9, w10),
                            Alu::Sub => a64!(a; sub w9, w9, w10),
                            Alu::And => a64!(a; and w9, w9, w10),
                            Alu::Or => a64!(a; orr w9, w9, w10),
                            Alu::Xor => a64!(a; eor w9, w9, w10),
                            Alu::Nor => a64!(a; orr w9, w9, w10 ; mvn w9, w9),
                            Alu::Shl => a64!(a; lsl w9, w9, w10),
                            Alu::Shr => a64!(a; lsr w9, w9, w10),
                            Alu::Sar => a64!(a; asr w9, w9, w10),
                        }
                    }
                }
                put(&mut a, dst)?;
            }
            Op::Mov { dst, src } => {
                get(&mut a, W9, src)?;
                put(&mut a, dst)?;
            }
            Op::Set { cond, dst, a: x, b } => {
                compare(&mut a, x, b)?;
                set(&mut a, cond);
                put(&mut a, dst)?;
            }
            Op::SetByte { cond, dst, a: x, b } => {
                compare(&mut a, x, b)?;
                set(&mut a, cond);
                let o = byte(dst.0)?;
                a64!(a; strb w9, [x19, o]);
            }
            Op::StoreByte { dst, value } => {
                let o = byte(dst.0)?;
                imm(&mut a, W9, value as u32);
                a64!(a; strb w9, [x19, o]);
            }
            Op::Branch { cond, a: x, b, to } => {
                compare(&mut a, x, b)?;
                jump_if(&mut a, cond, labels[to.0 as usize]);
            }
            Op::BranchByte { byte: at, to } => {
                let (o, l) = (byte(at.0)?, labels[to.0 as usize]);
                a64!(a; ldrb w9, [x19, o] ; cbnz w9, =>l);
            }
            Op::Jump(to) => {
                let l = labels[to.0 as usize];
                a64!(a; b =>l);
            }
            Op::Label(l) => {
                let l = labels[l.0 as usize];
                a64!(a; =>l);
            }
            Op::Load { size, signed, dst, ptr, index, mask } => {
                address(&mut a, ptr, index, mask)?;
                match (size, signed) {
                    (1, false) => a64!(a; ldrb w9, [x11, x12]),
                    (1, true) => a64!(a; ldrsb w9, [x11, x12]),
                    (2, false) => a64!(a; ldrh w9, [x11, x12]),
                    (2, true) => a64!(a; ldrsh w9, [x11, x12]),
                    (4, _) => a64!(a; ldr w9, [x11, x12]),
                    _ => return Err(format!("no {size}-byte loads")),
                }
                put(&mut a, dst)?;
            }
            Op::Store { size, ptr, index, mask, value } => {
                get(&mut a, W9, value)?;
                address(&mut a, ptr, index, mask)?;
                match size {
                    1 => a64!(a; strb w9, [x11, x12]),
                    2 => a64!(a; strh w9, [x11, x12]),
                    4 => a64!(a; str w9, [x11, x12]),
                    _ => return Err(format!("no {size}-byte stores")),
                }
            }
            Op::Countdown { n, to } => {
                // The countdown is the context's first word. The flags of
                // the subtraction decide, as `sub` and `jle` do on x86-64.
                let l = labels[to.0 as usize];
                a64!(a; ldr w9, [x20]);
                if n < 1 << 12 {
                    a64!(a; subs w9, w9, n);
                } else {
                    imm(&mut a, W10, n);
                    a64!(a; subs w9, w9, w10);
                }
                a64!(a; str w9, [x20] ; b.le =>l);
            }
            Op::Call { f, arg, to, when_zero } => {
                call(&mut a, f as usize, arg);
                let l = labels[to.0 as usize];
                if when_zero {
                    a64!(a; cbz w0, =>l);
                } else {
                    a64!(a; cbnz w0, =>l);
                }
            }
            Op::Test { size, ptr, offset, mask, cond, value, to } => {
                if !ptr.is_multiple_of(8) || ptr >= 8 << 12 {
                    return Err(format!("pointer offset {ptr} out of reach"));
                }
                a64!(a; ldr x11, [x20, ptr]);
                match size {
                    4 if offset.is_multiple_of(4) && offset < 4 << 12 => a64!(a; ldr w9, [x11, offset]),
                    1 if offset < 1 << 12 => a64!(a; ldrb w9, [x11, offset]),
                    4 => {
                        imm(&mut a, 12, offset);
                        a64!(a; ldr w9, [x11, x12]);
                    }
                    1 => {
                        imm(&mut a, 12, offset);
                        a64!(a; ldrb w9, [x11, x12]);
                    }
                    _ => return Err(format!("no {size}-byte tests")),
                }
                if mask != u32::MAX {
                    if mask != 0 && mask & mask.wrapping_add(1) == 0 {
                        a64!(a; and w9, w9, mask);
                    } else {
                        imm(&mut a, 13, mask);
                        a64!(a; and w9, w9, w13);
                    }
                }
                if value < 1 << 12 {
                    a64!(a; cmp w9, value);
                } else {
                    imm(&mut a, W10, value);
                    a64!(a; cmp w9, w10);
                }
                jump_if(&mut a, cond, labels[to.0 as usize]);
            }
            Op::Chain { f, cell, key, byte: at, generation } => {
                // Blocks share the entry's frame: the body is entered with
                // the stack as it is here.
                let ((kb, ko), (gb, go), bo) = (place(key)?, place(generation)?, byte(at.0)?);
                imm64(&mut a, 11, cell as u64);
                a64!(a
                    ; ldr w9, [X(kb), ko] ; ldr w10, [x11] ; cmp w9, w10 ; b.ne >ask
                    ; ldrb w9, [x19, bo] ; ldr w10, [x11, 4] ; cmp w9, w10 ; b.ne >ask
                    ; ldr w9, [X(gb), go] ; ldr w10, [x11, 8] ; cmp w9, w10 ; b.ne >ask
                    ; ldr x16, [x11, 16] ; br x16
                    ; ask:
                );
                call(&mut a, f as usize, cell);
                a64!(a; cbz x0, >no ; br x0 ; no:);
            }
            Op::Return => a64!(a
                ; ldp x19, x20, [sp, 16]
                ; ldp x29, x30, [sp], 32
                ; ret
            ),
        }
    }
    Ok((a.finalize().map_err(|e| format!("{e:?}"))?, body))
}
