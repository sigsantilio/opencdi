// Host-side kernel: trap gate, call table, processes, signals, sleep, events.
use crate::err::*;
use crate::host::*;
use crate::io::Dev;
use crate::layout::*;
use crate::mem::{Bank, Memory};
use crate::play::Sector;
use crate::module::{self, Directory, Entry};
use std::collections::VecDeque;

// One tick is 1,562 timer counts of 96 cycles, 1,573 on NTSC
pub const TICK_CYCLES: u64 = 149_952;
const TICK_CYCLES_NTSC: u64 = 151_008;
// Round-robin time slice in ticks (OS-9 Technical Manual, Init module M$Slice; a process spinning on a flag another process sets must let it run).
const RTE_TENTHS: u64 = 49;
const RTE_TENTHS_490: u64 = 50;
const RTE_TENTHS_CART: u64 = 40;
const SLICE_TICKS: u64 = 2;
// The line from the display interrupt to the wake of the process waiting on the video event is 13 lines
// 4.5 lines from the title's own code, 3.1 in the vertical blank (where the program itself runs 1.7 times as fast)
const TICK_ISR_TENTHS: u64 = 45;
const TICK_ISR_BLANK_TENTHS: u64 = 31;
// 3.4 lines
const TICK_ISR_TENTHS_CART: u64 = 34;
// Code in system state and a call in progress lose 2.5 lines to a clock tick, system state 9 to the display interrupt
const SYS_TICK_TENTHS: u64 = 25;
// 2 to 2.3 lines more, 3 with the value above
const SYS_TICK_TENTHS_CART: u64 = 18;
const SYS_VIDEO_LINES: u64 = 9;
// 6 to 15 lines more, median 7, once the title's own F$Event routine is installed, none on the 490
const RAW_OPEN_HOOK_LINES: i32 = 7;
// A clock tick between the display interrupt and the title's F$Event routine puts the routine off by 2 lines
const HOOK_TICK_LINES: u64 = 2;
// The title's F$Event routine starts at line 2 and the system process it interrupts goes on at 9 to 10
const SYS_HOOK_LINES: u64 = 2;
// The routine starts later
const IDLE_HOOK_LINES: u64 = 6;
const VIDEO_ISR_LINES: u64 = 13;
const VIDEO_AGAIN_LINES: u64 = 6;
// The display interrupt takes 8 lines from a program when no process waits for it; with a cartridge 4.3
const VIDEO_IDLE_LINES: u64 = 8;
const VIDEO_IDLE_TENTHS_CART: u64 = 43;
const VIDEO_IDLE_TENTHS_CART_490: u64 = 43;
// The wait returns 8 to 9 lines after the video driver's F$Event
const VIDEO_WAKE_LINES: u64 = 10;
// The video driver's F$Event comes this long after its interrupt.
const EVENT_SIGNAL_LINES: u64 = 3;
// The driver's F$Event with the routine in it takes 11 lines when the routine wakes the title's process, 8 when none waits and 4 to 6 when the routine calls nothing
const HOOK_WAKE_LINES: u32 = 4;
// Nothing for a sector the play does not select, 6 to 7 lines for one that is played as sound or has no buffer, 16 for one that is copied; the same from calls and from the title's code
const SECTOR_HEARD_TENTHS: u64 = 65;
// 5.5 lines in the vertical blank, 13.7 with a signal
const SECTOR_HEARD_BLANK_TENTHS: u64 = 55;
const SECTOR_COPIED_TENTHS: u64 = 160;
// The display interrupt takes 5 to 7 lines from the call it lands in
const VIDEO_CALL_LINES: u64 = 5;
pub(crate) const LOAD_IRQ_LINES: u64 = 3;
// With the title's display signal armed the handler's first call comes 14 to 15 lines after the poll's usual end, these lines on top of the ones above
const VIDEO_SIGNAL_CALL_LINES: u64 = 7;
// 17 to 18 lines more, 5 where no other process waits
const VIDEO_CALL_WAKE_LINES: u64 = 10;
const MUSIC_WAKE_LINES: u64 = 7;
const DISPLAY_ROUTINE_LINES: u64 = 11;
// 20 lines more, 22 in some, the tick included
const ALARM_ROUTINE_CALL_LINES: u64 = 20;
// 27 lines with a cartridge, the tick included
const ALARM_ROUTINE_LINES_CART: u64 = 27;
// a display interrupt's process starts this long after an alarm that is still running, and its own time
const ALARM_ROUTINE_RUN_LINES: u64 = 22;
// 20.5 lines from the running title, the tick and the routine's one driver call (2 lines) included; with a cartridge 21
const ALARM_COMPUTE_TENTHS: u64 = 185;
const ALARM_COMPUTE_LINES_CART: u64 = 21;
// The handler's first call comes 9 lines after a signal sent at the display interrupt; other signals fit the same time after the routine on the 490, 6 more on the 220
// 9.5 lines for the two interrupts, one of the sound and one of the picture decoder; a routine itself takes about 2.2
const GUEST_IRQ_TENTHS: u64 = 26;
// the same while nothing plays from disc; why a play from disc makes a difference is unknown
const GUEST_IRQ_MEMORY_TENTHS: u64 = 15;
// the second of two close interrupts takes less from a computing program
const GUEST_IRQ_AGAIN_TENTHS: u64 = 24;
const GUEST_IRQ_CALL_TENTHS: u64 = 48;
// the costs of longer calls include these interrupts
const GUEST_IRQ_SHORT_LINES: u64 = 320;
// 2.6 lines for a call whose time ran out during the routine
const GUEST_IRQ_ENDED_TENTHS: u64 = 34;
const GUEST_SIGNAL_LINES: u64 = 5;
const GUEST_SIGNAL_LINES_220: u64 = 11;
// What the call loses beside the handler, at the display interrupt, else on the 220 and on the 490
const GUEST_CALL_LINES_VIDEO: u64 = 11;
const GUEST_CALL_LINES_220: u64 = 24;
const GUEST_CALL_LINES_490: u64 = 19;
// The cartridge's interrupt at the field start waits for the video driver's, its signal goes out at line 9 when a process waits for the display and at 5 when none does (4 without this)
const GUEST_HOLD_LINES: u64 = 5;
const GUEST_HOLD_LINES_IDLE: u64 = 1;
const GUEST_VIDEO_WINDOW: u64 = 14;
// The program goes on 3.8 lines after the title's system process waits again
const SYS_WAIT_TENTHS: u64 = 38;
// 6 lines when it was in a call
const SYS_WAIT_CALL_TENTHS: u64 = 60;
// The title's call returns 4 lines after the process waits again, 6 with the value above
const SYS_WAIT_LINES_CART: u64 = 3;
// a computing program goes on this long after the process waits again, however long it worked
const SYS_WAIT_COMPUTE_TENTHS_CART: u64 = 58;
// The title goes on 14 lines after the edge that ends its sleep on the 220, 13 on the 490 and with a cartridge
const SLEEP_WAKE_LINES: u64 = 14;
const SLEEP_ALARM_LINES: u64 = 9;
// The handler's first call comes 32 to 34 lines after the tick edge while the title waits, 29 to 34 while it computes; the handler's own first lines are 5
const ALARM_LINES: u64 = 27;
// An alarm with the wake-up signal ends F$Wait 5 lines sooner
const ALARM_WAKE_LINES: u64 = 22;
// The stack frame of a signal handler, see push_signal_frame
const SIGNAL_FRAME_BYTES: u32 = 72;
const SIGNAL_FRAME_WORD: u16 = 0x00F4;
const ALARM_CALL_LINES: u64 = 18;
// A send that makes a process's queue longer than it ever was takes 14 to 15 lines, not 4, with a cartridge 11 to 12
const QUEUE_ROOM_LINES: u64 = 11;
const QUEUE_ROOM_LINES_CART: u64 = 8;
// The handler starts 4.4 lines sooner than in a waiting title
const ALARM_COMPUTING_TENTHS: u64 = 226;
// The parent goes on this long after the child's F$Exit, plus the time of each path the child still holds (exit_path_lines) and of its memory blocks (EXIT_BLOCK_TENTHS)
const EXIT_LINES: u64 = 55;
// 9 lines and one per 10,800 bytes
const EXIT_BLOCK_TENTHS: u64 = 90;
const EXIT_BYTES_A_TENTH: u64 = 1080;
// A program's list of returned memory, 0x30 bytes
const EXIT_LIST_TENTHS: u64 = 140;
// One cartridge path on the 220 and on the 490, without the cartridge's own code
const EXIT_CART_LINES: [u32; 2] = [50, 42];
// Marks an F$Exit that is issued again after a cartridge path was closed.
pub(crate) const EXIT_MARK: u32 = 0x4558_4954;
// A refused SetStat 0x100 or 0x11E on a cartridge path takes 6 lines, the cartridge's own code 1 of them
pub const GUEST_CALL_LINES: u64 = 4;
// The poll takes 18 lines more on the 220 and 20 on the 490, with a cartridge 16 and 18, the tick included
const DISC_ALARM_TICKS: u64 = 500;
const DISC_ALARM_TENTHS: [u64; 4] = [155, 175, 142, 162];
// Cycles from power-on to the start of the tick counter, 220 and 490, then both with a cartridge; the bounds are 0.2 to 0.5 lines apart
const TICK_START: [u64; 4] = [11_906_688, 11_890_464, 49_642_464, 49_940_064];
// The same on NTSC
const TICK_START_NTSC: [u64; 4] = [11_831_472, 11_312_448, 49_558_368, 49_557_072];
// The time is one tick behind the counter
pub(crate) const TIME_BEHIND_TICKS: u64 = 1;
pub const BOOT_PID: u16 = 2;
// System global area: its address is the long at location 0, the tick counter sits at offset 0x54 (titles poll it; it advances by 2 per field).
pub const GLOBAL_TICK: u32 = 0x54;
// F$Fork clears the child's memory block, copies its initialized data and relocates the pointers in it
pub const FORK_START_LINES: u64 = 115;
const FORK_BYTES_PER_LINE: u64 = 85;
const FORK_DATA_BYTES_PER_LINE: u64 = 113;
const FORK_POINTERS_PER_LINE: u64 = 10;
const RETURN_FROM_LINES: u32 = 20;
const CHAIN_START_LINES: u64 = 205;
// A read of whole sectors and a part of one is two drive reads, the second takes 1,417 to 1,427 lines against 230 on the 220
const TAIL_SEEK_LINES_490: u32 = 1190;
const LOAD_SEEK_LINES_490: u32 = 1420;
// A read of two sectors and more on the 220.
const DISC_READ_LINES: u32 = 250;
const CHAIN_BYTES_PER_LINE: u64 = 136;
// Lines from the child's wait to the parent's return (Zelda's Adventure, both boards), and from the parent's return to the end of the child's display open (Hotel Mario, Laser Lords).
const FORK_BLOCK_LINES: u64 = 7;
const FORK_RETURN_LINES: u64 = 8;
const FORK_OPEN_LINES: u64 = 40;
// The child's F$Load waits for the drive 223 lines after its call on the 220, 236 on the 490; the load then takes 17 and 27 lines longer, 5 of them the parent's F$Wait, the rest inferred to be its F$Fork
const FORK_LOAD_LINES: [u64; 2] = [223, 236];
const FORK_LOAD_MORE_LINES: [u32; 2] = [12, 22];

#[derive(Clone, Debug, PartialEq)]
pub enum State {
    Ready,
    Sleep(u64),
    SleepForever,
    Delay(u64),
    Child,
    Event { id: u32, min: u32, max: u32 },
    Video(u64),
    Until(u64),
    // a wait for the drive: interrupts take no time from it
    Disc(u64),
    Dead(u16),
}

#[derive(Clone, Debug)]
pub struct Proc {
    pub pid: u16,
    pub parent: u16,
    pub state: State,
    pub regs: Regs,
    pub name: String,
    pub block: (u32, u32),
    pub module: Option<u32>,
    pub paths: Vec<Option<usize>>,
    pub icpt: Option<(u32, u32)>,
    pub mask: u32,
    pub pending: VecDeque<u16>,
    pub frames: Vec<Regs>,
    pub prio: u16,
    pub nest: Vec<crate::sysstate::Nest>,
    // Cycles from the end of its last call's time to the raster line it went on at.
    pub late: i64,
    // The most signals that ever waited for it at once, see queue_room.
    pub sig_room: usize,
    pub traps: [Option<crate::sysstate::TrapBind>; 16],
    pub sysnum: bool,
    // A library call that waits for a cartridge's driver: function, position it asked for, registers at the call.
    pub lib: Option<(u16, (u32, Regs))>,
    // The current data and execution directories, empty for the top one of the disc.
    pub dirs: (String, String),
    // An open that waits for the drive later on: cycles of the wait, 0 once it runs, and of the call after it.
    pub drive: Option<(u64, u64)>,
}

impl Proc {
    // The end of an interrupt's time in a title that computes: the part of a line by which the last one ended late comes off, so a long computation does not run slow.
    pub(crate) fn pay_back(&mut self, now: u64, cycles: u64) -> u64 {
        let end = cycles as i64 - self.late;
        self.late = -end.min(0);
        now + end.max(0) as u64
    }
}

pub enum Out {
    Done,
    Err(u16),
    Block(State),
    Switched,
}

#[derive(Clone, Debug)]
pub struct Event {
    pub id: u32,
    pub name: String,
    pub value: i32,
    pub links: u32,
    pub wait_inc: i32,
    pub sig_inc: i32,
}

#[derive(Clone, Debug)]
pub struct Alarm {
    pub id: u32,
    pub pid: u16,
    pub sig: u16,
    pub due: u64,
    pub period: u64,
    // A system-state alarm runs a routine with these registers and sends no signal.
    pub routine: Option<Regs>,
}

pub struct Kernel {
    pub mem: Memory,
    pub dir: Directory,
    pub procs: Vec<Option<Proc>>,
    pub cur: Option<usize>,
    pub events: Vec<Event>,
    // How many events were ever made; the next id's high half is one more.
    pub events_made: u32,
    pub idle_pc: u32,
    pub fault_logged: bool,
    pub video_pending: bool,
    pub video_due: Option<u64>,
    // Process whose `line_event` wait began after the driver's signal and before its effect here: the signal does not end it.
    pub late_wait: Option<u16>,
    // Start of the last display interrupt, end of its hold on the cartridge's, and the title it stopped.
    pub(crate) video_at: u64,
    pub(crate) video_hold: u64,
    pub(crate) video_held: Option<usize>,
    // The process whose call an interrupt routine interrupted; it keeps the CPU when the routine ends.
    pub(crate) held_by: Option<usize>,
    // End of the time that the last alarm routine takes from a call.
    pub(crate) alarm_until: u64,
    // Tick count, modulo its period, at which the disc driver's cyclic alarm runs
    pub(crate) disc_alarm: u64,
    pub started: bool,
    pub dirblock: (u32, u32),
    pub globals: u32,
    // cycles from power-on to the start of the tick counter, 0 in older savestates
    pub boot_tick: u64,
    // the battery clock at boot, seconds since 1970, and the tick the system clock starts from it
    pub clock: (u64, u64),
    pub io: crate::io::Io,
    pub ucm: crate::ucm::Ucm,
    pub plays: Vec<crate::play::Play>,
    pub cdda: Option<crate::play::Cdda>,
    pub cost: bool,
    pub start_after_cycles: u64,
    pub debug: bool,
    pub extra_lines: u32,
    // the call was met from the program's own pool of returned blocks
    pub(crate) pooled: bool,
    // The last closed path is still held by another process.
    pub(crate) close_shared: bool,
    // The open in progress reads a directory.
    pub(crate) dir_wait: bool,
    // Lines from the start of such an open to the wait for the drive, 0 when not known
    pub(crate) drive_from: u32,
    pub srq_blocks: Vec<(usize, u32, u32)>,
    // system variables a title has set with F$SetSys: offset, value
    pub sysvars: Vec<(u32, u32)>,
    // Processes that have returned memory once (see f_srtmem).
    pub returned: Vec<(usize, u8)>,
    // The process whose F$Fork has not returned yet, and its child.
    pub forking: Option<(usize, usize)>,
    // Memory a process returned that it had not requested itself: process and free list (see f_srtmem).
    pub pools: Vec<(usize, Bank)>,
    // Addresses of the stub ROM's return stub and first service stub (set by the host binding).
    pub stubs: (u32, u32),
    pub svc: Option<crate::sysstate::SvcTables>,
    pub alarms: Vec<Alarm>,
    pub slice_end: u64,
    // the process that runs and the cycle from which it has run without a wait; no process after a wait
    pub ran: (usize, u64),
    pub busy: Option<usize>,
    pub ext: Option<crate::ext::Ext>,
    // Process descriptors handed out: process, address, size.
    pub descs: Vec<(usize, u32, u32)>,
    pub alarm_runs: bool,
    pub last_tick: u64,
    // Disc sectors delivered since the last scanline.
    // The process an interrupt routine took the CPU from.
    pub stolen: Option<usize>,
    // the computing program the last alarm routine stopped
    pub alarm_held: Option<usize>,
    pub cart: Option<crate::cart::Cart>,
}

// A path or module name; OS-9 Technical Manual F$PrsNam: a character that no name can hold ends it; I$Open of "/ap:" inside a line of /nvr/csd opens /ap
pub fn cstr(h: &mut dyn Host, mut a: u32, max: usize) -> String {
    let mut s = String::new();
    for _ in 0..max {
        let c = h.read_u8(a);
        if c <= b' ' || c == b':' {
            break;
        }
        s.push((c & 0x7F) as char);
        a = a.wrapping_add(1);
    }
    s
}

pub fn set_err(r: &mut Regs, code: u16) {
    r.ccr |= 1;
    // An error code fills all of d1.
    r.d[1] = code as u32;
}

// The id is the block's address; the next request lies 0x80 lower.
pub const ALARM_BYTES: u32 = 0x80;

// What is left of a sleep that a signal ends: a time asked in 1/256 s comes back in that unit, 0x80000001 as it was; the conversion of longer ones is inferred.
fn sleep_rest(asked: u32, ticks: u32) -> u32 {
    match asked >> 31 {
        1 if ticks > 0 => 0x8000_0000 | ((ticks as u64 * 256).div_ceil(100).min(0x7FFF_FFFF) as u32).min(asked & 0x7FFF_FFFF),
        _ => ticks,
    }
}

impl Kernel {
    pub fn new(idle_pc: u32) -> Self {
        Self {
            mem: Memory::new(vec![
                Bank::new(0x80, PLANE_A + BANK_FIRST_FREE, PLANE_A + BANK_SIZE),
                Bank::new(0x81, PLANE_B + BANK_FIRST_FREE, PLANE_B + BANK_SIZE),
            ]),
            dir: Directory::default(),
            procs: (0..2).map(|_| None).collect(),
            cur: None,
            events: Vec::new(),
            events_made: 0,
            idle_pc,
            fault_logged: false,
            video_pending: false,
            video_due: None,
            late_wait: None,
            video_at: 0,
            video_hold: 0,
            video_held: None,
            held_by: None,
            alarm_until: 0,
            disc_alarm: 0,
            started: false,
            dirblock: (0, 0),
            globals: 0,
            boot_tick: 0,
            clock: (crate::clock::days_from_civil(1995, 1, 1) as u64 * 86_400 + 12 * 3600, TIME_BEHIND_TICKS),
            io: crate::io::Io::default(),
            ucm: crate::ucm::Ucm::default(),
            plays: Vec::new(),
            cdda: None,
            cost: true,
            start_after_cycles: 0,
            debug: false,
            extra_lines: 0,
            pooled: false,
            close_shared: false,
            dir_wait: false,
            drive_from: 0,
            srq_blocks: Vec::new(),
            sysvars: Vec::new(),
            returned: Vec::new(),
            forking: None,
            pools: Vec::new(),
            stubs: (0, 0),
            svc: None,
            alarms: Vec::new(),
            slice_end: 0,
            ran: (usize::MAX, 0),
            busy: None,
            ext: None,
            descs: Vec::new(),
            alarm_runs: false,
            last_tick: 0,
            stolen: None,
            alarm_held: None,
            cart: None,
        }
    }

    pub(crate) fn tick_cycles(h: &dyn Host) -> u64 {
        if h.pal() { TICK_CYCLES } else { TICK_CYCLES_NTSC }
    }

    pub(crate) fn tick_start(h: &dyn Host, cart: bool) -> u64 {
        let setup = h.mono4() as usize + 2 * cart as usize;
        if h.pal() { TICK_START[setup] } else { TICK_START_NTSC[setup] }
    }

    // Ticks for sleeps, alarms and time slices; a cyclic alarm's signal comes where the tick counter steps
    pub fn tick(&self, h: &dyn Host) -> u64 {
        self.tick_at(h, h.cycles())
    }

    pub(crate) fn tick_at(&self, h: &dyn Host, cycles: u64) -> u64 {
        let t = Self::tick_cycles(h);
        (cycles + t - self.boot_tick % t) / t
    }

    // The system's tick counter: ticks since its clock started.
    pub(crate) fn tick_count(&self, h: &dyn Host) -> u64 {
        h.cycles().saturating_sub(self.boot_tick) / Self::tick_cycles(h)
    }

    pub fn on_trap(&mut self, h: &mut dyn Host, trap: u8) {
        if trap == crate::stubrom::TRAP_BOOT && h.pc() >= crate::layout::ROM_BASE {
            if self.globals == 0 {
                return self.boot(h);
            }
            // a program went through the reset code: every program ends, and the emulator starts the disc again
            self.procs.iter_mut().skip(BOOT_PID as usize).flatten().for_each(|p| p.state = State::Dead(0));
            self.busy = None;
            return self.schedule(h);
        }
        let Some(ci) = self.cur else {
            return;
        };
        let pc = h.pc();
        if pc >= crate::layout::ROM_BASE && trap == crate::stubrom::TRAP_RET {
            return self.nest_return(h);
        }
        let call = h.read_u16(pc);
        let mut r = save_regs(h);
        let func = r.d[1] as u16;
        r.pc = r.pc.wrapping_add(2);
        r.ccr &= !1;
        if let Some(pid) = self.procs[ci].as_ref().filter(|p| !p.sysnum && !r.sup).map(|p| p.pid) {
            self.release_held_signal(h, pid);
            self.video_held = self.video_held.filter(|_| self.cart.is_some());
        }
        if trap == 0 {
            if let Some(entry) = self.svc_override(h, r.sup, call) {
                return self.start_svc(h, ci, r, call, entry);
            }
        }
        let stub_call = pc >= crate::layout::ROM_BASE && trap == crate::stubrom::TRAP_SVC;
        let out = match trap {
            _ if stub_call => self.call(h, ci, call, &mut r),
            0 => self.call(h, ci, call, &mut r),
            crate::cio::CIO_TRAP => {
                let o = self.cio_call(h, ci, call, &mut r);
                if matches!(o, Out::Done) {
                    // The stubs are bare `trap; word` entries called with JSR: the library returns to the caller.
                    r.pc = h.read_u32(r.a[7]);
                    r.a[7] = r.a[7].wrapping_add(4);
                }
                o
            }
            crate::math::MATH_TRAP if self.procs[ci].as_ref().is_some_and(|p| p.traps[15].is_none()) => self.math_call(h, call, &mut r),
            1..=15 if self.procs[ci].as_ref().is_some_and(|p| p.traps[trap as usize].is_some()) => self.trap_call(h, ci, trap as usize, call, &mut r),
            _ => {
                self.log(&format!("f={} unbound trap {trap} function {call:04X} d0={:08X} d1={:08X} a7={:08X}", h.field() + 1, r.d[0], r.d[1], r.a[7]));
                Out::Err(E_UNKSVC)
            }
        };
        self.finish(h, ci, if trap == 0 || stub_call { call } else { 0xFFFF }, func, r, out);
    }

    pub(crate) fn finish(&mut self, h: &mut dyn Host, ci: usize, call: u16, func: u16, mut r: Regs, out: Out) {
        match out {
            Out::Done => {}
            Out::Err(e) => set_err(&mut r, e),
            Out::Switched => return,
            Out::Block(st) => {
                self.ran.0 = usize::MAX;
                r.pc = r.pc.wrapping_sub(4);
                let p = self.procs[ci].as_mut().unwrap();
                p.regs = r;
                p.state = st;
                self.fork_returns(h, ci, FORK_BLOCK_LINES);
                let p = self.procs[ci].as_mut().unwrap();
                // A signal still queued when the program enters F$Event wait runs its handler at once.
                if !p.pending.is_empty() {
                    self.cur = None;
                    self.signal_wake(h, ci);
                    if self.cur.is_some() {
                        return;
                    }
                }
                let p = self.procs[ci].as_ref().unwrap();
                let tenths = match p.state {
                    State::Event { .. } if p.sysnum && ci != crate::sysstate::SYS_PID => if self.cart.is_some() { SYS_WAIT_LINES_CART * 10 } else { SYS_WAIT_TENTHS },
                    // 5 to 6 lines before the child goes on
                    State::Child => 50,
                    _ => 0,
                };
                if self.cost && tenths > 0 {
                    let (now, line) = (h.cycles(), h.cycles_per_line() as u64);
                    let own = tenths == SYS_WAIT_TENTHS;
                    // not for a title with its own F$Event routine (Lucky Luke)
                    let after = if tenths == SYS_WAIT_LINES_CART * 10 && !self.has_hook(h) { self.video_held } else { None };
                    if let Some(q) = after.and_then(|c| self.procs[c].as_mut()).filter(|q| h.read_u16(q.regs.pc.wrapping_sub(4)) & 0xFFF0 != 0x4E40 && matches!(q.state, State::Ready | State::Delay(_))) {
                        q.state = State::Delay(now + SYS_WAIT_COMPUTE_TENTHS_CART * line / 10);
                        return self.schedule(h);
                    }
                    for q in self.procs.iter_mut().flatten().filter(|q| !q.sysnum) {
                        let in_call = own && h.read_u16(q.regs.pc.wrapping_sub(4)) & 0xFFF0 == 0x4E40;
                        let add = if in_call { SYS_WAIT_CALL_TENTHS } else { tenths } * line / 10;
                        match &mut q.state {
                            State::Ready => q.state = State::Delay(now + add),
                            State::Delay(t) => *t = now.max(*t) + add,
                            _ => {}
                        }
                    }
                }
                return self.schedule(h);
            }
        }
        // SS_SM create takes 58 to 59 lines for 18 groups and 1,206 for 810, of which about 30 are interrupts counted on top here; without a cartridge the 490 takes the 220's time
        let map490 = (call, func, r.d[2] & 0xFFFF) == (0x8E, 0x3B, 0) && h.mono4() && self.cart.is_some();
        let lines = match self.cost {
            true if map490 => (32 + r.d[4].min(0x400) * 141 / 100).max(58) + std::mem::take(&mut self.extra_lines),
            true => (self.cost_lines(call, func, &r) + std::mem::take(&mut self.extra_lines)).saturating_add_signed(-match call {
                0x84 if h.mono4() => self.open_saving_490(&r),
                0x1D if h.mono4() => 8,
                // DC_CrLCT: without a cartridge 5 to 7 lines less on PAL for 480 to 560 rows, with one 4 more on NTSC
                0x8E if (func, r.d[2] & 0xFFFF) == (0x56, 6) && h.pal() != self.cart.is_some() => (r.d[4] & 0xFFFF).min(2048) as i32 * if h.pal() { 12 } else { -8 } / 1000,
                0x84 if self.cart.is_none() && self.raw_open_with_hook(h, ci, &r) => -RAW_OPEN_HOOK_LINES,
                _ => 0,
            }),
            false => 0,
        };
        let mut lines = lines;
        if self.cost && call == 0x01 && lines > 1000 && !r.sup && self.forking.is_some_and(|f| f.1 == ci) {
            let board = h.mono4() as usize;
            self.fork_returns(h, ci, FORK_LOAD_LINES[board]);
            lines += FORK_LOAD_MORE_LINES[board];
        }
        let p = self.procs[ci].as_mut().unwrap();
        p.regs = r;
        if lines > 0 {
            let display = call == 0x84 && r.ccr & 1 == 0 && self.is_display(ci, r.d[0]);
            if display {
                self.fork_returns(h, ci, (lines as u64).saturating_sub(FORK_OPEN_LINES));
            }
            // The child's time slice ends in a call, and the parent's F$Fork returns with that call
            let end = h.cycles() + lines as u64 * h.cycles_per_line() as u64;
            if self.cost && !r.sup && self.cur == Some(ci) && self.tick_at(h, end) >= self.slice_end {
                self.fork_returns(h, ci, lines as u64);
            }
            let dir = std::mem::take(&mut self.dir_wait) && call == 0x84 && !r.sup;
            let due = (h.cycles() + lines as u64 * h.cycles_per_line() as u64).saturating_add_signed(self.poll_adjust(h, call, func, r.sup, lines) + self.part_line(h, call, &r) - self.carried(h, ci, r.sup));
            let from = std::mem::take(&mut self.drive_from);
            let p = self.procs[ci].as_mut().unwrap();
            p.late = 0;
            // A disc read takes the same time with and without interrupts
            // An abort that waits for a sound map sleeps in the driver, tick by tick (play.rs map_wait_490)
            let asleep = (call, func) == (0x8E, 0x31) && lines > 300;
            p.state = if dir || asleep || call == 0x89 && !r.sup && lines > if h.mono4() { TAIL_SEEK_LINES_490 } else { DISC_READ_LINES } { State::Disc(due) } else { State::Delay(due) };
            // Interrupts before and after the wait for the drive lengthen the open, those during it do not
            if dir && from > 0 && lines > from + crate::io::DRIVE_WAIT_LINES {
                let (line, wait) = (h.cycles_per_line() as u64, crate::io::DRIVE_WAIT_LINES as u64);
                let start = h.cycles() + from as u64 * line;
                p.drive = Some((wait * line, due.saturating_sub(start + wait * line)));
                p.state = State::Delay(start);
            }
            // A process in system state keeps the CPU until it blocks (OS-9 Technical Manual, system state processes), so a title woken by its trap handler's event signal does not run before the handler waits again
            // The woken process runs only when the title's call ends; disc reads, loads and forks let it in
            let holds = matches!(p.state, State::Delay(_)) && p.drive.is_none() && !matches!(call, 0x01 | 0x03 | 0x05 | 0x80 | 0x86 | 0x89);
            if p.sysnum || r.sup || holds {
                self.busy = Some(ci);
            } else if self.busy == Some(ci) {
                // The child runs its first calls before the parent's F$Fork returns; an earlier interrupt may have left the parent marked as holding the CPU.
                self.busy = None;
            }
            return self.schedule(h);
        }
        load_regs(h, &p.regs.clone());
        self.try_deliver(h, ci);
    }

    // 0.2 to 0.6 lines more in the picture, about 1.4 less in the vertical blank, where the display takes no memory cycles; with a cartridge the period is flat
    pub(crate) fn poll_adjust(&self, h: &dyn Host, call: u16, func: u16, sup: bool, lines: u32) -> i64 {
        let line = h.cycles_per_line() as i64;
        if sup {
            let short = self.in_own_process() && (call == 0x27 || call == 0x8D && func == 0x59) && h.scanline() + lines <= Self::blank_lines(h);
            return if short { -line } else if self.cart.is_some() && call == 0x8D && func == 0x59 { line * -3 / 10 } else { 0 };
        }
        // The title goes on 0.5 lines after a call's return, 0.7 with a cartridge; as whole lines, one line after that share of the calls; the costs of shorter calls hold it already
        if call != 0x8D || func != 0x59 {
            return if lines < RETURN_FROM_LINES { 0 } else if self.cart.is_some() { line * 7 / 10 } else { line / 2 } - self.blank_saving(h, lines);
        }
        if self.cart.is_some() {
            // Periods of 8.2 to 9.0 lines, 0.5 to 0.6 shorter than whole costs give
            // a wait of 6,001 polls on the 220: 54,162 lines, 54,094 with 56
            return line * if h.mono4() { -48 } else { -55 } / 100;
        }
        // Calls end on whole lines here, so half of the polls take one line more; the choice depends only on the line count, runs stay repeatable
        // 0.05 to 0.23 lines shorter than with half of them; the 490 has the half
        // 0.17 to 0.28 lines more on an NTSC player, the PAL ones agree to 0.05
        let picture = if h.mono4() { 41 } else if h.pal() { 37 } else { 62 };
        // 2.1 lines less inside the vertical blank, in proportion for a poll of 9 lines partly in it
        let (blank, at, all) = (Self::blank_lines(h) as i64, h.scanline() as i64, h.lines_per_field() as i64);
        let inside = if at < blank { (blank - at).min(9) } else { (at + 9 - all).max(0) };
        line * (picture - 210 * inside / 9) / 100
    }

    // DC_WrLI 11.8 with a cartridge and 14.7 without, 8.5 past the last line, DC_LLnk 11.7, F$SRqCMem 13.6, F$SetSys 4.3 with a cartridge; calls end on whole lines here, so that share takes one more
    pub(crate) fn part_line_tenths(&self, mono4: bool, call: u16, r: &Regs) -> u32 {
        let cart = self.cart.is_some();
        match (call, r.d[1] & 0xFFFF, r.d[2] & 0xFFFF) {
            // 0.2 lines more than with 5; the 220 agrees with 5
            (0x8E, 0x56, 0x0A) => if cart { 5 } else { 3 },
            // The times from call to call show parts of a line that a single call hides
            (0x8E, 0x56, 0x04) if cart => 13,
            (0x8E, 0x56, 0x07) if !cart => 8,
            // one entry with a cartridge: 1.5 lines less at the start of a table, 0.9 more further on
            (0x8E, 0x56, 0x02) if cart && r.d[5] & 0xFFFF == 1 => if r.d[4] & 0xFFFF == 0 { 5 } else { 9 },
            (0x8E, 0x52, _) if cart => 4,
            (0x8E, 0x56, 0x0D) if cart => 5,
            (0x8D, 0x3B, _) | (0x8E, 0x51, _) if !cart => 7,
            (0x8E, 0x56, 0x04) if !cart => 6,
            (0x5C, ..) if !cart => 9,
            (0x8E, 0x56, 0x0D) if !cart => 9,
            (0x8E, 0x0600, 0x0A) => if cart && mono4 { 3 } else { 7 },
            // 62.8 lines a round of one-byte writes with a seek before each
            (0x88 | 0x8A, ..) if cart => 7,
            // 0.6 to 0.8 lines more from call to call
            (0x89, ..) if cart => 7,
            (0x8B, ..) if cart => 14,
            (0x89, 1, _) => 3,
            // 0.5 to 0.8 lines more than with 2
            (0x5C, ..) if cart => 8,
            // 1.3 to 1.5 lines more in three, 0.7 less in two
            (0x8E, 0x2D, _) if cart => 12,
            // 0.4 to 1.2 lines more than without
            (0x29, ..) if cart => 6,
            // A title's one-tick sleep takes 0.3 to 0.7 lines less to the next call than 8 whole lines
            (0x0A, ..) if !cart && !r.sup => 5,
            // 1 line more than on the 220
            (0x84, ..) if cart && mono4 => 10,
            (0x27, ..) if cart => 4,
            // 0.4 lines less than with 7
            (0x57, ..) if cart => 3,
            (0x53, ..) if cart => 7,
            (0x8E, 0x3D, _) if cart => if mono4 { 0 } else { 5 },
            // 0.9 lines more from call to call
            (0x8E, 0x3D, _) => 9,
            _ => 0,
        }
    }

    // A number from 0 to 255 that differs from line to line in the same way in every run.
    fn line_mix(h: &dyn Host) -> u32 {
        ((h.cycles() / h.cycles_per_line() as u64) as u32).wrapping_mul(0x9E37_79B1) >> 24
    }

    // An interrupt's time from a program ends on a whole line: the tenths become a line more in that share of the cases.
    pub(crate) fn whole_lines(h: &dyn Host, tenths: u64) -> u64 {
        tenths / 10 + (Self::line_mix(h) as u64 * 10 < tenths % 10 * 256) as u64
    }

    // A process goes on at the start of a raster line, up to a line after its call's time is over; the next call gives that back, so that loops keep their period in the mean. The call costs include half a line for it.
    pub(crate) fn carried(&self, h: &dyn Host, ci: usize, sup: bool) -> i64 {
        if sup { 0 } else { self.procs[ci].as_ref().map_or(0, |p| p.late) - h.cycles_per_line() as i64 / 2 }
    }

    fn part_line(&self, h: &dyn Host, call: u16, r: &Regs) -> i64 {
        let line = h.cycles_per_line();
        if r.sup { 0 } else { line as i64 * self.part_line_tenths(h.mono4(), call, r) as i64 / 10 }
    }

    fn blank_lines(h: &dyn Host) -> u32 {
        h.lines_per_field() - if h.pal() { 280 } else { 240 }
    }

    // A call that runs in the vertical blank takes 0.76 of its time in the picture, a list write of 45 or 76 lines about 0.85 of the part in the blank; flat with a cartridge; the costs of longer calls include their blanks
    fn blank_saving(&self, h: &dyn Host, lines: u32) -> i64 {
        // So does a call that starts in the picture and runs into the blank of the next field, for the part in it
        let (blank, at) = (Self::blank_lines(h), h.scanline());
        let before = if at < blank { 0 } else { h.lines_per_field() - at };
        let left = if at < blank { blank - at } else { blank } as i64 * 100;
        if self.cart.is_some() || lines > 100 {
            return 0;
        }
        let share = if lines <= 20 { 76 } else { 85 };
        (lines.saturating_sub(before) as i64 * (100 - share)).min(left * (100 - share) / share) * h.cycles_per_line() as i64 / 100
    }

    // The parent's F$Fork returns when the child first gives up the CPU, by waiting or inside its open of the display
    pub(crate) fn fork_returns(&mut self, h: &mut dyn Host, child: usize, lines: u64) {
        let Some((parent, _)) = self.forking.filter(|f| f.1 == child) else { return };
        self.forking = None;
        let due = h.cycles() + lines * h.cycles_per_line() as u64;
        if let Some(State::Delay(t)) = self.procs[parent].as_mut().map(|p| &mut p.state) {
            *t = due.min(*t);
        }
    }

    // True for an open of the raw disc while the title's own F$Event routine is installed.
    fn raw_open_with_hook(&mut self, h: &mut dyn Host, ci: usize, r: &Regs) -> bool {
        r.ccr & 1 == 0 && matches!(self.path_dev(ci, r.d[0]), Some(Dev::CdRaw { .. })) && self.has_hook(h)
    }

    // Open times by device; with a cartridge every device takes 0.86 of them
    pub(crate) fn open_lines(&self, r: &Regs) -> u32 {
        let Some(ci) = self.cur else { return 176 };
        // 185 lines on the 220, 159 with a cartridge; d0 holds the mode then, not a path
        if r.ccr & 1 != 0 {
            // 162
            return if self.cart.is_some() { 162 } else { 185 };
        }
        let lines = match self.path_dev(ci, r.d[0]) {
            // 5 to 7 lines less than a file in it; an open by a bare name takes 4 to 5 lines less than by a full one (io.rs)
            Some(Dev::Nvr { .. }) if self.cart.is_some() => 128,
            Some(Dev::Cd { .. }) if self.cart.is_some() => 170,
            Some(Dev::NvrFile { .. } | Dev::Nvr { .. }) => 136,
            Some(Dev::Ap) => 133,
            Some(Dev::CdRaw { .. }) => 160,
            Some(Dev::Ptr) => 162,
            // 243 to 248 lines from call to return
            Some(Dev::Vid) => if self.cart.is_some() { 245 } else { 242 },
            Some(Dev::Kb) => 267,
            _ => 176,
        };
        if self.cart.is_some() { lines * 86 / 100 } else { lines }
    }

    // Files on the disc take 164 lines there, the raw disc 152 and the audio device 120, the other devices as long as on the 220
    pub(crate) fn open_saving_490(&self, r: &Regs) -> i32 {
        if r.ccr & 1 != 0 {
            return 0;
        }
        let dev = self.cur.and_then(|ci| self.path_dev(ci, r.d[0]));
        // 2 to 6 lines less than the shares of these
        if self.cart.is_some() {
            return match dev {
                Some(Dev::Cd { .. }) => 11,
                Some(Dev::CdRaw { .. }) => 11,
                Some(Dev::Ap) => 15,
                Some(Dev::Vid) => 21,
                Some(Dev::Ptr) => 20,
                _ => 0,
            };
        }
        match dev {
            Some(Dev::Cd { .. }) => 12,
            Some(Dev::CdRaw { .. }) => 8,
            Some(Dev::Ap) => 13,
            // The first display path takes 249 to 256 lines, it also starts the pointer driver; with the display open already 223 to 227
            Some(Dev::Vid) => if self.io.display_paths() > 1 { 18 } else { -6 },
            // Observed (two opens of the pointer on the 490 against the same ones on the 220)
            Some(Dev::Ptr) => 24,
            _ => 0,
        }
    }

    // Scanlines a call costs in emulated time (typical values, with SS_DC timed per sub-call).
    pub(crate) fn cost_lines(&self, call: u16, func: u16, r: &Regs) -> u32 {
        let cart = self.cart.is_some();
        // A high resolution table (d5 = 1) is filled for both fields, 527 lines for 474 rows and 60 for 282 instructions with a cartridge
        let filled = (r.d[4] & 0xFFFF).min(2048) << (r.d[5] & 1);
        match call {
            // F$SetSys and F$Send from driver code take 2 to 3 lines, a pointer read from there 6 to 8
            0x27 | 0x08 if r.sup => if call == 0x27 && self.in_own_process() { 4 } else { 2 },
            // 7.7 lines
            0x8E if r.d[1] & 0xFFFF == 0x59 && r.sup && cart => 6,
            0x8D if func == 0x59 && r.sup => if self.in_own_process() { 7 } else { 6 },
            // `func` is d1 at the call: a pointer read returns the position in d1
            // A status poll repeats every 9 lines with a cartridge on both boards, every 10 to 11 without.
            0x8D if func == 0x59 => if self.cart.is_some() { 7 } else { 8 },
            0x8D | 0x8E => match r.d[1] & 0xFFFF {
                // Pointer SetStt calls
                // 6 to 7 lines, 5 and 7
                0x59 if cart => 6,
                0x59 => 8,
                0x02 if call == 0x8D => if cart { 4 } else { 6 },
                0x56 => match r.d[2] & 0xFFFF {
                    // 26 lines for 3 instructions, 36 for 140, 40 for 200, 46 for 282, 50 for 350; 21, 31 and 45 for 3, 140 and 350 with a cartridge
                    0x00 if cart => 19 + (filled * 69) / 1000,
                    0x00 => 23 + (filled * 75) / 1000,
                    // Function 1 takes 8 lines, function 5 24
                    // 3 to 6 lines less than the rule without one
                    0x02 if cart => 5,
                    0x01 | 0x02 => 8,
                    0x05 => 23,
                    // 28 lines for 2 rows, 188 for 308, 282 for 460, 308 for 522, 335 for 560
                    // 188 to 196 lines for 308 entries, 323 to 330 for 560
                    0x06 if cart => 22 + (filled * 536) / 1000,
                    0x06 => 26 + (filled * 550) / 1000,
                    // 10 lines from call to call
                    0x03 => 9,
                    0x12 | 0x0E => 8,
                    // 10 lines with a cartridge
                    0x0D if cart => 9,
                    // 8 and 14 lines for functions 9 and 0x0B with a cartridge
                    0x0B => if cart { 14 } else { 16 },
                    0x09 if cart => 7,
                    // 12 lines for a table no plane shows, 9 with a cartridge; a shown one takes more (ucm.rs)
                    0x0C => if cart { 8 } else { 11 },
                    // 2 lines less with a cartridge
                    0x07 if cart => 8,
                    0x07 | 0x09 => 10,
                    0x13 => if cart { 7 } else { 9 },
                    // DC_WrFI 11 lines, DC_WrLI 13, sub 0x11 9
                    // 9 lines from call to call for 0x04
                    0x04 => if cart { 7 } else { 10 },
                    0x0A => if cart { 10 } else { 13 },
                    0x11 => if cart { 6 } else { 8 },
                    // 14 lines for one word, 34 for 144, 37 for 160, 44 to 48 for 240
                    // DC_PRdLCT takes time by the words it reads
                    0x1B => 2 + ((r.d[6] & 0xFFFF) * (r.d[7] & 0xFFFF).clamp(1, 8)).min(0x1000) * 87 / 1000,
                    // DC_PWrLCT takes time by its rows and by its words
                    0x1C => {
                        let rows = (r.d[6] & 0xFFFF).min(0x800);
                        let words = rows * (r.d[7] & 0xFFFF).clamp(1, 8);
                        if cart { 8 + (rows * 88 + words * 57) / 1000 } else { 13 + (rows * 68 + words * 76) / 1000 }
                    }
                    // 10 lines for one word, 12 for 8, 315 for 560 lines of 8 columns
                    0x08 if cart => {
                        let rows = (r.d[6] & 0xFFFF).min(0x800);
                        (12_800 + rows * 67 + rows * (r.d[7] & 0xFFFF).clamp(1, 8) * 59) / 1000 - if rows < 2 { 2 } else { 0 }
                    }
                    0x08 => 9 + ((r.d[6] & 0xFFFF) * (r.d[7] & 0xFFFF).clamp(1, 8)).min(0x4000) * 10 / 146,
                    // 12 lines and 0.06 per table entry; 160 for 308 rows of 8, 233 for 460, 243 for 480, 280 for 562, 213 for 476 rows of 7
                    0x10 => {
                        let rows = (r.d[6] & 0xFFFF).min(0x800);
                        11 + (rows * if cart { 98 } else { 115 } + rows * (r.d[7] & 0xFFFF).clamp(1, 8) * 46) / 1000
                    }
                    _ => 11,
                },
                // 68 to 69 lines for 1 and for 18 groups of 128 bytes, 157 for 72, 1,206 to 1,566 for 810; 58 to 67 for 1 with a cartridge
                // 55 to 59 lines
                0x3B if call == 0x8E && r.d[2] & 0xFFFF == 0 && cart && r.d[4] == 18 => 54,
                0x3B if call == 0x8E && r.d[2] & 0xFFFF == 0 && cart => (37 + r.d[4].min(0x400) * 185 / 100).max(63),
                // closing a sound map gives back two blocks of memory
                0x3B if call == 0x8E && r.d[2] & 0xFFFF == 4 && r.ccr & 1 == 0 => if cart { 22 } else { 29 },
                0x3B if call == 0x8D && cart => 6,
                // By whole sectors of 18 groups, 68 lines for one, 91 for two, 124 for three, 210 for six
                0x3B if call == 0x8E && r.d[2] & 0xFFFF == 0 => (37 + r.d[4].clamp(1, 0x400).div_ceil(18) * 18 * 1585 / 1000).max(67),
                // SS_DM create takes 78 lines plus 8.6 lines per KB, interrupts included, of the size in d6, the driver clears the bitmap it allocates
                // closing a drawmap gives back four blocks of memory; the time with a cartridge is inferred
                0x51 if call == 0x8E && r.d[2] & 0xFFFF == 0x0C && r.ccr & 1 == 0 => if cart { 34 } else { 46 },
                0x51 if call == 0x8E && r.d[2] & 0xFFFF == 0 => 78 + (r.d[6] as u64 * 843 / 100_000).min(4000) as u32,
                // SM_Out 26 lines
                // 19 while another map plays
                0x3B if call == 0x8E && r.d[2] & 0xFFFF == 1 && self.ucm.map_pending.is_some() => if self.ucm.map_out.as_ref().is_some_and(|m| m.queued) { 27 } else { 18 },
                0x3B if call == 0x8E && r.d[2] & 0xFFFF == 1 && cart && r.d[4] == 0 => 16,
                0x3B if call == 0x8E && r.d[2] & 0xFFFF == 1 => 25,
                // 5.5 lines from call to call
                0x05 => if cart { 5 } else { 6 },
                // SetStt 0x32 takes 41 to 43 lines
                0x32 if call == 0x8E => 39,
                // GetStt 0x43 takes 19 to 24 lines
                0x43 if call == 0x8D => if cart { 18 } else { 21 },
                // observed (test title): SetStt 0x30 takes 40 to 43 lines
                0x30 if call == 0x8E => 41,
                // SetStt 0x36 takes 226 to 230 lines
                0x36 if call == 0x8E => 226,
                // The error 0x0600 comes back 1 to 2 lines sooner than a write
                0x0600 if func == 0x56 => 7,
                // 17 to 18 lines with no play to end, 28 to 29 with one, 11 for a path that takes none; 9 with a cartridge
                0x31 => if cart { 11 } else { 17 },
                0x060A if func == 0x31 && !cart => 10,
                // 6 lines with a cartridge
                0x51 => if cart { 5 } else { 7 },
                // 9.7 lines from call to call
                // 7 lines with a cartridge
                0x52 if call == 0x8E => match (cart, r.d[2] & 0xFFFF == 3) { (true, false) => 6, (false, true) => 11, _ => 9 },
                // 8.5 lines per 0x3D and 14.5 per 0x2D with a cartridge
                0x3D if cart && call == 0x8E => 7,
                // 12 to 14 lines
                0x2D => if cart { 11 } else { 15 },
                _ => 8,
            },
            // 3.8 and 4.1 lines with a cartridge
            // 8 to 10 lines
            0x53 if !r.sup && (func & 0x7FFF == 2 || cart && func & 0x7FFF == 0) => 7,
            0x53 | 0x57 if cart => 2,
            // 11 lines, 5 for an unlink
            0x53 if !r.sup && func & 0x7FFF == 0 => 9,
            // About 1 line more than 3
            0x53 if !r.sup && matches!(func & 0x7FFF, 4 | 6 | 8) => 4,
            0x53 => 3,
            // 29 to 31 lines from a title, in system state 16 to 20 to set an alarm and 10 to 12 to delete one
            0x56 => match (r.sup, func, cart) {
                (false, 0, true) => if r.ccr & 1 != 0 { 4 } else { 8 },
                (false, 0, false) => if r.ccr & 1 != 0 { 5 } else { 11 },
                (false, _, true) => 23,
                (false, ..) => 28,
                (true, 0, _) => 10,
                _ => 17,
            },
            0x27 if cart => 2,
            0x57 | 0x08 | 0x27 | 0x15 | 0x82 => 3,
            0x09 => if cart { 2 } else { 4 },
            // 5 to 6 lines
            0x29 if r.ccr & 1 != 0 => 4,
            // 6 to 7 lines and 9 to 10
            0x29 if r.sup && cart => 5,
            0x28 | 0x5C if r.sup && cart => 9,
            // 8 to 9 and 9 to 10 lines when the program's own pool serves them, 14 and 19 otherwise
            // 6 to 7 lines and 8
            0x28 | 0x5C if self.pooled => if cart { 6 } else { 8 },
            0x29 if self.pooled => if cart { 7 } else { 9 },
            // These take fewer lines with a cartridge
            0x28 => if cart { 11 } else { 14 },
            0x29 => if cart { 14 } else { 18 },
            // 14 to 15 lines, 11 with one
            0x5C => if cart { 10 } else { 13 },
            0x88 => if cart { 4 } else { 6 },
            0x0C => 3,
            0x84 => self.open_lines(r),
            // 3 lines
            0x8F if r.ccr & 1 != 0 => 2,
            0x8F if self.close_shared => 5,
            // Median 45, with a cartridge 35
            0x8F => if cart { 34 } else { 44 },
            // 193 to 197 lines on the 490, 216 to 221 on the 220 (io.rs adds the difference)
            // 33 lines less with a cartridge, 176 to 183 on the 220
            0x86 => if cart { 155 } else { 192 },
            0x25 => 25,
            // the rest of a line read's time is in io_read; at the end of the file it takes 7 to 10 lines
            0x8B => 6,
            // 34 and 36 lines less
            // a create of a name that exists makes no file; the time with a cartridge is inferred
            0x83 if r.ccr & 1 != 0 => if cart { 166 } else { 193 },
            0x83 => if cart { 219 } else { 254 },
            // 166 lines
            0x87 => if cart { 163 } else { 191 },
            0x8A => 6,
            // 57 to 86 lines, and 15 for an unlink that leaves the module or 41 for one that removes it
            0x00 => if cart { 42 } else { 51 },
            // 8 to 9 lines
            // the rest is in f_unlink
            0x02 => 4,
            // 97 lines with a cartridge and 107 without, 25 for a detach
            0x80 => if cart { 66 } else { 106 },
            // 20 to 25 lines from call to call, 28 with 24
            0x81 if cart => 20,
            0x81 => 24,
            // 43 lines for 0x800 bytes, 17 to 18 for 0x400 with a cartridge
            0x18 if cart => 1 + (r.d[1] & 0xFFFF).min(0x800) * 15 / 1000,
            0x18 => 1 + (r.d[1] & 0xFFFF).min(0x800) * 20 / 1000,
            // 3 to 4 lines
            0x32 => 3,
            0x1D => 75,
            0x19 => 7,
            0x01 => 0,
            // the child's slice, wait or exit ends it before (fork_returns)
            0x03 if r.ccr & 1 == 0 && self.forking.is_none() => 0,
            0x03 if r.ccr & 1 == 0 => 2000,
            0x03 => 584,
            _ => 0,
        }
    }

    // The ready process with the highest priority, ties in round-robin order from `start`; with `above` only a process of higher priority counts.
    pub fn best_ready(&self, start: usize, above: Option<u16>) -> Option<usize> {
        let n = self.procs.len();
        if self.busy.is_some_and(|b| self.procs[b].as_ref().is_some_and(|p| matches!(p.state, State::Delay(_)))) {
            return None;
        }
        // The interrupt context goes before every process (a title's own system process may run at priority 65535).
        if above.is_none() && self.procs.get(crate::sysstate::SYS_PID).and_then(|p| p.as_ref()).is_some_and(|p| p.state == State::Ready) {
            return Some(crate::sysstate::SYS_PID);
        }
        // A program inside a driver's code keeps the CPU between the driver's calls (OS-9 Technical Manual: system state is not preempted); no other process runs inside its open of /mv
        if let Some(i) = self.procs.iter().position(|p| p.as_ref().is_some_and(|p| p.state == State::Ready && p.regs.sup && !p.sysnum && !p.nest.is_empty())) {
            return Some(i).filter(|_| above.is_none());
        }
        let mut best: Option<(u16, usize)> = None;
        for k in 0..n {
            let i = (start + k) % n;
            if let Some(p) = &self.procs[i] {
                if p.state == State::Ready && above.is_none_or(|a| p.prio > a) && best.is_none_or(|b| p.prio > b.0) {
                    best = Some((p.prio, i));
                }
            }
        }
        best.map(|b| b.1)
    }

    // A process that the display interrupt wakes 2.05 to 2.75 lines after a tick's edge runs after the next edge, or after a disc sector's interrupt; until then the computing title keeps the CPU
    fn tick_holds_wake(&self, h: &dyn Host) -> Option<usize> {
        self.video_held.filter(|_| self.tick_holds_signal(h).is_some_and(|due| h.cycles() < due))
    }

    // Picks the next ready process or parks the CPU.
    pub fn schedule(&mut self, h: &mut dyn Host) {
        let start = self.cur.map_or(0, |c| c + 1);
        let next = self.best_ready(start, None);
        let next = match self.tick_holds_wake(h) {
            Some(c) if next.is_some_and(|n| n != crate::sysstate::SYS_PID) => Some(c).filter(|&c| self.procs[c].as_ref().is_some_and(|p| p.state == State::Ready)),
            _ => next,
        };
        if let Some(i) = next {
            self.stolen = None;
            self.cur = Some(i);
            self.runs(h, i);
            // A call's return does not start a new time slice
            if self.busy != Some(i) {
                self.slice_end = self.tick(h) + SLICE_TICKS;
            }
            let regs = self.procs[i].as_ref().unwrap().regs;
            load_regs(h, &regs);
            self.try_deliver(h, i);
            return;
        }
        self.cur = None;
        h.set_sr(0x2700);
        h.set_stopped(false);
        h.set_a(7, SSP_INIT);
        h.set_pc(self.idle_pc);
    }

    // Notes when a process goes on after a wait or after another process.
    fn runs(&mut self, h: &dyn Host, i: usize) {
        if self.ran.0 != i && i != crate::sysstate::SYS_PID {
            self.ran = (i, h.cycles());
        }
    }

    // The new program runs first when a second clock tick since the parent's last wait comes before it starts, `start` lines after the call; else the parent goes on
    // A tick inside the kernel's own F$Mem call, 11 lines of a fork, is lost and the parent goes on as well; the call times here are not exact enough for that
    pub(crate) fn child_first(&self, h: &dyn Host, start: u64) -> bool {
        self.tick_at(h, h.cycles() + start * h.cycles_per_line() as u64) >= self.tick_at(h, self.ran.1) + SLICE_TICKS
    }

    // Moves the CPU to `j`, keeping the running context of the current process.
    fn switch_to(&mut self, h: &mut dyn Host, j: usize) {
        if let Some(c) = self.cur {
            let live = save_regs(h);
            self.procs[c].as_mut().unwrap().regs = live;
        }
        self.cur = Some(j);
        self.runs(h, j);
        self.slice_end = self.tick(h) + SLICE_TICKS;
        let regs = self.procs[j].as_ref().unwrap().regs;
        load_regs(h, &regs);
        self.try_deliver(h, j);
    }

    // The interrupted d0 to a7, status word, program counter and a frame word lie on the title's own stack, 72 bytes
    fn push_signal_frame(h: &mut dyn Host, f: &Regs) -> u32 {
        let sp = f.a[7].wrapping_sub(SIGNAL_FRAME_BYTES);
        for (i, v) in f.d.iter().chain(f.a.iter()).enumerate() {
            h.write_u32(sp + 4 * i as u32, *v);
        }
        h.write_u16(sp + 64, f.ccr as u16);
        h.write_u32(sp + 66, f.pc);
        h.write_u16(sp + 70, SIGNAL_FRAME_WORD);
        sp
    }

    // Sets up an intercept frame when a signal is pending and unmasked.
    pub fn try_deliver(&mut self, h: &mut dyn Host, ci: usize) {
        let Some(p) = self.procs[ci].as_mut() else { return };
        if p.mask != 0 || p.pending.is_empty() || !p.nest.is_empty() {
            return;
        }
        let Some((routine, data)) = p.icpt else { return };
        let live = self.cur == Some(ci);
        // a user process caught in system state (vector glue) gets its signal at the next scanline, in user state
        if live && !p.sysnum && h.sr() & 0x2000 != 0 {
            return;
        }
        let mut regs = if live { save_regs(h) } else { p.regs };
        let sig = p.pending.pop_front().unwrap();
        let p = self.procs[ci].as_mut().unwrap();
        p.frames.push(regs);
        // F$SigMask 0 in a handler lets the next signal in at once; the mask is one higher during a handler
        p.mask = 1;
        regs.d[1] = sig as u32; // d1 holds the signal value as a clean long
        regs.a[6] = data;
        // d2 is clear when a handler starts
        regs.d[2] = 0;
        if !p.sysnum && !regs.sup {
            regs.a[7] = Self::push_signal_frame(h, p.frames.last().unwrap());
        }
        regs.pc = routine;
        p.regs = regs;
        if live {
            load_regs(h, &regs);
        }
    }

    pub fn send_signal(&mut self, h: &mut dyn Host, pid: u16, sig: u16) {
        self.log(&format!("f={} l={} send pid {} signal {:04X}", h.field() + 1, h.scanline(), pid, sig));
        let tick = self.tick(h);
        let Some(p) = self.procs.get_mut(pid as usize).and_then(|p| p.as_mut()) else { return };
        if sig == 1 {
            match p.state {
                State::Sleep(w) => {
                    p.regs.d[0] = sleep_rest(p.regs.d[0], w.saturating_sub(tick) as u32);
                    p.regs.pc = p.regs.pc.wrapping_add(4);
                    p.state = State::Ready;
                }
                // observed (6,645 endless sleeps on both boards): d0 comes back as it was
                State::SleepForever => {
                    p.regs.pc = p.regs.pc.wrapping_add(4);
                    p.state = State::Ready;
                }
                // A wake-up signal ends F$Wait without a child (d0 and d1 come back zero).
                State::Child => {
                    p.regs.d[0] = 0;
                    p.regs.d[1] = 0;
                    p.regs.pc = p.regs.pc.wrapping_add(4);
                    p.state = State::Ready;
                }
                _ => return,
            }
            // An idle CPU goes to the woken process at once, as no other interrupt may follow (F$Alarm can end F$Wait while the display raises no interrupts).
            if self.cur.is_none() && !self.resume_stolen(h) {
                self.schedule(h);
            }
            return;
        }
        if p.icpt.is_none() {
            return self.kill(h, pid, sig);
        }
        p.pending.push_back(sig);
        self.signal_wake(h, pid as usize);
    }

    // Wakes a sleeping or waiting process for its queued signal.
    fn signal_wake(&mut self, h: &mut dyn Host, i: usize) {
        let tick = self.tick(h);
        let Some(p) = self.procs.get_mut(i).and_then(|p| p.as_mut()) else { return };
        if p.pending.is_empty() {
            return;
        }
        if matches!(p.state, State::Sleep(_) | State::SleepForever) {
            if let State::Sleep(w) = p.state {
                p.regs.d[0] = sleep_rest(p.regs.d[0], w.saturating_sub(tick) as u32);
            }
            p.regs.pc = p.regs.pc.wrapping_add(4);
            p.state = State::Ready;
        }
        let waiting = matches!(self.procs[i].as_ref().unwrap().state, State::Event { .. } | State::Child);
        if waiting && self.procs[i].as_ref().unwrap().mask == 0 {
            let p = self.procs[i].as_mut().unwrap();
            // A signal ends F$Event wait with success and the event value in d1.w.
            if let State::Event { id, .. } = p.state {
                let v = self.events.iter().find(|e| e.id == id).map_or(0, |e| e.value);
                let p = self.procs[i].as_mut().unwrap();
                p.regs.d[1] = (p.regs.d[1] & 0xFFFF_0000) | (v as u32 & 0xFFFF);
                p.regs.pc = p.regs.pc.wrapping_add(4);
            }
            let p = self.procs[i].as_mut().unwrap();
            p.state = State::Ready;
            self.try_deliver(h, i);
            if self.cur.is_none() {
                self.schedule(h);
            }
            return;
        }
        if self.cur == Some(i) {
            self.try_deliver(h, i);
        } else if self.cur.is_none() && self.procs[i].as_ref().unwrap().state == State::Ready {
            self.schedule(h);
        }
    }

    fn kill(&mut self, h: &mut dyn Host, pid: u16, status: u16) {
        self.exit_proc(h, pid as usize, status);
    }

    // Per-scanline work: timers, video interrupt, plays, wake-ups.
    pub fn on_scanline(&mut self, h: &mut dyn Host) {
        if !self.started {
            self.try_start(h);
        }
        if !self.fault_logged && self.debug && h.pc() == self.idle_pc + 6 {
            self.fault_logged = true;
            let sp = h.a(7);
            let w: Vec<String> = (0..8).map(|i| format!("{:04X}", h.read_u16(sp + i * 2))).collect();
            self.log(&format!("fault in process {:?}: stack {}", self.cur, w.join(" ")));
        }
        if h.take_video_irq() {
            self.video_pending = true;
        }
        // a user process caught in system state (vector glue) is not interrupted by the video hook until the next scanline
        let in_glue = h.sr() & 0x2000 != 0 && self.cur.and_then(|c| self.procs[c].as_ref()).is_some_and(|p| !p.sysnum);
        if self.video_pending && !in_glue && self.video_due.is_none() {
            self.video_pending = false;
            self.video_isr_start(h);
        }
        // The driver runs again 5 to 8 lines after the first run, a call takes 6 lines more
        if self.video_pending && !in_glue && self.video_due.is_some() && h.cycles() >= self.video_at + VIDEO_AGAIN_LINES * h.cycles_per_line() as u64 {
            self.video_pending = false;
            let cycles = VIDEO_AGAIN_LINES * h.cycles_per_line() as u64;
            self.extend_call(h, VIDEO_AGAIN_LINES);
            self.steal_cycles(h, cycles);
        }
        if self.video_due.is_some_and(|d| h.cycles() >= d) && !self.alarm_runs {
            self.video_due = None;
            self.video_irq(h);
        }
        if h.scanline() == 0 {
            self.field_start(h);
        }
        if self.globals != 0 {
            h.write_u32(self.globals + GLOBAL_TICK, self.tick_count(h) as u32);
        }
        if let Some(c) = self.cur {
            if self.procs[c].as_ref().is_some_and(|p| !p.pending.is_empty()) {
                self.try_deliver(h, c);
            }
        }
        if self.tick_count(h) != self.last_tick {
            self.tick_in_call(h);
        }
        self.run_plays(h);
        self.run_cdda(h);
        self.run_map_out(h);
        let last_alarm = self.alarm_until;
        self.run_alarms(h);
        self.run_irqs(h);
        self.run_sig_due(h);
        self.run_interlace(h);
        let now = h.cycles();
        let tick = self.tick(h);
        let mut wake_lines = if self.cart.is_some() { SLEEP_WAKE_LINES - 1 } else { SLEEP_WAKE_LINES - h.mono4() as u64 };
        // A sleep that ends at the tick of a system alarm ends 9 lines later on the 220 and 10 on the 490
        if self.cart.is_none() && self.alarm_until != last_alarm {
            wake_lines += SLEEP_ALARM_LINES + h.mono4() as u64;
        }
        let mut woke = false;
        for (i, p) in self.procs.iter_mut().enumerate().filter_map(|(i, p)| p.as_mut().map(|p| (i, p))) {
            match p.state {
                State::Delay(t) | State::Disc(t) if now >= t && p.drive.is_some() => {
                    let (wait, rest) = p.drive.take().unwrap_or_default();
                    // The title's system process, held back by the open, goes on when the open sleeps for the drive
                    if wait > 0 && self.busy == Some(i) {
                        self.busy = None;
                        woke = true;
                    }
                    p.state = if wait > 0 { State::Disc(t + wait) } else { State::Delay(t + rest) };
                    p.drive = (wait > 0).then_some((0, rest));
                }
                State::Delay(t) | State::Disc(t) if now >= t => {
                    p.late += ((now - t) % h.cycles_per_line() as u64) as i64;
                    p.state = State::Ready;
                    woke = true;
                }
                State::Sleep(t) if tick >= t => {
                    p.regs.d[0] = 0;
                    p.regs.pc = p.regs.pc.wrapping_add(4);
                    p.state = if self.cost { State::Delay(now + wake_lines * h.cycles_per_line() as u64) } else { State::Ready };
                    woke = true;
                }
                State::Until(t) if now >= t => {
                    p.regs.pc = p.regs.pc.wrapping_add(4);
                    p.state = State::Ready;
                    woke = true;
                }
                State::Video(f) if h.field() >= f => {
                    p.regs.pc = p.regs.pc.wrapping_add(4);
                    p.state = State::Ready;
                    woke = true;
                }
                _ => {}
            }
        }
        if woke && self.cur.is_none() && !self.resume_stolen(h) {
            self.schedule(h);
        }
        // The clock interrupt comes where the tick counter steps
        let count = self.tick_count(h);
        self.charge_interrupts(h, count);
        self.time_slice(h, tick);
    }

    // A ready process of higher priority takes the CPU at once; one of equal priority gets it when the running one has used its slice.
    fn time_slice(&mut self, h: &mut dyn Host, tick: u64) {
        let Some(c) = self.cur else { return };
        if c == crate::sysstate::SYS_PID || h.sr() & 0x2000 != 0 {
            return;
        }
        if self.tick_holds_wake(h).is_some() {
            return;
        }
        let prio = self.procs[c].as_ref().unwrap().prio;
        if let Some(j) = self.best_ready(c + 1, Some(prio)) {
            self.log(&format!("f={} preempt: {c} -> {j}", h.field() + 1));
            return self.switch_to(h, j);
        }
        if tick < self.slice_end {
            return;
        }
        self.slice_end = tick + SLICE_TICKS;
        self.fork_returns(h, c, 0);
        if let Some(j) = self.best_ready(c + 1, None) {
            if j != c && j != crate::sysstate::SYS_PID {
                self.log(&format!("f={} slice: {c} -> {j}", h.field() + 1));
                self.switch_to(h, j);
            }
        }
    }

    // The clock and disc interrupt routines take their lines from the running process, in either state.
    fn charge_interrupts(&mut self, h: &mut dyn Host, tick: u64) {
        let tenths = match () {
            _ if tick == self.last_tick => 0,
            _ if self.sys_runs() || self.cart.is_none() && !self.alarm_runs && self.cur == Some(crate::sysstate::SYS_PID) => self.sys_tick_tenths(),
            _ if self.cart.is_some() => Self::whole_lines(h, TICK_ISR_TENTHS_CART) * 10,
            _ if !h.mono4() && h.scanline() + 4 <= Self::blank_lines(h) => Self::whole_lines(h, TICK_ISR_BLANK_TENTHS) * 10,
            _ => Self::whole_lines(h, TICK_ISR_TENTHS) * 10,
        };
        let line = h.cycles_per_line() as u64;
        // The tick's time was measured with the alarm's in it, so its mean comes off each tick; the cartridge's was measured without
        let new_tick = tick != self.last_tick;
        let alarm = if new_tick { self.disc_alarm_tenths(h, tick) } else { 0 };
        let mean = if new_tick && !self.sys_runs() && self.cart.is_none() { self.disc_alarm_run(h) * line / 10 / DISC_ALARM_TICKS } else { 0 };
        self.last_tick = tick;
        self.steal_cycles(h, ((tenths + alarm) * line / 10).saturating_sub(mean));
    }

    // The clock interrupt lengthens a call it lands in; the costs of long calls (loads, disc reads) include their ticks.
    pub(crate) fn tick_in_call(&mut self, h: &mut dyn Host) {
        if self.cost && self.video_due.is_some() && self.has_hook(h) && self.hook_wakes() {
            self.video_due = self.video_due.map(|d| d + HOOK_TICK_LINES * h.cycles_per_line() as u64);
        }
        if self.cur.is_some() || !self.cost {
            return;
        }
        let alarm = self.disc_alarm_tenths(h, self.tick_count(h));
        let (add, last) = ((self.sys_tick_tenths() + alarm) * h.cycles_per_line() as u64 / 10, h.cycles() + TICK_CYCLES);
        for p in self.procs.iter_mut().flatten() {
            if let State::Delay(t) = &mut p.state {
                if *t < last {
                    *t += add;
                }
            }
        }
    }

    // The run of the disc driver's cyclic alarm, on top of the tick it starts at.
    fn disc_alarm_tenths(&self, h: &dyn Host, tick: u64) -> u64 {
        if tick % DISC_ALARM_TICKS == self.disc_alarm {
            self.disc_alarm_run(h)
        } else {
            0
        }
    }

    fn disc_alarm_run(&self, h: &dyn Host) -> u64 {
        DISC_ALARM_TENTHS[h.mono4() as usize + 2 * self.cart.is_some() as usize]
    }

    // A disc driver started again sets the alarm anew
    pub(crate) fn restart_disc_alarm(&mut self, h: &dyn Host) {
        let lines = if self.cart.is_some() { 130 } else { 160 };
        let set = h.cycles() + lines * h.cycles_per_line() as u64;
        self.disc_alarm = set.saturating_sub(self.boot_tick) / Self::tick_cycles(h) % DISC_ALARM_TICKS;
    }

    fn sys_tick_tenths(&self) -> u64 {
        if self.cart.is_some() { SYS_TICK_TENTHS_CART } else { SYS_TICK_TENTHS }
    }

    // A title's own system process is running and not waiting.
    // In the title's own system process F$SetSys takes 5 lines and a pointer read 8, a line less in the vertical blank; in its interrupt routine F$SetSys takes 2
    fn in_own_process(&self) -> bool {
        self.cart.is_none() && self.cur.is_some_and(|c| c != crate::sysstate::SYS_PID && self.procs[c].as_ref().is_some_and(|p| p.sysnum && p.nest.is_empty()))
    }

    fn sys_runs(&self) -> bool {
        self.cur.is_some_and(|c| c != crate::sysstate::SYS_PID && self.procs[c].as_ref().is_some_and(|p| p.sysnum && p.state == State::Ready))
    }

    // Lines of an interrupt routine: from the running program, or from the call it lands in.
    pub(crate) fn interrupt_lines(&mut self, h: &mut dyn Host, lines: u64) {
        let cycles = lines * h.cycles_per_line() as u64;
        if self.cur.is_none() {
            self.extend_delays_cycles(cycles);
        } else {
            self.steal_cycles(h, cycles);
        }
    }

    fn steal_cycles(&mut self, h: &mut dyn Host, cycles: u64) {
        let Some(c) = self.cur else { return };
        if cycles == 0 || !self.cost || self.procs[c].as_ref().is_none_or(|p| p.state != State::Ready) {
            return;
        }
        let live = save_regs(h);
        let p = self.procs[c].as_mut().unwrap();
        p.regs = live;
        p.state = State::Delay(p.pay_back(h.cycles(), cycles));
        self.busy = Some(c);
        self.schedule(h);
        self.stolen = Some(c);
    }

    // The kernel's own part of a cartridge interrupt, taken from the program it stopped; the time to a signal's handler includes it, a masked signal waits on.
    pub(crate) fn guest_irq_time(&mut self, h: &mut dyn Host) {
        if self.procs.iter().flatten().any(|p| !p.sysnum && p.mask == 0 && !p.pending.is_empty()) {
            return;
        }
        let tenths = if self.plays.is_empty() { GUEST_IRQ_MEMORY_TENTHS } else { GUEST_IRQ_TENTHS };
        let cycles = tenths * h.cycles_per_line() as u64 / 10;
        self.steal_cycles(h, cycles);
    }

    // The computing title whose handler waits to start after an interrupt, and when it does.
    fn handler_waits(&self, h: &mut dyn Host) -> Option<(usize, u64)> {
        self.procs.iter().enumerate().find_map(|(i, p)| match p.as_ref() {
            Some(p) if self.cost && !p.sysnum && !p.regs.sup && p.icpt.is_some() && p.mask == 0 && p.nest.is_empty() && !p.pending.is_empty() && h.read_u16(p.regs.pc.wrapping_sub(4)) & 0xFFF0 != 0x4E40 => match p.state {
                State::Delay(t) => Some((i, t)),
                _ => None,
            },
            _ => None,
        })
    }

    // The same for a short call the interrupt landed in: it returns that much later, the routine ran while its time went on.
    pub(crate) fn guest_irq_in_call(&mut self, h: &mut dyn Host, prev: Option<usize>) {
        let (now, line) = (h.cycles(), h.cycles_per_line() as u64);
        if let Some((i, t)) = self.handler_waits(h) {
            self.procs[i].as_mut().unwrap().state = State::Delay(t.max(now + GUEST_IRQ_TENTHS * line / 10));
        }
        // a call whose time ran out while the routine ran
        let ended = |p: &Proc| prev.is_none() && !p.sysnum && p.state == State::Ready && (p.mask != 0 || p.pending.is_empty());
        if let Some(i) = self.procs.iter().position(|p| p.as_ref().is_some_and(ended)).filter(|&i| self.cost && self.busy.is_none_or(|b| b == i)) {
            let tenths = if self.stolen == Some(i) { GUEST_IRQ_AGAIN_TENTHS } else { GUEST_IRQ_ENDED_TENTHS };
            self.procs[i].as_mut().unwrap().state = State::Delay(now + tenths * line / 10);
            self.busy = Some(i);
            return;
        }
        for p in self.procs.iter_mut().flatten().filter(|p| self.cost && (p.mask != 0 || p.pending.is_empty())) {
            if let State::Delay(t) = &mut p.state {
                if *t < now + GUEST_IRQ_SHORT_LINES * line {
                    *t += GUEST_IRQ_CALL_TENTHS * line / 10;
                }
            }
        }
    }

    // A cartridge interrupt this soon after the display interrupt was held up by it.
    fn after_video(&self, h: &mut dyn Host) -> bool {
        h.cycles().saturating_sub(self.video_at) < GUEST_VIDEO_WINDOW * h.cycles_per_line() as u64
    }

    // A cartridge interrupt routine that sent the title a signal returns: the handler starts a fixed time later.
    pub(crate) fn late_signal(&mut self, h: &mut dyn Host, prev: Option<usize>) -> bool {
        // System state is not preempted (OS-9 Technical Manual); no title call inside another process's system-state call
        if self.busy.is_some_and(|b| self.procs[b].as_ref().is_some_and(|p| (p.sysnum || p.regs.sup) && matches!(p.state, State::Delay(_)))) {
            return false;
        }
        let held = self.video_held.filter(|_| self.after_video(h));
        let free = |i: usize, p: &Proc| p.state == State::Ready || held == Some(i) && matches!(p.state, State::Delay(_));
        let ready = |(i, p): (usize, &Proc)| !p.sysnum && free(i, p) && p.icpt.is_some() && p.mask == 0 && p.nest.is_empty() && !p.pending.is_empty();
        let Some(i) = self.procs.iter().enumerate().position(|(i, p)| p.as_ref().is_some_and(|p| ready((i, p)))).filter(|_| self.cost) else { return false };
        let lines = if self.after_video(h) || h.mono4() { GUEST_SIGNAL_LINES } else { GUEST_SIGNAL_LINES_220 };
        self.procs[i].as_mut().unwrap().state = State::Delay(h.cycles() + lines * h.cycles_per_line() as u64);
        self.busy = Some(i);
        self.schedule(h);
        self.stolen = prev.filter(|&p| p == i);
        true
    }

    // Interrupt time that lands while the CPU is inside a call: the call returns that much later
    fn extend_call(&mut self, h: &mut dyn Host, lines: u64) {
        if self.cur.is_none() {
            self.extend_delays(h, lines);
        }
    }

    fn extend_delays(&mut self, h: &mut dyn Host, lines: u64) {
        self.extend_delays_cycles(lines * h.cycles_per_line() as u64);
    }

    // True while the process is in an F$Load.
    fn in_load(h: &mut dyn Host, p: &Proc) -> bool {
        h.read_u16(p.regs.pc.wrapping_sub(4)) == 0x4E40 && h.read_u16(p.regs.pc.wrapping_sub(2)) == 1
    }

    // A display interrupt or a run of the module's alarm lengthens an F$Load by 3 lines, with a cartridge not at all; load_lines holds the rest
    pub(crate) fn extend_call_or_load(&mut self, h: &mut dyn Host, lines: u64, load: u64) {
        if !self.cost {
            return;
        }
        let load = if self.cart.is_some() { 0 } else { load };
        for p in self.procs.iter_mut().flatten() {
            let n = if Self::in_load(h, p) { load } else { lines };
            if let State::Delay(t) = &mut p.state {
                *t += n * h.cycles_per_line() as u64;
            }
        }
    }

    // The lines a send takes more because the process's queue gets longer than it ever was, with `on_way` signals sent and not yet queued.
    fn deeper_queue(&mut self, pid: u16, on_way: usize) -> u64 {
        let lines = if self.cart.is_some() { QUEUE_ROOM_LINES_CART } else { QUEUE_ROOM_LINES };
        let Some(p) = self.procs.get_mut(pid as usize).and_then(|p| p.as_mut()).filter(|p| p.icpt.is_some()) else { return 0 };
        let depth = p.pending.len() + on_way + 1;
        if depth <= p.sig_room {
            return 0;
        }
        p.sig_room = depth;
        if self.cost { lines } else { 0 }
    }

    // The same for a driver's send, taken from the running program; the process's other signals on the way wait for the end of the interrupt as well.
    pub(crate) fn queue_room(&mut self, h: &mut dyn Host, pid: u16, due: u64) -> u64 {
        let line = h.cycles_per_line() as u64;
        let near = |d: &(u64, u16, u16)| d.1 == pid && d.0.abs_diff(due) < crate::ucm::SIG_LATENCY_LINES * line;
        let on_way = self.ucm.sig_due.iter().filter(|d| near(d)).count();
        let lines = self.deeper_queue(pid, on_way);
        if lines == 0 {
            return 0;
        }
        for d in self.ucm.sig_due.iter_mut().filter(|d| near(d)) {
            d.0 += lines * line;
        }
        if self.cur.is_none() {
            self.extend_delays_cycles(lines * line);
        } else {
            self.steal_cycles(h, lines * line);
        }
        lines
    }

    fn extend_delays_cycles(&mut self, add: u64) {
        if !self.cost {
            return;
        }
        for p in self.procs.iter_mut().flatten() {
            if let State::Delay(t) = &mut p.state {
                *t += add;
            }
        }
    }

    // Whether the disc driver is the player's own and not a later one from a disc.
    fn players_driver(&self) -> bool {
        self.dir.find("cdapdriv").is_none_or(|i| self.dir.entries[i].hdr.attr_rev & 0xFF <= 0x38)
    }

    // With a cartridge the player's own driver signals a copied sector 10 to 11 lines after the sector's edge on the 220, the drivers that Atlantis and The Lost Ride load after 15, the player's without a cartridge after 12 to 13
    pub(crate) fn quick_copy(&self, h: &dyn Host) -> bool {
        self.cart.is_some() && !h.mono4() && self.players_driver()
    }

    // The interrupt of a disc sector takes its time from the running program, a title's system process or the call it lands in.
    pub fn sector_irq(&mut self, h: &mut dyn Host, kind: Sector, signals: usize) {
        let tenths = match kind {
            Sector::Copied if signals > 0 && self.quick_copy(h) => SECTOR_COPIED_TENTHS - 35,
            Sector::Copied => SECTOR_COPIED_TENTHS,
            // 7.8 to 8.2 lines on the 220, 9.7 on the 490; with the sectors at the ROM image's lines 8.1 fits its gaps of 630 and 607 fields to 4 lines
            Sector::Music => if h.mono4() { 97 } else { 81 },
            // Each sector interrupts there, also one of a channel the play does not select, 5.5 lines each
            Sector::Skipped | Sector::Heard if h.mono4() && self.cart.is_none() => SECTOR_HEARD_BLANK_TENTHS,
            Sector::Skipped if signals == 0 => 0,
            // An empty sector takes nothing from a computing title with a cartridge (inferred)
            Sector::Heard if self.cart.is_some() && self.cur.is_some() && signals == 0 => 0,
            _ => SECTOR_HEARD_TENTHS,
        // The second send comes 7 lines after the first, in the same interrupt
        } + match (signals, self.cart.is_some(), h.mono4(), kind) {
            (0, ..) => 0,
            // 7 to 8 lines more on the 220, 6.5 on the 490, 8.5 with a cartridge
            (_, true, ..) => 85,
            (_, _, true, _) => 65,
            (_, _, _, Sector::Copied) => 78,
            _ => 70,
        } + if h.mono4() { 0 } else { signals.saturating_sub(1) as u64 * 70 };
        // A signal that waits for the next tick is seen after a disc sector's interrupt as well, when that comes first
        // A Red Book sector while the display routine still runs lets no held wake through
        let early = kind == Sector::Music && h.cycles() < self.video_at + DISPLAY_ROUTINE_LINES * h.cycles_per_line() as u64;
        if let Some(pid) = self.cur.filter(|_| tenths > 0 && !early).and_then(|c| self.procs[c].as_ref()).map(|p| p.pid) {
            self.release_held_signal(h, pid);
            // The title's system process runs 15 lines after the sector, 7 after its interrupt
            if kind == Sector::Music && self.cart.is_none() && self.video_held.is_some() {
                let due = h.cycles() + (MUSIC_WAKE_LINES * 10 + tenths) * h.cycles_per_line() as u64 / 10;
                for p in self.procs.iter_mut().skip(crate::sysstate::SYS_PID + 1).flatten().filter(|p| p.sysnum && p.state == State::Ready) {
                    p.state = State::Delay(due);
                }
            }
            self.video_held = self.video_held.filter(|_| self.cart.is_some());
        }
        // The part of the time that falls in the vertical blank is 0.76 of what it is in the picture, 0.85 for a sector without signal or copy
        let (at, first) = (h.scanline() as u64 * 10, Self::blank_lines(h) as u64 * 10);
        let before = if at < first { 0 } else { (h.lines_per_field() as u64 * 10).saturating_sub(at) };
        let left = if at < first { first - at } else { first };
        let off = if signals == 0 && kind != Sector::Copied { 15 } else { 24 };
        let saved = if self.cart.is_some() { 0 } else { (tenths.saturating_sub(before) * off).min(left * off * 100 / (100 - off)) };
        let blank = saved > 0;
        let cycles = (tenths * 100 - saved) * h.cycles_per_line() as u64 / 1000;
        if self.cur.is_none() {
            self.extend_delays_cycles(cycles);
            // A Red Book sector in the first lines of the display interrupt delays the title's routine as one just before it does
            if let Some(due) = self.video_due.as_mut().filter(|_| kind == Sector::Music) {
                *due += if h.mono4() { 80 } else { 60 } * h.cycles_per_line() as u64 / 10;
            }
        } else if !blank && tenths == SECTOR_HEARD_TENTHS && self.cart.is_none() && !h.mono4() && !self.sys_runs() {
            let whole = Self::whole_lines(h, SECTOR_HEARD_TENTHS) * h.cycles_per_line() as u64;
            self.steal_cycles(h, whole);
        } else {
            self.steal_cycles(h, cycles);
        }
    }

    // Gives the CPU back to the process an interrupt routine stopped; its time slice goes on.
    fn resume_stolen(&mut self, h: &mut dyn Host) -> bool {
        let Some(c) = self.stolen.filter(|&c| self.busy == Some(c) && self.procs[c].as_ref().is_some_and(|p| p.state == State::Ready)) else { return false };
        self.stolen = None;
        self.cur = Some(c);
        let regs = self.procs[c].as_ref().unwrap().regs;
        load_regs(h, &regs);
        self.try_deliver(h, c);
        true
    }

    // Memory a process requested from the system and never returned is released at its exit and at F$Chain.
    fn release_requests(&mut self, i: usize) {
        let owned: Vec<(usize, u32, u32)> = self.srq_blocks.iter().copied().filter(|b| b.0 == i).collect();
        self.srq_blocks.retain(|b| b.0 != i);
        self.returned.retain(|p| p.0 != i);
        for (_, a, sz) in owned {
            self.mem.free(a, sz);
        }
        for (_, b) in self.pools.extract_if(.., |p| p.0 == i).collect::<Vec<_>>() {
            for (a, sz) in b.free_list() {
                self.mem.free(a, sz);
            }
        }
    }

    // Ends the alarms that match; their blocks go back to general memory.
    pub(crate) fn drop_alarms(&mut self, gone: impl Fn(&Alarm) -> bool) {
        for a in self.alarms.extract_if(.., |a| gone(a)).collect::<Vec<_>>() {
            self.mem.free(a.id, ALARM_BYTES);
        }
    }

    pub(crate) fn run_alarms(&mut self, h: &mut dyn Host) {
        if self.alarms.is_empty() {
            return;
        }
        let tick = self.tick(h);
        if let Some(i) = self.alarms.iter().position(|a| tick >= a.due && a.routine.is_some()) {
            let image = self.alarms[i].routine.unwrap();
            let title = self.cur.filter(|&c| self.procs[c].as_ref().is_some_and(|p| !p.sysnum));
            if self.start_alarm_routine(h, &image) {
                self.alarm_in_display_wait(h);
                self.alarm_held = None;
                self.alarm_until = h.cycles() + ALARM_ROUTINE_LINES_CART * h.cycles_per_line() as u64;
                // a program the display interrupt stopped while it computed loses the time of computing, not of a call
                let computing = self.video_held.filter(|&c| self.cart.is_some() && self.cost && title.is_none() && self.procs[c].as_ref().is_some_and(|p| matches!(p.state, State::Delay(_)) && h.read_u16(p.regs.pc.wrapping_sub(4)) & 0xFFF0 != 0x4E40));
                match title {
                    None if computing.is_some() => self.extend_delays_cycles((ALARM_COMPUTE_LINES_CART * 10 - self.sys_tick_tenths()) * h.cycles_per_line() as u64 / 10),
                    None => self.extend_delays_cycles((if self.cart.is_some() { ALARM_ROUTINE_LINES_CART + h.mono4() as u64 } else { ALARM_ROUTINE_CALL_LINES } * 10 - self.sys_tick_tenths()) * h.cycles_per_line() as u64 / 10),
                    Some(c) if self.cost => {
                        if let Some(p) = self.procs[c].as_mut().filter(|p| p.state == State::Ready) {
                            p.state = State::Delay(h.cycles() + if self.cart.is_some() { ALARM_COMPUTE_LINES_CART } else { Self::whole_lines(h, ALARM_COMPUTE_TENTHS) } * h.cycles_per_line() as u64);
                            if self.busy == Some(c) {
                                self.busy = None;
                            }
                            self.alarm_held = Some(c);
                        }
                    }
                    _ => {}
                }
                let a = &mut self.alarms[i];
                a.due = tick.max(a.due + a.period);
                if a.period == 0 {
                    let id = a.id;
                    self.drop_alarms(|a| a.id == id);
                }
            }
        }
        let due: Vec<(u16, u16)> = self.alarms.iter().filter(|a| tick >= a.due && a.routine.is_none()).map(|a| (a.pid, a.sig)).collect();
        self.drop_alarms(|a| a.routine.is_none() && tick >= a.due && a.period == 0);
        for a in self.alarms.iter_mut().filter(|a| a.routine.is_none() && tick >= a.due) {
            a.due += a.period;
        }
        if self.cost && !due.is_empty() {
            // The call in progress returns 18 lines later, the tick's own time counted apart, and the handler runs on its return
            let line = h.cycles_per_line() as u64;
            let (now, in_call) = (h.cycles(), |p: &&Proc| matches!(p.state, State::Delay(_)));
            self.ucm.sig_due.extend(due.iter().map(|&(pid, sig)| {
                let called = self.procs.get(pid as usize).and_then(|p| p.as_ref()).filter(in_call).is_some();
                let computing = self.cur == Some(pid as usize);
                (now + if called { ALARM_CALL_LINES * 10 } else if computing { ALARM_COMPUTING_TENTHS } else if sig == 1 { ALARM_WAKE_LINES * 10 } else { ALARM_LINES * 10 } * line / 10, pid, sig)
            }));
            if self.cur.is_none() {
                return self.extend_call_or_load(h, ALARM_CALL_LINES, 0);
            }
            return self.steal_cycles(h, ALARM_COMPUTING_TENTHS * line / 10);
        }
        for (pid, sig) in due {
            self.send_signal(h, pid, sig);
        }
    }

    pub(crate) fn video_isr_start(&mut self, h: &mut dyn Host) {
        let due = |k: &Self, pid: u16| match k.procs[pid as usize].as_ref().map(|p| &p.state) {
            Some(&State::Delay(t)) => Some(t),
            _ => None,
        };
        let young: Vec<(usize, Option<u64>)> = (0..self.plays.len()).filter(|&i| self.plays[i].unsent(h)).map(|i| (i, due(self, self.plays[i].pid))).collect();
        self.video_isr_time(h);
        for (i, before) in young {
            // only the growth of a call that was in progress already; a call that begins here holds an absolute time
            if let (Some(before), Some(after)) = (before, due(self, self.plays[i].pid)) {
                self.plays[i].next_due += after.saturating_sub(before);
            }
        }
    }

    // The video driver's interrupt code runs VIDEO_ISR_LINES lines before the waiting process wakes and the running user process does not execute meanwhile
    fn video_isr_time(&mut self, h: &mut dyn Host) {
        self.signal_in_display_wait(h);
        let hook = self.has_hook(h);
        let asked = self.signal_asked(h.cycles(), h.cycles_per_line() as u64);
        let busy_hook = hook && self.hook_wakes();
        let idle = !busy_hook && asked.is_none() && !self.event_waited("line_event", 1);
        let isr = match (idle, self.cart.is_some()) {
            (false, _) => VIDEO_ISR_LINES,
            (true, false) => VIDEO_IDLE_LINES,
            (true, true) => Self::whole_lines(h, if h.mono4() { VIDEO_IDLE_TENTHS_CART_490 } else { VIDEO_IDLE_TENTHS_CART }),
        };
        let due = h.cycles() + isr * h.cycles_per_line() as u64;
        let hold = if !self.cost { 0 } else if idle { GUEST_HOLD_LINES_IDLE } else { GUEST_HOLD_LINES };
        (self.video_at, self.video_hold, self.video_held, self.late_wait) = (h.cycles(), h.cycles() + hold * h.cycles_per_line() as u64, None, None);
        let sys = self.cost && self.sys_runs();
        // A Red Book sector up to 11 lines before the display interrupt delays its routine, by 6 lines at most on the 220 and 8 on the 490
        let music = match self.music_lines(h, h.cycles()).filter(|_| self.cost && hook) {
            Some(s) if h.mono4() => 105u64.saturating_sub(s).min(80),
            Some(s) => 110u64.saturating_sub(s).min(60),
            None => 0,
        };
        self.video_due = Some(h.cycles() + (if hook && (sys || busy_hook) { SYS_HOOK_LINES } else if hook { IDLE_HOOK_LINES } else { VIDEO_WAKE_LINES } * 10 + music) * h.cycles_per_line() as u64 / 10);
        let alarm_left = (self.alarm_until.saturating_sub((ALARM_ROUTINE_LINES_CART - ALARM_ROUTINE_RUN_LINES) * h.cycles_per_line() as u64)).saturating_sub(h.cycles());
        // The title's routine waits for the end of a clock tick that began up to 2 lines before the display interrupt
        let tick_left = (HOOK_TICK_LINES * h.cycles_per_line() as u64).saturating_sub(h.cycles().saturating_sub(self.boot_tick) % Self::tick_cycles(h));
        self.video_due = self.video_due.map(|d| d + if self.cost && busy_hook && alarm_left == 0 { tick_left } else { 0 });
        self.video_due = self.video_due.map(|d| d + if self.cost { alarm_left } else { 0 });
        // A tick just before the display interrupt is not a call; the program loses both times and no more
        if let Some(c) = self.stolen.filter(|_| self.cur.is_none()).or(self.alarm_held.filter(|_| self.cost && alarm_left > 0 && (self.cur.is_none() || self.cur == Some(crate::sysstate::SYS_PID)))) {
            if let Some(State::Delay(t)) = self.procs[c].as_mut().filter(|p| !p.sysnum && !p.regs.sup).map(|p| &mut p.state) {
                *t = (*t).max(h.cycles() + alarm_left) + isr * h.cycles_per_line() as u64;
                self.busy = None;
                self.video_held = Some(c).filter(|_| self.cart.is_some() || self.in_tick(h));
                return;
            }
        }
        let Some(c) = self.cur else {
            // 17 lines more in all with a cartridge, the woken process included
            let wake = if self.cart.is_some() { 0 } else { VIDEO_CALL_WAKE_LINES };
            // 38 to 41 lines more in all, 4 less than each alone
            let shared = if self.cart.is_some() && h.cycles() < self.alarm_until { 4 } else { 0 };
            // 8 lines more once the title has a system process
            let own = if hook && self.cart.is_none() && self.procs.iter().enumerate().any(|(i, p)| i != crate::sysstate::SYS_PID && p.as_ref().is_some_and(|p| p.sysnum)) { 8 } else { 0 };
            self.extend_call_or_load(h, VIDEO_CALL_LINES + own - shared + if !hook && self.event_waited("line_event", 1) { wake } else { 0 }, LOAD_IRQ_LINES);
            // the woken process is ready before the call that held it back returns
            if self.cost && !hook && self.event_waited("line_event", 1) {
                let out = self.video_due.unwrap_or(0);
                for p in self.procs.iter_mut().flatten() {
                    if let State::Delay(t) = &mut p.state {
                        *t = out.max(*t);
                    }
                }
            }
            // The call that the interrupt hit does not return before the title's display signal is out
            if self.cost && (busy_hook || asked.is_some_and(|s| s.2 == 0)) {
                let line = h.cycles_per_line() as u64;
                let out = h.cycles() + (VIDEO_ISR_LINES + 1) * line;
                let armed = asked.is_some_and(|s| s.2 == 0);
                // The handler's first call comes 11 to 13 lines after the call's usual end
                let more = if busy_hook || self.cart.is_some() && !armed { 0 } else if self.cart.is_some() { 4 * line } else { VIDEO_SIGNAL_CALL_LINES * line };
                for p in self.procs.iter_mut().flatten() {
                    if let State::Delay(t) = &mut p.state {
                        *t = out.max(*t + more);
                    }
                }
            }
            return;
        };
        let user = self.procs[c].as_ref().is_some_and(|p| !p.sysnum && p.state == State::Ready) && h.sr() & 0x2000 == 0;
        // A title whose display signal is armed computes no line between the interrupt and the handler
        let early = if !hook && self.cart.is_none() && !h.mono4() && asked.is_some_and(|s| s.2 == 0) { crate::ucm::SIG_LATENCY_LINES - VIDEO_ISR_LINES } else { 0 };
        let signalled = early * h.cycles_per_line() as u64;
        if user {
            let live = save_regs(h);
            let p = self.procs[c].as_mut().unwrap();
            p.regs = live;
            p.state = State::Delay(p.pay_back(h.cycles(), due + signalled - h.cycles()));
            // The wait returns at line 14, one later than without a cartridge, and the program loses half a line more
            p.late -= if busy_hook && self.cart.is_some() { h.cycles_per_line() as i64 * 45 / 100 } else { 0 };
            // 0.87 lines more per field, by how often a title's loop misses a field
            p.late -= if early > 0 { h.cycles_per_line() as i64 * 7 / 8 } else { 0 };
            // the title was computing, not in a call: the woken process does not wait for it
            self.busy = None;
            self.video_held = Some(c).filter(|_| self.cart.is_some() || self.in_tick(h));
            self.schedule(h);
        } else if sys {
            // The title's system process loses the interrupt's time as well, and keeps the CPU
            let due = h.cycles() + SYS_VIDEO_LINES * h.cycles_per_line() as u64;
            let live = save_regs(h);
            let p = self.procs[c].as_mut().unwrap();
            p.regs = live;
            p.state = State::Delay(due);
            self.busy = Some(c);
            self.schedule(h);
        }
    }

    fn video_irq(&mut self, h: &mut dyn Host) {
        self.log(&format!("f={} l={} video irq", h.field() + 1, h.scanline()));
        let mut woke = false;
        for p in self.procs.iter_mut().flatten() {
            if let State::Video(_) = p.state {
                p.regs.pc = p.regs.pc.wrapping_add(4);
                p.state = State::Ready;
                woke = true;
            }
        }
        let hook = self.start_hook(h);
        if !hook && self.pulse_event(h, "line_event", 1) {
            // the process that wakes runs before the interrupt's time is over, the running program still loses all of it
            self.extend_delays(h, VIDEO_ISR_LINES - VIDEO_WAKE_LINES);
        }
        self.ucm_irq(h, if hook && self.hook_wakes() { SYS_HOOK_LINES } else if hook { IDLE_HOOK_LINES } else { VIDEO_WAKE_LINES });
        if woke && self.cur.is_none() {
            self.schedule(h);
        }
    }

    // True when a process waits for this value of the event.
    fn event_waited(&self, name: &str, value: i32) -> bool {
        let Some(e) = self.events.iter().find(|e| e.name == name) else { return false };
        self.procs.iter().flatten().any(|p| matches!(p.state, State::Event { id, min, max } if id == e.id && (min as i32) <= value && value <= max as i32))
    }

    pub fn pulse_event(&mut self, h: &mut dyn Host, name: &str, value: i32) -> bool {
        let Some(e) = self.events.iter().find(|e| e.name == name) else { return false };
        let id = e.id;
        let mut woke = false;
        // A signal already on its way to the process runs its handler first, the wait returns after it
        let armed = self.signal_asked(self.video_at, h.cycles_per_line() as u64).filter(|s| name == "line_event" && s.2 == 0).map(|s| (h.cycles() + (crate::ucm::SIG_LATENCY_LINES - VIDEO_WAKE_LINES) * h.cycles_per_line() as u64, s.0));
        let on_way: Vec<(u64, u16)> = self.ucm.sig_due.iter().map(|d| (d.0, d.1)).chain(armed).filter(|_| self.cost).collect();
        let late = self.late_wait.take_if(|_| name == "line_event");
        for p in self.procs.iter_mut().flatten().filter(|p| Some(p.pid) != late) {
            if let State::Event { id: wid, min, max } = p.state {
                if wid == id && (min as i32) <= value && value <= max as i32 {
                    p.regs.d[1] = (p.regs.d[1] & 0xFFFF_0000) | (value as u32 & 0xFFFF);
                    p.regs.pc = p.regs.pc.wrapping_add(4);
                    let after = on_way.iter().filter(|w| w.1 == p.pid && p.icpt.is_some() && p.mask == 0).map(|w| w.0).max();
                    p.state = after.map_or(State::Ready, State::Delay);
                    woke = true;
                }
            }
        }
        if woke {
            if let Some(e) = self.events.iter_mut().find(|e| e.id == id) {
                e.value = e.value.wrapping_add(e.wait_inc);
            }
        }
        if woke && self.cur.is_none() {
            self.schedule(h);
        }
        woke
    }

    pub fn proc_mut(&mut self, pid: u16) -> Option<&mut Proc> {
        self.procs.get_mut(pid as usize).and_then(|p| p.as_mut())
    }

    // Closes one reference of a path and returns the file manager's blocks when it goes.
    pub fn close_path(&mut self, h: &mut dyn Host, pi: usize) {
        for (a, n) in self.io.close(h, pi) {
            self.mem.free(a, n);
        }
    }

    pub fn cur_pid(&self) -> u16 {
        self.cur.map_or(0, |c| c as u16)
    }

    // --- process creation and exit ---

    pub fn new_pid(&mut self) -> usize {
        for i in 2..self.procs.len() {
            if self.procs[i].is_none() {
                return i;
            }
        }
        self.procs.push(None);
        self.procs.len() - 1
    }

    // Allocates the data area and builds the entry registers (OS-9 Technical Manual figure 2-3).
    pub fn make_regs(&mut self, h: &mut dyn Host, pid: u16, ent: usize, params: &[u8], extra: u32, npaths: u32, prio: u16) -> Result<(Regs, (u32, u32)), u16> {
        let e = &self.dir.entries[ent];
        let total = crate::mem::round(e.hdr.mem.saturating_add(e.hdr.stack).saturating_add(params.len() as u32).saturating_add(extra));
        // With a large module in plane A the data area of the next program lies in plane B, the plane with more free memory
        let first = if self.cart.is_some() { crate::cart::RAM_COLOR } else { 0 };
        let (base, size) = self.mem.alloc_low_user(first, total).or_else(|| self.mem.alloc_low_user(0, total)).ok_or(E_MEMFUL)?;
        // The data area starts zeroed: a flag left by an earlier process at the same address reads as zero in the next process
        for o in 0..size {
            h.write_u8(base + o, 0);
        }
        let top = base + size;
        let p0 = (top - params.len() as u32) & !3;
        for (i, &b) in params.iter().enumerate() {
            h.write_u8(p0 + i as u32, b);
        }
        self.init_data(h, ent, base);
        let e = &self.dir.entries[ent];
        let mut r = Regs::default();
        r.d[0] = pid as u32;
        r.d[2] = prio as u32;
        r.d[3] = npaths;
        r.d[5] = params.len() as u32;
        r.d[6] = size;
        r.a[1] = top;
        r.a[3] = e.addr;
        r.a[5] = p0;
        r.a[7] = p0;
        r.a[6] = base + 0x8000;
        r.pc = e.addr + e.hdr.exec;
        // A module with the supervisor-state attribute (0x20 in the attribute byte) runs in system state (OS-9 Technical Manual, module attributes).
        r.sup = (e.hdr.attr_rev >> 8) & 0x20 != 0;
        Ok((r, (base, size)))
    }

    // Copies the module's initialised data and adjusts its pointers (OS-9 Technical Manual, M$IData and M$IRefs under F$Fork).
    pub fn init_data(&mut self, h: &mut dyn Host, ent: usize, base: u32) {
        let (addr, hdr) = {
            let e = &self.dir.entries[ent];
            (e.addr, e.hdr.clone())
        };
        if hdr.idata != 0 {
            let (dest, n) = (h.read_u32(addr + hdr.idata), h.read_u32(addr + hdr.idata + 4));
            for i in 0..n.min(hdr.size) {
                let b = h.read_u8(addr + hdr.idata + 8 + i);
                h.write_u8(base.wrapping_add(dest).wrapping_add(i), b);
            }
        }
        if hdr.irefs == 0 {
            return;
        }
        let mut at = addr + hdr.irefs;
        for bias in [addr, base] {
            loop {
                let ms = h.read_u16(at) as u32;
                let cnt = h.read_u16(at + 2);
                at += 4;
                // a title may have overwritten the module: its table ends with the module at the latest
                if ms == 0 && cnt == 0 || at >= addr.saturating_add(hdr.size) {
                    break;
                }
                for _ in 0..cnt {
                    let off = (ms << 16) | h.read_u16(at) as u32;
                    at += 2;
                    let v = h.read_u32(base + off).wrapping_add(bias);
                    h.write_u32(base + off, v);
                }
            }
        }
    }

    // F$Exit closes the paths one by one, 5 to 6 lines for one that another process still holds, else the time of its device's last close
    pub(crate) fn exit_path_lines(&self, mono4: bool, paths: &[Option<usize>]) -> u64 {
        use crate::io::Dev;
        let mut left: std::collections::HashMap<usize, u32> = Default::default();
        let mut tenths = 0;
        for &pi in paths.iter().rev().flatten() {
            let Some(p) = self.io.paths.get(pi).and_then(|p| p.as_ref()) else { continue };
            let refs = left.entry(pi).or_insert(p.refs);
            *refs = refs.saturating_sub(1);
            tenths += match p.dev {
                Dev::Guest(_) => 0,
                _ if *refs > 0 => 55,
                Dev::Vid => 760,
                Dev::Cd { .. } | Dev::CdRaw { .. } => 600,
                Dev::Ptr => 520,
                Dev::Ap => 350,
                // two keyboards on the 490, 96 to 108 and 64 to 69 lines
                Dev::Kb => if mono4 { 840 } else { 960 },
                // Inferred for the fmvconf device
                Dev::Nvr { .. } | Dev::NvrFile { .. } => 450,
                Dev::Term | Dev::Serial { .. } | Dev::Pipe { .. } => 55,
            };
        }
        tenths / 10
    }

    // Cartridge paths an F$Exit has closed already, 0 for one that is not issued again.
    pub(crate) fn exit_closed(d2: u32) -> u32 {
        d2.checked_sub(EXIT_MARK).filter(|n| *n <= 32).unwrap_or(0)
    }

    pub fn exit_proc(&mut self, h: &mut dyn Host, i: usize, status: u16) {
        self.ucm.volume_set = false;
        self.fork_returns(h, i, FORK_BLOCK_LINES);
        let Some(p) = self.procs[i].as_mut() else { return };
        let parent = p.parent as usize;
        let (blk, md, paths) = (p.block, p.module, std::mem::take(&mut p.paths));
        let rest = self.srq_blocks.iter().filter(|b| b.0 == i).map(|b| if b.2 == 0x30 { EXIT_LIST_TENTHS } else { EXIT_BLOCK_TENTHS + b.2 as u64 / EXIT_BYTES_A_TENTH }).sum::<u64>() / 10 + self.exit_path_lines(h.mono4(), &paths);
        let guests = std::mem::take(&mut self.extra_lines) as u64;
        // The closes and the memory take 0.7 of the time
        let lines = EXIT_LINES + if self.cart.is_some() { rest * 7 / 10 } else { rest } + guests;
        let Some(p) = self.procs[i].as_mut() else { return };
        p.state = State::Dead(status);
        p.pending.clear();
        for pi in paths.into_iter().flatten() {
            match self.io.paths.get(pi).and_then(|p| p.as_ref()).map(|p| p.dev.clone()) {
                Some(crate::io::Dev::Guest(gp)) => self.gio_drop(h, gp),
                _ => self.close_path(h, pi),
            }
        }
        self.release_handlers(h, i);
        if self.ext.is_some_and(|e| e.owner == i) {
            self.release_ext(h);
        }
        if let Some(k) = self.descs.iter().position(|d| d.0 == i) {
            let d = self.descs.remove(k);
            self.mem.free(d.1, d.2);
        }
        self.drop_alarms(|a| a.pid as usize == i);
        self.plays.retain(|pl| pl.pid as usize != i);
        self.ucm.release_owner(i as u16);
        self.mem.free(blk.0, blk.1);
        self.release_requests(i);
        if let Some(m) = md {
            if let Some(di) = self.dir.find_addr(m) {
                if let Some((a, s)) = self.dir.unlink(di) {
                    self.mem.free(a, s);
                }
                self.sync_dir(h);
            }
        }
        let waiting = self.procs.get(parent).and_then(|p| p.as_ref()).is_some_and(|p| p.state == State::Child);
        if waiting {
            let pp = self.procs[parent].as_mut().unwrap();
            pp.regs.d[0] = (pp.regs.d[0] & 0xFFFF_0000) | i as u32;
            pp.regs.d[1] = status as u32;
            pp.regs.pc = pp.regs.pc.wrapping_add(4);
            pp.state = State::Ready;
            if self.cost {
                pp.state = State::Delay(h.cycles() + lines * h.cycles_per_line() as u64);
                self.busy = Some(parent);
            }
            self.procs[i] = None;
        }
        if self.cur == Some(i) {
            self.cur = None;
        }
        if self.cur.is_none() {
            self.schedule(h);
        }
    }

    // Rewrites the module directory area the system globals point at.
    pub fn sync_dir(&mut self, h: &mut dyn Host) {
        let (base, size) = self.dirblock;
        for i in 0..size / 4 {
            h.write_u32(base + i * 4, 0);
        }
        for (i, e) in self.dir.entries.iter().enumerate().take((size / 16) as usize) {
            h.write_u32(base + i as u32 * 16, e.addr);
            h.write_u32(base + i as u32 * 16 + 4, e.links);
        }
    }

    // A module that finds the directory full gets it moved to a block 16 entries larger, and the old one goes back to general memory.
    fn grow_dir(&mut self, h: &mut dyn Host) {
        let own = crate::layout::module_dir(h.mono4(), self.cart.is_some()).2;
        // names the player's ROM holds as well: a title's copy takes over that entry
        let loaded = self.dir.entries.iter().filter(|e| e.block.is_some() && !["cdapdriv", "ciapdriv", "cio", "math"].contains(&e.hdr.name.as_str())).count() as u32;
        while self.dirblock.1 != 0 && (own + loaded) * 16 > self.dirblock.1 {
            let (old, size) = self.dirblock;
            let Some(new) = self.mem.alloc_user(0, size + 0x100) else { return };
            self.mem.unreserve(old);
            self.mem.free(old, size);
            self.dirblock = new;
            // 50 lines more for the module that gets the directory moved
            self.extra_lines += 50;
            self.sync_globals(h);
        }
    }

    // The first file opened after the disc driver was attached again takes a second block for the path table and keeps it; not on the 490, whose launcher stays.
    pub(crate) fn disc_block(&mut self, mono4: bool) {
        if std::mem::take(&mut self.io.remount) && !mono4 {
            let table = self.io.vol.as_ref().map_or(0, |v| v.path_table);
            self.mem.alloc_user(0, crate::layout::DISC_BLOCK + table);
        }
    }

    // --- the call table ---

    pub(crate) fn call(&mut self, h: &mut dyn Host, ci: usize, call: u16, r: &mut Regs) -> Out {
        self.pooled = false;
        match call {
            0x00 => self.f_link(h, r),
            0x01 => self.f_load(h, ci, r),
            0x02 => self.f_unlink(h, r),
            0x03 => self.f_fork(h, ci, r, false),
            0x04 => self.f_wait(ci, r),
            0x05 => self.f_fork(h, ci, r, true),
            0x06 => {
                // OS-9 Technical Manual (F$Exit closes the process's paths); the cartridge drivers terminate when the player exits with /mv and /ma open; a guest path's Close runs first, the highest path before the others, then F$Exit is issued again
                let guest = self.procs[ci].as_ref().and_then(|p| p.paths.iter().enumerate().rev().find_map(|(k, pi)| {
                    pi.and_then(|pi| match self.io.paths.get(pi).and_then(|x| x.as_ref()).map(|x| &x.dev) {
                        Some(crate::io::Dev::Guest(gp)) => Some((k, *gp)),
                        _ => None,
                    })
                }));
                if let Some((k, gp)) = guest {
                    self.procs[ci].as_mut().unwrap().paths[k] = None;
                    let mut again = *r;
                    again.pc = r.pc.wrapping_sub(4);
                    again.d[2] = EXIT_MARK + Self::exit_closed(r.d[2]) + 1;
                    return self.gio_enter(h, ci, gp, crate::gio::FM_CLOSE, again);
                }
                // the generated cartridge ROM takes longer to close a path than the original one
                let own = if self.dir.find("ocmpeg").is_some() { 0 } else { 44 };
                self.extra_lines = Self::exit_closed(r.d[2]) * (EXIT_CART_LINES[h.mono4() as usize] + own);
                self.exit_proc(h, ci, r.d[1] as u16);
                Out::Switched
            }
            0x07 => self.f_mem(ci, r),
            0x08 => {
                // A signal from the cartridge's interrupt routine lengthens the interrupted call
                if ci == crate::sysstate::SYS_PID {
                    let lines = if self.after_video(h) { GUEST_CALL_LINES_VIDEO } else if h.mono4() { GUEST_CALL_LINES_490 } else { GUEST_CALL_LINES_220 };
                    let room = if r.d[1] as u16 > 1 { self.deeper_queue(r.d[0] as u16, 0) } else { 0 };
                    self.extra_lines += room as u32;
                    // a handler about to start after the routine before is not a call: it starts when this routine is over
                    let waits = self.handler_waits(h);
                    self.extend_delays(h, lines + room);
                    if let Some((i, t)) = waits {
                        self.procs[i].as_mut().unwrap().state = State::Delay(t);
                    }
                }
                let (pid, sig) = (r.d[0] as u16, r.d[1] as u16);
                if pid as usize == ci && sig > 1 {
                    self.procs[ci].as_mut().unwrap().pending.push_back(sig);
                } else {
                    self.send_signal(h, pid, sig);
                }
                Out::Done
            }
            0x09 => {
                let p = self.procs[ci].as_mut().unwrap();
                p.icpt = if r.a[0] == 0 { None } else { Some((r.a[0], r.a[6])) };
                Out::Done
            }
            0x0A => self.f_sleep(h, ci, r),
            // F$SUser: there is one user; F$CCtl: the processor has no cache
            0x1C | 0x5A => Out::Done,
            // F$STrap; the program's routines for its own errors are taken but never run: such an error ends the program
            0x0E => Out::Done,
            0x0C => {
                // F$ID fills the whole of d0 and d2.
                r.d[0] = ci as u32;
                r.d[1] = 0;
                r.d[2] = self.procs[ci].as_ref().unwrap().prio as u32;
                Out::Done
            }
            0x0D => {
                // F$SPrior (OS-9 Technical Manual): the priority is recorded, scheduling stays round robin
                let pid = (r.d[0] & 0xFFFF) as usize;
                match self.procs.get_mut(pid).and_then(|p| p.as_mut()) {
                    Some(p) => {
                        p.prio = r.d[1] as u16;
                        Out::Done
                    }
                    None => Out::Err(0xE0),
                }
            }
            0x10 => self.f_prsnam(h, r),
            0x15 => self.f_time(h, r),
            0x18 => self.f_gprdsc(h, ci, r),
            0x19 => self.f_gblkmp(h, r),
            0x1D => self.f_unload(h, r),
            0x1E => self.f_rte(h, ci, r),
            0x21 => {
                let o = self.f_tlink(h, ci, r);
                // 52 lines for the shared library `cio`, 42 to 45 with a cartridge; a handler of the title pays when its initialisation returns
                let math = r.d[0] & 0xFFFF == 15;
                self.extra_lines += match (matches!(o, Out::Done), self.cart.is_some()) {
                    (false, _) => 0,
                    // binding `math` takes no memory; the time with a cartridge is inferred
                    (true, cart) if math => if cart { 17 } else { 20 },
                    (true, cart) => if cart { 42 } else { 51 },
                };
                o
            }
            0x25 => self.f_datmod(h, r),
            0x27 => self.f_setsys(h, ci, r),
            0x28 => self.f_srqmem(h, ci, r, 0),
            0x29 => self.f_srtmem(ci, r),
            0x2A => self.f_irq(r),
            0x2F => self.f_findpd(h, r),
            0x32 => self.f_ssvc(h, ci, r),
            0x5C => {
                let c = (r.d[1] & 0xFF) as u8;
                let out = self.f_srqmem(h, ci, r, c);
                if matches!(out, Out::Err(_)) {
                    // 173 to 180 lines with a cartridge and 168 to 211 without on the 220, 111 and 131 on the 490
                    self.extra_lines += match (h.mono4(), self.cart.is_some()) {
                        (false, true) => 160,
                        (false, false) => 168,
                        (true, true) => 101,
                        (true, false) => 109,
                    };
                }
                out
            }
            0x53 => self.f_event(h, ci, r),
            0x56 => self.f_alarm(h, ci, r),
            0x57 => {
                let p = self.procs[ci].as_mut().unwrap();
                match r.d[1] as i32 {
                    0 => p.mask = 0,
                    -1 => p.mask = p.mask.saturating_sub(1),
                    _ => p.mask += 1,
                }
                Out::Done
            }
            0x80..=0x8F => self.io_call(h, ci, call, r),
            crate::ext::CALL_DRV_SET => self.vid_driver(h, ci, r, true),
            crate::ext::CALL_DRV_GET => self.vid_driver(h, ci, r, false),
            _ => Out::Err(E_UNKSVC),
        }
    }

    // F$Alarm (OS-9 Technical Manual): A$Delete 0, A$Set 1, A$Cycle 2; the time is in ticks, or in 256ths of a second with bit 31 set. A$Set returns an id, and the signal also ends an F$Wait.
    fn f_alarm(&mut self, h: &mut dyn Host, ci: usize, r: &mut Regs) -> Out {
        match r.d[1] & 0xFFFF {
            0 => {
                let id = r.d[0];
                let sup = r.sup;
                self.drop_alarms(|a| (a.routine.is_some() == sup) && (sup || a.pid as usize == ci) && (id == 0 || a.id == id));
                Out::Done
            }
            f @ (1 | 2) => {
                let t = r.d[3];
                // 16/256 s is 6 ticks: the rest of a tick is dropped
                let ticks = if t & 0x8000_0000 != 0 { (t & 0x7FFF_FFFF) as u64 * 100 / 256 } else { t as u64 }.max(1);
                let Some((id, _)) = self.mem.alloc_user(0, ALARM_BYTES) else { return Out::Err(E_MEMFUL) };
                // a caller in system state names a register image at a0 (d0 to a7, status word, program counter) and gets a call of its routine (OS-9 Technical Manual, F$Alarm in system state)
                let routine = r.sup.then(|| {
                    let mut n = Regs { sup: true, pc: h.read_u32(r.a[0].wrapping_add(0x42)), ..Default::default() };
                    for i in 0..8 {
                        n.d[i] = h.read_u32(r.a[0].wrapping_add(i as u32 * 4));
                        n.a[i] = h.read_u32(r.a[0] + 0x20 + i as u32 * 4);
                    }
                    n.a[6] = self.globals;
                    n
                });
                // the clock is read some way into the call, so an alarm set just before a tick counts from that tick
                let late = match (r.sup, self.cart.is_some()) { (true, _) => 0, (_, true) => 12, _ => 15 };
                self.alarms.push(Alarm { id, pid: ci as u16, sig: r.d[2] as u16, due: self.tick_at(h, h.cycles() + late * h.cycles_per_line() as u64) + ticks, period: if f == 2 { ticks } else { 0 }, routine });
                r.d[0] = id;
                Out::Done
            }
            _ => Out::Err(E_UNKSVC),
        }
    }

    // F$Time (OS-9 Technical Manual): format 0 Gregorian, 1 Julian, 2 and 3 the same with ticks in d3; the time is the battery clock read at boot plus the ticks since the clock started
    pub(crate) fn f_time(&mut self, h: &mut dyn Host, r: &mut Regs) -> Out {
        let t = self.clock.0 * 100 + self.tick_count(h).saturating_sub(self.clock.1);
        let (days, secs) = ((t / 100 / 86_400) as i64, (t / 100 % 86_400) as u32);
        let form = r.d[0] & 0xFFFF;
        if form & 1 == 0 {
            let (y, m, d) = crate::clock::civil_from_days(days);
            (r.d[0], r.d[1]) = ((secs / 3600) << 16 | (secs / 60 % 60) << 8 | secs % 60, (y as u32) << 16 | m << 8 | d);
        } else {
            // 1 January 1995 is Julian day 2449718.
            (r.d[0], r.d[1]) = (secs, (days + 2_440_587) as u32);
        }
        // 1 January 1995, a Sunday, gives 0.
        r.d[2] = ((days + 4).rem_euclid(7)) as u32;
        if form & 2 != 0 {
            r.d[3] = 100 << 16 | (t % 100) as u32;
        }
        Out::Done
    }

    fn f_mem(&mut self, ci: usize, r: &mut Regs) -> Out {
        let p = self.procs[ci].as_ref().unwrap();
        r.d[0] = crate::mem::round(r.d[0]).max(p.block.1);
        r.a[1] = p.block.0 + p.block.1;
        Out::Done
    }

    // F$PrsNam (OS-9 Technical Manual): a0 past an optional "/", d0.b the delimiter, d1 the length set as a whole long, a1 past the name.
    fn f_prsnam(&mut self, h: &mut dyn Host, r: &mut Regs) -> Out {
        let mut a = r.a[0];
        while h.read_u8(a) == b' ' {
            a += 1;
        }
        if h.read_u8(a) == b'/' {
            a += 1;
        }
        let start = a;
        loop {
            let c = h.read_u8(a);
            if !(c.is_ascii_alphanumeric() || c == b'_' || c == b'.' || c == b'$') {
                break;
            }
            a += 1;
        }
        if a == start {
            return Out::Err(0xEB);
        }
        r.d[0] = (r.d[0] & 0xFFFF_FF00) | h.read_u8(a) as u32;
        r.d[1] = a - start;
        r.a[0] = start;
        r.a[1] = a;
        Out::Done
    }

    fn f_sleep(&mut self, h: &mut dyn Host, ci: usize, r: &mut Regs) -> Out {
        // OS-9 F$Sleep: with bit 31 of d0 set the rest counts 256ths of a second; 0x80000001 returns after the 8-line one-tick cost.
        let n = if r.d[0] & 0x8000_0000 != 0 && r.d[0] != 0x8000_0000 { ((r.d[0] & 0x7FFF_FFFF) as u64 * 100).div_ceil(256).clamp(1, u32::MAX as u64) as u32 } else if r.d[0] == 0x8000_0000 { 0 } else { r.d[0] };
        // 5.4 lines a round, and a waiting signal ends only the first
        if n == 1 && r.sup && self.cart.is_some() {
            self.extra_lines += 4;
            r.d[0] = 0;
            return Out::Done;
        }
        let p = self.procs[ci].as_mut().unwrap();
        p.mask = 0;
        if !p.pending.is_empty() {
            return Out::Done;
        }
        if n == 0 {
            return Out::Block(State::SleepForever);
        }
        if n == 1 {
            // Half a line of it is in part_line_tenths
            // A sleep of 1/256 s takes a line more than one of a tick
            self.extra_lines += if r.sup || self.cart.is_some() || r.d[0] != 1 { 8 } else { 7 };
            r.d[0] = 0;
            return Out::Done;
        }
        Out::Block(State::Sleep(self.tick(h) + n as u64 - 1))
    }

    fn f_wait(&mut self, ci: usize, r: &mut Regs) -> Out {
        let me = ci as u16;
        let p = self.procs[ci].as_mut().unwrap();
        p.mask = 0;
        if !p.pending.is_empty() {
            return Out::Done;
        }
        let mut any = false;
        let mut dead = None;
        for (i, p) in self.procs.iter().enumerate() {
            if let Some(p) = p {
                if p.parent == me {
                    any = true;
                    if let State::Dead(st) = p.state {
                        dead = Some((i, st));
                        break;
                    }
                }
            }
        }
        if let Some((i, st)) = dead {
            r.d[0] = (r.d[0] & 0xFFFF_0000) | i as u32;
            r.d[1] = st as u32;
            self.procs[i] = None;
            return Out::Done;
        }
        if !any {
            return Out::Err(E_NOCHLD);
        }
        Out::Block(State::Child)
    }

    pub(crate) fn f_rte(&mut self, h: &mut dyn Host, ci: usize, r: &mut Regs) -> Out {
        let p = self.procs[ci].as_mut().unwrap();
        match p.frames.pop() {
            Some(f) => {
                p.regs = f;
                p.mask = p.mask.saturating_sub(1);
                let _ = r;
                // The title's next call comes 5 to 6 lines after the handler's F$RTE; with a cartridge a line sooner
                if self.cost {
                    // 6.85 lines to the next call, 2 of them the title's own; its time ends inside a line as a call's does
                    let tenths = if self.cart.is_some() { RTE_TENTHS_CART } else if h.mono4() { RTE_TENTHS_490 } else { RTE_TENTHS };
                    // The next handler's end comes 3.8 lines later, 4.6 without this; other calls after a return take the full time
                    let tenths = if self.cart.is_some() && p.mask == 0 && !p.pending.is_empty() { tenths - 8 } else { tenths };
                    p.state = State::Delay(h.cycles() + (tenths * h.cycles_per_line() as u64 / 10).saturating_add_signed(-std::mem::take(&mut p.late)));
                    if p.sysnum {
                        self.busy = Some(ci);
                    }
                    self.schedule(h);
                    return Out::Switched;
                }
                load_regs(h, &f);
                self.try_deliver(h, ci);
                Out::Switched
            }
            None => Out::Err(E_UNKSVC),
        }
    }

    // F$GPrDsc (OS-9 Technical Manual): a copy of a process descriptor.
    fn f_gprdsc(&mut self, h: &mut dyn Host, _ci: usize, r: &mut Regs) -> Out {
        let pid = (r.d[0] & 0xFFFF) as usize;
        let Some(Some(p)) = self.procs.get(pid) else {
            return Out::Err(0xE0);
        };
        let n = (r.d[1] & 0xFFFF).min(0x800) as usize;
        let mut img = vec![0u8; n];
        let put16 = |img: &mut Vec<u8>, o: usize, v: u16| {
            if o + 2 <= img.len() {
                img[o..o + 2].copy_from_slice(&v.to_be_bytes());
            }
        };
        let put32 = |img: &mut Vec<u8>, o: usize, v: u32| {
            if o + 4 <= img.len() {
                img[o..o + 4].copy_from_slice(&v.to_be_bytes());
            }
        };
        put16(&mut img, 0, p.pid);
        put16(&mut img, 2, p.parent);
        put16(&mut img, 0x18, p.prio);
        put16(&mut img, 0x1A, p.prio);
        put32(&mut img, 0x30, p.block.0 + p.block.1);
        put32(&mut img, 0x34, p.block.0 + p.block.1);
        put32(&mut img, 0x38, p.module.unwrap_or(0));
        for (k, pi) in p.paths.iter().enumerate() {
            if let Some(pi) = pi {
                put16(&mut img, 0x168 + 2 * k, Self::sys_no(*pi));
            }
        }
        for (k, a) in img.iter().enumerate() {
            h.write_u8(r.a[0].wrapping_add(k as u32), *a);
        }
        Out::Done
    }

    fn f_setsys(&mut self, h: &mut dyn Host, ci: usize, r: &mut Regs) -> Out {
        let off = r.d[0] & 0xFFFF;
        let (base, size) = self.dirblock;
        if let Some(v) = self.tables_for_setsys(h, off) {
            r.d[2] = v;
            return Out::Done;
        }
        r.d[2] = match off {
            0x3C => base,
            // D_Proc, the running process's descriptor (a title may keep it in a record its extension module checks).
            crate::ext::GLOBAL_PROC => self.proc_desc(h, ci),
            0x40 => base + size,
            // The monitor type is 0x10 on NTSC runs too (Hotel Mario USA, Mutant Rampage).
            0x7C => 0x10,
            // The tick counter (10 ms ticks), which titles read through F$SetSys very often.
            GLOBAL_TICK => h.read_u32(self.globals + GLOBAL_TICK),
            crate::gio::GLOBAL_PATHS => h.read_u32(self.globals + crate::gio::GLOBAL_PATHS),
            // OS-9 Technical Manual F$SetSys (size 1, 2 or 4 in d1, bit 31 reads); a set returns the value from before it
            _ => {
                let mask = match r.d[1] & 0xFFFF { 1 => 0xFF, 2 => 0xFFFF, _ => u32::MAX };
                let at = self.sysvars.iter().position(|v| v.0 == off);
                let old = at.map_or(0, |i| self.sysvars[i].1);
                if r.d[1] >> 31 == 0 {
                    match at {
                        Some(i) => self.sysvars[i].1 = r.d[2] & mask,
                        None => self.sysvars.push((off, r.d[2] & mask)),
                    }
                }
                old
            }
        };
        Out::Done
    }

    fn f_srqmem(&mut self, _h: &mut dyn Host, ci: usize, r: &mut Regs, color: u8) -> Out {
        // OS-9 Technical Manual F$SRqMem (d0 = -1 grants the largest free block), so repeated calls give smaller blocks each time.
        let own = if r.sup || r.d[0] == u32::MAX { None } else {
            let n = crate::mem::round(r.d[0].max(1));
            self.pools.iter_mut().filter(|p| p.0 == ci && (color == 0 || color == p.1.color)).find_map(|p| p.1.alloc(n)).map(|a| (a, n))
        };
        // The odd 0x1D6 bytes at 0x3D2A can then be the largest free block of plane A and cannot be given.
        let odd = r.d[0] == u32::MAX && color == 0x80 && self.cart.is_some() && self.mem.largest(color) < 0x1D6;
        self.pooled = own.is_some();
        let got = if own.is_some() { own } else if odd { None } else if r.d[0] == u32::MAX { self.mem.alloc_largest(color) } else { self.mem.alloc_user(color, r.d[0]) };
        // 14 to 17 lines, 11 to 12 for a size
        self.extra_lines += if got.is_some() && r.d[0] == u32::MAX && self.cart.is_some() { 4 } else { 0 };
        match got {
            Some((a, s)) => {
                r.d[0] = s;
                r.a[2] = a;
                self.srq_blocks.push((ci, a, s));
                Out::Done
            }
            None => {
                if self.debug {
                    let fr: Vec<String> = self.mem.banks.iter().map(|b| format!("{:02X}{}:{:X?}", b.color, if b.sys { "s" } else { "" }, b.free_list())).collect();
                    self.log(&format!("SRqMem {:X} color {color:02X} failed, free {}", r.d[0], fr.join(" ")));
                }
                // A coloured request that cannot be met returns 0xED
                Out::Err(if color != 0 { E_NORAM } else { E_MEMFUL })
            }
        }
    }

    pub(crate) fn f_srtmem(&mut self, ci: usize, r: &mut Regs) -> Out {
        // E$BPAddr for a range that is not a live block
        // A return of a block at address 0 gives 0xDB, not 0xD2
        if r.a[2] == 0 {
            return Out::Err(0xDB);
        }
        if !self.mem.allocated(r.a[2], r.d[0]) {
            return Out::Err(0xD2);
        }
        // A program's first return takes 0x30 bytes of general memory before the block goes back; freed with the program (inferred) and at a chain
        // One such block for each memory colour the program returns to; a first return takes 25 to 32 lines, a later one 14 to 22
        let color = self.mem.color_at(r.a[2]);
        // 12 lines more than a later return, 10 to 11 with a cartridge
        if !r.sup && !self.returned.iter().any(|p| p.0 == ci && p.1 == color) {
            self.returned.push((ci, color));
            if let Some((a, s)) = Some(0x30).filter(|_| color != 0x90).and_then(|n| self.mem.alloc_user(0, n)) {
                self.srq_blocks.push((ci, a, s));
                self.extra_lines += if self.cart.is_some() { 10 } else { 12 };
            }
        }
        // Memory a driver had taken, returned by the program, does not go back to the system; the program's own later requests are served from it first, top down
        // A block of 0xBFEB0 bytes stays with the program as well; inferred: every block over 0x80000 bytes
        if !r.sup && (r.d[0] > 0x80000 || !self.srq_blocks.iter().any(|b| b.1 <= r.a[2] && r.a[2] < b.1 + b.2)) {
            self.srq_blocks.retain(|b| b.1 != r.a[2]);
            let color = self.mem.color_at(r.a[2]);
            let i = self.pools.iter().position(|p| p.0 == ci && p.1.color == color).unwrap_or_else(|| {
                self.pools.push((ci, Bank { color, free: Vec::new(), sys: false }));
                self.pools.len() - 1
            });
            self.pools[i].1.release(r.a[2], r.d[0]);
            self.pooled = true;
            return Out::Done;
        }
        self.srq_blocks.retain(|b| b.1 != r.a[2]);
        self.mem.free(r.a[2], r.d[0]);
        Out::Done
    }

    pub(crate) fn f_event(&mut self, h: &mut dyn Host, ci: usize, r: &mut Regs) -> Out {
        let func = (r.d[1] & 0x7FFF) as u16;
        match func {
            0 => {
                let name = cstr(h, r.a[0], 12);
                match self.events.iter_mut().find(|e| e.name == name) {
                    Some(e) => {
                        e.links += 1;
                        r.d[0] = e.id;
                        r.a[0] = r.a[0].wrapping_add(name.len() as u32);
                        Out::Done
                    }
                    None => Out::Err(E_EVNF),
                }
            }
            1 => {
                let Some(e) = self.events.iter_mut().find(|e| e.id == r.d[0]) else { return Out::Err(E_EVNTID) };
                e.links = e.links.saturating_sub(1);
                Out::Done
            }
            2 => {
                let name = cstr(h, r.a[0], 12);
                if self.events.iter().any(|e| e.name == name) {
                    return Out::Err(E_EVBUSY);
                }
                // The high half counts the events ever made, the low half is the first free place in the table
                self.events_made += 1;
                let place = (0..).find(|n| self.events.iter().all(|e| e.id & 0xFFFF != *n)).unwrap();
                let id = (self.events_made << 16) | place;
                // Value from d0, wait increment d2.w, signal increment d3.w
                self.events.push(Event { id, name: name.clone(), value: r.d[0] as i32, links: 1, wait_inc: r.d[2] as i16 as i32, sig_inc: r.d[3] as i16 as i32 });
                r.d[0] = id;
                r.a[0] = r.a[0].wrapping_add(name.len() as u32);
                Out::Done
            }
            3 => {
                // OS-9 Technical Manual Ev$Delet: by name, only without links (E$EvBusy while a link is left)
                let name = cstr(h, r.a[0], 12);
                let Some(i) = self.events.iter().position(|e| e.name == name) else { return Out::Err(E_EVNF) };
                if self.events[i].links != 0 {
                    return Out::Err(E_EVBUSY);
                }
                let id = self.events.remove(i).id;
                r.a[0] = r.a[0].wrapping_add(name.len() as u32);
                // A process that waits for the deleted event goes on with E$EvntID
                for (_, p) in self.procs.iter_mut().enumerate().filter(|(n, _)| *n != ci) {
                    let Some(p) = p else { continue };
                    if matches!(p.state, State::Event { id: w, .. } if w == id) {
                        p.regs.d[1] = E_EVNTID as u32;
                        p.regs.ccr |= 1;
                        p.regs.pc = p.regs.pc.wrapping_add(4);
                        p.state = State::Ready;
                    }
                }
                Out::Done
            }
            4 | 5 => {
                let Some(e) = self.events.iter().find(|e| e.id == r.d[0]) else { return Out::Err(E_EVNTID) };
                let (min, max) = (r.d[2], r.d[3]);
                if (min as i32) <= e.value && e.value <= max as i32 {
                    r.d[1] = (r.d[1] & 0xFFFF_0000) | (e.value as u32 & 0xFFFF);
                    let i = self.events.iter().position(|e| e.id == r.d[0]).unwrap();
                    self.events[i].value = self.events[i].value.wrapping_add(self.events[i].wait_inc);
                    return Out::Done;
                }
                // The signal is gone, they last until the next one; a system process that waits is often woken late here, not there
                if e.name == "line_event" && !self.procs[ci].as_ref().is_some_and(|p| p.sysnum) && self.video_due.is_some() && h.cycles() >= self.video_at + EVENT_SIGNAL_LINES * h.cycles_per_line() as u64 {
                    self.late_wait = self.procs[ci].as_ref().map(|p| p.pid);
                }
                Out::Block(State::Event { id: r.d[0], min, max })
            }
            6 => {
                let Some(e) = self.events.iter().find(|e| e.id == r.d[0]) else { return Out::Err(E_EVNTID) };
                r.d[1] = (r.d[1] & 0xFFFF_0000) | (e.value as u32 & 0xFFFF);
                Out::Done
            }
            8 | 9 | 10 | 11 => {
                let Some(i) = self.events.iter().position(|e| e.id == r.d[0]) else { return Out::Err(E_EVNTID) };
                let v = if func == 8 && self.events[i].sig_inc != 0 { self.events[i].sig_inc } else { r.d[2] as i32 };
                let name = self.events[i].name.clone();
                let woke = if func == 9 {
                    self.pulse_event(h, &name, v)
                } else {
                    let before = self.events[i].value;
                    self.events[i].value = if func == 8 { before.wrapping_add(v) } else { v };
                    let val = self.events[i].value;
                    if func == 8 {
                        // d1 is the event's value before the signal
                        r.d[1] = before as u32 & 0xFFFF;
                    }
                    self.pulse_event(h, &name, val)
                };
                if woke && ci == crate::sysstate::SYS_PID && !self.alarm_runs && self.has_hook(h) {
                    self.extra_lines += HOOK_WAKE_LINES + self.cart.is_some() as u32;
                }
                Out::Done
            }
            _ => Out::Err(E_UNKSVC),
        }
    }

    // --- modules ---

    fn name_end(&self, r: &mut Regs, n: usize) {
        r.a[0] = r.a[0].wrapping_add(n as u32);
    }

    // Whether the directory holds the module, and the time of the walk to it in hundredths of a line.
    fn search_walk(&self, leaf: &str) -> (bool, u32) {
        let found = self.dir.find(leaf);
        let passed = found.unwrap_or(self.dir.entries.len());
        let letters: usize = self.dir.entries[..passed].iter().map(|e| e.hdr.name.bytes().zip(leaf.bytes()).take_while(|(a, b)| a.eq_ignore_ascii_case(b)).count()).sum();
        (found.is_some(), (passed * 80 + letters * 15) as u32)
    }

    // A search with a cartridge takes 0.8 line per module passed, 0.15 per letter the names share and 6 more when it finds the module, on top of 53 lines on the 220 and 45 on the 490
    pub(crate) fn search_lines(&self, leaf: &str) -> u32 {
        let (found, walk) = self.search_walk(leaf);
        43 + walk / 100 + if found { 6 } else { 0 }
    }

    // 62 lines on the 220 and 55 on the 490, 0.6 per letter of the name, 10 more when it is found, and per module passed and letter shared as with a cartridge
    pub(crate) fn link_lines(&self, h: &dyn Host, leaf: &str) -> u32 {
        let (found, walk) = self.search_walk(leaf);
        62 - 7 * h.mono4() as u32 + (walk + leaf.len() as u32 * 60) / 100 + if found { 10 } else { 0 }
    }

    fn f_link(&mut self, h: &mut dyn Host, r: &mut Regs) -> Out {
        let name = cstr(h, r.a[0], 64);
        let leaf = name.rsplit('/').next().unwrap_or("").to_string();
        // The player's disc driver module is found in 41 lines, 49 without a cartridge, others take 25 more
        let players = matches!(leaf.as_str(), "cdapdriv" | "ciapdriv") && (leaf == "ciapdriv" || !h.mono4());
        self.extra_lines += if players { 0 } else if self.cart.is_some() { self.search_lines(&leaf).saturating_sub(if h.mono4() { 38 } else { 30 }) } else { self.link_lines(h, &leaf) - 50 };
        // A title links the player's CD audio driver module by name and gets type 0x0E01, attribute and revision 0xA038 back
        // That player has no cdapdriv or dspdriv; its driver is ciapdriv, attribute and revision 0xA001
        let (driver, attr) = if h.mono4() { ("ciapdriv", 0xA001) } else { ("cdapdriv", 0xA038) };
        if leaf == driver && self.dir.find(&leaf).is_none() {
            // The title compares the last long of the module with a CRC it holds; this is the value of the player's driver (0x00376762).
            let mut stub = module::build(driver, 0x0E01, attr, 0, 0, 0, &[0u8; 5]);
            if !h.mono4() {
                let n = stub.len();
                stub[n - 3..].copy_from_slice(&[0x37, 0x67, 0x62]);
            }
            let _ = self.enter_modules_with(h, &stub, false);
        }
        match self.dir.find(&leaf) {
            Some(i) => {
                let e = &mut self.dir.entries[i];
                e.links += 1;
                // F$Link and F$Load fill the whole of d0.
                r.d[0] = e.hdr.type_lang as u32;
                // observed (38 links and data modules made on both boards): all of d1 is written
                r.d[1] = e.hdr.attr_rev as u32;
                r.a[1] = e.addr + e.hdr.exec;
                r.a[2] = e.addr;
                self.name_end(r, name.len());
                self.sync_dir(h);
                Out::Done
            }
            None => Out::Err(E_MNF),
        }
    }

    // F$DatMod (OS-9 Technical Manual): a zeroed data module of the asked size, entered in the directory with one link.
    fn f_datmod(&mut self, h: &mut dyn Host, r: &mut Regs) -> Out {
        let name = cstr(h, r.a[0], 64);
        if self.dir.find(&name).is_some() {
            return Out::Err(E_KWNMOD);
        }
        if r.d[0] > crate::mem::MOST {
            return Out::Err(E_MEMFUL);
        }
        let body = vec![0u8; r.d[0] as usize];
        // 117 to 135 lines plus 0.29 per byte; a name that exists already returns after 25; 2 lines more for each one made before
        let made = self.dir.entries.iter().filter(|e| e.block.is_some() && e.hdr.type_lang >> 8 == 4).count() as u32;
        // 127 to 140 lines, 1.4 more for each one
        let base = if self.cart.is_some() && !h.mono4() { 96 + made * 7 / 5 } else { 100 + 2 * made };
        self.extra_lines += base + (r.d[0] as u64 * 29 / 100) as u32;
        // The name follows a header of 0x34 bytes
        let m = module::build_at(0x34, &name, 0x0400, r.d[1] as u16, 0, 0, 0, &body);
        let i = match self.load_modules(h, &m, 0) {
            Ok(i) => i,
            Err(e) => return Out::Err(e),
        };
        let e = &self.dir.entries[i];
        r.d[0] = (r.d[0] & 0xFFFF_0000) | e.hdr.type_lang as u32;
        r.d[1] = e.hdr.attr_rev as u32;
        r.a[1] = e.addr + e.hdr.exec;
        r.a[2] = e.addr;
        self.name_end(r, name.len());
        Out::Done
    }

    fn f_unlink(&mut self, h: &mut dyn Host, r: &mut Regs) -> Out {
        if let Some(i) = self.dir.find_addr(r.a[2]) {
            // a module of the system is found soonest, a later one of a file last
            let e = &self.dir.entries[i];
            // 20 lines for a module in the cartridge ROM
            let in_cart = (crate::cart::ROM..crate::cart::ROM_END).contains(&e.addr);
            self.extra_lines += if in_cart { 15 } else { e.block.map_or(0, |b| if b.0 == e.addr { 8 } else { 15 }) };
            if let Some((a, s)) = self.dir.unlink(i) {
                self.mem.free(a, s);
                self.extra_lines += if h.mono4() { 25 } else { 29 };
            }
            self.sync_dir(h);
            Out::Done
        } else {
            // An address that is no module header gives E$MNF.
            self.extra_lines += if h.mono4() { 6 } else { 9 };
            Out::Err(E_MNF)
        }
    }

    fn f_unload(&mut self, h: &mut dyn Host, r: &mut Regs) -> Out {
        let name = cstr(h, r.a[0], 64);
        let leaf = name.rsplit('/').next().unwrap_or("").to_string();
        if let Some(i) = self.dir.find(&leaf) {
            // 70 to 81 lines, 99 to 107 when it frees the module; on the 490 63 to 74 and 84 to 97
            if let Some((a, s)) = self.dir.unlink(i) {
                self.mem.free(a, s);
                self.extra_lines += 26;
            }
            self.sync_dir(h);
            self.name_end(r, name.len());
            Out::Done
        } else {
            Out::Err(E_MNF)
        }
    }

    // Enters every module found in `data` into the directory; returns the first entry index.
    // Modules the system makes for itself.
    pub fn enter_modules(&mut self, h: &mut dyn Host, data: &[u8]) -> Result<usize, u16> {
        self.enter_modules_as(h, data, true, 0, false)
    }

    pub fn enter_modules_with(&mut self, h: &mut dyn Host, data: &[u8], check_crc: bool) -> Result<usize, u16> {
        self.enter_modules_as(h, data, check_crc, 0, false)
    }

    // A title's load: in the colour asked for (0: the default place), never in a system extent.
    pub fn load_modules(&mut self, h: &mut dyn Host, data: &[u8], color: u8) -> Result<usize, u16> {
        self.enter_modules_as(h, data, true, color, true)
    }

    fn enter_modules_as(&mut self, h: &mut dyn Host, data: &[u8], check_crc: bool, color: u8, user: bool) -> Result<usize, u16> {
        let mut off = 0usize;
        let mut first = None;
        let mut staged = Vec::new();
        let mut known = 0;
        while off + 0x30 <= data.len() {
            if (!staged.is_empty() || known > 0) && module::be16(&data[off..], 0) != module::SYNC {
                break;
            }
            let hdr = module::parse(&data[off..], check_crc)?;
            let size = hdr.size as usize;
            // F$VModul: of two modules with one name the higher revision stays, a tie keeps the one in memory (OS-9 Technical Manual, F$VModul)
            match self.dir.find(&hdr.name) {
                Some(i) if self.dir.entries[i].hdr.attr_rev & 0xFF >= hdr.attr_rev & 0xFF => known += 1,
                Some(i) => {
                    if let Some((a, s)) = self.dir.remove(i) {
                        self.mem.free(a, s);
                    }
                    staged.push((off, hdr));
                }
                None => staged.push((off, hdr)),
            }
            off += size;
        }
        if staged.is_empty() {
            return Err(if known > 0 { E_KWNMOD } else { E_BMID });
        }
        // The modules of one file share one block, the first at its bottom.
        let total: u32 = staged.iter().map(|(_, hd)| hd.size).sum();
        // OS-9 Technical Manual F$Load (d1 = memory colour, optional); with colour 0 modules load into the cartridge RAM when it is there.
        let default = if self.cart.is_some() { crate::cart::RAM_COLOR } else if staged[0].1.type_lang >> 8 == 1 { 0x81 } else { 0x80 };
        let color = if color != 0 && self.mem.banks.iter().any(|b| b.color == color) { color } else { default };
        let got = if user { self.mem.alloc_user(color, total).or_else(|| self.mem.alloc_user(0, total)) } else { self.mem.alloc(color, total).or_else(|| self.mem.alloc(0, total)) };
        let Some((base, size)) = got else {
            if self.debug {
                let fl: Vec<String> = self.mem.banks.iter().map(|b| format!("{:02X}:{:X}/{:X}", b.color, b.free_list().iter().map(|f| f.1).max().unwrap_or(0), b.free_bytes())).collect();
                self.log(&format!("module {} of {:X} bytes does not fit: {}", staged[0].1.name, total, fl.join(" ")));
            }
            return Err(E_MEMFUL);
        };
        let mut addr = base;
        for (off, hdr) in staged {
            for i in 0..hdr.size {
                h.write_u8(addr + i, data[off + i as usize]);
            }
            let n = hdr.size;
            // OS-9 Technical Manual F$Load: only the first module read is linked
            let links = if first.is_none() { 1 } else { 0 };
            let idx = self.dir.add(Entry { addr, hdr, links, block: Some((base, size)) });
            first.get_or_insert(idx);
            addr += n;
        }
        if user {
            self.grow_dir(h);
        }
        self.sync_dir(h);
        Ok(first.unwrap())
    }

    // A load from disc has its path open while the module gets its memory, so the module lies below the path's blocks, which then go back.
    fn load_file(&mut self, h: &mut dyn Host, data: &[u8], color: u8) -> Result<usize, u16> {
        let path: Vec<(u32, u32)> = [crate::io::PD_BYTES].iter().chain(&crate::io::DISC_PATH).filter_map(|&n| self.mem.alloc_user(0, n)).collect();
        self.disc_block(h.mono4());
        let res = self.load_modules(h, data, color);
        for (a, s) in path {
            self.mem.free(a, s);
        }
        res
    }

    // 208 lines per sector begun, 0.159 per module byte in the display planes and 0.136 in the cartridge RAM (and for the two disc drivers, cause unknown), 100 per further module; the 490 takes about 1,140 more to reach the file, the first load after the disc driver was replaced about 700 more
    pub(crate) fn load_lines(&self, data: &[u8], cart_ram: bool) -> u32 {
        let (bytes, mods) = Self::modules_in(data);
        let cheap = cart_ram || module::parse(data, false).is_ok_and(|hd| hd.type_lang >> 8 == 0x0E);
        self.load_base() + (data.len() as u32).div_ceil(2048) * 208 + (bytes as u64 * if cheap { 136 } else { 159 } / 1000) as u32 + Self::more_modules(mods)
    }

    // The second module takes 80 lines, 100 each with more
    fn more_modules(mods: u32) -> u32 {
        if mods == 2 { 80 } else { 100 * mods.saturating_sub(1) }
    }

    // The copy of a part of a sector takes 12 lines per 1,000 bytes, and after whole sectors it is a second drive read, 45 lines on the 220
    fn part_lines(n: u32, mono4: bool) -> u32 {
        n % 2048 * 12 / 1000 + if !mono4 && n > 2048 && n % 2048 != 0 { 45 } else { 0 }
    }

    fn sector_lines(h: &dyn Host, sectors: u32) -> u32 {
        (sectors as u64 * h.cycles_per_sector() as u64 / h.cycles_per_line() as u64) as u32
    }

    // Bytes and number of the modules at the start of a file.
    fn modules_in(data: &[u8]) -> (usize, u32) {
        let (mut bytes, mut mods) = (0usize, 0u32);
        while let Some(hd) = data.get(bytes..).and_then(|d| module::parse(d, false).ok()) {
            bytes += hd.size as usize;
            mods += 1;
        }
        (bytes, mods)
    }

    fn load_base(&self) -> u32 {
        if self.cart.is_some() { 435 } else { 470 }
    }

    // Extra lines of a disc read of `n` bytes from a sector's start that ends inside a later sector.
    pub(crate) fn tail_lines(n: usize, mono4: bool) -> u32 {
        if mono4 && n > 2048 && n % 2048 != 0 { TAIL_SEEK_LINES_490 } else { 0 }
    }

    // OS-9 Technical Manual F$Load: d1 counts only with bit 7 of d0; colour 1 gives E$NoRAM without a cartridge and loads with one
    pub(crate) fn load_color(r: &Regs) -> u8 {
        if r.d[0] & 0x80 != 0 { r.d[1] as u8 } else { 0 }
    }

    // F$GBlkMp (OS-9 Technical Manual): the free blocks of general memory as address and size, a zero behind them.
    fn f_gblkmp(&mut self, h: &mut dyn Host, r: &mut Regs) -> Out {
        let free: Vec<(u32, u32)> = self.mem.banks.iter().filter(|b| !b.sys).flat_map(|b| b.free_list()).collect();
        let list = free.iter().flat_map(|f| [f.0, f.1]).chain([0]);
        list.take(r.d[1] as usize / 4).enumerate().for_each(|(i, v)| h.write_u32(r.a[0].wrapping_add(i as u32 * 4), v));
        // observed (HAL90 and Demo Disc 1.2 with a cartridge on both boards): 0x1FF600 bytes at start-up; without one the half of it is inferred
        let total = if self.cart.is_some() { 0x1F_F600 } else { 0xF_F600 };
        (r.d[0], r.d[1], r.d[2], r.d[3]) = (0x10, free.len() as u32, total, free.iter().map(|f| f.1).sum());
        Out::Done
    }

    pub(crate) fn f_load(&mut self, h: &mut dyn Host, ci: usize, r: &mut Regs) -> Out {
        let given = cstr(h, r.a[0], 64);
        let name = self.in_dir(ci, &given, true);
        let data = match self.io.read_whole_file(h, &name) {
            Some(d) => d,
            None => {
                // A file that is not a module
                self.extra_lines = 306;
                return Out::Err(E_PNNF);
            }
        };
        let swapped = self.io.remount && !h.mono4();
        let path = name.trim_start_matches('/');
        let dir_lines = self.new_dir_lines(h, path.strip_prefix("cd/").unwrap_or(path), true);
        let color = Self::load_color(r);
        if color != 0 && !self.mem.banks.iter().any(|b| !b.sys && b.color == color) {
            // 425 to 445 lines on the 220, 341 to 349 on the 490, the first one in a directory 682 and 1,696
            self.extra_lines = if h.mono4() { 340 } else { 431 } + dir_lines;
            return Out::Err(E_NORAM);
        }
        // the driver that does this load, so looked up before a later one arrives with it
        let own = self.players_driver();
        let res = match self.load_file(h, &data, color) {
            Err(E_KWNMOD) => module::parse(&data, true).ok().and_then(|hd| self.dir.find(&hd.name)).map(|i| {
                // A load of a file whose module is already resident links it again and succeeds.
                self.dir.entries[i].links += 1;
                i
            }).ok_or(E_KWNMOD),
            o => o,
        };
        let cart_ram = res.is_ok_and(|i| (crate::cart::RAM..crate::cart::RAM_END).contains(&self.dir.entries[i].addr));
        let sectors = (data.len() as u32).div_ceil(2048);
        // The sectors of a load come on the drive's sector clock, the first edge 1,410 to 1,441 lines after the call, and the modules take their time after the last one
        let drive = if h.mono4() { Self::disc_lines_490(h, LOAD_SEEK_LINES_490 + Self::tail_lines(data.len(), true), sectors) + if self.cart.is_some() { 6 } else { 36 } - self.load_base() - sectors * 208 } else { Self::sector_lines(h, sectors) - sectors * 208 };
        // 94 lines per further module, 100 on the 220
        let drive = drive - if h.mono4() && self.cart.is_some() { 6 * Self::modules_in(&data).1.saturating_sub(1) } else { 0 };
        // With the player's own disc driver a sector takes 30 lines more on its way to the cartridge RAM, and a load into a display plane 28 less
        let drive = drive + if cart_ram && own && !h.mono4() { sectors * 30 } else { 0 };
        let plane = if self.cart.is_some() && !cart_ram && own && !h.mono4() { 28 } else { 0 };
        self.extra_lines = (self.load_lines(&data, cart_ram) + Self::part_lines(data.len() as u32, h.mono4()) + dir_lines + drive + if swapped { crate::io::DISC_TABLE_LINES } else { 0 }).saturating_sub(plane);
        match res {
            Ok(i) => {
                let e = &self.dir.entries[i];
                r.d[0] = e.hdr.type_lang as u32;
                r.d[1] = (r.d[1] & 0xFFFF_0000) | e.hdr.attr_rev as u32;
                r.a[1] = e.addr + e.hdr.exec;
                r.a[2] = e.addr;
                self.name_end(r, given.len());
                Out::Done
            }
            Err(e) => Out::Err(e),
        }
    }

    // Lines from F$Fork to the child's first instruction; offsets of the initialized data and pointer lists from the OS-9 Technical Manual, module header
    pub(crate) fn fork_lines(&self, h: &mut dyn Host, module: u32, block: u32) -> u64 {
        let (data, refs) = (h.read_u32(module + 0x40), h.read_u32(module + 0x44));
        let size = h.read_u32(module + 4);
        let bytes = if data == 0 || data >= size { 0 } else { h.read_u32(module.wrapping_add(data).wrapping_add(4)) as u64 };
        let (mut at, mut pointers) = (refs, 0);
        // two lists (code and data pointers), each groups of high word, count and low words, ended by a zero long
        for _ in 0..2 {
            while refs != 0 && at.saturating_add(4) <= size && h.read_u32(module.wrapping_add(at)) != 0 {
                let n = h.read_u16(module.wrapping_add(at + 2)) as u32;
                pointers += n as u64;
                at = at.saturating_add(4 + 2 * n);
            }
            at = at.saturating_add(4);
        }
        // With the cartridge the same rate as F$Chain
        let rate = if self.cart.is_some() { CHAIN_BYTES_PER_LINE } else { FORK_BYTES_PER_LINE };
        // The child starts 5 to 10 lines sooner on the 490
        let start = if h.mono4() && self.cart.is_none() { FORK_START_LINES - 8 } else { FORK_START_LINES };
        start + block as u64 / rate + bytes / FORK_DATA_BYTES_PER_LINE + pointers / FORK_POINTERS_PER_LINE
    }

    // Clearing 136 bytes a line with a cartridge and 104 without, initialized data 170 and 117
    pub(crate) fn chain_lines(&self, h: &mut dyn Host, module: u32, block: u32) -> u64 {
        let (data, size) = (h.read_u32(module + 0x40), h.read_u32(module + 4));
        let bytes = if data == 0 || data >= size { 0 } else { h.read_u32(module.wrapping_add(data).wrapping_add(4)) as u64 };
        let (clear, copy) = if self.cart.is_some() { (CHAIN_BYTES_PER_LINE, 170) } else { (104, 117) };
        CHAIN_START_LINES + block as u64 / clear + bytes / copy
    }

    fn f_fork(&mut self, h: &mut dyn Host, ci: usize, r: &mut Regs, chain: bool) -> Out {
        let name = cstr(h, r.a[0], 64);
        let leaf = name.rsplit('/').next().unwrap_or("").to_string();
        let ent = match self.dir.find(&leaf) {
            Some(i) => i,
            None => match self.io.read_whole_file(h, &self.in_dir(ci, &name, true)).and_then(|d| self.load_file(h, &d, 0).ok()) {
                Some(i) => {
                    self.dir.entries[i].links = 0;
                    i
                }
                None => return Out::Err(E_MNF),
            },
        };
        let psize = r.d[2];
        if psize > crate::mem::MOST {
            return Out::Err(E_MEMFUL);
        }
        self.dir.entries[ent].links += 1;
        let params: Vec<u8> = (0..psize).map(|i| h.read_u8(r.a[1].wrapping_add(i))).collect();
        let npaths = (r.d[3] & 0xFFFF) as usize;
        let prio = if (r.d[4] & 0xFFFF) == 0 { self.procs[ci].as_ref().unwrap().prio } else { r.d[4] as u16 };
        let pid = if chain { ci } else { self.new_pid() };
        // A new process takes a 0x800-byte descriptor from general memory.
        if !chain {
            if let Some((a, s)) = self.mem.alloc_user(0, 0x800) {
                self.add_desc(h, pid, a, s);
            }
        }
        // The chained program's data takes the place of the old program's, so the old block goes first.
        if chain {
            let old = self.procs[ci].as_ref().unwrap().block;
            self.mem.free(old.0, old.1);
            self.release_requests(ci);
            self.procs[ci].as_mut().unwrap().block = (0, 0);
        }
        let (regs, block) = match self.make_regs(h, pid as u16, ent, &params, r.d[1], npaths as u32, prio) {
            Ok(x) => x,
            Err(e) => {
                if let Some(k) = self.descs.iter().position(|d| !chain && d.0 == pid) {
                    let d = self.descs.remove(k);
                    self.mem.free(d.1, d.2);
                }
                return Out::Err(e);
            }
        };
        let mod_addr = self.dir.entries[ent].addr;
        if chain {
            let p = self.procs[ci].as_mut().unwrap();
            let old = (p.block, p.module);
            let drop: Vec<usize> = p.paths.iter_mut().skip(npaths).filter_map(|x| x.take()).collect();
            p.regs = regs;
            p.block = block;
            p.module = Some(mod_addr);
            p.name = leaf;
            p.prio = prio;
            p.frames.clear();
            p.pending.clear();
            p.icpt = None;
            p.mask = 0;
            for pi in drop {
                self.close_path(h, pi);
            }
            if let Some(m) = old.1 {
                if let Some(di) = self.dir.find_addr(m) {
                    if let Some((a, s)) = self.dir.unlink(di) {
                        self.mem.free(a, s);
                    }
                }
            }
            self.sync_dir(h);
            if self.cost {
                self.procs[ci].as_mut().unwrap().state = State::Delay(h.cycles() + self.chain_lines(h, mod_addr, block.1) * h.cycles_per_line() as u64);
                self.schedule(h);
                return Out::Switched;
            }
            load_regs(h, &regs);
            return Out::Switched;
        }
        // The search for the module makes them 14 lines longer on the 220 and 10 on the 490
        let search = if self.cart.is_some() { self.search_lines(&leaf).saturating_sub(if h.mono4() { 62 } else { 58 }) as u64 } else { 0 };
        let start = search + self.fork_lines(h, mod_addr, block.1);
        let mut paths = Vec::new();
        for i in 0..npaths {
            let src = self.procs[ci].as_ref().unwrap().paths.get(i).copied().flatten();
            if let Some(pi) = src {
                self.io.dup(pi);
            }
            paths.push(src);
        }
        let p = Proc {
            pid: pid as u16,
            parent: ci as u16,
            state: State::Delay(h.cycles() + start * h.cycles_per_line() as u64),
            regs,
            name: leaf.clone(),
            block,
            module: Some(mod_addr),
            paths,
            icpt: None,
            mask: 0,
            pending: VecDeque::new(),
            frames: Vec::new(),
            prio,
            nest: Vec::new(),
            late: 0,
            drive: None,
            sig_room: 1,
            traps: [None; 16],
            sysnum: regs.sup,
            lib: None,
            dirs: self.procs[ci].as_ref().unwrap().dirs.clone(),
        };
        if pid >= self.procs.len() {
            self.procs.resize_with(pid + 1, || None);
        }
        self.procs[pid] = Some(p);
        let first = !self.cost || prio != self.procs[ci].as_ref().unwrap().prio || self.child_first(h, start);
        self.forking = Some((ci, pid)).filter(|_| first);
        self.extra_lines = if first { 0 } else { start.saturating_sub(FORK_RETURN_LINES) as u32 };
        r.d[0] = (r.d[0] & 0xFFFF_0000) | pid as u32;
        self.name_end(r, name.len());
        self.sync_dir(h);
        Out::Done
    }
}
