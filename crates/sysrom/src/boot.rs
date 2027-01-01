// Boot without a shell: NVRAM, display, disc label, application start.
use crate::host::*;
use crate::io::{self, Dev};
use crate::kernel::*;
use crate::ucm;
use std::collections::VecDeque;

impl Kernel {
    pub fn log(&self, msg: &str) {
        if self.debug {
            eprintln!("sysrom: {msg}");
        }
    }

    pub fn dump_procs(&self) -> String {
        let mut o = format!("cur {:?} busy {:?} stolen {:?} video_due {:?} alarm_runs {}\n", self.cur, self.busy, self.stolen, self.video_due, self.alarm_runs);
        for p in self.procs.iter().flatten() {
            o += &format!("pid {} {} state {:?} mask {} pending {:?} frames {} pc {:06X} sp {:06X} icpt {:?}\n", p.pid, p.name, p.state, p.mask, p.pending, p.frames.len(), p.regs.pc, p.regs.a[7], p.icpt);
        }
        o
    }

    pub fn boot(&mut self, h: &mut dyn Host) {
        // the board's extents before the cartridge scan (its area list goes into them), then those of the board with the cartridge
        let (perm, hole) = crate::layout::system_extents(h.mono4(), false);
        let plain: Vec<(u32, u32)> = perm.iter().chain(hole.iter()).copied().collect();
        for &(lo, hi) in &plain {
            self.mem.reserve(lo, hi);
        }
        let cart = self.scan_cartridge(h) > 0;
        self.clock = (crate::clock::read_rtc(h), crate::kernel::TIME_BEHIND_TICKS);
        if cart {
            let with = crate::layout::system_extents(h.mono4(), true).0;
            for &e in plain.iter().filter(|e| !with.contains(e)) {
                self.mem.unreserve(e.0);
            }
            for &(lo, hi) in with.iter().filter(|e| !plain.contains(e)) {
                self.mem.reserve(lo, hi);
            }
        }
        io::nvram_boot(h, cart);
        ucm::init_display(h);
        let (dir, bytes, _) = crate::layout::module_dir(h.mono4(), cart);
        if self.mem.claim(dir) {
            self.dirblock = (dir, bytes);
        }
        {
            let g = crate::layout::GLOBALS;
            for i in 0..0x20 {
                h.write_u32(g + i * 4, 0);
            }
            h.write_u32(0, g);
            self.globals = g;
            self.boot_tick = Self::tick_start(h, cart);
        }
        if cart {
            self.build_path_table(h);
        }
        // On the 490 the shell has made and deleted three events before the title starts
        self.events_made = if h.mono4() { 4 } else { 1 };
        self.events.push(Event { id: 0x0001_0000, name: "line_event".into(), value: 0, links: 1, wait_inc: 0, sig_inc: 0 });
        self.sync_dir(h);
        self.sync_globals(h);
        self.schedule(h);
    }

    // Mirrors the values F$SetSys reads into the global area (offsets 0x3C, 0x40, 0x7C).
    pub fn sync_globals(&mut self, h: &mut dyn Host) {
        if self.globals != 0 {
            let (b, sz) = self.dirblock;
            h.write_u32(self.globals + 0x3C, b);
            h.write_u32(self.globals + 0x40, b + sz);
            h.write_u32(self.globals + 0x7C, 0x10);
        }
    }

    // Lines added to the start field (environment override for test runs).
    fn start_lines() -> u64 {
        static LINES: std::sync::OnceLock<u64> = std::sync::OnceLock::new();
        *LINES.get_or_init(|| std::env::var("CDI_SYSROM_START_LINES").ok().and_then(|v| v.parse().ok()).unwrap_or(0))
    }

    // True once the disc's application has exited and no program it started still runs; false when none could be started, as a restart would fail the same way.
    pub fn title_ended(&self) -> bool {
        let dead = |p: &Option<Proc>| p.as_ref().is_none_or(|p| matches!(p.state, State::Dead(_)));
        // the cartridge's start-up programs come and go in the same place before the application starts
        self.started && self.procs.get(BOOT_PID as usize).is_some_and(|p| p.is_some() && dead(p)) && self.procs.iter().enumerate().all(|(i, p)| i == crate::sysstate::SYS_PID || dead(p))
    }

    // Starts the disc application once a CD-i disc is present.
    pub fn try_start(&mut self, h: &mut dyn Host) {
        // the first scanline comes before the CPU has run the boot trap, which finds the cartridge and lays out memory
        if self.globals == 0 || !h.present() || h.cycles() < self.start_after_cycles + Self::start_lines() * h.cycles_per_line() as u64 || self.cart_busy(h) {
            return;
        }
        self.started = true;
        if !io::mount_disc(&mut self.io, h) {
            self.log("no CD-i label on the disc");
            return;
        }
        // The file manager's block for the disc grows with its path table.
        let size = crate::mem::round(crate::layout::DISC_BLOCK + self.io.vol.as_ref().unwrap().path_table);
        let (end, base) = (crate::layout::disc_block_end(h.mono4(), self.cart.is_some()), crate::layout::DISC_BLOCK + 0x10);
        if size > base {
            self.mem.reserve(end - size, end - base);
        }
        let app = self.io.vol.as_ref().unwrap().application.clone();
        self.io.last_dir = Some(app.trim_matches('/').rsplit_once('/').map_or("", |d| d.0).to_string());
        self.io.dir_sector = self.io.vol.clone().map_or(0, |v| v.record_sector(h, &app));
        let Some(data) = self.io.read_whole_file(h, &app) else {
            self.log(&format!("application file {app} not found"));
            return;
        };
        // On the 490 the blocks of the load are still held when the module directory grows, 0x7E0 bytes below the launcher's own.
        let held = if h.mono4() && self.cart.is_none() { self.mem.alloc_user(0, 0x7E0) } else { None };
        // On the 490, for a module at 0x27B840, the extent the launcher frees is already free at the load.
        if let (true, (_, Some((lo, _)))) = (h.mono4(), crate::layout::system_extents(true, self.cart.is_some())) {
            self.mem.unreserve(lo);
        }
        // The launcher loads the application with colour 0x81.
        let ent = match self.load_modules(h, &data, 0x81) {
            Ok(e) => e,
            Err(e) => {
                self.log(&format!("application module refused: error {e:02X}"));
                return;
            }
        };
        // The application's module has two links, the load and the process, and stays when the program chains to another.
        self.dir.entries[ent].links += 1;
        for (a, n) in held {
            self.mem.free(a, n);
        }
        if let (false, (_, Some((lo, _)))) = (h.mono4(), crate::layout::system_extents(false, self.cart.is_some())) {
            self.mem.unreserve(lo);
        }
        // On the 490 the launcher forks the application there, with its process descriptor from general memory; with a cartridge it goes in a hole of the system part.
        if h.mono4() && self.cart.is_none() {
            self.mem.alloc_user(0, 0x800);
        }
        let name = self.dir.entries[ent].hdr.name.clone();
        // Name and its zero byte padded to even length, a CR one byte on, 12 zero bytes.
        let field = (name.len() + 2) & !1;
        let mut params = vec![0u8; 22 + field];
        params[..4].copy_from_slice(&0x0D00_FC01u32.to_be_bytes());
        params[4..8].copy_from_slice(&8u32.to_be_bytes());
        params[8..8 + name.len()].copy_from_slice(name.as_bytes());
        params[9 + field] = 0x0D;
        let pid = BOOT_PID as usize;
        let Ok((regs, block)) = self.make_regs(h, BOOT_PID, ent, &params, 0, 3, 128) else {
            self.log("no memory for the application");
            return;
        };
        let term = self.io.open_path(Dev::Term);
        self.io.dup(term);
        self.io.dup(term);
        let p = Proc {
            pid: BOOT_PID,
            parent: 1,
            state: State::Ready,
            regs,
            name,
            block,
            module: Some(self.dir.entries[ent].addr),
            paths: vec![Some(term), Some(term), Some(term)],
            icpt: None,
            mask: 0,
            pending: VecDeque::new(),
            frames: Vec::new(),
            prio: 128,
            nest: Vec::new(),
            late: 0,
            drive: None,
            sig_room: 1,
            traps: [None; 16],
            sysnum: false,
            lib: None,
            dirs: Default::default(),
        };
        if self.procs.len() <= pid {
            self.procs.resize_with(pid + 1, || None);
        }
        self.procs[pid] = Some(p);
        if self.cur.is_none() {
            self.schedule(h);
        }
    }
}
