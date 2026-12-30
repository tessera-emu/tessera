//! The IR lowered to ARM64 with dynasm-rs.
//!
//! The state pointer lives in x19 and the context in x20, both kept across
//! calls (AAPCS64, Apple's and Windows' alike). w9 to w13 are scratch, and
//! x16 holds what's called; x18 is left alone, as Apple and Windows keep it
//! for the platform. The slots a block reads most ([`ir::cached`]) are
//! kept in x21 to x28, x2 to x8, x14 and x15 as well as memory: loaded
//! where the body starts and after each call, written to both.

// dynasm's registers chosen at run time (`W(r)`, `X(r)`) convert their
// number with `.into()`, even from the type it wants.
#![allow(clippy::useless_conversion)]

use crate::ir::{self, Alu, Block, Cond, Op, Slot, Src};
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

/// The host registers slots are kept in; x21 to x28 are saved by the
/// entry.
const HOME: [u8; 17] = [21, 22, 23, 24, 25, 26, 27, 28, 2, 3, 4, 5, 6, 7, 8, 14, 15];

/// The slots kept in host registers, with theirs.
type Kept = [(Slot, u8)];

fn kept(k: &Kept, s: Slot) -> Option<u8> {
    k.iter().find(|&&(t, _)| t == s).map(|&(_, r)| r)
}

/// Load the kept slots from memory.
fn reload(a: &mut Asm, k: &Kept) -> Result<(), String> {
    for &(s, r) in k {
        let (b, o) = place(s)?;
        a64!(a; ldr W(r), [X(b), o]);
    }
    Ok(())
}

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
fn get(a: &mut Asm, k: &Kept, r: u8, src: Src) -> Result<(), String> {
    match src {
        Src::Slot(s) => match kept(k, s) {
            Some(h) => a64!(a; mov W(r), W(h)),
            None => {
                let (b, o) = place(s)?;
                a64!(a; ldr W(r), [X(b), o]);
            }
        },
        Src::Imm(v) => imm(a, r, v),
    }
    Ok(())
}

/// The register src is kept in, or `r` with it.
fn read(a: &mut Asm, k: &Kept, r: u8, src: Src) -> Result<u8, String> {
    if let Src::Slot(s) = src
        && let Some(h) = kept(k, s)
    {
        return Ok(h);
    }
    get(a, k, r, src)?;
    Ok(r)
}

/// The register to work a slot out in: its own, or w9.
fn into(k: &Kept, s: Slot) -> u8 {
    kept(k, s).unwrap_or(W9)
}

/// Write a slot's register ([`into`]) to memory.
fn store(a: &mut Asm, s: Slot, r: u8) -> Result<(), String> {
    let (b, o) = place(s)?;
    a64!(a; str W(r), [X(b), o]);
    Ok(())
}

/// slot = w9.
fn put(a: &mut Asm, k: &Kept, s: Slot) -> Result<(), String> {
    let (b, o) = place(s)?;
    a64!(a; str w9, [X(b), o]);
    if let Some(h) = kept(k, s) {
        a64!(a; mov W(h), w9);
    }
    Ok(())
}

/// The flags of `x - b`, with x in w9.
fn compare(a: &mut Asm, k: &Kept, x: Src, b: Src) -> Result<(), String> {
    let x = read(a, k, W9, x)?;
    match b {
        // An immediate's register is of the stack pointer's family in
        // dynasm's encoding.
        Src::Imm(v) if v < 1 << 12 => a64!(a; cmp WSP(x), v),
        _ => {
            let b = read(a, k, W10, b)?;
            a64!(a; cmp W(x), W(b));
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
fn address(a: &mut Asm, k: &Kept, ptr: u32, index: Slot, mask: u32) -> Result<(), String> {
    if !ptr.is_multiple_of(8) || ptr >= 8 << 12 {
        return Err(format!("pointer offset {ptr} out of reach"));
    }
    a64!(a; ldr x11, [x20, ptr]);
    match kept(k, index) {
        Some(h) => a64!(a; mov w12, W(h)),
        None => {
            let (b, o) = place(index)?;
            a64!(a; ldr w12, [X(b), o]);
        }
    }
    if mask == u32::MAX {
        return Ok(());
    }
    // Low ones are a logical immediate; anything else goes through w13.
    if mask != 0 && mask & mask.wrapping_add(1) == 0 {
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
    let k: Vec<(Slot, u8)> = ir::cached(block, HOME.len()).into_iter().zip(HOME).collect();
    let k = &k[..];
    // The frame record, the two pointers and x21 to x28: 96 bytes keep the
    // stack 16-byte aligned for calls. Every block saves the same, as
    // blocks go on in each other's frame.
    a64!(a
        ; stp x29, x30, [sp, -96]!
        ; stp x19, x20, [sp, 16]
        ; stp x21, x22, [sp, 32]
        ; stp x23, x24, [sp, 48]
        ; stp x25, x26, [sp, 64]
        ; stp x27, x28, [sp, 80]
        ; mov x29, sp
        ; mov x19, x0
        ; mov x20, x1
    );
    let body = a.offset().0;
    reload(&mut a, k)?;
    for op in &block.ops {
        match *op {
            Op::Alu { op, dst, a: x, b } => {
                let x = read(&mut a, k, W9, x)?;
                let d = into(k, dst);
                match (op, b) {
                    (Alu::Shl | Alu::Shr | Alu::Sar, Src::Imm(n)) => {
                        let n = n & 31;
                        match op {
                            Alu::Shl => a64!(a; lsl W(d), W(x), n),
                            Alu::Shr => a64!(a; lsr W(d), W(x), n),
                            _ => a64!(a; asr W(d), W(x), n),
                        }
                    }
                    (Alu::Add, Src::Imm(v)) if v < 1 << 12 => a64!(a; add WSP(d), WSP(x), v),
                    (Alu::Sub, Src::Imm(v)) if v < 1 << 12 => a64!(a; sub WSP(d), WSP(x), v),
                    (_, b) => {
                        let b = read(&mut a, k, W10, b)?;
                        // The register shifts take the amount modulo 32,
                        // as the IR says.
                        match op {
                            Alu::Add => a64!(a; add W(d), W(x), W(b)),
                            Alu::Sub => a64!(a; sub W(d), W(x), W(b)),
                            Alu::And => a64!(a; and W(d), W(x), W(b)),
                            Alu::Or => a64!(a; orr W(d), W(x), W(b)),
                            Alu::Xor => a64!(a; eor W(d), W(x), W(b)),
                            Alu::Nor => a64!(a; orr W(d), W(x), W(b) ; mvn W(d), W(d)),
                            Alu::Shl => a64!(a; lsl W(d), W(x), W(b)),
                            Alu::Shr => a64!(a; lsr W(d), W(x), W(b)),
                            Alu::Sar => a64!(a; asr W(d), W(x), W(b)),
                        }
                    }
                }
                store(&mut a, dst, d)?;
            }
            Op::Mov { dst, src } => {
                let d = into(k, dst);
                get(&mut a, k, d, src)?;
                store(&mut a, dst, d)?;
            }
            Op::Set { cond, dst, a: x, b } => {
                compare(&mut a, k, x, b)?;
                set(&mut a, cond);
                put(&mut a, k, dst)?;
            }
            Op::SetByte { cond, dst, a: x, b } => {
                compare(&mut a, k, x, b)?;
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
                compare(&mut a, k, x, b)?;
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
                address(&mut a, k, ptr, index, mask)?;
                match (size, signed) {
                    (1, false) => a64!(a; ldrb w9, [x11, x12]),
                    (1, true) => a64!(a; ldrsb w9, [x11, x12]),
                    (2, false) => a64!(a; ldrh w9, [x11, x12]),
                    (2, true) => a64!(a; ldrsh w9, [x11, x12]),
                    (4, _) => a64!(a; ldr w9, [x11, x12]),
                    _ => return Err(format!("no {size}-byte loads")),
                }
                put(&mut a, k, dst)?;
            }
            Op::Store { size, ptr, index, mask, value } => {
                get(&mut a, k, W9, value)?;
                address(&mut a, k, ptr, index, mask)?;
                match size {
                    1 => a64!(a; strb w9, [x11, x12]),
                    2 => a64!(a; strh w9, [x11, x12]),
                    4 => a64!(a; str w9, [x11, x12]),
                    _ => return Err(format!("no {size}-byte stores")),
                }
            }
            Op::Swap { size, signed, dst, src } => {
                let (x, d) = (read(&mut a, k, W9, Src::Slot(src))?, into(k, dst));
                match (size, signed) {
                    (2, false) => a64!(a; rev W(d), W(x) ; lsr W(d), W(d), 16),
                    (2, true) => a64!(a; rev W(d), W(x) ; asr W(d), W(d), 16),
                    (4, _) => a64!(a; rev W(d), W(x)),
                    _ => return Err(format!("no {size}-byte swaps")),
                }
                store(&mut a, dst, d)?;
            }
            Op::Mul { signed, dst, high, a: x, b } => {
                let (x, y) = (read(&mut a, k, W9, x)?, read(&mut a, k, W10, b)?);
                if signed {
                    a64!(a; smull x9, W(x), W(y));
                } else {
                    a64!(a; umull x9, W(x), W(y));
                }
                if let Some(high) = high {
                    a64!(a; lsr x11, x9, 32);
                    put(&mut a, k, dst)?;
                    a64!(a; mov w9, w11);
                    put(&mut a, k, high)?;
                } else {
                    put(&mut a, k, dst)?;
                }
            }
            Op::BranchMasked { a: x, mask, value, eq, to } => {
                let l = labels[to.0 as usize];
                let x = read(&mut a, k, W9, Src::Slot(x))?;
                match (mask, value) {
                    // One bit, or a few from the lowest up.
                    (_, 0) if mask.is_power_of_two() && eq => a64!(a; tbz W(x), mask.trailing_zeros(), =>l),
                    (_, 0) if mask.is_power_of_two() => a64!(a; tbnz W(x), mask.trailing_zeros(), =>l),
                    _ => {
                        imm(&mut a, W10, mask);
                        a64!(a; and w9, W(x), w10);
                        if value < 1 << 12 {
                            a64!(a; cmp w9, value);
                        } else {
                            imm(&mut a, W10, value);
                            a64!(a; cmp w9, w10);
                        }
                        jump_if(&mut a, if eq { Cond::Eq } else { Cond::Ne }, l);
                    }
                }
            }
            Op::Lookup { ptr, addr, dst, miss } => {
                let l = labels[miss.0 as usize];
                let (x, d) = (read(&mut a, k, W9, Src::Slot(addr))?, into(k, dst));
                a64!(a
                    ; ldr x11, [x20, ptr]
                    ; and w12, W(x), 0x3F0
                    ; add x11, x11, x12
                    ; ldp w12, w13, [x11]
                    ; cmp w12, W(x), lsr 10
                    ; b.ne =>l
                    ; and w12, W(x), 15
                    ; orr W(d), w13, w12
                );
                store(&mut a, dst, d)?;
            }
            Op::Unmark { ptr, addr } => {
                let x = read(&mut a, k, W9, Src::Slot(addr))?;
                a64!(a; ldr x11, [x20, ptr] ; and w12, W(x), 0x3F0 ; add x11, x11, x12 ; str wzr, [x11, 8]);
            }
            Op::Same { ptr, offset, cell, to } => {
                let l = labels[to.0 as usize];
                imm64(&mut a, 12, cell as u64);
                a64!(a; ldr x11, [x20, ptr] ; ldr w9, [x11, offset] ; ldr w10, [x12] ; cmp w9, w10 ; b.ne =>l);
            }
            Op::Countdown { n, to } => {
                // The countdown is the context's first word. The flags of
                // the subtraction decide, as `sub` and `jle` do on x86-64.
                let l = labels[to.0 as usize];
                // In a register it's no chain of loads and stores.
                let r = match kept(k, ir::COUNTDOWN) {
                    Some(h) => h,
                    None => {
                        a64!(a; ldr w9, [x20]);
                        W9
                    }
                };
                if n < 1 << 12 {
                    a64!(a; subs W(r), WSP(r), n);
                } else {
                    imm(&mut a, W10, n);
                    a64!(a; subs W(r), W(r), w10);
                }
                a64!(a; str W(r), [x20] ; b.le =>l);
            }
            Op::Call { f, arg, to, when_zero } => {
                call(&mut a, f as usize, arg);
                reload(&mut a, k)?;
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
                reload(&mut a, k)?;
            }
            Op::Return => a64!(a
                ; ldp x27, x28, [sp, 80]
                ; ldp x25, x26, [sp, 64]
                ; ldp x23, x24, [sp, 48]
                ; ldp x21, x22, [sp, 32]
                ; ldp x19, x20, [sp, 16]
                ; ldp x29, x30, [sp], 96
                ; ret
            ),
        }
    }
    Ok((a.finalize().map_err(|e| format!("{e:?}"))?, body))
}
