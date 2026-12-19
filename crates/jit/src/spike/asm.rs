//! The dynasm-rs backend: each guest instruction becomes a fixed host
//! sequence (load operands, operate, store the result), with no register
//! allocation. That's quick to emit and to patch, since we choose every
//! byte, but each guest register lives in memory. Keeping them in host
//! registers would need an allocator of our own.
//!
//! The exit is `return next_pc`, at a known offset, so [`link`] can patch
//! it into a jump straight to the next block.

use super::{Block, ImmOp, Inst, RegOp, ShiftOp, Source};
use crate::exec::ExecMemory;
use dynasmrt::{DynasmApi, VecAssembler, dynasm};

/// Compile a block into `mem`.
pub fn compile(src: &Source, mem: &mut ExecMemory) -> Result<Block, String> {
    let (bytes, body, exit) = emit(src)?;
    let offset = mem.push(&bytes).ok_or("executable memory is full")?;
    Ok(Block { offset, len: bytes.len(), exit: Some(offset + exit), body: offset + body })
}

/// Patch `from`'s exit into a jump to `to`, so running `from` runs `to`
/// after it and returns `to`'s next PC.
pub fn link(mem: &mut ExecMemory, from: &Block, to: &Block) {
    let exit = from.exit.expect("block has a patchable exit");
    let distance = to.body as i64 - exit as i64;
    mem.write(exit, &jump(distance));
}

#[cfg(target_arch = "x86_64")]
fn jump(distance: i64) -> Vec<u8> {
    // jmp rel32, from the end of its 5 bytes.
    let rel = i32::try_from(distance - 5).expect("blocks within 2 GiB");
    let mut v = vec![0xE9];
    v.extend_from_slice(&rel.to_le_bytes());
    v
}

#[cfg(target_arch = "aarch64")]
fn jump(distance: i64) -> Vec<u8> {
    // b imm26, in instructions, within 128 MiB.
    assert!(distance % 4 == 0 && (-(1 << 27)..1 << 27).contains(&distance));
    (0x1400_0000u32 | ((distance >> 2) as u32 & 0x03FF_FFFF)).to_le_bytes().to_vec()
}

#[cfg(target_arch = "x86_64")]
type Asm = VecAssembler<dynasmrt::x64::X64Relocation>;

/// The code, where the body starts and where the exit starts.
#[cfg(target_arch = "x86_64")]
fn emit(src: &Source) -> Result<(Vec<u8>, usize, usize), String> {
    let mut a = Asm::new(0);
    // Guest registers at r11, whichever argument register the host's C
    // convention uses (rcx is scratch below, so linked blocks skip this).
    // eax, ecx and edx are scratch on both.
    #[cfg(windows)]
    dynasm!(a ; .arch x64 ; mov r11, rcx);
    #[cfg(not(windows))]
    dynasm!(a ; .arch x64 ; mov r11, rdi);
    let body = a.offset().0;
    let at = |r: u8| 4 * r as i32;
    for inst in &src.code {
        let dst = match *inst {
            Inst::Reg { op, rd, rs, rt } => {
                match op {
                    RegOp::Sllv | RegOp::Srlv | RegOp::Srav => {
                        dynasm!(a ; .arch x64 ; mov ecx, [r11 + at(rs)] ; mov eax, [r11 + at(rt)]);
                        match op {
                            RegOp::Sllv => dynasm!(a ; .arch x64 ; shl eax, cl),
                            RegOp::Srlv => dynasm!(a ; .arch x64 ; shr eax, cl),
                            _ => dynasm!(a ; .arch x64 ; sar eax, cl),
                        }
                    }
                    RegOp::Slt | RegOp::Sltu => {
                        dynasm!(a ; .arch x64 ; mov ecx, [r11 + at(rs)] ; xor eax, eax ; cmp ecx, [r11 + at(rt)]);
                        if op == RegOp::Slt {
                            dynasm!(a ; .arch x64 ; setl al);
                        } else {
                            dynasm!(a ; .arch x64 ; setb al);
                        }
                    }
                    _ => {
                        dynasm!(a ; .arch x64 ; mov eax, [r11 + at(rs)]);
                        match op {
                            RegOp::Addu => dynasm!(a ; .arch x64 ; add eax, [r11 + at(rt)]),
                            RegOp::Subu => dynasm!(a ; .arch x64 ; sub eax, [r11 + at(rt)]),
                            RegOp::And => dynasm!(a ; .arch x64 ; and eax, [r11 + at(rt)]),
                            RegOp::Or => dynasm!(a ; .arch x64 ; or eax, [r11 + at(rt)]),
                            RegOp::Xor => dynasm!(a ; .arch x64 ; xor eax, [r11 + at(rt)]),
                            _ => dynasm!(a ; .arch x64 ; or eax, [r11 + at(rt)] ; not eax),
                        }
                    }
                }
                rd
            }
            Inst::Imm { op, rt, rs, imm } => {
                let imm = imm as i32;
                match op {
                    ImmOp::Slti | ImmOp::Sltiu => {
                        dynasm!(a ; .arch x64 ; mov ecx, [r11 + at(rs)] ; xor eax, eax ; cmp ecx, imm);
                        if op == ImmOp::Slti {
                            dynasm!(a ; .arch x64 ; setl al);
                        } else {
                            dynasm!(a ; .arch x64 ; setb al);
                        }
                    }
                    _ => {
                        dynasm!(a ; .arch x64 ; mov eax, [r11 + at(rs)]);
                        match op {
                            ImmOp::Addiu => dynasm!(a ; .arch x64 ; add eax, imm),
                            ImmOp::Andi => dynasm!(a ; .arch x64 ; and eax, imm),
                            ImmOp::Ori => dynasm!(a ; .arch x64 ; or eax, imm),
                            _ => dynasm!(a ; .arch x64 ; xor eax, imm),
                        }
                    }
                }
                rt
            }
            Inst::Shift { op, rd, rt, sa } => {
                let sa = sa as i8;
                dynasm!(a ; .arch x64 ; mov eax, [r11 + at(rt)]);
                match op {
                    ShiftOp::Sll => dynasm!(a ; .arch x64 ; shl eax, sa),
                    ShiftOp::Srl => dynasm!(a ; .arch x64 ; shr eax, sa),
                    ShiftOp::Sra => dynasm!(a ; .arch x64 ; sar eax, sa),
                }
                rd
            }
            Inst::Lui { rt, imm } => {
                dynasm!(a ; .arch x64 ; mov eax, imm as i32);
                rt
            }
        };
        if dst != 0 {
            dynasm!(a ; .arch x64 ; mov [r11 + at(dst)], eax);
        }
    }
    let exit = a.offset().0;
    // mov eax, imm32 is five bytes: room for jmp rel32.
    dynasm!(a ; .arch x64 ; mov eax, src.next_pc as i32 ; ret);
    Ok((a.finalize().map_err(|e| e.to_string())?, body, exit))
}

#[cfg(target_arch = "aarch64")]
type Asm = VecAssembler<dynasmrt::aarch64::Aarch64Relocation>;

#[cfg(target_arch = "aarch64")]
fn emit(src: &Source) -> Result<(Vec<u8>, usize, usize), String> {
    let mut a = Asm::new(0);
    // Guest registers at x0; w9 and w10 are scratch.
    let at = |r: u8| 4 * r as u32;
    let load_imm = |a: &mut Asm, v: u32| {
        dynasm!(a ; .arch aarch64 ; movz w10, v & 0xFFFF ; movk w10, v >> 16, lsl 16);
    };
    for inst in &src.code {
        let dst = match *inst {
            Inst::Reg { op, rd, rs, rt } => {
                dynasm!(a ; .arch aarch64 ; ldr w9, [x0, at(rs)] ; ldr w10, [x0, at(rt)]);
                match op {
                    RegOp::Addu => dynasm!(a ; .arch aarch64 ; add w9, w9, w10),
                    RegOp::Subu => dynasm!(a ; .arch aarch64 ; sub w9, w9, w10),
                    RegOp::And => dynasm!(a ; .arch aarch64 ; and w9, w9, w10),
                    RegOp::Or => dynasm!(a ; .arch aarch64 ; orr w9, w9, w10),
                    RegOp::Xor => dynasm!(a ; .arch aarch64 ; eor w9, w9, w10),
                    RegOp::Nor => dynasm!(a ; .arch aarch64 ; orr w9, w9, w10 ; mvn w9, w9),
                    RegOp::Slt => dynasm!(a ; .arch aarch64 ; cmp w9, w10 ; cset w9, lt),
                    RegOp::Sltu => dynasm!(a ; .arch aarch64 ; cmp w9, w10 ; cset w9, lo),
                    // The register shifts take the amount modulo 32, as MIPS does.
                    RegOp::Sllv => dynasm!(a ; .arch aarch64 ; lsl w9, w10, w9),
                    RegOp::Srlv => dynasm!(a ; .arch aarch64 ; lsr w9, w10, w9),
                    RegOp::Srav => dynasm!(a ; .arch aarch64 ; asr w9, w10, w9),
                }
                rd
            }
            Inst::Imm { op, rt, rs, imm } => {
                // Logical immediates only encode bit patterns, so every
                // immediate goes through a register.
                dynasm!(a ; .arch aarch64 ; ldr w9, [x0, at(rs)]);
                load_imm(&mut a, imm);
                match op {
                    ImmOp::Addiu => dynasm!(a ; .arch aarch64 ; add w9, w9, w10),
                    ImmOp::Andi => dynasm!(a ; .arch aarch64 ; and w9, w9, w10),
                    ImmOp::Ori => dynasm!(a ; .arch aarch64 ; orr w9, w9, w10),
                    ImmOp::Xori => dynasm!(a ; .arch aarch64 ; eor w9, w9, w10),
                    ImmOp::Slti => dynasm!(a ; .arch aarch64 ; cmp w9, w10 ; cset w9, lt),
                    ImmOp::Sltiu => dynasm!(a ; .arch aarch64 ; cmp w9, w10 ; cset w9, lo),
                }
                rt
            }
            Inst::Shift { op, rd, rt, sa } => {
                let sa = sa as u32;
                dynasm!(a ; .arch aarch64 ; ldr w10, [x0, at(rt)]);
                match op {
                    ShiftOp::Sll => dynasm!(a ; .arch aarch64 ; lsl w9, w10, sa),
                    ShiftOp::Srl => dynasm!(a ; .arch aarch64 ; lsr w9, w10, sa),
                    ShiftOp::Sra => dynasm!(a ; .arch aarch64 ; asr w9, w10, sa),
                }
                rd
            }
            Inst::Lui { rt, imm } => {
                dynasm!(a ; .arch aarch64 ; movz w9, imm >> 16, lsl 16);
                rt
            }
        };
        if dst != 0 {
            dynasm!(a ; .arch aarch64 ; str w9, [x0, at(dst)]);
        }
    }
    let exit = a.offset().0;
    // The first instruction becomes `b` when linked.
    dynasm!(a ; .arch aarch64
        ; movz w0, src.next_pc & 0xFFFF
        ; movk w0, src.next_pc >> 16, lsl 16
        ; ret
    );
    Ok((a.finalize().map_err(|e| e.to_string())?, 0, exit))
}
