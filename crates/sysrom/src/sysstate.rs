// Guest code in system state: trap handler modules, service routines installed with F$SSvc, the interrupt-time call into them.
use crate::err::*;
use crate::host::*;
use crate::kernel::*;
use crate::layout::*;
use crate::stubrom::*;

pub const SYS_PID: usize = 1;
// fitted (The Apprentice, 220, fields 7760 to 8162, display calls about 100 lines after the field start, 0 to 1 lines off): from the end of the title's F$Event routine to its computing program
const HOOK_END_TENTHS: u64 = 15;
const TABLE_BYTES: u32 = 0x400;
const HOOK_STACK: u32 = 0x800;
const NEST_STACK: u32 = 0x600;

#[derive(Clone, Copy, Debug)]
pub struct TrapBind {
    pub entry: u32,
    pub a6: u32,
    pub block: (u32, u32),
    pub answered: u16,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Then {
    Init,
    Trap,
    Svc,
    Hook,
    Ext,
    ExtInit,
    Gio(u8, u16),
}

#[derive(Clone, Copy, Debug)]
pub struct Nest {
    pub saved: Regs,
    pub then: Then,
    pub prev: Option<usize>,
    pub stack: Option<(u32, u32)>,
}

pub struct SvcTables {
    pub sys: u32,
    pub usr: u32,
    pub hook_stack: (u32, u32),
    pub a3: Vec<[u32; 2]>,
    pub owner: usize,
}

// Trap handler functions the kernel answers itself: they inspect structures of the original system (path descriptor chain, module directory) that this kernel does not have.
fn answered_functions(name: &str) -> u16 {
    if name == "cdi_vbltrap" {
        1 << 3
    } else {
        0
    }
}

impl Kernel {
    pub fn stub_addr(&self, call: u16) -> u32 {
        self.stubs.1 + call as u32 * SVC_STRIDE
    }

    // The two dispatch tables (system state and user state), one long per call code, filled with the stub of each call (F$SetSys offsets 0x3A4 and 0x3A8).
    pub fn ensure_tables(&mut self, h: &mut dyn Host) -> bool {
        if self.svc.is_some() {
            return true;
        }
        if self.stubs.1 == 0 {
            return false;
        }
        let Some((sys, _)) = self.mem.alloc(0x80, TABLE_BYTES) else { return false };
        let Some((usr, _)) = self.mem.alloc(0x80, TABLE_BYTES) else { return false };
        let hs = (crate::layout::hook_stack_top(h.mono4(), self.cart.is_some()) - HOOK_STACK, HOOK_STACK);
        for c in 0..256u32 {
            let s = self.stub_addr(c as u16);
            h.write_u32(sys + c * 4, s);
            h.write_u32(usr + c * 4, s);
        }
        self.svc = Some(SvcTables { sys, usr, hook_stack: hs, a3: vec![[0; 2]; 256], owner: 0 });
        true
    }

    // F$SSvc (OS-9 Technical Manual, system-state calls): entries are code, offset from the end of the offset word; bit 15 of the code limits the entry to the system table.
    pub fn f_ssvc(&mut self, h: &mut dyn Host, ci: usize, r: &mut Regs) -> Out {
        if !self.ensure_tables(h) {
            return Out::Err(E_MEMFUL);
        }
        let (sys, usr) = {
            let t = self.svc.as_ref().unwrap();
            (t.sys, t.usr)
        };
        let mut a = r.a[1];
        loop {
            let code = h.read_u16(a);
            if code == 0xFFFF {
                break;
            }
            let off = h.read_u16(a.wrapping_add(2)) as i16 as i32;
            let routine = a.wrapping_add(4).wrapping_add_signed(off);
            let idx = (code & 0xFF) as u32;
            h.write_u32(sys + idx * 4, routine);
            let t = self.svc.as_mut().unwrap();
            t.a3[idx as usize][0] = r.a[3];
            if code & 0x8000 == 0 {
                h.write_u32(usr + idx * 4, routine);
                t.a3[idx as usize][1] = r.a[3];
            }
            t.owner = ci;
            a = a.wrapping_add(4);
        }
        Out::Done
    }

    // Returns the routine a call is routed to when something other than the kernel's own stub was installed for it.
    pub fn svc_override(&mut self, h: &mut dyn Host, sup: bool, call: u16) -> Option<u32> {
        let t = self.svc.as_ref()?;
        if call > 0xFF {
            return None;
        }
        let e = h.read_u32(if sup { t.sys } else { t.usr } + call as u32 * 4);
        (e != self.stub_addr(call)).then_some(e)
    }

    // Restores the stubs in both tables (a process that installed routines has exited).
    pub fn reset_tables(&mut self, h: &mut dyn Host) {
        let Some(t) = self.svc.as_ref() else { return };
        let (sys, usr) = (t.sys, t.usr);
        for c in 0..256u32 {
            let s = self.stub_addr(c as u16);
            h.write_u32(sys + c * 4, s);
            h.write_u32(usr + c * 4, s);
        }
    }

    fn push_long(h: &mut dyn Host, sp: &mut u32, v: u32) {
        *sp = sp.wrapping_sub(4);
        h.write_u32(*sp, v);
    }

    // Enters a guest routine in system state for process `ci`; the routine ends by returning to the return stub.
    pub(crate) fn enter(&mut self, h: &mut dyn Host, ci: usize, mut n: Regs, saved: Regs, then: Then, prev: Option<usize>, stack: Option<(u32, u32)>) {
        n.sup = true;
        n.ccr = 0;
        let p = self.procs[ci].as_mut().unwrap();
        p.nest.push(Nest { saved, then, prev, stack });
        p.regs = n;
        load_regs(h, &n);
    }

    pub(crate) fn nest_stack(&mut self) -> Option<(u32, u32)> {
        self.mem.alloc(0x80, NEST_STACK)
    }

    // F$TLink for a module that is not the built-in library: static storage, then the handler's initialisation in system state.
    pub fn tlink_handler(&mut self, h: &mut dyn Host, ci: usize, r: &mut Regs) -> Out {
        let name = cstr(h, r.a[0], 64);
        let trap = (r.d[0] & 0xFFFF) as usize;
        let Some(i) = self.dir.find(&name) else { return Out::Err(E_MNF) };
        if !(1..=15).contains(&trap) {
            return Out::Err(E_ILLARG);
        }
        let (addr, hdr) = (self.dir.entries[i].addr, self.dir.entries[i].hdr.clone());
        let extra = r.d[1];
        // The handler's static storage comes from general memory, from the top, without extra bytes
        let Some((base, size)) = self.mem.alloc_user(0, hdr.mem.saturating_add(extra).max(1)) else { return Out::Err(E_MEMFUL) };
        for o in 0..size {
            h.write_u8(base + o, 0);
        }
        self.init_data(h, i, base);
        let a6 = base + 0x8000;
        let entry = addr + hdr.exec;
        self.procs[ci].as_mut().unwrap().traps[trap] = Some(TrapBind { entry, a6, block: (base, size), answered: answered_functions(&name) });
        let init = h.read_u32(addr + 0x48);
        r.a[0] = r.a[0].wrapping_add(name.len() as u32);
        if init == 0 || self.stubs.0 == 0 {
            r.a[1] = entry;
            r.a[2] = addr;
            return Out::Done;
        }
        let Some(stack) = self.nest_stack() else { return Out::Err(E_MEMFUL) };
        let saved = *r;
        let mut n = *r;
        n.a[1] = self.globals;
        n.a[2] = addr;
        n.a[6] = a6;
        let mut sp = stack.0 + stack.1;
        Self::push_long(h, &mut sp, self.stubs.0);
        Self::push_long(h, &mut sp, 0);
        Self::push_long(h, &mut sp, saved.a[6]);
        n.a[7] = sp;
        n.pc = addr + init;
        self.enter(h, ci, n, saved, Then::Init, None, Some(stack));
        Out::Switched
    }

    // A user trap call (`trap n`, function word) to a bound handler (OS-9 Technical Manual chapter 5, stack layout of the entry).
    pub fn trap_call(&mut self, h: &mut dyn Host, ci: usize, trap: usize, func: u16, r: &mut Regs) -> Out {
        let Some(b) = self.procs[ci].as_ref().unwrap().traps[trap] else { return Out::Err(E_UNKSVC) };
        if func < 16 && b.answered & (1 << func) != 0 {
            r.d[1] = (r.d[1] & 0xFFFF_0000) | (r.d[0] & 0xFFFF);
            // 33 to 36 lines, a module link among them
            self.extra_lines += 34;
            return Out::Done;
        }
        let Some(stack) = self.nest_stack() else { return Out::Err(E_MEMFUL) };
        let saved = *r;
        let mut n = *r;
        n.a[6] = b.a6;
        let mut sp = stack.0 + stack.1;
        Self::push_long(h, &mut sp, self.stubs.0);
        sp -= 2;
        h.write_u16(sp, trap as u16);
        sp -= 2;
        h.write_u16(sp, func);
        Self::push_long(h, &mut sp, saved.a[6]);
        n.a[7] = sp;
        n.pc = b.entry;
        self.enter(h, ci, n, saved, Then::Trap, None, Some(stack));
        Out::Switched
    }

    // A call whose table entry was replaced: the routine runs in system state with (a3) set as F$SSvc recorded it.
    pub fn start_svc(&mut self, h: &mut dyn Host, ci: usize, r: Regs, call: u16, entry: u32) {
        let a3 = self.svc.as_ref().map_or(0, |t| t.a3[call as usize][!r.sup as usize]);
        let mut n = r;
        let mut stack = None;
        let mut sp = if r.sup {
            r.a[7]
        } else {
            let s = self.nest_stack();
            stack = s;
            s.map_or(r.a[7], |s| s.0 + s.1)
        };
        Self::push_long(h, &mut sp, self.stubs.0);
        n.a[3] = a3;
        n.a[7] = sp;
        n.pc = entry;
        self.enter(h, ci, n, r, Then::Svc, None, stack);
    }

    // The guest routine returned to the return stub: hand its results to the caller, or resume what the interrupt interrupted.
    pub fn nest_return(&mut self, h: &mut dyn Host) {
        let Some(ci) = self.cur else { return };
        let Some(nest) = self.procs[ci].as_mut().and_then(|p| p.nest.pop()) else { return };
        let cur = save_regs(h);
        if let Some((a, s)) = nest.stack {
            self.mem.free(a, s);
        }
        if nest.then == Then::Hook {
            // an interrupt routine that returns carry set did not serve its device: the next routine on the vector is polled (OS-9 Technical Manual F$IRQ)
            if nest.saved.d[7] == crate::gio::IRQ_MARK && cur.ccr & 1 != 0 {
                if let Some((n, saved)) = self.irq_entry(h, nest.saved.d[0] as u8, nest.saved.d[1] as usize + 1) {
                    return self.enter(h, ci, n, saved, Then::Hook, nest.prev, None);
                }
            }
            let p = self.procs[ci].as_mut().unwrap();
            p.state = State::Dead(0);
            self.cur = None;
            let alarm = std::mem::take(&mut self.alarm_runs);
            // The routine's own calls took the mark: a process inside a call in system state keeps the CPU (OS-9 Technical Manual); else the title runs inside its system process's display call and both spoil the title's shared save area
            if self.busy == Some(SYS_PID) {
                self.busy = self.procs.iter().position(|p| p.as_ref().is_some_and(|p| (p.sysnum || p.regs.sup) && matches!(p.state, State::Delay(_)))).or(self.held_by).or(self.busy);
            }
            self.held_by = None;
            if nest.saved.d[7] != crate::gio::IRQ_MARK && !alarm {
                self.hook_ends(h);
            }
            if nest.saved.d[7] == crate::gio::IRQ_MARK && self.late_signal(h, nest.prev) {
                return;
            }
            match nest.prev {
                Some(i) if self.procs[i].as_ref().is_some_and(|p| p.state == State::Ready) && self.best_ready(i + 1, self.procs[i].as_ref().map(|p| p.prio)).is_none() => {
                    self.cur = Some(i);
                    let regs = self.procs[i].as_ref().unwrap().regs;
                    load_regs(h, &regs);
                    self.try_deliver(h, i);
                    if nest.saved.d[7] == crate::gio::IRQ_MARK {
                        self.guest_irq_time(h);
                    }
                }
                _ => {
                    if nest.saved.d[7] == crate::gio::IRQ_MARK {
                        self.guest_irq_in_call(h, nest.prev);
                    }
                    self.schedule(h);
                }
            }
            return;
        }
        if let Then::Gio(op, gp) = nest.then {
            return self.gio_return(h, ci, op, gp as usize, &cur, &nest);
        }
        if matches!(nest.then, Then::Ext | Then::ExtInit) {
            let u = self.ext_result(h, &cur, &nest);
            self.procs[ci].as_mut().unwrap().regs = u;
            if self.cost && matches!(nest.then, Then::ExtInit) {
                return self.finish_late(h, ci, 88);
            }
            // A request the module answers at once takes 6 to 8 lines
            if self.cost {
                return self.finish_late(h, ci, 6);
            }
            load_regs(h, &u);
            return self.try_deliver(h, ci);
        }
        let mut u = cur;
        u.a[7] = nest.saved.a[7];
        u.sup = nest.saved.sup;
        u.pc = nest.saved.pc;
        match nest.then {
            Then::Svc => u.a[3] = nest.saved.a[3],
            _ => u.a[6] = nest.saved.a[6],
        }
        self.procs[ci].as_mut().unwrap().regs = u;
        if self.cost && matches!(nest.then, Then::Init) {
            // 100 lines on the 220, 90 to 97 on the 490, 84 to 88 with a cartridge
            let lines = if self.cart.is_some() { 82 } else if h.mono4() { 89 } else { 97 };
            return self.finish_late(h, ci, lines);
        }
        load_regs(h, &u);
        self.try_deliver(h, ci);
    }

    // F$TLink of a title's own handler takes 94 to 127 lines and installing its extension module 78 to 103, spent here after the module's code returns
    pub(crate) fn finish_late(&mut self, h: &mut dyn Host, ci: usize, lines: u64) {
        self.procs[ci].as_mut().unwrap().state = State::Delay(h.cycles() + lines * h.cycles_per_line() as u64);
        self.schedule(h);
    }

    // A system path number is the global path slot plus one; PD_PD, the P$Path table and the table at globals + 0x48 use the same numbers.
    pub fn sys_no(pi: usize) -> u16 {
        pi as u16 + 1
    }

    pub fn sys_pi(&self, n: usize) -> Option<usize> {
        let pi = n.checked_sub(1)?;
        self.io.paths.get(pi).and_then(|p| p.as_ref()).map(|_| pi)
    }

    // A title's own F$Event routine will take the display interrupt.
    pub fn has_hook(&mut self, h: &mut dyn Host) -> bool {
        self.events.iter().any(|e| e.name == "line_event") && self.svc_override(h, true, 0x53).is_some()
    }

    // The vertical blank signals the line event through the system table; when a routine hooked that call it runs now, in the interrupt context of the system process.
    pub fn start_hook(&mut self, h: &mut dyn Host) -> bool {
        let Some(id) = self.events.iter().find(|e| e.name == "line_event").map(|e| e.id) else { return false };
        let Some(entry) = self.svc_override(h, true, 0x53) else { return false };
        if self.procs.get(SYS_PID).and_then(|p| p.as_ref()).is_some_and(|p| p.state != State::Dead(0)) {
            return false;
        }
        let t = self.svc.as_ref().unwrap();
        let (a3, stack) = (t.a3[0x53][0], t.hook_stack);
        let mut n = Regs { sup: true, pc: entry, ..Default::default() };
        n.d[0] = id;
        n.d[1] = 0x8009;
        n.d[2] = 1;
        n.a[3] = a3;
        n.a[6] = self.globals;
        let mut sp = stack.0 + stack.1;
        Self::push_long(h, &mut sp, self.stubs.0);
        n.a[7] = sp;
        self.start_system(h, n);
        true
    }

    // Whether the title's own F$Event routine has a system process to wake; without a cartridge always taken so.
    pub(crate) fn hook_wakes(&self) -> bool {
        self.cart.is_none() || self.procs.iter().skip(SYS_PID + 1).flatten().any(|p| p.sysnum && matches!(p.state, State::Event { .. }))
    }

    // A computing program goes on soon after the title's own F$Event routine when that woke no process.
    pub(crate) fn hook_ends(&mut self, h: &mut dyn Host) {
        let woke = self.procs.iter().skip(SYS_PID + 1).flatten().any(|p| p.sysnum && p.state == State::Ready);
        if !self.cost || self.cart.is_some() || woke || h.cycles() > self.video_at + 30 * h.cycles_per_line() as u64 {
            return;
        }
        let due = h.cycles() + HOOK_END_TENTHS * h.cycles_per_line() as u64 / 10;
        for p in self.procs.iter_mut().skip(SYS_PID + 1).flatten().filter(|p| !p.sysnum && !p.regs.sup) {
            if let State::Delay(t) = &mut p.state {
                if h.read_u16(p.regs.pc.wrapping_sub(4)) & 0xFFF0 != 0x4E40 {
                    *t = due;
                }
            }
        }
    }

    // Runs a guest routine as the system process; the interrupted process resumes when it returns.
    pub(crate) fn start_system(&mut self, h: &mut dyn Host, n: Regs) {
        let prev = self.cur;
        if let Some(i) = prev {
            let live = save_regs(h);
            self.procs[i].as_mut().unwrap().regs = live;
        }
        self.start_system_saved(h, n, Regs::default(), prev);
    }

    pub(crate) fn start_system_saved(&mut self, h: &mut dyn Host, n: Regs, saved: Regs, prev: Option<usize>) {
        let mut p = self.new_sys_proc();
        p.sysnum = true;
        if self.procs.len() <= SYS_PID {
            self.procs.resize_with(SYS_PID + 1, || None);
        }
        self.procs[SYS_PID] = Some(p);
        self.cur = Some(SYS_PID);
        self.held_by = self.busy.filter(|&b| self.procs[b].as_ref().is_some_and(|p| matches!(p.state, State::Delay(_))));
        self.enter(h, SYS_PID, n, saved, Then::Hook, prev, None);
    }

    pub(crate) fn new_sys_proc(&self) -> Proc {
        Proc {
            pid: SYS_PID as u16,
            parent: 0,
            state: State::Ready,
            regs: Regs::default(),
            name: "system".into(),
            block: (0, 0),
            module: None,
            paths: Vec::new(),
            icpt: None,
            mask: 0,
            pending: Default::default(),
            frames: Vec::new(),
            prio: 255,
            nest: Vec::new(),
            late: 0,
            drive: None,
            sig_room: 1,
            traps: [None; 16],
            sysnum: false,
            lib: None,
            dirs: Default::default(),
        }
    }

    // Frees what a process that exits still holds of the system-state machinery.
    pub fn release_handlers(&mut self, h: &mut dyn Host, i: usize) {
        let binds: Vec<TrapBind> = self.procs[i].as_ref().map(|p| p.traps.iter().flatten().copied().collect()).unwrap_or_default();
        for b in binds {
            self.mem.free(b.block.0, b.block.1);
        }
        if self.svc.as_ref().is_some_and(|t| t.owner == i) {
            self.reset_tables(h);
        }
    }

    pub fn tables_for_setsys(&mut self, h: &mut dyn Host, off: u32) -> Option<u32> {
        if !matches!(off, 0x3A4 | 0x3A8) || !self.ensure_tables(h) {
            return None;
        }
        let t = self.svc.as_ref().unwrap();
        Some(if off == 0x3A4 { t.sys } else { t.usr })
    }
}

#[allow(dead_code)]
const _: u32 = SSP_INIT;
