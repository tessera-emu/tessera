//! Runs a script of register writes through the FM chip, for
//! `tools/compare-megadrive-fm.sh` to set beside the original Nuked-OPN2
//! built from its C (`tools/megadrive-fm/harness.c`, whose first lines say
//! what a script holds).
//!
//! ```text
//! fm_compare MODEL SCRIPT OUT             every step's output and every read, to OUT
//! fm_compare MODEL SCRIPT C_OUT samples   whole samples wherever the script allows, against the C's steps added up
//! fm_compare MODEL bench N [samples]      the speed of N steps, one at a time or in whole samples
//! ```
//!
//! MODEL is 0 for the YM2612 and 1 for the YM3438.

use std::io::Write;
use std::time::Instant;

use tessera_megadrive::ym2612::{Model, Ym2612};

fn main() {
    let args: Vec<String> = std::env::args().collect();
    if args.len() < 4 {
        eprintln!("usage: fm_compare MODEL SCRIPT OUT [samples] | fm_compare MODEL bench N [samples]");
        std::process::exit(2);
    }
    let model = if args[1] == "0" { Model::Ym2612 } else { Model::Ym3438 };
    let mut chip = Ym2612::new(model);
    let samples = args.len() > 4;
    if args[2] == "bench" {
        bench(&mut chip, args[3].parse().expect("a number of steps"), samples);
        return;
    }
    let script = std::fs::read(&args[2]).expect("the script");
    if samples {
        let want = std::fs::read(&args[3]).expect("the C's output");
        match by_sample(&mut chip, &script, &want) {
            Ok((samples, steps)) => println!("SAME ({samples} whole samples, {steps} single steps)"),
            Err((what, at)) => {
                println!("DIFFERENT: {what} at script byte {at}");
                std::process::exit(1);
            }
        }
    } else {
        let out = std::fs::File::create(&args[3]).expect("the output file");
        by_step(&mut chip, &script, &mut std::io::BufWriter::with_capacity(1 << 20, out));
    }
}

/// Every step's two outputs and every read, written as the C harness writes
/// them.
fn by_step(chip: &mut Ym2612, script: &[u8], out: &mut impl Write) {
    let mut i = 0;
    while i < script.len() {
        let op = script[i];
        i += 1;
        match op {
            0 => {
                let n = u32::from_le_bytes(script[i..i + 4].try_into().unwrap());
                i += 4;
                for _ in 0..n {
                    let [l, r] = chip.clock();
                    out.write_all(&l.to_le_bytes()).unwrap();
                    out.write_all(&r.to_le_bytes()).unwrap();
                }
            }
            1 => {
                chip.write(script[i], script[i + 1]);
                i += 2;
            }
            2 => {
                out.write_all(&[chip.read(script[i])]).unwrap();
                i += 1;
            }
            3 => {
                chip.set_test_pin(script[i] & 1 != 0);
                i += 1;
            }
            4 => chip.reset(),
            5 => out.write_all(&[chip.irq() as u8]).unwrap(),
            6 => out.write_all(&[chip.test_pin() as u8]).unwrap(),
            _ => panic!("bad op {op} at {i}"),
        }
    }
}

/// The same script with `clock_sample` wherever 24 steps start a sample and
/// nothing touches the chip inside them, checked against the C's output.
/// Gives the counts of whole samples and single steps, or what differed and
/// where in the script.
fn by_sample(chip: &mut Ym2612, script: &[u8], want: &[u8]) -> Result<(u64, u64), (&'static str, usize)> {
    let at = |w: usize| i16::from_le_bytes([want[w], want[w + 1]]) as i32;
    let (mut i, mut w, mut pos, mut samples, mut steps) = (0, 0, 0u32, 0u64, 0u64);
    while i < script.len() {
        let op = script[i];
        i += 1;
        match op {
            0 => {
                let mut n = u32::from_le_bytes(script[i..i + 4].try_into().unwrap());
                i += 4;
                while n > 0 {
                    if pos == 0 && n >= 24 {
                        let mut sum = [0i32; 2];
                        for k in 0..24 {
                            sum[0] += at(w + k * 4);
                            sum[1] += at(w + k * 4 + 2);
                        }
                        if chip.clock_sample() != sum {
                            return Err(("a sample", i));
                        }
                        w += 96;
                        n -= 24;
                        samples += 1;
                    } else {
                        let [l, r] = chip.clock();
                        if [l as i32, r as i32] != [at(w), at(w + 2)] {
                            return Err(("a step", i));
                        }
                        w += 4;
                        n -= 1;
                        pos = (pos + 1) % 24;
                        steps += 1;
                    }
                }
            }
            1 => {
                chip.write(script[i], script[i + 1]);
                i += 2;
            }
            2 => {
                if chip.read(script[i]) != want[w] {
                    return Err(("a read", i));
                }
                w += 1;
                i += 1;
            }
            3 => {
                chip.set_test_pin(script[i] & 1 != 0);
                i += 1;
            }
            4 => {
                chip.reset();
                pos = 0;
            }
            5 => {
                if chip.irq() as u8 != want[w] {
                    return Err(("the interrupt pin", i));
                }
                w += 1;
            }
            6 => {
                if chip.test_pin() as u8 != want[w] {
                    return Err(("the test pin", i));
                }
                w += 1;
            }
            _ => panic!("bad op {op} at {i}"),
        }
    }
    if w != want.len() {
        return Err(("the length", i));
    }
    Ok((samples, steps))
}

/// A register write as the harness's own `bench` makes it: the address, two
/// steps, the value, thirty steps.
fn set(chip: &mut Ym2612, reg: u8, part: u8, value: u8) {
    chip.write(part * 2, reg);
    for _ in 0..2 {
        chip.clock();
    }
    chip.write(part * 2 + 1, value);
    for _ in 0..30 {
        chip.clock();
    }
}

/// Six voices sounding, then `n` steps timed. The setup is the C harness's,
/// so the two sums match; it is 198 writes of 32 steps, which is 264 whole
/// samples, so `clock_sample` starts on a sample.
fn bench(chip: &mut Ym2612, n: u64, samples: bool) {
    const OPERATORS: [u8; 4] = [0, 8, 4, 12];
    for part in 0..2u8 {
        for c in 0..3u8 {
            for (op, offset) in OPERATORS.into_iter().enumerate() {
                let (o, op) = (offset + c, op as u8);
                set(chip, 0x30 + o, part, 0x01 + op);
                set(chip, 0x40 + o, part, if op == 3 { 0 } else { 0x18 });
                set(chip, 0x50 + o, part, 0x1f);
                set(chip, 0x60 + o, part, 0x05);
                set(chip, 0x70 + o, part, 0x02);
                set(chip, 0x80 + o, part, 0x25);
                set(chip, 0x90 + o, part, 0);
            }
            set(chip, 0xa4 + c, part, 0x22 + part * 8 + c);
            set(chip, 0xa0 + c, part, 0x69 + c * 40);
            set(chip, 0xb0 + c, part, 0x20 + ((part * 3 + c) & 7));
            set(chip, 0xb4 + c, part, 0xc0);
            set(chip, 0x28, 0, 0xf0 | (part * 4 + c));
        }
    }
    let started = Instant::now();
    let mut sum = 0i64;
    let n = if samples { n / 24 * 24 } else { n };
    if samples {
        for _ in 0..n / 24 {
            let [l, r] = chip.clock_sample();
            sum += l as i64 + r as i64;
        }
    } else {
        for _ in 0..n {
            let [l, r] = chip.clock();
            sum += l as i64 + r as i64;
        }
    }
    let s = started.elapsed().as_secs_f64();
    let how = if samples { " in whole samples" } else { "" };
    println!("Rust: {n} steps{how} in {s:.3} s = {:.0} steps/s (sum {sum})", n as f64 / s);
}
