use crate::bios::{self, BiosImage};
use crate::bus::{BoardKind, CdiBus};
use crate::mcd212::VideoMode;
use crate::os9_trace::Os9Trace;
#[cfg(feature = "sysrom")]
use crate::sysrom_host::{SysHost, Sysrom, SystemSoftware};
use crate::savestate::{self, Identity, Reader, State, StateError};
use m68k::{CpuCore, CpuType};
use std::path::Path;

pub struct Machine {
    pub bus: CdiBus,
    pub cpu: CpuCore,
    pub instructions: u64,
    /// Cycles the CPU ran past the end of the last scanline; the next line starts with them used up.
    pub cycle_debt: i32,
    pub os9_trace: Option<Box<Os9Trace>>,
    #[cfg(feature = "sysrom")]
    pub sysrom: Option<Box<dyn SystemSoftware + Send>>,
    #[cfg(feature = "sysrom")]
    pub sys_frames: u64,
    #[cfg(feature = "sysrom")]
    pub sys_start_field: u64,
}

impl Machine {
    pub fn new() -> Self {
        Self {
            bus: CdiBus::new(),
            cpu: CpuCore::new(),
            instructions: 0,
            cycle_debt: 0,
            os9_trace: Os9Trace::from_env(),
            #[cfg(feature = "sysrom")]
            sysrom: None,
            #[cfg(feature = "sysrom")]
            sys_frames: 0,
            #[cfg(feature = "sysrom")]
            sys_start_field: 0,
        }
    }

    /// Reads and checks a system ROM file or zip; the name is the zip entry used, if any.
    pub fn read_bios<P: AsRef<Path>>(path: P) -> std::io::Result<(Option<String>, BiosImage)> {
        let data = std::fs::read(path)?;
        if bios::is_zip(&data) {
            let (entry, img) = bios::best_in_zip(&data).map_err(std::io::Error::other)?;
            Ok((Some(entry), img))
        } else {
            Ok((None, bios::inspect(data)))
        }
    }

    /// Loads a checked system ROM; refuses images whose check failed.
    pub fn load_bios<P: AsRef<Path>>(&mut self, path: P) -> std::io::Result<bios::Report> {
        let (entry, img) = Self::read_bios(path)?;
        let mut report = img.report.clone();
        if let Some(e) = entry {
            report.message = format!("{}: {}", e, report.message);
        }
        if report.status == bios::Status::Error {
            return Err(std::io::Error::new(std::io::ErrorKind::InvalidData, report.message));
        }
        self.load_bios_image(&img);
        Ok(report)
    }

    pub fn load_bios_image(&mut self, img: &BiosImage) {
        #[cfg(feature = "sysrom")]
        {
            self.sysrom = None;
        }
        self.bus.set_board(if img.report.board == Some(bios::Board::Mono4) { BoardKind::Mono4 } else { BoardKind::Mono1 });
        let rom = &mut self.bus.rom;
        let len = img.data.len().min(rom.len());
        rom[..len].copy_from_slice(&img.data[..len]);
        // Reset vectors (SSP at 0, PC at 4) are read from plane A RAM, as in CdiBus::load_rom.
        self.bus.mcd212.plane_a[0..8].copy_from_slice(&rom[0..8]);
    }

    /// Replaces the system ROM by the built-in stub image and system software (no ROM file needed) on the given board.
    #[cfg(feature = "sysrom")]
    pub fn load_sysrom(&mut self, board: BoardKind) -> Result<(), String> {
        let sw = Sysrom::new();
        self.bus.set_board(board);
        let image = sw.image();
        let len = image.len().min(self.bus.rom.len());
        self.bus.rom[..len].copy_from_slice(&image[..len]);
        self.bus.mcd212.plane_a[0..8].copy_from_slice(&image[0..8]);
        self.sysrom = Some(Box::new(sw));
        Ok(())
    }

    pub fn load_dvc_rom<P: AsRef<Path>>(&mut self, path: P) -> std::io::Result<()> {
        self.bus.load_dvc_rom(path)?;
        self.bus.dvc.impeg = self.bus.board == BoardKind::Mono4;
        Ok(())
    }

    /// Reads a DVC cartridge ROM (`.rom` or a zip holding `vmpega.rom`) and checks it; nothing is fitted.
    pub fn read_dvc<P: AsRef<Path>>(path: P) -> std::io::Result<(Option<String>, BiosImage)> {
        let data = std::fs::read(path)?;
        if bios::is_zip(&data) {
            let (entry, img) = bios::best_dvc_in_zip(&data).map_err(std::io::Error::other)?;
            Ok((Some(entry), img))
        } else {
            Ok((None, bios::inspect_dvc(data)))
        }
    }

    /// Fits a checked cartridge ROM.
    pub fn load_dvc_image(&mut self, img: &BiosImage) {
        self.bus.dvc.load_rom_bytes(&img.data);
        self.bus.dvc.impeg = self.bus.board == BoardKind::Mono4;
    }

    /// Fits the cartridge without its ROM file, with the ROM image that the `sysrom` crate generates for the board.
    #[cfg(feature = "sysrom")]
    pub fn fit_dvc_generated(&mut self) {
        let impeg = self.bus.board == BoardKind::Mono4;
        self.bus.dvc.load_rom_bytes(&sysrom::rom::build(impeg).expect("generated cartridge ROM"));
        self.bus.dvc.impeg = impeg;
    }

    /// Reads a cartridge ROM checked for a board: IMPEG on Mono-IV, VMPEG (or an unknown image) on Mono-I.
    pub fn read_dvc_for<P: AsRef<Path>>(path: P, board: BoardKind) -> std::io::Result<(Option<String>, BiosImage)> {
        match board {
            BoardKind::Mono1 => Self::read_dvc(path),
            BoardKind::Mono4 => Ok((None, bios::inspect_impeg(std::fs::read(path)?))),
        }
    }

    /// Checks and fits a cartridge ROM for the current board; refuses images whose check failed (an unknown image loads with a warning on Mono-I).
    pub fn load_dvc<P: AsRef<Path>>(&mut self, path: P) -> std::io::Result<bios::Report> {
        let (entry, img) = Self::read_dvc_for(path, self.bus.board)?;
        let mut report = img.report.clone();
        if let Some(e) = entry {
            report.message = format!("{}: {}", e, report.message);
        }
        if report.status == bios::Status::Error {
            return Err(std::io::Error::new(std::io::ErrorKind::InvalidData, report.message));
        }
        self.load_dvc_image(&img);
        Ok(report)
    }

    pub fn load_disc<P: AsRef<Path>>(&mut self, path: P) -> Result<(), Box<dyn std::error::Error>> {
        self.bus.load_cdrom(path)
    }

    pub fn set_video_mode(&mut self, mode: VideoMode) {
        self.bus.set_video_mode(mode);
    }

    pub fn reset(&mut self) {
        self.cpu.set_cpu_type(CpuType::SCC68070);
        self.cpu.reset(&mut self.bus);
        self.bus.emulate_wait_states = true;
        self.bus.counters.halted = false;
    }

    pub fn framebuffer(&self) -> &[u32] {
        &self.bus.mcd212.framebuffer[..]
    }

    /// Appends the frames mixed since the last call at `audio::OUT_RATE`; returns how many.
    pub fn drain_audio(&mut self, out: &mut Vec<(f32, f32)>) -> usize {
        self.bus.cdic.audio.drain(out)
    }

    // A player restarts and shows its own menu when a title ends. The built-in system software has none, so the screen would stay black until a reset by hand;
    // starting the disc again, as after a reset, lets the user go on. NVRAM and the clock keep their contents.
    #[cfg(feature = "sysrom")]
    fn restart_disc(&mut self) {
        eprintln!("The title ended at frame {}; starting the disc again", self.bus.current_frame);
        // the front ends go on from the pointer position they know
        let s = &self.bus.slave;
        let pointer = (s.device_mouse_x, s.device_mouse_y, s.input_mouse_btn);
        self.bus.reset_system();
        let s = &mut self.bus.slave;
        (s.device_mouse_x, s.device_mouse_y, s.input_mouse_btn) = pointer;
        self.sysrom = Some(Box::new(Sysrom::new()));
        // without the start-up wait of a power-on
        (self.sys_frames, self.sys_start_field) = (0, 0);
        self.reset();
    }

    pub fn run_frame(&mut self) {
        let bus = &mut self.bus;
        let cpu = &mut self.cpu;
        let mut trace = self.os9_trace.as_deref_mut();
        #[cfg(feature = "sysrom")]
        let mut sys = self.sysrom.as_deref_mut();
        #[cfg(feature = "sysrom")]
        let frame_idx = self.sys_frames;
        if let Some(t) = trace.as_deref_mut() {
            t.next_frame(bus);
        }
        bus.slave.video_mode = bus.mcd212.video_mode;
        let total_lines = bus.mcd212.video_mode.total_scanlines();
        let cyc_per_line = bus.mcd212.video_mode.cycles_per_scanline();
        #[cfg(feature = "sysrom")]
        let sys_base = frame_idx * total_lines as u64 * cyc_per_line as u64;
        #[cfg(feature = "sysrom")]
        if let Some(k) = sys.as_deref_mut() {
            if frame_idx == 0 && self.sys_start_field > 0 {
                k.set_start_after(((self.sys_start_field - 1) * total_lines as u64 + 270) * cyc_per_line as u64);
            }
        }
        for line in 0..total_lines {
            if let Some(t) = trace.as_deref_mut() {
                t.set_line(line);
            }
            bus.tick_scanline(line);

            #[cfg(feature = "sysrom")]
            let sys_active = if let Some(k) = sys.as_deref_mut() {
                let cycles = sys_base + line as u64 * cyc_per_line as u64;
                let mut h = SysHost { bus, cpu, cycles, field: frame_idx, line: line as u32 };
                k.on_scanline(&mut h);
                bus.consume_wait_cycles();
                cpu.set_irq(0);
                true
            } else {
                false
            };
            #[cfg(not(feature = "sysrom"))]
            let sys_active = false;
            if !sys_active {
                if bus.mcd212.vblank_irq {
                    bus.scc_timer.raise_int1();
                    bus.mcd212.vblank_irq = false;
                }
                cpu.set_irq(highest_ipl(bus));
            }

            let mut line_cycles = self.cycle_debt;
            while line_cycles < cyc_per_line as i32 {
                let remaining = (cyc_per_line as i32 - line_cycles).max(1);
                let budget = remaining.min(32);

                bus.current_pc = cpu.pc;
                bus.current_line_cycle = line_cycles.max(0) as u32;

                #[cfg(feature = "sysrom")]
                if sys.is_some() {
                    if let Some(t) = trace.as_deref_mut() {
                        if t.has_pending() {
                            t.check_return(cpu);
                        }
                    }
                }

                let batch = match trace.as_deref_mut() {
                    Some(t) if t.has_pending() => cpu.run_for_cycles_with_hook(bus, budget, |c, _, _| {
                        t.check_return(c);
                        m68k::CycleBatchControl::Continue
                    }),
                    _ => cpu.run_for_cycles(bus, budget),
                };
                self.instructions += batch.instructions as u64;
                let mut batch_cycles = batch.cycles + bus.consume_wait_cycles();

                match batch.exit {
                    m68k::CycleBatchExit::TrapInstruction { trap_num } => {
                        #[cfg(feature = "sysrom")]
                        let sys_handled = if let Some(k) = sys.as_deref_mut() {
                            if k.trap_is_title_call(cpu.pc, trap_num) {
                                if let Some(t) = trace.as_deref_mut() {
                                    t.on_trap(cpu, bus, trap_num);
                                }
                            }
                            let cycles = sys_base + line as u64 * cyc_per_line as u64 + line_cycles.max(0) as u64;
                            let mut h = SysHost { bus, cpu, cycles, field: frame_idx, line: line as u32 };
                            k.on_trap(&mut h, trap_num);
                            bus.consume_wait_cycles();
                            true
                        } else {
                            false
                        };
                        #[cfg(not(feature = "sysrom"))]
                        let sys_handled = false;
                        if !sys_handled {
                            if let Some(t) = trace.as_deref_mut() {
                                t.on_trap(cpu, bus, trap_num);
                            }
                            batch_cycles += cpu.take_trap_exception(bus, trap_num);
                        }
                    }
                    m68k::CycleBatchExit::AlineTrap { .. } => {
                        batch_cycles += cpu.take_aline_exception(bus);
                    }
                    m68k::CycleBatchExit::FlineTrap { .. } => {
                        batch_cycles += cpu.take_fline_exception(bus);
                    }
                    m68k::CycleBatchExit::IllegalInstruction { .. } => {
                        batch_cycles += cpu.take_illegal_exception(bus);
                    }
                    m68k::CycleBatchExit::Breakpoint { .. } => {
                        batch_cycles += cpu.take_bkpt_exception(bus);
                    }
                    m68k::CycleBatchExit::Stopped => {
                        let remaining_line = (cyc_per_line as i32 - line_cycles).max(0) as u32;
                        bus.tick_timer(remaining_line);
                        line_cycles = cyc_per_line as i32;
                        break;
                    }
                    _ => {}
                }

                line_cycles += batch_cycles;
                bus.tick_timer(batch_cycles as u32);
                if bus.board_reset_request() {
                    bus.player_reset();
                    cpu.reset(bus);
                    bus.counters.halted = false;
                }
                #[cfg(feature = "sysrom")]
                let irq = if sys.is_some() { 0 } else { highest_ipl(bus) };
                #[cfg(not(feature = "sysrom"))]
                let irq = highest_ipl(bus);
                cpu.set_irq(irq);
            }

            // The timer has counted every one of these cycles, so all of them carry over, into the next field too.
            self.cycle_debt = (line_cycles - cyc_per_line as i32).max(0);

            bus.render_scanline(line);
            // the built-in system software takes the display interrupt itself at the next scanline
            #[cfg(feature = "sysrom")]
            let sys_on = sys.is_some();
            #[cfg(not(feature = "sysrom"))]
            let sys_on = false;
            if !sys_on && bus.mcd212.vblank_irq {
                bus.scc_timer.raise_int1();
                bus.mcd212.vblank_irq = false;
            }

            bus.tick_board(cyc_per_line);
            bus.tick_audio(cyc_per_line);
        }
        bus.counters.end_frame();
        // A double fault parks the CPU for good; say so once instead of idling silently.
        if cpu.is_halted() && !bus.counters.halted {
            bus.counters.halted = true;
            eprintln!("CPU halted (double fault) at frame {} pc {:06X}", bus.current_frame, cpu.pc);
        }
        if bus.taps.pc && bus.counters.frames % 10 == 0 {
            eprintln!("PC F{} {:06X}", bus.current_frame, cpu.pc);
        }
        #[cfg(feature = "sysrom")]
        {
            self.sys_frames = frame_idx + 1;
            if self.sysrom.as_ref().is_some_and(|k| k.title_ended()) {
                self.restart_disc();
            }
        }
    }
}

impl Machine {
    // BIOS, disc and DVC ROM the state belongs to; a state is only loaded into a machine with the same three.
    pub fn state_identity(&self) -> Identity {
        let disc = self.bus.cdrom.as_ref().map_or(0, |cd| {
            let mut t = Vec::new();
            ((cd.total_sectors, cd.disc_type), cd.tracks.len() as u32).save(&mut t);
            for tr in &cd.tracks {
                (tr.number, tr.control).save(&mut t);
                (tr.start_lba, tr.length_sectors).save(&mut t);
            }
            savestate::checksum(&t)
        });
        Identity {
            bios: savestate::checksum(&self.bus.rom[..]),
            disc,
            dvc: self.bus.dvc.rom.as_ref().map_or(0, |r| savestate::checksum(&r[..])),
        }
    }

    // Checksum of the ROM area as the built-in system software fills it (stub image, zero after it).
    #[cfg(feature = "sysrom")]
    fn builtin_rom_checksum(&self) -> u64 {
        let sw = Sysrom::new();
        let mut rom = vec![0u8; self.bus.rom.len()];
        let len = sw.image().len().min(rom.len());
        rom[..len].copy_from_slice(&sw.image()[..len]);
        savestate::checksum(&rom)
    }

    // Replaces `out` with header, machine payload and the frontend's own bytes (opaque here).
    pub fn save_state(&self, frontend: &[u8], out: &mut Vec<u8>) {
        out.clear();
        out.resize(savestate::HEADER_LEN, 0);
        self.save(out);
        let payload_len = out.len() - savestate::HEADER_LEN;
        out.extend_from_slice(frontend);
        let sum = savestate::checksum(&out[savestate::HEADER_LEN..]);
        savestate::write_header(out, payload_len, frontend.len(), sum, self.state_identity());
    }

    // Loads a state from `save_state` (trailing padding allowed); on any error the machine is left unchanged.
    pub fn load_state<'a>(&mut self, data: &'a [u8]) -> Result<&'a [u8], StateError> {
        let h = savestate::read_header(data)?;
        let body = &data[savestate::HEADER_LEN..savestate::HEADER_LEN + h.payload_len + h.frontend_len];
        if savestate::checksum(body) != h.checksum {
            return Err(StateError::Checksum);
        }
        let id = self.state_identity();
        if h.id.bios != id.bios {
            // a built-in state carries the checksum of the stub image, so either side of a system switch can name it
            #[cfg(feature = "sysrom")]
            {
                if self.sysrom.is_some() {
                    return Err(StateError::SavedWithRom);
                }
                if h.id.bios == self.builtin_rom_checksum() {
                    return Err(StateError::SavedWithBuiltin);
                }
            }
            return Err(StateError::BiosMismatch);
        }
        if h.id.disc != id.disc {
            return Err(StateError::DiscMismatch);
        }
        if h.id.dvc != id.dvc {
            return Err(StateError::DvcMismatch);
        }
        let (payload, frontend) = body.split_at(h.payload_len);
        let mut backup = Vec::new();
        self.save(&mut backup);
        let mut r = Reader::new(payload);
        let res = self.load(&mut r).and_then(|_| match r.remaining() {
            0 => Ok(()),
            n => Err(StateError::Trailing(n)),
        });
        // The Mono-IV chips must be present exactly when the board is Mono-IV.
        let res = res.and_then(|_| match self.bus.mono4.is_some() == (self.bus.board == BoardKind::Mono4) {
            true => Ok(()),
            false => Err(StateError::Invalid("mono4")),
        });
        if let Err(e) = res {
            let _ = self.load(&mut Reader::new(&backup));
            return Err(e);
        }
        self.bus.counters.halted = false;
        Ok(frontend)
    }
}

// The built-in system software's state rides along as one blob (absent with a system ROM); a state loads only into a machine running the same kind.
impl State for Machine {
    fn save(&self, w: &mut Vec<u8>) {
        self.cpu.save(w);
        self.bus.save(w);
        self.instructions.save(w);
        self.cycle_debt.save(w);
        #[cfg(feature = "sysrom")]
        {
            self.sysrom.as_ref().map(|k| k.save_state()).save(w);
            self.sys_frames.save(w);
            self.sys_start_field.save(w);
        }
        #[cfg(not(feature = "sysrom"))]
        {
            None::<Vec<u8>>.save(w);
            0u64.save(w);
            0u64.save(w);
        }
    }
    fn load(&mut self, r: &mut Reader) -> Result<(), StateError> {
        self.cpu.load(r)?;
        self.bus.load(r)?;
        self.instructions.load(r)?;
        self.cycle_debt.load(r)?;
        let mut blob: Option<Vec<u8>> = None;
        blob.load(r)?;
        let (mut frames, mut start) = (0u64, 0u64);
        frames.load(r)?;
        start.load(r)?;
        #[cfg(feature = "sysrom")]
        {
            match (blob, self.sysrom.as_mut()) {
                (Some(b), Some(k)) => k.load_state(&b).map_err(StateError::Sysrom)?,
                (None, None) => {}
                _ => return Err(StateError::Invalid("sysrom")),
            }
            self.sys_frames = frames;
            self.sys_start_field = start;
            Ok(())
        }
        #[cfg(not(feature = "sysrom"))]
        {
            let _ = (frames, start);
            if blob.is_some() { Err(StateError::Invalid("sysrom")) } else { Ok(()) }
        }
    }
}

impl Default for Machine {
    fn default() -> Self {
        Self::new()
    }
}

pub fn highest_ipl(bus: &mut CdiBus) -> u8 {
    let int1_lvl = bus.scc_timer.int1_level();
    let timer_lvl = if bus.scc_timer.timer_irq { bus.scc_timer.picr1 & 7 } else { 0 };
    int1_lvl.max(timer_lvl).max(bus.board_ipl())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[cfg(feature = "sysrom")]
    fn a_disc_restart_clears_memory_and_keeps_nvram_and_pointer() {
        let mut m = Machine::new();
        m.bus.nvram.persist = false;
        m.load_sysrom(BoardKind::Mono1).unwrap();
        m.bus.slave.update_mouse(100, 50, 0);
        m.bus.nvram.write(0x10, 0x5A);
        m.bus.mcd212.plane_a[0x1000] = 1;
        (m.sys_frames, m.sys_start_field) = (900, 515);
        m.restart_disc();
        assert_eq!((m.bus.slave.device_mouse_x, m.bus.slave.device_mouse_y), (100, 50));
        assert_eq!((m.bus.nvram.read(0x10), m.bus.mcd212.plane_a[0x1000]), (0x5A, 0));
        assert_eq!((m.sys_frames, m.sys_start_field), (0, 0));
    }

    // Long instructions run far past the end of a line; the timer must still count exactly the cycles of the fields shown.
    #[test]
    fn timer_keeps_pace_with_the_display_under_long_instructions() {
        use m68k::AddressBus;
        let mut m = Machine::new();
        // movem.l (a7),d0-d7/a0-a6 ; bra.s to itself
        for (i, w) in [0x4CD7u16, 0x7FFF, 0x60FA].into_iter().enumerate() {
            m.bus.write_word(0x1000 + 2 * i as u32, w);
        }
        m.cpu.pc = 0x1000;
        m.cpu.dar[15] = 0x2000;
        let mode = m.bus.mcd212.video_mode;
        let field = mode.total_scanlines() as i64 * mode.cycles_per_scanline() as i64;
        let start = m.bus.scc_timer.timer0;
        for _ in 0..10 {
            m.run_frame();
        }
        assert!(m.instructions > 10_000 && m.cpu.pc < 0x1006);
        let counted = m.bus.scc_timer.timer0.wrapping_sub(start) as i64 * 96 + m.bus.scc_timer.cycle_accum as i64;
        assert_eq!(counted, 10 * field + m.cycle_debt as i64);
    }

    #[test]
    fn cartridge_check_depends_on_the_board() {
        let dir = std::env::temp_dir().join(format!("opencdi-dvc-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let p = dir.join("cart.rom");
        let mut data = vec![0u8; bios::DVC_ROM_SIZE];
        data[..2].copy_from_slice(&[0x4A, 0xFC]);
        data[100] = 1;
        std::fs::write(&p, &data).unwrap();
        let (_, mono1) = Machine::read_dvc_for(&p, BoardKind::Mono1).unwrap();
        let (_, mono4) = Machine::read_dvc_for(&p, BoardKind::Mono4).unwrap();
        assert!(!mono1.report.message.contains("IMPEG"));
        assert_eq!(mono4.report.status, bios::Status::Error);
        assert!(mono4.report.message.contains("differs from the known dump"));
        let short = bios::inspect_impeg(vec![1, 2, 3]);
        assert!(short.report.status == bios::Status::Error && short.report.message.contains("only the known IMPEG dump"));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
