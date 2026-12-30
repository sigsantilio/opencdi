// The cartridge's video and audio drivers without its ROM: feeds the chip from the title's play buffers and turns its interrupts into signals (Green Book, May 1994, IX.8.3.3.7; design/cartridge.md).
use crate::err::*;
use crate::host::*;
use crate::io::Dev;
use crate::kernel::*;
use crate::movie::{self, Unit};

// Registers of the cartridge as OpenCDI src/dvc.rs models them (MIT); the audio block sits elsewhere on the 490's cartridge.
const FMV: u32 = 0xE0_4000;
const FMA_220: u32 = 0xE0_3000;
const FMA_490: u32 = 0xE0_4200;
const V_IER: u32 = 0x60;
const V_ISR: u32 = 0x62;
const V_TIMER: u32 = 0x64;
const V_BORDER: u32 = 0x66;
const V_WINDOW: u32 = 0x74;
const V_CMD: u32 = 0xC0;
const V_VIDCMD: u32 = 0xC2;
const V_STREAM: u32 = 0xC4;
const V_IVEC: u32 = 0xDC;
const V_SIZE: u32 = 0x02;
const A_CMD: u32 = 0x00;
const A_STREAM: u32 = 0x08;
const A_IVEC: u32 = 0x0C;
const A_HEAD: u32 = 0x14;
const A_ISR: u32 = 0x1A;
const A_IER: u32 = 0x1C;
const A_INDEX: u32 = 0x22;
const A_DATA: u32 = 0x24;
const A_ATT_490: u32 = 0x0C;
const V_PLAY: u16 = 0x0008;
const V_PAUSE: u16 = 0x0010;
const V_CONTINUE: u16 = 0x0020;
const V_STOP: u16 = 0x0080;
const DMA: u16 = 0x8000;
const A_STOP: u16 = 0x0001;
const A_ARM: u16 = 0x0002;
const LATCH: u16 = 0x0008;
// interrupt bits of the video half: sequence, group, picture, last picture, no data, timer, end of sequence, end of program
const I_SEQ: u16 = 0x0001;
const I_GOP: u16 = 0x0002;
const I_PIC: u16 = 0x0004;
const I_EOD: u16 = 0x0008;
const I_NDAT: u16 = 0x0020;
const I_TIM: u16 = 0x0100;
const I_ESI: u16 = 0x0200;
const I_EII: u16 = 0x0400;
// and of the audio half, whose low five bits are the events of MA_Trigger
const J_EVENTS: u16 = 0x001F;
const J_POLL: u16 = 0x0100;
const J_POLL_490: u16 = 0x0800;
const J_UNF_490: u16 = 0x0100;
// the vectors the two drivers install
const VECTORS: [u16; 2] = [0x5A, 0x7B];
// DMA channel 1 of the SCC68070 (data sheet: status, device and operation control, sequence and channel control, transfer and address counters)
const DMA1: u32 = 0x8000_4040;
// Green Book figure IX.8.10 and IX.8.4: the status bits are the trigger bits, but bit 0
const EV_PIC: u16 = 0x0002;
const EV_GOP: u16 = 0x0004;
const EV_SOS: u16 = 0x0008;
const EV_LPD: u16 = 0x0010;
const EV_CNP: u16 = 0x0020;
const EV_EOI: u16 = 0x0040;
const EV_EOS: u16 = 0x0080;
const EV_BUF: u16 = 0x0100;
const EV_NIS: u16 = 0x0200;
const DONE: u16 = 0x0001;
// Green Book IX.4: a real-time sector carries 2,324 bytes of video or 2,304 of audio
const SECTOR: [u32; 2] = [2324, 2304];
// static storage of the two drivers; the picture RAM, taken at the first play
const STATICS: [u32; 2] = [0x1D6, 0x1BA];
const PICTURE_RAM: u32 = 0x8_0000;
const PICTURE_COLOR: u8 = 0x90;
pub const PICTURE_AREA: (u32, u32) = (0xE8_0000, 0xF0_0000);
// The picture signals leave 9 to 12 lines into the field
const PICTURE_SIGNAL_LINES: u64 = 9;
// Each restarts the poll timer; the buffer signals keep 28 to 33 lines after the call in that grid, 39 to 40 with an audio play, whose own keep 32
const TIMER_LINES: u64 = 20;
const TIMER_COUNT: u16 = 55;
const VIDEO_SIGNAL_LINES: u64 = 15;
const AUDIO_SIGNAL_LINES: u64 = 17;
const BOTH_SIGNAL_LINES: u64 = 9;
// Lines each part of an interrupt takes
const POLL_LINES: [u64; 2] = [6, 6];
// An audio poll without the video driver before it
const ALONE_LINES: u64 = 4;
// A poll of a half that has had no data
const UNFED_TENTHS: u64 = 45;
const COPY_LINES: [u64; 2] = [14, 9];
// Lines a search of the module directory takes in the title with the smallest one.
pub(crate) const FIRST_SEARCH: u32 = 59;
const PICTURE_LINES: u64 = 1;
const SEND_TENTHS: [u64; 2] = [45, 65];
// Decoder clock: 22.5 kHz (Green Book IX.8.3.3.7)
const CLOCK_HZ: u64 = 22_500;
const SECTORS_A_SECOND: u64 = 75;

// The feeding side of one play.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Feed {
    // the next play buffer, or the offset in a map in memory
    pub pos: u32,
    // the system clock reference at a time in CPU cycles
    pub clock: Option<(u64, u64)>,
    // presentation time of the first picture
    pub first: Option<u64>,
    pub started: bool,
    pub drained: bool,
    pub fed: bool,
    // a chain of buffers to change to (MV_ChSpeed, MV_Next)
    pub next: u32,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Film {
    pub units: Vec<Unit>,
    pub feeds: Vec<Feed>,
    // storage of the two drivers while attached: static block and map table
    pub blocks: Vec<Vec<(u32, u32)>>,
    pub sync_module: u32,
    pub ram: Option<(u32, u32)>,
    // window values that wait for the next picture
    pub place: bool,
    // slow motion: when the next picture may come, in CPU cycles
    pub hold: Option<u64>,
    // when the last MV_Play restarts the timer, in CPU cycles
    pub timer_at: Option<u64>,
    // the open in progress made the drivers' shared module
    pub made: bool,
}

impl Film {
    pub fn new() -> Self {
        let mut f = Film { feeds: vec![Feed::default(); 2], blocks: vec![Vec::new(); 2], ..Default::default() };
        f.units = [false, true].map(|audio| Unit { audio, ..Default::default() }).into();
        f
    }
}

// The chip answers for its picture RAM once it has been set up.
pub fn wake_chip(h: &mut dyn Host) {
    for _ in 0..64 {
        h.write_u16(FMV + V_BORDER, 0);
    }
}

fn audio_base(h: &dyn Host) -> u32 {
    if h.mono4() { FMA_490 } else { FMA_220 }
}

fn stamp(b: [u32; 5]) -> u64 {
    // ISO 11172-1: 3, 15 and 15 bits with a marker after each; the lowest two bits are left out for 22.5 kHz
    let v = ((b[0] >> 1 & 7) as u64) << 30 | (b[1] as u64) << 22 | ((b[2] >> 1) as u64) << 15 | (b[3] as u64) << 7 | (b[4] >> 1) as u64;
    v >> 2
}

// The system clock reference of a pack at `a`.
fn pack_clock(h: &mut dyn Host, a: u32) -> Option<u64> {
    (h.read_u32(a) == 0x1BA && h.read_u8(a + 4) & 0xF0 == 0x20).then(|| stamp([4, 5, 6, 7, 8].map(|o| h.read_u8(a + o) as u32)))
}

// The first presentation time in the video packets of a pack (ISO 11172-1).
fn first_picture(h: &mut dyn Host, a: u32, n: u32) -> Option<u64> {
    let mut o = 12;
    while o + 24 < n {
        let id = h.read_u32(a + o);
        if id >> 8 != 1 {
            return None;
        }
        let len = h.read_u16(a + o + 4) as u32;
        if (0x1E0..=0x1EF).contains(&id) {
            let mut p = a + o + 6;
            while h.read_u8(p) == 0xFF {
                p += 1;
            }
            if h.read_u8(p) & 0xC0 == 0x40 {
                p += 2;
            }
            let at = match h.read_u8(p) >> 4 {
                2 | 3 => p,
                _ => return None,
            };
            return Some(stamp([0, 1, 2, 3, 4].map(|k| h.read_u8(at + k) as u32)));
        }
        o += 6 + len;
    }
    None
}

// A video pack goes at the first timer interrupt after its sector came, up to a sector (300 ticks) before its clock reference, on the 490 an audio pack as well; on the 220 audio waits for the clock
const DISC_LEAD: u64 = 300;
const SYNC_LEAD: u64 = 500;
// Halves further apart than a picture have clocks of their own.
const CLOCK_APART: i64 = 900;

// The 22.5 kHz clock has 31 bits; the films of all titles start just before it wraps.
const CLOCK_MASK: u64 = 0x7FFF_FFFF;

fn clock_reached(now: u64, t: u64) -> bool {
    now.wrapping_sub(t) & CLOCK_MASK < 0x4000_0000
}

impl Kernel {
    pub(crate) fn film(&self) -> Option<&Film> {
        self.cart.as_ref()?.film.as_ref()
    }

    fn film_mut(&mut self) -> &mut Film {
        self.cart.as_mut().unwrap().film.as_mut().unwrap()
    }

    // The path names of the two halves when no cartridge ROM brings their drivers.
    pub fn film_name(&self, name: &str) -> Option<bool> {
        self.film()?;
        // A bare `ma` is a file in the current directory, not the device
        match name.strip_prefix('/')?.to_ascii_lowercase().as_str() {
            "mv" => Some(false),
            "ma" => Some(true),
            _ => None,
        }
    }

    // First open of a half: the driver's storage, the module both share and the map table, in the order the logs show.
    pub fn film_attach(&mut self, h: &mut dyn Host, audio: bool) -> Result<(), u16> {
        let k = audio as usize;
        self.film_mut().made = false;
        if !self.film().unwrap().blocks[k].is_empty() {
            return Ok(());
        }
        let Some(stat) = self.mem.alloc_user(0, STATICS[k]) else { return Err(E_MEMFUL) };
        let lines = self.extra_lines;
        let mut r = Regs::default();
        // Four more for each line that a search of the whole module directory takes
        let search = if audio || h.mono4() { 0 } else { 4 * self.search_lines("AVSYNC00").saturating_sub(FIRST_SEARCH) };
        // A data module of 0x20 bytes, attributes 0xA000
        match self.dir.find("AVSYNC00") {
            Some(i) => {
                self.dir.entries[i].links += 1;
                self.sync_dir(h);
            }
            None => {
                let body = [0u8; 0x20];
                let m = crate::module::build_at(0x34, "AVSYNC00", 0x0400, 0xA000, 0, 0, 0, &body);
                match self.load_modules(h, &m, 0) {
                    Ok(i) => r.a[2] = self.dir.entries[i].addr,
                    Err(e) => {
                        self.mem.free(stat.0, stat.1);
                        return Err(e);
                    }
                }
                self.film_mut().made = true;
                self.film_mut().sync_module = r.a[2];
            }
        }
        self.extra_lines = lines + if self.film().is_some_and(|f| f.made) { search } else { 0 };
        let Some(table) = self.mem.alloc_user(0, movie::table_bytes(audio)) else {
            self.film_unlink(h);
            self.mem.free(stat.0, stat.1);
            return Err(E_MEMFUL);
        };
        let unit = Unit::new(h, audio, table.0, table.1);
        let f = self.film_mut();
        f.units[k] = unit;
        f.feeds[k] = Feed::default();
        f.blocks[k] = vec![stat, table];
        if audio {
            let a = audio_base(h);
            h.write_u16(a + A_IVEC, VECTORS[1]);
            let poll = if h.mono4() { J_POLL_490 | J_UNF_490 | J_EVENTS } else { J_POLL | J_EVENTS };
            h.write_u16(a + A_IER, poll);
        } else {
            h.write_u16(FMV + V_IVEC, VECTORS[0] << 3);
            h.write_u16(FMV + V_IER, I_SEQ | I_GOP | I_PIC | I_EOD | I_NDAT | I_TIM | I_ESI | I_EII);
        }
        Ok(())
    }

    fn film_unlink(&mut self, h: &mut dyn Host) {
        let at = self.film().unwrap().sync_module;
        if let Some(i) = self.dir.find_addr(at) {
            if let Some((a, s)) = self.dir.unlink(i) {
                self.mem.free(a, s);
            }
            self.sync_dir(h);
        }
    }

    // The last use of path `pi` goes; with no other path to the half its driver ends.
    pub fn film_close(&mut self, h: &mut dyn Host, pi: usize, audio: bool) {
        let k = audio as usize;
        if self.film().is_none() {
            return;
        }
        let had = self.film().unwrap().units[k].play.is_some();
        let owned = self.film().unwrap().units[k].owner == Some(pi as u16);
        let mut u = std::mem::take(&mut self.film_mut().units[k]);
        u.close_path(h, pi as u16);
        self.film_mut().units[k] = u;
        if had && self.film().unwrap().units[k].play.is_none() {
            self.film_stop(h, audio);
        }
        if owned && !audio {
            self.film_release(h);
        }
        self.film_signals(h, 0);
        let other = self.io.paths.iter().enumerate().any(|(i, p)| i != pi && p.as_ref().is_some_and(|p| matches!(p.dev, Dev::Movie(a) if a == audio)));
        if other {
            return;
        }
        if audio {
            let a = audio_base(h);
            h.write_u16(a + A_IER, 0);
        } else {
            h.write_u16(FMV + V_IER, 0);
        }
        let blocks = std::mem::take(&mut self.film_mut().blocks[k]);
        if let Some(&(a, n)) = blocks.get(1) {
            self.mem.free(a, n);
        }
        self.film_unlink(h);
        if let Some(&(a, n)) = blocks.first() {
            self.mem.free(a, n);
        }
    }

    fn film_release(&mut self, h: &mut dyn Host) {
        self.film_place(h);
        if let Some((a, n)) = self.film_mut().ram.take() {
            self.mem.free(a, n);
        }
    }

    // 755 lines for the first path to the video half, 340 for the audio one, 130 more for the one that makes the shared module
    pub(crate) fn film_open_lines(&self, audio: bool) -> u32 {
        let made = self.film().is_some_and(|f| f.made);
        match audio {
            false => if made { 750 } else { 630 },
            true => if made { 472 } else { 343 },
        }
    }

    // Medians of 19,000 calls; a call that ends a play takes 6 lines more
    pub(crate) fn film_lines(&self, func: u16, r: &Regs) -> u32 {
        match func {
            movie::MV_PLAY | movie::MV_SHOW => 21,
            // 16 to 17 lines synchronised, 10 to 11 alone
            movie::MA_PLAY => if (r.d[6] as i16) >= 0 { 16 } else { 10 },
            // 15 to 16 lines while a film plays, 6 to 9 before
            movie::MV_ORG | movie::MV_WINDOW if self.film().is_some_and(|f| f.units[0].play.is_some()) => 14,
            movie::MV_WINDOW => 8,
            // 6 lines
            movie::MV_ABORT | movie::MV_IMGSIZE | movie::MV_ORG => 4,
            movie::MA_ABORT => 5,
            movie::MV_CREATE | movie::MA_CREATE | movie::MV_INFO | movie::MA_STATUS => 7,
            _ => 6,
        }
    }

    // I$GetStt and I$SetStt on /mv and /ma: the documented result from `movie.rs`, then what it means for the chip.
    pub fn film_call(&mut self, h: &mut dyn Host, ci: usize, set: bool, pi: usize, audio: bool, r: &mut Regs) -> Out {
        let k = audio as usize;
        let code = r.d[1] as u16;
        let pid = self.procs[ci].as_ref().unwrap().pid;
        let mut a = *r;
        if matches!(code, movie::MV_PLAY | movie::MA_PLAY) && (r.d[6] as i16) >= 0 {
            // Green Book IX.8.2.3.1.18: the caller's path number of the other half, whose play must run
            let other = self.path_index(ci, r.d[6]).filter(|&p| self.io.paths[p].as_ref().is_some_and(|p| matches!(p.dev, Dev::Movie(x) if x != audio)));
            let Some(p) = other else { return Out::Err(E_BPNUM) };
            if self.film().unwrap().units[1 - k].play.as_ref().is_none_or(|q| q.path != p as u16) {
                return Out::Err(movie::E_BMODE);
            }
            a.d[6] = p as u32;
        }
        if !set && code == if audio { movie::MA_STATUS } else { movie::MV_STATUS } {
            return self.film_state_block(h, k, r);
        }
        if code == movie::MV_PLAY && self.film().unwrap().ram.is_none() {
            let ram = self.mem.alloc(PICTURE_COLOR, PICTURE_RAM);
            if ram.is_none() {
                return Out::Err(E_NORAM);
            }
            self.film_mut().ram = ram;
        }
        let was = self.film().unwrap().units[k].play.is_some();
        let frozen = self.film().unwrap().units[k].play.as_ref().is_some_and(|p| p.frozen);
        let mut u = std::mem::take(&mut self.film_mut().units[k]);
        let done = u.call(h, set, pi as u16, pid, &mut a);
        self.film_mut().units[k] = u;
        if let Err(e) = done {
            return Out::Err(e);
        }
        a.d[6] = r.d[6];
        *r = a;
        self.film_act(h, code, audio, was, frozen, r);
        self.film_signals(h, 0);
        Out::Done
    }

    fn film_act(&mut self, h: &mut dyn Host, code: u16, audio: bool, was: bool, frozen: bool, r: &Regs) {
        let k = audio as usize;
        let base = audio_base(h);
        if was && matches!(code, movie::MV_PLAY | movie::MA_PLAY) || was && self.film().unwrap().units[k].play.is_none() {
            self.film_stop(h, audio);
        }
        match code {
            movie::MV_PLAY | movie::MA_PLAY => {
                let u = &self.film().unwrap().units[k];
                let p = u.play.clone().unwrap();
                let stream = u.field16(h, p.map, movie::MD_STREAM);
                let start = if p.size == 0 { p.data } else { p.offset.max(u.loop_start(h, p.map)) };
                self.film_mut().feeds[k] = Feed { pos: start, ..Default::default() };
                if audio {
                    h.write_u16(base + A_CMD, A_STOP);
                    h.write_u16(base + A_STREAM, stream);
                    h.write_u16(base + A_CMD, A_ARM);
                    self.film_attenuate(h);
                } else {
                    h.write_u16(FMV + V_CMD, V_STOP);
                    h.write_u16(FMV + V_STREAM, stream);
                    self.film_mut().timer_at = Some(h.cycles() + TIMER_LINES * h.cycles_per_line() as u64);
                    self.film_place(h);
                }
            }
            movie::MA_CNTRL => {
                let p = self.film().unwrap().units[1].play.as_ref().map(|p| p.map);
                if p == Some(r.d[2] as u16) {
                    let stream = self.film().unwrap().units[1].field16(h, r.d[2] as u16, movie::MD_STREAM);
                    h.write_u16(base + A_STREAM, stream);
                    self.film_attenuate(h);
                }
            }
            movie::MV_SELSTRM => h.write_u16(FMV + V_STREAM, r.d[3] as u16 & 0xF),
            movie::MV_PAUSE | movie::MV_FREEZE | movie::MA_PAUSE => {
                self.film_clock_stop(h, code == movie::MV_FREEZE);
                if !audio {
                    h.write_u16(FMV + V_CMD, V_PAUSE);
                }
            }
            movie::MV_CONTINUE | movie::MA_CONTINUE => {
                // Green Book IX.4.4.4.5: a freeze stops the pictures, not the stream, so its clock ran on
                if !frozen {
                    self.film_clock_go(h);
                }
                if !audio && self.film().unwrap().feeds[0].started {
                    h.write_u16(FMV + V_CMD, V_CONTINUE);
                }
            }
            movie::MV_CHSPEED => {
                let f = self.film_mut();
                f.hold = None;
                if r.d[5] & movie::SCAN == 0 && r.a[1] != 0 {
                    f.feeds[0].next = r.a[1];
                }
                if f.feeds[0].started && r.d[5] != movie::SINGLE && r.d[5] & movie::SCAN == 0 {
                    h.write_u16(FMV + V_CMD, V_CONTINUE);
                }
            }
            movie::MV_NEXT => {
                let scan = self.film().unwrap().units[0].play.as_ref().is_some_and(|p| p.speed & movie::SCAN != 0);
                if scan {
                    let disc = self.film().unwrap().units[0].play.as_ref().is_some_and(|p| p.size == 0);
                    h.write_u16(FMV + V_CMD, V_STOP);
                    self.film_mut().feeds[0] = Feed { pos: if disc { r.a[1] } else { r.d[3] }, ..Default::default() };
                } else {
                    h.write_u16(FMV + V_CMD, V_CONTINUE);
                }
            }
            movie::MV_RELEASE => {
                // It comes back 11 to 26 lines into the second field after the call
                self.extra_lines += 2 * h.lines_per_field() - h.scanline() + 12;
                self.film_release(h);
            }
            movie::MV_WINDOW | movie::MV_POS | movie::MV_ORG | movie::MV_BCOLOR | movie::MV_SHOW | movie::MV_HIDE | movie::MV_OFF => {
                // Green Book IX.8.2.3.1: with a play going on the new values count from the next picture change
                if self.film().unwrap().feeds[0].started && self.film().unwrap().units[0].play.is_some() && !matches!(code, movie::MV_HIDE | movie::MV_OFF) {
                    self.film_mut().place = true;
                } else {
                    self.film_place(h);
                }
            }
            _ => {}
        }
    }

    // Writes the window of the shown map to the chip; a hidden one has no size.
    fn film_place(&mut self, h: &mut dyn Host) {
        let f = self.film_mut();
        f.place = false;
        let u = &f.units[0];
        if u.table == 0 {
            return;
        }
        let map = u.last;
        let (mut words, mut border) = ([0u16; 6], 0);
        if map != 0 {
            let g = |h: &mut dyn Host, o| u.field32(h, map, o);
            let (win, off, org, pos) = (g(h, movie::MD_DEC_WIN), g(h, movie::MD_DEC_OFF), g(h, movie::MD_SCR_ORG), g(h, movie::MD_SCR_OFF));
            border = g(h, movie::MD_BCOL);
            // UCM coordinates count half pixels and half lines (Green Book V)
            let half = |v: i32| (v >> 1) as u16;
            let (hi, lo) = (|v: u32| (v >> 16) as i16 as i32, |v: u32| v as i16 as i32);
            words = [half(lo(org) + lo(pos)), half(hi(org) + hi(pos)), half(lo(win)), half(hi(win)), half(lo(off)), half(hi(off))];
        }
        if !(u.shown && u.on) {
            (words[2], words[3]) = (0, 0);
        }
        for (i, w) in words.into_iter().enumerate() {
            h.write_u16(FMV + V_WINDOW + 2 * i as u32, w);
        }
        for i in 0..3 {
            h.write_u16(FMV + V_BORDER + 2 * i, (border >> (16 - 8 * i)) as u16 & 0xFF);
        }
        h.write_u16(FMV + V_VIDCMD, LATCH);
    }

    // The attenuator of the map in use: left to left, left to right, right to right, right to left, 1 dB steps, bit 7 mute (Green Book IX.8.2.4.3.1).
    fn film_attenuate(&mut self, h: &mut dyn Host) {
        let u = &self.film().unwrap().units[1];
        let v = match u.play.as_ref() {
            Some(p) => u.field32(h, p.map, movie::MD_ATT),
            None => 0x8080_8080,
        };
        let [ll, lr, rr, rl] = v.to_be_bytes();
        let a = audio_base(h);
        if h.mono4() {
            let step = |b: u8| if b & 0x80 != 0 { 0x3F } else { (b as u16).div_ceil(2).min(0x3E) };
            h.write_u16(a + A_ATT_490, step(ll) << 8 | step(lr));
            h.write_u16(a + A_ATT_490 + 2, step(rl) << 8 | step(rr));
        } else {
            h.write_u16(a + A_INDEX, 1);
            h.write_u16(a + A_DATA, 0x90);
            h.write_u16(a + A_INDEX, 7);
            for b in [rr, lr, rl, ll] {
                h.write_u16(a + A_DATA, b as u16);
            }
        }
    }

    fn film_stop(&mut self, h: &mut dyn Host, audio: bool) {
        if !audio {
            self.film_mut().hold = None;
        }
        self.film_mut().feeds[audio as usize] = Feed::default();
        if audio {
            let a = audio_base(h);
            h.write_u16(a + A_CMD, A_STOP);
            self.film_attenuate(h);
        } else {
            h.write_u16(FMV + V_CMD, V_STOP);
        }
    }

    fn clock_rate(h: &dyn Host) -> u64 {
        h.cycles_per_sector() as u64 * SECTORS_A_SECOND
    }

    // The decoder clock of one half (V_SCR of the Green Book); slow motion runs it slower.
    pub(crate) fn film_clock(&self, h: &dyn Host, k: usize) -> Option<u64> {
        let f = self.film()?;
        let (scr, at) = f.feeds[k].clock?;
        let p = f.units[k].play.as_ref()?;
        if p.paused {
            return Some(scr);
        }
        let slow = if (2..=8).contains(&p.speed) { p.speed as u64 } else { 1 };
        Some((scr + h.cycles().saturating_sub(at) * CLOCK_HZ / Self::clock_rate(h) / slow) & CLOCK_MASK)
    }

    #[cfg(test)]
    pub(crate) fn film_test_clock(&mut self, h: &dyn Host, scr: u64) {
        self.film_mut().feeds[0].clock = Some((scr, h.cycles()));
    }

    fn synced(&self) -> bool {
        self.film().is_some_and(|f| f.units.iter().any(|u| u.play.as_ref().is_some_and(|p| p.sync >= 0)) && f.units.iter().all(|u| u.play.is_some()))
    }

    // A pause or freeze holds the clocks; of a synchronised play it holds both halves (Green Book IX.8.2.3.1.17).
    fn film_clock_stop(&mut self, h: &dyn Host, freeze: bool) {
        let both = self.synced() && !freeze;
        for k in 0..2 {
            let halted = self.film().unwrap().units[k].play.as_ref().is_some_and(|p| p.paused);
            if halted || both {
                if let Some(p) = self.film_mut().units[k].play.as_mut() {
                    p.paused = false;
                }
                let now = self.film_clock(h, k);
                let f = self.film_mut();
                f.feeds[k].clock = now.map(|c| (c, h.cycles()));
                if let Some(p) = f.units[k].play.as_mut() {
                    p.paused = true;
                }
            }
        }
    }

    fn film_clock_go(&mut self, h: &dyn Host) {
        let both = self.synced();
        for k in 0..2 {
            let f = self.film_mut();
            if let Some(c) = f.feeds[k].clock.as_mut().filter(|_| f.units[k].play.as_ref().is_some_and(|p| !p.paused) || both) {
                c.1 = c.1.max(h.cycles());
            }
            if let Some(p) = f.units[k].play.as_mut().filter(|_| both) {
                p.paused = false;
            }
        }
    }

    // Each scanline: the chip's interrupts, as the two drivers' service routines take them.
    pub fn run_film(&mut self, h: &mut dyn Host) {
        if self.film().and_then(|f| f.hold).is_some_and(|t| h.cycles() >= t) {
            self.film_mut().hold = None;
            if self.film().unwrap().units[0].play.as_ref().is_some_and(|p| !p.paused && !p.frozen) {
                h.write_u16(FMV + V_CMD, V_CONTINUE);
            }
        }
        if self.film().and_then(|f| f.timer_at).is_some_and(|t| h.cycles() >= t) {
            self.film_mut().timer_at = None;
            h.write_u16(FMV + V_TIMER, TIMER_COUNT);
        }
        if self.film().is_none() || self.film().unwrap().blocks.iter().all(|b| b.is_empty()) || h.cart_irq().is_none() {
            return;
        }
        let (mut v, mut a) = (0, 0);
        if !self.film().unwrap().blocks[0].is_empty() {
            v = h.read_u16(FMV + V_ISR);
        }
        if !self.film().unwrap().blocks[1].is_empty() {
            let base = audio_base(h);
            a = h.read_u16(base + A_ISR);
            if h.mono4() {
                a = a & (J_EVENTS & !0x0009) | if a & J_POLL_490 != 0 { J_POLL } else { 0 } | if a & J_UNF_490 != 0 { 0x0008 } else { 0 } | a >> 15;
            }
        }
        let before = self.ucm.sig_due.len();
        self.film_events(h, v, a);
        let mut lines = if v & I_PIC != 0 && self.film().unwrap().units[0].play.is_some() { PICTURE_LINES } else { 0 };
        for (k, tick) in [(1, a & J_POLL != 0), (0, v & I_TIM != 0)] {
            // Without a play the timer takes no time
            if tick && self.film().unwrap().units[k].play.is_some() {
                let poll = if k == 1 && self.film().unwrap().blocks[0].is_empty() { ALONE_LINES } else { POLL_LINES[k] };
                lines += if self.film_feed(h, k) { poll + COPY_LINES[k] } else if self.film().unwrap().feeds[k].fed { poll } else { Self::whole_lines(h, UNFED_TENTHS) };
            }
        }
        self.film_signals(h, 0);
        let sent = self.ucm.sig_due.len().saturating_sub(before) as u64;
        lines += (sent * SEND_TENTHS[h.mono4() as usize]).div_ceil(10);
        self.interrupt_lines(h, lines);
    }

    fn film_events(&mut self, h: &mut dyn Host, v: u16, a: u16) {
        if self.film().unwrap().units[0].play.is_some() {
            let mut ev = 0;
            for (bit, e) in [(I_PIC, EV_PIC), (I_GOP, EV_GOP), (I_SEQ, EV_SOS), (I_EOD, EV_LPD), (I_ESI, EV_EOS), (I_EII, EV_EOI), (I_NDAT, EV_BUF)] {
                ev |= if v & bit != 0 { e } else { 0 };
            }
            if ev & EV_PIC != 0 {
                if self.film().unwrap().place {
                    self.film_place(h);
                }
                ev |= self.film_new_size(h);
                self.film_hold(h);
            }
            if ev != 0 {
                self.film_status(h, 0, ev, if ev & EV_PIC != 0 { EV_PIC | EV_GOP | EV_SOS | EV_LPD | EV_NIS } else { 0 });
            }
            let done = v & I_NDAT != 0 && self.film().unwrap().feeds[0].drained;
            if done {
                self.film_done(h, 0);
            }
        }
        if self.film().unwrap().units[1].play.is_some() && a & J_EVENTS != 0 {
            self.film_status(h, 1, a & J_EVENTS, 0);
            if a & 0x0009 != 0 && self.film().unwrap().feeds[1].drained {
                self.film_done(h, 1);
            }
        }
    }

    // After a picture: slow motion waits, single pictures and scan stop until MV_Next (Green Book IX.8.2.3.3.2).
    fn film_hold(&mut self, h: &mut dyn Host) {
        let speed = self.film().unwrap().units[0].play.as_ref().map_or(0, |p| p.speed);
        if speed == 0 {
            return;
        }
        h.write_u16(FMV + V_CMD, V_PAUSE);
        let field = h.lines_per_field() as u64 * h.cycles_per_line() as u64;
        self.film_mut().hold = (2..=8).contains(&speed).then(|| h.cycles() + (speed as u64 - 1) * 2 * field);
    }

    // Picture size and rate from the stream go into the descriptor (Green Book, NIS event).
    fn film_new_size(&mut self, h: &mut dyn Host) -> u16 {
        let size = h.read_u32(FMV + V_SIZE);
        let u = &self.film().unwrap().units[0];
        let Some(map) = u.play.as_ref().map(|p| p.map) else { return 0 };
        // Green Book figure IX.8.6: hours, minutes, seconds, pictures a byte each; the chip packs two of them in a word (OpenCDI src/dvc.rs)
        let (sp, hm, info) = (h.read_u16(FMV + 0x58) as u32, h.read_u16(FMV + 0x5A) as u32, h.read_u16(FMV + 0x5C));
        u.set_field32(h, map, movie::MD_TIME_CD, (hm >> 6 & 0x1F) << 24 | (hm & 0x3F) << 16 | (sp >> 6 & 0x3F) << 8 | sp & 0x3F);
        u.set_field16(h, map, movie::MD_TMP_REF, info >> 2 & 0x3FF);
        let ucm = (size >> 16) << 17 | (size & 0xFFFF) << 1;
        if u.field32(h, map, movie::MD_IMG_SZ) == ucm {
            return 0;
        }
        u.set_field32(h, map, movie::MD_IMG_SZ, ucm);
        EV_NIS
    }

    // Puts events in the status block and sends the signal of those the title asked for; `gone` are the bits of the last picture.
    fn film_status(&mut self, h: &mut dyn Host, k: usize, ev: u16, gone: u16) {
        let u = &self.film().unwrap().units[k];
        let Some(p) = u.play.clone() else { return };
        let (mask, before) = (u.trigger(p.path), u.status);
        // A video buffer that stays empty is one event; audio sends one for each missing frame
        let level = if k == 0 { EV_BUF } else { 0 };
        let fresh = ev & !(before & level);
        let now = before & !gone | ev;
        self.film_mut().units[k].status = now;
        if p.asy != 0 {
            // Green Book figure IX.8.19: only underflow and decoding show in the audio block
            let shown = if k == 0 { now } else { now & 0x0018 };
            let old = h.read_u16(p.asy) & 0x8001;
            h.write_u16(p.asy, old | shown);
        }
        // bit 0 of the video mask is the data error, bit 0 of the audio one the end of the stream
        let wanted = mask & 0x07FF & if k == 0 { !1 } else { !0 };
        if fresh & wanted != 0 {
            // A signal holds the events of its own interrupt only, 0x2008 after an earlier 0x2010; Atlantis f=1678: 0x08C0 between pictures
            let sig = mask & 0xF800 | wanted & ev;
            // the events of a picture are taken together, those of the timer at once
            let late = if k == 0 && ev & EV_PIC != 0 { PICTURE_SIGNAL_LINES } else { 0 };
            self.film_send(h, p.pid, sig, late);
        }
    }

    fn film_send(&mut self, h: &mut dyn Host, pid: u16, sig: u16, late: u64) {
        let due = h.cycles() + late * h.cycles_per_line() as u64;
        self.log(&format!("f={} l={} film pid {pid} signal {sig:04X}", due / (h.lines_per_field() as u64 * h.cycles_per_line() as u64) + 1, h.scanline() as u64 + late));
        self.ucm.sig_due.push((due, pid, sig));
    }

    fn film_signals(&mut self, h: &mut dyn Host, late: u64) {
        if self.film().is_none() {
            return;
        }
        for k in 0..2 {
            for (pid, sig) in std::mem::take(&mut self.film_mut().units[k].signals) {
                self.film_send(h, pid, sig, late);
            }
        }
    }

    // A map in memory is played out: the loops are gone, the block says finished and its signal goes (Green Book figures IX.8.10, IX.8.19).
    fn film_done(&mut self, h: &mut dyn Host, k: usize) {
        let mut u = std::mem::take(&mut self.film_mut().units[k]);
        u.finish(h, DONE);
        self.film_mut().units[k] = u;
        self.film_stop(h, k == 1);
    }

    // The timer interrupt of one half (Green Book IX.8.3.3.7): one sector when its clock reference has come.
    fn film_feed(&mut self, h: &mut dyn Host, k: usize) -> bool {
        let f = self.film().unwrap();
        let Some(p) = f.units[k].play.clone() else { return false };
        // Green Book: wait mode, until the other half starts a play that names this path; the end of that play does not stop this one
        let named = f.units[1 - k].play.as_ref().is_some_and(|q| q.sync == p.path as i16);
        if p.paused || p.sync == -2 && !named && f.feeds[k].clock.is_none() {
            return false;
        }
        if k == 0 {
            self.film_start(h, &p);
        }
        let feed = self.film().unwrap().feeds[k].clone();
        let (buf, n, pcl) = if p.size == 0 {
            if feed.pos == 0 || h.read_u8(feed.pos) & 1 == 0 {
                return false;
            }
            (h.read_u32(feed.pos + 10), SECTOR[k], feed.pos)
        } else {
            let end = self.film().unwrap().units[k].loop_end(h, p.map).unwrap_or(p.size).min(p.size);
            if feed.pos >= end {
                self.film_mut().feeds[k].drained = true;
                return false;
            }
            (p.data + feed.pos, SECTOR[k].min(end - feed.pos), 0)
        };
        if let Some(scr) = pack_clock(h, buf) {
            match self.film_clock(h, k) {
                Some(now) if !clock_reached(now + if k == 0 || h.mono4() { DISC_LEAD } else { 0 }, scr) => return false,
                Some(_) => {}
                None => self.film_set_clock(h, k, scr, &p),
            }
        }
        if pcl != 0 {
            let (scr, sig) = (pack_clock(h, buf).unwrap_or(0), h.read_u16(pcl + 4));
            self.log(&format!("film half {k} takes {scr} signal {sig:04X} f={} l={}", h.cycles() / (h.lines_per_field() as u64 * h.cycles_per_line() as u64) + 1, h.scanline()));
        }
        if k == 0 && feed.first.is_none() {
            let first = first_picture(h, buf, n);
            self.film_mut().feeds[0].first = first;
        }
        self.film_copy(h, k, buf, n);
        self.film_mut().feeds[k].fed = true;
        self.film_mut().units[k].status &= if k == 0 { !(EV_BUF | EV_EOI | EV_EOS | EV_CNP) } else { !0x0009 };
        if pcl != 0 {
            self.film_buffer_done(h, k, pcl, &p);
        } else {
            self.film_mut().feeds[k].pos += n;
            self.film_loop(h, k, &p);
        }
        true
    }

    // The first pack of either half starts the clock of both; a synchronised play keeps the offset the title gave.
    fn film_set_clock(&mut self, h: &dyn Host, k: usize, scr: u64, p: &movie::Playing) {
        let now = h.cycles();
        self.log(&format!("film half {k} clock starts at {scr} f={} l={}", now / (h.lines_per_field() as u64 * h.cycles_per_line() as u64) + 1, h.scanline()));
        if let Some(c) = self.film_clock(h, 1 - k).filter(|c| {
            let d = (c.wrapping_sub(scr) & CLOCK_MASK) as i64;
            d.min(CLOCK_MASK as i64 + 1 - d) < CLOCK_APART
        }) {
            // The offset is the video clock less the audio clock
            let offset = if p.sync >= 0 { p.sync_offset } else { self.film().unwrap().units[1 - k].play.as_ref().map_or(0, |q| q.sync_offset) } as i32 as i64;
            let offset = if self.synced() { offset } else { 0 };
            let c = (c as i64 + if k == 0 { offset } else { -offset }) as u64 & CLOCK_MASK;
            self.film_mut().feeds[k].clock = Some((c, now));
        } else {
            self.film_mut().feeds[k].clock = Some((scr, now));
        }
    }

    // Observed (first pictures of twelve films, PAL and NTSC: 409 ticks before is accepted, 480 is not), the decoder starts a field before the first picture is due.
    fn film_start(&mut self, h: &mut dyn Host, p: &movie::Playing) {
        let feed = &self.film().unwrap().feeds[0];
        if feed.started || p.frozen {
            return;
        }
        let (Some(first), Some(now)) = (feed.first, self.film_clock(h, 0)) else { return };
        // The 490 starts later, 335 ticks are too early there; a synchronised play starts sooner (Atlantis f=1805 and 2621: 480 ticks) than one alone (Lost Eden f=1915: 480 are too early)
        let lead = match (h.mono4(), p.sync) {
            (true, _) => DISC_LEAD,
            (_, -1) => CLOCK_HZ * h.lines_per_field() as u64 * h.cycles_per_line() as u64 / Self::clock_rate(h),
            _ => SYNC_LEAD,
        };
        if clock_reached(now + lead, first) {
            self.log(&format!("film video starts at {now}, first picture time {first} sync {} f={} l={}", p.sync, h.cycles() / (h.lines_per_field() as u64 * h.cycles_per_line() as u64) + 1, h.scanline()));
            self.film_mut().feeds[0].started = true;
            h.write_u16(FMV + V_CMD, V_PLAY);
        }
    }

    // channel 1 moves the sector to the chip, asked for by the half's command register.
    fn film_copy(&mut self, h: &mut dyn Host, k: usize, buf: u32, n: u32) {
        h.write_u32(DMA1 + 0x0C, buf);
        h.write_u16(DMA1 + 0x0A, (n / 2) as u16);
        h.write_u8(DMA1 + 0x04, if k == 0 { 0x30 } else { 0x38 });
        h.write_u8(DMA1 + 0x05, 0x12);
        h.write_u16(DMA1 + 0x06, 0x0480);
        let reg = if k == 0 { FMV + V_CMD } else { audio_base(h) + A_CMD };
        h.write_u16(reg, DMA);
    }

    // Green Book IX.8.3.3.7 (3): the buffer is free again, its signal goes to the process that plays.
    fn film_buffer_done(&mut self, h: &mut dyn Host, k: usize, pcl: u32, p: &movie::Playing) {
        let ctrl = h.read_u8(pcl) & !1;
        h.write_u8(pcl, ctrl);
        h.write_u32(pcl + 24, 0);
        let next = std::mem::take(&mut self.film_mut().feeds[k].next);
        let chain = h.read_u32(pcl + 6);
        self.film_mut().feeds[k].pos = if next != 0 { next } else { chain };
        let sig = h.read_u16(pcl + 4);
        if sig != 0 {
            let late = match k {
                1 => AUDIO_SIGNAL_LINES,
                _ if self.film().unwrap().units[1].play.is_some() => VIDEO_SIGNAL_LINES + BOTH_SIGNAL_LINES,
                _ => VIDEO_SIGNAL_LINES,
            };
            self.film_send(h, p.pid, sig, late);
        }
        if next != 0 {
            self.film_status(h, 0, EV_CNP, 0);
        }
    }

    // The end of a loop area starts it again until its count is gone (Green Book, MD_LCntr).
    fn film_loop(&mut self, h: &mut dyn Host, k: usize, p: &movie::Playing) {
        let u = &self.film().unwrap().units[k];
        let Some(end) = u.loop_end(h, p.map) else { return };
        if self.film().unwrap().feeds[k].pos < end {
            return;
        }
        let left = u.field16(h, p.map, movie::MD_LCNTR).saturating_sub(1);
        u.set_field16(h, p.map, movie::MD_LCNTR, left);
        if left != 0 {
            let start = u.loop_start(h, p.map);
            let f = self.film_mut();
            f.feeds[k].pos = start;
            f.feeds[k].clock = None;
        }
    }

    // MA_Status and MV_Status for the clock field: 31 bits of 22.5 kHz.
    pub(crate) fn film_state_block(&mut self, h: &mut dyn Host, k: usize, r: &mut Regs) -> Out {
        let u = &self.film().unwrap().units[k];
        let Some(p) = u.play.clone() else { return Out::Err(movie::E_NOPLAY) };
        r.d[0] = p.map as u32;
        let a = r.a[0];
        if a == 0 {
            return Out::Done;
        }
        let clock = self.film_clock(h, k).map_or(u32::MAX, |c| c as u32);
        let pos = if p.size == 0 { 0 } else { self.film().unwrap().feeds[k].pos };
        let stream = u.field16(h, p.map, movie::MD_STREAM);
        if k == 1 {
            let att = u.field32(h, p.map, movie::MD_ATT);
            let base = audio_base(h);
            let head = h.read_u32(base + A_HEAD);
            h.write_u16(a, stream);
            h.write_u32(a + 2, att);
            h.write_u32(a + 6, if head == 0 { u32::MAX } else { head });
            h.write_u32(a + 10, pos);
            // 18 bytes are written, the reserved ones stay
            h.write_u32(a + 14, clock);
        } else {
            let (lcnt, size, code, tmp, rate) = (u.field16(h, p.map, movie::MD_LCNTR), u.field32(h, p.map, movie::MD_IMG_SZ), u.field32(h, p.map, movie::MD_TIME_CD), u.field16(h, p.map, movie::MD_TMP_REF), u.field16(h, p.map, movie::MD_PIC_RT));
            h.write_u16(a, lcnt);
            h.write_u32(a + 2, pos);
            h.write_u32(a + 6, p.speed);
            h.write_u32(a + 10, size);
            h.write_u32(a + 14, code);
            h.write_u16(a + 18, tmp);
            h.write_u16(a + 20, stream);
            h.write_u8(a + 22, (rate >> 8) as u8);
            h.write_u32(a + 24, clock);
        }
        Out::Done
    }
}
