// Narrow interface between the system software and the emulator, implemented for Machine.
pub trait Cpu {
    fn d(&self, i: usize) -> u32;
    fn set_d(&mut self, i: usize, v: u32);
    fn a(&self, i: usize) -> u32;
    fn set_a(&mut self, i: usize, v: u32);
    fn pc(&self) -> u32;
    fn set_pc(&mut self, v: u32);
    fn sr(&self) -> u16;
    fn set_sr(&mut self, v: u16);
    fn usp(&self) -> u32;
    fn set_usp(&mut self, v: u32);
    fn ssp(&self) -> u32;
    fn set_ssp(&mut self, v: u32);
    // Clears the STOP state so a parked CPU runs again.
    fn set_stopped(&mut self, stopped: bool);
}

// A register file; a[7] is the stack pointer of the state the context runs in.
#[derive(Clone, Copy, Default, Debug, PartialEq, Eq)]
pub struct Regs {
    pub d: [u32; 8],
    pub a: [u32; 8],
    pub pc: u32,
    pub ccr: u8,
    // True while the context runs in system state (a6 and a7 then belong to that state).
    pub sup: bool,
}

pub fn save_regs(h: &dyn Host) -> Regs {
    let mut r = Regs { pc: h.pc(), ccr: h.sr() as u8, sup: h.sr() & 0x2000 != 0, ..Default::default() };
    for i in 0..8 {
        r.d[i] = h.d(i);
        r.a[i] = h.a(i);
    }
    r
}

// Puts the CPU into the state of the given context (user state, or system state with mask 0).
pub fn load_regs(h: &mut dyn Host, r: &Regs) {
    h.set_sr(r.ccr as u16 | if r.sup { 0x2000 } else { 0 });
    h.set_stopped(false);
    for i in 0..8 {
        h.set_d(i, r.d[i]);
        h.set_a(i, r.a[i]);
    }
    h.set_pc(r.pc);
}

// Emulated bus access; device windows behave as the CPU would see them.
pub trait Mem {
    fn read_u8(&mut self, addr: u32) -> u8;
    fn write_u8(&mut self, addr: u32, v: u8);
    fn read_u16(&mut self, addr: u32) -> u16 {
        ((self.read_u8(addr) as u16) << 8) | self.read_u8(addr.wrapping_add(1)) as u16
    }
    fn write_u16(&mut self, addr: u32, v: u16) {
        self.write_u8(addr, (v >> 8) as u8);
        self.write_u8(addr.wrapping_add(1), v as u8);
    }
    fn read_u32(&mut self, addr: u32) -> u32 {
        ((self.read_u16(addr) as u32) << 16) | self.read_u16(addr.wrapping_add(2)) as u32
    }
    fn write_u32(&mut self, addr: u32, v: u32) {
        self.write_u16(addr, (v >> 16) as u16);
        self.write_u16(addr.wrapping_add(2), v as u16);
    }
}

pub const SECTOR_RAW: usize = 2352;

pub trait Disc {
    fn present(&self) -> bool;
    fn total_sectors(&self) -> u32;
    // Raw 2352-byte sector, header and subheader included; false when out of range.
    fn read_sector(&mut self, lba: u32, out: &mut [u8; SECTOR_RAW]) -> bool;
    // The disc's table of contents as the lead-in gives it: control, point, minute, second, frame (BCD) for A0, A1, A2 and every track.
    fn toc(&self) -> Vec<[u8; 5]> {
        Vec::new()
    }
}

pub trait Audio {
    // One selected ADPCM sector payload (2304 bytes) with its coding parameters.
    fn adpcm_sector(&mut self, payload: &[u8], stereo: bool, eight_bit: bool, rate: u32);
    // Sound groups of a sound map played through the audio processor.
    fn audio_map_groups(&mut self, payload: &[u8], stereo: bool, eight_bit: bool, rate: u32);
    // One raw Red Book sector (2352 bytes of 16-bit stereo at 44.1 kHz).
    fn cdda_sector(&mut self, raw: &[u8]);
    // Output mix gains: left to left, left to right, right to right, right to left.
    fn set_attenuation(&mut self, gains: [u8; 4]);
}

pub trait Pointer {
    // Absolute position (h 0..767, v 0..559) and button bits (bit 0 button 1, bit 1 button 2).
    fn pointer(&mut self) -> (i32, i32, u8);
    // Movement since the last call that the position above could not follow because it was at its edge (490 only).
    fn pointer_push(&mut self) -> (i32, i32) { (0, 0) }
    // The title moves the pointer (SS_PT set position); later reads continue from there.
    fn set_pointer(&mut self, x: i32, y: i32);
    // Graphics cursor registers of the display chip: position word, control word, 16 pattern rows.
    fn set_cursor(&mut self, position: u32, control: u32, pattern: &[u16; 16]);
}

pub trait Clock {
    // Total CPU cycles since power on.
    fn cycles(&self) -> u64;
    fn field(&self) -> u64;
    fn scanline(&self) -> u32;
    fn lines_per_field(&self) -> u32;
    fn cycles_per_line(&self) -> u32;
    fn cycles_per_sector(&self) -> u32;
    // Video line system: true for 625-line PAL.
    fn pal(&self) -> bool;
}

pub trait Video {
    // True once per executed interrupt instruction of the display program; clears the request.
    fn take_video_irq(&mut self) -> bool;
}

pub trait Board {
    // True on the Mono-IV board (490): 32 KB NVRAM, IKAT pointer, CIAP audio.
    fn mono4(&self) -> bool;
    // The vector of a pending interrupt of the video cartridge, as the interrupt acknowledge would read it.
    fn cart_irq(&mut self) -> Option<u8>;
}

pub trait Host: Cpu + Mem + Disc + Audio + Pointer + Clock + Video + Board {}
impl<T: Cpu + Mem + Disc + Audio + Pointer + Clock + Video + Board> Host for T {}
