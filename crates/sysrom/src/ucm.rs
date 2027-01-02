// Display control (FCT/LCT in plane RAM), pointer and sound-map calls.
use crate::err::*;
use crate::host::*;
use crate::kernel::{Kernel, Out, State};
use crate::layout::*;

pub const NOP: u32 = 0x1000_0000;
pub const ROW_BYTES: u32 = 64;
pub const ROW_SLOTS: u32 = 16;
// The link instruction sits in slot 7 and title columns are 0 to 7 (DC_LLnk).
pub const LINK_SLOT: u32 = 7;

// A field table is its entries and then the line table link; DC_Exec builds a running copy of len + 11 words per plane.
// The plane runs the copy: the entries, then link, one NOP, the first line's columns 1 to 7, column 0 as reload-and-stop, stop (161 entries for a 150-entry table).
const RUN_EXTRA: u32 = 11;
// The title's first call comes 17 lines after the display interrupt, about 14 lines more than an immediate signal
pub(crate) const SIG_LATENCY_LINES: u64 = 14;
const MAP_SIGNAL_LINES: u64 = 38;
const MAP_START_LINES: u64 = 22;
const SIG_ASK_LINES: u64 = 6;
const TICK_SIGNAL_LINES: u64 = 3;
pub const TITLE_COLUMNS: u32 = 8;

// Gain per attenuation index of the player's slave processor (OpenCDI slave model).
const ATTEN_TABLE: [u8; 46] = [
    0xff, 0xe4, 0xcb, 0xb5, 0xa2, 0x90, 0x80, 0x72, 0x66, 0x5b, 0x51, 0x48, 0x40, 0x39, 0x33, 0x2e, 0x29, 0x24, 0x20, 0x1d, 0x1a, 0x17, 0x14, 0x12,
    0x10, 0x0e, 0x0d, 0x0b, 0x0a, 0x09, 0x08, 0x07, 0x06, 0x06, 0x05, 0x05, 0x04, 0x04, 0x03, 0x03, 0x03, 0x02, 0x02, 0x02, 0x02, 0x01,
];

fn atten_gain(b: u8) -> u8 {
    if b & 0x80 != 0 { 0 } else { ATTEN_TABLE.get(b as usize).copied().unwrap_or(0) }
}

#[derive(Clone, Debug)]
pub struct Fct {
    pub id: u16,
    pub plane: u8,
    pub addr: u32,
    pub len: u32,
    pub lct: Option<u16>,
    // Picture address the title gave in a field instruction; the live table carries it in its last slot.
    pub vsr: Option<u32>,
    // Size of the table's block (a two-field table is twice as long).
    pub bytes: u32,
    // Block of the running copy while a plane shows the table, else (0, 0).
    pub run: (u32, u32),
}

impl Fct {
    // A high resolution table is two tables, the first for the even lines, the second for the odd ones.
    fn two(&self) -> bool {
        self.bytes > table_bytes(self.len + 1, false)
    }

    fn halves(&self) -> std::ops::Range<u32> {
        0..1 + self.two() as u32
    }

    // Address of entry n in one half of the table.
    fn entry(&self, half: u32, n: u32) -> u32 {
        self.addr + half * table_bytes(self.len + 1, self.two()) / 2 + n * 4
    }

    // Address of word n in one half of the running copy.
    fn live(&self, half: u32, n: u32) -> u32 {
        self.run.0 + half * table_bytes(self.len + RUN_EXTRA, self.two()) / 2 + n * 4
    }

    // Address of word n after the entries in the running copy.
    fn tail(&self, half: u32, n: u32) -> u32 {
        self.live(half, self.len + n)
    }
}

#[derive(Clone, Debug)]
pub struct Lct {
    pub id: u16,
    pub plane: u8,
    pub addr: u32,
    // rows of one half and whether there are two (Green Book DC_CrLCT, high resolution: the even lines come before the odd ones)
    pub rows: u32,
    pub high: bool,
}

impl Lct {
    // Row of a UCM line: every second line in normal resolution, the line's half in high resolution.
    fn row(&self, line: u32) -> u32 {
        line / 2 + if self.high && line & 1 == 1 { self.rows } else { 0 }
    }

    fn all_rows(&self) -> u32 {
        self.rows * (1 + self.high as u32)
    }

    // First row of the half that a field table's half shows.
    fn top(&self, half: u32) -> u32 {
        if self.high { half * self.rows } else { 0 }
    }
}

#[derive(Clone, Debug)]
pub struct SoundMap {
    pub desc: u32,
}

// A sound map being output: next group of the pass, end of the sector being played, passes left (-1 without end), status block, owner.
#[derive(Clone, Debug)]
pub struct MapOut {
    pub idx: usize,
    pub group: u32,
    pub due: u64,
    pub left: i64,
    pub asy: u32,
    pub pid: u16,
    pub signalled: bool,
    // it waited for another map to end
    pub queued: bool,
}

// State of the graphics cursor (SS_GC): hit point, position, colour long, enabled flag, pattern rows.
#[derive(Default)]
pub struct Gc {
    pub hit: (i32, i32),
    pub pos: (i32, i32),
    pub position: u32,
    pub color: u32,
    pub on: bool,
    pub pattern: [u16; 16],
}

#[derive(Default)]
pub struct Ucm {
    pub gc: Gc,
    pub fcts: Vec<Fct>,
    pub lcts: Vec<Lct>,
    // the two field table numbers of the driver's own programs, (0, 0) before the first show call
    pub own_fct: (u16, u16),
    pub ssig: Option<(u16, u16, u32)>,
    // when it was asked for
    pub ssig_at: u64,
    pub sig_due: Vec<(u64, u16, u16)>,
    pub pt_sig: Option<(u16, u16)>,
    pub pt_last: (i32, i32, u8),
    // 490: the position last reported by the input, and the driver's own
    pub pt_490: Option<((i32, i32), (i32, i32))>,
    // the last pointer read or set of a title's own call: process, cycle, position of a set
    pub pt_call: Option<(u16, u64, Option<u32>)>,
    // PT_Org's origin, which reads and set positions count from
    pub pt_org: (i32, i32),
    pub maps: Vec<SoundMap>,
    pub map_out: Option<MapOut>,
    pub map_pending: Option<(usize, u32, u16)>,
    pub drawmaps: u32,
    // the volume was set (0x3D) since the last program ended
    pub volume_set: bool,
    // interlace mode that DC_Intl sets, and the time it changes
    pub intl: Option<(u64, bool)>,
}

impl Ucm {
    pub fn release_owner(&mut self, pid: u16) {
        self.sig_due.retain(|d| d.1 != pid);
        if self.ssig.is_some_and(|s| s.0 == pid) {
            self.ssig = None;
        }
        if self.pt_sig.is_some_and(|s| s.0 == pid) {
            self.pt_sig = None;
        }
    }
}

// Size of a field table of n words; one for two fields (d5 = 1 at DC_CrFCT) is two tables, each a multiple of 8 bytes (3 entries take 0x20 and their running copy 0x70; 142 entries take 0x480).
fn table_bytes(n: u32, two: bool) -> u32 {
    if two { (n * 4).next_multiple_of(8) * 2 } else { n * 4 }
}

// Words with code 0 (stop) that a title writes into its table are NOPs in the running copy, so the field program goes on.
fn live(v: u32) -> u32 {
    if v >> 28 == 0 { NOP } else { v }
}

fn plane_base(plane: u8) -> u32 {
    if plane == 0 { PLANE_A } else { PLANE_B }
}

fn color(plane: u8) -> u8 {
    if plane == 0 { 0x80 } else { 0x81 }
}

fn buttons(b: u8) -> u8 {
    (b & 3) | if b & 4 != 0 { 3 } else { 0 }
}

// Display control of the first plane: display, both programs on; the bit for interlaced fields (MCD212 datasheet, DCR1 SM).
const DISPLAY_ON: u16 = 0xC300;
const INTERLACED: u16 = 0x1000;

// Resets the display chip to the state the field programs expect before a title starts.
pub fn init_display(h: &mut dyn Host) {
    let w = |h: &mut dyn Host, reg: u32, v: u16| h.write_u16(0x4F_FFE0 + reg, v);
    w(h, 0x10, 0x0001);
    w(h, 0x00, 0x0003);
    w(h, 0x12, DISPLAY_ON);
    w(h, 0x02, 0x0320);
    w(h, 0x18, 0x0200);
    w(h, 0x08, 0x0220);
    // No display interrupt reaches the video driver during start-up until a title's first DC_Exec: the idle field program raises none.
    // The driver's own field program of a plane selects run-length data, shows one blank line and its line program reloads itself, so the chip never walks on through memory.
    // Before the application's first table: coding 101313, transparency 800008, colour banks 0 and 3, transparent colours 070707; a title that never sets plane B's bank shows from bank 3.
    let state_a = [0xC010_1313, 0xC180_0008, 0xC300_0000, 0xC407_0707];
    let state_b = [0xC300_0003, 0xC607_0707, NOP, NOP];
    for (base, [s0, s1, s2, s3], weight) in [(PLANE_A, state_a, NOP), (PLANE_B, state_b, 0xDC00_0000)] {
        let words = [s0, s1, s2, s3, 0x7800_0402, weight, 0x2000_0000 | IDLE_LINE, 0x5000_0000 | IDLE_PIXELS, 0x4000_0000 | IDLE_PIXELS, 0x3000_0000 | IDLE_LINE, 0x8000_0000, 0x3000_0000 | HOLD_LINE];
        for (i, v) in words.into_iter().enumerate() {
            h.write_u32(base + IDLE_PROGRAM + i as u32 * 4, v);
        }
        h.write_u32(base + ICA_EVEN, 0x4000_0000 | IDLE_PROGRAM);
        h.write_u32(base + ICA_ODD, 0x4000_0000 | IDLE_PROGRAM);
    }
}

impl Kernel {
    // The lowest free field table number other than `not`; 1 and 2 are the system's, a title's first one is 3. None left: the driver's own are given back.
    fn free_fct(&mut self, not: u16) -> u16 {
        if self.ucm.fcts.is_empty() {
            self.ucm.own_fct = (0, 0);
        }
        let own = self.ucm.own_fct;
        (3..).find(|&n| n != not && n != own.0 && n != own.1 && self.ucm.fcts.iter().all(|f| f.id != n)).unwrap()
    }

    fn fct_idx(&self, id: u32) -> Option<usize> {
        self.ucm.fcts.iter().position(|f| f.id as u32 == (id & 0xFFFF))
    }

    fn lct_idx(&self, id: u32) -> Option<usize> {
        self.ucm.lcts.iter().position(|f| f.id as u32 == (id & 0xFFFF))
    }

    // The field program runs on past the FCT into the first LCT row, columns in order; a picture address in any column (or the FCT's own) reads NOP there and is the list's last word, reload-and-stop.
    fn mirror_row(h: &mut dyn Host, f: &Fct, half: u32, l: Option<&Lct>) {
        if f.run.0 == 0 {
            return;
        }
        let mut start = f.vsr;
        for col in 0..LINK_SLOT {
            let mut v = l.map_or(NOP, |l| h.read_u32(Self::row_addr(l, l.top(half)) + col * 4));
            if v >> 28 == 4 {
                start = Some(v & 0x0FFF_FFFF);
                v = NOP;
            }
            h.write_u32(f.tail(half, 1 + col), v);
        }
        h.write_u32(f.tail(half, 1 + LINK_SLOT), NOP);
        h.write_u32(f.tail(half, 2 + LINK_SLOT), start.map_or(NOP, |a| 0x5000_0000 | a));
    }

    // A new first line of a table goes to the running copies that show it.
    fn mirror_line(&self, h: &mut dyn Host, l: &Lct, row: u32) {
        for f in self.ucm.fcts.iter().filter(|f| f.lct == Some(l.id)) {
            for half in f.halves().filter(|&n| l.top(n) == row) {
                Self::mirror_row(h, f, half, Some(l));
            }
        }
    }

    // DC_Exec: the plane shows table i; its running copy replaces the one of the table shown before (a later exec of the same table takes no new memory).
    fn run_fct(&mut self, h: &mut dyn Host, i: usize) -> bool {
        if self.ucm.fcts[i].run.0 != 0 {
            return true;
        }
        let (plane, len) = (self.ucm.fcts[i].plane, self.ucm.fcts[i].len);
        let two = self.ucm.fcts[i].two();
        let Some(run) = self.mem.alloc_user(color(plane), table_bytes(len + RUN_EXTRA, two)) else { return false };
        self.stop_plane(plane);
        self.ucm.fcts[i].run = run;
        let f = self.ucm.fcts[i].clone();
        let top = f.lct.and_then(|id| self.lct_idx(id as u32)).map(|l| self.ucm.lcts[l].clone());
        for half in f.halves() {
            for k in 0..len {
                let v = h.read_u32(f.entry(half, k));
                h.write_u32(f.live(half, k), live(v));
            }
            let link = h.read_u32(f.entry(half, len));
            h.write_u32(f.tail(half, 0), link);
            h.write_u32(f.tail(half, RUN_EXTRA - 1), 0);
            Self::mirror_row(h, &f, half, top.as_ref());
        }
        true
    }

    // Returns the running copy of the table a plane shows.
    fn stop_plane(&mut self, plane: u8) {
        for f in self.ucm.fcts.iter_mut().filter(|f| f.plane == plane && f.run.0 != 0) {
            self.mem.free(f.run.0, f.run.1);
            f.run = (0, 0);
        }
    }

    // A picture address instruction in a title's field table reads NOP in the live list and becomes the list's last word, reload-and-stop.
    // Calls that wait for the display return at line 36 on PAL and 26 on NTSC.
    fn return_line(h: &mut dyn Host) -> u32 {
        if h.lines_per_field() < 300 { 25 } else { 35 }
    }

    // A title's DC_Intl returns 20 lines later and its DC_Exec 16 when the module's alarm ran during the wait
    pub(crate) fn alarm_in_display_wait(&mut self, h: &mut dyn Host) {
        self.extend_display_waits(h, |p, _| if p.regs.d[2] & 0xFFFF == 0x0F { 20 } else { 16 });
    }

    // The title's own signal line 34 interrupts the return of DC_Exec at line 36 and takes 6 lines from it
    pub(crate) fn signal_in_display_wait(&mut self, h: &mut dyn Host) {
        let near = 25 * h.cycles_per_line() as u64;
        self.extend_display_waits(h, |p, left| if p.regs.d[2] & 0xFFFF == 0x0E && left <= near { 6 } else { 0 });
    }

    fn extend_display_waits(&mut self, h: &mut dyn Host, lines: impl Fn(&crate::kernel::Proc, u64) -> u64) {
        if !self.cost || self.cart.is_some() {
            return;
        }
        for p in self.procs.iter_mut().flatten().filter(|p| !p.regs.sup && !p.sysnum) {
            if let State::Until(t) = p.state {
                if t > h.cycles() {
                    p.state = State::Until(t + lines(p, t - h.cycles()) * h.cycles_per_line() as u64);
                }
            }
        }
    }

    fn put_fct(&mut self, h: &mut dyn Host, i: usize, n: u32, v: u32) {
        let stored = if v >> 28 == 4 { NOP } else { v };
        let f = self.ucm.fcts[i].clone();
        for half in f.halves() {
            h.write_u32(f.entry(half, n), stored);
            if f.run.0 != 0 {
                h.write_u32(f.live(half, n), live(stored));
            }
        }
        if v >> 28 != 4 {
            return;
        }
        self.ucm.fcts[i].vsr = Some(v & 0x003F_FFFF);
        let f = self.ucm.fcts[i].clone();
        let top = f.lct.and_then(|id| self.lct_idx(id as u32)).map(|l| self.ucm.lcts[l].clone());
        for half in f.halves() {
            Self::mirror_row(h, &f, half, top.as_ref());
        }
    }

    fn row_addr(l: &Lct, row: u32) -> u32 {
        l.addr + row * ROW_BYTES
    }

    // First and end group of what a map plays, whole sectors of 18 groups: the loop region, or the whole map without loop points (Green Book VII SM_Out, SD_Loop).
    fn map_region(h: &mut dyn Host, desc: u32) -> (u32, u32) {
        let groups = (h.read_u16(desc + 26) as u32).max(1).div_ceil(18) * 18;
        if h.read_u16(desc + 6) == 0 {
            return (0, groups);
        }
        let (s, e) = (h.read_u16(desc + 2) as u32 / 18 * 18, (h.read_u16(desc + 4) as u32 / 18 + 1) * 18);
        if s < e && s < groups { (s, e.min(groups)) } else { (0, groups) }
    }

    fn map_passes(h: &mut dyn Host, desc: u32) -> i64 {
        let n = h.read_u16(desc + 6) as i16 as i64;
        if n < 0 { -1 } else { n.max(1) }
    }

    // Hands one sector (18 groups from `group`) of a map to the audio processor and returns its playing time in cycles.
    fn map_emit(&mut self, h: &mut dyn Host, idx: usize, group: u32) -> u64 {
        // A title may rewrite address, size, groups and loop points in the descriptor, and the next SM_Out plays them.
        let desc = self.ucm.maps[idx].desc;
        let addr = h.read_u32(desc + 10);
        let payload: Vec<u8> = (group * 128..(group + 18) * 128).map(|i| h.read_u8(addr + i)).collect();
        let c = h.read_u8(desc + 30);
        let rate = if (c & 0x0C) == 0x04 { 18900 } else { 37800 };
        let (stereo, eight) = (c & 1 == 1, (c & 0x30) == 0x10);
        h.audio_map_groups(&payload, stereo, eight, rate);
        Self::map_sector_time(h, c)
    }

    // Playing time of a sector: groups x units x 28 samples per channel at the sample rate (Green Book VII.2.2.4, ADPCM levels).
    fn map_sector_time(h: &dyn Host, c: u8) -> u64 {
        let (rate, stereo, eight) = (if (c & 0x0C) == 0x04 { 18900 } else { 37800 }, c & 1 == 1, (c & 0x30) == 0x10);
        let units = if eight { 4 } else { 8 };
        let per_channel = 18 * units * 28 / if stereo { 2 } else { 1 };
        (per_channel * 75 * h.cycles_per_sector() as u64 / rate as u64).max(1)
    }

    // Starts a map at cycle `at`; `next` when the sound interrupt starts it, not a call.
    fn map_begin(&mut self, h: &mut dyn Host, (idx, asy, pid): (usize, u32, u16), at: u64, next: bool) {
        let desc = self.ucm.maps[idx].desc;
        let (left, g0) = (Self::map_passes(h, desc), Self::map_region(h, desc).0);
        let len = self.map_emit(h, idx, g0);
        h.write_u32(desc + 22, asy);
        let mut m = MapOut { idx, group: g0 + 18, due: at + len, left, asy, pid, signalled: false, queued: false };
        self.map_position(h, &m);
        // A map of one sector is finished when it starts
        if self.last_sector(h, &m) {
            self.map_finished(h, &mut m, next);
        }
        self.ucm.map_out = Some(m);
    }

    // The driver hands out one sector ahead of the playing one; +28 is the next group to hand out, +18 its address and +8 one while there is one, else both zero, +22 the status block
    fn map_position(&self, h: &mut dyn Host, m: &MapOut) {
        let desc = self.ucm.maps[m.idx].desc;
        let end = Self::map_region(h, desc).1;
        let next = (m.group + 18).min(end);
        let more = next < end;
        let addr = if more { h.read_u32(desc + 10) + next * 128 } else { 0 };
        h.write_u16(desc + 8, more as u16);
        h.write_u32(desc + 18, addr);
        h.write_u16(desc + 28, next as u16);
    }

    pub fn map_out_start(&mut self, h: &mut dyn Host, idx: usize, asy: u32, pid: u16) {
        let Some(mut m) = self.ucm.map_out.clone() else {
            // The sound starts towards the end of the call
            let at = h.cycles() + if self.cost && !h.mono4() { MAP_START_LINES * h.cycles_per_line() as u64 } else { 0 };
            return self.map_begin(h, (idx, asy, pid), at, false);
        };
        // A new map cuts the old one off at the next sector, and the old one's block is marked finished at the call.
        if !m.signalled && !self.last_sector(h, &m) {
            self.map_finished(h, &mut m, false);
            self.ucm.map_out = Some(m);
        }
        self.ucm.map_pending = Some((idx, asy, pid));
    }

    // The time of a sector of the map that plays, the end of the current one, how many come after it and how many the map has.
    pub(crate) fn map_left(&self, h: &mut dyn Host) -> Option<(u64, u64, u64, u64)> {
        let m = self.ucm.map_out.as_ref()?;
        let desc = self.ucm.maps[m.idx].desc;
        let (g0, g1) = Self::map_region(h, desc);
        let (n, coding) = ((g1 - g0).div_ceil(18) as u64, h.read_u8(desc + 30));
        let after = (g1.saturating_sub(m.group).div_ceil(18) as u64).saturating_add((m.left.max(1) as u64 - 1).saturating_mul(n));
        Some((Self::map_sector_time(h, coding), m.due, after, (Self::map_passes(h, desc).max(1) as u64).saturating_mul(n)))
    }

    fn last_sector(&self, h: &mut dyn Host, m: &MapOut) -> bool {
        m.left == 1 && m.group >= Self::map_region(h, self.ucm.maps[m.idx].desc).1
    }

    fn map_finished(&mut self, h: &mut dyn Host, m: &mut MapOut, irq: bool) {
        m.signalled = true;
        if m.asy == 0 {
            return;
        }
        let stat = h.read_u16(m.asy);
        h.write_u16(m.asy, stat | 1);
        let sig = h.read_u16(m.asy + 2);
        if sig == 0 {
            return;
        }
        // The sound interrupt takes its time from the title, the signal goes after it
        if irq && self.cost && !h.mono4() {
            self.interrupt_lines(h, MAP_SIGNAL_LINES);
            self.ucm.sig_due.push((h.cycles() + MAP_SIGNAL_LINES * h.cycles_per_line() as u64, m.pid, sig));
        } else {
            self.send_signal(h, m.pid, sig);
        }
    }

    pub fn run_map_out(&mut self, h: &mut dyn Host) {
        loop {
            let Some(mut m) = self.ucm.map_out.clone() else { return };
            let now = h.cycles();
            if m.due > now {
                return;
            }
            if let Some(next) = self.ucm.map_pending.take() {
                self.map_begin(h, next, m.due, true);
                if let Some(m) = self.ucm.map_out.as_mut() {
                    m.queued = true;
                }
            } else if self.last_sector(h, &m) {
                self.ucm.map_out = None;
            } else {
                let (g0, g1) = Self::map_region(h, self.ucm.maps[m.idx].desc);
                if m.group >= g1 {
                    m.group = g0;
                    if m.left > 1 {
                        m.left -= 1;
                    }
                }
                m.due += self.map_emit(h, m.idx, m.group);
                m.group += 18;
                self.map_position(h, &m);
                // A map of more than one sector is finished when its last sector starts
                if !m.signalled && self.last_sector(h, &m) {
                    self.map_finished(h, &mut m, true);
                // About 8 and 6 lines from the computing title, as for a disc sector that is only played
                } else if self.cart.is_none() && !h.mono4() {
                    self.sector_irq(h, crate::play::Sector::Heard, 0);
                }
                self.ucm.map_out = Some(m);
            }
        }
    }

    // Green Book VII DC_Intl, the mode has changed in the field in which the call returns
    pub(crate) fn run_interlace(&mut self, h: &mut dyn Host) {
        if let Some((_, on)) = self.ucm.intl.filter(|m| m.0 <= h.cycles()) {
            self.ucm.intl = None;
            h.write_u16(0x4F_FFF2, DISPLAY_ON | if on { INTERLACED } else { 0 });
        }
    }

    // The display signal that an interrupt coming at this time finds asked for: one asked for just before it waits for the next
    pub(crate) fn signal_asked(&self, at: u64, line: u64) -> Option<(u16, u16, u32)> {
        self.ucm.ssig.filter(|_| !self.cost || self.ucm.ssig_at == 0 || self.ucm.ssig_at + SIG_ASK_LINES * line <= at)
    }

    pub fn ucm_irq(&mut self, h: &mut dyn Host, elapsed_lines: u64) {
        if let Some((pid, sig, ignore)) = self.signal_asked(self.video_at, h.cycles_per_line() as u64) {
            if ignore > 0 {
                self.ucm.ssig = Some((pid, sig, ignore - 1));
            } else {
                self.ucm.ssig = None;
                let due = self.tick_holds_signal(h).unwrap_or(h.cycles() + SIG_LATENCY_LINES.saturating_sub(elapsed_lines) * h.cycles_per_line() as u64);
                let room = self.queue_room(h, pid, due) * h.cycles_per_line() as u64;
                self.ucm.sig_due.push((due + room, pid, sig));
            }
        }
    }

    // Whether the display interrupt that comes now, while the title computes, is one that a clock tick holds.
    // When the display interrupt comes 2.2 to 2.8 lines after a tick's edge while the title computes, its signal is seen at the next edge; at 2.0 in two of five fields; never at 1.8 or 3.0
    pub(crate) fn in_tick(&self, h: &dyn Host) -> bool {
        let (t, line) = (Self::tick_cycles(h) as i64, h.cycles_per_line() as i64);
        let since = (self.video_at.saturating_sub(self.boot_tick) as i64 % t) * 100 / line;
        // 1.8 to 2.8 lines after the edge on the 220 and 1.4 to 2.35 on the 490 when the tick ends the title's time slice, a line less when the title got the CPU back after the tick before
        let fresh = self.slice_end == self.tick(h) + 1;
        let (from, to) = match (h.mono4(), h.pal(), fresh) {
            (true, _, false) => (138, 238),
            (true, _, true) => (33, 47),
            (_, true, _) => (210, 290),
            (_, _, false) => (178, 280),
            (_, _, true) => (80, 113),
        };
        let Some(sector) = self.music_lines(h, self.video_at).map(|s| s as i64 * 10) else { return (from..to).contains(&since) };
        // A Red Book sector's interrupt just before the tick puts the tick off until it ends, one right after the tick's start keeps the tick from ending
        let (own, first, last) = if h.mono4() { (1200, 20, 170) } else { (1150, -220, -145) };
        if sector < own && (first..last).contains(&(since - sector)) {
            return true;
        }
        let since = if sector > since && sector - own < since { sector - own } else { since };
        (from..to).contains(&since)
    }

    // The next edge, for a signal or a wake that the tick before holds.
    pub(crate) fn tick_holds_signal(&self, h: &dyn Host) -> Option<u64> {
        if !self.cost || self.cart.is_some() || self.video_held.is_none() {
            return None;
        }
        let (t, line) = (Self::tick_cycles(h), h.cycles_per_line() as u64);
        let since = self.video_at.saturating_sub(self.boot_tick) % t;
        Some(self.video_at - since + t + TICK_SIGNAL_LINES * line)
    }

    // A call of the title before that edge leaves the kernel too: the signal is seen on its return.
    pub(crate) fn release_held_signal(&mut self, h: &dyn Host, pid: u16) {
        // a held signal is due TICK_SIGNAL_LINES after a tick's edge, to the cycle; signals on their way are not
        let (now, t, start) = (h.cycles(), Self::tick_cycles(h), self.boot_tick + TICK_SIGNAL_LINES * h.cycles_per_line() as u64);
        for d in self.ucm.sig_due.iter_mut().filter(|d| d.1 == pid && d.0 > now && d.0 >= start && (d.0 - start) % t == 0) {
            d.0 = now;
        }
    }

    pub fn run_sig_due(&mut self, h: &mut dyn Host) {
        let now = h.cycles();
        let due: Vec<(u16, u16)> = self.ucm.sig_due.iter().filter(|d| d.0 <= now).map(|d| (d.1, d.2)).collect();
        self.ucm.sig_due.retain(|d| d.0 > now);
        for (pid, sig) in due {
            self.send_signal(h, pid, sig);
        }
    }

    // observed (46 positions in seven logs of the 490, with and without a cartridge): a move of up to 127 both ways, or a button alone, counts from the driver's own position, which the title may have set; a longer one comes as a place from 0 to 1023, rounded down
    fn track_pointer(&mut self, h: &mut dyn Host) -> (i32, i32, u8) {
        let (x, y, b) = h.pointer();
        if !h.mono4() {
            return (x, y, b);
        }
        let push = h.pointer_push();
        let own = match self.ucm.pt_490 {
            Some((seen, own)) if (x - seen.0).abs() <= 127 && (y - seen.1).abs() <= 127 => (own.0 + x - seen.0, own.1 + y - seen.1),
            _ => (x * 1023 / 767 * 767 / 1023, y * 1023 / 559 * 559 / 1023),
        };
        let own = ((own.0 + push.0).clamp(0, 767), (own.1 + push.1).clamp(0, 559));
        self.ucm.pt_490 = Some(((x, y), own));
        (own.0, own.1, b)
    }

    pub fn field_start(&mut self, h: &mut dyn Host) {
        let (x, y, b) = self.track_pointer(h);
        let s = (x, y, buttons(b));
        if s != self.ucm.pt_last {
            if let Some((pid, sig)) = self.ucm.pt_sig.take() {
                self.send_signal(h, pid, sig);
            }
        }
        self.ucm.pt_last = s;
        // A player looks at the pointer 4.5 lines into the call, so a call that began just before the field start meets the new report; for a set of the position inferred
        if let Some((pid, _, set)) = self.ucm.pt_call.take().filter(|c| h.cycles() - c.1 <= h.cycles_per_line() as u64 * 9 / 2) {
            match set {
                Some(to) => self.set_position(h, to),
                None => {
                    let (b, at) = self.read_position(h);
                    if let Some(p) = self.procs[pid as usize].as_mut() {
                        p.regs.d[0] = (p.regs.d[0] & 0xFFFF_0000) | b;
                        p.regs.d[1] = at;
                    }
                }
            }
        }
    }

    // The button word and the position a pointer read gives.
    fn read_position(&mut self, h: &mut dyn Host) -> (u32, u32) {
        let (x, y, b) = self.track_pointer(h);
        let (x, y) = (x - self.ucm.pt_org.0, Self::screen_y(h, y) - self.ucm.pt_org.1);
        (0x8000 | buttons(b) as u32, ((x as u32 & 0xFFFF) << 16) | (y as u32 & 0xFFFF))
    }

    fn set_position(&mut self, h: &mut dyn Host, to: u32) {
        // The next read returns the set position
        let y = Self::device_y(h, to as i16 as i32 + self.ucm.pt_org.1);
        let x = (to >> 16) as i16 as i32 + self.ucm.pt_org.0;
        match &mut self.ucm.pt_490 {
            Some((_, own)) => *own = (x, y),
            None => h.set_pointer(x, y),
        }
        // A title that sets the position itself gets no pointer signal for it
        let (x, y, _) = self.track_pointer(h);
        (self.ucm.pt_last.0, self.ucm.pt_last.1) = (x, y);
    }

    // Routing of requests to the title's extension module.
    pub fn vid_stat(&mut self, h: &mut dyn Host, ci: usize, r: &mut Regs, set: bool) -> Out {
        let (code, sub) = (r.d[1] as u16, r.d[2] as u16);
        if set && code == 0x5A {
            return self.install_ext(h, ci, r);
        }
        if self.ext_takes(code, sub) {
            return self.enter_ext(h, ci, r, if set { 1 } else { 2 });
        }
        self.vid_driver(h, ci, r, set)
    }

    // Entries of a field table the driver goes through: up to and with the first stop word.
    pub(crate) fn walked(h: &mut dyn Host, addr: u32, len: u32) -> u32 {
        (0..len).position(|k| h.read_u32(addr + k * 4) >> 28 == 0).map_or(len, |k| k as u32 + 1)
    }

    // The video driver's own requests.
    pub fn vid_driver(&mut self, h: &mut dyn Host, ci: usize, r: &mut Regs, set: bool) -> Out {
        let code = (r.d[1] & 0xFFFF) as u16;
        let sub = (r.d[2] & 0xFFFF) as u16;
        // 28 to 32 lines when its routine reads the pointer and sets the cursor's place and colour, 22 when it only reads the pointer, 16 to 21 without a driver call
        if self.alarm_runs && self.cart.is_none() {
            let lines = match (code, sub) { (0x52, 3 | 4) => 4, (0x59, 0) => 2, _ => 0 };
            self.extend_call_or_load(h, lines, 0);
        }
        match code {
            0x56 if set => self.ss_dc(h, ci, sub, r),
            0x59 => self.ss_pt(h, ci, sub, r, set),
            // SS_DM sub 0 numbers the drawmap description at a0; the id 1, 2, 3 ... comes back in d0.l.
            0x51 if set && sub == 0 => {
                self.ucm.drawmaps += 1;
                r.d[0] = self.ucm.drawmaps;
                // Four blocks in this order: the 0x100-byte descriptor a0 returns, 0x100 bytes more for type 4 (0x80 for type 0x13), the cleared bitmap in colour 0x80 + d3, a table of its line addresses.
                let (kind, width, height) = (r.d[4] & 0xFFFF, r.d[5] >> 16, r.d[5] & 0xFFFF);
                let (line, lines) = (width / 2, height / 2);
                // Without a size in d6 the bitmap is half the width times half the height (3C0 bytes for 8 by 1E0).
                let size = if r.d[6] == 0 { line * lines } else { r.d[6] }.clamp(4, 0x80_0000);
                if r.d[6] == 0 {
                    // The size the driver works out counts, and 0.11 lines per row of its address table
                    self.extra_lines += size.min(0x8_0000) * 843 / 100_000 + lines * 11 / 100;
                }
                let wanted = [(0, 0x100), (0, if kind == 4 { 0x100 } else { 0x80 }), (0x80 + (r.d[3] & 1) as u8, size), (0, lines * 4 + 4)];
                let mut got: Vec<(u32, u32)> = Vec::new();
                for (color, n) in wanted {
                    let Some(b) = self.mem.alloc_user(color, n) else {
                        let fl: Vec<String> = self.mem.banks.iter().map(|b| format!("{:02X}:{:X?}", b.color, b.free_list())).collect();
                        self.log(&format!("DM create size {size} colour {} fails: {}", 0x80 + (r.d[3] & 1), fl.join(" ")));
                        for (a, n) in got {
                            self.mem.free(a, n);
                        }
                        // observed (HAL90 on the 220): no plane memory left for a drawmap
                        return Out::Err(if color == 0 { E_MEMFUL } else { E_NORAM });
                    };
                    for i in 0..b.1 {
                        h.write_u8(b.0 + i, 0);
                    }
                    got.push(b);
                }
                let (d, bm, table) = (got[0].0, got[2].0, got[3].0);
                for i in 0..lines {
                    h.write_u32(table + 4 + i * 4, bm + i * line);
                }
                h.write_u16(d, r.d[0] as u16);
                h.write_u16(d + 2, kind as u16);
                h.write_u32(d + 4, bm);
                h.write_u32(d + 8, table + 4);
                h.write_u32(d + 12, size);
                // The two descriptor types fill these fields differently.
                if kind == 4 {
                    for (k, v) in [1u16, 8, 1, 1].into_iter().enumerate() {
                        h.write_u16(d + 16 + 2 * k as u32, v);
                    }
                } else {
                    for (o, v) in [(0x12, line), (0x14, width), (0x16, lines), (0x1E, width.wrapping_sub(1)), (0x22, lines.wrapping_sub(1))] {
                        h.write_u16(d + o, v as u16);
                    }
                }
                h.write_u32(d + 0x28, 0xFFFF_FFFF);
                h.write_u16(d + 0x2C, 1);
                r.a[0] = d;
                Out::Done
            }
            0x52 if set && sub <= 6 => {
                self.ss_gc(h, sub, r);
                Out::Done
            }
            0x51..=0x58 => Out::Done,
            _ => Out::Err(E_UNKSVC),
        }
    }

    // The cursor changes only through the seven SS_GC requests; position word y in bits 12 to 21 and x in bits 0 to 9, control word bit 23 enable, blink on-time 1 in bits 19 to 21, colour in the low nibble from the top bit of each byte of d3.
    fn ss_gc(&mut self, h: &mut dyn Host, sub: u16, r: &Regs) {
        let (hh, vv) = (((r.d[3] >> 16) & 0xFFFF) as i32, (r.d[3] & 0xFFFF) as i32);
        let g = &mut self.ucm.gc;
        match sub {
            0 => {
                g.pos = (hh, vv);
                // The position register is written by GC_Pos only; a later GC_Ptn with another hit point leaves it.
                let (x, y) = (g.pos.0 - g.hit.0, (g.pos.1 - g.hit.1) / 2);
                g.position = (((y as u32) & 0x3FF) << 12) | ((x as u32) & 0x3FF);
            }
            1 => g.on = true,
            2 => g.on = false,
            3 => {
                g.hit = (hh, vv);
                for i in 0..16 {
                    g.pattern[i] = h.read_u16(r.a[0].wrapping_add(i as u32 * 2));
                }
            }
            4 => g.color = r.d[3],
            _ => {}
        }
        let position = g.position;
        let nib = (0..4).fold(0u32, |a, i| a | (((g.color >> (24 - 8 * i)) as u8 >= 0x80) as u32) << (3 - i));
        let control = 0x08_0000 | if g.on { 0x80_0000 } else { 0 } | nib;
        let pattern = g.pattern;
        h.set_cursor(position, control, &pattern);
    }

    // An NTSC player scales the device's 560 lines to the screen's 480 with a factor a little below 6/7, rounded; origin -40 from the shell adds 40 lines to that
    fn screen_y(h: &dyn Host, y: i32) -> i32 {
        if h.pal() { y } else { (y * 7019 + 4096) >> 13 }
    }

    fn device_y(h: &dyn Host, y: i32) -> i32 {
        if h.pal() { y } else { (y * 8192 + 3509).div_euclid(7019) }
    }

    pub fn ss_pt(&mut self, h: &mut dyn Host, ci: usize, sub: u16, r: &mut Regs, set: bool) -> Out {
        self.track_pointer(h);
        if self.cost && !r.sup && matches!((set, sub), (false, 0) | (true, 3)) {
            self.ucm.pt_call = Some((ci as u16, h.cycles(), set.then_some(r.d[3])));
        }
        match (set, sub) {
            (false, 0) => {
                let (b, at) = self.read_position(h);
                r.d[0] = (r.d[0] & 0xFFFF_0000) | b;
                r.d[1] = at;
                Out::Done
            }
            (true, 1) => {
                self.ucm.pt_sig = Some((ci as u16, r.d[3] as u16));
                Out::Done
            }
            (true, 2) => {
                self.ucm.pt_sig = None;
                Out::Done
            }
            (true, 3) => {
                self.set_position(h, r.d[3]);
                Out::Done
            }
            (true, 4) => {
                self.ucm.pt_org = ((r.d[3] >> 16) as i16 as i32, r.d[3] as i16 as i32);
                Out::Done
            }
            _ => Out::Err(E_UNKSVC),
        }
    }

    pub(crate) fn ss_dc(&mut self, h: &mut dyn Host, ci: usize, sub: u16, r: &mut Regs) -> Out {
        match sub {
            0x00 => {
                let plane = (r.d[3] & 1) as u8;
                let len = r.d[4] & 0xFFFF;
                // One word more than the entries.
                let bytes = table_bytes(len + 1, r.d[5] & 0xFFFF != 0);
                let Some((addr, _)) = self.mem.alloc_user(color(plane), bytes) else { return Out::Err(E_MEMFUL) };
                for i in 0..bytes / 4 {
                    h.write_u32(addr + i * 4, NOP);
                }
                let id = self.free_fct(0);
                self.log(&format!("f={} CrFCT id {id} plane {plane} at {addr:06X} len {len}", h.field() + 1));
                // A field table without a linked line table runs a line program that only reloads itself
                let f = Fct { id, plane, addr, len, lct: None, vsr: None, bytes, run: (0, 0) };
                for half in f.halves() {
                    h.write_u32(f.entry(half, len), 0x2000_0000 | HOLD_LINE);
                }
                self.ucm.fcts.push(f);
                r.d[0] = (r.d[0] & 0xFFFF_0000) | id as u32;
                Out::Done
            }
            0x02 => {
                let Some(i) = self.fct_idx(r.d[3]) else { return Out::Err(E_UNID) };
                let f = self.ucm.fcts[i].clone();
                let (start, n) = (r.d[4] & 0xFFFF, r.d[5] & 0xFFFF);
                // A write of zero instructions fails with 0x0600.
                if n == 0 {
                    return Out::Err(0x0600);
                }
                if start + n > f.len {
                    return Out::Err(E_DCPRM);
                }
                for k in 0..n {
                    let v = h.read_u32(r.a[0].wrapping_add(k * 4));
                    self.put_fct(h, i, start + k, v);
                }
                // A shown table costs by its length up to a stop word (32, 150, 200, 350 entries: 21, 39, 53, 76 lines) and a little by the entries written, a hidden one by the entries only; a stop word early in the table shortens it
                let walked = Self::walked(h, f.addr, f.len);
                self.extra_lines += match (h.read_u32(r.a[0]) >> 28, f.run.0) {
                    (0, _) => 11,
                    // a hidden table takes a fixed time and some for each entry
                    (_, 0) if self.cart.is_some() => (3300 + 52 * n + 130 * n.saturating_sub(151)) / 1000,
                    (_, 0) => (4900 + 46 * n) / 1000,
                    // one entry at the start of a table takes 5 lines less than further on
                    _ if (start, n) == (0, 1) => (if self.cart.is_some() { 1 } else { 3 }) + walked / 6,
                    // 142 to 148 lines for all 282 entries, writes of up to 151 follow the rule without the last part
                    (_, _) if (100..300).contains(&f.len) => 6 + walked / 6 + n / 12 + n.saturating_sub(151) * 45 / 100,
                    _ => 8 + walked / 6 + n / 12,
                };
                Out::Done
            }
            0x03 | 0x04 => {
                let Some(i) = self.fct_idx(r.d[3]) else { return Out::Err(E_UNID) };
                let f = self.ucm.fcts[i].clone();
                let n = r.d[4] & 0xFFFF;
                if n >= f.len {
                    return Out::Err(E_DCPRM);
                }
                let at = f.addr + n * 4;
                if sub == 3 {
                    r.d[0] = h.read_u32(at);
                } else {
                    self.put_fct(h, i, n, r.d[5]);
                    if r.d[5] >> 28 == 6 {
                        self.log(&format!("f={} WrFI fct {} plane {} n {} int {:08X}", h.field() + 1, f.id, f.plane, n, r.d[5]));
                    }
                }
                Out::Done
            }
            0x05 => {
                if let Some(i) = self.fct_idx(r.d[3]) {
                    let f = self.ucm.fcts.remove(i);
                    self.log(&format!("f={} DlFCT id {} at {:06X}", h.field() + 1, f.id, f.addr));
                    self.mem.free(f.addr, f.bytes);
                    if f.run.0 != 0 {
                        self.mem.free(f.run.0, f.run.1);
                    }
                }
                Out::Done
            }
            0x06 => {
                let plane = (r.d[3] & 1) as u8;
                let lines = r.d[4] & 0xFFFF;
                // 0x40 bytes for every two lines and one row more
                // Green Book VII DC_CrLCT, twice that in high resolution
                let (rows, high) = (lines / 2 + 1, r.d[5] & 0xFF != 0);
                let all = rows * (1 + high as u32);
                let Some((addr, _)) = self.mem.alloc_user(color(plane), all * ROW_BYTES) else { return Out::Err(E_MEMFUL) };
                for row in 0..all {
                    for s in 0..ROW_SLOTS {
                        h.write_u32(addr + row * ROW_BYTES + s * 4, NOP);
                    }
                }
                // observed (line tables of 32 logs on both boards): the lowest number that is free
                let id = (1..).find(|&n| self.ucm.lcts.iter().all(|l| l.id != n)).unwrap();
                self.log(&format!("f={} CrLCT id {id} plane {plane} at {addr:06X} rows {all}", h.field() + 1));
                self.ucm.lcts.push(Lct { id, plane, addr, rows, high });
                r.d[0] = (r.d[0] & 0xFFFF_0000) | id as u32;
                Out::Done
            }
            0x0A => {
                let Some(i) = self.lct_idx(r.d[3]) else { return Out::Err(E_UNID) };
                let l = self.ucm.lcts[i].clone();
                let (line, col) = (r.d[4] & 0xFFFF, r.d[5] & 0xFFFF);
                let row = l.row(line);
                // Line 560 of a table of 560 fails with 0x0600
                if line / 2 >= (l.rows - 1).max(1) || col >= TITLE_COLUMNS {
                    return Out::Err(0x0600);
                }
                h.write_u32(Self::row_addr(&l, row) + col * 4, r.d[6]);
                self.mirror_line(h, &l, row);
                if r.d[6] >> 28 == 6 {
                    self.log(&format!("f={} WrLI lct {} plane {} line {} col {} int {:08X}", h.field() + 1, l.id, l.plane, r.d[4] & 0xFFFF, col, r.d[6]));
                }
                Out::Done
            }
            0x0B => {
                if let Some(i) = self.lct_idx(r.d[3]) {
                    let l = self.ucm.lcts.remove(i);
                    // the number may come back for another table, which no field table is linked to
                    self.ucm.fcts.iter_mut().filter(|f| f.lct == Some(l.id)).for_each(|f| f.lct = None);
                    self.log(&format!("f={} DlLCT id {} at {:06X}", h.field() + 1, l.id, l.addr));
                    self.mem.free(l.addr, l.all_rows() * ROW_BYTES);
                }
                Out::Done
            }
            0x0C => {
                let (Some(fi), Some(li)) = (self.fct_idx(r.d[3]), self.lct_idx(r.d[4])) else { return Out::Err(E_UNID) };
                let (f, l) = (self.ucm.fcts[fi].clone(), self.ucm.lcts[li].clone());
                let row = ((r.d[5] & 0xFFFF) / 2 + 1).min(l.rows - 1);
                self.log(&format!("f={} FLnk fct {} lct {} line {} row {}", h.field() + 1, f.id, l.id, r.d[5] & 0xFFFF, row));
                self.ucm.fcts[fi].lct = Some(l.id);
                // 15 to 16 lines when a plane shows the table, 12 to 14 with a cartridge, for the copy of the line
                if f.run.0 != 0 {
                    self.extra_lines += if self.cart.is_some() { 4 } else { 3 };
                }
                for half in f.halves() {
                    Self::mirror_row(h, &f, half, Some(&l));
                    let dcp = Self::row_addr(&l, l.top(half) + row) - plane_base(l.plane);
                    let link = 0x2000_0000 | (dcp & 0x003F_FFFC);
                    h.write_u32(f.entry(half, f.len), link);
                    if f.run.0 != 0 {
                        h.write_u32(f.tail(half, 0), link);
                    }
                }
                Out::Done
            }
            0x0D => {
                let (Some(a), Some(b)) = (self.lct_idx(r.d[3]), self.lct_idx(r.d[5])) else { return Out::Err(E_UNID) };
                let (la, lb) = (self.ucm.lcts[a].clone(), self.ucm.lcts[b].clone());
                let ra = la.row(r.d[4] & 0xFFFF).min(la.all_rows() - 1);
                let rb = lb.row(r.d[6] & 0xFFFF).min(lb.all_rows() - 1);
                self.log(&format!("f={} LLnk lct {} line {} -> lct {} line {} (planes {} {})", h.field() + 1, r.d[3] & 0xFFFF, r.d[4] & 0xFFFF, r.d[5] & 0xFFFF, r.d[6] & 0xFFFF, la.plane, lb.plane));
                let target = Self::row_addr(&lb, rb) - plane_base(lb.plane);
                h.write_u32(Self::row_addr(&la, ra) + LINK_SLOT * 4, 0x3000_0000 | (target & 0x0007_FFFC));
                Out::Done
            }
            0x0E => {
                // only the low half is the table number
                let (fa, fb) = (r.d[3] & 0xFFFF, r.d[4] & 0xFFFF);
                // Tables that both planes already show return at once
                // So does id 0 on a plane that shows no table
                let shown = |(plane, id): (u8, u32)| if id == 0 { self.ucm.fcts.iter().all(|f| f.plane != plane || f.run.0 == 0) } else { self.fct_idx(id).is_some_and(|i| self.ucm.fcts[i].run.0 != 0) };
                if [(0, fa), (1, fb)].into_iter().all(shown) {
                    return Out::Done;
                }
                // The first show call takes two field table numbers: after 3, 4 and 5 the next one is 8, after 3 and 4 it is 7
                if self.ucm.own_fct.0 == 0 {
                    let first = self.free_fct(0);
                    self.ucm.own_fct = (first, self.free_fct(first));
                }
                // The call gives back the tables it replaces before it returns, line 55 instead of 36 for two, 50 with a cartridge
                let replaced = self.ucm.fcts.iter().filter(|f| f.run.0 != 0).count().min(2) as u32;
                let back = if self.cost && !r.sup { replaced * if self.cart.is_some() { 7 } else { 19 } / if self.cart.is_some() { 1 } else { 2 } } else { 0 };
                for (plane, id) in [(0u8, fa), (1u8, fb)] {
                    let base = plane_base(plane);
                    // An id of 0 runs the driver's own blank field program on that plane
                    let (first, second) = if id == 0 {
                        self.stop_plane(plane);
                        (0x4000_0000 | IDLE_PROGRAM, 0x4000_0000 | IDLE_PROGRAM)
                    } else {
                        let Some(i) = self.fct_idx(id) else { return Out::Err(E_UNID) };
                        if !self.run_fct(h, i) {
                            return Out::Err(E_MEMFUL);
                        }
                        // The vector at 0x404 runs the first half, the one at 0x400 the second
                        let f = &self.ucm.fcts[i];
                        let go = |half: u32| 0x4000_0000 | ((f.live(half, 0) - base) & 0x0007_FFFC);
                        (go(0), go(f.halves().end - 1))
                    };
                    h.write_u32(base + ICA_EVEN, second);
                    h.write_u32(base + ICA_ODD, first);
                }
                // DC_Exec returns at line 36 of the field after the one where its second internal request falls; 64 lines in for a first table of 644 bytes, 100 for 1,172 and 115 for 1,444, 60, 94 and 110 with a cartridge
                let size = self.ucm.fcts.iter().find(|f| f.plane == 0 && f.run.0 != 0).map_or(84, |f| f.run.1);
                let at = 21 + size * 65 / 1000 - if self.cart.is_some() { 4 } else { 0 };
                let (lines, at) = (h.lines_per_field(), h.scanline() + at);
                let rest = (lines - h.scanline()) + if at >= lines { lines } else { 0 } + Self::return_line(h) + back;
                Out::Block(State::Until(h.cycles() + rest as u64 * h.cycles_per_line() as u64))
            }
            // DC_Intl; the call returns at the display interrupt of the next even field
            0x0F => {
                // With the extension module open a title's own call returns 7 lines later on the 220 and 6 on the 490
                let module = if self.cost && self.ext.is_some() && self.cart.is_none() && !r.sup { 7 - h.mono4() as u32 } else { 0 };
                let (lines, at, line) = (h.lines_per_field(), h.scanline(), Self::return_line(h) + module);
                let odd = h.field() & 1 == 0;
                let rest = if odd { lines + line - at } else if at < line { line - at } else { 2 * lines + line - at };
                self.ucm.intl = Some((h.cycles() + rest.saturating_sub(line) as u64 * h.cycles_per_line() as u64, r.d[3] & 1 != 0));
                Out::Block(State::Until(h.cycles() + rest as u64 * h.cycles_per_line() as u64))
            }
            0x11 => {
                // An armed signal stays and a second DC_SSig gets E$NotRdy.
                if self.ucm.ssig.is_some() {
                    return Out::Err(E_NOTRDY);
                }
                self.ucm.ssig = Some((ci as u16, r.d[3] as u16, r.d[4] & 0xFFFF));
                self.ucm.ssig_at = h.cycles();
                Out::Done
            }
            0x12 => {
                if self.ucm.ssig.is_some_and(|s| s.0 == ci as u16) {
                    self.ucm.ssig = None;
                }
                Out::Done
            }
            0x13 => {
                r.d[0] = 0;
                Out::Done
            }
            0x09 => {
                // DC_RdLI: the line instruction at line d4, column d5 comes back in d0.
                let Some(i) = self.lct_idx(r.d[3]) else { return Out::Err(E_UNID) };
                let l = self.ucm.lcts[i].clone();
                let (row, col) = (l.row(r.d[4] & 0xFFFF), r.d[5] & 0xFFFF);
                if (r.d[4] & 0xFFFF) / 2 >= l.rows || col >= TITLE_COLUMNS {
                    return Out::Err(E_DCPRM);
                }
                let v = h.read_u32(Self::row_addr(&l, row) + col * 4);
                // A link to a row in the second plane reads back with the plane's address bit.
                r.d[0] = if v >> 28 == 3 { v + plane_base(l.plane) } else { v };
                Out::Done
            }
            0x07 | 0x1B | 0x1C => {
                // Green Book VII DC_RdLCT, DC_PRdLCT, DC_PWrLCT (d5.w first column, d6.w lines, d7.w columns, a0 buffer, physical calls take an absolute row); d7 may be anything from 1 to 8.
                let Some(i) = self.lct_idx(r.d[3]) else { return Out::Err(E_UNID) };
                let l = self.ucm.lcts[i].clone();
                let (first, col) = (r.d[4] & 0xFFFF, r.d[5] & 0xFFFF);
                // Green Book VII DC_RdLCT: buffer line n comes from the row of line n
                let row = |k: u32| if sub == 0x07 { l.row(first + k) } else { first + k };
                // observed (Mutant Rampage f=1447, 0x1E0 lines): row 0xF0 is outside, the spare last row does not count
                let end = if sub == 0x07 { l.rows * 2 } else { l.all_rows() - 1 - l.high as u32 };
                if col >= TITLE_COLUMNS || first >= end || (sub == 0x1C && r.d[6] & 0xFFFF == 0) {
                    return Out::Err(E_DCPRM);
                }
                let ncols = (r.d[7] & 0xFFFF).clamp(1, TITLE_COLUMNS - col);
                for k in 0..(r.d[6] & 0xFFFF).min(end.saturating_sub(first)) {
                    for c in 0..ncols {
                        let at = Self::row_addr(&l, row(k)) + (col + c) * 4;
                        let buf = r.a[0] + (k * ncols + c) * 4;
                        if sub == 0x1C {
                            let v = h.read_u32(buf);
                            h.write_u32(at, v);
                            self.mirror_line(h, &l, row(k));
                        } else {
                            let v = h.read_u32(at);
                            h.write_u32(buf, v);
                        }
                    }
                }
                // DC_PRdLCT returns 0 in d0.
                if sub == 0x1B {
                    r.d[0] = 0;
                }
                Out::Done
            }
            0x10 => {
                // Fills with NOP: d4 first line, d5 first column, d6 lines, d7 columns.
                let Some(i) = self.lct_idx(r.d[3]) else { return Out::Done };
                let l = self.ucm.lcts[i].clone();
                let (first, col) = (r.d[4] & 0xFFFF, r.d[5] & 0xFFFF);
                if col >= TITLE_COLUMNS || first / 2 >= l.rows {
                    return Out::Done;
                }
                let ncols = (r.d[7] & 0xFFFF).clamp(1, TITLE_COLUMNS - col);
                let (step, first) = if l.high { (1, first) } else { (2, first & !1) };
                for line in (first..first + (r.d[6] & 0xFFFF) / step * step).step_by(step as usize).take_while(|n| n / 2 < l.rows) {
                    for c in col..col + ncols {
                        h.write_u32(Self::row_addr(&l, l.row(line)) + c * 4, NOP);
                        self.mirror_line(h, &l, l.row(line));
                    }
                }
                Out::Done
            }
            0x01 => {
                // Green Book VII DC_RdFCT (d3.w FCT, d4.w first instruction, d5.w count, a0 buffer; a count of 0 is E$IllPrm); titles read their FCTs back before they rewrite them.
                let Some(i) = self.fct_idx(r.d[3]) else { return Out::Err(E_UNID) };
                let f = self.ucm.fcts[i].clone();
                let (start, n) = (r.d[4] & 0xFFFF, r.d[5] & 0xFFFF);
                if n == 0 || start + n > f.len {
                    return Out::Err(E_DCPRM);
                }
                for k in 0..n {
                    let v = h.read_u32(f.entry(0, start + k));
                    h.write_u32(r.a[0].wrapping_add(k * 4), v);
                }
                Out::Done
            }
            0x08 => {
                // Green Book VII DC_WrLCT (d4.w first UCM line, d5.w first column, d6.w buffer lines, d7.w columns, a0 buffer; buffer line n goes to table row n/2, in increasing order).
                let Some(i) = self.lct_idx(r.d[3]) else { return Out::Err(E_UNID) };
                let l = self.ucm.lcts[i].clone();
                let (first, col) = (r.d[4] & 0xFFFF, r.d[5] & 0xFFFF);
                if col >= TITLE_COLUMNS || first / 2 >= l.rows {
                    return Out::Err(E_DCPRM);
                }
                let ncols = (r.d[7] & 0xFFFF).clamp(1, TITLE_COLUMNS - col);
                for k in 0..(r.d[6] & 0xFFFF) {
                    if (first + k) / 2 >= l.rows {
                        break;
                    }
                    let row = l.row(first + k);
                    for c in 0..ncols {
                        let v = h.read_u32(r.a[0] + (k * ncols + c) * 4);
                        h.write_u32(Self::row_addr(&l, row) + (col + c) * 4, v);
                        self.mirror_line(h, &l, row);
                    }
                }
                Out::Done
            }
            0x14..=0x1A => Out::Done,
            _ => Out::Err(E_UNKSVC),
        }
    }

    pub fn ap_stat(&mut self, h: &mut dyn Host, ci: usize, r: &mut Regs, set: bool) -> Out {
        let code = (r.d[1] & 0xFFFF) as u16;
        let sub = (r.d[2] & 0xFFFF) as u16;
        self.ucm.volume_set |= set && code == 0x3D;
        match (code, set, sub) {
            (0x3B, true, 0) => {
                // One group asked gives SMSize 0x900 and NoGrps 1; storage and output are whole sectors of 18 groups, so a one-group map plays 213 ms.
                let (asked, groups) = (r.d[4], r.d[4].max(1).div_ceil(18) * 18);
                // The sound map and its descriptor sit in plane B memory
                // The descriptor is taken first, both from general memory
                let Some((desc, _)) = self.mem.alloc_user(0, 48) else { return Out::Err(E_MEMFUL) };
                let Some((addr, _)) = self.mem.alloc_user(0, groups * 128) else {
                    self.mem.free(desc, 48);
                    return Out::Err(E_MEMFUL);
                };
                for i in 0..groups * 128 {
                    h.write_u8(addr + i, 0);
                }
                let id = self.ucm.maps.len() as u32 + 1;
                // Green Book VII soundmap descriptor (SMD_Id 0, SMAddr 10, SMSize 14, NoGrps 26, Coding 30).
                for i in 0..48 {
                    h.write_u8(desc + i, 0);
                }
                h.write_u16(desc, id as u16);
                h.write_u32(desc + 10, addr);
                h.write_u32(desc + 14, groups * 128);
                h.write_u16(desc + 26, asked as u16);
                h.write_u8(desc + 30, r.d[3] as u8);
                self.ucm.maps.push(SoundMap { desc });
                r.d[0] = id;
                r.a[0] = addr;
                Out::Done
            }
            (0x3B, true, 1) => {
                let idx = (r.d[3] as usize & 0xFFFF).wrapping_sub(1);
                if idx >= self.ucm.maps.len() {
                    return Out::Err(E_UNID);
                }
                self.map_out_start(h, idx, r.a[0], ci as u16);
                Out::Done
            }
            (0x3B, true, 2) => {
                // The call returns 162 and 327 lines later, when the sector that sounds ends
                if let Some(m) = self.ucm.map_out.take() {
                    self.extra_lines += (m.due.saturating_sub(h.cycles()) / h.cycles_per_line() as u64) as u32;
                }
                self.ucm.map_pending = None;
                Out::Done
            }
            (0x3B, false, 0) => {
                let Some(m) = self.ucm.maps.get((r.d[3] as usize & 0xFFFF).wrapping_sub(1)) else { return Out::Err(E_UNID) };
                r.a[0] = m.desc;
                Out::Done
            }
            (0x3C, true, 2) => {
                // Green Book VII SD_Loop (start group d4, end group d5, loop count d6.w, 0xFFFF counted as endless).
                let Some(desc) = self.ucm.maps.get((r.d[3] as usize & 0xFFFF).wrapping_sub(1)).map(|m| m.desc) else { return Out::Err(E_UNID) };
                for (at, v) in [(2, r.d[4]), (4, r.d[5]), (6, r.d[6])] {
                    h.write_u16(desc + at, v as u16);
                }
                let start = h.read_u32(desc + 10) + (r.d[4] & 0xFFFF) / 18 * 18 * 128;
                h.write_u32(desc + 32, start);
                Out::Done
            }
            (0x3D, true, 0) => {
                // The bytes of d3 (LLA, LRA, RRA, RLA) reach the slave as a 7-bit index plus a mute flag from bit 7 (00800080 gives C5 00 00 00 00); index 0 is full gain, 46 and up is silent.
                let gains = [24u32, 16, 8, 0].map(|sh| atten_gain((r.d[3] >> sh) as u8));
                h.set_attenuation(gains);
                Out::Done
            }
            (0x3B..=0x3D, _, _) => Out::Done,
            _ => Out::Err(E_UNKSVC),
        }
    }
}
