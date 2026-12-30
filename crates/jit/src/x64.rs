//! The IR lowered to x86-64 with dynasm-rs.
//!
//! The state pointer lives in r12 and the context in rbx, both kept across
//! calls under the Windows and System V conventions alike. eax, ecx and
//! edx are scratch. The slots a block reads most ([`ir::cached`]) are kept
//! in rsi, rdi, rbp and r8 to r15 (bar r12) as well as memory: loaded where
//! the body starts and after each call, written to both.

// dynasm's registers chosen at run time (`Rd(r)`) convert their number
// with `.into()`, even from the type it wants.
#![allow(clippy::useless_conversion)]

use crate::ir::{self, Alu, Block, Cond, Op, Slot, Src};
use dynasmrt::{DynamicLabel, DynasmApi, DynasmLabelApi, VecAssembler, dynasm};

type Asm = VecAssembler<dynasmrt::x64::X64Relocation>;

/// What a lowered block is: called with the state and the context.
pub type Entry = unsafe extern "C" fn(*mut u8, *mut u8);

macro_rules! x64 {
    ($a:expr; $($t:tt)*) => { dynasm!($a ; .arch x64 ; $($t)*) };
}

const STATE: u8 = 12;
const CTX: u8 = 3;
const EAX: u8 = 0;
const ECX: u8 = 1;

/// The host registers slots are kept in. The callee-saved ones among them
/// (rbp, r13 to r15, and rsi and rdi on Windows) are saved by the entry.
const HOME: [u8; 10] = [13, 14, 15, 5, 6, 7, 8, 9, 10, 11];

/// The slots kept in host registers, with theirs.
type Kept = [(Slot, u8)];

fn kept(k: &Kept, s: Slot) -> Option<u8> {
    k.iter().find(|&&(t, _)| t == s).map(|&(_, r)| r)
}

/// Load the kept slots from memory.
fn reload(a: &mut Asm, k: &Kept) {
    for &(s, r) in k {
        let (b, o) = place(s);
        x64!(a; mov Rd(r), [Rq(b) + o]);
    }
}

/// A slot's base register and offset.
fn place(s: Slot) -> (u8, i32) {
    match s {
        Slot::State(o) => (STATE, o as i32),
        Slot::Ctx(o) => (CTX, o as i32),
    }
}

/// Register `r` (eax, ecx) = src.
fn get(a: &mut Asm, k: &Kept, r: u8, src: Src) {
    match src {
        Src::Slot(s) => match kept(k, s) {
            Some(h) => x64!(a; mov Rd(r), Rd(h)),
            None => {
                let (b, o) = place(s);
                x64!(a; mov Rd(r), [Rq(b) + o]);
            }
        },
        Src::Imm(v) => x64!(a; mov Rd(r), v as i32),
    }
}

/// slot = eax.
fn put(a: &mut Asm, k: &Kept, s: Slot) {
    let (b, o) = place(s);
    x64!(a; mov [Rq(b) + o], eax);
    if let Some(h) = kept(k, s) {
        x64!(a; mov Rd(h), eax);
    }
}

/// The flags of `x - b`, with x in eax.
fn compare(a: &mut Asm, k: &Kept, x: Src, b: Src) {
    get(a, k, EAX, x);
    match b {
        Src::Imm(v) => x64!(a; cmp eax, v as i32),
        Src::Slot(s) => match kept(k, s) {
            Some(h) => x64!(a; cmp eax, Rd(h)),
            None => {
                get(a, k, ECX, b);
                x64!(a; cmp eax, ecx);
            }
        },
    }
}

/// al = the condition, from the flags.
fn set(a: &mut Asm, cond: Cond) {
    match cond {
        Cond::Eq => x64!(a; sete al),
        Cond::Ne => x64!(a; setne al),
        Cond::Lt => x64!(a; setl al),
        Cond::Le => x64!(a; setle al),
        Cond::Gt => x64!(a; setg al),
        Cond::Ge => x64!(a; setge al),
        Cond::LtU => x64!(a; setb al),
        Cond::GeU => x64!(a; setae al),
    }
}

fn jump_if(a: &mut Asm, cond: Cond, l: DynamicLabel) {
    match cond {
        Cond::Eq => x64!(a; je =>l),
        Cond::Ne => x64!(a; jne =>l),
        Cond::Lt => x64!(a; jl =>l),
        Cond::Le => x64!(a; jle =>l),
        Cond::Gt => x64!(a; jg =>l),
        Cond::Ge => x64!(a; jge =>l),
        Cond::LtU => x64!(a; jb =>l),
        Cond::GeU => x64!(a; jae =>l),
    }
}

/// rcx = the memory pointer at `ptr` in the context, rdx = index & mask.
fn address(a: &mut Asm, k: &Kept, ptr: u32, index: Slot, mask: u32) {
    x64!(a; mov rcx, [rbx + ptr as i32]);
    match kept(k, index) {
        Some(h) => x64!(a; mov edx, Rd(h)),
        None => {
            let (b, o) = place(index);
            x64!(a; mov edx, [Rq(b) + o]);
        }
    }
    x64!(a; and edx, mask as i32);
}

/// Lower a block to machine code, entered at its start.
/// Lower a block: its code, and where its body starts, past the entry,
/// for [`Op::Chain`] to go on to.
pub fn lower(block: &Block) -> Result<(Vec<u8>, usize), String> {
    let mut a = Asm::new(0);
    let labels: Vec<DynamicLabel> = (0..block.labels).map(|_| a.new_dynamic_label()).collect();
    let k: Vec<(Slot, u8)> = ir::cached(block, HOME.len()).into_iter().zip(HOME).collect();
    let k = &k[..];
    // Eight pushes and 40 bytes keep the stack 16-byte aligned for calls,
    // with the 32 bytes Windows' callee may spill its arguments to. Every
    // block saves the same, as blocks go on in each other's frame.
    x64!(a; push rbx ; push r12 ; push rbp ; push r13 ; push r14 ; push r15 ; push rsi ; push rdi ; sub rsp, 40);
    #[cfg(windows)]
    x64!(a; mov r12, rcx ; mov rbx, rdx);
    #[cfg(not(windows))]
    x64!(a; mov r12, rdi ; mov rbx, rsi);
    let body = a.offset().0;
    reload(&mut a, k);
    for op in &block.ops {
        match *op {
            Op::Alu { op, dst, a: x, b } => {
                get(&mut a, k, EAX, x);
                match (op, b) {
                    (Alu::Shl | Alu::Shr | Alu::Sar, Src::Imm(n)) => {
                        let n = (n & 31) as i8;
                        match op {
                            Alu::Shl => x64!(a; shl eax, n),
                            Alu::Shr => x64!(a; shr eax, n),
                            _ => x64!(a; sar eax, n),
                        }
                    }
                    (Alu::Shl | Alu::Shr | Alu::Sar, b) => {
                        get(&mut a, k, ECX, b);
                        match op {
                            Alu::Shl => x64!(a; shl eax, cl),
                            Alu::Shr => x64!(a; shr eax, cl),
                            _ => x64!(a; sar eax, cl),
                        }
                    }
                    (_, Src::Imm(v)) => {
                        let v = v as i32;
                        match op {
                            Alu::Add => x64!(a; add eax, v),
                            Alu::Sub => x64!(a; sub eax, v),
                            Alu::And => x64!(a; and eax, v),
                            Alu::Or => x64!(a; or eax, v),
                            Alu::Xor => x64!(a; xor eax, v),
                            _ => x64!(a; or eax, v ; not eax),
                        }
                    }
                    (_, b) => {
                        get(&mut a, k, ECX, b);
                        match op {
                            Alu::Add => x64!(a; add eax, ecx),
                            Alu::Sub => x64!(a; sub eax, ecx),
                            Alu::And => x64!(a; and eax, ecx),
                            Alu::Or => x64!(a; or eax, ecx),
                            Alu::Xor => x64!(a; xor eax, ecx),
                            _ => x64!(a; or eax, ecx ; not eax),
                        }
                    }
                }
                put(&mut a, k, dst);
            }
            Op::Mov { dst, src } => {
                get(&mut a, k, EAX, src);
                put(&mut a, k, dst);
            }
            Op::Set { cond, dst, a: x, b } => {
                compare(&mut a, k, x, b);
                set(&mut a, cond);
                x64!(a; movzx eax, al);
                put(&mut a, k, dst);
            }
            Op::SetByte { cond, dst, a: x, b } => {
                compare(&mut a, k, x, b);
                set(&mut a, cond);
                x64!(a; mov [r12 + dst.0 as i32], al);
            }
            Op::StoreByte { dst, value } => x64!(a; mov BYTE [r12 + dst.0 as i32], value as i8),
            Op::Branch { cond, a: x, b, to } => {
                compare(&mut a, k, x, b);
                jump_if(&mut a, cond, labels[to.0 as usize]);
            }
            Op::BranchByte { byte, to } => {
                let l = labels[to.0 as usize];
                x64!(a; cmp BYTE [r12 + byte.0 as i32], 0 ; jne =>l);
            }
            Op::Jump(to) => {
                let l = labels[to.0 as usize];
                x64!(a; jmp =>l);
            }
            Op::Label(l) => {
                let l = labels[l.0 as usize];
                x64!(a; =>l);
            }
            Op::Load { size, signed, dst, ptr, index, mask } => {
                address(&mut a, k, ptr, index, mask);
                match (size, signed) {
                    (1, false) => x64!(a; movzx eax, BYTE [rcx + rdx]),
                    (1, true) => x64!(a; movsx eax, BYTE [rcx + rdx]),
                    (2, false) => x64!(a; movzx eax, WORD [rcx + rdx]),
                    (2, true) => x64!(a; movsx eax, WORD [rcx + rdx]),
                    (4, _) => x64!(a; mov eax, [rcx + rdx]),
                    _ => return Err(format!("no {size}-byte loads")),
                }
                put(&mut a, k, dst);
            }
            Op::Store { size, ptr, index, mask, value } => {
                get(&mut a, k, EAX, value);
                address(&mut a, k, ptr, index, mask);
                match size {
                    1 => x64!(a; mov [rcx + rdx], al),
                    2 => x64!(a; mov [rcx + rdx], ax),
                    4 => x64!(a; mov [rcx + rdx], eax),
                    _ => return Err(format!("no {size}-byte stores")),
                }
            }
            Op::Swap { size, signed, dst, src } => {
                get(&mut a, k, EAX, Src::Slot(src));
                x64!(a; bswap eax);
                match (size, signed) {
                    (2, true) => x64!(a; sar eax, 16),
                    (2, false) => x64!(a; shr eax, 16),
                    (4, _) => {}
                    _ => return Err(format!("no {size}-byte swaps")),
                }
                put(&mut a, k, dst);
            }
            Op::Mul { signed, dst, high, a: x, b } => {
                get(&mut a, k, EAX, x);
                get(&mut a, k, ECX, b);
                if signed {
                    x64!(a; imul ecx);
                } else {
                    x64!(a; mul ecx);
                }
                put(&mut a, k, dst);
                if let Some(high) = high {
                    x64!(a; mov eax, edx);
                    put(&mut a, k, high);
                }
            }
            Op::BranchMasked { a: x, mask, value, eq, to } => {
                let l = labels[to.0 as usize];
                get(&mut a, k, EAX, Src::Slot(x));
                x64!(a; and eax, mask as i32 ; cmp eax, value as i32);
                if eq {
                    x64!(a; je =>l);
                } else {
                    x64!(a; jne =>l);
                }
            }
            Op::Lookup { ptr, addr, dst, miss } => {
                let l = labels[miss.0 as usize];
                get(&mut a, k, EAX, Src::Slot(addr));
                x64!(a
                    ; mov rcx, [rbx + ptr as i32]
                    ; mov edx, eax
                    ; and edx, 0x3F0
                    ; add rcx, rdx
                    ; mov edx, eax
                    ; shr edx, 10
                    ; cmp edx, [rcx]
                    ; jne =>l
                    ; and eax, 15
                    ; or eax, [rcx + 4]
                );
                put(&mut a, k, dst);
            }
            Op::Unmark { ptr, addr } => {
                get(&mut a, k, EAX, Src::Slot(addr));
                x64!(a; mov rcx, [rbx + ptr as i32] ; and eax, 0x3F0 ; mov DWORD [rcx + rax + 8], 0);
            }
            Op::Same { ptr, offset, cell, to } => {
                let l = labels[to.0 as usize];
                x64!(a
                    ; mov rcx, [rbx + ptr as i32]
                    ; mov eax, [rcx + offset as i32]
                    ; mov rcx, QWORD cell as i64
                    ; cmp eax, [rcx]
                    ; jne =>l
                );
            }
            Op::Countdown { n, to } => {
                let l = labels[to.0 as usize];
                match kept(k, ir::COUNTDOWN) {
                    // In a register it's no chain of loads and stores.
                    Some(h) => x64!(a; sub Rd(h), n as i32 ; mov [rbx], Rd(h) ; jle =>l),
                    None => x64!(a; sub DWORD [rbx], n as i32 ; jle =>l),
                }
            }
            Op::Call { f, arg, to, when_zero } => {
                #[cfg(windows)]
                x64!(a; mov rcx, rbx ; mov rdx, QWORD arg as i64);
                #[cfg(not(windows))]
                x64!(a; mov rdi, rbx ; mov rsi, QWORD arg as i64);
                let l = labels[to.0 as usize];
                x64!(a; mov rax, QWORD f as usize as i64 ; call rax);
                reload(&mut a, k);
                x64!(a; test eax, eax);
                if when_zero {
                    x64!(a; jz =>l);
                } else {
                    x64!(a; jnz =>l);
                }
            }
            Op::Test { size, ptr, offset, mask, cond, value, to } => {
                let o = offset as i32;
                x64!(a; mov rcx, [rbx + ptr as i32]);
                match size {
                    1 => x64!(a; movzx eax, BYTE [rcx + o]),
                    4 => x64!(a; mov eax, [rcx + o]),
                    _ => return Err(format!("no {size}-byte tests")),
                }
                if mask != u32::MAX {
                    x64!(a; and eax, mask as i32);
                }
                x64!(a; cmp eax, value as i32);
                jump_if(&mut a, cond, labels[to.0 as usize]);
            }
            Op::Chain { f, cell, key, byte, generation } => {
                // Blocks share the entry's frame: the body is entered with
                // the stack as it is here.
                let ((kb, ko), (gb, go)) = (place(key), place(generation));
                x64!(a
                    ; mov rcx, QWORD cell as i64
                    ; mov eax, [Rq(kb) + ko]
                    ; cmp eax, [rcx]
                    ; jne >ask
                    ; movzx eax, BYTE [r12 + byte.0 as i32]
                    ; cmp eax, [rcx + 4]
                    ; jne >ask
                    ; mov eax, [Rq(gb) + go]
                    ; cmp eax, [rcx + 8]
                    ; jne >ask
                    ; jmp QWORD [rcx + 16]
                    ; ask:
                );
                #[cfg(windows)]
                x64!(a; mov rdx, rcx ; mov rcx, rbx);
                #[cfg(not(windows))]
                x64!(a; mov rdi, rbx ; mov rsi, rcx);
                x64!(a; mov rax, QWORD f as usize as i64 ; call rax ; test rax, rax ; jz >no ; jmp rax ; no:);
                reload(&mut a, k);
            }
            Op::Return => x64!(a; add rsp, 40 ; pop rdi ; pop rsi ; pop r15 ; pop r14 ; pop r13 ; pop rbp ; pop r12 ; pop rbx ; ret),
        }
    }
    Ok((a.finalize().map_err(|e| format!("{e:?}"))?, body))
}
