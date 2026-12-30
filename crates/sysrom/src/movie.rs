// Full motion manager without the cartridge's ROM: the calls titles make on /mv and /ma and the map descriptors behind them (Green Book, May 1994, IX.8.2 and IX.8.3; design/cartridge.md).
use crate::err::{E_ABORT, E_MEMFUL, E_UNKSVC};
use crate::host::{Mem, Regs};

// Green Book appendix, CD-RTOS error table
pub const E_ILLPRM: u16 = 0x0600;
pub const E_UNID: u16 = 0x0604;
pub const E_NOPLAY: u16 = 0x0609;
// OS-9 Technical Manual, error table
pub const E_BMODE: u16 = 0x00CB;
pub const E_DEVBSY: u16 = 0x00FA;

// The codes follow the alphabetical order of the names in IX.8.2
pub const MV_ABORT: u16 = 0x100;
pub const MV_BCOLOR: u16 = 0x101;
pub const MV_CHSPEED: u16 = 0x102;
pub const MV_CLOSE: u16 = 0x103;
pub const MV_CONCEAL: u16 = 0x104;
pub const MV_CONTINUE: u16 = 0x105;
pub const MV_FREEZE: u16 = 0x106;
pub const MV_HIDE: u16 = 0x107;
pub const MV_IMGSIZE: u16 = 0x108;
pub const MV_LOOP: u16 = 0x109;
pub const MV_NEXT: u16 = 0x10A;
pub const MV_OFF: u16 = 0x10B;
pub const MV_ORG: u16 = 0x10C;
pub const MV_PAUSE: u16 = 0x10D;
pub const MV_PLAY: u16 = 0x10E;
pub const MV_POS: u16 = 0x10F;
pub const MV_RELEASE: u16 = 0x110;
pub const MV_SELSTRM: u16 = 0x111;
pub const MV_SHOW: u16 = 0x112;
pub const MV_TRIGGER: u16 = 0x113;
pub const MV_WINDOW: u16 = 0x114;
pub const MA_ABORT: u16 = 0x11E;
pub const MA_CLOSE: u16 = 0x11F;
pub const MA_CNTRL: u16 = 0x120;
pub const MA_CONTINUE: u16 = 0x121;
pub const MA_LOOP: u16 = 0x122;
pub const MA_PAUSE: u16 = 0x123;
pub const MA_PLAY: u16 = 0x124;
pub const MA_RELEASE: u16 = 0x125;
pub const MA_TRIGGER: u16 = 0x126;
pub const MV_CREATE: u16 = 0x130;
pub const MV_INFO: u16 = 0x131;
pub const MV_STATUS: u16 = 0x132;
pub const MA_CREATE: u16 = 0x138;
// 0x139 fills the documented MA_Status block, so inferred that 0x13A is MA_Info
pub const MA_STATUS: u16 = 0x139;
pub const MA_INFO: u16 = 0x13A;
// Green Book IX.8.2.3.3.2: the speed value of single pictures; bit 31 marks scan mode
pub const SINGLE: u32 = 0x7FFF_FFFF;
pub const SCAN: u32 = 0x8000_0000;

// Green Book figure IX.8.26: a block of 16 map descriptors; the head is 112 bytes
const MAPS: u16 = 16;
const MD_FREE: u32 = 4;
const MD_FREE_ID: u32 = 8;
const MD_ALLOC: u32 = 12;
const MD_PATHS: u32 = 16;
const MD_HEAD: u32 = 112;
// Green Book figures IX.8.6 and IX.8.15: fields of a map descriptor
pub const MD_TYPE: u32 = 2;
pub const MD_STREAM: u32 = 4;
pub const MD_ST_LOOP: u32 = 6;
pub const MD_EN_LOOP: u32 = 10;
pub const MD_LP_CNT: u32 = 14;
pub const MD_LCNTR: u32 = 16;
pub const MD_IMG_SZ: u32 = 18;
pub const MD_ATT: u32 = 18;
pub const MD_DEC_WIN: u32 = 22;
pub const MD_DEC_OFF: u32 = 26;
pub const MD_SCR_ORG: u32 = 30;
pub const MD_SCR_OFF: u32 = 34;
pub const MD_BCOL: u32 = 38;
pub const MD_SPEED: u32 = 42;
pub const MD_TIME_CD: u32 = 46;
pub const MD_TMP_REF: u32 = 50;
pub const MD_PIC_RT: u32 = 52;
// Green Book IX.8.2.4.3.1: left and right open but muted, the crossed channels shut
const ATT_MUTED: u32 = 0x80FF_80FF;
// Green Book figure IX.8.10: finished with a fatal error, the error code in ASY_Sig
const ASY_FAILED: u16 = 0x8001;

pub const fn table_bytes(audio: bool) -> u32 {
    MD_HEAD + MAPS as u32 * desc_bytes(audio)
}

const fn desc_bytes(audio: bool) -> u32 {
    if audio { 32 } else { 64 }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Playing {
    pub path: u16,
    pub pid: u16,
    pub map: u16,
    // the PCL ring of a play from disc, the map's address and size of one from memory
    pub data: u32,
    pub size: u32,
    pub offset: u32,
    pub speed: u32,
    pub sync: i16,
    pub sync_offset: u32,
    pub asy: u32,
    pub paused: bool,
    pub frozen: bool,
}

// One decoder: the video or the audio half of the cartridge.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Unit {
    pub audio: bool,
    pub table: u32,
    pub play: Option<Playing>,
    // the path the decoder belongs to from its first play to its release
    pub owner: Option<u16>,
    pub shown: bool,
    pub on: bool,
    pub triggers: Vec<(u16, u16)>,
    // the map of the last play, whose window is shown
    pub last: u16,
    // events of the play so far, the bits of the status block
    pub status: u16,
    // signals to send: process, value
    pub signals: Vec<(u16, u16)>,
}

fn pair(v: u32) -> (i32, i32) {
    ((v >> 16) as i16 as i32, v as i16 as i32)
}

fn join(a: i32, b: i32) -> u32 {
    (a as u32) << 16 | b as u32 & 0xFFFF
}

fn clip(offset: i32, size: i32, image: i32) -> Option<(i32, i32)> {
    // An offset of -800 with 4,000 gives 0 with 3,200, although the picture is only 736 wide
    let (o, s) = if offset < 0 { (0, size + offset) } else { (offset, size.min(image - offset)) };
    (s > 0).then_some((o, s))
}

impl Unit {
    // Takes over a cleared block of `table_bytes` as the map descriptors (Green Book IX.8.3.3.1).
    pub fn new(h: &mut (impl Mem + ?Sized), audio: bool, table: u32, size: u32) -> Self {
        for o in 0..table_bytes(audio) {
            h.write_u8(table + o, 0);
        }
        for i in 0..MAPS as u32 {
            h.write_u16(table + MD_PATHS + 2 * i, 0xFFFF);
        }
        h.write_u32(table + MD_ALLOC, size);
        let mut u = Unit { audio, table, ..Default::default() };
        u.note_free(h);
        u
    }

    pub fn field16(&self, h: &mut (impl Mem + ?Sized), id: u16, o: u32) -> u16 {
        h.read_u16(self.at(id) + o)
    }

    pub fn field32(&self, h: &mut (impl Mem + ?Sized), id: u16, o: u32) -> u32 {
        h.read_u32(self.at(id) + o)
    }

    pub fn set_field16(&self, h: &mut (impl Mem + ?Sized), id: u16, o: u32, v: u16) {
        h.write_u16(self.at(id) + o, v)
    }

    pub fn set_field32(&self, h: &mut (impl Mem + ?Sized), id: u16, o: u32, v: u32) {
        h.write_u32(self.at(id) + o, v)
    }

    // The loop area of a map in memory while its count runs.
    pub fn loop_end(&self, h: &mut (impl Mem + ?Sized), id: u16) -> Option<u32> {
        Some(self.field32(h, id, MD_EN_LOOP)).filter(|&e| e != 0)
    }

    pub fn loop_start(&self, h: &mut (impl Mem + ?Sized), id: u16) -> u32 {
        self.field32(h, id, MD_ST_LOOP)
    }

    fn at(&self, id: u16) -> u32 {
        self.table + MD_HEAD + (id as u32 - 1) * desc_bytes(self.audio)
    }

    fn path_slot(&self, id: u16) -> u32 {
        self.table + MD_PATHS + 2 * (id as u32 - 1)
    }

    fn note_free(&mut self, h: &mut (impl Mem + ?Sized)) -> Option<u16> {
        let id = (1..=MAPS).find(|&i| h.read_u16(self.path_slot(i)) == 0xFFFF);
        h.write_u16(self.table + MD_FREE_ID, id.unwrap_or(0));
        h.write_u32(self.table + MD_FREE, id.map_or(0, |i| self.at(i)));
        id
    }

    fn map(&self, h: &mut (impl Mem + ?Sized), id: u32) -> Result<(u16, u32), u16> {
        let id = id as u16;
        if !(1..=MAPS).contains(&id) || h.read_u16(self.path_slot(id)) == 0xFFFF {
            return Err(E_UNID);
        }
        Ok((id, self.at(id)))
    }

    fn active(&self, id: u16) -> bool {
        self.play.as_ref().is_some_and(|p| p.map == id)
    }

    fn create(&mut self, h: &mut (impl Mem + ?Sized), path: u16, kind: u16) -> Result<u16, u16> {
        // Green Book figures IX.8.3 and IX.8.13: the reserved bits must be zero
        if kind & if self.audio { 0xFFFE } else { 0x07FE } != 0 {
            return Err(E_ILLPRM);
        }
        let id = self.note_free(h).ok_or(E_MEMFUL)?;
        let d = self.at(id);
        for o in 0..desc_bytes(self.audio) {
            h.write_u8(d + o, 0);
        }
        h.write_u16(d, id);
        h.write_u16(d + MD_TYPE, kind);
        if self.audio {
            h.write_u32(d + MD_ATT, ATT_MUTED);
        }
        h.write_u16(self.path_slot(id), path);
        self.note_free(h);
        Ok(id)
    }

    // Ends the play in progress (Green Book: loop fields go to zero, sound goes to mute, the status block gets the error).
    fn stop(&mut self, h: &mut (impl Mem + ?Sized)) -> bool {
        self.end(h, ASY_FAILED)
    }

    // The play is over by itself.
    pub fn finish(&mut self, h: &mut (impl Mem + ?Sized), done: u16) -> bool {
        self.end(h, done)
    }

    fn end(&mut self, h: &mut (impl Mem + ?Sized), stat: u16) -> bool {
        let Some(p) = self.play.take() else { return false };
        let d = self.at(p.map);
        for (o, n) in [(MD_ST_LOOP, 4), (MD_EN_LOOP, 4), (MD_LP_CNT, 2), (MD_LCNTR, 2)] {
            (0..n).for_each(|i| h.write_u8(d + o + i, 0));
        }
        if self.audio {
            h.write_u32(d + MD_ATT, ATT_MUTED);
        }
        if p.asy != 0 {
            let sig = h.read_u16(p.asy + 2);
            if stat == ASY_FAILED {
                h.write_u16(p.asy, ASY_FAILED);
                h.write_u16(p.asy + 2, E_ABORT);
            } else {
                let old = h.read_u16(p.asy);
                h.write_u16(p.asy, old | stat);
            }
            if sig != 0 {
                self.signals.push((p.pid, sig));
            }
        }
        true
    }

    fn free(&mut self, h: &mut (impl Mem + ?Sized), id: u16) {
        if self.active(id) {
            self.stop(h);
        }
        h.write_u16(self.path_slot(id), 0xFFFF);
        self.note_free(h);
    }

    // The last use of a path ends its play, frees its maps and gives the decoder back (Green Book IX.8.2.3.2.2).
    pub fn close_path(&mut self, h: &mut (impl Mem + ?Sized), path: u16) {
        if self.play.as_ref().is_some_and(|p| p.path == path) {
            self.stop(h);
        }
        for id in 1..=MAPS {
            if h.read_u16(self.path_slot(id)) == path {
                self.free(h, id);
            }
        }
        if self.owner == Some(path) {
            (self.owner, self.on) = (None, false);
        }
        self.triggers.retain(|t| t.0 != path);
    }

    pub fn trigger(&self, path: u16) -> u16 {
        self.triggers.iter().find(|t| t.0 == path).map_or(0, |t| t.1)
    }

    fn begin(&mut self, h: &mut (impl Mem + ?Sized), path: u16, pid: u16, r: &Regs) -> Result<(), u16> {
        let (map, d) = self.map(h, r.d[2])?;
        let disc = h.read_u16(d + MD_TYPE) & 1 != 0;
        // Green Book: the size must be zero for a play from disc
        if r.a[1] == 0 || disc != (r.d[4] == 0) {
            return Err(E_ILLPRM);
        }
        let sync = r.d[6] as i16;
        if let Some(p) = &self.play {
            if p.path != path || p.sync >= 0 {
                return Err(E_DEVBSY);
            }
        }
        self.stop(h);
        let speed = if self.audio { 0 } else { r.d[5] };
        if !self.audio {
            h.write_u32(d + MD_SPEED, speed);
            self.on = true;
        }
        self.owner = Some(path);
        (self.last, self.status) = (map, 0);
        self.play = Some(Playing { path, pid, map, data: r.a[1], size: r.d[4], offset: r.d[3], speed, sync, sync_offset: r.d[7], asy: r.a[4], paused: false, frozen: false });
        Ok(())
    }

    fn pause(&mut self, freeze: bool) -> Result<(), u16> {
        let p = self.play.as_mut().ok_or(E_BMODE)?;
        // Green Book: only normal speed freezes, slow motion of 2 to 8 pauses too
        let allowed = p.speed == 0 || !freeze && (2..=8).contains(&p.speed);
        if p.paused || p.frozen || !allowed {
            return Err(E_BMODE);
        }
        if freeze { p.frozen = true } else { p.paused = true }
        Ok(())
    }

    fn resume(&mut self) -> Result<(), u16> {
        let p = self.play.as_mut().filter(|p| p.paused || p.frozen).ok_or(E_BMODE)?;
        (p.paused, p.frozen) = (false, false);
        Ok(())
    }

    fn set_loop(&mut self, h: &mut (impl Mem + ?Sized), r: &Regs) -> Result<(), u16> {
        let (id, d) = self.map(h, r.d[2])?;
        // Green Book: maps in memory only, and not while a synchronised play uses them
        if h.read_u16(d + MD_TYPE) & 1 != 0 || self.play.as_ref().is_some_and(|p| p.map == id && p.sync >= 0) {
            return Err(E_BMODE);
        }
        if r.d[3] >= r.d[4] {
            return Err(E_ILLPRM);
        }
        h.write_u32(d + MD_ST_LOOP, r.d[3]);
        h.write_u32(d + MD_EN_LOOP, r.d[4]);
        h.write_u16(d + MD_LP_CNT, r.d[5] as u16);
        h.write_u16(d + MD_LCNTR, r.d[5] as u16);
        Ok(())
    }

    fn window(&mut self, h: &mut (impl Mem + ?Sized), r: &mut Regs) -> Result<(), u16> {
        let (_, d) = self.map(h, r.d[2])?;
        let (ow, oh) = pair(r.d[3]);
        let (sw, sh) = pair(r.d[4]);
        let (iw, ih) = pair(h.read_u32(d + MD_IMG_SZ));
        let (Some((x, w)), Some((y, l))) = (clip(ow, sw, iw), clip(oh, sh, ih)) else { return Err(E_ILLPRM) };
        h.write_u32(d + MD_DEC_OFF, join(x, y));
        h.write_u32(d + MD_DEC_WIN, join(w, l));
        // The offset used comes back in d3 as well
        (r.d[0], r.d[3]) = (join(w, l), join(x, y));
        Ok(())
    }

    // Green Book IX.8.2.3.1.10: rates of 23 to 25, 29 and 30; the call with a new stream also takes 0
    fn picture(&mut self, h: &mut (impl Mem + ?Sized), d: u32, r: &Regs, any: bool) -> Result<(), u16> {
        let rate = r.d[5] as u8;
        let (w, l) = pair(r.d[4]);
        // MV_SelStrm takes 768 by 568, more blocks than MV_ImgSize may be given
        let blocks = ((w / 2 + 15) / 16) * ((l / 2 + 15) / 16);
        let fits = (1..=768).contains(&w) && (1..=576).contains(&l) && (any || blocks <= 396 && blocks * rate as i32 <= 396 * 25);
        if !fits || !(matches!(rate, 23..=25 | 29 | 30) || any && rate == 0) {
            return Err(E_ILLPRM);
        }
        h.write_u32(d + MD_IMG_SZ, r.d[4]);
        h.write_u8(d + MD_PIC_RT, rate);
        Ok(())
    }

    // I$GetStt and I$SetStt on the path; an error leaves the registers alone.
    pub fn call(&mut self, h: &mut (impl Mem + ?Sized), set: bool, path: u16, pid: u16, r: &mut Regs) -> Result<(), u16> {
        let code = r.d[1] as u16;
        if self.audio != (matches!(code, MA_ABORT..=MA_TRIGGER | MA_CREATE..=MA_INFO)) {
            return Err(E_UNKSVC);
        }
        match (set, code) {
            (false, MV_CREATE | MA_CREATE) => {
                let id = self.create(h, path, r.d[2] as u16)?;
                r.d[0] = id as u32;
            }
            (false, MV_INFO | MA_INFO) => r.a[0] = self.map(h, r.d[2])?.1,
            (true, MV_ABORT | MA_ABORT) => {
                // An abort with no play gives E$Abort
                if !self.stop(h) {
                    return Err(E_ABORT);
                }
            }
            (true, MV_CLOSE | MA_CLOSE) => {
                let (id, _) = self.map(h, r.d[2])?;
                self.free(h, id);
            }
            (true, MV_RELEASE | MA_RELEASE) => {
                // A release of a decoder that was never taken gives E$BMode
                if self.owner != Some(path) {
                    return Err(E_BMODE);
                }
                self.stop(h);
                (self.owner, self.on) = (None, false);
            }
            (true, MV_PLAY | MA_PLAY) => self.begin(h, path, pid, r)?,
            (true, MV_PAUSE | MA_PAUSE) => self.pause(false)?,
            (true, MV_FREEZE) => self.pause(true)?,
            (true, MV_CONTINUE | MA_CONTINUE) => self.resume()?,
            (true, MV_CHSPEED) => {
                let p = self.play.as_mut().filter(|p| !p.frozen).ok_or(E_BMODE)?;
                let v = r.d[5];
                if !(v == 0 || v & SCAN != 0 || v == SINGLE || (2..=8).contains(&v)) {
                    return Err(E_ILLPRM);
                }
                p.speed = v;
                let id = p.map;
                self.set_field32(h, id, MD_SPEED, v);
            }
            (true, MV_NEXT) => {
                if !self.play.as_ref().is_some_and(|p| p.speed & SCAN != 0 || p.speed == SINGLE) {
                    return Err(E_BMODE);
                }
            }
            // Accepted without effect, the chip model gets no damaged data
            (true, MV_CONCEAL) => {
                self.map(h, r.d[2])?;
            }
            (true, MV_LOOP | MA_LOOP) => self.set_loop(h, r)?,
            (true, MV_TRIGGER | MA_TRIGGER) => {
                self.triggers.retain(|t| t.0 != path);
                self.triggers.push((path, r.d[3] as u16));
            }
            (true, MA_CNTRL) => {
                let (_, d) = self.map(h, r.d[2])?;
                h.write_u32(d + MD_ATT, r.d[3]);
                h.write_u16(d + MD_STREAM, r.d[4] as u16 & 0x1F);
            }
            (true, MV_HIDE) => self.shown = false,
            (true, MV_SHOW) => self.shown = true,
            (true, MV_OFF) => self.on = false,
            (true, MV_IMGSIZE) => {
                let (id, d) = self.map(h, r.d[2])?;
                // The play in progress is tested before the size
                if self.active(id) {
                    return Err(E_BMODE);
                }
                self.picture(h, d, r, false)?;
            }
            (true, MV_SELSTRM) => {
                let (_, d) = self.map(h, r.d[2])?;
                self.picture(h, d, r, true)?;
                h.write_u16(d + MD_STREAM, r.d[3] as u16 & 0xF);
            }
            (true, MV_WINDOW) => self.window(h, r)?,
            (true, MV_BCOLOR | MV_ORG | MV_POS) => {
                let (_, d) = self.map(h, r.d[2])?;
                let o = match code {
                    MV_BCOLOR => MD_BCOL,
                    MV_ORG => MD_SCR_ORG,
                    _ => MD_SCR_OFF,
                };
                h.write_u32(d + o, r.d[3]);
            }
            _ => return Err(E_UNKSVC),
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Ram(Vec<u8>);
    impl Mem for Ram {
        fn read_u8(&mut self, a: u32) -> u8 {
            self.0[a as usize]
        }
        fn write_u8(&mut self, a: u32, v: u8) {
            self.0[a as usize] = v
        }
    }

    const T: u32 = 0x100;
    fn unit(audio: bool) -> (Ram, Unit) {
        let mut h = Ram(vec![0xEE; 0x1000]);
        let u = Unit::new(&mut h, audio, T, table_bytes(audio));
        (h, u)
    }
    fn regs(code: u16, d: [u32; 6], a1: u32, a4: u32) -> Regs {
        let mut r = Regs::default();
        (r.d[0], r.d[1]) = (6, code as u32);
        r.d[2..8].copy_from_slice(&d);
        (r.a[1], r.a[4]) = (a1, a4);
        r
    }
    fn set(h: &mut Ram, u: &mut Unit, code: u16, d: [u32; 6]) -> Result<Regs, u16> {
        let mut r = regs(code, d, 0x800, 0);
        u.call(h, true, 6, 3, &mut r).map(|_| r)
    }
    fn create(h: &mut Ram, u: &mut Unit, kind: u32) -> Result<u32, u16> {
        let mut r = regs(if u.audio { MA_CREATE } else { MV_CREATE }, [kind, 0, 0, 0, 0, 0], 0, 0);
        u.call(h, false, 6, 3, &mut r).map(|_| r.d[0])
    }

    #[test]
    fn maps_are_numbered_from_one_and_the_block_has_the_documented_layout() {
        let (mut h, mut u) = unit(false);
        assert_eq!((h.read_u16(T + 8), h.read_u32(T + 4), h.read_u16(T + 16)), (1, T + 112, 0xFFFF));
        assert_eq!((create(&mut h, &mut u, 1), create(&mut h, &mut u, 0)), (Ok(1), Ok(2)));
        assert_eq!((h.read_u16(T + 8), h.read_u32(T + 4), h.read_u16(T + 18)), (3, T + 112 + 128, 6));
        let mut r = regs(MV_INFO, [2, 0, 0, 0, 0, 0], 0, 0);
        u.call(&mut h, false, 6, 3, &mut r).unwrap();
        assert_eq!((r.a[0], r.d[0]), (T + 112 + 64, 6));
        assert_eq!(create(&mut h, &mut u, 2), Err(E_ILLPRM));
        assert_eq!((3..=16).map(|_| create(&mut h, &mut u, 1).unwrap()).last(), Some(16));
        assert_eq!(create(&mut h, &mut u, 1), Err(E_MEMFUL));
        set(&mut h, &mut u, MV_CLOSE, [2, 0, 0, 0, 0, 0]).unwrap();
        assert_eq!(set(&mut h, &mut u, MV_BCOLOR, [2, 0, 0, 0, 0, 0]).err(), Some(E_UNID));
        assert_eq!(create(&mut h, &mut u, 1), Ok(2));
    }

    // The arguments and results of The Lost Ride at fields 761, 1793 and 3291 of its log with the cartridge's ROM.
    #[test]
    fn a_window_is_cut_as_the_lost_ride_sees_it() {
        let (mut h, mut u) = unit(false);
        create(&mut h, &mut u, 1).unwrap();
        let mut win = |img: Option<u32>, d3: u32, d4: u32| {
            if let Some(i) = img {
                set(&mut h, &mut u, MV_IMGSIZE, [1, 3, i, 25, 0, 0]).unwrap();
            }
            set(&mut h, &mut u, MV_WINDOW, [1, d3, d4, 0, 0, 0]).map(|r| (r.d[0], r.d[3]))
        };
        assert_eq!(win(None, 0, 0x02E0_0220), Err(E_ILLPRM));
        assert_eq!(win(Some(0x02E0_01C0), 0xFCE0_0000, 0x0FA0_01C0), Ok((0x0C80_01C0, 0)));
        assert_eq!(win(None, 0, 0x0480_0160), Ok((0x02E0_0160, 0)));
        assert_eq!(set(&mut h, &mut u, MV_SELSTRM, [1, 0, 0x0300_0238, 25, 0, 0]).err(), None);
    }

    #[test]
    fn a_play_is_aborted_once_and_tells_its_status_block() {
        let (mut h, mut u) = unit(true);
        create(&mut h, &mut u, 1).unwrap();
        assert_eq!(set(&mut h, &mut u, MA_ABORT, [0; 6]).err(), Some(E_ABORT));
        assert_eq!(set(&mut h, &mut u, MA_RELEASE, [0; 6]).err(), Some(E_BMODE));
        set(&mut h, &mut u, MA_CNTRL, [1, 0x0080_0080, 0, 0, 0, 0]).unwrap();
        h.write_u16(0x902, 0x1234);
        let mut r = regs(MA_PLAY, [1, 0, 0, 0, 0xFFFF, 0], 0x800, 0x900);
        u.call(&mut h, true, 6, 3, &mut r).unwrap();
        assert_eq!(u.play.as_ref().map(|p| (p.data, p.sync, p.pid)), Some((0x800, -1, 3)));
        set(&mut h, &mut u, MA_ABORT, [0; 6]).unwrap();
        assert_eq!((h.read_u16(0x900), h.read_u16(0x902), &u.signals[..]), (0x8001, E_ABORT, &[(3, 0x1234)][..]));
        assert_eq!(h.read_u32(T + 112 + 18), 0x80FF_80FF);
        assert_eq!(set(&mut h, &mut u, MA_RELEASE, [0; 6]).err(), None);
    }

    #[test]
    fn size_loop_and_pause_follow_the_state_of_the_play() {
        let (mut h, mut u) = unit(false);
        create(&mut h, &mut u, 1).unwrap();
        create(&mut h, &mut u, 0).unwrap();
        assert_eq!(set(&mut h, &mut u, MV_PAUSE, [0; 6]).err(), Some(E_BMODE));
        assert_eq!(set(&mut h, &mut u, MV_PLAY, [1, 0, 64, 0, 0xFFFF, 0]).err(), Some(E_ILLPRM));
        set(&mut h, &mut u, MV_PLAY, [1, 0, 0, 0, 0xFFFF, 0]).unwrap();
        assert_eq!(set(&mut h, &mut u, MV_IMGSIZE, [1, 3, 0x0480_0160, 25, 0, 0]).err(), Some(E_BMODE));
        assert_eq!(set(&mut h, &mut u, MV_LOOP, [1, 0, 64, 2, 0, 0]).err(), Some(E_BMODE));
        assert_eq!(set(&mut h, &mut u, MV_LOOP, [2, 0, 64, 2, 0, 0]).err(), None);
        assert_eq!(set(&mut h, &mut u, MV_FREEZE, [0; 6]).err(), None);
        assert_eq!(set(&mut h, &mut u, MV_PAUSE, [0; 6]).err(), Some(E_BMODE));
        assert_eq!(set(&mut h, &mut u, MV_CONTINUE, [0; 6]).err(), None);
        assert_eq!(set(&mut h, &mut u, MV_CONTINUE, [0; 6]).err(), Some(E_BMODE));
        set(&mut h, &mut u, MV_TRIGGER, [0, 0xA302, 0, 0, 0, 0]).unwrap();
        assert_eq!((u.trigger(6), u.trigger(7)), (0xA302, 0));
        u.close_path(&mut h, 6);
        assert_eq!((u.play.is_none(), u.owner, u.trigger(6), h.read_u16(T + 16)), (true, None, 0, 0xFFFF));
    }
}
