// Devices whose file manager and driver are guest modules (the video cartridge's /mv and /ma): attach, path descriptors, file manager and driver entries in system state, interrupt routines (OS-9 Technical Manual, I/O system).
use crate::err::*;
use crate::host::*;
use crate::io::Dev;
use crate::kernel::*;
use crate::sysstate::{Nest, Then, SYS_PID};

// File manager entry numbers (OS-9 Technical Manual figure 3-3); INIT stands for the driver's Init entry before an Open.
pub const FM_OPEN: u8 = 1;
pub const FM_SEEK: u8 = 5;
pub const FM_READ: u8 = 6;
pub const FM_WRITE: u8 = 7;
pub const FM_READLN: u8 = 8;
pub const FM_WRITELN: u8 = 9;
pub const FM_GETSTAT: u8 = 10;
pub const FM_SETSTAT: u8 = 11;
pub const FM_CLOSE: u8 = 12;
pub const DRV_INIT: u8 = 0x10;
pub const DRV_TERM: u8 = 0x15;
// Path descriptor fields (OS-9 Technical Manual figure 3-2).
const PD_PD: u32 = 0x00;
const PD_MOD: u32 = 0x02;
const PD_CNT: u32 = 0x03;
const PD_DEV: u32 = 0x04;
const PD_CPR: u32 = 0x08;
const PD_RGS: u32 = 0x0A;
const PD_PATHS: u32 = 0x16;
const PD_COUNT: u32 = 0x1A;
const V_PATHS: u32 = 0x0A;
pub const GLOBAL_PATHS: u32 = 0x48;
const P_PATH: u32 = 0x168;
const P_PATH_SLOTS: usize = 32;
const PATH_TABLE_SLOTS: u32 = 0x40;
const PATH_TABLE_BYTES: u32 = 4 * PATH_TABLE_SLOTS;
const PD_LPROC: u32 = 0x1C;
const PD_OPT: u32 = 0x80;
// One block per path: descriptor (0x100), the caller's register image (d0-d7, a0-a7), then free.
const IMAGE_BYTES: u32 = 0x80;
// Device descriptor fields (OS-9 Technical Manual figure 3-1).
const M_PORT: u32 = 0x30;
const M_FMGR: u32 = 0x38;
const M_PDEV: u32 = 0x3A;
const M_OPT: u32 = 0x46;
const M_DTYP: u32 = 0x48;
// Device table entries are 0x12 bytes: driver, static storage, descriptor, file manager, user count.
const DT_DRIV: u32 = 0;
const DT_STAT: u32 = 4;
const DT_DESC: u32 = 8;
const DT_FMGR: u32 = 12;
const DT_USRS: u32 = 16;
const IRQ_STACK: u32 = 0x800;
// lines of the search for the shared module that an open always holds
const FIRST_SEARCH: u32 = 59;
const CLOSE_TERM_LINES: u64 = 69;
// The part of a call's time that passes before the cartridge's driver starts.
const GUEST_ENTRY_LINES: u64 = 2;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct GDev {
    pub desc: u32,
    pub fm: u32,
    pub drv: u32,
    pub stat: (u32, u32),
    pub entry: u32,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct GPath {
    pub dev: usize,
    pub block: (u32, u32),
    // the caller's register image, in the system's own memory
    pub image: (u32, u32),
    pub io: usize,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Irq {
    pub vector: u8,
    pub prio: u8,
    pub entry: u32,
    pub stat: u32,
    pub port: u32,
}

fn module_at(k: &Kernel, h: &mut dyn Host, base: u32, off_field: u32) -> Option<usize> {
    let off = h.read_u16(base + off_field) as u32;
    let name = cstr(h, base + off, 32);
    k.dir.find(&name)
}

impl Kernel {
    // The descriptor module behind a path name when its file manager is a guest module of the cartridge.
    pub fn guest_desc(&self, h: &mut dyn Host, name: &str) -> Option<usize> {
        self.cart.as_ref()?;
        let key = name.strip_prefix('/')?.split(['/', '@']).next()?;
        let i = self.dir.find(key)?;
        let e = &self.dir.entries[i];
        // OS-9 Technical Manual: module type Devic is 0x0F
        if e.hdr.type_lang >> 8 != 0x0F || !(crate::cart::ROM..crate::cart::ROM_END).contains(&e.addr) {
            return None;
        }
        let a = e.addr;
        module_at(self, h, a, M_FMGR)?;
        module_at(self, h, a, M_PDEV)?;
        Some(i)
    }

    fn dev_entry(&mut self, h: &mut dyn Host, key: &str) -> u32 {
        if self.io.dev_table == 0 {
            if let Some((a, _)) = self.mem.alloc_sys(0x81, 0x100) {
                for i in 0..0x100 {
                    h.write_u8(a + i, 0);
                }
                self.io.dev_table = a;
            }
        }
        let i = match self.io.dev_names.iter().position(|d| d == key) {
            Some(i) => i,
            None => {
                self.io.dev_names.push(key.to_string());
                self.io.dev_names.len() - 1
            }
        };
        self.io.dev_table + i as u32 * 0x12
    }

    // The system path table at globals + 0x48 is word 0x0040, word 0x0100, then one long per system path number pointing to its path descriptor; MoviMan finds the /mv path through it.
    pub fn build_path_table(&mut self, h: &mut dyn Host) {
        let Some((a, n)) = self.mem.alloc(0, PATH_TABLE_BYTES) else { return };
        for k in 0..n {
            h.write_u8(a + k, 0);
        }
        h.write_u16(a, PATH_TABLE_SLOTS as u16);
        h.write_u16(a + 2, 0x0100);
        h.write_u32(self.globals + GLOBAL_PATHS, a);
    }

    fn path_table_set(&mut self, h: &mut dyn Host, num: u16, pd: u32) {
        let t = h.read_u32(self.globals + GLOBAL_PATHS);
        if t != 0 && num > 0 && (num as u32) < PATH_TABLE_SLOTS {
            h.write_u32(t + 4 * num as u32, pd);
        }
    }

    // F$FindPD (OS-9 Technical Manual): d0.w path number, a0 table, a1 the descriptor; MoviMan asks for a system path in the table at globals + 0x48.
    pub fn f_findpd(&mut self, h: &mut dyn Host, r: &mut Regs) -> Out {
        let n = r.d[0] & 0xFFFF;
        let count = h.read_u16(r.a[0]) as u32;
        let pd = if n > 0 && n < count { h.read_u32(r.a[0].wrapping_add(4 * n)) } else { 0 };
        if pd == 0 {
            // An empty slot is a bad path number.
            return Out::Err(crate::err::E_BPNUM);
        }
        r.a[1] = pd;
        Out::Done
    }

    // Static storage for a device being attached; true when it is new and the driver's Init has to run.
    fn gio_storage(&mut self, h: &mut dyn Host, desc: u32, drv: u32, size: u32) -> Option<((u32, u32), bool)> {
        let port = h.read_u32(desc + M_PORT);
        // OS-9 Technical Manual (I$Attach): devices with one driver and one port address share the static storage, and Init runs once
        if let Some(d) = self.cart.as_ref()?.gdevs.iter().find(|d| d.drv == drv && d.stat.0 != 0 && h.read_u32(d.desc + M_PORT) == port) {
            return Some((d.stat, false));
        }
        let stat = self.mem.alloc_user(0, size)?;
        for o in 0..stat.1 {
            h.write_u8(stat.0 + o, 0);
        }
        // OS-9 Technical Manual: the port address of the descriptor is the first static variable (V_PORT)
        h.write_u32(stat.0, port);
        Some((stat, true))
    }

    // I$Open of a guest device: attach (driver Init on first use), a path descriptor with the descriptor's options, then the file manager's Open.
    pub fn gio_open(&mut self, h: &mut dyn Host, ci: usize, r: &mut Regs, di: usize) -> Out {
        let desc = self.dir.entries[di].addr;
        let key = self.dir.entries[di].hdr.name.clone();
        // The path descriptor is taken before the driver's static storage, both from general memory
        let Some(block) = self.mem.alloc_user(0, crate::io::PD_BYTES) else { return Out::Err(E_MEMFUL) };
        let Some(image) = self.mem.alloc(0x80, IMAGE_BYTES).or_else(|| self.mem.alloc(0, IMAGE_BYTES)) else {
            self.mem.free(block.0, block.1);
            return Out::Err(E_MEMFUL);
        };
        let known = self.cart.as_ref().unwrap().gdevs.iter().position(|d| d.desc == desc);
        let (g, fresh) = match known {
            Some(g) if self.cart.as_ref().unwrap().gdevs[g].stat.0 != 0 => (g, false),
            Some(g) => {
                // OS-9 Technical Manual (I$Attach): a detached device gets new static storage and its driver's Init again
                let dri = self.dir.entries.iter().position(|e| e.addr == self.cart.as_ref().unwrap().gdevs[g].drv);
                let size = crate::mem::round(dri.map_or(0x10, |i| self.dir.entries[i].hdr.mem.max(0x10)));
                let drv = self.cart.as_ref().unwrap().gdevs[g].drv;
                let Some((stat, fresh)) = self.gio_storage(h, desc, drv, size) else {
                    self.mem.free(block.0, block.1);
                    self.mem.free(image.0, image.1);
                    return Out::Err(E_MEMFUL);
                };
                let c = self.cart.as_mut().unwrap();
                c.gdevs[g].stat = stat;
                h.write_u32(c.gdevs[g].entry + DT_STAT, stat.0);
                (g, fresh)
            }
            None => {
                let (Some(fi), Some(dri)) = (module_at(self, h, desc, M_FMGR), module_at(self, h, desc, M_PDEV)) else {
                    self.mem.free(block.0, block.1);
                    self.mem.free(image.0, image.1);
                    return Out::Err(E_MNF);
                };
                let size = crate::mem::round(self.dir.entries[dri].hdr.mem.max(0x10));
                let drv = self.dir.entries[dri].addr;
                let Some((stat, fresh)) = self.gio_storage(h, desc, drv, size) else {
                    self.mem.free(block.0, block.1);
                    self.mem.free(image.0, image.1);
                    return Out::Err(E_MEMFUL);
                };
                self.dir.entries[fi].links += 1;
                self.dir.entries[dri].links += 1;
                self.dir.entries[di].links += 1;
                let (fm, drv) = (self.dir.entries[fi].addr, self.dir.entries[dri].addr);
                let entry = self.dev_entry(h, &key);
                h.write_u32(entry + DT_DRIV, drv);
                h.write_u32(entry + DT_STAT, stat.0);
                h.write_u32(entry + DT_DESC, desc);
                h.write_u32(entry + DT_FMGR, fm);
                h.write_u16(entry + DT_USRS, 0);
                let c = self.cart.as_mut().unwrap();
                c.gdevs.push(GDev { desc, fm, drv, stat, entry });
                (c.gdevs.len() - 1, fresh)
            }
        };
        let entry = self.cart.as_ref().unwrap().gdevs[g].entry;
        let u = h.read_u16(entry + DT_USRS);
        h.write_u16(entry + DT_USRS, u + 1);
        for o in 0..block.1 {
            h.write_u8(block.0 + o, 0);
        }
        let pi = self.io.open_path(Dev::Guest(0));
        let gp = {
            let c = self.cart.as_mut().unwrap();
            let slot = c.gpaths.iter().position(|p| p.is_none()).unwrap_or_else(|| {
                c.gpaths.push(None);
                c.gpaths.len() - 1
            });
            c.gpaths[slot] = Some(GPath { dev: g, block, image, io: pi });
            slot
        };
        self.io.paths[pi].as_mut().unwrap().dev = Dev::Guest(gp);
        let pd = block.0;
        // PD_PD is the system path number, as F$GPrDsc's path table gives it.
        h.write_u16(pd + PD_PD, Self::sys_no(pi));
        // OS-9 Technical Manual: IOMan links each open path into the device's V_Paths list at static + 0x0A through PD_Paths at 0x16.
        let st = self.cart.as_ref().unwrap().gdevs[g].stat.0;
        let head = h.read_u32(st + V_PATHS);
        h.write_u32(pd + PD_PATHS, head);
        h.write_u32(st + V_PATHS, pd);
        self.path_table_set(h, Self::sys_no(pi), pd);
        self.log(&format!("guest open {key} pd {pd:06X} static {st:06X} entry {entry:06X}"));
        h.write_u8(pd + PD_MOD, r.d[0] as u8);
        h.write_u8(pd + PD_CNT, 1);
        h.write_u32(pd + PD_DEV, entry);
        h.write_u16(pd + PD_COUNT, 1);
        let n = h.read_u16(desc + M_OPT).min(128) as u32;
        for o in 0..n {
            let v = h.read_u8(desc + M_DTYP + o);
            h.write_u8(pd + PD_OPT + o, v);
        }
        if fresh {
            return self.gio_enter(h, ci, gp, DRV_INIT, *r);
        }
        self.gio_enter(h, ci, gp, FM_OPEN, *r)
    }

    // Runs one file manager entry (or the driver's Init) for a guest path in system state; the caller waits in it.
    pub fn gio_enter(&mut self, h: &mut dyn Host, ci: usize, gp: usize, op: u8, r: Regs) -> Out {
        let c = self.cart.as_ref().unwrap();
        let p = c.gpaths[gp].clone().unwrap();
        let d = c.gdevs[p.dev].clone();
        let (pd, image) = (p.block.0, p.image.0);
        for i in 0..8 {
            h.write_u32(image + i * 4, r.d[i as usize]);
            h.write_u32(image + 0x20 + i * 4, r.a[i as usize]);
        }
        if op == FM_CLOSE {
            // OS-9 Technical Manual (I$Close): the path's user count is lowered before the file manager is called
            h.write_u16(pd + PD_COUNT, 0);
        }
        h.write_u16(pd + PD_CPR, ci as u16);
        h.write_u32(pd + PD_RGS, image);
        h.write_u16(pd + PD_LPROC, ci as u16);
        let desc_p = self.proc_desc(h, ci);
        // F$GPrDsc path table: one word per user path at 0x168, 1 for 0 to 2, then the system number; a /ma request may name the /mv user path and the file manager maps it through this table.
        let paths = self.procs[ci].as_ref().map(|p| p.paths.clone()).unwrap_or_default();
        for k in 0..P_PATH_SLOTS {
            let v = match paths.get(k) {
                Some(Some(pi)) => Self::sys_no(*pi),
                _ => 0,
            };
            h.write_u16(desc_p + P_PATH + 2 * k as u32, v);
        }
        let Some(stack) = self.nest_stack() else { return Out::Err(E_MEMFUL) };
        let mut n = r;
        n.a[4] = desc_p;
        n.a[5] = image;
        n.a[6] = self.globals;
        if op == DRV_INIT {
            n.a[1] = d.desc;
            n.a[2] = d.stat.0;
            let table = d.drv + h.read_u32(d.drv + 0x30);
            n.pc = d.drv + h.read_u16(table) as u32;
        } else {
            n.a[1] = pd;
            let table = d.fm + h.read_u32(d.fm + 0x30);
            n.pc = table + h.read_u16(table + op as u32 * 2) as u32;
        }
        let sp = stack.0 + stack.1 - 4;
        h.write_u32(sp, self.stubs.0);
        n.a[7] = sp;
        self.enter(h, ci, n, r, Then::Gio(op, gp as u16), None, Some(stack));
        if self.cost && matches!(op, FM_GETSTAT | FM_SETSTAT) {
            // The driver's first call comes 4.7 lines after the title's; it sets the film chip's timer then
            let p = self.procs[ci].as_mut().unwrap();
            p.state = State::Delay(h.cycles() + GUEST_ENTRY_LINES * h.cycles_per_line() as u64);
            self.busy = Some(ci);
            self.schedule(h);
        }
        Out::Switched
    }

    // Runs a detached device's Terminate entry; the caller gets `u` back when it returns.
    fn gio_term(&mut self, h: &mut dyn Host, ci: usize, g: usize, u: Regs) -> bool {
        let d = self.cart.as_ref().unwrap().gdevs[g].clone();
        if d.stat.0 == 0 {
            return false;
        }
        // the storage goes with the last device that shares it
        let c = self.cart.as_mut().unwrap();
        if c.gdevs.iter().enumerate().any(|(i, o)| i != g && o.stat.0 == d.stat.0) {
            c.gdevs[g].stat = (0, 0);
            return false;
        }
        let Some(stack) = self.nest_stack() else { return false };
        let mut n = u;
        n.a[1] = d.desc;
        n.a[2] = d.stat.0;
        n.a[4] = self.proc_desc(h, ci);
        n.a[6] = self.globals;
        let table = d.drv + h.read_u32(d.drv + 0x30);
        n.pc = d.drv + h.read_u16(table + 10) as u32;
        let sp = stack.0 + stack.1 - 4;
        h.write_u32(sp, self.stubs.0);
        n.a[7] = sp;
        self.enter(h, ci, n, u, Then::Gio(DRV_TERM, g as u16), None, Some(stack));
        true
    }

    // A guest entry returned: the caller gets the register image back, or the error; an Init goes on to the Open.
    pub fn gio_return(&mut self, h: &mut dyn Host, ci: usize, op: u8, gp: usize, cur: &Regs, nest: &Nest) {
        let failed = cur.ccr & 1 != 0;
        // Calls into the cartridge's driver do not add up what the next call gives back, only the part of a line stays
        let line = h.cycles_per_line() as i64;
        self.procs[ci].as_mut().unwrap().late %= line;
        if op == DRV_TERM {
            let c = self.cart.as_mut().unwrap();
            let st = std::mem::take(&mut c.gdevs[gp].stat);
            if st.0 != 0 {
                self.mem.free(st.0, st.1);
            }
            let u = nest.saved;
            let u = self.cio_result(h, ci, u);
            self.procs[ci].as_mut().unwrap().regs = u;
            // The close that stops the cartridge's driver takes 120 to 135 lines, 61 of them the cartridge's own; the time of an exit holds its closes already (EXIT_CART_LINES)
            if self.cost && Kernel::exit_closed(u.d[2]) == 0 {
                return self.finish_late(h, ci, CLOSE_TERM_LINES);
            }
            load_regs(h, &u);
            self.try_deliver(h, ci);
            return;
        }
        if op == DRV_INIT && !failed {
            if let Out::Switched = self.gio_enter(h, ci, gp, FM_OPEN, nest.saved) {
                return;
            }
        }
        let mut u = nest.saved;
        let (block, image) = self.cart.as_ref().and_then(|c| c.gpaths.get(gp).cloned().flatten()).map_or((0, 0), |p| (p.block.0, p.image.0));
        // PD_CPR holds the caller's process ID during a call, 0 between calls.
        if block != 0 {
            h.write_u16(block + PD_CPR, 0);
        }
        if failed {
            set_err(&mut u, cur.d[1] as u16);
        } else {
            for i in 0..8 {
                u.d[i] = h.read_u32(image + i as u32 * 4);
                if i < 7 {
                    u.a[i] = h.read_u32(image + 0x20 + i as u32 * 4);
                }
            }
            u.ccr &= !1;
        }
        let opened = matches!(op, FM_OPEN | DRV_INIT);
        let audio = opened && cstr(h, nest.saved.a[0], 64).to_ascii_lowercase().starts_with("/ma");
        if opened && !failed {
            let pi = self.cart.as_ref().unwrap().gpaths[gp].as_ref().unwrap().io;
            let name = cstr(h, nest.saved.a[0], 64);
            let n = self.alloc_user_path(ci, pi);
            u.d[0] = n;
            u.a[0] = nest.saved.a[0] + name.len() as u32;
        }
        if (opened && failed) || (op == FM_CLOSE && !failed) {
            let g = self.cart.as_ref().and_then(|c| c.gpaths.get(gp).cloned().flatten()).map(|p| p.dev);
            self.gio_drop(h, gp);
            // OS-9 Technical Manual (I$Detach): when the last path to a device closes, its driver's Terminate routine runs and the static storage is returned, so fmvdrv and madriv run Init again for each new play session.
            if let Some(g) = g.filter(|_| op == FM_CLOSE) {
                let entry = self.cart.as_ref().unwrap().gdevs[g].entry;
                if h.read_u16(entry + DT_USRS) == 0 && self.gio_term(h, ci, g, u) {
                    return;
                }
            }
        }
        if self.debug {
            self.log(&format!("f={} guest entry {op} path {gp} -> {}", h.field() + 1, if failed { format!("error {:04X}", cur.d[1] as u16) } else { "ok".into() }));
        }
        let cost = self.cost;
        // 0.5 to 1.1 lines more than whole ones; a window move takes whole lines
        let part = if matches!(op, FM_GETSTAT | FM_SETSTAT) && nest.saved.d[1] & 0xFFFF != 0x10C { h.cycles_per_line() as u64 * if nest.saved.d[1] & 0xFFFF == 0x120 { 9 } else { 7 } / 10 } else { 0 };
        // the open that makes the drivers' shared module
        let made = self.dir.find("AVSYNC00").is_some_and(|i| self.dir.entries[i].links == 1);
        let first = if made { 4 * self.search_lines("AVSYNC00").saturating_sub(FIRST_SEARCH + 6) as u64 } else { 0 };
        // Opening /mv takes 740 to 767 lines, the cartridge's own code 650 of them, /ma 326 to 415 with 99 of its own, a close 128 with 61.
        let lines = match op {
            // 22 to 24 lines
            // the generated cartridge ROM takes these lines itself
            FM_SETSTAT if u.d[1] & 0xFFFF == 0x112 && self.dir.find("ocmpeg").is_none() => GUEST_CALL_LINES + 6 - GUEST_ENTRY_LINES,
            FM_GETSTAT | FM_SETSTAT => GUEST_CALL_LINES - GUEST_ENTRY_LINES - 1,
            FM_OPEN | DRV_INIT if !failed => match (audio, h.mono4()) {
                (true, false) => 240,
                (true, true) => 225,
                // 230 to 249 lines pass before the cartridge's driver starts on the 220, 213 on the 490
                (false, false) => 238 + first,
                (false, true) => 213,
            },
            FM_CLOSE => 68,
            _ => 0,
        };
        // On a player's ROM (seven opens, both boards) a second device that shares the first one's storage opens 26 to 36 lines faster
        let lines = if opened && !failed && self.gio_shares(gp) { lines - 32 } else { lines };
        let u = self.cio_result(h, ci, u);
        let p = self.procs[ci].as_mut().unwrap();
        p.regs = u;
        if cost && lines > 0 {
            p.state = State::Delay(h.cycles() + lines * h.cycles_per_line() as u64 + part);
            if p.sysnum || u.sup {
                self.busy = Some(ci);
            }
            return self.schedule(h);
        }
        load_regs(h, &u);
        self.try_deliver(h, ci);
    }

    // Another device holds the storage of this path's device
    fn gio_shares(&self, gp: usize) -> bool {
        let Some(c) = self.cart.as_ref() else { return false };
        let Some(g) = c.gpaths.get(gp).and_then(|p| p.as_ref()).map(|p| p.dev) else { return false };
        c.gdevs[g].stat.0 != 0 && c.gdevs.iter().enumerate().any(|(i, o)| i != g && o.stat.0 == c.gdevs[g].stat.0)
    }

    // Frees a guest path; the device stays attached (its interrupt routine keeps running).
    pub fn gio_drop(&mut self, h: &mut dyn Host, gp: usize) {
        let Some(c) = self.cart.as_mut() else { return };
        let Some(p) = c.gpaths.get_mut(gp).and_then(|p| p.take()) else { return };
        let entry = c.gdevs[p.dev].entry;
        let st = c.gdevs[p.dev].stat.0;
        let (pd, mut at) = (p.block.0, st + V_PATHS);
        while let Some(n) = Some(h.read_u32(at)).filter(|&n| n != 0) {
            if n == pd {
                let next = h.read_u32(pd + PD_PATHS);
                h.write_u32(at, next);
                break;
            }
            at = n + PD_PATHS;
        }
        let u = h.read_u16(entry + DT_USRS);
        h.write_u16(entry + DT_USRS, u.saturating_sub(1));
        let num = h.read_u16(pd + PD_PD);
        self.path_table_set(h, num, 0);
        self.mem.free(p.block.0, p.block.1);
        self.mem.free(p.image.0, p.image.1);
        if let Some(s) = self.io.paths.get_mut(p.io) {
            *s = None;
        }
    }

    // A path call on a guest path goes to the file manager entry of the same kind.
    pub fn gio_call(&mut self, h: &mut dyn Host, ci: usize, call: u16, gp: usize, r: &mut Regs) -> Out {
        let op = match call {
            0x88 => FM_SEEK,
            0x89 => FM_READ,
            0x8A => FM_WRITE,
            0x8B => FM_READLN,
            0x8C => FM_WRITELN,
            0x8D => FM_GETSTAT,
            0x8E => FM_SETSTAT,
            0x8F => FM_CLOSE,
            _ => return Out::Err(E_UNKSVC),
        };
        self.gio_enter(h, ci, gp, op, *r)
    }

    // F$IRQ (OS-9 Technical Manual): d0.b vector, d1.b priority, a0 routine (0 removes), a2 static storage, a3 port.
    pub fn f_irq(&mut self, r: &mut Regs) -> Out {
        let Some(c) = self.cart.as_mut() else { return Out::Err(E_UNKSVC) };
        let vector = r.d[0] as u8;
        if r.a[0] == 0 {
            c.irqs.retain(|q| !(q.vector == vector && q.stat == r.a[2]));
            return Out::Done;
        }
        c.irqs.push(Irq { vector, prio: r.d[1] as u8, entry: r.a[0], stat: r.a[2], port: r.a[3] });
        c.irqs.sort_by_key(|q| (q.vector, q.prio));
        Out::Done
    }

    // A pending cartridge interrupt runs the routine installed for its vector as the system process (a2 static, a3 port, a6 globals).
    pub fn run_irqs(&mut self, h: &mut dyn Host) {
        let Some(c) = self.cart.as_ref() else { return };
        if c.irqs.is_empty() || self.alarm_runs || h.cycles() < self.video_hold {
            return;
        }
        if self.procs.get(SYS_PID).and_then(|p| p.as_ref()).is_some_and(|p| p.state != State::Dead(0)) {
            return;
        }
        let Some(v) = h.cart_irq() else { return };
        let Some((n, saved)) = self.irq_entry(h, v, 0) else { return };
        let prev = self.cur;
        if let Some(i) = prev {
            let live = save_regs(h);
            self.procs[i].as_mut().unwrap().regs = live;
        }
        self.start_system_saved(h, n, saved, prev);
    }

    // Registers for the k-th routine on a vector, polled by priority (OS-9 Technical Manual F$IRQ); the saved record keeps the vector and k for the next one.
    pub fn irq_entry(&mut self, h: &mut dyn Host, v: u8, k: usize) -> Option<(Regs, Regs)> {
        let q = self.cart.as_ref()?.irqs.iter().filter(|q| q.vector == v).nth(k).cloned()?;
        let stack = match self.cart.as_ref()?.irq_stack {
            Some(s) => s,
            None => {
                let s = self.mem.alloc(0x80, IRQ_STACK)?;
                self.cart.as_mut().unwrap().irq_stack = Some(s);
                s
            }
        };
        let mut n = Regs { sup: true, pc: q.entry, ..Default::default() };
        n.a[2] = q.stat;
        n.a[3] = q.port;
        n.a[6] = self.globals;
        let sp = stack.0 + stack.1 - 4;
        h.write_u32(sp, self.stubs.0);
        n.a[7] = sp;
        let mut saved = Regs::default();
        (saved.d[0], saved.d[1], saved.d[7]) = (v as u32, k as u32, IRQ_MARK);
        Some((n, saved))
    }
}

// Marks the saved record of an interrupt routine run, so its return can poll the next routine on the vector.
pub const IRQ_MARK: u32 = 0x4952_5121;
