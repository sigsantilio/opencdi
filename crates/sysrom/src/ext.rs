// The title's video extension module (request 0x5A on /vid): the module is disc code and runs as it is, in system state.
use crate::err::*;
use crate::host::*;
use crate::kernel::*;
use crate::sysstate::{Nest, Then, SYS_PID};

// Stub call codes the module's driver entry points lead to.
pub const CALL_DRV_SET: u16 = 0x100;
pub const CALL_DRV_GET: u16 = 0x101;
// Every sub-function number from here up belongs to the module (above the size of every request group).
const EXT_SUBS: u16 = 0x40;
// One block holds the path descriptor, the driver's static storage, the caller's register image and the two stacks.
const STATIC: u32 = 0x80;
const STATIC_BYTES: u32 = 0x100;
const IMAGE: u32 = 0x180;
const ALARM_STACK: u32 = 0x600;
const BLOCK: u32 = 0xC00;
// Offsets of the driver's set and get status entries in its static storage, as title extension modules use them.
const DRV_SET: u32 = 0x46;
const DRV_GET: u32 = 0x4A;
// Title extension modules read a process descriptor at 0x1C (state) and 0x2C0 only.
const DESC_BYTES: u32 = 0x300;
pub const GLOBAL_PROC: u32 = 0x4C;

#[derive(Clone, Copy, Debug)]
pub struct Ext {
    pub owner: usize,
    pub path: usize,
    pub(crate) table: u32,
    pub(crate) block: (u32, u32),
    // the driver's static storage; its size is 0 when it is part of the block
    pub(crate) stat: (u32, u32),
}

impl Kernel {
    // Address of a process's descriptor, made when a title first asks for it.
    pub fn proc_desc(&mut self, h: &mut dyn Host, ci: usize) -> u32 {
        if let Some(d) = self.descs.iter().find(|d| d.0 == ci) {
            return d.1;
        }
        let Some((a, s)) = self.mem.alloc(0x80, DESC_BYTES) else { return 0 };
        self.add_desc(h, ci, a, s);
        a
    }

    pub fn add_desc(&mut self, h: &mut dyn Host, ci: usize, a: u32, s: u32) {
        for i in (0..s).step_by(4) {
            h.write_u32(a + i, 0);
        }
        h.write_u16(a, ci as u16);
        self.descs.push((ci, a, s));
    }

    // Links the module, then runs its entry 0 once; the title gets its registers back unchanged.
    pub fn install_ext(&mut self, h: &mut dyn Host, ci: usize, r: &mut Regs) -> Out {
        let Some(path) = self.procs[ci].as_ref().and_then(|p| p.paths.get((r.d[0] & 0xFFFF) as usize).copied().flatten()) else { return Out::Err(crate::err::E_BPNUM) };
        let name = cstr(h, r.a[0], 64);
        let Some(i) = self.dir.find(&name) else {
            self.log(&format!("extension module {name} not found"));
            return Out::Done;
        };
        if self.ext.is_some() {
            return Out::Err(E_VIDOWNED);
        }
        if self.stubs.1 == 0 {
            return Out::Done;
        }
        let Some(block) = self.mem.alloc(0x80, BLOCK) else { return Out::Err(E_MEMFUL) };
        for o in (0..block.1).step_by(4) {
            h.write_u32(block.0 + o, 0);
        }
        self.dir.entries[i].links += 1;
        let table = self.dir.entries[i].addr + self.dir.entries[i].hdr.exec;
        // with a cartridge the storage lies at the top of the cartridge's RAM; the title writes an address in it as decimal digits, 24 lines longer for eight than for four
        let high = if self.cart.is_some() { self.mem.alloc_user(crate::cart::RAM_COLOR, STATIC_BYTES) } else { None };
        let stat = high.unwrap_or((block.0 + STATIC, 0));
        for o in (0..stat.1).step_by(4) {
            h.write_u32(stat.0 + o, 0);
        }
        h.write_u32(stat.0 + DRV_SET, self.stub_addr(CALL_DRV_SET));
        h.write_u32(stat.0 + DRV_GET, self.stub_addr(CALL_DRV_GET));
        self.ext = Some(Ext { owner: ci, path, table, block, stat });
        self.enter_ext(h, ci, r, 0)
    }

    // True for a request the installed module answers.
    pub fn ext_takes(&self, code: u16, sub: u16) -> bool {
        self.ext.is_some() && (0x51..=0x59).contains(&code) && sub >= EXT_SUBS
    }

    // An entry of the module's table runs with the caller's register image at a5.
    pub fn enter_ext(&mut self, h: &mut dyn Host, ci: usize, r: &Regs, entry: u32) -> Out {
        let e = self.ext.unwrap();
        let image = e.block.0 + IMAGE;
        for i in 0..8 {
            h.write_u32(image + i * 4, r.d[i as usize]);
            h.write_u32(image + 0x20 + i * 4, r.a[i as usize]);
        }
        let desc = self.proc_desc(h, ci);
        h.write_u32(self.globals + GLOBAL_PROC, desc);
        // OS-9 Technical Manual (path descriptor PD_PD, PD_MOD, PD_CNT, PD_RGS); a title may keep a1 and send SS_DC to the system path in PD_PD from its vsync service routine.
        // a request made in system state already names the system path (WEB-i, drawing request 0x51/0x4214 from the module's own routine)
        let pi = if r.sup { self.sys_pi((r.d[0] & 0xFFFF) as usize) } else { self.procs[ci].as_ref().and_then(|p| p.paths.get((r.d[0] & 0xFFFF) as usize).copied().flatten()) };
        h.write_u16(e.block.0, pi.map_or(0, Self::sys_no));
        h.write_u8(e.block.0 + 2, 1);
        h.write_u8(e.block.0 + 3, 1);
        h.write_u32(e.block.0 + 0x0A, image);
        let mut n = *r;
        n.a[1] = e.block.0;
        n.a[2] = e.stat.0;
        n.a[4] = desc;
        n.a[5] = image;
        n.a[6] = self.globals;
        n.a[7] = e.block.0 + e.block.1 - 4;
        h.write_u32(n.a[7], self.stubs.0);
        n.pc = e.table + h.read_u16(e.table + entry * 2) as u32;
        self.enter(h, ci, n, *r, if entry == 0 { Then::ExtInit } else { Then::Ext }, None, None);
        Out::Switched
    }

    // The registers the title gets back from a module call: the image on success, its own with the error code in d1 on failure.
    pub fn ext_result(&mut self, h: &mut dyn Host, cur: &Regs, nest: &Nest) -> Regs {
        let mut u = nest.saved;
        if nest.then == Then::ExtInit {
            return u;
        }
        if cur.ccr & 1 != 0 {
            set_err(&mut u, cur.d[1] as u16);
            return u;
        }
        let image = self.ext.map_or(0, |e| e.block.0 + IMAGE);
        for i in 0..8 {
            u.d[i] = h.read_u32(image + i as u32 * 4);
            if i < 7 {
                u.a[i] = h.read_u32(image + 0x20 + i as u32 * 4);
            }
        }
        u
    }

    // Starts the routine of a system-state alarm as the system process; false while that process or a process in system state runs.
    pub fn start_alarm_routine(&mut self, h: &mut dyn Host, image: &Regs) -> bool {
        let Some(e) = self.ext else { return true };
        let sys_runs = self.procs.get(SYS_PID).and_then(|p| p.as_ref()).is_some_and(|p| p.state != State::Dead(0));
        // The routine runs inside the title's call and lengthens it; a process of system state is not interrupted
        let held = self.busy.is_some_and(|b| self.procs[b].as_ref().is_some_and(|p| (p.sysnum || p.regs.sup) && matches!(p.state, State::Delay(_))));
        if sys_runs || held || self.cur.is_some() && h.sr() & 0x2000 != 0 {
            return false;
        }
        let mut n = *image;
        n.a[7] = e.block.0 + ALARM_STACK - 4;
        h.write_u32(n.a[7], self.stubs.0);
        self.alarm_runs = true;
        self.extend_call_or_load(h, 0, crate::kernel::LOAD_IRQ_LINES);
        self.start_system(h, n);
        true
    }

    // The owning path closed or its process ended: the module's alarms stop and its storage is returned.
    pub fn release_ext(&mut self, h: &mut dyn Host) {
        let Some(e) = self.ext.take() else { return };
        self.drop_alarms(|a| a.routine.is_some());
        self.mem.free(e.block.0, e.block.1);
        if e.stat.1 > 0 {
            self.mem.free(e.stat.0, e.stat.1);
        }
        let exec = e.table;
        if let Some(i) = self.dir.entries.iter().position(|m| m.addr + m.hdr.exec == exec) {
            if let Some((a, s)) = self.dir.unlink(i) {
                self.mem.free(a, s);
            }
            self.sync_dir(h);
        }
    }
}
