//! Start a Satellaview download the way the hardware did, from the menu of
//! the house in the BS-X cartridge's town, and say what the cartridge's
//! chip was set to as it handed over: what starting one straight in has to
//! leave the machine as.
//!
//! bsx_trace <BS-X file> <download> [frames]

use tessera_core::{Button, InputState, System};
use tessera_snes::{Cart, Snes};

fn main() {
    let mut args = std::env::args().skip(1);
    let bios = std::fs::read(args.next().expect("the BS-X cartridge's file")).unwrap();
    let path = args.next().expect("a download");
    let frames: u32 = args.next().map_or(9600, |n| n.parse().unwrap());
    let name = std::path::Path::new(&path).file_name().unwrap().to_string_lossy().into_owned();
    let file = tessera_loader::unpack(&name, std::fs::read(&path).unwrap()).unwrap();
    if let Some(h) = tessera_snes::PackHeader::parse(&file.data) {
        let raw = &file.data[h.at + 0x20..h.at + 0x30];
        println!("header: script {}, {:?}, blocks {:08X}, starts {:?}, map {:02X}, execution {:02X}", h.script, h.map, h.blocks, h.starts, raw[8], raw[9]);
    }
    let mut snes = Snes::new(Cart::town_with_pack(&bios, &file.data).unwrap());
    let sum = |snes: &Snes| snes.framebuffer().pixels.iter().fold(0xCBF2_9CE4_8422_2325u64, |sum, &b| (sum ^ b as u64).wrapping_mul(0x0100_0000_01B3));
    let mut town = Vec::new();
    // Past the title, a name of three letters, a boy, into the house and
    // the first thing on its menu.
    let mut presses: Vec<(Button, u32)> = vec![(Button::Start, 1900), (Button::East, 2500), (Button::East, 2700), (Button::East, 2900), (Button::East, 3100), (Button::Start, 3700)];
    presses.extend([3900, 4300, 4600, 4900, 5200, 5500, 6800, 7500, 7800, 8100].map(|at| (Button::East, at)));
    presses.extend((6500..6700).step_by(6).map(|at| (Button::Up, at)));
    let mut last = 0;
    for frame in 0..frames {
        let mut input = InputState::default();
        for &(button, at) in &presses {
            if (at..at + 6).contains(&frame) {
                input.set(button, true);
            }
        }
        snes.run_frame_with(&[Some(input)]);
        town.push(sum(&snes));
        let bsx = snes.bus.cart.bsx.as_ref().unwrap();
        if bsx.settings() != last {
            last = bsx.settings();
            let same = bsx.psram.iter().zip(&file.data).take_while(|(a, b)| a == b).count();
            println!("frame {frame}: settings {last:014b} (bits 13..0), memory matches the pack for {same} bytes");
        }
    }
    let bsx = snes.bus.cart.bsx.as_ref().unwrap();
    let same = bsx.psram.iter().zip(&file.data).take_while(|(a, b)| a == b).count();
    println!("end: memory matches the pack for {same} bytes; pack written: {}", bsx.pack.as_ref().is_some_and(|p| p.changed()));
    // The same download started straight in, with the cartridge's ROM
    // there to call: its pictures against the town's, at whichever
    // number of frames apart has the most of them the same.
    let mut cart = Cart::for_pack(&file.data).unwrap();
    cart.set_chip_file("BS-X.bin", &bios).unwrap();
    let mut snes = Snes::new(cart);
    let straight: Vec<u64> = (0..1500).map(|_| {
        snes.run_frame_with(&[Some(InputState::default())]);
        sum(&snes)
    }).collect();
    let distinct = straight.iter().collect::<std::collections::HashSet<_>>().len();
    let best = (7000..town.len().saturating_sub(300)).map(|apart| (straight.iter().zip(&town[apart..]).filter(|(a, b)| a == b).count(), apart)).max();
    match best {
        Some((same, apart)) => println!("straight in: {distinct} different pictures in 1500 frames; {same} of {} the town's, {apart} frames on", straight.len().min(town.len() - apart)),
        None => println!("straight in: {distinct} different pictures; the town's run was too short to compare"),
    }
}
