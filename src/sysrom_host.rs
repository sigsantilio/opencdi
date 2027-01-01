// Binds the built-in system software (`sysrom`) to the machine: CPU registers, bus, disc, audio, pointer and clock.
use crate::bus::CdiBus;
use m68k::{AddressBus, CpuCore};
use sysrom::host::*;
use sysrom::kernel::Kernel;
use sysrom::stubrom::{self, TRAP_BOOT, TRAP_RET, TRAP_SVC};

// What the machine needs from a replacement for the system ROM; the machine knows nothing else about it.
pub trait SystemSoftware {
    // Stub ROM image (vector table and service stubs) placed at the ROM window.
    fn image(&self) -> &[u8];
    // Called once per scanline before the CPU runs the line.
    fn on_scanline(&mut self, host: &mut dyn Host);
    // True when the trap is a call a title made, false for the stub's own boot, service and return traps.
    fn trap_is_title_call(&self, pc: u32, trap: u8) -> bool;
    // A trap instruction was taken; the software performs the call and resumes the CPU.
    fn on_trap(&mut self, host: &mut dyn Host, trap: u8);
    // The application starts after this many CPU cycles since power on.
    fn set_start_after(&mut self, cycles: u64);
    // True once the disc's application and every program it started have exited.
    fn title_ended(&self) -> bool;
    // Optional state dump for the harness.
    fn debug_dump(&self) -> Option<String>;
    // The software's own state as one versioned blob.
    fn save_state(&self) -> Vec<u8>;
    // Restores a blob from `save_state`; on error the software is left unchanged.
    fn load_state(&mut self, data: &[u8]) -> Result<(), String>;
}

pub struct Sysrom {
    kernel: Kernel,
    image: Vec<u8>,
}

impl Sysrom {
    pub fn new() -> Self {
        let stub = stubrom::build();
        let mut kernel = Kernel::new(stub.idle_pc);
        kernel.stubs = (stub.ret_pc, stub.svc_base);
        Self { kernel, image: stub.image }
    }
}

impl SystemSoftware for Sysrom {
    fn image(&self) -> &[u8] { &self.image }
    fn on_scanline(&mut self, host: &mut dyn Host) { self.kernel.on_scanline(host) }
    fn trap_is_title_call(&self, pc: u32, trap: u8) -> bool {
        trap != TRAP_BOOT && !(pc >= 0x40_0000 && (trap == TRAP_SVC || trap == TRAP_RET))
    }
    fn on_trap(&mut self, host: &mut dyn Host, trap: u8) { self.kernel.on_trap(host, trap) }
    fn set_start_after(&mut self, cycles: u64) { self.kernel.start_after_cycles = cycles }
    fn title_ended(&self) -> bool { self.kernel.title_ended() }
    fn debug_dump(&self) -> Option<String> { self.kernel.debug.then(|| self.kernel.dump_procs()) }
    fn save_state(&self) -> Vec<u8> { self.kernel.save_state() }
    fn load_state(&mut self, data: &[u8]) -> Result<(), String> { self.kernel.load_state(data) }
}

pub struct SysHost<'a> {
    pub bus: &'a mut CdiBus,
    pub cpu: &'a mut CpuCore,
    pub cycles: u64,
    pub field: u64,
    pub line: u32,
}

impl Cpu for SysHost<'_> {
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

impl Mem for SysHost<'_> {
    fn read_u8(&mut self, addr: u32) -> u8 { self.bus.read_byte(addr) }
    fn write_u8(&mut self, addr: u32, v: u8) { self.bus.write_byte(addr, v) }
    fn read_u16(&mut self, addr: u32) -> u16 { self.bus.read_word(addr) }
    fn write_u16(&mut self, addr: u32, v: u16) { self.bus.write_word(addr, v) }
    fn read_u32(&mut self, addr: u32) -> u32 { self.bus.read_long(addr) }
    fn write_u32(&mut self, addr: u32, v: u32) { self.bus.write_long(addr, v) }
}

impl Disc for SysHost<'_> {
    fn present(&self) -> bool { self.bus.cdrom.is_some() }
    fn total_sectors(&self) -> u32 { self.bus.cdrom.as_ref().map_or(0, |c| c.total_sectors) }
    fn toc(&self) -> Vec<[u8; 5]> { self.bus.cdrom.as_ref().map_or_else(Vec::new, crate::cdic::Cdic::build_toc_packets) }
    fn read_sector(&mut self, lba: u32, out: &mut [u8; SECTOR_RAW]) -> bool {
        self.bus.cdrom.as_mut().is_some_and(|c| c.read_sector(lba, out))
    }
}

impl Audio for SysHost<'_> {
    fn adpcm_sector(&mut self, payload: &[u8], stereo: bool, eight_bit: bool, rate: u32) {
        self.bus.cdic.audio.decode_sector(payload, stereo, eight_bit, rate);
    }
    fn cdda_sector(&mut self, raw: &[u8]) {
        self.bus.cdic.audio.push_cdda(raw);
    }
    fn set_attenuation(&mut self, gains: [u8; 4]) {
        self.bus.slave.attenuation = gains;
        self.bus.cdic.audio.set_attenuation(gains);
        if let Some(m) = self.bus.mono4.as_deref_mut() {
            m.ciap.set_gains(gains);
        }
    }
    fn audio_map_groups(&mut self, payload: &[u8], stereo: bool, eight_bit: bool, rate: u32) {
        self.bus.cdic.audio.decode_audio_map_groups(payload, true, stereo, eight_bit, rate);
    }
}

impl Pointer for SysHost<'_> {
    fn pointer(&mut self) -> (i32, i32, u8) {
        if let Some(m) = self.bus.mono4.as_deref() {
            return m.ikat.pointer;
        }
        let s = &self.bus.slave;
        (s.device_mouse_x, s.device_mouse_y, s.input_mouse_btn)
    }
    fn pointer_push(&mut self) -> (i32, i32) {
        self.bus.mono4.as_deref_mut().map_or((0, 0), |m| std::mem::take(&mut m.ikat.pushed))
    }
    fn set_pointer(&mut self, x: i32, y: i32) {
        let s = &mut self.bus.slave;
        s.device_mouse_x = x.clamp(0, 767);
        s.device_mouse_y = y.clamp(0, 559);
        s.device_mouse_updated = true;
        if let Some(m) = self.bus.mono4.as_deref_mut() {
            m.ikat.pointer = (s.device_mouse_x, s.device_mouse_y, m.ikat.pointer.2);
        }
    }
    fn set_cursor(&mut self, position: u32, control: u32, pattern: &[u16; 16]) {
        let m = &mut self.bus.mcd212;
        m.cursor_position = position;
        m.cursor_control = control;
        m.cursor_pattern = *pattern;
    }
}

impl Clock for SysHost<'_> {
    fn cycles(&self) -> u64 { self.cycles }
    fn field(&self) -> u64 { self.field }
    fn scanline(&self) -> u32 { self.line }
    fn lines_per_field(&self) -> u32 { self.bus.mcd212.video_mode.total_scanlines() as u32 }
    fn cycles_per_line(&self) -> u32 { self.bus.mcd212.video_mode.cycles_per_scanline() }
    fn cycles_per_sector(&self) -> u32 { self.bus.mcd212.video_mode.cycles_per_sector() }
    fn pal(&self) -> bool { self.bus.mcd212.video_mode == crate::mcd212::VideoMode::Pal }
}

impl Board for SysHost<'_> {
    fn mono4(&self) -> bool { self.bus.mono4.is_some() }
    fn cart_irq(&mut self) -> Option<u8> {
        let d = &mut self.bus.dvc;
        (d.is_fitted() && d.irq_pending()).then(|| d.intack_vector())
    }
}

impl Video for SysHost<'_> {
    fn take_video_irq(&mut self) -> bool { std::mem::take(&mut self.bus.mcd212.vblank_irq) }
}
