// A cartridge ROM of our own for the Digital Video cartridge, as 68000 code: a player's own system ROM finds its modules and runs them.
pub mod asm68;
use crate::module::{be16, crc24, SYNC};

// OpenCDI src/bios.rs: size of a cartridge ROM image
pub const SIZE: usize = 256 * 1024;
const EQUATES: &str = include_str!("equates.inc");
// Green Book figures IX.4.13 and IX.5.7: the device status lines of both decoders; a 220 with its cartridge lists two memory banks
const DEVICE_LINES: &str = "90:/mv:RV=\"CTP2\":\r91:/ma:\r30:RAM00:SZ#8:AT#150:\r30:RAM01:CO#90:AT#700:\r";
// The status lines a 490 has with its cartridge
const DEVICE_LINES_490: &str = "90:/mv:RV=\"CTP3\":\r91:/ma:RV=\"CTP3\":\r30:RAM00:SZ#8:AT#150:\r30:RAM01:CO#90:AT#700:\r";
// both halves share the driver's storage, which the kernel gives out per port address (OS-9 Technical Manual, pipe devices)
const PORT: u32 = 0xE0_4000;
// An empty data module: the kernel looks through unused space more slowly than through a module, so this gives the original's start-up time (call logs of both boards)
// The modules end here, whatever the size of the driver
const FILL_TO: usize = 154_000;
const FILL_TO_490: usize = 148_428;
// The filler comes in this many modules, for as many entries in the module directory as with the original: a 220 with 80 has to enlarge the directory in a title's first load (85 in use on the 220, 77 on the 490)
const FILLERS: usize = 6;
const FILLERS_490: usize = 8;
// Entries of the 490's start program that only take the kernel's time: that player looks for a module this ROM does not have, and the search ends sooner than finding it
const IDLE_REFS: usize = 80;
// Star Trek II (a Video CD) links a program of this name to learn whether the cartridge knows Video CDs, and places its film by the answer; run, it ends at once
const VIDEO_CD: &str = "start     moveq #0,d1\n          os9 F_Exit\n";
// OS-9 Technical Manual: M$Opt
const M_OPTIONS: u32 = 0x48;

// A module with its fields at their header offsets, then the name, then the body (OS-9 Technical Manual, module header).
fn module(name: &str, kind: u16, attr: u16, name_at: u32, fields: &[(usize, &[u8])], body: &[u8]) -> Vec<u8> {
    let start = body_at(name, name_at) as usize;
    let size = (start + body.len() + 1 & !1) + 4;
    let mut m = vec![0u8; size];
    let mut put = |o: usize, b: &[u8]| m[o..o + b.len()].copy_from_slice(b);
    put(0, &SYNC.to_be_bytes());
    put(2, &1u16.to_be_bytes());
    put(4, &(size as u32).to_be_bytes());
    put(0x0C, &name_at.to_be_bytes());
    put(0x10, &0x0555u16.to_be_bytes());
    put(0x12, &kind.to_be_bytes());
    put(0x14, &attr.to_be_bytes());
    put(0x16, &1u16.to_be_bytes());
    fields.iter().for_each(|(o, b)| put(*o, b));
    put(name_at as usize, name.as_bytes());
    put(start, body);
    let parity = (0..23).fold(0xFFFFu16, |x, i| x ^ be16(&m, i * 2));
    m[0x2E..0x30].copy_from_slice(&parity.to_be_bytes());
    let crc = crc24(&m[..size - 3]);
    m[size - 3..].copy_from_slice(&crc.to_be_bytes()[1..]);
    m
}

fn body_at(name: &str, name_at: u32) -> u32 {
    (name_at + name.len() as u32 + 2) & !1
}

fn code(name: &str, kind: u16, source: &str, impeg: bool) -> Result<Vec<u8>, String> {
    let at = body_at(name, 0x40);
    let (body, syms) = asm68::assemble(&format!("{EQUATES}\n{source}"), at, &[("IMPEG", impeg as i64)]).map_err(|e| format!("{name}: {e}"))?;
    let storage = syms.get("STATIC").copied().unwrap_or(0) as u32;
    Ok(module(name, kind, 0xA001, 0x40, &[(0x30, &at.to_be_bytes()), (0x38, &storage.to_be_bytes())], &body))
}

// A program with empty tables of initialised data (the kernel refuses one 8-byte block for both) and 1 KB for its stack unless it is the first (OS-9 Technical Manual, program modules).
fn program(name: &str, source: &str, impeg: bool, attr: u16) -> Result<Vec<u8>, String> {
    let at = body_at(name, 0x48);
    let first = name == "sysgo";
    let idle = if first && impeg { IDLE_REFS } else { 0 };
    let refs = [&[0; 10][..], &(idle as u16).to_be_bytes(), &vec![0; 2 * idle + 12]].concat();
    let code = at + refs.len() as u32;
    let (body, _) = asm68::assemble(&format!("{EQUATES}\n{source}"), code, &[("IMPEG", impeg as i64)]).map_err(|e| format!("{name}: {e}"))?;
    let body = [&refs[..], &body].concat();
    // As little memory as the player's own first program, so that a title's memory lies at the same addresses
    let size = if first { 0x40u32 } else { 0x400 };
    let (entry, data, refs, stack) = (code.to_be_bytes(), at.to_be_bytes(), (at + 8).to_be_bytes(), size.to_be_bytes());
    Ok(module(name, 0x0101, attr, 0x48, &[(0x30, &entry), (0x38, &stack), (0x3C, &stack), (0x40, &data), (0x44, &refs)], &body))
}

fn descriptor(name: &str, audio: bool) -> Vec<u8> {
    // Green Book figure IX.8.20; no colour, size or address of decoder memory
    let options: [u8; 16] = [13, 0, if audio { 32 } else { 64 }, audio as u8, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0];
    let at = body_at(name, M_OPTIONS + 16);
    let names = b"ocfilm\0ocmpeg\0";
    let fields: [(usize, &[u8]); 6] = [
        (0x30, &PORT.to_be_bytes()),
        (0x34, &[0x5A, 4, 0x40, 0x07]),
        (0x38, &(at as u16).to_be_bytes()),
        (0x3A, &(at as u16 + 7).to_be_bytes()),
        (0x46, &16u16.to_be_bytes()),
        (M_OPTIONS as usize, &options),
    ];
    module(name, 0x0F00, 0x8001, M_OPTIONS + 16, &fields, names)
}

// The ROM image for the 220's cartridge, or for the 490's.
pub fn build(impeg: bool) -> Result<Vec<u8>, String> {
    let lines = [if impeg { DEVICE_LINES_490 } else { DEVICE_LINES }.as_bytes(), &[0]].concat();
    let at = body_at("csd_film", 0x34);
    // A revision above the player's own makes the kernel take this first program
    let mut rom = program("sysgo", include_str!("sysgo.s"), impeg, 0x80FF)?;
    rom.extend(module("csd_film", 0x0500, 0x8001, 0x34, &[(0x30, &at.to_be_bytes())], &lines));
    rom.extend(descriptor("mv", false));
    rom.extend(descriptor("ma", true));
    rom.extend(code("ocfilm", 0x0D01, include_str!("manager.s"), impeg)?);
    rom.extend(code("ocmpeg", 0x0E01, include_str!("driver.s"), impeg)?);
    rom.extend(program("vcd", VIDEO_CD, impeg, 0x8000)?);
    let (end, parts) = if impeg { (FILL_TO_490, FILLERS_490) } else { (FILL_TO, FILLERS) };
    let fill = end - rom.len();
    (1..=parts).for_each(|i| rom.extend(module(&format!("ocfill{i}"), 0x0400, 0x8001, 0x34, &[], &vec![0; fill / parts - 64])));
    rom.resize(SIZE, 0xFF);
    Ok(rom)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::module;

    #[test]
    fn both_images_hold_good_modules_back_to_back() {
        for impeg in [false, true] {
            let rom = build(impeg).unwrap_or_else(|e| panic!("{e}"));
            let (mut at, mut names) = (0, Vec::new());
            while be16(&rom, at) == SYNC {
                let size = module::be32(&rom, at + 4) as usize;
                let m = &rom[at..at + size];
                assert!(module::parity_ok(m) && module::crc_ok(m));
                names.push(module::parse(m, true).unwrap().name);
                at += size;
            }
            assert_eq!(names[..7], ["sysgo", "csd_film", "mv", "ma", "ocfilm", "ocmpeg", "vcd"]);
            assert_eq!(names.len(), if impeg { 15 } else { 13 });
            assert!(at.abs_diff(if impeg { FILL_TO_490 } else { FILL_TO }) < 32);
            assert_eq!(rom.len(), SIZE);
        }
    }
}
