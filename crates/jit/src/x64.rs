//! The IR lowered to x86-64 with dynasm-rs.
//!
//! The state pointer lives in r12 and the context in rbx, both kept across
//! calls under the Windows and System V conventions alike. eax, ecx and
//! edx are scratch. Every slot is read from and written to memory: no
//! allocation yet.

// dynasm's registers chosen at run time (`Rd(r)`) convert their number
// with `.into()`, even from the type it wants.
#![allow(clippy::useless_conversion)]

use crate::ir::{Alu, Block, Cond, Op, Slot, Src};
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

/// A slot's base register and offset.
fn place(s: Slot) -> (u8, i32) {
    match s {
        Slot::State(o) => (STATE, o as i32),
        Slot::Ctx(o) => (CTX, o as i32),
    }
}

/// Register `r` (eax, ecx) = src.
fn get(a: &mut Asm, r: u8, src: Src) {
    match src {
        Src::Slot(s) => {
            let (b, o) = place(s);
            x64!(a; mov Rd(r), [Rq(b) + o]);
        }
        Src::Imm(v) => x64!(a; mov Rd(r), v as i32),
    }
}

/// slot = eax.
fn put(a: &mut Asm, s: Slot) {
    let (b, o) = place(s);
    x64!(a; mov [Rq(b) + o], eax);
}

/// The flags of `x - b`, with x in eax.
fn compare(a: &mut Asm, x: Src, b: Src) {
    get(a, EAX, x);
    match b {
        Src::Imm(v) => x64!(a; cmp eax, v as i32),
        _ => {
            get(a, ECX, b);
            x64!(a; cmp eax, ecx);
        }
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
fn address(a: &mut Asm, ptr: u32, index: Slot, mask: u32) {
    let (b, o) = place(index);
    x64!(a
        ; mov rcx, [rbx + ptr as i32]
        ; mov edx, [Rq(b) + o]
        ; and edx, mask as i32
    );
}

/// Lower a block to machine code, entered at its start.
/// Lower a block: its code, and where its body starts, past the entry,
/// for [`Op::Chain`] to go on to.
pub fn lower(block: &Block) -> Result<(Vec<u8>, usize), String> {
    let mut a = Asm::new(0);
    let labels: Vec<DynamicLabel> = (0..block.labels).map(|_| a.new_dynamic_label()).collect();
    // Two pushes and 40 bytes keep the stack 16-byte aligned for calls,
    // with the 32 bytes Windows' callee may spill its arguments to.
    x64!(a; push rbx ; push r12 ; sub rsp, 40);
    #[cfg(windows)]
    x64!(a; mov r12, rcx ; mov rbx, rdx);
    #[cfg(not(windows))]
    x64!(a; mov r12, rdi ; mov rbx, rsi);
    let body = a.offset().0;
    for op in &block.ops {
        match *op {
            Op::Alu { op, dst, a: x, b } => {
                get(&mut a, EAX, x);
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
                        get(&mut a, ECX, b);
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
                        get(&mut a, ECX, b);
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
                put(&mut a, dst);
            }
            Op::Mov { dst, src } => {
                get(&mut a, EAX, src);
                put(&mut a, dst);
            }
            Op::Set { cond, dst, a: x, b } => {
                compare(&mut a, x, b);
                set(&mut a, cond);
                x64!(a; movzx eax, al);
                put(&mut a, dst);
            }
            Op::SetByte { cond, dst, a: x, b } => {
                compare(&mut a, x, b);
                set(&mut a, cond);
                x64!(a; mov [r12 + dst.0 as i32], al);
            }
            Op::StoreByte { dst, value } => x64!(a; mov BYTE [r12 + dst.0 as i32], value as i8),
            Op::Branch { cond, a: x, b, to } => {
                compare(&mut a, x, b);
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
                address(&mut a, ptr, index, mask);
                match (size, signed) {
                    (1, false) => x64!(a; movzx eax, BYTE [rcx + rdx]),
                    (1, true) => x64!(a; movsx eax, BYTE [rcx + rdx]),
                    (2, false) => x64!(a; movzx eax, WORD [rcx + rdx]),
                    (2, true) => x64!(a; movsx eax, WORD [rcx + rdx]),
                    (4, _) => x64!(a; mov eax, [rcx + rdx]),
                    _ => return Err(format!("no {size}-byte loads")),
                }
                put(&mut a, dst);
            }
            Op::Store { size, ptr, index, mask, value } => {
                get(&mut a, EAX, value);
                address(&mut a, ptr, index, mask);
                match size {
                    1 => x64!(a; mov [rcx + rdx], al),
                    2 => x64!(a; mov [rcx + rdx], ax),
                    4 => x64!(a; mov [rcx + rdx], eax),
                    _ => return Err(format!("no {size}-byte stores")),
                }
            }
            Op::Countdown { n, to } => {
                let l = labels[to.0 as usize];
                x64!(a; sub DWORD [rbx], n as i32 ; jle =>l);
            }
            Op::Call { f, arg, to, when_zero } => {
                #[cfg(windows)]
                x64!(a; mov rcx, rbx ; mov rdx, QWORD arg as i64);
                #[cfg(not(windows))]
                x64!(a; mov rdi, rbx ; mov rsi, QWORD arg as i64);
                let l = labels[to.0 as usize];
                x64!(a; mov rax, QWORD f as usize as i64 ; call rax ; test eax, eax);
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
            }
            Op::Return => x64!(a; add rsp, 40 ; pop r12 ; pop rbx ; ret),
        }
    }
    Ok((a.finalize().map_err(|e| format!("{e:?}"))?, body))
}
