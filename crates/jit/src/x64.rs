//! The IR lowered to x86-64 with dynasm-rs.
//!
//! The state pointer lives in r12 and the context in rbx, both kept across
//! calls under the Windows and System V conventions alike. eax and ecx are
//! scratch. Every slot is read from and written to memory: no allocation
//! yet.

use crate::ir::{Alu, Block, Cond, Op, Src};
use dynasmrt::{DynamicLabel, DynasmApi, DynasmLabelApi, VecAssembler, dynasm};

type Asm = VecAssembler<dynasmrt::x64::X64Relocation>;

/// What a lowered block is: called with the state and the context.
pub type Entry = unsafe extern "C" fn(*mut u8, *mut u8);

macro_rules! x64 {
    ($a:expr; $($t:tt)*) => { dynasm!($a ; .arch x64 ; $($t)*) };
}

fn eax(a: &mut Asm, src: Src) {
    match src {
        Src::Slot(s) => x64!(a; mov eax, [r12 + s.0 as i32]),
        Src::Imm(v) => x64!(a; mov eax, v as i32),
    }
}

/// `cmp eax, b`, for the flags.
fn compare(a: &mut Asm, x: Src, b: Src) {
    eax(a, x);
    match b {
        Src::Slot(s) => x64!(a; cmp eax, [r12 + s.0 as i32]),
        Src::Imm(v) => x64!(a; cmp eax, v as i32),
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
    }
}

/// Lower a block to machine code, entered at its start.
pub fn lower(block: &Block) -> Result<Vec<u8>, String> {
    let mut a = Asm::new(0);
    let labels: Vec<DynamicLabel> = (0..block.labels).map(|_| a.new_dynamic_label()).collect();
    // Two pushes and 40 bytes keep the stack 16-byte aligned for calls,
    // with the 32 bytes Windows' callee may spill its arguments to.
    x64!(a; push rbx ; push r12 ; sub rsp, 40);
    #[cfg(windows)]
    x64!(a; mov r12, rcx ; mov rbx, rdx);
    #[cfg(not(windows))]
    x64!(a; mov r12, rdi ; mov rbx, rsi);
    for op in &block.ops {
        match *op {
            Op::Alu { op, dst, a: x, b } => {
                eax(&mut a, x);
                match (op, b) {
                    (Alu::Shl | Alu::Shr | Alu::Sar, Src::Imm(n)) => {
                        let n = (n & 31) as i8;
                        match op {
                            Alu::Shl => x64!(a; shl eax, n),
                            Alu::Shr => x64!(a; shr eax, n),
                            _ => x64!(a; sar eax, n),
                        }
                    }
                    (Alu::Shl | Alu::Shr | Alu::Sar, Src::Slot(s)) => {
                        x64!(a; mov ecx, [r12 + s.0 as i32]);
                        match op {
                            Alu::Shl => x64!(a; shl eax, cl),
                            Alu::Shr => x64!(a; shr eax, cl),
                            _ => x64!(a; sar eax, cl),
                        }
                    }
                    (_, Src::Slot(s)) => {
                        let at = s.0 as i32;
                        match op {
                            Alu::Add => x64!(a; add eax, [r12 + at]),
                            Alu::Sub => x64!(a; sub eax, [r12 + at]),
                            Alu::And => x64!(a; and eax, [r12 + at]),
                            Alu::Or => x64!(a; or eax, [r12 + at]),
                            Alu::Xor => x64!(a; xor eax, [r12 + at]),
                            _ => x64!(a; or eax, [r12 + at] ; not eax),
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
                }
                x64!(a; mov [r12 + dst.0 as i32], eax);
            }
            Op::Mov { dst, src } => {
                eax(&mut a, src);
                x64!(a; mov [r12 + dst.0 as i32], eax);
            }
            Op::Set { cond, dst, a: x, b } => {
                compare(&mut a, x, b);
                set(&mut a, cond);
                x64!(a; movzx eax, al ; mov [r12 + dst.0 as i32], eax);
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
            Op::Return => x64!(a; add rsp, 40 ; pop r12 ; pop rbx ; ret),
        }
    }
    a.finalize().map_err(|e| format!("{e:?}"))
}
