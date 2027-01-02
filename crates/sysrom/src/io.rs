// Paths and file managers: CD files, raw CD, NVRAM files, device stubs.
use crate::err::*;
use crate::host::*;
use crate::kernel::{cstr, Kernel, Out};
use crate::layout::NVRAM_BASE;
use crate::nrf::{self, Store};
use crate::volume::{self, DirEntry, Volume};

pub const CSD_TEXT: &str = "0:sys:RV=\"1.1\":\r1:/cd:\r2:/ap:\r3:/vid:LI=\"625\":\r4:/nvr:\r5:/ptr:CL=\"c\":\r6:cdp:\r8:mon:\r9:/pipe:\r11:/pck2:KG=\"8\":\r20:/t2:\r";

// The NTSC player's /vid line reads LI="525":TV:.
pub const CSD_TEXT_NTSC: &str = "0:sys:RV=\"1.1\":\r1:/cd:\r2:/ap:\r3:/vid:LI=\"525\":TV:\r4:/nvr:\r5:/ptr:CL=\"c\":\r6:cdp:\r8:mon:\r9:/pipe:\r11:/pck2:KG=\"8\":\r20:/t2:\r";

#[derive(Clone, Debug)]
pub enum Dev {
    Term,
    Ptr,
    Nvr { pos: u32 },
    NvrFile { addr: u32, pos: u32 },
    Cd { e: DirEntry, pos: u32 },
    CdRaw { pos: u32 },
    Ap,
    Vid,
    Kb,
    Guest(usize),
    // the serial port with nothing connected: its option section as last set
    Serial { opts: Vec<u8> },
    // a pipe: name (empty for an unnamed one), waiting bytes, room, process and signal for data ready
    Pipe { name: String, data: Vec<u8>, room: u32, sig: Option<(u16, u16)> },
}

#[derive(Clone, Debug)]
pub struct PathEnt {
    pub dev: Dev,
    pub refs: u32,
    // general-memory blocks the file manager holds while the path is open
    pub mem: Vec<(u32, u32)>,
}

#[derive(Default)]
pub struct Io {
    pub paths: Vec<Option<PathEnt>>,
    pub vol: Option<Volume>,
    // the directory and its sector the disc driver holds
    pub last_dir: Option<String>,
    pub dir_sector: u32,
    pub dev_table: u32,
    pub dev_names: Vec<String>,
    // The disc driver was detached and attached again: the next open file reads the path table anew.
    pub remount: bool,
    // the pointer driver's static storage on the 490, held while a display path is open
    pub ptr_mem: Option<(u32, u32)>,
    // the key driver's static storage on the 220, held while a key path is open
    pub key_mem: Option<(u32, u32)>,
}

// OS-9 Technical Manual, Creating Pipes: the buffer without a size of its own
const PIPE_BYTES: u32 = 90;
// own choice: how often a waiting pipe user looks again
const PIPE_WAIT_LINES: u64 = 4;

pub struct NvWin<'a>(pub &'a mut dyn Host);

// The file area starts 8 bytes in and its free block ends at 32,768 minus 8
// The seek of a disc read on the 490, before the wait for a sector edge.
const READ_SEEK_LINES_490: u32 = 1080;
// From an open on the 490 to the earliest edge that brings its directory.
const DIR_SEEK_LINES_490: u32 = 1440;
const DIR_SEEK_LINES_490_CART: u32 = 1400;
// The disc's path table is read again
pub(crate) const DISC_TABLE_LINES: u32 = 460;
const NVRAM4_SKIP: u32 = 8;
const NVRAM4_AREA: u32 = 0x7FF0;

impl NvWin<'_> {
    fn at(&self, a: u32) -> u32 {
        NVRAM_BASE.wrapping_add(a.wrapping_add(if self.0.mono4() { NVRAM4_SKIP } else { 0 }).wrapping_mul(2))
    }
}

impl Store for NvWin<'_> {
    fn get(&mut self, a: u32) -> u8 {
        let at = self.at(a);
        self.0.read_u8(at)
    }
    fn put(&mut self, a: u32, v: u8) {
        let at = self.at(a);
        self.0.write_u8(at, v)
    }
    fn area(&mut self) -> u32 {
        if self.0.mono4() { NVRAM4_AREA } else { nrf::AREA }
    }
}

// Every open path has a descriptor of 0x100 bytes in general memory, taken before the file manager's own blocks.
pub const PD_BYTES: u32 = 0x100;
// The disc file manager's memory for an open path (see io_open).
pub const DISC_PATH: [u32; 2] = [0x800, 0xB6];

impl Io {
    pub fn open_path(&mut self, dev: Dev) -> usize {
        let e = PathEnt { dev, refs: 1, mem: Vec::new() };
        match self.paths.iter().position(|p| p.is_none()) {
            Some(i) => {
                self.paths[i] = Some(e);
                i
            }
            None => {
                self.paths.push(Some(e));
                self.paths.len() - 1
            }
        }
    }

    pub fn dup(&mut self, pi: usize) {
        if let Some(Some(p)) = self.paths.get_mut(pi) {
            p.refs += 1;
        }
    }

    pub fn keys_open(&self) -> bool {
        self.paths.iter().flatten().any(|p| matches!(p.dev, Dev::Kb))
    }

    pub fn display_open(&self) -> bool {
        self.display_paths() > 0
    }

    pub fn display_paths(&self) -> usize {
        self.paths.iter().flatten().filter(|p| matches!(p.dev, Dev::Vid | Dev::Ptr)).count()
    }

    // Drops a reference; returns the file manager's blocks once the path is gone (a guest path of an ending process is dropped by Kernel::gio_drop).
    #[must_use]
    pub fn close(&mut self, _h: &mut dyn Host, pi: usize) -> Vec<(u32, u32)> {
        if let Some(slot) = self.paths.get_mut(pi) {
            if let Some(p) = slot {
                p.refs = p.refs.saturating_sub(1);
                // OS-9 Technical Manual (Pipes, Close): a named pipe that still holds data stays for a later reader
                let kept = matches!(&p.dev, Dev::Pipe { name, data, .. } if !name.is_empty() && !data.is_empty());
                if p.refs == 0 && !kept {
                    let Some(p) = slot.take() else { return Vec::new() };
                    let mut mem = p.mem;
                    if matches!(p.dev, Dev::Vid | Dev::Ptr) && !self.display_open() {
                        mem.extend(self.ptr_mem.take());
                    }
                    if matches!(p.dev, Dev::Kb) && !self.keys_open() {
                        mem.extend(self.key_mem.take());
                    }
                    return mem;
                }
            }
        }
        Vec::new()
    }

    // Reads a whole Form 1 file from the disc root for F$Load.
    pub fn read_whole_file(&mut self, h: &mut dyn Host, name: &str) -> Option<Vec<u8>> {
        let vol = self.vol.clone()?;
        // F$Load of `/cd/<file>` reads the file from the disc root.
        let path = name.trim_start_matches('/');
        let path = path.strip_prefix("cd/").unwrap_or(path);
        let e = vol.lookup(h, None, &volume::plain(path))?;
        if e.dir {
            return None;
        }
        Some(vol.read(h, &e, 0, e.size))
    }
}

// CSD text of a 490 PAL player's NVRAM.
pub const CSD_TEXT_490: &str = "0:sys:RV=\"1.1\":\r1:/cd:\r2:/ap:\r3:/vid:LI=\"625\":\r4:/nvr:SZ#32:\r6:cdp:\r8:mon:\r9:/pipe:\r11:/pck:KG=\"8\":\r10:/kb1:KG=\"ALL\":LA#0:RP#0:\r5:/pt2:CL=\"c\":\r20:/t2:\r";

// The cartridge's devices and RAM banks come before the /t2 line; the NTSC text gets the same lines.
pub const CSD_CART: &str = "90:/mv:RV=\"CTP2\":\r91:/ma:\r30:RAM00:SZ#8:AT#150:\r30:RAM01:CO#90:AT#700:\r";

// With the 490 cartridge both devices carry RV="CTP3"; on both boards the lines follow the /pck line.
pub const CSD_CART_490: &str = "90:/mv:RV=\"CTP3\":\r91:/ma:RV=\"CTP3\":\r30:RAM00:SZ#8:AT#150:\r30:RAM01:CO#90:AT#700:\r";

// Builds the CSD file in NVRAM, or rebuilds an existing one.
pub fn nvram_boot(h: &mut dyn Host, cart: bool) {
    let pal = h.pal();
    let mut w = NvWin(h);
    nrf::init(&mut w);
    let base = match (w.0.mono4(), pal) {
        // On the 490 NTSC the video line changes as on the 220.
        (true, true) => CSD_TEXT_490.to_string(),
        (true, false) => CSD_TEXT_490.replace("LI=\"625\":", "LI=\"525\":TV:"),
        (false, true) => CSD_TEXT.to_string(),
        (false, false) => CSD_TEXT_NTSC.to_string(),
    };
    let all_cart = if w.0.mono4() { CSD_CART_490 } else { CSD_CART };
    let modules = if cart { all_cart } else { "" };
    let (text, a) = match nrf::find(&mut w, "csd") {
        None => match nrf::create(&mut w, "csd", 0x1B) {
            Ok(a) => (base.split_inclusive('\r').map(|l| if l.contains(":/pck") { format!("{l}{modules}") } else { l.to_string() }).collect(), a),
            Err(_) => return,
        },
        // With a preloaded csd the other lines stay in order, then sys, the module lines of this boot and /t2.
        Some(a) => {
            let old = String::from_utf8_lossy(&nrf::read(&mut w, a, 0, 0x1000)).into_owned();
            let sys = base.split('\r').next().unwrap_or_default();
            let drop = |l: &str| l.is_empty() || l == sys || l == "20:/t2:" || CSD_CART.split('\r').chain(CSD_CART_490.split('\r')).any(|c| c == l);
            let kept: String = old.split('\r').filter(|l| !drop(l)).map(|l| format!("{l}\r")).collect();
            (format!("{kept}{sys}\r{modules}20:/t2:\r"), nrf::move_last(&mut w, a))
        }
    };
    if nrf::write(&mut w, a, 0, text.as_bytes()).is_ok() {
        let _ = nrf::set_size(&mut w, a, text.len() as u32);
    }
}

enum Target {
    Dev(Dev),
    Nv(String),
    CdPath(String),
    Pipe(String),
}

fn resolve(name: &str) -> Target {
    if let Some(rest) = name.strip_prefix('/') {
        let (dev, sub) = rest.split_once('/').map_or((rest, ""), |(a, b)| (a, b));
        match dev.to_ascii_lowercase().as_str() {
            "nvr" if sub.is_empty() => Target::Dev(Dev::Nvr { pos: 0 }),
            "nvr" => Target::Nv(sub.to_string()),
            "cd@" => Target::Dev(Dev::CdRaw { pos: 0 }),
            "ap" => Target::Dev(Dev::Ap),
            "vid" => Target::Dev(Dev::Vid),
            "pck2" | "pck" | "kb1" => Target::Dev(Dev::Kb),
            "ptr" | "pt2" => Target::Dev(Dev::Ptr),
            "pipe" => Target::Pipe(sub.to_ascii_lowercase()),
            // the baud rate code of 9,600 is the only option that is not zero; observed: WEB-i reads and sets the options of /t2
            "t2" => Target::Dev(Dev::Serial { opts: (0..128).map(|i| if i == 21 { 0x0E } else { 0 }).collect() }),
            "term" | "slave" => Target::Dev(Dev::Term),
            "cd" => Target::CdPath(volume::plain(sub)),
            _ => Target::CdPath(volume::plain(name)),
        }
    } else {
        // A name without the leading slash that names a device opens that device.
        let (dev, sub) = name.split_once('/').map_or((name, ""), |(a, b)| (a, b));
        match dev.to_ascii_lowercase().as_str() {
            "cd@" | "ap" | "vid" | "ptr" | "pt2" | "pck2" | "pck" | "kb1" | "t2" if sub.is_empty() => resolve(&format!("/{}", name)),
            _ => Target::CdPath(volume::plain(name)),
        }
    }
}

// The driver waits for the disc from 157 lines after the call, 218 lines long
const DRIVE_FROM_LINES: u32 = 157;
pub(crate) const DRIVE_WAIT_LINES: u32 = 218;

// A sector as SS_Raw gives it: from byte 12, after the sync pattern.
const RAW_BYTES: u32 = SECTOR_RAW as u32 - 12;

// Observed with a test title, codes 0x01 to 0x7F on a file and on the raw disc, both boards: the status codes the disc takes; any other fails with E$UnkSvc
fn disc_code(code: u16, set: bool, mono4: bool) -> bool {
    match (set, code) {
        (_, 0x00) | (false, 0x02 | 0x05 | 0x06 | 0x0E | 0x2C) => true,
        (true, 0x2A | 0x2B | 0x2D | 0x2F..=0x3A | 0x46 | 0x48..=0x4C | 0x4E..=0x53 | 0x55..=0x57) => true,
        (true, 0x59 | 0x5A) => mono4,
        (true, 0x54 | 0x64) => !mono4,
        _ => false,
    }
}

impl Kernel {
    // The driver remembers one sector of one directory and searches a longer one from its first sector
    pub(crate) fn read_dir(&mut self, dir: &str, upto: u32) -> u32 {
        let same = self.io.last_dir.as_deref().unwrap_or("").eq_ignore_ascii_case(dir);
        let mut held = if same { Some(self.io.dir_sector) } else { None };
        let mut reads = 0;
        for k in 0..=upto {
            reads += u32::from(held != Some(k));
            held = Some(k);
        }
        self.io.last_dir = Some(dir.to_string());
        self.io.dir_sector = upto;
        reads
    }

    // What an open takes more when it reads a directory
    fn dir_lines(&mut self, h: &dyn Host) -> u32 {
        self.dir_wait = true;
        match (h.mono4(), self.cart.is_some()) {
            // The 5 lines per directory of the path left out
            (false, false) => 259,
            // 3.5 lines less, a seventh 7 more
            (false, true) => 244,
            (true, false) => Self::disc_lines_490(h, DIR_SEEK_LINES_490, 0) + 38 - 164,
            (true, true) => Self::disc_lines_490(h, DIR_SEEK_LINES_490_CART, 0) + 34 - 141,
        }
    }

    // Lines for the directory a file lies in, when the driver has to read it; `load` for F$Load.
    pub(crate) fn new_dir_lines(&mut self, h: &mut dyn Host, path: &str, load: bool) -> u32 {
        let dir = path.trim_matches('/').rsplit_once('/').map_or("", |d| d.0);
        let sector = self.io.vol.clone().map_or(0, |v| v.record_sector(h, path));
        match (self.read_dir(dir, sector), load) {
            (0, _) => 0,
            // A load takes less for it
            (n, true) => n * if h.mono4() { 1300 } else { 245 },
            (n, false) => n * self.dir_lines(h),
        }
    }

    pub(crate) fn is_display(&self, ci: usize, num: u32) -> bool {
        self.path_of(ci, num).and_then(|i| self.io.paths[i].as_ref()).is_some_and(|p| matches!(p.dev, Dev::Vid | Dev::Ptr))
    }

    pub(crate) fn path_dev(&self, ci: usize, num: u32) -> Option<&Dev> {
        self.path_of(ci, num).and_then(|i| self.io.paths[i].as_ref()).map(|p| &p.dev)
    }

    fn path_of(&self, ci: usize, num: u32) -> Option<usize> {
        let p = self.procs[ci].as_ref().unwrap();
        let n = (num & 0xFFFF) as usize;
        if p.sysnum {
            return self.sys_pi(n);
        }
        p.paths.get(n).copied().flatten()
    }

    pub(crate) fn alloc_user_path(&mut self, ci: usize, pi: usize) -> u32 {
        self.alloc_path_no(ci, pi)
    }

    fn alloc_path_no(&mut self, ci: usize, pi: usize) -> u32 {
        let p = self.procs[ci].as_mut().unwrap();
        let n = match p.paths.iter().position(|x| x.is_none()) {
            Some(n) => n,
            None => {
                p.paths.push(None);
                p.paths.len() - 1
            }
        };
        p.paths[n] = Some(pi);
        n as u32
    }

    // OS-9 Technical Manual (driver static storage V_Paths at 0x0A, path descriptor PD_PD, PD_MOD, PD_CNT, PD_DEV, PD_Paths at 0x16): the /vid entry gets static storage listing the caller's open /vid paths; a title may walk that list for its own path.
    fn vid_path_list(&mut self, h: &mut dyn Host, ci: usize, e: u32) {
        const SLOTS: u32 = 8;
        let mut st = h.read_u32(e + 4);
        if st == e || st == 0 {
            let Some((a, n)) = self.mem.alloc_sys(0x81, 0x40 * (SLOTS + 1)) else { return };
            for k in 0..n {
                h.write_u8(a + k, 0);
            }
            st = a;
            h.write_u32(e + 4, st);
        }
        let paths = self.procs[ci].as_ref().map(|p| p.paths.clone()).unwrap_or_default();
        let mut next = 0;
        let mut used = 0;
        for (k, pi) in paths.iter().enumerate().rev() {
            let Some(pi) = pi else { continue };
            if k < 3 || used == SLOTS || !matches!(self.io.paths.get(*pi).and_then(|p| p.as_ref()).map(|p| &p.dev), Some(Dev::Vid)) {
                continue;
            }
            let pd = st + 0x40 * (used + 1);
            used += 1;
            h.write_u16(pd, Self::sys_no(*pi));
            h.write_u8(pd + 2, 3);
            h.write_u8(pd + 3, 1);
            h.write_u32(pd + 4, e);
            h.write_u32(pd + 0x16, next);
            next = pd;
        }
        h.write_u32(st + 0x0A, next);
    }

    pub fn io_call(&mut self, h: &mut dyn Host, ci: usize, call: u16, r: &mut Regs) -> Out {
        if (0x88..=0x8F).contains(&call) {
            if let Some(pi) = self.path_of(ci, r.d[0]) {
                if let Some(Dev::Guest(gp)) = self.io.paths[pi].as_ref().map(|p| p.dev.clone()) {
                    if call == 0x8F {
                        let num = (r.d[0] & 0xFFFF) as usize;
                        self.procs[ci].as_mut().unwrap().paths[num] = None;
                    }
                    return self.gio_call(h, ci, call, gp, r);
                }
            }
        }
        match call {
            0x80 | 0x81 => {
                // I$Attach returns the device table entry in a2 (entries 0x12 bytes apart: driver, static storage, descriptor, file manager, user count word); I$Detach of the entry counts the users down and at 0 clears storage and descriptor.
                if self.io.dev_table == 0 {
                    let Some((a, _)) = self.mem.alloc_sys(0x81, 0x100) else { return Out::Done };
                    for i in 0..0x100 {
                        h.write_u8(a + i, 0);
                    }
                    self.io.dev_table = a;
                }
                if call == 0x80 {
                    let n = cstr(h, r.a[0], 64);
                    r.a[0] = r.a[0].wrapping_add(n.len() as u32);
                    let key = n.trim_start_matches('/').split(['/', '@']).next().unwrap_or("").to_string();
                    let i = match self.io.dev_names.iter().position(|d| *d == key) {
                        Some(i) => i,
                        None => {
                            self.io.dev_names.push(key.clone());
                            let i = self.io.dev_names.len() - 1;
                            let e = self.io.dev_table + i as u32 * 0x12;
                            // Before the title attaches, the /cd entry carries 3 users and the /ap entry 1.
                            h.write_u32(e, 0x0042_95C0);
                            h.write_u32(e + 4, e);
                            h.write_u32(e + 8, e);
                            h.write_u32(e + 12, 0x0041_2A3A);
                            h.write_u16(e + 16, match key.as_str() { "cd" => 3, _ => 1 });
                            i
                        }
                    };
                    let e = self.io.dev_table + i as u32 * 0x12;
                    let u = h.read_u16(e + 16);
                    h.write_u16(e + 16, u.wrapping_add(1));
                    if key == "cd" && u == 0 {
                        self.io.remount = true;
                        if !h.mono4() {
                            self.restart_disc_alarm(h);
                        }
                        // the driver starts again without a directory (no path has this name); on the 490 the launcher keeps it running
                        if !h.mono4() {
                            self.io.last_dir = Some("/".to_string());
                        }
                        // The attach that starts the disc driver again takes 163 to 165 lines, 194 without a cartridge
                        self.extra_lines += if self.cart.is_some() { 67 } else { 87 };
                        // The driver sets its alarm again, now in general memory; with the cartridge it fits in memory the driver gave back
                        if self.cart.is_none() && !h.mono4() {
                            self.mem.alloc_user(0, crate::kernel::ALARM_BYTES);
                        }
                    }
                    // 95 to 98 lines for the disc and the audio processor, 68 to 73 for the display
                    self.extra_lines += if self.cart.is_some() && matches!(key.as_str(), "cd" | "ap") { 29 } else { 0 };
                    if key == "vid" {
                        self.vid_path_list(h, ci, e);
                    }
                    r.a[2] = e;
                } else {
                    let e = r.d[0];
                    if e >= self.io.dev_table && e < self.io.dev_table + 0x100 {
                        let u = h.read_u16(e + 16).saturating_sub(1);
                        h.write_u16(e + 16, u);
                        if u == 0 {
                            // The last detach of /cd takes 31 to 33 lines, of /ap 62, or 74 without a cartridge
                            self.extra_lines += match self.io.dev_names.get(((e - self.io.dev_table) / 0x12) as usize).map(|n| n.as_str()) {
                                Some("ap") => if self.cart.is_some() { 37 } else { 49 },
                                _ => 7,
                            };
                            h.write_u32(e + 4, 0);
                            h.write_u32(e + 8, 0);
                            // The stopped driver's alarm block is free before the title returns its next block.
                            if self.cart.is_none() && !h.mono4() && self.io.dev_names.get(((e - self.io.dev_table) / 0x12) as usize).is_some_and(|n| n == "cd") {
                                self.mem.unreserve(crate::layout::REATTACH_HOLE);
                            }
                        }
                    }
                }
                Out::Done
            }
            0x82 => match self.path_of(ci, r.d[0]) {
                Some(pi) => {
                    self.io.dup(pi);
                    let n = self.alloc_path_no(ci, pi);
                    r.d[0] = (r.d[0] & 0xFFFF_0000) | n;
                    Out::Done
                }
                None => Out::Err(E_BPNUM),
            },
            0x83 | 0x84 => self.io_open(h, ci, r, call == 0x83),
            // I$ChgDir leaves a0 at the start of the name
            0x86 => {
                self.extra_lines += if h.mono4() { 0 } else { 23 };
                // OS-9 Technical Manual, I$ChgDir: mode bit 2 changes the execution directory, bits 0 and 1 the data directory
                let name = cstr(h, r.a[0], 64);
                let exec = r.d[0] & 4 != 0;
                let dir = self.in_dir(ci, &name, exec);
                if let (Target::CdPath(p), Some(vol)) = (resolve(&dir), self.io.vol.clone()) {
                    if !p.trim_matches('/').is_empty() && !vol.lookup(h, None, &p).is_some_and(|e| e.dir) {
                        return Out::Err(E_PNNF);
                    }
                }
                let dirs = &mut self.procs[ci].as_mut().unwrap().dirs;
                if exec {
                    dirs.1 = dir.clone();
                }
                if r.d[0] & 3 != 0 {
                    dirs.0 = dir;
                }
                Out::Done
            }
            0x8F => {
                let num = (r.d[0] & 0xFFFF) as usize;
                let p = self.procs[ci].as_mut().unwrap();
                match p.paths.get_mut(num).and_then(|x| x.take()) {
                    Some(pi) => {
                        // Closing the path of a running play ends it and signals the play control block.
                        if let Some(i) = self.plays.iter().position(|pl| pl.path == pi) {
                            self.abort_play(h, ci, i);
                        }
                        let vid = matches!(self.io.paths[pi].as_ref().map(|p| &p.dev), Some(Dev::Vid));
                        // Closing a disc path takes 46 to 50 lines, 57 to 63 without a cartridge
                        self.extra_lines += if matches!(self.io.paths[pi].as_ref().map(|p| &p.dev), Some(Dev::Cd { .. } | Dev::CdRaw { .. })) { 13 } else { 0 };
                        // 5 to 10 lines for an inherited path another process still holds, 5 to 7 in titles
                        self.close_shared = self.io.paths[pi].as_ref().is_some_and(|p| p.refs > 1);
                        // 75 to 86 lines, 71 with a cartridge
                        self.extra_lines += if vid && !self.close_shared { if self.cart.is_some() { 33 } else { 38 } } else { 0 };
                        self.close_path(h, pi);
                        // The extension module is released when the owning path closes
                        if vid && self.io.paths[pi].is_none() && self.ext.is_some_and(|e| e.path == pi) {
                            self.release_ext(h);
                        }
                        Out::Done
                    }
                    None => Out::Err(E_BPNUM),
                }
            }
            0x88 => {
                let Some(pi) = self.path_of(ci, r.d[0]) else { return Out::Err(E_BPNUM) };
                match self.io.paths[pi].as_mut().map(|p| &mut p.dev) {
                    Some(Dev::Cd { pos, .. }) | Some(Dev::NvrFile { pos, .. }) | Some(Dev::Nvr { pos }) | Some(Dev::CdRaw { pos }) => {
                        *pos = r.d[1];
                        Out::Done
                    }
                    _ => Out::Done,
                }
            }
            0x89 | 0x8B => self.io_read(h, ci, r, call == 0x8B),
            0x87 => self.io_delete(h, r),
            0x8A | 0x8C => self.io_write(h, ci, r, call == 0x8C),
            0x8D => self.io_stat(h, ci, r, false),
            0x8E => self.io_stat(h, ci, r, true),
            _ => Out::Err(E_UNKSVC),
        }
    }

    // A name without a leading slash counts from the current directory (OS-9 Technical Manual, path lists).
    pub(crate) fn in_dir(&self, ci: usize, name: &str, exec: bool) -> String {
        let dirs = self.procs[ci].as_ref().map(|p| &p.dirs);
        let dir = dirs.map_or("", |d| if exec { &d.1 } else { &d.0 });
        match !name.starts_with('/') && !dir.is_empty() && matches!(resolve(name), Target::CdPath(_)) {
            true => format!("{}/{name}", dir.trim_end_matches('/')),
            false => name.to_string(),
        }
    }

    fn io_open(&mut self, h: &mut dyn Host, ci: usize, r: &mut Regs, create: bool) -> Out {
        let name = cstr(h, r.a[0], 64);
        if let Some(di) = self.guest_desc(h, &name) {
            return self.gio_open(h, ci, r, di);
        }
        let full = self.in_dir(ci, &name, r.d[0] & 4 != 0);
        let dev = match resolve(&full) {
            Target::Dev(d) => d,
            Target::Nv(f) => {
                let mut w = NvWin(h);
                let found = nrf::find(&mut w, &f);
                match (found, create) {
                    (Some(a), false) => {
                        // 18 lines more, 16 with a cartridge
                        if r.d[0] & 2 != 0 {
                            self.extra_lines += if self.cart.is_some() { 16 } else { 18 };
                        }
                        // each file the search passes takes 13 lines, and a player's shell keeps a file of its own before the title's
                        self.extra_lines += match nrf::files_before(&mut NvWin(h), a) {
                            0 => 0,
                            n => 13 * n + 11,
                        };
                        Dev::NvrFile { addr: a, pos: 0 }
                    }
                    // Green Book VII.2.4.2: E$CEF for a name that exists, d2 the initial size; the size counts with and without mode bit 5
                    (Some(_), true) => {
                        r.a[0] = r.a[0].wrapping_add(name.len() as u32);
                        return Out::Err(E_CEF);
                    }
                    (None, true) => match nrf::create(&mut w, &f, r.d[1] as u8) {
                        // A file whose size does not fit is not made
                        Ok(a) => match nrf::set_size(&mut w, a, r.d[2]) {
                            Ok(a) => {
                                self.nv_stamp(h, a, true);
                                Dev::NvrFile { addr: a, pos: 0 }
                            }
                            Err(e) => {
                                nrf::delete(&mut w, a);
                                return Out::Err(e);
                            }
                        },
                        Err(e) => return Out::Err(e),
                    },
                    // A failed open still moves a0 past the name.
                    (None, false) => {
                        r.a[0] = r.a[0].wrapping_add(name.len() as u32);
                        // 195 lines there, 166 with a cartridge
                        if h.mono4() {
                            self.extra_lines += if self.cart.is_some() { 7 } else { 10 };
                        }
                        return Out::Err(E_PNNF);
                    }
                }
            }
            // OS-9 Technical Manual (Pipes): a create of a name that exists gives E$CEF, an open shares the path of the create, 90 bytes unless mode bit 5 gives a size in d2
            Target::Pipe(p) => {
                let made = self.io.paths.iter().position(|q| matches!(q.as_ref().map(|q| &q.dev), Some(Dev::Pipe { name, .. }) if !p.is_empty() && *name == p));
                match (made, create || p.is_empty()) {
                    (Some(_), true) => return Out::Err(E_CEF),
                    (None, false) => {
                        r.a[0] = r.a[0].wrapping_add(name.len() as u32);
                        return Out::Err(E_PNNF);
                    }
                    (Some(pi), false) => {
                        self.io.dup(pi);
                        r.d[0] = self.alloc_path_no(ci, pi);
                        r.a[0] = r.a[0].wrapping_add(name.len() as u32);
                        return Out::Done;
                    }
                    (None, true) => {}
                }
                let room = if create && r.d[0] & 0x20 != 0 && r.d[2] != 0 { r.d[2] } else { PIPE_BYTES };
                Dev::Pipe { name: p, data: Vec::new(), room, sig: None }
            }
            Target::CdPath(p) => {
                let Some(vol) = self.io.vol.clone() else {
                    r.a[0] = r.a[0].wrapping_add(name.len() as u32);
                    return Out::Err(E_PNNF);
                };
                if create {
                    return Out::Err(E_FULL);
                }
                // The first open after the disc driver was replaced reads the disc's tables again
                if self.io.remount && !h.mono4() {
                    self.extra_lines += DISC_TABLE_LINES + 59;
                }
                // OS-9 Technical Manual, I$Open: mode bit 7 opens a directory, here the disc's top one
                let top = p.is_empty() && r.d[0] & 0x80 != 0;
                let found = if top { Some(DirEntry { name: String::new(), lbn: vol.root_lbn, size: vol.root_size, dir: true }) } else { vol.lookup(h, None, &p) };
                match found {
                    Some(e) => {
                        // It is read itself, its place comes from the path table
                        self.extra_lines += match e.dir {
                            true => match self.read_dir(p.trim_matches('/'), 0) {
                                0 => 0,
                                _ => self.dir_lines(h),
                            },
                            // 149 to 153 lines for a file in the root and 159 to 162 two directories down with a cartridge, 174 to 178 and 179 to 186 one down without
                            false => match self.new_dir_lines(h, &p, false) {
                                n if n > 0 && h.mono4() => n,
                                // A quarter of a line for each entry the search passes; directories of the path count only when the driver has to read one
                                n if self.cart.is_some() => {
                                    let search = vol.entries_before(h, &p) / 4;
                                    let dirs = p.trim_matches('/').matches('/').count() as u32;
                                    // the drive's wait starts later by the entries of the sectors before the last one read
                                    self.drive_from = DRIVE_FROM_LINES + self.io.dir_sector * 10;
                                    match (n > 0, name.starts_with('/')) {
                                        (false, _) => search,
                                        (true, true) => (n + 7 * dirs + search).saturating_sub(3),
                                        (true, false) => n + 7 + 5 * dirs + search,
                                    }
                                }
                                n => n + 5 * p.trim_matches('/').matches('/').count() as u32,
                            },
                        };
                        self.extra_lines += if self.cart.is_some() && name.starts_with('/') { 4 } else { 0 };
                        Dev::Cd { e, pos: 0 }
                    }
                    None => {
                        // more than the directory's read and a missing NVRAM name
                        self.extra_lines += self.new_dir_lines(h, &p, false) + if self.cart.is_some() { 33 } else { 30 };
                        r.a[0] = r.a[0].wrapping_add(name.len() as u32);
                        return Out::Err(E_PNNF);
                    }
                }
            }
        };
        // The disc file manager takes 0x800 and 0xB6 bytes of general memory for an open path, the NVRAM file manager 0x3E, until the close.
        let sizes: &[u32] = match dev {
            Dev::Cd { .. } | Dev::CdRaw { .. } => &DISC_PATH,
            Dev::NvrFile { .. } => &[0x3E],
            // The display and pointer driver takes 0x2F bytes for an open path.
            Dev::Vid | Dev::Ptr | Dev::Kb => &[0x2F],
            _ => &[],
        };
        let mem: Vec<(u32, u32)> = [PD_BYTES].iter().chain(sizes).filter_map(|&n| self.mem.alloc_user(0, n)).collect();
        // Opening the first display path starts the 490's pointer driver, with storage 0xF0 below the path's 0x30 block.
        if h.mono4() && matches!(dev, Dev::Vid | Dev::Ptr) && !self.io.display_open() {
            self.io.ptr_mem = self.mem.alloc_user(0, 0xF0);
        }
        // The first path to the key device starts its driver, 0xE0 bytes; the 490's launcher holds that device open, but /kb1 starts a driver of 0x1D0 bytes there.
        if matches!(dev, Dev::Kb) && self.io.key_mem.is_none() && (!h.mono4() || name.contains("kb1")) {
            self.io.key_mem = self.mem.alloc_user(0, if h.mono4() { 0x1D0 } else { 0xE0 });
        }
        // 23 more there than /pck2 on the 220, 20 with a cartridge
        if matches!(dev, Dev::Kb) && h.mono4() {
            self.extra_lines += if self.cart.is_some() { 20 } else { 23 };
        }
        if matches!(dev, Dev::Cd { .. }) {
            self.disc_block(h.mono4());
        }
        let pi = self.io.open_path(dev);
        self.io.paths[pi].as_mut().unwrap().mem = mem;
        let n = self.alloc_path_no(ci, pi);
        // The path number fills the whole of d0 (a title may keep it as a long).
        r.d[0] = n;
        // observed (400 opens in the logs of both boards): behind the name, but behind `/cd` for `/cd@` and behind the slash for `/ap`
        let past = match name.as_str() {
            "/cd@" | "cd@" => name.len() as u32 - 1,
            "/ap" => 1,
            _ => name.len() as u32,
        };
        r.a[0] = r.a[0].wrapping_add(past);
        Out::Done
    }

    // Bytes out of a pipe; the caller waits while fewer are there than it wants and another path holder can send more (OS-9 Technical Manual, Pipes).
    fn pipe_read(&mut self, h: &mut dyn Host, pi: usize, r: &mut Regs, line: bool) -> Out {
        let Some(PathEnt { dev: Dev::Pipe { data, room, .. }, refs, .. }) = self.io.paths[pi].as_mut() else { return Out::Err(E_BPNUM) };
        let cr = data.iter().position(|&b| line && b == b'\r').map(|i| i + 1);
        let n = (r.d[1] as usize).min(cr.unwrap_or(usize::MAX));
        if data.len() < n.min(*room as usize) && *refs > 1 {
            // the wait ends behind the call, so the call itself is made again from one step earlier
            r.pc = r.pc.wrapping_sub(4);
            return Out::Block(crate::kernel::State::Until(h.cycles() + PIPE_WAIT_LINES * h.cycles_per_line() as u64));
        }
        if data.is_empty() && n > 0 {
            return Out::Err(E_EOF);
        }
        let out: Vec<u8> = data.drain(..n.min(data.len())).collect();
        out.iter().enumerate().for_each(|(i, &b)| h.write_u8(r.a[0].wrapping_add(i as u32), b));
        r.d[1] = out.len() as u32;
        Out::Done
    }

    // Bytes into a pipe; a full one makes the writer wait, and data that arrives sends the signal of SS_SSig once.
    fn pipe_write(&mut self, h: &mut dyn Host, pi: usize, r: &mut Regs, line: bool) -> Out {
        let Some(PathEnt { dev: Dev::Pipe { name, data, room, sig }, refs, .. }) = self.io.paths[pi].as_mut() else { return Out::Err(E_BPNUM) };
        if r.d[1] as usize > (*room as usize).saturating_sub(data.len()) && !data.is_empty() {
            if name.is_empty() && *refs == 1 {
                return Out::Err(E_WRITE);
            }
            // the wait ends behind the call, so the call itself is made again from one step earlier
            r.pc = r.pc.wrapping_sub(4);
            return Out::Block(crate::kernel::State::Until(h.cycles() + PIPE_WAIT_LINES * h.cycles_per_line() as u64));
        }
        let mut n = 0;
        while n < r.d[1] {
            let b = h.read_u8(r.a[0].wrapping_add(n));
            data.push(b);
            n += 1;
            if line && b == b'\r' {
                break;
            }
        }
        r.d[1] = n;
        if let Some((pid, s)) = if n > 0 { sig.take() } else { None } {
            self.ucm.sig_due.push((h.cycles(), pid, s));
        }
        Out::Done
    }

    // Status calls of a pipe (OS-9 Technical Manual, Pipes: SS_Ready, SS_Size, SS_EOF, SS_SSig and SS_Relea; the others do nothing).
    fn pipe_stat(&mut self, h: &mut dyn Host, ci: usize, pi: usize, r: &mut Regs, set: bool) -> Out {
        let pid = self.procs[ci].as_ref().unwrap().pid;
        let Some(PathEnt { dev: Dev::Pipe { data, room, sig, .. }, .. }) = self.io.paths[pi].as_mut() else { return Out::Err(E_BPNUM) };
        match (r.d[1] & 0xFFFF, set) {
            (0x01, false) if data.is_empty() => return Out::Err(E_NOTRDY),
            (0x01, false) => r.d[1] = data.len() as u32,
            (0x02, false) => r.d[2] = *room,
            (0x02, true) if r.d[2] == 0 => data.clear(),
            (0x06, false) if data.is_empty() => return Out::Err(E_EOF),
            (0x1A, true) if sig.is_some() => return Out::Err(E_NOTRDY),
            (0x1A, true) if data.is_empty() => *sig = Some((pid, r.d[2] as u16)),
            // on the next scanline, when this call is over
            (0x1A, true) => self.ucm.sig_due.push((h.cycles(), pid, r.d[2] as u16)),
            (0x1B, true) => *sig = sig.filter(|s| s.0 != pid),
            _ => {}
        }
        Out::Done
    }

    // Green Book VII.2.2.3.2 (SS_Raw); observed (test title on both boards): the position rounds down to a sector, the read ends with the file, d1 and the low word of d0 hold the bytes read
    fn ss_raw(&mut self, h: &mut dyn Host, pi: usize, r: &mut Regs) -> Out {
        let (lbn, size, pos) = match self.io.paths[pi].as_ref().map(|p| &p.dev) {
            Some(Dev::Cd { e, pos }) => (e.lbn, e.size, *pos),
            Some(Dev::CdRaw { pos }) => (0, u32::MAX / 2, *pos),
            _ => return Out::Err(E_UNKSVC),
        };
        if r.d[2] % RAW_BYTES != 0 {
            return Out::Err(E_DCPRM);
        }
        if r.d[2] == 0 {
            r.d[1] = 0;
            return Out::Done;
        }
        if pos >= size {
            return Out::Err(E_EOF);
        }
        let from = pos / 2048;
        let count = (r.d[2] / RAW_BYTES).min(size.div_ceil(2048) - from);
        let mut raw = [0u8; SECTOR_RAW];
        for i in 0..count {
            if !h.read_sector(lbn + from + i, &mut raw) {
                return Out::Err(E_READ);
            }
            for (k, &b) in raw[12..].iter().enumerate() {
                h.write_u8(r.a[0] + i * RAW_BYTES + k as u32, b);
            }
        }
        // observed (same runs): one sector takes 242 to 244 lines on the 220 and 908 to 1,032 on the 490, where the drive seeks first
        self.extra_lines = if h.mono4() { Self::disc_lines_490(h, READ_SEEK_LINES_490 - 417, count) } else { (count as u64 * h.cycles_per_sector() as u64 / h.cycles_per_line() as u64) as u32 + 27 };
        r.d[1] = count * RAW_BYTES;
        r.d[0] = r.d[0] & 0xFFFF_0000 | r.d[1] & 0xFFFF;
        if let Some(Dev::Cd { pos, .. } | Dev::CdRaw { pos }) = self.io.paths[pi].as_mut().map(|p| &mut p.dev) {
            *pos = ((from + count) * 2048).min(size);
        }
        Out::Done
    }

    fn io_read(&mut self, h: &mut dyn Host, ci: usize, r: &mut Regs, line: bool) -> Out {
        let Some(pi) = self.path_of(ci, r.d[0]) else { return Out::Err(E_BPNUM) };
        let want = r.d[1];
        let dev = self.io.paths[pi].as_ref().unwrap().dev.clone();
        if let Dev::Pipe { .. } = dev {
            return self.pipe_read(h, pi, r, line);
        }
        let is_cd = matches!(dev, Dev::Cd { .. });
        let first = matches!(self.io.paths[pi].as_ref().map(|p| &p.dev), Some(Dev::Cd { pos: 0, .. }));
        let mut line_lines = 50;
        let (data, newpos): (Vec<u8>, u32) = match dev {
            // Green Book VII.2.4.11: the NVRAM device opened as a directory gives a 32-byte record for each file
            Dev::Nvr { pos } => {
                let d: Vec<u8> = nrf::directory(&mut NvWin(h)).into_iter().skip(pos as usize).take(want as usize).collect();
                let n = pos + d.len() as u32;
                (d, n)
            }
            Dev::NvrFile { addr, pos } => {
                let mut w = NvWin(h);
                // The line read takes the time of 0x20 bytes, so the count is a word
                let want = if line { want & 0xFFFF } else { want };
                let mut d = nrf::read(&mut w, addr, pos, want);
                if line {
                    // the time goes by the bytes asked for that the file still has; a multiple of 16 is faster
                    let n = d.len() as u32;
                    let (all, saved) = if self.cart.is_some() { (28, 8) } else { (41, 12) };
                    line_lines = all + n * 96 / 1000 - if n % 16 == 0 { saved } else { 0 };
                    if let Some(i) = d.iter().position(|&b| b == b'\r') {
                        d.truncate(i + 1);
                    }
                } else if !d.is_empty() {
                    // 57 lines for 110 bytes, 88 for 244; with a cartridge 36 for 1 and 65 for 181
                    self.extra_lines += if self.cart.is_some() { 34 + d.len() as u32 * 16 / 100 } else { (32 + d.len() as u32 * 23 / 100).max(44) };
                }
                let n = pos + d.len() as u32;
                (d, n)
            }
            Dev::Cd { e, pos } => {
                let vol = self.io.vol.clone().unwrap();
                let mut d = vol.read(h, &e, pos, want);
                if line {
                    if let Some(i) = d.iter().position(|&b| b == b'\r') {
                        d.truncate(i + 1);
                    }
                }
                let n = pos + d.len() as u32;
                (d, n)
            }
            Dev::CdRaw { pos } => {
                let vol = self.io.vol.clone().unwrap();
                let e = DirEntry { name: String::new(), lbn: 0, size: u32::MAX / 2, dir: false };
                let d = vol.read(h, &e, pos, want);
                let n = pos + d.len() as u32;
                (d, n)
            }
            _ => (Vec::new(), 0),
        };
        if data.is_empty() && want > 0 {
            // 8 lines at the end of an NVRAM file
            self.extra_lines += if line { 0 } else { 7 };
            return Out::Err(E_EOF);
        }
        if is_cd {
            // The first read of a file takes about 1,330 lines more on the 490
            // A first read of part of a sector takes one sector's time, 36 lines as for the raw disc and about 0.042 a byte
            self.extra_lines = if first && !h.mono4() { 242 + data.len() as u32 * 42 / 1000 } else { data.len() as u32 / 10 + if first { 1330 } else { 0 } };
            let (n, from) = (data.len() as u32, newpos - data.len() as u32);
            let sectors = newpos.div_ceil(2048) - from.div_ceil(2048);
            if !h.mono4() && !line && n > 0 && n % 2048 == 0 && from % 2048 == 0 {
                // The sectors' own time and 42 to 48 lines into cartridge memory, 48 to 55 into plane memory with or without a cartridge
                self.extra_lines = (sectors as u64 * h.cycles_per_sector() as u64 / h.cycles_per_line() as u64) as u32 + if r.a[0] >= 0xD0_0000 { 43 } else { 51 };
            }
            if h.mono4() && !line && sectors > 0 {
                // 208 lines per sector and 1,100 to 1,300 for the seek, on every read
                // The read ends 32 lines after one of the drive's sector edges, the first edge 1,066 to 1,158 lines after the call; 65 to 66 lines without a cartridge
                self.extra_lines = Self::disc_lines_490(h, READ_SEEK_LINES_490 + if from % 2048 == 0 { Self::tail_lines(n as usize, true) } else { 0 }, sectors) + if self.cart.is_some() { 32 } else { 65 };
            }
        }
        if line {
            // 1 line longer there on the 220 and 2 on the 490
            self.extra_lines += line_lines + match (self.cart.is_some(), h.mono4()) { (_, true) => 2, (true, false) => 1, _ => 0 };
        }
        for (i, &b) in data.iter().enumerate() {
            h.write_u8(r.a[0].wrapping_add(i as u32), b);
        }
        r.d[1] = data.len() as u32;
        if let Some(p) = self.io.paths[pi].as_mut() {
            match &mut p.dev {
                Dev::NvrFile { pos, .. } | Dev::Nvr { pos } | Dev::Cd { pos, .. } | Dev::CdRaw { pos } => *pos = newpos,
                _ => {}
            }
        }
        Out::Done
    }

    // Open paths follow a file block of `len` bytes that went from `old` behind the others (the later blocks moved down).
    fn nv_moved(&mut self, old: u32, len: u32, new: u32) {
        for p in self.io.paths.iter_mut().flatten() {
            if let Dev::NvrFile { addr, .. } = &mut p.dev {
                *addr = if *addr == old { new } else if *addr > old { *addr - len } else { *addr };
            }
        }
    }

    fn nv_stamp(&mut self, h: &mut dyn Host, a: u32, made: bool) {
        let mut t = Regs { d: [0; 8], ..Default::default() };
        self.f_time(h, &mut t);
        let (time, date) = (t.d[0], t.d[1]);
        let y = (date >> 16).saturating_sub(1900) as u8;
        nrf::stamp(&mut NvWin(h), a, [y, (date >> 8) as u8, date as u8, (time >> 16) as u8, (time >> 8) as u8], made);
    }

    // Green Book VII.2.4.4: the file goes, the others are packed; E$PNNF without it
    fn io_delete(&mut self, h: &mut dyn Host, r: &mut Regs) -> Out {
        let name = cstr(h, r.a[0], 64);
        let Target::Nv(f) = resolve(&name) else { return Out::Err(E_UNKSVC) };
        r.a[0] = r.a[0].wrapping_add(name.len() as u32);
        let mut w = NvWin(h);
        let Some(a) = nrf::find(&mut w, &f) else { return Out::Err(E_PNNF) };
        // OS-9 Technical Manual: E$Share for the delete of an open file
        if self.io.paths.iter().flatten().any(|p| matches!(p.dev, Dev::NvrFile { addr, .. } if addr == a)) {
            return Out::Err(E_SHARE);
        }
        let len = w.long(a + 40);
        let end = nrf::free_addr(&mut w);
        nrf::delete(&mut w, a);
        self.nv_moved(a, len, end - len);
        // Inferred: 200 lines for the blocks that move
        self.extra_lines += if a + len < end { 200 } else { 40 };
        Out::Done
    }

    fn io_write(&mut self, h: &mut dyn Host, ci: usize, r: &mut Regs, line: bool) -> Out {
        let Some(pi) = self.path_of(ci, r.d[0]) else { return Out::Err(E_BPNUM) };
        let n = r.d[1].min(crate::mem::MOST);
        let dev = self.io.paths[pi].as_ref().unwrap().dev.clone();
        match dev {
            Dev::NvrFile { addr, pos } => {
                // no file is longer than the area, so a longer write fails before its bytes are read
                if n > NVRAM4_AREA {
                    return Out::Err(E_WRITE);
                }
                let mut data: Vec<u8> = (0..n).map(|i| h.read_u8(r.a[0].wrapping_add(i))).collect();
                // Green Book VII.2.4.7: I$WriteLn ends with a carriage return
                if let Some(i) = data.iter().position(|&b| line && b == b'\r') {
                    data.truncate(i + 1);
                }
                let n = data.len() as u32;
                r.d[1] = n;
                let mut w = NvWin(h);
                let (grows, len) = (pos.saturating_add(n) > nrf::size(&mut w, addr), w.long(addr + 40));
                let a = match nrf::write(&mut w, addr, pos, &data) {
                    Ok(a) => a,
                    Err(e) => return Out::Err(e),
                };
                if a != addr {
                    self.nv_moved(addr, len, a);
                }
                self.nv_stamp(h, a, false);
                if let Some(Dev::NvrFile { pos, .. }) = self.io.paths[pi].as_mut().map(|p| &mut p.dev) {
                    *pos += n;
                }
                // 37 lines for 1 byte inside the file with a cartridge, 64 for 224; 72 for 143 and 84 to 88 for 244 without; a write that grows the file takes 115 and 125 for 8 and 66 bytes, 146 and 148 without a cartridge, 173 for 240
                let n = n.min(1024);
                self.extra_lines += match (grows, self.cart.is_some()) {
                    (false, true) => 30 + n * 12 / 100,
                    (false, false) => 43 + n * 15 / 100,
                    (true, true) => 106 + n * 17 / 100,
                    (true, false) => 137 + n * 13 / 100,
                };
                Out::Done
            }
            Dev::Pipe { .. } => self.pipe_write(h, pi, r, line),
            Dev::Term | Dev::Serial { .. } | Dev::Ptr => Out::Done,
            _ => Out::Err(E_UNKSVC),
        }
    }

    fn io_stat(&mut self, h: &mut dyn Host, ci: usize, r: &mut Regs, set: bool) -> Out {
        let Some(pi) = self.path_of(ci, r.d[0]) else { return Out::Err(E_BPNUM) };
        let code = (r.d[1] & 0xFFFF) as u16;
        let dev = self.io.paths[pi].as_ref().unwrap().dev.clone();
        if let Dev::Pipe { .. } = dev {
            return self.pipe_stat(h, ci, pi, r, set);
        }
        if let Some(Dev::Serial { opts }) = self.io.paths[pi].as_mut().map(|p| &mut p.dev) {
            match (code, set) {
                (0x00, true) => (0..opts.len()).for_each(|i| opts[i] = h.read_u8(r.a[0].wrapping_add(i as u32))),
                (0x00, false) => (0..opts.len()).for_each(|i| h.write_u8(r.a[0].wrapping_add(i as u32), opts[i])),
                // observed (WEB-i, 60,000 polls on the 220): no byte ever waits
                (0x01, false) => return Out::Err(E_NOTRDY),
                _ => {}
            }
            return Out::Done;
        }
        match (code, &dev) {
            (0x02, Dev::Cd { e, .. }) => {
                r.d[2] = e.size;
                return Out::Done;
            }
            (0x02, Dev::NvrFile { addr, .. }) if set => {
                let len = NvWin(h).long(*addr + 40);
                return match nrf::set_size(&mut NvWin(h), *addr, r.d[2]) {
                    Ok(a) => {
                        if a != *addr {
                            self.nv_moved(*addr, len, a);
                        }
                        // a resize copies the file's end and its header
                        self.extra_lines += 98;
                        Out::Done
                    }
                    Err(e) => Out::Err(e),
                };
            }
            (0x02, Dev::NvrFile { addr, .. }) => {
                r.d[2] = nrf::size(&mut NvWin(h), *addr);
                return Out::Done;
            }
            // Green Book figure VII.21, OS-9 Technical Manual: SS_Size sets the size, SS_Attr the attributes, SS_FD and SS_FDInf give d2 bytes of a descriptor
            (0x1C, Dev::NvrFile { addr, .. }) if set => {
                NvWin(h).put(*addr + 45, r.d[2] as u8);
                return Out::Done;
            }
            (0x06, Dev::NvrFile { addr, pos }) => {
                return if *pos >= nrf::size(&mut NvWin(h), *addr) { Out::Err(E_EOF) } else { Out::Done };
            }
            (0x0F, Dev::NvrFile { .. }) | (0x20, Dev::Nvr { .. } | Dev::NvrFile { .. }) if !set => {
                let from = match dev { Dev::NvrFile { addr, .. } if code == 0x0F => addr + 45, _ => r.d[3] };
                for i in 0..(r.d[2] & 0xFFFF).min(256) {
                    let b = NvWin(h).get(from + i);
                    h.write_u8(r.a[0].wrapping_add(i), if i < 16 { b } else { 0 });
                }
                return Out::Done;
            }
            (0x05, Dev::Cd { e, pos }) => {
                r.d[2] = self.play_position(pi, e.lbn).unwrap_or(*pos);
                return Out::Done;
            }
            (0x05, Dev::NvrFile { pos, .. }) | (0x05, Dev::CdRaw { pos }) => {
                r.d[2] = *pos;
                return Out::Done;
            }
            (0x06, Dev::Cd { e, pos }) => {
                return if *pos >= e.size { Out::Err(E_EOF) } else { Out::Done };
            }
            (0x43, Dev::Nvr { .. }) | (0x43, Dev::NvrFile { .. }) => {
                r.d[2] = nrf::free_space(&mut NvWin(h));
                return Out::Done;
            }
            // no option of these devices changes anything here
            (0x00, Dev::NvrFile { .. } | Dev::Nvr { .. } | Dev::Cd { .. }) if set => return Out::Done,
            (0x00, Dev::NvrFile { .. } | Dev::Nvr { .. } | Dev::Cd { .. }) => {
                for i in 0..128 {
                    h.write_u8(r.a[0].wrapping_add(i), 0);
                }
                if !matches!(dev, Dev::Cd { .. }) {
                    // Device type, not contiguous, size of the NVRAM; observed: cdinterlink takes the size from the word at 2 of the device path
                    h.write_u8(r.a[0], 0x0A);
                    let size = nrf::Store::area(&mut NvWin(h));
                    h.write_u16(r.a[0].wrapping_add(2), size as u16);
                }
                // Green Book figure VII.24 (device class 5, bytes per error bit, discs, channel mask, file name); the library reads a directory only from class 1 or 5
                if let Dev::Cd { e, .. } = &dev {
                    for (i, b) in [(0, 5), (2, 2), (3, 1), (14, 0xFF), (15, 0xFF), (16, 0xFF), (17, 0xFF)] {
                        h.write_u8(r.a[0].wrapping_add(i), b);
                    }
                    for (i, b) in e.name.bytes().take(32).enumerate() {
                        h.write_u8(r.a[0].wrapping_add(18 + i as u32), b);
                    }
                }
                return Out::Done;
            }
            // SS_Enable succeeds on /cd@ and fails with E$UnkSvc on /vid.
            (0x39, Dev::CdRaw { .. } | Dev::Cd { .. }) => return Out::Done,
            // 5,250 lines on the 490 and 15,406 on the 220; the 220 keeps a shorter value, and the start field makes up for it.
            (0x3A, _) if set => {
                // Green Book VII.3.1.5.4 (SS_ReadTOC: d2 bytes, a0 buffer); 5 bytes for A0, A1, A2 and each track, the rest of the buffer left alone
                for (i, b) in h.toc().into_iter().flatten().take(r.d[2] as usize).enumerate() {
                    h.write_u8(r.a[0].wrapping_add(i as u32), b);
                }
                self.extra_lines = if h.mono4() { 5240 } else { 1320 };
                return Out::Done;
            }
            (0x2D, Dev::Cd { .. } | Dev::CdRaw { .. }) if set => return self.ss_play(h, ci, pi, r),
            (0x2F, Dev::Cd { .. } | Dev::CdRaw { .. }) if set => return self.ss_raw(h, pi, r),
            // observed (test title on both boards): a second Red Book play while one runs fails with 0x00FA
            (0x32, Dev::Cd { .. } | Dev::CdRaw { .. }) if set && self.cdda.is_some() => return Out::Err(E_IDLL),
            (0x32, Dev::CdRaw { pos }) if set => return self.ss_cdda(h, *pos, r.d[2], r.a[0]),
            (0x31, Dev::Cd { .. }) if set => return self.ss_abort(h, ci, pi),
            (0x33, Dev::Cd { .. } | Dev::CdRaw { .. }) if set => return self.ss_pause(h),
            (0x37, Dev::Cd { .. } | Dev::CdRaw { .. }) if set => return self.ss_cont(h),
            // SS_Abort on the raw disc path ends the Red Book play.
            (0x31, Dev::CdRaw { .. }) if set => {
                if self.plays.iter().any(|p| p.path == pi) {
                    return self.ss_abort(h, ci, pi);
                }
                self.end_cdda(h);
                return Out::Done;
            }
            _ => {}
        }
        match dev {
            Dev::Vid => self.vid_stat(h, ci, r, set),
            Dev::Ap => self.ap_stat(h, ci, r, set),
            Dev::Ptr if code == 0x59 => self.ss_pt(h, ci, (r.d[2] & 0xFFFF) as u16, r, set),
            Dev::Kb => Out::Done,
            Dev::Cd { .. } | Dev::CdRaw { .. } if !disc_code(code, set, h.mono4()) => Out::Err(E_UNKSVC),
            // A status request on the standard path 0 fails with E$UnkSvc.
            Dev::Term => Out::Err(E_UNKSVC),
            _ => Out::Done,
        }
    }
}

pub fn mount_disc(io: &mut Io, h: &mut dyn Host) -> bool {
    io.vol = volume::mount(h);
    io.vol.is_some()
}
