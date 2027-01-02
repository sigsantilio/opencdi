// Test-only host: plain RAM plus the m68k core, no OpenCDI device models.
use crate::host::*;
use crate::layout::*;
use m68k::{AddressBus, CpuCore, CpuType};

thread_local! {
    // The board and video standard of the next test machine: Mono-IV, NTSC.
    pub static BOARD: std::cell::Cell<(bool, bool)> = const { std::cell::Cell::new((false, false)) };
}

pub struct Bus {
    pub gains: [u8; 4],
    pub a: Vec<u8>,
    pub b: Vec<u8>,
    pub rom: Vec<u8>,
    pub nvram: Vec<u8>,
    pub sectors: Vec<[u8; SECTOR_RAW]>,
    pub ptr: (i32, i32, u8),
    pub adpcm: Vec<(usize, bool, bool, u32)>,
    pub cursor: (u32, u32),
    pub cycles: u64,
    pub video_irq: bool,
    pub mono4: bool,
    pub ntsc: bool,
    // A cartridge interrupt on this vector stays pending until the byte at the address is non-zero.
    pub cart: Option<(u8, u32)>,
    // Cartridge space from 0xD00000 as plain memory; empty without a cartridge.
    pub dvc: Vec<u8>,
}

impl Bus {
    fn slot(&mut self, addr: u32) -> Option<&mut u8> {
        let ad = addr & 0xFF_FFFF;
        match ad {
            0..=0x7_FFFF => Some(&mut self.a[ad as usize]),
            0x20_0000..=0x27_FFFF => Some(&mut self.b[(ad - 0x20_0000) as usize]),
            0x40_0000..=0x47_FFFF => Some(&mut self.rom[(ad - 0x40_0000) as usize]),
            0xD0_0000..=0xEF_FFFF => self.dvc.get_mut((ad - 0xD0_0000) as usize),
            0x32_0000..=0x32_FFFF if ad & 1 == 0 => self.nvram.get_mut(((ad - 0x32_0000) >> 1) as usize),
            _ => None,
        }
    }
}

impl AddressBus for Bus {
    fn read_byte(&mut self, address: u32) -> u8 {
        self.slot(address).map_or(0xFF, |b| *b)
    }
    fn read_word(&mut self, address: u32) -> u16 {
        ((self.read_byte(address) as u16) << 8) | self.read_byte(address.wrapping_add(1)) as u16
    }
    fn read_long(&mut self, address: u32) -> u32 {
        ((self.read_word(address) as u32) << 16) | self.read_word(address.wrapping_add(2)) as u32
    }
    fn write_byte(&mut self, address: u32, value: u8) {
        if address & 0xFF_FFFF >= 0x40_0000 && address & 0xFF_FFFF < 0x48_0000 {
            return;
        }
        if let Some(b) = self.slot(address) {
            *b = value;
        }
    }
    fn write_word(&mut self, address: u32, value: u16) {
        self.write_byte(address, (value >> 8) as u8);
        self.write_byte(address.wrapping_add(1), value as u8);
    }
    fn write_long(&mut self, address: u32, value: u32) {
        self.write_word(address, (value >> 16) as u16);
        self.write_word(address.wrapping_add(2), value as u16);
    }
}

pub struct TestHost {
    pub cpu: CpuCore,
    pub bus: Bus,
}

impl TestHost {
    pub fn new() -> Self {
        let (mono4, ntsc) = BOARD.get();
        let mut cpu = CpuCore::new();
        cpu.set_cpu_type(CpuType::SCC68070);
        let bus = Bus {
            gains: [0; 4],
            a: vec![0; BANK_SIZE as usize],
            b: vec![0; BANK_SIZE as usize],
            rom: vec![0; ROM_SIZE],
            nvram: vec![0; if mono4 { 0x8000 } else { 0x2000 }],
            sectors: Vec::new(),
            ptr: (0, 0, 0),
            adpcm: Vec::new(),
            cursor: (0, 0),
            cycles: 0,
            video_irq: false,
            mono4,
            ntsc,
            cart: None, dvc: Vec::new(),
        };
        Self { cpu, bus }
    }
    pub fn install_rom(&mut self, image: &[u8]) {
        self.bus.rom[..image.len()].copy_from_slice(image);
        let (a, rom) = (&mut self.bus.a, &self.bus.rom);
        a[0..8].copy_from_slice(&rom[0..8]);
    }
    pub fn reset(&mut self) {
        self.cpu.reset(&mut self.bus);
    }
    // Runs until the CPU surfaces a TRAP instruction; returns its number.
    pub fn run_to_trap(&mut self, max_batches: usize) -> Option<u8> {
        for _ in 0..max_batches {
            let r = self.cpu.run_for_cycles(&mut self.bus, 64);
            self.bus.cycles += r.cycles as u64;
            if let m68k::CycleBatchExit::TrapInstruction { trap_num } = r.exit {
                return Some(trap_num);
            }
        }
        None
    }
}

impl Cpu for TestHost {
    fn d(&self, i: usize) -> u32 { self.cpu.d(i) }
    fn set_d(&mut self, i: usize, v: u32) { self.cpu.set_d(i, v) }
    fn a(&self, i: usize) -> u32 { self.cpu.a(i) }
    fn set_a(&mut self, i: usize, v: u32) { self.cpu.set_a(i, v) }
    fn pc(&self) -> u32 { self.cpu.pc }
    fn set_pc(&mut self, v: u32) { self.cpu.pc = v }
    fn sr(&self) -> u16 { self.cpu.get_sr() }
    fn set_sr(&mut self, v: u16) { self.cpu.set_sr(v) }
    fn usp(&self) -> u32 { self.cpu.get_usp() }
    fn set_usp(&mut self, v: u32) { self.cpu.set_usp(v) }
    fn ssp(&self) -> u32 { self.cpu.sp() }
    fn set_ssp(&mut self, v: u32) { self.cpu.set_sp(v) }
    fn set_stopped(&mut self, s: bool) { self.cpu.stopped = s as u32 }
}

impl Mem for TestHost {
    fn read_u8(&mut self, addr: u32) -> u8 { self.bus.read_byte(addr) }
    fn write_u8(&mut self, addr: u32, v: u8) { self.bus.write_byte(addr, v) }
}

impl Disc for TestHost {
    fn present(&self) -> bool { !self.bus.sectors.is_empty() }
    fn total_sectors(&self) -> u32 { self.bus.sectors.len() as u32 }
    fn toc(&self) -> Vec<[u8; 5]> { vec![[1, 0xA0, 1, 0, 0], [1, 0xA1, 1, 0, 0], [1, 0xA2, 0, 3, 0], [1, 1, 0, 2, 0]] }
    fn read_sector(&mut self, lba: u32, out: &mut [u8; SECTOR_RAW]) -> bool {
        match self.bus.sectors.get(lba as usize) {
            Some(s) => { *out = *s; true }
            None => false,
        }
    }
}

impl Audio for TestHost {
    fn adpcm_sector(&mut self, payload: &[u8], stereo: bool, eight_bit: bool, rate: u32) {
        self.bus.adpcm.push((payload.len(), stereo, eight_bit, rate));
    }
    fn set_attenuation(&mut self, gains: [u8; 4]) { self.bus.gains = gains; }
    fn cdda_sector(&mut self, raw: &[u8]) { self.bus.adpcm.push((raw.len() + 2_000_000, true, false, 44100)); }
    fn audio_map_groups(&mut self, payload: &[u8], stereo: bool, eight_bit: bool, rate: u32) {
        self.bus.adpcm.push((payload.len() + 1_000_000, stereo, eight_bit, rate));
    }
}

impl Pointer for TestHost {
    fn pointer(&mut self) -> (i32, i32, u8) { self.bus.ptr }
    fn set_pointer(&mut self, x: i32, y: i32) { self.bus.ptr.0 = x; self.bus.ptr.1 = y; }
    fn set_cursor(&mut self, position: u32, control: u32, _pattern: &[u16; 16]) { self.bus.cursor = (position, control); }
}

impl Clock for TestHost {
    fn cycles(&self) -> u64 { self.bus.cycles }
    fn field(&self) -> u64 { self.bus.cycles / (312 * 960) }
    fn scanline(&self) -> u32 { ((self.bus.cycles / 960) % 312) as u32 }
    fn lines_per_field(&self) -> u32 { 312 }
    fn cycles_per_line(&self) -> u32 { 960 }
    fn cycles_per_sector(&self) -> u32 { 200_000 }
    fn pal(&self) -> bool { !self.bus.ntsc }
}

impl Board for TestHost {
    fn mono4(&self) -> bool { self.bus.mono4 }
    fn cart_irq(&mut self) -> Option<u8> {
        let (v, ack) = self.bus.cart?;
        (self.bus.a[ack as usize] == 0).then_some(v)
    }
}

impl Video for TestHost {
    fn take_video_irq(&mut self) -> bool { std::mem::take(&mut self.bus.video_irq) }
}

impl TestHost {
    // Runs whole scanlines: kernel line work, then CPU batches with traps handed to the kernel.
    pub fn run_lines(&mut self, k: &mut crate::kernel::Kernel, lines: u32) {
        for _ in 0..lines {
            let end = (self.bus.cycles / 960 + 1) * 960;
            k.on_scanline(self);
            while self.bus.cycles < end {
                let r = self.cpu.run_for_cycles(&mut self.bus, 32);
                self.bus.cycles += (r.cycles.max(1)) as u64;
                match r.exit {
                    m68k::CycleBatchExit::TrapInstruction { trap_num } => k.on_trap(self, trap_num),
                    m68k::CycleBatchExit::Stopped => self.bus.cycles = end,
                    m68k::CycleBatchExit::IllegalInstruction { .. } => self.cpu.pc = 0x7804,
                    _ => {}
                }
            }
        }
    }

    // Powers on with the generated stub ROM and runs to the boot gate.
    pub fn power_on(&mut self) -> crate::kernel::Kernel {
        let rom = crate::stubrom::build();
        self.install_rom(&rom.image);
        self.reset();
        assert_eq!(self.run_to_trap(500), Some(crate::stubrom::TRAP_BOOT));
        let mut k = crate::kernel::Kernel::new(rom.idle_pc);
        k.stubs = (rom.ret_pc, rom.svc_base);
        k.on_trap(self, crate::stubrom::TRAP_BOOT);
        k
    }
}
