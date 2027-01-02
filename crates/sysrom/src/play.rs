// Real-time play: SS_Play, SS_Abort and sector delivery at 75 per second.
use crate::err::*;
use crate::host::*;
use crate::io::Dev;
use crate::kernel::{Kernel, Out, State};
use std::collections::HashMap;

// Scanlines from SS_Play to the first sector; 177 lines later on the 220 and about 1,300 later on the 490
pub const PLAY_START_LINES: u64 = 219;
// Lines from SS_Play to the command that starts the drive.
const PLAY_COMMAND_LINES: u64 = 10;
// Sectors come 28 to 31 lines after the call plus whole sector times, and a call 239 lines after it is hit already
const CDDA_COMMAND_LINES: u64 = 29;
// The title's first handler runs within 100 lines after a multiple of the sector time since power-on, so the drive's sector clock runs on between plays; the first sector is the first multiple 1,255 lines or more after SS_Play
pub const PLAY_START_LINES_490: u64 = 1255;

// The due time of a play that the title paused.
const PAUSED: u64 = u64::MAX;
// A pause comes back after 161 lines on the 220 and 13 on the 490
const PAUSE_LINES: u32 = 152;
const PAUSE_LINES_490: u32 = 4;
const ABORT_ALARM_LEFT: u64 = 860;
const ABORT_ALARM_LINES: u32 = 30;

#[derive(Clone, Debug)]
pub struct Play {
    pub pid: u16,
    pub pcb: u32,
    pub path: usize,
    pub lbn: u32,
    pub start: u32,
    // the sector SS_Pos gives
    pub at: u32,
    // the last selected sector was a sound sector
    pub sound: bool,
    // when the last sound sector has sounded
    pub sound_end: u64,
    pub next_due: u64,
    pub filled: HashMap<u32, u32>,
    pub counted: bool,
    pub kind: Sector,
}

impl Play {
    // After a sector: the position follows every sector on the 490, only selected ones on the 220 (play_position).
    fn moved(&mut self, mono4: bool) {
        match self.kind {
            _ if mono4 => self.at = self.lbn,
            Sector::Copied => self.at = self.lbn,
            Sector::Heard => self.at = self.lbn - self.sound as u32,
            _ => {}
        }
    }

    // A display interrupt 4 and 7 lines into SS_Play puts the whole play off by its time, one after 17 lines does not
    pub fn unsent(&self, h: &dyn Host) -> bool {
        !h.mono4() && self.next_due != PAUSED && self.next_due > h.cycles() + (PLAY_START_LINES - PLAY_COMMAND_LINES) * h.cycles_per_line() as u64
    }
}

// What the driver does with a sector of a play; its interrupt takes a time of its own for each (kernel.rs `sector_lines`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Sector {
    Skipped,
    Heard,
    Copied,
    // a Red Book sector; a play never holds this kind, so a savestate has no number for it
    Music,
}

#[derive(Clone, Debug)]
pub struct Cdda {
    pub block: u32,
    pub lba: u32,
    pub left: u32,
    pub next_due: u64,
}

// On the 490 the interrupt comes at the sector clock's edge, the handler of a waiting title about 38 lines later
const PLAY_SIG_LATENCY_LINES: u64 = 28;
// Sent 6 to 10 lines sooner after the sector's edge than those of copied sectors
const SECTOR_COPY_LINES: u64 = 8;

impl Kernel {
    // d2 sectors of Red Book audio from the whole-second MSF boundary at or before the path position (a position 32 sectors past time 15:24 starts at 15:24); delivered at 75 sectors per second.
    pub fn ss_cdda(&mut self, h: &mut dyn Host, pos: u32, count: u32, block: u32) -> Out {
        let sector = pos / 2048;
        let start = (sector + 150) / 75 * 75 - 150;
        self.log(&format!("f={} play cdda lba {} count {}", h.field() + 1, start, count));
        self.cdda = Some(Cdda { block, lba: start, left: count, next_due: Self::first_cdda_sector(h) });
        Out::Done
    }

    // The cycle of the first sector of a Red Book play that starts now.
    fn first_cdda_sector(h: &dyn Host) -> u64 {
        let first = h.cycles() + CDDA_COMMAND_LINES * h.cycles_per_line() as u64 + h.cycles_per_sector() as u64;
        // Sectors fall on multiples of the sector time since power-on there; inferred: the first is a whole sector time after the command
        if h.mono4() { first.next_multiple_of(h.cycles_per_sector() as u64) } else { first }
    }

    // Tenths of a line from the last Red Book sector to `at`.
    pub(crate) fn music_lines(&self, h: &dyn Host, at: u64) -> Option<u64> {
        let (c, cps) = (self.cdda.as_ref()?, h.cycles_per_sector() as u64);
        let since = (at + 2 * cps).checked_sub(c.next_due)? % cps;
        Some(since * 10 / h.cycles_per_line() as u64)
    }

    pub fn run_cdda(&mut self, h: &mut dyn Host) {
        let Some(mut c) = self.cdda.take() else { return };
        let now = h.cycles();
        let cps = h.cycles_per_sector() as u64;
        let mut raw = [0u8; SECTOR_RAW];
        while c.left > 0 && c.next_due <= now {
            if !h.read_sector(c.lba, &mut raw) {
                c.left = 0;
                break;
            }
            h.cdda_sector(&raw[..2352]);
            self.sector_irq(h, Sector::Music, 0);
            c.lba += 1;
            c.left -= 1;
            c.next_due += cps;
        }
        if c.left > 0 {
            self.cdda = Some(c);
        } else {
            // A finished Red Book play marks its status block done, as an abort does (see end_cdda).
            let stat = h.read_u16(c.block) | 0x0001;
            h.write_u16(c.block, stat);
        }
    }

    // Aborting a Red Book play stores status 0x8001 and error E$Abort in the play's status block (word 0 and word 2); a title's wait loop ends on it.
    pub fn end_cdda(&mut self, h: &mut dyn Host) {
        if let Some(c) = self.cdda.take() {
            h.write_u16(c.block, 0x8001);
            h.write_u16(c.block + 2, E_ABORT);
        }
    }

    // The cycle at which a play that starts now gets its first sector.
    // Lines from now to the drive's next sector edge at least `seek` lines away, plus the time of `sectors` sectors.
    pub(crate) fn disc_lines_490(h: &dyn Host, seek: u32, sectors: u32) -> u32 {
        let (now, line, cps) = (h.cycles(), h.cycles_per_line() as u64, h.cycles_per_sector() as u64);
        (((now + seek as u64 * line).next_multiple_of(cps) + sectors as u64 * cps - now) / line) as u32
    }

    fn first_sector(h: &dyn Host) -> u64 {
        let line = h.cycles_per_line() as u64;
        if h.mono4() {
            (h.cycles() + PLAY_START_LINES_490 * line).next_multiple_of(h.cycles_per_sector() as u64)
        } else {
            h.cycles() + PLAY_START_LINES * line
        }
    }

    pub fn ss_play(&mut self, h: &mut dyn Host, ci: usize, pi: usize, r: &mut Regs) -> Out {
        if self.plays.iter().any(|p| p.path == pi) {
            return Out::Err(E_NOTRDY);
        }
        // observed (CD-i Demonstration Disc on the 220): a play on the raw disc path counts its position from the disc's start
        let lbn = match self.io.paths[pi].as_ref().map(|p| &p.dev) {
            Some(Dev::Cd { e, pos }) => e.lbn + pos / 2048,
            Some(Dev::CdRaw { pos }) => pos / 2048,
            _ => return Out::Err(E_BPNUM),
        };
        self.log(&format!("f={} l={} start play lbn {lbn} pcb {:06X}", h.field() + 1, h.scanline(), r.a[0]));
        self.plays.push(Play { pid: ci as u16, pcb: r.a[0], path: pi, lbn, start: lbn, at: lbn, sound: false, sound_end: 0, next_due: Self::first_sector(h), filled: HashMap::new(), counted: h.read_u32(r.a[0].wrapping_add(4)) != 0, kind: Sector::Skipped });
        // The call takes 43 to 44 lines there, 36 to 38 with a cartridge, 15 on the 220
        if h.mono4() {
            self.extra_lines += if self.cart.is_some() { 23 } else { 28 };
        }
        Out::Done
    }

    pub fn ss_abort(&mut self, h: &mut dyn Host, ci: usize, _pi: usize) -> Out {
        // SS_Abort on any CD path stops the play in progress on the drive, whatever path started it.
        if !self.plays.is_empty() {
            // No volume set since the last program ended: with more than about 860 lines of sound left the driver sets an alarm for the rest
            let left = self.plays[0].sound_end.saturating_sub(h.cycles()) / h.cycles_per_line() as u64;
            if left > ABORT_ALARM_LEFT && !self.ucm.volume_set && self.cart.is_none() && !h.mono4() {
                self.extra_lines += ABORT_ALARM_LINES;
            }
            let signal = h.read_u16(self.plays[0].pcb.wrapping_add(2)) != 0;
            self.abort_play(h, ci, 0);
            self.extra_lines += self.map_wait_490(h);
            // The title's handler starts 19 to 24 lines after the call, 2 to 4 later than ours did
            // with a cartridge on the 220 the time is that of the signal the play's block names
            self.extra_lines += match (self.cart.is_some(), signal || h.mono4()) { (true, true) => 7, (true, false) => 0, _ => 3 };
            Out::Done
        } else {
            // SS_Abort with no play in progress on the drive returns E$Abort.
            Out::Err(E_ABORT)
        }
    }

    // Lines an abort of a play on the 490 waits for a sound map: one made while the last sector but one sounds comes back at the first tick after the map's end, any other at once; a sector sounds 206 lines after it was due
    pub(crate) fn map_wait_490(&self, h: &mut dyn Host) -> u32 {
        const SOUND_LATE: u64 = 206;
        // the map has ended this long after it was due
        const END_LATE: u64 = 130;
        let line = h.cycles_per_line() as u64;
        let Some((len, end, after, all)) = self.map_left(h).filter(|_| h.mono4()) else { return 0 };
        let now = h.cycles().saturating_sub(SOUND_LATE * line);
        // the sector that sounds ends at `end`, or has not begun yet
        let rest = after + (now + len < end) as u64;
        if rest != 1 || all < 2 {
            return 0;
        }
        let over = end + after * len + END_LATE * line;
        let (t, start) = (Self::tick_cycles(h), self.boot_tick % Self::tick_cycles(h));
        (((over - start).next_multiple_of(t) + start - h.cycles()) / line).saturating_sub(8) as u32
    }

    // Green Book VII.2.2.3 (SS_Pause): the disc stays where it is, the play goes on from there at SS_Cont.
    pub fn ss_pause(&mut self, h: &mut dyn Host) -> Out {
        let due = self.plays.iter_mut().map(|p| &mut p.next_due).chain(self.cdda.as_mut().map(|c| &mut c.next_due));
        let mut any = false;
        due.filter(|d| **d != PAUSED).for_each(|d| (*d, any) = (PAUSED, true));
        // observed (test title on both boards): nothing to pause, or nothing paused to go on with, gives 0x00CB
        if !any {
            return Out::Err(E_ILLARG);
        }
        self.extra_lines += if h.mono4() { PAUSE_LINES_490 } else { PAUSE_LINES };
        Out::Done
    }

    // Green Book VII.2.2.3 (SS_Cont).
    pub fn ss_cont(&mut self, h: &mut dyn Host) -> Out {
        let line = h.cycles_per_line() as u64;
        // The first sector comes two sector times after the call on the 220; the 490 comes back 1,355 lines later, with the first sector
        let first = if h.mono4() { Self::first_sector(h) } else { h.cycles() + 2 * h.cycles_per_sector() as u64 };
        let mut paused = false;
        for d in self.plays.iter_mut().map(|p| &mut p.next_due).chain(self.cdda.as_mut().map(|c| &mut c.next_due)).filter(|d| **d == PAUSED) {
            *d = first;
            paused = true;
        }
        if !paused {
            return Out::Err(E_ILLARG);
        }
        if h.mono4() {
            self.extra_lines += ((first - h.cycles()) / line) as u32;
        }
        Out::Done
    }

    // Ends play `i`: status 0x8100 and E$Abort in its block, the block's signal goes to process `ci`.
    pub fn abort_play(&mut self, h: &mut dyn Host, ci: usize, i: usize) {
        let p = self.plays.remove(i);
        self.end_play_position(&p);
        let sig = h.read_u16(p.pcb.wrapping_add(2));
        let stat = h.read_u16(p.pcb) | 0x8100;
        h.write_u16(p.pcb, stat);
        h.write_u16(p.pcb.wrapping_add(2), E_ABORT);
        if sig != 0 {
            if let Some(pr) = self.procs[ci].as_mut() {
                pr.pending.push_back(sig);
            }
        }
    }

    // Position seen by SS_Pos during a play.
    // On the 220 the sector after the last selected one, or that one itself if it only sounded; sectors that are not selected do not count; on the 490 every sector does
    pub fn play_position(&self, pi: usize, e_lbn: u32) -> Option<u32> {
        let p = self.plays.iter().find(|p| p.path == pi)?;
        Some((p.at - e_lbn) * 2048)
    }

    // The file position moves to the sector after the last one played (Green Book VII.2.2.3, SS_Play).
    // On the 220 a play that ends on a sound sector leaves the position on that sector, on the 490 after it
    fn end_play_position(&mut self, p: &Play) {
        match self.io.paths.get_mut(p.path).and_then(|x| x.as_mut()).map(|x| &mut x.dev) {
            Some(Dev::Cd { e, pos }) => *pos = (p.at - e.lbn) * 2048,
            Some(Dev::CdRaw { pos }) => *pos = p.at.wrapping_mul(2048),
            _ => {}
        }
    }

    pub fn run_plays(&mut self, h: &mut dyn Host) {
        let now = h.cycles();
        let cps = h.cycles_per_sector() as u64;
        let mut i = 0;
        while i < self.plays.len() {
            let mut sigs = Vec::new();
            let mut done = false;
            while !done && self.plays[i].next_due <= now {
                self.plays[i].next_due += cps;
                let n = sigs.len();
                done = Self::play_sector(&mut self.plays[i], h, &mut sigs);
                self.plays[i].moved(h.mono4());
                self.sector_irq(h, self.plays[i].kind, sigs.len() - n);
            }
            let (pid, pcb, kind) = (self.plays[i].pid, self.plays[i].pcb, self.plays[i].kind);
            // A play that ends on a sector without data, submode 0x61, sends its signal 11 to 20 lines sooner than one that ends on a copied sector
            // The title's handler starts 12 to 22 lines sooner than after a trigger sector
            let sm = h.read_u16(pcb);
            let bare = kind != Sector::Copied && if done { sm & 0x0E == 0 } else { sm & 1 != 0 && !h.mono4() };
            // The signal for a sector that finds its buffer full comes 20 lines sooner than for one that is not copied
            let refused = done && sm & 0x8000 != 0 && !h.mono4();
            if done {
                let pl = self.plays.remove(i);
                self.log(&format!("f={} l={} end play after {} sectors", h.field() + 1, h.scanline(), pl.lbn - pl.start));
                self.end_play_position(&pl);
            } else {
                i += 1;
            }
            // The title's handler starts 7 lines later, after the second send
            let more = if h.mono4() { 0 } else { sigs.len().saturating_sub(1) as u64 * 7 };
            for s in sigs {
                if self.debug {
                    let b: String = (0..26).map(|k| format!("{:02X}", h.read_u8(pcb + k))).collect();
                    self.log(&format!("f={} l={} signal {s:04X} pcb {pcb:06X}: {b}", h.field() + 1, h.scanline()));
                }
                // The title's first call comes 24 lines after the send; the signals of one sector are all pending when the first handler runs
                // The send comes 25 lines after the sector's edge and the title's handler starts 14 to 17 later, whether it waits or computes; the copy of the sector delays a computing title here as well
                let busy = self.procs[pid as usize].as_ref().is_some_and(|p| matches!(p.state, State::Ready | State::Delay(_)));
                let latency = match (h.mono4(), kind == Sector::Copied, busy) {
                    _ if refused => 10,
                    (mono4, ..) if bare => if mono4 { 13 } else { 18 },
                    (false, true, true) => 7,
                    (false, true, false) if self.quick_copy(h) => 24,
                    (false, true, false) => 29,
                    (false, false, true) => 30,
                    (false, false, false) => 28,
                    // The signal is there before the call hit ends
                    (true, true, true) => 7,
                    (true, copied, _) => PLAY_SIG_LATENCY_LINES - if copied { 0 } else { SECTOR_COPY_LINES },
                };
                let due = now + (latency + more) * h.cycles_per_line() as u64;
                let room = self.queue_room(h, pid, due) * h.cycles_per_line() as u64;
                self.ucm.sig_due.push((due + room, pid, s));
            }
        }
    }

    // Delivers one sector to its play; returns true when the play has ended.
    fn play_sector(p: &mut Play, h: &mut dyn Host, sigs: &mut Vec<u16>) -> bool {
        let mut raw = [0u8; SECTOR_RAW];
        let pcb = p.pcb;
        // A title may write 0 to PCB_Rec of a running one-record play; the play then ends, PCB_Stat bit 8 set and the PCB signal sent, without an end-of-record sector.
        if p.counted && h.read_u32(pcb.wrapping_add(4)) == 0 {
            let stat = h.read_u16(pcb) | 0x100;
            h.write_u16(pcb, stat);
            let sig = h.read_u16(pcb.wrapping_add(2));
            if sig != 0 {
                sigs.push(sig);
            }
            return true;
        }
        if !h.read_sector(p.lbn, &mut raw) {
            let stat = h.read_u16(pcb) | 0x8100;
            h.write_u16(pcb, stat);
            let sig = h.read_u16(pcb.wrapping_add(2));
            h.write_u16(pcb.wrapping_add(2), E_ABORT);
            if sig != 0 {
                sigs.push(sig);
            }
            return true;
        }
        p.lbn += 1;
        let (ch, sm, coding) = (raw[17] as u32, raw[18], raw[19]);
        if std::env::var_os("CDI_SYSROM_PLAYLOG").is_some() {
            eprintln!("sysrom: sector {} file {} ch {} sm {:02X} coding {:02X} chan mask {:08X}", p.lbn - 1, raw[16], ch, sm, coding, h.read_u32(pcb.wrapping_add(8)));
        }
        // A trigger sector (submode bit 4) puts its submode in PCB_Stat and sends the PCB signal whatever its channel, and the play goes on.
        // The PCL signal goes out before the PCB trigger signal of the same sector.
        let mut trigger = None;
        if sm & 0x10 != 0 {
            let stat = (h.read_u16(pcb) & 0xFF00) | sm as u16;
            h.write_u16(pcb, stat);
            let sig = h.read_u16(pcb.wrapping_add(2));
            if sig != 0 {
                trigger = Some(sig);
            }
        }
        let signalled = trigger.is_some();
        p.kind = Sector::Skipped;
        if ch >= 32 || (h.read_u32(pcb.wrapping_add(8)) >> ch) & 1 == 0 {
            sigs.extend(trigger);
            return Self::end_of_file(h, pcb, sm, signalled, sigs);
        }
        let stat = (h.read_u16(pcb) & 0xFF00) | sm as u16;
        h.write_u16(pcb, stat);
        let audio = sm & 4 != 0;
        p.kind = Sector::Heard;
        p.sound = audio;
        let mut to_memory = true;
        let to_audio = (h.read_u16(pcb.wrapping_add(12)) >> ch.min(15)) & 1 == 1;
        if audio && ch < 16 && to_audio {
            let stereo = (coding & 3) == 1;
            let eight = (coding & 0x30) == 0x10;
            let rate = if (coding & 0x0C) == 0x04 { 18900 } else { 37800 };
            h.adpcm_sector(&raw[24..24 + 2304], stereo, eight, rate);
            p.sound_end = h.cycles() + 2016 * if eight { 1 } else { 2 } / if stereo { 2 } else { 1 } * 75 * h.cycles_per_sector() as u64 / rate as u64;
            to_memory = !to_audio;
        }
        if to_memory {
            let cil_off = if sm & 2 != 0 { 14 } else if audio { 18 } else if sm & 8 != 0 { 22 } else { 0 };
            let cil = if cil_off == 0 { 0 } else { h.read_u32(pcb + cil_off) };
            let limit = if audio { 16 } else { 32 };
            if cil != 0 && ch < limit {
                let entry = cil + ch * 4;
                let pcl = h.read_u32(entry);
                // Green Book VII.2.2.3.2.1 (PCL_Ctrl bit 0): a sector for a buffer that is still full ends the play with an overrun error
                // PCB_Stat 0x8162, error 0xF4 in PCB_Sig, the file position on the refused sector
                if pcl != 0 && h.read_u8(pcl) & 1 != 0 {
                    p.lbn -= 1;
                    p.sound = false;
                    h.write_u16(pcb, 0x8100 | sm as u16);
                    let sig = h.read_u16(pcb.wrapping_add(2));
                    h.write_u16(pcb.wrapping_add(2), crate::err::E_READ);
                    if sig != 0 {
                        sigs.push(sig);
                    }
                    return true;
                }
                if pcl != 0 {
                    Self::fill_pcl(p, h, sigs, entry, pcl, &raw, sm, coding);
                }
            }
        }
        sigs.extend(trigger);
        if sm & 1 != 0 {
            let rec = h.read_u32(pcb.wrapping_add(4)).saturating_sub(1);
            h.write_u32(pcb.wrapping_add(4), rec);
            if rec == 0 {
                let stat = h.read_u16(pcb) | 0x100;
                h.write_u16(pcb, stat);
            }
            // The PCB signal is sent at every end-of-record sector, and the play ends when the count reaches 0.
            // A sector that is both trigger and end of record sends the PCB signal once.
            let sig = h.read_u16(pcb.wrapping_add(2));
            if sig != 0 && !signalled {
                sigs.push(sig);
            }
            if rec == 0 {
                return true;
            }
            return Self::end_of_file(h, pcb, sm, true, sigs);
        }
        Self::end_of_file(h, pcb, sm, signalled, sigs)
    }

    // Green Book VII.2.2.3.2 (play termination 1, PCB_Stat bit 8): an EOF sector of the selected file ends the play and sends the PCB signal once.
    fn end_of_file(h: &mut dyn Host, pcb: u32, sm: u8, signalled: bool, sigs: &mut Vec<u16>) -> bool {
        if sm & 0x80 == 0 {
            return false;
        }
        let stat = h.read_u16(pcb) | 0x100;
        h.write_u16(pcb, stat);
        let sig = h.read_u16(pcb.wrapping_add(2));
        if sig != 0 && !signalled {
            sigs.push(sig);
        }
        true
    }

    #[allow(clippy::too_many_arguments)]
    fn fill_pcl(p: &mut Play, h: &mut dyn Host, sigs: &mut Vec<u16>, entry: u32, pcl: u32, raw: &[u8; SECTOR_RAW], sm: u8, coding: u8) {
        p.kind = Sector::Copied;
        let buf = h.read_u32(pcl + 10);
        let bufsz = h.read_u32(pcl + 14);
        let mut cnt = h.read_u32(pcl + 24);
        let n = if sm & 4 != 0 { 2304 } else if sm & 0x20 != 0 { 2324 } else { 2048 }; // audio sectors carry 2304 bytes, the sound map size (2324 would overrun it)
        let filled = p.filled.entry(pcl).or_insert(0);
        if cnt == 0 {
            *filled = 0;
        }
        if std::env::var_os("CDI_SYSROM_PLAYLOG").is_some() && cnt == 0 {
            eprintln!("sysrom: pcl {:06X} buf {:06X} size {} sectors", pcl, buf, bufsz);
        }
        if buf != 0 {
            for i in 0..n {
                h.write_u8(buf + cnt + i as u32, raw[24 + i]);
            }
            cnt += n as u32;
            h.write_u32(pcl + 24, cnt);
        }
        h.write_u8(pcl + 2, sm);
        h.write_u8(pcl + 3, coding);
        *filled += 1;
        if *filled >= bufsz {
            *filled = 0;
            let ctrl = h.read_u8(pcl) | 1;
            h.write_u8(pcl, ctrl);
            let nxt = h.read_u32(pcl + 6);
            h.write_u32(entry, nxt);
            let sig = h.read_u16(pcl + 4);
            if sig != 0 {
                sigs.push(sig);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testhost::TestHost;

    #[test]
    fn a_play_on_the_490_starts_on_the_drives_sector_clock() {
        let mut h = TestHost::new();
        h.bus.cycles = 1_000_000;
        assert_eq!(Kernel::first_sector(&h), 1_000_000 + PLAY_START_LINES * 960);
        h.bus.mono4 = true;
        // 1,000,000 + 1,255 lines is 2,204,800; the next multiple of 200,000 is 2,400,000
        assert_eq!(Kernel::first_sector(&h), 2_400_000);
    }

    #[test]
    fn a_disc_read_on_the_490_ends_on_the_drives_sector_clock() {
        let mut h = TestHost::new();
        h.bus.mono4 = true;
        // 1,080 lines after either start the next edge is 2,200,000; four sectors later it is 3,000,000
        for start in [1_000_000, 1_100_000] {
            h.bus.cycles = start;
            assert_eq!(Kernel::disc_lines_490(&h, 1080, 4) as u64, (3_000_000 - start) / 960);
        }
    }

    #[test]
    fn the_position_of_a_play_follows_selected_sectors_on_the_220_and_all_on_the_490() {
        for (mono4, want) in [(false, [0, 2, 2, 4]), (true, [1, 2, 3, 4])] {
            let mut h = TestHost::new();
            // not selected, without a type, sound to the processor, without a type
            h.bus.sectors = [(1, 0x60), (0, 0x60), (0, 0x64), (0, 0x60)].map(|(ch, sm)| { let mut raw = [0u8; SECTOR_RAW]; (raw[17], raw[18]) = (ch, sm); raw }).to_vec();
            h.write_u32(0x2004, 9);
            h.write_u32(0x2008, 1);
            h.write_u16(0x200C, 1);
            let mut p = Play { pid: 2, pcb: 0x2000, path: 0, lbn: 0, start: 0, at: 0, sound: false, sound_end: 0, next_due: 0, filled: HashMap::new(), counted: false, kind: Sector::Skipped };
            let got = [0; 4].map(|_| { Kernel::play_sector(&mut p, &mut h, &mut Vec::new()); p.moved(mono4); p.at });
            assert_eq!(got, want);
        }
    }

    #[test]
    fn a_trigger_sector_signals_the_pcb_even_on_an_unselected_channel() {
        let mut h = TestHost::new();
        let mut raw = [0u8; SECTOR_RAW];
        raw[17] = 0;
        raw[18] = 0x70;
        h.bus.sectors = vec![raw];
        h.write_u16(0x2000, 0x0062);
        h.write_u16(0x2002, 0xFC00);
        h.write_u32(0x2004, 1);
        h.write_u32(0x2008, 0x8000);
        let mut p = Play { pid: 2, pcb: 0x2000, path: 0, lbn: 0, start: 0, at: 0, sound: false, sound_end: 0, next_due: 0, filled: HashMap::new(), counted: false, kind: Sector::Skipped };
        let mut sigs = Vec::new();
        assert!(!Kernel::play_sector(&mut p, &mut h, &mut sigs));
        assert_eq!(sigs, vec![0xFC00]);
        assert_eq!(h.read_u16(0x2000), 0x0070);
        assert_eq!(h.read_u32(0x2004), 1);
    }

    #[test]
    fn a_full_pcl_signal_goes_out_before_the_trigger_signal_of_the_same_sector() {
        let mut h = TestHost::new();
        let mut raw = [0u8; SECTOR_RAW];
        raw[17] = 0;
        raw[18] = 0x18;
        h.bus.sectors = vec![raw];
        h.write_u16(0x2000, 0x0062);
        h.write_u16(0x2002, 0x0500);
        h.write_u32(0x2004, 5);
        h.write_u32(0x2008, 1);
        h.write_u32(0x2016, 0x2F00);
        h.write_u32(0x2F00, 0x3000);
        h.write_u32(0x300A, 0x4000);
        h.write_u32(0x300E, 1);
        h.write_u16(0x3004, 0x0200);
        let mut p = Play { pid: 2, pcb: 0x2000, path: 0, lbn: 0, start: 0, at: 0, sound: false, sound_end: 0, next_due: 0, filled: HashMap::new(), counted: false, kind: Sector::Skipped };
        let mut sigs = Vec::new();
        Kernel::play_sector(&mut p, &mut h, &mut sigs);
        assert_eq!(sigs, vec![0x0200, 0x0500]);
    }

    #[test]
    fn a_record_count_cleared_by_the_title_ends_the_play_at_the_next_sector() {
        let mut h = TestHost::new();
        h.bus.sectors = vec![[0u8; SECTOR_RAW]; 2];
        h.write_u16(0x2002, 0x1008);
        h.write_u32(0x2004, 0);
        let mut p = Play { pid: 2, pcb: 0x2000, path: 0, lbn: 0, start: 0, at: 0, sound: false, sound_end: 0, next_due: 0, filled: HashMap::new(), counted: true, kind: Sector::Skipped };
        let mut sigs = Vec::new();
        assert!(Kernel::play_sector(&mut p, &mut h, &mut sigs));
        assert_eq!(sigs, vec![0x1008]);
        assert_eq!(h.read_u16(0x2000) & 0x100, 0x100);
        let mut q = Play { counted: false, ..p };
        let mut sigs = Vec::new();
        assert!(!Kernel::play_sector(&mut q, &mut h, &mut sigs));
    }

    #[test]
    fn an_end_of_file_sector_ends_the_play_and_signals_once() {
        let mut h = TestHost::new();
        let mut raw = [0u8; SECTOR_RAW];
        raw[18] = 0x80 | 0x08;
        h.bus.sectors = vec![raw];
        h.write_u16(0x2002, 0x3850);
        h.write_u32(0x2004, 5);
        h.write_u32(0x2008, 1);
        let mut p = Play { pid: 2, pcb: 0x2000, path: 0, lbn: 0, start: 0, at: 0, sound: false, sound_end: 0, next_due: 0, filled: HashMap::new(), counted: false, kind: Sector::Skipped };
        let mut sigs = Vec::new();
        assert!(Kernel::play_sector(&mut p, &mut h, &mut sigs));
        assert_eq!(sigs, vec![0x3850]);
        assert_eq!(h.read_u16(0x2000) & 0x100, 0x100);
    }

    #[test]
    fn a_paused_play_takes_no_sectors_until_it_continues() {
        let mut h = TestHost::new();
        let mut k = Kernel::new(0);
        let play = |due| Play { pid: 2, pcb: 0x7000, path: 4, lbn: 10, start: 10, at: 10, sound: false, sound_end: 0, next_due: due, filled: HashMap::new(), counted: false, kind: Sector::Skipped };
        k.plays.push(play(5));
        h.bus.cycles = 1_000;
        k.ss_pause(&mut h);
        assert!(!k.plays[0].unsent(&h));
        h.bus.cycles = 900_000_000;
        k.run_plays(&mut h);
        assert_eq!((k.plays.len(), k.plays[0].lbn), (1, 10));
        k.ss_cont(&mut h);
        assert_eq!(k.plays[0].next_due, 900_000_000 + 2 * h.cycles_per_sector() as u64);
        // a continue without a pause fails and changes nothing
        h.bus.cycles += 1_000;
        assert!(matches!(k.ss_cont(&mut h), Out::Err(E_ILLARG)));
        assert_eq!(k.plays[0].next_due, 900_000_000 + 2 * h.cycles_per_sector() as u64);
    }
}
