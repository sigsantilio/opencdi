use std::collections::VecDeque;
use std::path::Path;
use log::{info, trace};

#[path = "mpeg/mod.rs"]
pub mod mpeg;

use self::mpeg::Video;

/// DCLK runs at 45 kHz, counted against the CPU clock
pub const DCLK_FREQ: u64 = 45_000;

// FMV Register Byte Offsets (within 0xE04000..0xE040FF)
pub const FMV_IER: usize = 0x60;
pub const FMV_ISR: usize = 0x62;
pub const FMV_TIMER: usize = 0x64;
pub const FMV_PICTURE_PERIOD: usize = 0xA8;
pub const FMV_DISPLAY_PERIOD: usize = 0xAA;
pub const FMV_SYSCMD: usize = 0xC0;
pub const FMV_VIDCMD: usize = 0xC2;
pub const FMV_STREAM: usize = 0xC4;
pub const FMV_SYNC: usize = 0xC6; // bit 2: pictures follow the system clock
pub const FMV_IVEC: usize = 0xDC;
pub const FMV_XFER: usize = 0xDE;
pub const FMV_BORDER_R: usize = 0x66;
pub const FMV_SCRPOS_Y: usize = 0x74;

// Largest MPEG-1 picture the DVC framebuffer holds (constrained parameters).
pub const FB_MAX_W: usize = 768;
pub const FB_MAX_H: usize = 576;

// VMPEG DSP attenuation targets (four bytes, 1 dB steps, bit 7 mute), kept in the register file; IMPEG keeps its two words at 0x20C/0x20E.
const FMA_ATT: usize = 0x90;
const IMPEG_ATT: usize = 0x100 + 0x0C;

// FMA Register Byte Offsets (within 0xE03000..0xE030FF)
pub const FMA_CMD: usize = 0x00;
pub const FMA_MODE: usize = 0x04;
pub const FMA_STREAM: usize = 0x08;
pub const FMA_IVEC: usize = 0x0C;
pub const FMA_ISR: usize = 0x1A;
pub const FMA_IER: usize = 0x1C;

// FMV Interrupt Status / Enable bits
pub const FMV_IRQ_SEQ: u16   = 1 << 0;  // 0x0001: Sequence header / first picture
pub const FMV_IRQ_GOP: u16   = 1 << 1;  // 0x0002: Group of Pictures header
pub const FMV_IRQ_PIC: u16   = 1 << 2;  // 0x0004: Picture displayed
pub const FMV_IRQ_EOD: u16   = 1 << 3;  // 0x0008: End of data / last picture
pub const FMV_IRQ_RFB: u16   = 1 << 4;  // 0x0010: Request for bits
pub const FMV_IRQ_NDAT: u16  = 1 << 5;  // 0x0020: No data / underflow
pub const FMV_IRQ_OVF: u16   = 1 << 6;  // 0x0040: Overflow
pub const FMV_IRQ_DCL: u16   = 1 << 7;  // 0x0080: Display control latched
pub const FMV_IRQ_TIM: u16   = 1 << 8;  // 0x0100: Timer tick
pub const FMV_IRQ_ESI: u16   = 1 << 9;  // 0x0200: End of sequence in stream
pub const FMV_IRQ_EII: u16   = 1 << 10; // 0x0400: End of ISO program in stream
pub const FMV_IRQ_VSYNC: u16 = 1 << 11; // 0x0800: Vertical sync
pub const FMV_IRQ_PAI: u16   = 1 << 12; // 0x1000: Pause acknowledged
pub const FMV_IRQ_VCUP: u16  = 1 << 13; // 0x2000: Video control update
pub const FMV_IRQ_ERDD: u16  = 1 << 14; // 0x4000: Error DRAM decoder
pub const FMV_IRQ_ERDV: u16  = 1 << 15; // 0x8000: Error DRAM video

// FMA Interrupt Status / Enable bits
pub const FMA_IRQ_EOI: u16   = 1 << 0;  // 0x0001: End of ISO program
pub const FMA_IRQ_UNF: u16   = 1 << 3;  // 0x0008: Underflow
pub const FMA_IRQ_DEC: u16   = 1 << 2;  // 0x0004: Decoded data ready
pub const FMA_IRQ_PLAY: u16  = 1 << 4;  // 0x0010: Playback active
pub const FMA_IRQ_POLL: u16  = 1 << 8;  // 0x0100: Timer tick

// =========================================================================
// MPEG Audio Layer-II Decoder (oxideav-mp2)
// =========================================================================

/// One decoded frame: samples per channel, sample rate and the four header bytes.
pub struct DecodedFrame {
    pub samples: usize,
    pub rate: u32,
    pub header: [u8; 4],
}

pub struct Mp2Decoder {
    state: oxideav_mp2::frame::FrameDecodeState,
    pub pcm: VecDeque<(f32, f32)>,
    pub last_sample_rate: u32,
    pub errors: u64,
    pub resync_bytes: u64,
    pub synchronized: bool,
    pub conceal_discontinuity_frame: bool,
    pub concealed_frames: u64,
    /// Bytes of the last frame decoded, replayed on load to rebuild the filterbank.
    pub last_frame: Vec<u8>,
}

impl Default for Mp2Decoder {
    fn default() -> Self {
        Self {
            state: oxideav_mp2::frame::FrameDecodeState::default(),
            pcm: VecDeque::new(),
            last_sample_rate: 44_100,
            errors: 0,
            resync_bytes: 0,
            synchronized: false,
            conceal_discontinuity_frame: false,
            concealed_frames: 0,
            last_frame: Vec::new(),
        }
    }
}

impl Mp2Decoder {
    pub fn reset(&mut self) {
        self.state.reset();
        self.pcm.clear();
        self.errors = 0;
        self.resync_bytes = 0;
        self.synchronized = false;
        self.conceal_discontinuity_frame = false;
        self.concealed_frames = 0;
        self.last_frame.clear();
    }

    pub fn decode_available(&mut self, input: &mut VecDeque<u8>) -> u64 {
        let mut decoded = 0;
        let mut scanned = 0u64;
        while self.decode_frame(input, &mut scanned).is_some() {
            decoded += 1;
        }
        decoded
    }

    /// Decodes the next whole frame into `pcm`; `None` when the input holds no whole frame.
    pub fn decode_one(&mut self, input: &mut VecDeque<u8>) -> Option<DecodedFrame> {
        let mut scanned = 0u64;
        self.decode_frame(input, &mut scanned)
    }

    fn decode_frame(&mut self, input: &mut VecDeque<u8>, scanned: &mut u64) -> Option<DecodedFrame> {
        loop {
            if input.len() < 4 {
                return None;
            }
            let head = [input[0], input[1], input[2], input[3]];
            let header = match oxideav_mp2::header::FrameHeader::parse(&head) {
                Ok(header) => header,
                Err(_) => {
                    let lost_sync = self.synchronized;
                    input.pop_front();
                    if lost_sync {
                        self.errors += 1;
                        self.synchronized = false;
                    } else {
                        self.resync_bytes += 1;
                        *scanned += 1;
                    }
                    continue;
                }
            };
            let frame_size = header.frame_size_bytes();
            if input.len() < frame_size {
                return None;
            }
            let contiguous = input.make_contiguous();
            match oxideav_mp2::frame::decode_frame_with(&contiguous[..frame_size], &mut self.state) {
                Ok(frame) => {
                    if frame.header.sample_rate > 0 {
                        self.last_sample_rate = frame.header.sample_rate;
                    }
                    let samples = frame.pcm.first().map_or(0, Vec::len);
                    if self.conceal_discontinuity_frame {
                        if *scanned != 0 {
                            self.pcm.extend(std::iter::repeat((0.0f32, 0.0f32)).take(samples));
                            self.concealed_frames += 1;
                        }
                        self.conceal_discontinuity_frame = false;
                    }
                    Self::append_native(&mut self.pcm, &frame.pcm);
                    self.last_frame.clear();
                    self.last_frame.extend_from_slice(&contiguous[..frame_size]);
                    input.drain(..frame_size);
                    self.synchronized = true;
                    return Some(DecodedFrame { samples, rate: self.last_sample_rate, header: head });
                }
                Err(_) => {
                    input.pop_front();
                    self.state.reset();
                    self.last_frame.clear();
                    self.errors += 1;
                    self.synchronized = false;
                }
            }
        }
    }

    /// Samples per frame and sample rate of the frame at the head of the input, if its header parses.
    pub fn peek_interval(input: &VecDeque<u8>) -> Option<(u32, u32)> {
        if input.len() < 4 {
            return None;
        }
        let head = [input[0], input[1], input[2], input[3]];
        let h = oxideav_mp2::header::FrameHeader::parse(&head).ok()?;
        Some((if h.lsf { 576 } else { 1152 }, h.sample_rate))
    }

    /// Decode-time spacing of a frame in 22.5 kHz units, rounded up.
    pub fn interval_units(samples: u32, rate: u32) -> u64 {
        if rate == 0 { 0 } else { (u64::from(samples) * 22_500 + u64::from(rate) - 1) / u64::from(rate) }
    }

    fn append_native(output: &mut VecDeque<(f32, f32)>, channels: &[Vec<f64>]) {
        let Some(left) = channels.first() else { return; };
        let right = channels.get(1).unwrap_or(left);
        for (&l, &r) in left.iter().zip(right.iter()) {
            output.push_back((
                (l as f32).clamp(-1.0, 1.0),
                (r as f32).clamp(-1.0, 1.0),
            ));
        }
    }
}

// =========================================================================
// MPEG-1 System Stream Demuxer
// =========================================================================

#[derive(Default)]
pub struct MpegSystemDemux {
    pub pending: Vec<u8>,
    pub video: Vec<u8>,
    pub audio: VecDeque<u8>,
    pub last_scr: Option<u64>,
    pub first_video_pts: Option<u64>,
    pub last_video_pts: Option<u64>,
    pub last_video_dts: Option<u64>,
    /// PTS of the first intra picture, the first one the decoder can show; `intra_scan` holds the last six video bytes until it is found.
    pub first_intra_pts: Option<u64>,
    pub intra_scan: u64,
    pub intra_scan_pts: Option<u64>,
    pub intra_scan_done: bool,
    pub first_audio_pts: Option<u64>,
    pub last_audio_pts: Option<u64>,
    pub selected_audio_stream: Option<u8>,
    pub selected_video_stream: Option<u8>,
    pub program_ends: u64,
    /// Decode clock: pack SCR in 22.5 kHz units and mux rate in 50 byte/s units, set at each pack header.
    pub scr_base: Option<u64>,
    pub mux_rate: u64,
    /// Bytes fed since the last pack header (4 at the header itself).
    pub pack_bytes: u64,
    /// Free-running decode clock (22.5 kHz units): runs with the CPU between pack headers and never steps back; `run_frac` is its sub-unit remainder.
    pub run: Option<u64>,
    pub run_frac: u64,
    /// Scheduled decode times (22.5 kHz units), one per audio frame, capped like a hardware ring of 32.
    pub due: VecDeque<u64>,
    pub last_due: Option<u64>,
    /// Decode-time spacing of one frame in 22.5 kHz units; 0 until the first frame after a reset is decoded.
    pub interval: u64,
    /// Audio packets and pack headers parsed since the last drain, in stream order.
    pub events: Vec<AudioEvent>,
}

/// A point at which the decode schedule is evaluated: the clock then, and the PTS (DTS if present) of an audio packet.
pub struct AudioEvent {
    pub packet: bool,
    pub pts: Option<u64>,
    pub clock: Option<u64>,
}

pub const DUE_RING: usize = 32;
// Decode times are 31 bits (a 33-bit timestamp in 22.5 kHz units) and wrap.
const CLOCK_MASK: u64 = 0x7FFF_FFFF;

fn clock_before(a: u64, b: u64) -> bool {
    a.wrapping_sub(b) & CLOCK_MASK >= 0x4000_0000
}

impl MpegSystemDemux {
    pub fn clear(&mut self) {
        self.pending.clear();
        self.video.clear();
        self.audio.clear();
        self.last_scr = None;
        self.first_video_pts = None;
        self.last_video_pts = None;
        self.last_video_dts = None;
        self.restart_intra_scan();
        self.first_audio_pts = None;
        self.last_audio_pts = None;
        self.program_ends = 0;
        self.scr_base = None;
        self.mux_rate = 0;
        self.pack_bytes = 0;
        self.run = None;
        self.run_frac = 0;
        self.due.clear();
        self.last_due = None;
        self.interval = 0;
        self.events.clear();
    }

    fn restart_intra_scan(&mut self) {
        self.first_intra_pts = None;
        self.intra_scan = u64::MAX;
        self.intra_scan_pts = None;
        self.intra_scan_done = false;
    }

    // A packet's PTS belongs to the first picture whose start code begins in that packet.
    fn scan_first_intra(&mut self, payload: &[u8], pts: Option<u64>) {
        if self.intra_scan_done {
            return;
        }
        let (mut earlier, mut here) = (self.intra_scan_pts.take(), pts);
        for (i, &b) in payload.iter().enumerate() {
            self.intra_scan = self.intra_scan << 8 | u64::from(b);
            if self.intra_scan >> 16 & 0xFFFF_FFFF != 0x0000_0100 {
                continue;
            }
            let pts = if i >= 5 { here.take() } else { earlier.take() };
            if self.intra_scan >> 3 & 7 == 1 {
                self.first_intra_pts = pts;
                self.intra_scan_done = true;
                return;
            }
        }
        self.intra_scan_pts = here;
    }

    fn save_due(&mut self, t: u64) -> bool {
        if self.due.len() < DUE_RING {
            self.due.push_back(t);
            self.last_due = Some(t);
            true
        } else {
            log::warn!("DVC audio decode schedule full");
            false
        }
    }

    /// Schedules one decode per frame interval after the last scheduled time, up to but not including `until`.
    pub fn backfill(&mut self, until: u64) {
        let (Some(last), true) = (self.last_due, self.interval != 0) else { return };
        let mut next = (last + self.interval) & CLOCK_MASK;
        while clock_before(next, until) {
            if !self.save_due(next) {
                break;
            }
            next = (next + self.interval) & CLOCK_MASK;
        }
    }

    /// Removes and counts the scheduled times before `clock`.
    pub fn pop_due(&mut self, clock: u64) -> usize {
        let mut n = 0;
        while self.due.front().is_some_and(|&t| clock_before(t, clock)) {
            self.due.pop_front();
            n += 1;
        }
        n
    }

    fn clock_at(&self, bytes: u64) -> Option<u64> {
        let base = self.scr_base?;
        (self.mux_rate != 0).then(|| (base + bytes * 450 / self.mux_rate) & CLOCK_MASK)
    }

    /// Decode clock in 22.5 kHz units: the last pack's SCR plus the bytes fed since, at the mux rate.
    pub fn clock(&self) -> Option<u64> {
        self.clock_at(self.pack_bytes)
    }

    /// Moves the free-running clock forward to a data clock reading and returns it; a reading behind it changes nothing.
    pub fn merge_clock(&mut self, c: u64) -> u64 {
        match self.run {
            Some(r) if !clock_before(r, c) => r,
            _ => {
                self.run = Some(c);
                c
            }
        }
    }

    /// Runs the free-running clock for `cycles` at 176,400 bytes/s of stream data (2,352 per 1/75 s).
    pub fn run_clock(&mut self, cycles: u32, cpu_hz: u64) -> Option<u64> {
        let r = self.run?;
        if self.mux_rate == 0 {
            return None;
        }
        let per_unit = cpu_hz * self.mux_rate;
        self.run_frac += cycles as u64 * 176_400 * 450;
        let n = self.run_frac / per_unit;
        self.run_frac %= per_unit;
        let r = (r + n) & CLOCK_MASK;
        self.run = Some(r);
        Some(r)
    }

    fn eat(&mut self, n: usize) {
        self.pending.drain(..n);
        self.pack_bytes += n as u64;
    }

    pub fn feed(&mut self, bytes: &[u8]) {
        self.pending.extend_from_slice(bytes);
        self.parse_available();
    }

    fn find_prefix(bytes: &[u8]) -> Option<usize> {
        bytes.windows(3).position(|w| w == [0, 0, 1])
    }

    fn parse_available(&mut self) {
        loop {
            let Some(prefix) = Self::find_prefix(&self.pending) else {
                if self.pending.len() > 2 {
                    let keep = self.pending.split_off(self.pending.len() - 2);
                    self.pending = keep;
                }
                return;
            };
            if prefix != 0 {
                self.eat(prefix);
            }
            if self.pending.len() < 4 {
                return;
            }

            let stream_id = self.pending[3];
            match stream_id {
                0xBA => { // Pack Header
                    if self.pending.len() < 12 {
                        return;
                    }
                    if self.pending[4] & 0xF0 == 0x20 {
                        let scr = Self::decode_mpeg1_scr(&self.pending[4..9]);
                        self.last_scr = Some(scr);
                        self.scr_base = Some(scr >> 2);
                        self.mux_rate = Self::decode_mpeg1_mux(&self.pending[9..12]);
                        self.pending.drain(..12);
                        self.pack_bytes = 4;
                        self.events.push(AudioEvent { packet: false, pts: None, clock: self.clock() });
                    } else {
                        if self.pending.len() < 14 {
                            return;
                        }
                        let size = 14 + (self.pending[13] & 7) as usize;
                        if self.pending.len() < size {
                            return;
                        }
                        self.eat(size);
                    }
                }
                0xB9 => { // ISO Program End
                    self.eat(4);
                    self.program_ends += 1;
                }
                _ => {
                    if self.pending.len() < 6 {
                        return;
                    }
                    let payload_len = usize::from(u16::from_be_bytes([self.pending[4], self.pending[5]]));
                    if payload_len == 0 {
                        let Some(next) = Self::find_prefix(&self.pending[4..]).map(|v| v + 4) else {
                            return;
                        };
                        self.eat(next);
                        continue;
                    }
                    let packet_len = 6 + payload_len;
                    if self.pending.len() < packet_len {
                        return;
                    }
                    let packet: Vec<u8> = self.pending[..packet_len].to_vec();
                    self.eat(packet_len);
                    self.consume_packet(stream_id, &packet);
                }
            }
        }
    }

    fn consume_packet(&mut self, stream_id: u8, packet: &[u8]) {
        if !(0xC0..=0xEF).contains(&stream_id) {
            return;
        }
        let Some((payload, pts, dts)) = Self::pes_payload(packet) else {
            return;
        };
        if (0xE0..=0xEF).contains(&stream_id)
            && self.selected_video_stream.map_or(true, |selected| stream_id & 0x0F == selected)
        {
            self.video.extend_from_slice(payload);
            self.scan_first_intra(payload, pts);
            if let Some(pts) = pts {
                self.first_video_pts.get_or_insert(pts);
                self.last_video_pts = Some(pts);
            }
            if let Some(dts) = dts.or(pts) {
                self.last_video_dts = Some(dts);
            }
        } else if (0xC0..=0xDF).contains(&stream_id)
            && self.selected_audio_stream.map_or(true, |selected| stream_id & 0x1F == selected)
        {
            self.audio.extend(payload.iter().copied());
            if let Some(pts) = pts {
                self.first_audio_pts.get_or_insert(pts);
                self.last_audio_pts = Some(pts);
            }
            self.events.push(AudioEvent { packet: true, pts: dts.or(pts).map(|t| t >> 2), clock: self.clock() });
        }
    }

    fn decode_mpeg1_scr(bytes: &[u8]) -> u64 {
        (u64::from(bytes[0] & 0x0E) << 29)
            | (u64::from(bytes[1]) << 22)
            | (u64::from(bytes[2] & 0xFE) << 14)
            | (u64::from(bytes[3]) << 7)
            | u64::from(bytes[4] >> 1)
    }

    fn decode_mpeg1_mux(bytes: &[u8]) -> u64 {
        (u64::from(bytes[0] & 0x7F) << 15) | (u64::from(bytes[1]) << 7) | u64::from(bytes[2] >> 1)
    }

    fn pes_payload(packet: &[u8]) -> Option<(&[u8], Option<u64>, Option<u64>)> {
        let mut at = 6usize;
        while packet.get(at) == Some(&0xFF) {
            at += 1;
        }
        if packet.get(at).is_some_and(|b| b & 0xC0 == 0x40) {
            at += 2;
        }

        let marker = *packet.get(at)?;
        let mut pts = None;
        let mut dts = None;
        if marker & 0xC0 == 0x80 {
            // MPEG-2 PES header
            let flags = *packet.get(at + 1)?;
            let header_len = usize::from(*packet.get(at + 2)?);
            if flags & 0x80 != 0 && header_len >= 5 {
                pts = Self::decode_pts(packet.get(at + 3..at + 8)?);
            }
            if flags & 0x40 != 0 && header_len >= 10 {
                dts = Self::decode_pts(packet.get(at + 8..at + 13)?);
            }
            at += 3 + header_len;
        } else {
            match marker >> 4 {
                0x2 => {
                    pts = Self::decode_pts(packet.get(at..at + 5)?);
                    at += 5;
                }
                0x3 => {
                    pts = Self::decode_pts(packet.get(at..at + 5)?);
                    dts = Self::decode_pts(packet.get(at + 5..at + 10)?);
                    at += 10;
                }
                _ if marker == 0x0F => at += 1,
                _ => {} // Direct payload without PTS or stuffing
            }
        }
        packet.get(at..).map(|payload| (payload, pts, dts))
    }

    fn decode_pts(bytes: &[u8]) -> Option<u64> {
        if bytes.len() < 5 || bytes[0] & 1 == 0 || bytes[2] & 1 == 0 || bytes[4] & 1 == 0 {
            return None;
        }
        Some(
            (u64::from((bytes[0] >> 1) & 7) << 30)
                | (u64::from(bytes[1]) << 22)
                | (u64::from(bytes[2] >> 1) << 15)
                | (u64::from(bytes[3]) << 7)
                | u64::from(bytes[4] >> 1),
        )
    }
}

// =========================================================================
// Digital Video Cartridge (DVC) Core
// =========================================================================

pub struct Dvc {
    pub rom: Option<Box<[u8; 256 * 1024]>>,
    pub ram1: Box<[u8; 1024 * 1024]>,   // 1 MB DVC RAM block 1 (0xD00000..0xDFFFFF)
    pub ram2: Box<[u8; 512 * 1024]>,    // 512 KB Picture DRAM (0xE80000..0xEFFFFF)
    pub ram2_enabled: bool,
    pub reg_write_count: u32,
    pub reg_read_count: u32,
    pub rom_read_count: u32,

    // Register files (256 bytes each)
    pub fma_regs: Box<[u8; 256]>,
    pub fmv_regs: Box<[u8; 256]>,
    pub impeg: bool, // IMPEG cartridge on the Mono-IV board: extra register windows below
    pub impeg_regs: Box<[u8; 0x300]>, // 0xE04100-0xE043FF on IMPEG (data port and audio block); fixed size, so a state cannot load it short
    pub impeg_fw: Vec<u8>, // 0xE04800-0xE07FFF on IMPEG: firmware windows, plain RAM, never run (not saved: nothing reads it back)
    pub impeg_pio: bool, // IMPEG audio fed by programmed I/O
    pub impeg_hi_valid: bool, // the high byte of the next data-port word has been written
    pub impeg_ivec_zero_logged: bool,

    // Mirrored fields for easy access
    pub fma_cmd: u16,
    pub fma_isr: u16,
    pub fma_ier: u16,
    pub fma_ivec: u16,
    pub fmv_isr: u16,
    pub fmv_ier: u16,
    pub fmv_ivec: u16,
    pub fmv_playback_active: bool,
    pub fmv_decoder_active: bool,

    // Clock tracking
    pub total_cycles: u64,
    pub dclk: u32,
    pub dclk_accum: u64,
    pub timer_accum: u64,
    pub timer_counter: u16,

    // Controls
    pub video_playing: bool,
    pub video_armed: bool,
    pub decoder_enabled: bool,
    pub audio_armed: bool,
    pub audio_enabled: bool,
    pub vcd_pixel_clock_13_5: bool,
    pub sync_step: i32, // 1: late pictures run 1/8 period shorter, -1: early ones 1/8 longer, until they are back on the stream's clock

    // Timecode tracking
    pub display_timecode: u32,
    pub decoder_timecode: u32,
    pub display_frame_counter: u32,
    pub decoder_frame_counter: u32,
    pub fps: f64,
    pub frame_accum: f64,
    pub last_seq_width: usize,
    pub last_seq_height: usize,
    pub last_seq_fps: f64,
    pub last_seq_par: f64,
    pub video_bytes_this_vsync: usize,
    pub video_idle_vsyncs: u32,
    pub has_pending_frame: bool,
    pub pending_frame_idx: usize,
    pub pending_frame_pts: u64,
    pub video_pts_base: u64,
    pub video_pts_valid: bool,
    pub min_video_pts_seen: u64,
    pub has_min_video_pts: bool,
    pub audio_pts_base: u64,
    pub audio_pts_valid: bool,
    pub audio_real_samples_decoded: u64,
    pub audio_buffered_hint: usize,
    pub vsync_hz: f64,
    // CPU clock the cycle counts are measured in (set by the bus from the video standard).
    pub cpu_hz: u64,

    // Stream & Demux
    pub dvc_stream_fifo: Vec<u8>,
    pub fma_stream_fifo: Vec<u8>,
    pub transfer_for_fma: bool,
    pub fma_dma_seen: bool,
    pub dma_requested: bool,
    pub framebuffer: Box<[u32; FB_MAX_W * FB_MAX_H]>,
    /// Display window latched by VIDCMD WIN: screen y, screen x, height, width, picture y, picture x (pixels, x in normal resolution).
    pub window: [u16; 6],
    pub border_color: u32,

    pub demux: MpegSystemDemux,
    pub fma_demux: MpegSystemDemux,
    pub mp2: Mp2Decoder,
    pub audio_sample_rate: u32,
    pub audio_out: VecDeque<(f32, f32)>,
    // Set by an FMA stop or stream reset; the bus clears the unplayed output audio in the same line.
    pub audio_stopped: bool,
    // VMPEG DSP attenuation upload in progress: bytes taken so far (None when idle).
    dsp_att: Option<(usize, [u8; 4])>,

    pub video_decoder: Option<Video>,
    pub video_width: usize,
    pub video_height: usize,
    pub frames_decoded_count: usize,
    pub frames_presented_count: usize,
    pub vsync_counter: usize,
    pub underflow_count: u32,
    // A frame has been decoded since the last parser reset (the next first frame is silent until then).
    pub fma_started: bool,
    // CPU cycles times 75 accumulated toward the next 1/75 s FMA tick.
    pub fma_tick_accum: u64,
    // Event bits (0x04 header change, 0x08 underflow, 0x10 first frame) the next tick delivers to the ISR.
    pub fma_pending: u16,
    // Header (padding and private bits cleared) of the last decoded frame; 0 after a reset.
    pub fma_last_header: u32,
    pub has_valid_frame: bool,
}

impl Dvc {
    pub fn new() -> Self {
        let mut d = Self {
            rom: None,
            ram1: vec![0u8; 1024 * 1024].into_boxed_slice().try_into().unwrap(),
            ram2: vec![0u8; 512 * 1024].into_boxed_slice().try_into().unwrap(),
            ram2_enabled: false,
            reg_write_count: 0,
            reg_read_count: 0,
            rom_read_count: 0,

            fma_regs: vec![0u8; 256].into_boxed_slice().try_into().unwrap(),
            fmv_regs: vec![0u8; 256].into_boxed_slice().try_into().unwrap(),
            impeg: false,
            impeg_regs: Box::new([0; 0x300]),
            impeg_fw: vec![0; 0x3800],
            impeg_pio: false,
            impeg_hi_valid: false,
            impeg_ivec_zero_logged: false,

            fma_cmd: 0,
            fma_isr: 0,
            fma_ier: 0,
            fma_ivec: 0,
            fmv_isr: 0,
            fmv_ier: 0,
            fmv_ivec: 0,
            fmv_playback_active: false,
            fmv_decoder_active: false,

            total_cycles: 0,
            dclk: 0,
            dclk_accum: 0,
            timer_accum: 0,
            timer_counter: 0,

            video_playing: false,
            video_armed: false,
            decoder_enabled: false,
            audio_armed: false,
            audio_enabled: false,
            vcd_pixel_clock_13_5: false,
            sync_step: 0,

            display_timecode: 0,
            decoder_timecode: 0,
            display_frame_counter: 0,
            decoder_frame_counter: 0,
            fps: 25.0,
            frame_accum: 0.0,
            last_seq_width: 0,
            last_seq_height: 0,
            last_seq_fps: 0.0,
            last_seq_par: 1.0,
            video_bytes_this_vsync: 0,
            video_idle_vsyncs: 0,
            has_pending_frame: false,
            pending_frame_idx: 0,
            pending_frame_pts: 0,
            video_pts_base: 0,
            video_pts_valid: false,
            min_video_pts_seen: 0,
            has_min_video_pts: false,
            audio_pts_base: 0,
            audio_pts_valid: false,
            audio_real_samples_decoded: 0,
            audio_buffered_hint: 0,
            vsync_hz: 50.0,
            cpu_hz: 15_000_000,

            dvc_stream_fifo: Vec::with_capacity(128 * 1024),
            fma_stream_fifo: Vec::with_capacity(64 * 1024),
            transfer_for_fma: false,
            fma_dma_seen: false,
            dma_requested: false,
            framebuffer: vec![0xFF00_0000; FB_MAX_W * FB_MAX_H].into_boxed_slice().try_into().unwrap(),
            window: [0; 6],
            border_color: 0xFF00_0000,

            demux: MpegSystemDemux::default(),
            fma_demux: MpegSystemDemux::default(),
            mp2: Mp2Decoder::default(),
            audio_sample_rate: 44_100,
            audio_out: VecDeque::with_capacity(16 * 1024),
            audio_stopped: false,
            dsp_att: None,

            video_decoder: None,
            video_width: 352,
            video_height: 240,
            frames_decoded_count: 0,
            frames_presented_count: 0,
            vsync_counter: 0,
            underflow_count: 0,
            fma_started: false,
            fma_tick_accum: 0,
            fma_pending: 0,
            fma_last_header: 0,
            has_valid_frame: false,
        };
        d.reset_regs();
        d.mute_impeg_attenuation();
        d
    }

    pub fn reset(&mut self) {
        self.ram1.fill(0);
        self.ram2.fill(0);
        self.framebuffer.fill(0xFF00_0000);
        self.window = [0; 6];
        self.border_color = 0xFF00_0000;
        self.has_valid_frame = false;
        self.ram2_enabled = false;
        self.last_seq_width = 0;
        self.last_seq_height = 0;
        self.last_seq_fps = 0.0;
        self.last_seq_par = 1.0;
        self.reg_write_count = 0;
        self.reg_read_count = 0;
        self.rom_read_count = 0;

        self.reset_stream();
        self.reset_regs();
        self.impeg_regs.fill(0);
        self.mute_impeg_attenuation();
        self.impeg_fw.fill(0);
        (self.impeg_pio, self.impeg_hi_valid) = (false, false);
    }

    pub fn reset_video_stream(&mut self) {
        self.video_playing = false;
        self.sync_step = 0;
        self.video_armed = false;
        self.decoder_enabled = false;
        self.fmv_playback_active = false;
        self.fmv_decoder_active = false;
        self.video_decoder = None;
        self.frames_decoded_count = 0;
        self.frames_presented_count = 0;
        self.underflow_count = 0;
        self.frame_accum = 0.0;
        self.video_bytes_this_vsync = 0;
        self.video_idle_vsyncs = 0;
        self.has_pending_frame = false;
        self.pending_frame_idx = 0;
        self.pending_frame_pts = 0;
        self.video_pts_base = 0;
        self.video_pts_valid = false;
        self.min_video_pts_seen = 0;
        self.has_min_video_pts = false;
        self.display_timecode = 0;
        self.decoder_timecode = 0;
        self.display_frame_counter = 0;
        self.decoder_frame_counter = 0;
        self.dvc_stream_fifo.clear();
        self.demux.clear();
        self.set_fmv_word(0x58, 0);
        self.set_fmv_word(0x5A, 0);
        self.set_fmv_word(0x08, 0);
        self.set_fmv_word(0x0A, 0);
        self.set_fmv_word(0x0C, 0x0000);
        self.set_fmv_word(0x5C, 0x0000);
    }

    pub fn reset_stream(&mut self) {
        self.reset_video_stream();
        self.audio_armed = false;
        self.audio_enabled = false;
        self.vcd_pixel_clock_13_5 = false;
        self.dma_requested = false;
        self.total_cycles = 0;
        self.dclk = 0;
        self.dclk_accum = 0;
        self.timer_accum = 0;
        self.timer_counter = 0;
        self.fma_stream_fifo.clear();
        self.transfer_for_fma = false;
        self.fma_dma_seen = false;
        self.fma_demux.clear();
        self.mp2.reset();
        self.audio_out.clear();
        self.audio_stopped = true;
        self.vsync_counter = 0;
        self.reset_fma_schedule();
        // NOTE: Real DVC hardware keeps the last decoded picture in DRAM.
        // Screen blanking and plane transitions are managed by MCD-212.
    }

    // Drops buffered compressed audio, the unplayed PCM and the decode schedule; the next decoded frame starts silent again.
    fn reset_audio_parser(&mut self) {
        self.fma_stream_fifo.clear();
        self.fma_demux.clear();
        self.mp2.reset();
        self.audio_out.clear();
        self.audio_stopped = true;
        self.reset_fma_schedule();
    }

    fn reset_fma_schedule(&mut self) {
        self.fma_started = false;
        self.fma_tick_accum = 0;
        self.audio_pts_valid = false;
        self.audio_real_samples_decoded = 0;
        self.fma_pending = 0;
        self.fma_last_header = 0;
    }

    pub fn display_period_for(vsync_hz: f64) -> u16 {
        if vsync_hz < 55.0 { 1800 } else { 1500 } // 45 kHz ticks per 25 Hz PAL or 30 Hz NTSC frame
    }

    fn refresh_display_period(&mut self) {
        self.set_fmv_word(FMV_DISPLAY_PERIOD, Self::display_period_for(self.vsync_hz));
    }

    pub fn set_vsync_hz(&mut self, hz: f64) {
        let changed = Self::display_period_for(hz) != Self::display_period_for(self.vsync_hz);
        self.vsync_hz = hz;
        if changed {
            self.refresh_display_period();
        }
    }

    fn sync_picture_period(&mut self, fps: f64) {
        if fps > 0.0 {
            self.set_fmv_word(FMV_PICTURE_PERIOD, (90_000.0 / fps).round() as u16);
        }
    }

    pub fn reset_regs(&mut self) {
        self.fma_regs.fill(0);
        self.fmv_regs.fill(0);

        // FMA defaults
        self.set_fma_word(0x02, 0x0200); // Ready / Idle status
        self.set_fma_word(0x04, 0x0007);
        self.set_fma_word(0x06, 0x0900);
        self.set_fma_word(0x0E, 0x0042);
        self.set_fma_word(0x24, 0x0004); // HF2 DSP flag ready
        self.fma_regs[FMA_ATT..FMA_ATT + 4].fill(0x80); // the cartridge powers up muted
        self.dsp_att = None;

        // FMV defaults
        self.set_fmv_word(FMV_TIMER, 55);
        self.set_fmv_word(0x5E, 0x2000); // FIFO Ready
        self.set_fmv_word(0x9E, 0xFE96); // Dec delay
        self.set_fmv_word(FMV_PICTURE_PERIOD, 3600); // 25 fps PAL in 90 kHz units (3600 >> 2 = 900 ticks at 22.5 kHz)
        self.refresh_display_period();
        self.set_fmv_word(0xAC, 1800);               // Frame rate ratio (word 0x56)

        // Offsets & sizes
        self.set_fmv_word(0x6C, 26);  // Y offset
        self.set_fmv_word(0x6E, 74);  // X offset
        self.set_fmv_word(0x02, 352); // Width
        self.set_fmv_word(0x04, 240); // Height
        self.set_fmv_word(0x52, 352); // Width
        self.set_fmv_word(0x54, 240); // Height
        self.set_fmv_word(0x06, 0x23); // PRPA (4:3 PAL)
        self.set_fmv_word(0x56, 0x23); // PRPA (Display, matches decoder PRPA at 0x06)

        self.sync_mirrors();
    }

    pub fn load_rom<P: AsRef<Path>>(&mut self, path: P) -> std::io::Result<()> {
        let data = std::fs::read(path)?;
        self.load_rom_bytes(&data);
        Ok(())
    }

    pub fn load_rom_bytes(&mut self, data: &[u8]) {
        let mut rom_buf: Box<[u8; 256 * 1024]> = vec![0xFFu8; 256 * 1024].into_boxed_slice().try_into().unwrap();
        let copy_len = data.len().min(256 * 1024);
        rom_buf[..copy_len].copy_from_slice(&data[..copy_len]);
        if copy_len == 128 * 1024 {
            rom_buf[128 * 1024..256 * 1024].copy_from_slice(&data[..128 * 1024]);
        }
        self.rom = Some(rom_buf);
        info!("DVC ROM caricata ({} byte)", copy_len);
    }

    pub fn is_fitted(&self) -> bool {
        self.rom.is_some()
    }

    #[inline]
    fn sync_mirrors(&mut self) {
        self.fma_cmd = self.get_fma_word(FMA_CMD);
        self.fma_isr = self.get_fma_word(FMA_ISR);
        self.fma_ier = self.get_fma_word(FMA_IER);
        self.fma_ivec = self.get_fma_word(FMA_IVEC);
        self.fmv_isr = self.get_fmv_word(FMV_ISR);
        self.fmv_ier = self.get_fmv_word(FMV_IER);
        self.fmv_ivec = self.get_fmv_word(FMV_IVEC);
        self.fmv_playback_active = self.video_playing;
        self.fmv_decoder_active = self.decoder_enabled;
    }

    // Helper register getters / setters
    #[inline]
    pub fn get_fma_word(&self, offset: usize) -> u16 {
        u16::from_be_bytes([self.fma_regs[offset], self.fma_regs[offset + 1]])
    }

    #[inline]
    pub fn set_fma_word(&mut self, offset: usize, val: u16) {
        let bytes = val.to_be_bytes();
        self.fma_regs[offset] = bytes[0];
        self.fma_regs[offset + 1] = bytes[1];
        self.sync_mirrors();
    }

    #[inline]
    pub fn or_fma_word(&mut self, offset: usize, val: u16) {
        let cur = self.get_fma_word(offset);
        self.set_fma_word(offset, cur | val);
    }

    #[inline]
    pub fn get_fmv_word(&self, offset: usize) -> u16 {
        u16::from_be_bytes([self.fmv_regs[offset], self.fmv_regs[offset + 1]])
    }

    #[inline]
    pub fn set_fmv_word(&mut self, offset: usize, val: u16) {
        let bytes = val.to_be_bytes();
        self.fmv_regs[offset] = bytes[0];
        self.fmv_regs[offset + 1] = bytes[1];
        self.sync_mirrors();
    }

    #[inline]
    pub fn or_fmv_word(&mut self, offset: usize, val: u16) {
        let cur = self.get_fmv_word(offset);
        self.set_fmv_word(offset, cur | val);
    }

    pub fn irq_pending(&self) -> bool {
        let fma_isr = self.get_fma_word(FMA_ISR);
        let fma_ier = self.get_fma_word(FMA_IER);
        let fma_pending = (fma_isr & fma_ier) != 0;

        let fmv_isr = self.get_fmv_word(FMV_ISR);
        let fmv_ier = self.get_fmv_word(FMV_IER);
        let fmv_pending = (fmv_isr & fmv_ier) != 0;

        fma_pending || fmv_pending
    }

    pub fn intack_vector(&mut self) -> u8 {
        let fma_isr = self.get_fma_word(FMA_ISR);
        let fma_ier = self.get_fma_word(FMA_IER);
        let fma_ivec = self.get_fma_word(FMA_IVEC);
        if (fma_isr & fma_ier) != 0 && !self.impeg {
            let vec = (fma_ivec & 0x00FF) as u8;
            if vec != 0 { vec } else { 0x1C }
        } else {
            let vec = ((self.get_fmv_word(FMV_IVEC) >> 3) & 0xFF) as u8;
            if vec == 0 && self.impeg && !std::mem::replace(&mut self.impeg_ivec_zero_logged, true) {
                eprintln!("IMPEG interrupt acknowledged with vector 0 (IVEC not written); using the spurious vector");
            }
            if vec != 0 { vec } else { 0x1C }
        }
    }

    /// IMPEG addresses that some register, RAM or ROM answers; the rest of the cartridge window is a hole.
    pub fn impeg_mapped(&self, addr: u32) -> bool {
        self.impeg && matches!(addr & 0x00FF_FFFF, 0xD00000..=0xDFFFFF | 0xE01000..=0xE01FFF | 0xE04000..=0xE043FF | 0xE04800..=0xE07FFF | 0xE40000..=0xEFFFFF)
    }

    pub fn tick(&mut self, cycles: u32) {
        self.total_cycles += cycles as u64;

        for which in 0..2 {
            let hz = self.cpu_hz;
            if let Some(clock) = self.audio_demux(which).run_clock(cycles, hz) {
                let d = self.audio_demux(which);
                d.backfill(clock);
                let n = d.pop_due(clock);
                self.decode_due(which, n);
            }
        }

        self.fma_tick_accum += (cycles as u64) * 75;
        while self.fma_tick_accum >= self.cpu_hz {
            self.fma_tick_accum -= self.cpu_hz;
            self.fma_tick();
        }

        // DCLK runs at 45 kHz
        self.dclk_accum += (cycles as u64) * DCLK_FREQ;
        while self.dclk_accum >= self.cpu_hz {
            self.dclk_accum -= self.cpu_hz;
            self.dclk = self.dclk.wrapping_add(1);
        }

        // FMV Timer runs at 5,625 Hz (period set by TCNT)
        self.timer_accum += (cycles as u64) * 5_625;
        while self.timer_accum >= self.cpu_hz {
            self.timer_accum -= self.cpu_hz;
            let compare = self.get_fmv_word(FMV_TIMER);
            if compare > 0 && self.timer_counter >= compare {
                self.timer_counter = 0;
                if (self.get_fma_word(FMA_IER) & FMA_IRQ_POLL) != 0 {
                    self.or_fma_word(FMA_ISR, FMA_IRQ_POLL);
                }
                if (self.get_fmv_word(FMV_IER) & FMV_IRQ_TIM) != 0 {
                    self.or_fmv_word(FMV_ISR, FMV_IRQ_TIM);
                }
            } else if compare > 0 {
                self.timer_counter = self.timer_counter.wrapping_add(1);
            }
        }
    }

    pub fn refresh_fmv_dynamic(&mut self) {
        let fifo_ready = self.dvc_stream_fifo.len() < 512 * 1024;
        self.set_fmv_word(0x5E, if fifo_ready { 0x2000 } else { 0 }); // SYS_STS bit 13
        self.set_fmv_word(0x98, ((self.dclk >> 6) & 0x7FFF) as u16);  // GEN_SYSCR (22.5kHz >> 5 = 45kHz >> 6)
        let queue_len: u16 = if self.video_decoder.is_some() {
            3
        } else {
            0
        };
        self.set_fmv_word(0xA4, queue_len);                            // Pictures in queue
        if self.video_decoder.is_some() {
            let pic_period_22k5 = ((self.get_fmv_word(FMV_PICTURE_PERIOD) >> 2) as u64).max(750);
            let base_22k5 = self.demux.first_video_pts.or(self.demux.last_video_dts).unwrap_or(0) >> 2;
            let cur_pic_22k5 = base_22k5.wrapping_add((self.frames_presented_count as u64) * pic_period_22k5);
            let head_22k5 = cur_pic_22k5.wrapping_add((queue_len as u64) * pic_period_22k5);
            self.set_fmv_word(0xA0, ((head_22k5 >> 5) & 0x7FFF) as u16);
            self.or_fmv_word(0x8C, 0x4000);
        }
        let stream = self.get_fmv_word(FMV_STREAM) & 0xF;
        self.set_fmv_word(FMV_STREAM, stream);
    }

    pub fn refresh_fma_dynamic(&mut self, offset: usize) {
        if offset == 0x24 {
            self.set_fma_word(0x24, 0x0004); // HF2 flag ready
        }
        if offset == 0x10 {
            self.set_fma_word(0x12, self.dclk as u16);
        }
        self.set_fma_word(0x10, (self.dclk >> 16) as u16);
        let stream = self.get_fma_word(FMA_STREAM) & 0xF;
        self.set_fma_word(0x0A, stream);
        if self.audio_enabled {
            self.fma_regs[0x18] |= 1;
        }
        let audio_src = if !self.fma_demux.audio.is_empty() {
            &self.fma_demux.audio
        } else {
            &self.demux.audio
        };
        if audio_src.len() >= 4 {
            let header = [
                audio_src[0],
                audio_src[1],
                audio_src[2],
                audio_src[3],
            ];
            self.fma_regs[0x14..0x18].copy_from_slice(&header);
        }
    }

    pub fn acknowledge_fmv_isr(&mut self) {
        self.set_fmv_word(FMV_ISR, 0);
    }

    // IMPEG audio block offset (from 0xE04200) to the VMPEG audio register it stands for; attenuation has none.
    fn impeg_audio_reg(off: usize) -> Option<usize> {
        match off & !1 {
            0x00 | 0x02 | 0x04 | 0x06 | 0x08 | 0x0A | 0x10 | 0x12 | 0x14 | 0x16 | 0x18 | 0x1A | 0x1C => Some(off & !1),
            _ => None,
        }
    }

    // IMPEG audio interrupt bits from the VMPEG layout: timer 0x100 to 0x800, end 0x08 to 0x100, error 0x20 to 0x400, trigger 0x01 to 0x8000.
    fn impeg_bits_from(v: u16) -> u16 {
        let mut o = v & 0x0016;
        for (from, to) in [(0x0100, 0x0800), (0x0008, 0x0100), (0x0020, 0x0400), (0x0001, 0x8000)] {
            if v & from != 0 {
                o |= to;
            }
        }
        o
    }

    fn impeg_bits_to(v: u16) -> u16 {
        let mut o = v & 0x0016;
        for (to, from) in [(0x0100, 0x0800), (0x0008, 0x0100), (0x0020, 0x0400), (0x0001, 0x8000)] {
            if v & from != 0 {
                o |= to;
            }
        }
        o
    }

    fn impeg_audio_read(&mut self, off: usize) -> u8 {
        let Some(r) = Self::impeg_audio_reg(off) else { return self.impeg_regs[0x100 + off] };
        self.refresh_fma_dynamic(r);
        let mut w = self.get_fma_word(r);
        if r == FMA_ISR {
            w = Self::impeg_bits_from(w);
        }
        // IER reads back exactly as written; the translation keeps only the bits the model knows.
        if r == FMA_IER {
            w = u16::from_be_bytes([self.impeg_regs[0x100 + FMA_IER], self.impeg_regs[0x101 + FMA_IER]]);
        }
        // The status is acknowledged by reading it, as on VMPEG.
        if r == FMA_ISR && off & 1 == 1 {
            self.acknowledge_fma_isr();
        }
        if off & 1 == 0 { (w >> 8) as u8 } else { w as u8 }
    }

    fn impeg_audio_write(&mut self, off: usize, val: u8) {
        self.impeg_regs[0x100 + off] = val;
        let Some(r) = Self::impeg_audio_reg(off) else { return };
        if off & 1 == 0 {
            return;
        }
        let w = u16::from_be_bytes([self.impeg_regs[0x100 + (off & !1)], val]);
        match r {
            FMA_IER => self.set_fma_word(r, Self::impeg_bits_to(w)),
            FMA_ISR => self.acknowledge_fma_isr(),
            FMA_CMD => {
                // 0x100 selects programmed I/O through 0x11E; leaving it feeds what came in.
                let pio = w & 0x0100 != 0;
                if self.impeg_pio && !pio {
                    self.process_stream();
                }
                if pio != self.impeg_pio {
                    self.impeg_hi_valid = false;
                }
                self.impeg_pio = pio;
                self.set_fma_word(r, w & !0x0100);
                self.handle_fma_write(r);
            }
            _ => {
                self.set_fma_word(r, w);
                self.handle_fma_write(r);
            }
        }
        self.count_reg_write();
    }

    // Programmed I/O audio data: each word goes to the audio stream.
    fn impeg_pio_write(&mut self, off: usize, val: u8) {
        self.impeg_regs[0x1E + off] = val;
        if !self.impeg_pio {
            return;
        }
        // A word is complete only after its high byte came first.
        if off == 0 {
            self.impeg_hi_valid = true;
        } else if std::mem::take(&mut self.impeg_hi_valid) {
            let hi = self.impeg_regs[0x1E];
            self.push_fma_stream_byte(hi);
            self.push_fma_stream_byte(val);
        }
    }

    pub fn acknowledge_fma_isr(&mut self) {
        self.set_fma_word(FMA_ISR, 0);
    }

    fn count_reg_write(&mut self) {
        if !self.ram2_enabled {
            self.reg_write_count = self.reg_write_count.saturating_add(1);
            if self.reg_write_count >= 64 {
                self.ram2_enabled = true;
                info!("DVC Picture DRAM abilitata (64 scritture registri completate)");
            }
        }
    }

    pub fn read_byte(&mut self, addr: u32) -> u8 {
        self.reg_read_count += 1;
        let a = addr & 0x00FF_FFFF;
        match a {
            0xD00000..=0xDFFFFF => self.read_ram1((a - 0xD00000) as usize),
            0xE01000..=0xE01FFF => 0xFF,
            0xE03000..=0xE030FF => {
                let offset = (a - 0xE03000) as usize;
                self.refresh_fma_dynamic(offset);
                let val = self.fma_regs[offset];
                if offset == FMA_ISR + 1 {
                    self.acknowledge_fma_isr();
                }
                val
            }
            0xE04200..=0xE0421F if self.impeg => self.impeg_audio_read((a - 0xE04200) as usize),
            0xE04100..=0xE043FF if self.impeg => self.impeg_regs[(a - 0xE04100) as usize],
            0xE04800..=0xE07FFF if self.impeg => self.impeg_fw[(a - 0xE04800) as usize],
            0xE04000..=0xE040FF => {
                let offset = (a - 0xE04000) as usize;
                self.refresh_fmv_dynamic();
                let val = self.fmv_regs[offset];
                if offset == FMV_ISR + 1 {
                    self.acknowledge_fmv_isr();
                }
                val
            }
            0xE40000..=0xE7FFFF => self.read_rom((a - 0xE40000) as usize),
            0xE80000..=0xEFFFFF => {
                if self.ram2_enabled {
                    self.read_ram2((a - 0xE80000) as usize)
                } else {
                    0xFF
                }
            }
            _ => 0xFF,
        }
    }

    pub fn write_byte(&mut self, addr: u32, val: u8) {
        let a = addr & 0x00FF_FFFF;
        match a {
            0xD00000..=0xDFFFFF => self.write_ram1((a - 0xD00000) as usize, val),
            0xE01000..=0xE01FFF => {
                self.vcd_pixel_clock_13_5 = (val & 1) != 0;
                self.count_reg_write();
            }
            0xE03000..=0xE030FF => {
                let offset = (a - 0xE03000) as usize;
                self.fma_regs[offset] = val;
                if (offset & 1) != 0 {
                    self.handle_fma_write(offset & !1);
                    self.count_reg_write();
                }
            }
            0xE04200..=0xE0421F if self.impeg => self.impeg_audio_write((a - 0xE04200) as usize, val),
            0xE0411E..=0xE0411F if self.impeg => self.impeg_pio_write((a - 0xE0411E) as usize, val),
            0xE04100..=0xE043FF if self.impeg => self.impeg_regs[(a - 0xE04100) as usize] = val,
            0xE04800..=0xE07FFF if self.impeg => self.impeg_fw[(a - 0xE04800) as usize] = val,
            0xE04000..=0xE040FF => {
                let offset = (a - 0xE04000) as usize;
                self.fmv_regs[offset] = val;
                if (offset & 1) != 0 {
                    self.handle_fmv_write(offset & !1);
                    self.count_reg_write();
                }
            }
            0xE80000..=0xEFFFFF => {
                if self.ram2_enabled {
                    self.write_ram2((a - 0xE80000) as usize, val);
                }
            }
            _ => {}
        }
    }

    pub fn read_word(&mut self, addr: u32) -> u16 {
        let hi = self.read_byte(addr) as u16;
        let lo = self.read_byte(addr + 1) as u16;
        (hi << 8) | lo
    }

    pub fn write_word(&mut self, addr: u32, val: u16) {
        self.write_byte(addr, (val >> 8) as u8);
        self.write_byte(addr + 1, val as u8);
    }

    pub fn read_reg(&mut self, word_offset: u32) -> u16 {
        let addr = 0x00E00000 + ((word_offset & 0x7FFF) << 1);
        self.read_word(addr)
    }

    pub fn write_reg(&mut self, word_offset: u32, data: u16) {
        let addr = 0x00E00000 + ((word_offset & 0x7FFF) << 1);
        self.write_word(addr, data);
    }

    fn mute_impeg_attenuation(&mut self) {
        self.impeg_regs[IMPEG_ATT..IMPEG_ATT + 4].fill(0x3F);
    }

    // Gains (LL, LR, RR, RL) of the cartridge's attenuator, bytes in register order LL, LR, RL, RR (inferred from the straight 0, mute, mute, 0 written at Play); None while straight through.
    pub fn audio_gains(&self) -> Option<[f32; 4]> {
        let g = if self.impeg {
            let r = &self.impeg_regs[IMPEG_ATT..IMPEG_ATT + 4];
            // IMPEG: 6-bit fields in 2 dB steps, 0x3F mute.
            r.iter().map(|&b| if b & 0x3F == 0x3F { 0.0 } else { 10f32.powf(-((b & 0x3F) as f32) / 10.0) }).collect::<Vec<f32>>()
        } else {
            let r = &self.fma_regs[FMA_ATT..FMA_ATT + 4];
            // VMPEG: 1 dB steps, bit 7 mute.
            r.iter().map(|&b| if b & 0x80 != 0 { 0.0 } else { 10f32.powf(-(b as f32) / 20.0) }).collect::<Vec<f32>>()
        };
        if g[0] == 1.0 && g[1] == 0.0 && g[2] == 0.0 && g[3] == 1.0 {
            return None;
        }
        Some([g[0], g[1], g[3], g[2]])
    }

    // DSP host write: index 1 with a target in 0x90..0x93 starts an attenuation upload, then four index 7 bytes follow.
    fn dsp_write(&mut self, index: u16, data: u16) {
        match (index, self.dsp_att) {
            (1, _) if (0x90..=0x93).contains(&(data & 0xFF)) => self.dsp_att = Some((0, [0; 4])),
            (7, Some((n, mut b))) => {
                b[n] = data as u8;
                if n == 3 {
                    self.fma_regs[FMA_ATT..FMA_ATT + 4].copy_from_slice(&b);
                    self.dsp_att = None;
                } else {
                    self.dsp_att = Some((n + 1, b));
                }
            }
            (2, _) => {}
            _ => self.dsp_att = None,
        }
    }

    pub fn handle_fma_write(&mut self, offset: usize) {
        let value = self.get_fma_word(offset);
        match offset {
            FMA_CMD => {
                if value & 0x0001 != 0 { // STOP
                    self.audio_armed = false;
                    self.audio_enabled = false;
                    self.fma_dma_seen = false;
                    self.reset_audio_parser();
                    self.set_fma_word(0x02, 0x0200);
                    self.set_fma_word(FMA_ISR, 0);
                }
                if value & 0x0002 != 0 { // PLAY ARM
                    self.audio_armed = true;
                    self.audio_enabled = true;
                    self.or_fma_word(0x02, 0x0010);
                }
                if value & 0x8000 != 0 { // DMA request Audio
                    self.dma_requested = true;
                    self.transfer_for_fma = true;
                    let status = self.get_fma_word(0x02);
                    self.set_fma_word(0x02, status & !0x0008);
                }
            }
            FMA_STREAM => {
                let selected = (value & 0x1F) as u8;
                self.fma_demux.selected_audio_stream = Some(selected);
                self.demux.selected_audio_stream = Some(selected);
            }
            FMA_ISR => {
                self.acknowledge_fma_isr();
            }
            0x24 if !self.impeg => self.dsp_write(self.get_fma_word(0x22), value),
            _ => {}
        }
    }

    pub fn handle_fmv_write(&mut self, offset: usize) {
        let value = self.get_fmv_word(offset);
        match offset {
            FMV_SYSCMD => {
                if value & 0x0008 != 0 { // PLAY
                    self.video_armed = true;
                    self.video_playing = true;
                    self.decoder_enabled = true;
                    self.frames_presented_count = 0;
                    self.underflow_count = 0;
                    self.video_idle_vsyncs = 0;
                    self.has_pending_frame = false;
                    self.pending_frame_idx = 0;
                    self.pending_frame_pts = 0;
                    self.video_pts_base = 0;
                    self.video_pts_valid = false;
                    self.display_frame_counter = 0;
                    self.decoder_frame_counter = 0;
                    self.display_timecode = 0;
                    self.decoder_timecode = 0;
                    self.set_fmv_word(0x58, 0);
                    self.set_fmv_word(0x5A, 0);
                    self.set_fmv_word(0x08, 0);
                    self.set_fmv_word(0x0A, 0);
                    self.set_fmv_word(0x0C, 0x0000);
                    self.set_fmv_word(0x5C, 0x0000);
                    if self.video_decoder.as_ref().map_or(true, |d| d.is_buffer_empty()) {
                        self.video_decoder = None;
                        self.min_video_pts_seen = 0;
                        self.has_min_video_pts = false;
                        self.demux.restart_intra_scan();
                    }
                }
                if value & 0x0020 != 0 || value & 0x0040 != 0 { // CONTINUE / STEP
                    self.video_armed = false;
                    self.video_playing = true;
                }
                if value & 0x0010 != 0 { // PAUSE
                    self.video_playing = false;
                    self.or_fmv_word(FMV_ISR, FMV_IRQ_PAI);
                }
                self.or_fmv_word(FMV_ISR, FMV_IRQ_DCL);
                if value & 0x0080 != 0 { // STOP
                    // NOTE: Real DVC hardware keeps the last decoded picture in DRAM.
                    // Retaining has_valid_frame prevents black flash during scene transitions.
                    self.reset_video_stream();
                }
                if value & 0x0100 != 0 { // RESET
                    self.reset_video_stream();
                    // The system reset also resets the stream parser and its system clock reference; audio play and arm stay as they are.
                    // Dedicated FMA audio streams (DMA/PIO) are independent of FMV video resets and must preserve the audio clock.
                    if !self.fma_dma_seen {
                        self.reset_audio_parser();
                        self.dclk = 0;
                        self.dclk_accum = 0;
                    }
                    self.set_fmv_word(FMV_ISR, 0);
                }
                if value & 0x1000 != 0 { // DEC_ON
                    self.decoder_enabled = true;
                }
                if value & 0x2000 != 0 { // DEC_OFF
                    // NOTE: Real DVC hardware keeps the last decoded picture in DRAM.
                    self.reset_video_stream();
                }
                if value & 0x8000 != 0 { // DMA request Video
                    self.dma_requested = true;
                    self.transfer_for_fma = false;
                }
            }
            FMV_VIDCMD => {
                if value & 0x0008 != 0 { // WIN: apply position, window, offset and border
                    self.latch_window();
                }
                if value & 0x0004 != 0 || value & 0x0008 != 0 {
                    self.or_fmv_word(FMV_ISR, FMV_IRQ_VCUP | FMV_IRQ_DCL);
                }
            }
            FMV_STREAM => {
                self.demux.selected_video_stream = Some((value & 0x0F) as u8);
            }
            FMV_ISR => {
                self.acknowledge_fmv_isr();
            }
            FMV_TIMER => {
                self.timer_counter = 0;
            }
            FMV_XFER => {
                self.push_stream_byte((value >> 8) as u8);
                self.push_stream_byte(value as u8);
            }
            _ => {}
        }
    }

    pub fn push_stream_byte(&mut self, byte: u8) {
        if self.dvc_stream_fifo.len() < 1024 * 1024 {
            self.dvc_stream_fifo.push(byte);
        }
    }

    pub fn push_fma_stream_byte(&mut self, byte: u8) {
        self.fma_dma_seen = true;
        if self.fma_stream_fifo.len() < 1024 * 1024 {
            self.fma_stream_fifo.push(byte);
        }
    }

    pub fn process_stream(&mut self) {
        if !self.dvc_stream_fifo.is_empty() {
            let bytes = std::mem::take(&mut self.dvc_stream_fifo);
            self.demux.feed(&bytes);
        }
        if !self.fma_stream_fifo.is_empty() {
            let bytes = std::mem::take(&mut self.fma_stream_fifo);
            self.fma_demux.feed(&bytes);
        }

        self.process_audio();

        // Process video stream (drain from both FMV demux and FMA demux)
        let mut video_data = std::mem::take(&mut self.demux.video);
        if !self.fma_demux.video.is_empty() {
            if video_data.is_empty() {
                video_data = std::mem::take(&mut self.fma_demux.video);
            } else {
                video_data.extend(self.fma_demux.video.drain(..));
            }
        }
        if !video_data.is_empty() {
            self.video_bytes_this_vsync += video_data.len();
            self.video_idle_vsyncs = 0;
            if self.frames_decoded_count == 0 {
                for pts in [self.demux.first_video_pts, self.demux.last_video_pts].into_iter().flatten() {
                    if !self.has_min_video_pts
                        || (Self::pts_diff_i64(pts, self.min_video_pts_seen) < 0
                            && Self::pts_diff_i64(pts, self.min_video_pts_seen) > -90_000)
                    {
                        self.min_video_pts_seen = pts;
                        self.has_min_video_pts = true;
                    }
                }
            }
            if self.video_decoder.is_none() {
                trace!(">>> [DVC] INITIALIZING VIDEO DECODER WITH FIRST PACKET (len={})", video_data.len());
                let fb = self.fallback_seq_params();
                self.video_decoder = Some(Video::new_with_fallback(video_data, fb.0, fb.1, fb.2, fb.3));
            } else {
                self.video_decoder.as_mut().unwrap().append(&video_data);
            }
            if let Some(ref mut dec) = self.video_decoder {
                if dec.has_header() {
                    let w = dec.width() as u16;
                    let h = dec.height() as u16;
                    let prpa = dec.prpa();
                    if w > 0 && h > 0 {
                        if dec.framerate() > 0.0 {
                            self.last_seq_width = dec.width();
                            self.last_seq_height = dec.height();
                            self.last_seq_fps = dec.framerate();
                            self.last_seq_par = dec.pixel_aspect_ratio();
                        }
                        self.set_fmv_word(0x02, w);
                        self.set_fmv_word(0x04, h);
                        self.set_fmv_word(0x06, prpa);
                    }
                }
            }
        }

        // Check for program end in video stream
        if self.demux.program_ends > 0 {
            trace!(">>> [DVC FMV] PROGRAM END (0xB9) IN VIDEO STREAM (fma_dma_seen={})", self.fma_dma_seen);
            self.or_fmv_word(FMV_ISR, FMV_IRQ_EII | FMV_IRQ_ESI);
            if !self.fma_dma_seen && (self.audio_enabled || self.audio_armed) {
                self.or_fma_word(FMA_ISR, FMA_IRQ_EOI);
            }
            self.demux.program_ends = 0;
        }

        // Check for program end in audio stream
        if self.fma_demux.program_ends > 0 {
            trace!(">>> [DVC FMA] PROGRAM END (0xB9) IN AUDIO STREAM");
            if self.audio_enabled || self.audio_armed {
                self.or_fma_word(FMA_ISR, FMA_IRQ_EOI);
                self.or_fma_word(0x02, FMA_IRQ_EOI);
            }
            self.fma_demux.program_ends = 0;
        }

        // Ensure DTS valid flag is set once video DTS/PTS is available (0xA0 is computed dynamically in refresh_fmv_dynamic)
        if self.demux.first_video_pts.is_some() || self.demux.last_video_dts.is_some() {
            self.or_fmv_word(0x8C, 0x4000);                         // word 0x46 bit 14
        }
    }

    pub fn advance_display_timecode(&mut self) {
        self.display_frame_counter += 1;
        let fps = if self.fps > 0.0 { self.fps.round() as u32 } else { 25 };
        let pictures = self.display_frame_counter % fps;
        let total_sec = self.display_frame_counter / fps;
        let seconds = total_sec % 60;
        let total_min = total_sec / 60;
        let minutes = total_min % 60;
        let hours = (total_min / 60) % 24;
        let sec_pic = (((seconds & 0x3F) << 6) | (pictures & 0x3F)) as u16;
        let hr_min = (((hours & 0x1F) << 6) | (minutes & 0x3F)) as u16;
        self.display_timecode = ((hr_min as u32) << 16) | (sec_pic as u32);

        // CL450 register 0x58 = Seconds/Pictures, 0x5A = Hours/Minutes
        // vmpega.rom driver routine 0xE5429E unpacks (MOVE.L (A3), D0):
        //   D0 high word (0x58) -> Seconds (bits 6..11) and Pictures (bits 0..5)
        //   D0 low word (0x5A)  -> Hours (bits 6..10) and Minutes (bits 0..5)
        // returning (Hours << 24) | (Minutes << 16) | (Seconds << 8) | Pictures.
        self.set_fmv_word(0x58, sec_pic); // word 0x2C
        self.set_fmv_word(0x5A, hr_min);  // word 0x2D
    }

    pub fn advance_decoder_timecode(&mut self) {
        self.decoder_frame_counter += 1;
        let fps = if self.fps > 0.0 { self.fps.round() as u32 } else { 25 };
        let pictures = self.decoder_frame_counter % fps;
        let total_sec = self.decoder_frame_counter / fps;
        let seconds = total_sec % 60;
        let total_min = total_sec / 60;
        let minutes = total_min % 60;
        let hours = (total_min / 60) % 24;
        let sec_pic = (((seconds & 0x3F) << 6) | (pictures & 0x3F)) as u16;
        let hr_min = (((hours & 0x1F) << 6) | (minutes & 0x3F)) as u16;
        self.decoder_timecode = ((hr_min as u32) << 16) | (sec_pic as u32);

        // CL450 register 0x08 = Seconds/Pictures, 0x0A = Hours/Minutes
        self.set_fmv_word(0x08, sec_pic); // word 0x04
        self.set_fmv_word(0x0A, hr_min);  // word 0x05
    }

    fn raise_fma_underflow(&mut self) {
        trace!(">>> [DVC FMA] AUDIO BUFFER UNDERFLOW (raising FMA_IRQ_UNF)");
        self.fma_pending |= FMA_IRQ_UNF;
    }

    // Decode events reach the ISR and status words on the next 1/75 s tick.
    fn fma_tick(&mut self) {
        let bits = std::mem::take(&mut self.fma_pending);
        if bits != 0 && (self.audio_enabled || self.audio_armed) {
            self.or_fma_word(FMA_ISR, bits);
            if (bits & FMA_IRQ_PLAY) != 0 {
                self.or_fma_word(0x02, FMA_IRQ_PLAY);
            }
            if (bits & FMA_IRQ_DEC) != 0 {
                self.or_fma_word(0x02, FMA_IRQ_DEC);
            }
            if (bits & FMA_IRQ_UNF) != 0 {
                let stat = self.get_fma_word(0x02);
                self.set_fma_word(0x02, (stat | FMA_IRQ_UNF) & !FMA_IRQ_PLAY);
            }
        }
    }

    fn audio_demux(&mut self, which: usize) -> &mut MpegSystemDemux {
        if which == 0 { &mut self.fma_demux } else { &mut self.demux }
    }

    // Schedules and decodes what the parsed audio packets and pack headers make due; a stream without PTS or SCR decodes on arrival.
    fn process_audio(&mut self) {
        for which in 0..2 {
            let events = std::mem::take(&mut self.audio_demux(which).events);
            for ev in events {
                let d = self.audio_demux(which);
                let clock = ev.clock.map(|c| d.merge_clock(c));
                if ev.packet {
                    if let Some(t) = ev.pts {
                        d.backfill(t);
                        d.save_due(t);
                    }
                    if d.due.is_empty() {
                        continue;
                    }
                    if let Some(c) = clock {
                        d.backfill(c);
                    }
                }
                if let Some(c) = clock {
                    let n = d.pop_due(c);
                    self.decode_due(which, n);
                }
            }
            let d = self.audio_demux(which);
            if !d.audio.is_empty() && (d.scr_base.is_none() || d.first_audio_pts.is_none()) {
                let mut audio = std::mem::take(&mut d.audio);
                if self.mp2.decode_available(&mut audio) != 0 {
                    self.audio_sample_rate = self.mp2.last_sample_rate;
                    self.fma_pending |= FMA_IRQ_DEC;
                    self.audio_out.extend(self.mp2.pcm.drain(..));
                }
                self.audio_demux(which).audio = audio;
            }
        }
    }

    // Decodes `n` due frames; one that finds no whole frame buffered raises underflow and consumes the rest.
    fn decode_due(&mut self, which: usize, n: usize) {
        if n == 0 {
            return;
        }
        let mut audio = std::mem::take(&mut self.audio_demux(which).audio);
        for _ in 0..n {
            let Some(f) = self.mp2.decode_one(&mut audio) else {
                if self.audio_enabled || self.audio_armed {
                    self.raise_fma_underflow();
                }
                break;
            };
            self.audio_demux(which).interval = Mp2Decoder::interval_units(f.samples as u32, f.rate);
            self.audio_sample_rate = self.mp2.last_sample_rate;
            let first_silent_frame = !self.fma_started;
            if first_silent_frame {
                self.fma_started = true;
                self.fma_pending |= FMA_IRQ_PLAY;
                // The first frame decoded after a parser reset plays as silence.
                for s in self.mp2.pcm.iter_mut() {
                    *s = (0.0, 0.0);
                }
            }
            // A frame decoded after an underflow means playback is active again.
            if self.get_fma_word(0x02) & FMA_IRQ_PLAY == 0 && (self.audio_enabled || self.audio_armed) {
                self.or_fma_word(0x02, FMA_IRQ_PLAY);
            }
            let header = u32::from_be_bytes(f.header) & !0x0300;
            if header != std::mem::replace(&mut self.fma_last_header, header) {
                self.fma_pending |= FMA_IRQ_DEC;
            }
            self.audio_out.extend(self.mp2.pcm.drain(..));
            if !self.audio_pts_valid {
                if let Some(fap) = self.audio_demux(which).first_audio_pts {
                    self.audio_pts_base = fap;
                    self.audio_pts_valid = true;
                    self.audio_real_samples_decoded = 0;
                }
            }
            if self.audio_pts_valid && !first_silent_frame {
                self.audio_real_samples_decoded += f.samples as u64;
            }
        }
        self.audio_demux(which).audio = audio;
    }

    fn pts_diff_i64(a: u64, b: u64) -> i64 {
        let diff = a.wrapping_sub(b) & 0x1_FFFF_FFFF;
        if diff >= 0x1_0000_0000 {
            diff as i64 - 0x2_0000_0000
        } else {
            diff as i64
        }
    }

    fn fallback_seq_params(&self) -> (usize, usize, f64, f64) {
        if self.last_seq_width > 0 && self.last_seq_height > 0 {
            (
                self.last_seq_width,
                self.last_seq_height,
                if self.last_seq_fps > 0.0 { self.last_seq_fps } else { 25.0 },
                if self.last_seq_par > 0.0 { self.last_seq_par } else { 1.0 },
            )
        } else {
            (0, 0, 0.0, 0.0)
        }
    }

    fn has_live_audio_clock(&self) -> bool {
        // Only sync video to an audio clock belonging to the muxed FMV stream (or a standalone
        // AV stream when FMA BGM DMA is not active), and never while FMA is in underflow.
        self.audio_pts_valid
            && self.audio_enabled
            && !self.audio_stopped
            && self.audio_real_samples_decoded > 0
            && (!self.fma_dma_seen || self.demux.first_audio_pts.is_some())
            && (self.fma_pending & FMA_IRQ_UNF) == 0
    }

    fn current_master_pts_90k(&self) -> Option<u64> {
        if self.has_live_audio_clock() {
            // Audio sample timeline: subtract queued stereo sample-frames in DVC + CDIC MPEG buffer.
            let buffered = self.audio_out.len().saturating_add(self.audio_buffered_hint);
            let heard_samples = self.audio_real_samples_decoded.saturating_sub(buffered as u64);
            let ticks = (heard_samples.saturating_mul(90_000)) / 44_100;
            return Some(self.audio_pts_base.wrapping_add(ticks) & 0x1_FFFF_FFFF);
        }
        match (self.demux.last_scr, self.demux.run) {
            (Some(scr), Some(run)) => {
                let run_90k = (run << 2) & 0x1_FFFF_FFFF;
                let lead = Self::pts_diff_i64(run_90k, scr);
                if (0..=5 * 90_000).contains(&lead) {
                    Some(run_90k)
                } else {
                    Some(scr)
                }
            }
            (Some(scr), None) => Some(scr),
            (None, Some(run)) => Some((run << 2) & 0x1_FFFF_FFFF),
            (None, None) => None,
        }
    }

    // How far the next picture is behind the clock of its own stream, in 90 kHz units, for films with separately fed sound; None when they cannot be compared.
    fn picture_lateness(&self, fps: f64) -> Option<i64> {
        let playing = self.fma_dma_seen && self.fma_started && self.audio_enabled && !self.audio_stopped;
        if !playing || !self.video_pts_valid || self.get_fmv_word(FMV_SYNC) & 0x0004 == 0 {
            return None;
        }
        let clock = self.demux.last_scr?;
        let ticks = (self.frames_presented_count as f64 * 90_000.0 / fps).round() as u64;
        let late = Self::pts_diff_i64(clock, self.video_pts_base.wrapping_add(ticks) & 0x1_FFFF_FFFF);
        // A larger gap means the time stamps jumped; once the data has ended the clock stands still and the last pictures only look early.
        (late.abs() < 5 * 90_000 && (late > 0 || self.video_idle_vsyncs < 3)).then_some(late)
    }

    fn update_sync_step(&mut self, fps: f64) {
        let late = self.picture_lateness(fps).unwrap_or(0) as f64 * fps / 90_000.0;
        let limit = if late.signum() == self.sync_step as f64 { 0.75 } else { 1.5 };
        self.sync_step = if late.abs() > limit { late.signum() as i32 } else { 0 };
    }

    fn is_pending_frame_due(&self) -> bool {
        if !self.has_pending_frame || !self.video_pts_valid {
            return true;
        }
        let fps = if self.fps > 0.0 { self.fps } else { 25.0 };
        if let Some(master_pts) = self.current_master_pts_90k() {
            let diff = Self::pts_diff_i64(self.pending_frame_pts, master_pts);
            let frame_ticks = (90_000.0 / fps).round() as i64;
            let lead_threshold = if self.has_live_audio_clock() {
                (frame_ticks * 3) / 4
            } else {
                // Without live audio, SCR trails PES video PTS by ~250-415ms (VBV mux lead);
                // only hold genuinely large pre-roll gaps (> 500ms) so FF/REW scan bursts never stall.
                45_000
            };
            if diff.abs() < 5 * 90_000 && diff > lead_threshold {
                return false;
            }
        }
        true
    }

    fn cache_sequence_params(&mut self) {
        if let Some(ref decoder) = self.video_decoder {
            if decoder.has_sequence_header && decoder.width() > 0 && decoder.height() > 0 {
                self.last_seq_width = decoder.width();
                self.last_seq_height = decoder.height();
                self.last_seq_fps = decoder.framerate();
                self.last_seq_par = decoder.pixel_aspect_ratio();
                if self.last_seq_fps > 0.0 {
                    self.fps = self.last_seq_fps;
                    self.sync_picture_period(self.fps);
                }
            }
        }
    }

    fn present_decoded_frame(&mut self, frame_idx: usize) -> bool {
        let (decoded_w, decoded_h, decoded_prpa, gop_seen, seq_seen, gop_tc, disp_pic_info, dec_pic_info) = {
            let Some(ref mut decoder) = self.video_decoder else {
                return false;
            };
            self.frame_accum = (self.frame_accum - 1.0).max(0.0).min(1.0);
            self.frames_decoded_count += 1;
            self.frames_presented_count += 1;
            let gop_seen = decoder.take_gop_seen();
            let seq_seen = decoder.take_sequence_seen();
            let gop_tc = decoder.take_gop_timecode();
            if self.frames_decoded_count % 30 == 1 {
                trace!(">>> [DVC] DECODED MPEG FRAME #{} (idx={})", self.frames_decoded_count, frame_idx);
            }
            let decoded_w = decoder.width();
            let decoded_h = decoder.height();
            let decoded_prpa = decoder.prpa();
            let target_w = (decoded_w as usize).min(FB_MAX_W).max(1);
            let target_h = (decoded_h as usize).min(FB_MAX_H).max(1);
            let disp_frame = decoder.frame(frame_idx);
            let disp_pic_info: u16 = ((disp_frame.temporal_reference & 0x03FF) << 2)
                | ((disp_frame.picture_type as u16) & 0x0003);
            let dec_raw: u16 = ((decoder.temporal_reference & 0x03FF) << 2)
                | ((decoder.picture_type as u16) & 0x0003);
            let dec_pic_info: u16 = if dec_raw != 0 { dec_raw } else { disp_pic_info };
            disp_frame.write_rgb_scaled(&mut *self.framebuffer, target_w, target_h);
            self.video_width = target_w;
            self.video_height = target_h;
            self.has_valid_frame = true;
            (decoded_w, decoded_h, decoded_prpa, gop_seen, seq_seen, gop_tc, disp_pic_info, dec_pic_info)
        };

        self.underflow_count = 0;
        // Update frame geometry & timing registers
        self.set_fmv_word(0x02, decoded_w as u16);
        self.set_fmv_word(0x04, decoded_h as u16);
        self.set_fmv_word(0x52, decoded_w as u16);
        self.set_fmv_word(0x54, decoded_h as u16);
        self.set_fmv_word(0x06, decoded_prpa); // PRPA (Decoder)
        self.set_fmv_word(0x56, decoded_prpa); // PRPA (Display)

        // Synchronize with embedded MPEG-1 GOP timecode if present, otherwise advance by 1 frame
        if let Some(tc) = gop_tc {
            let fps = if self.fps > 0.0 { self.fps.round() as u32 } else { 25 };
            let pictures = tc & 0x3F;
            let seconds = (tc >> 6) & 0x3F;
            let minutes = (tc >> 16) & 0x3F;
            let hours = (tc >> 22) & 0x1F;
            let frame_count = ((hours * 3600 + minutes * 60 + seconds) * fps) + pictures;
            self.display_frame_counter = frame_count;
            self.decoder_frame_counter = frame_count;
            self.display_timecode = tc;
            self.decoder_timecode = tc;
            let sec_pic = (tc & 0xFFFF) as u16;
            let hr_min = (tc >> 16) as u16;
            self.set_fmv_word(0x58, sec_pic);
            self.set_fmv_word(0x5A, hr_min);
            self.set_fmv_word(0x08, sec_pic);
            self.set_fmv_word(0x0A, hr_min);
        } else {
            self.advance_display_timecode();
            self.advance_decoder_timecode();
        }

        // CL450 Display/Decoder Picture Info: bits 11:2 = temporal_reference, bits 1:0 = picture_coding_type (1=I,2=P,3=B)
        self.set_fmv_word(0x5C, disp_pic_info);
        self.set_fmv_word(0x0C, dec_pic_info);

        // Set FMV ISR bits
        self.or_fmv_word(FMV_ISR, FMV_IRQ_PIC);
        if gop_seen || self.frames_presented_count == 1 {
            self.or_fmv_word(FMV_ISR, FMV_IRQ_GOP);
        }
        if seq_seen || self.frames_presented_count == 1 {
            self.or_fmv_word(FMV_ISR, FMV_IRQ_SEQ);
        }
        true
    }

    fn try_decode_synced_frame(&mut self) -> Option<usize> {
        let fb = self.fallback_seq_params();
        let should_flush = !self.video_playing
            && !self.video_armed
            && self.decoder_enabled
            && self.video_idle_vsyncs >= 3;
        if !self.has_pending_frame {
            let decoded_idx = {
                let decoder = self.video_decoder.as_mut()?;
                decoder.set_fallback_sequence(fb.0, fb.1, fb.2, fb.3);
                decoder.decode_with_flush(should_flush)?
            };
            self.cache_sequence_params();
            let fps = if self.fps > 0.0 { self.fps } else { 25.0 };
            if !self.video_pts_valid {
                if let Some(base) = if self.demux.first_intra_pts.is_some() {
                    self.demux.first_intra_pts
                } else if self.has_min_video_pts {
                    Some(self.min_video_pts_seen)
                } else {
                    self.demux.first_video_pts
                } {
                    self.video_pts_base = base;
                    self.video_pts_valid = true;
                }
            }
            let frame_pts = if self.video_pts_valid {
                let ticks = ((self.frames_presented_count as f64) * 90_000.0 / fps).round() as u64;
                self.video_pts_base.wrapping_add(ticks) & 0x1_FFFF_FFFF
            } else {
                0
            };
            self.has_pending_frame = true;
            self.pending_frame_idx = decoded_idx;
            self.pending_frame_pts = frame_pts;
        }

        let fps = if self.fps > 0.0 { self.fps } else { 25.0 };
        if !should_flush && !self.is_pending_frame_due() {
            self.frame_accum = 1.0;
            return None;
        }
        if !should_flush && self.video_pts_valid && self.has_live_audio_clock() {
            if let Some(master_pts) = self.current_master_pts_90k() {
                let diff = Self::pts_diff_i64(self.pending_frame_pts, master_pts);
                let frame_ticks = (90_000.0 / fps).round() as i64;
                if diff.abs() < 5 * 90_000 && diff < -(frame_ticks * 3) / 2 {
                    self.frame_accum = (self.frame_accum + 1.0).min(2.0);
                }
            }
        }

        self.has_pending_frame = false;
        Some(self.pending_frame_idx)
    }

    pub fn on_vsync(&mut self) {
        self.process_stream();

        // Always raise VSYNC in ISR on every vertical blank interval (matches hardware VMPEG ASIC)
        self.or_fmv_word(FMV_ISR, FMV_IRQ_VSYNC);

        self.vsync_counter += 1;

        if let Some(ref d) = self.video_decoder {
            if d.framerate() > 0.0 {
                self.fps = d.framerate();
                self.sync_picture_period(self.fps);
            }
        }

        // Fractional frame presentation
        if self.video_bytes_this_vsync == 0 && self.dvc_stream_fifo.is_empty() {
            self.video_idle_vsyncs = self.video_idle_vsyncs.saturating_add(1);
        } else {
            self.video_idle_vsyncs = 0;
        }
        self.video_bytes_this_vsync = 0;

        let fps = if self.fps > 0.0 { self.fps } else { 25.0 };
        let vsync_hz = if self.vsync_hz > 0.0 { self.vsync_hz } else { 50.0 };
        if self.video_playing {
            self.update_sync_step(fps);
            let period = 1.0 - self.sync_step as f64 / 8.0;
            self.frame_accum += fps / vsync_hz / period;
        } else if self.decoder_enabled
            && !self.video_armed
            && self.video_idle_vsyncs >= 3
            && self.frames_decoded_count == 0
            && self.video_decoder.is_some()
        {
            self.frame_accum = 1.0;
        } else {
            self.frame_accum = 0.0;
        }

        if self.has_pending_frame && !self.is_pending_frame_due() {
            self.frame_accum = 1.0;
        }
        if self.frame_accum >= 1.0 && (!self.has_pending_frame || self.is_pending_frame_due()) {
            let mut got_frame = false;
            if let Some(frame_idx) = self.try_decode_synced_frame() {
                got_frame = self.present_decoded_frame(frame_idx);
            } else if self.video_decoder.is_some() {
                self.frame_accum = self.frame_accum.min(1.5);
            }

            if got_frame {
            } else if !self.has_pending_frame && self.frames_decoded_count > 0 && (self.video_playing || self.video_armed) {
                let sequence_ended = self
                    .video_decoder
                    .as_mut()
                    .map_or(false, |d| d.take_sequence_end());
                let buffer_drained = self.dvc_stream_fifo.is_empty()
                    && self.demux.video.is_empty()
                    && self.fma_stream_fifo.is_empty()
                    && self.fma_demux.video.is_empty()
                    && self.video_decoder.as_ref().map_or(true, |d| d.is_buffer_empty());

                self.underflow_count = self.underflow_count.saturating_add(1);

                if sequence_ended {
                    trace!(">>> [DVC] END OF SEQUENCE (seq_end) after {} frames", self.frames_decoded_count);
                    let mut irqs = FMV_IRQ_EOD | FMV_IRQ_ESI;
                    if buffer_drained {
                        irqs |= FMV_IRQ_NDAT;
                    }
                    self.or_fmv_word(FMV_ISR, irqs);
                    if !self.fma_dma_seen && (self.audio_enabled || self.audio_armed) {
                        self.or_fma_word(FMA_ISR, FMA_IRQ_EOI);
                    }
                    self.set_fmv_word(0x0C, 0x0000);
                    self.set_fmv_word(0x5C, 0x0000); // Return display status to idle
                    self.video_playing = false;
                    self.video_armed = false;
                    // NOTE: Real DVC hardware keeps the last decoded picture in DRAM.
                    // Retaining has_valid_frame prevents black flash during scene transitions.
                } else if buffer_drained {
                    // Real CL450 MPEG-1 decoder asserts FMV_IRQ_NDAT (Need Data) on underflow during active play,
                    // repeating the last frame in DRAM without stopping or destroying the decoder.
                    self.or_fmv_word(FMV_ISR, FMV_IRQ_NDAT);
                }
            }
        }
    }

    pub fn read_ram1(&self, offset: usize) -> u8 {
        self.ram1[offset & 0xFFFFF]
    }

    pub fn write_ram1(&mut self, offset: usize, val: u8) {
        self.ram1[offset & 0xFFFFF] = val;
    }

    pub fn read_ram2(&self, offset: usize) -> u8 {
        if self.ram2_enabled {
            self.ram2[offset & 0x7FFFF]
        } else {
            0x00
        }
    }

    pub fn write_ram2(&mut self, offset: usize, val: u8) {
        if self.ram2_enabled {
            self.ram2[offset & 0x7FFFF] = val;
        }
    }

    pub fn read_rom(&mut self, offset: usize) -> u8 {
        self.rom_read_count += 1;
        if let Some(ref rom) = self.rom {
            rom[offset % rom.len()]
        } else {
            0xFF
        }
    }

    fn latch_window(&mut self) {
        for i in 0..6 {
            self.window[i] = self.get_fmv_word(FMV_SCRPOS_Y + i * 2);
        }
        // Border components are studio-range levels (16 = black); mapped like the MCD212 output.
        let studio = crate::mcd212::studio_levels();
        let level = |off: usize| crate::mcd212::level_out((self.get_fmv_word(off) & 0xFF) as i32, studio);
        self.border_color = 0xFF00_0000 | (level(FMV_BORDER_R) << 16) | (level(FMV_BORDER_R + 2) << 8) | level(FMV_BORDER_R + 4);
    }

    /// One field line of DVC output at 768 high-resolution pixels; `present` marks pixels inside the display window.
    pub fn get_scanline(&self, active_line: usize, out: &mut [u32; 768], present: &mut [bool; 768]) {
        present.fill(false);
        if !self.has_valid_frame {
            out.fill(crate::mcd212::fixed_color_out(0xFF00_0000));
            return;
        }
        out.fill(crate::mcd212::fixed_color_out(0xFF00_0000));
        let raw_pos_y = self.window[0] as i16 as isize;
        let raw_pos_x = self.window[1] as i16 as isize;
        let [_, _, raw_win_h, raw_win_w, off_y, off_x] = self.window.map(usize::from);
        let (pic_w, pic_h) = (self.video_width, self.video_height);
        // The window is clipped to the decoded picture (mv_window adapts its size the same way).
        let off_x = off_x.min(pic_w);
        let off_y = off_y.min(pic_h);
        let win_w = raw_win_w.min(pic_w.saturating_sub(off_x));
        let win_h = raw_win_h.min(pic_h.saturating_sub(off_y));

        // When WIN_W/WIN_H are unconstrained (0x7FFF sentinel) or when an origin position would
        // push the video completely off-screen (such as Brain Dead 13's (384, 240) centering formula on -1 dimensions),
        // fallback to standard centered full-screen placement. Otherwise allow negative signed offsets
        // (e.g. mv_pos y=-8) and clip visible rows/columns cleanly.
        let pos_x = if raw_win_w >= 0x7FFF || raw_pos_x >= 384 || raw_pos_x + (win_w as isize) <= 0 {
            (384isize - pic_w as isize).max(0) / 2
        } else {
            raw_pos_x
        };
        let total_active = if self.vsync_hz < 55.0 { 280 } else { 240 };
        let pos_y = if raw_win_h >= 0x7FFF || raw_pos_y >= total_active as isize || raw_pos_y + (win_h as isize) <= 0 {
            (total_active as isize - pic_h as isize).max(0) / 2
        } else {
            raw_pos_y
        };

        let active_y = active_line as isize;
        if active_y < pos_y || active_y >= pos_y + (win_h as isize) {
            return;
        }
        let row = (off_y + (active_y - pos_y) as usize) * pic_w + off_x;
        // One picture pixel per normal-resolution pixel, so two high-resolution pixels each; no scaling.
        for col in 0..win_w {
            let dst_x = pos_x + col as isize;
            if dst_x < 0 {
                continue;
            }
            let x = (dst_x as usize) * 2;
            if x + 1 >= 768 {
                break;
            }
            let pixel = self.framebuffer[row + col];
            out[x] = pixel;
            out[x + 1] = pixel;
            present[x] = true;
            present[x + 1] = true;
        }
    }
}

// Savestate: the DVC ROM is re-loaded by path, never stored.
opencdi::impl_state!(Dvc {
    ram1, ram2, ram2_enabled, reg_write_count, reg_read_count, rom_read_count,
    fma_regs, fmv_regs,
    fma_cmd, fma_isr, fma_ier, fma_ivec, fmv_isr, fmv_ier, fmv_ivec, fmv_playback_active, fmv_decoder_active,
    total_cycles, dclk, dclk_accum, timer_accum, timer_counter,
    video_playing, video_armed, decoder_enabled, audio_armed, audio_enabled, vcd_pixel_clock_13_5, sync_step,
    display_timecode, decoder_timecode, display_frame_counter, decoder_frame_counter, fps, frame_accum, vsync_hz,
    last_seq_width, last_seq_height, last_seq_fps, last_seq_par,
    video_bytes_this_vsync, video_idle_vsyncs, has_pending_frame, pending_frame_idx, pending_frame_pts,
    video_pts_base, video_pts_valid, min_video_pts_seen, has_min_video_pts,
    audio_pts_base, audio_pts_valid, audio_real_samples_decoded, audio_buffered_hint,
    dvc_stream_fifo, fma_stream_fifo, transfer_for_fma, fma_dma_seen, dma_requested, framebuffer, window, border_color,
    demux, fma_demux, mp2, audio_sample_rate, audio_out,
    video_decoder, video_width, video_height, frames_decoded_count, frames_presented_count, vsync_counter,
    underflow_count, fma_started, fma_tick_accum, fma_pending, fma_last_header, has_valid_frame,
    impeg_regs, impeg_pio, impeg_hi_valid,
} skip {
    rom, impeg, impeg_fw, impeg_ivec_zero_logged, cpu_hz, audio_stopped, dsp_att,
});

opencdi::impl_state!(MpegSystemDemux {
    pending, video, audio, last_scr, first_video_pts, last_video_pts, last_video_dts, first_intra_pts, intra_scan, intra_scan_pts, intra_scan_done, first_audio_pts, last_audio_pts,
    selected_audio_stream, selected_video_stream, program_ends, scr_base, mux_rate, pack_bytes, run, run_frac, due, last_due, interval,
} skip { events });

// The oxideav filterbank is private to that crate; its V buffer holds only the last frame's subband samples, so replaying that frame on load rebuilds it.
impl opencdi::savestate::State for Mp2Decoder {
    fn save(&self, w: &mut Vec<u8>) {
        let Self { state: _, pcm, last_sample_rate, errors, resync_bytes, synchronized, conceal_discontinuity_frame, concealed_frames, last_frame } = self;
        pcm.save(w);
        (*last_sample_rate, *errors, *resync_bytes).save(w);
        (*synchronized, *conceal_discontinuity_frame, *concealed_frames).save(w);
        last_frame.save(w);
    }

    fn load(&mut self, r: &mut opencdi::savestate::Reader) -> Result<(), opencdi::savestate::StateError> {
        let Self { state, pcm, last_sample_rate, errors, resync_bytes, synchronized, conceal_discontinuity_frame, concealed_frames, last_frame } = self;
        pcm.load(r)?;
        last_sample_rate.load(r)?;
        errors.load(r)?;
        resync_bytes.load(r)?;
        synchronized.load(r)?;
        conceal_discontinuity_frame.load(r)?;
        concealed_frames.load(r)?;
        last_frame.load(r)?;
        state.reset();
        if !last_frame.is_empty() {
            let _ = oxideav_mp2::frame::decode_frame_with(last_frame, state);
        }
        Ok(())
    }
}

#[cfg(test)]
mod window_tests {
    use super::*;

    #[test]
    fn window_places_and_clips_the_picture() {
        let mut d = Dvc::new();
        d.video_width = 8;
        d.video_height = 4;
        for (i, px) in d.framebuffer[..32].iter_mut().enumerate() {
            *px = 0xFF00_0000 | i as u32;
        }
        d.has_valid_frame = true;
        // Screen y 10, x 5; window 3 lines by 6 pixels; picture offset y 1, x 4 (width clips to 4).
        for (i, v) in [10u16, 5, 3, 6, 1, 4].iter().enumerate() {
            d.set_fmv_word(FMV_SCRPOS_Y + i * 2, *v);
        }
        d.set_fmv_word(FMV_VIDCMD, 0x0008);
        d.handle_fmv_write(FMV_VIDCMD);
        let mut out = [0u32; 768];
        let mut present = [false; 768];
        d.get_scanline(9, &mut out, &mut present);
        assert!(!present.iter().any(|&p| p));
        d.get_scanline(10, &mut out, &mut present);
        assert_eq!(&out[10..18], &[0xFF00_000C, 0xFF00_000C, 0xFF00_000D, 0xFF00_000D, 0xFF00_000E, 0xFF00_000E, 0xFF00_000F, 0xFF00_000F]);
        assert!(present[10..18].iter().all(|&p| p) && !present[9] && !present[18]);
        d.get_scanline(12, &mut out, &mut present);
        assert_eq!(out[10], 0xFF00_001C);
        d.get_scanline(13, &mut out, &mut present);
        assert!(!present.iter().any(|&p| p));
    }
}

#[cfg(test)]
mod timing_tests {
    use super::*;

    // Silent Layer II frame at 44.1 kHz, 192 kbit/s, stereo, no padding (626 bytes).
    pub(super) fn silent_frame() -> Vec<u8> {
        let mut f = vec![0u8; 626];
        f[..4].copy_from_slice(&[0xFF, 0xFD, 0xA0, 0x00]);
        f
    }

    // MPEG-1 pack header: SCR in 90 kHz ticks, mux rate in 50 byte/s units.
    pub(super) fn pack(scr: u64, mux: u32) -> Vec<u8> {
        vec![
            0, 0, 1, 0xBA,
            0x21 | (((scr >> 30) & 7) as u8) << 1,
            (scr >> 22) as u8,
            0x01 | (((scr >> 15) & 0x7F) as u8) << 1,
            (scr >> 7) as u8,
            0x01 | ((scr & 0x7F) as u8) << 1,
            0x80 | ((mux >> 15) & 0x7F) as u8,
            (mux >> 7) as u8,
            0x01 | ((mux & 0x7F) as u8) << 1,
        ]
    }

    // MPEG-1 audio packet with a PTS (90 kHz ticks).
    pub(super) fn audio_packet(pts: Option<u64>, payload: &[u8]) -> Vec<u8> {
        let mut body = Vec::new();
        match pts {
            Some(t) => body.extend_from_slice(&[
                0x21 | (((t >> 30) & 7) as u8) << 1,
                (t >> 22) as u8,
                0x01 | (((t >> 15) & 0x7F) as u8) << 1,
                (t >> 7) as u8,
                0x01 | ((t & 0x7F) as u8) << 1,
            ]),
            None => body.push(0x0F),
        }
        body.extend_from_slice(payload);
        let mut p = vec![0, 0, 1, 0xC0];
        p.extend_from_slice(&(body.len() as u16).to_be_bytes());
        p.extend_from_slice(&body);
        p
    }

    #[test]
    fn decode_one_equals_the_loop() {
        let mut stream = VecDeque::new();
        for _ in 0..3 {
            stream.extend(silent_frame());
        }
        let mut a = Mp2Decoder::default();
        let mut b = Mp2Decoder::default();
        let mut sa = stream.clone();
        let mut sb = stream;
        assert_eq!(a.decode_available(&mut sa), 3);
        let mut n = 0;
        while let Some(f) = b.decode_one(&mut sb) {
            assert_eq!((f.samples, f.rate), (1152, 44_100));
            n += 1;
        }
        assert_eq!(n, 3);
        assert_eq!(a.pcm, b.pcm);
        assert!(sa.is_empty() && sb.is_empty());
    }

    #[test]
    fn frame_interval_in_decode_units() {
        let mut s = VecDeque::new();
        s.extend(silent_frame());
        assert_eq!(Mp2Decoder::peek_interval(&s), Some((1152, 44_100)));
        assert_eq!(Mp2Decoder::interval_units(1152, 44_100), 588);
        assert_eq!(Mp2Decoder::interval_units(384, 44_100), 196);
    }

    #[test]
    fn clock_follows_scr_and_bytes_whatever_the_chunking() {
        let mut data = pack(90_000, 3528);
        data.extend(audio_packet(Some(90_000 + 9_000), &silent_frame()));
        let mut whole = MpegSystemDemux::default();
        whole.feed(&data);
        let mut bytewise = MpegSystemDemux::default();
        for b in &data {
            bytewise.feed(&[*b]);
        }
        assert_eq!(whole.scr_base, Some(22_500));
        assert_eq!(whole.mux_rate, 3528);
        assert_eq!(whole.pack_bytes, 4 + (6 + 5 + 626) as u64);
        assert_eq!((whole.scr_base, whole.mux_rate, whole.pack_bytes), (bytewise.scr_base, bytewise.mux_rate, bytewise.pack_bytes));
        assert_eq!(whole.clock(), bytewise.clock());
        assert_eq!(whole.clock(), Some(22_500 + 642 * 450 / 3528));
    }

    #[test]
    fn free_running_clock_advances_with_the_cpu_and_never_steps_back() {
        let mut d = MpegSystemDemux::default();
        assert_eq!(d.run_clock(1000, 15_000_000), None);
        d.feed(&pack(0, 3528));
        assert_eq!(d.merge_clock(d.clock().unwrap()), 0);
        assert_eq!(d.run_clock(15_000_000 / 75 * 2, 15_000_000), Some(600));
        assert_eq!(d.merge_clock(300), 600);
        assert_eq!(d.merge_clock(900), 900);
        assert_eq!(d.run_clock(15_000_000 / 75, 15_000_000), Some(1200));
    }

    // Layer II frame with one non-silent subband (sample code 0 of a three-level quantiser).
    pub(super) fn loud_frame() -> Vec<u8> {
        let mut f = silent_frame();
        f[4] = 0x10;
        f[26] = 0x80;
        f
    }

    fn dvc() -> Dvc {
        let mut d = Dvc::new();
        d.audio_enabled = true;
        d.audio_armed = true;
        d
    }

    fn feed(d: &mut Dvc, bytes: &[u8]) {
        d.fma_stream_fifo.extend_from_slice(bytes);
        d.process_stream();
    }

    fn stream(scr: u64, pts: Option<u64>, frames: usize) -> Vec<u8> {
        let mut payload = Vec::new();
        for _ in 0..frames {
            payload.extend(loud_frame());
        }
        let mut v = pack(scr, 3528);
        v.extend(audio_packet(pts, &payload));
        v
    }

    fn tick(d: &mut Dvc) {
        d.tick((d.cpu_hz / 75) as u32);
    }

    #[test]
    fn frame_waits_for_the_clock_and_chunking_does_not_matter() {
        let mut whole = dvc();
        feed(&mut whole, &stream(90_000, Some(99_000), 1));
        assert!(whole.audio_out.is_empty() && whole.fma_demux.due.len() == 1);
        feed(&mut whole, &pack(99_800, 3528));
        assert_eq!(whole.audio_out.len(), 1152);
        let mut bytewise = dvc();
        for b in stream(90_000, Some(99_000), 1).iter().chain(pack(99_800, 3528).iter()) {
            feed(&mut bytewise, &[*b]);
        }
        assert_eq!(whole.audio_out, bytewise.audio_out);
    }

    #[test]
    fn first_frame_after_a_stop_is_silent_then_not() {
        let mut d = dvc();
        feed(&mut d, &stream(90_000, Some(99_000), 3));
        feed(&mut d, &pack(99_800, 3528));
        assert!(d.audio_out.iter().all(|&s| s == (0.0, 0.0)) && d.audio_out.len() == 1152);
        feed(&mut d, &audio_packet(Some(99_000 + 2 * 2_352), &loud_frame()));
        feed(&mut d, &pack(105_000, 3528));
        assert!(d.audio_out.len() > 1152 && d.audio_out.iter().skip(1152).any(|&s| s != (0.0, 0.0)));
        d.set_fma_word(FMA_CMD, 1);
        d.handle_fma_write(FMA_CMD);
        assert!(!d.fma_started && d.fma_demux.due.is_empty() && d.fma_demux.interval == 0 && d.audio_stopped);
        d.audio_out.clear();
        feed(&mut d, &stream(90_000, Some(99_000), 1));
        feed(&mut d, &pack(99_800, 3528));
        assert!(d.audio_out.iter().all(|&s| s == (0.0, 0.0)) && d.audio_out.len() == 1152);
    }

    #[test]
    fn first_pes_after_a_reset_only_stores_its_pts() {
        let mut d = dvc();
        feed(&mut d, &stream(90_000, Some(99_000), 1));
        assert_eq!(d.fma_demux.due.len(), 1);
        assert_eq!(d.fma_demux.last_due, Some(99_000 >> 2));
    }

    #[test]
    fn decode_events_reach_the_isr_at_the_next_tick() {
        let mut d = dvc();
        feed(&mut d, &stream(90_000, Some(99_000), 1));
        feed(&mut d, &pack(99_800, 3528));
        assert_eq!(d.get_fma_word(FMA_ISR) & 0x14, 0);
        tick(&mut d);
        assert_eq!(d.get_fma_word(FMA_ISR) & 0x14, 0x14);
    }

    #[test]
    fn play_arm_command_does_not_set_interrupt_in_isr() {
        let mut d = Dvc::new();
        d.set_fma_word(FMA_CMD, 0x0002);
        d.handle_fma_write(FMA_CMD);
        assert_eq!(d.get_fma_word(FMA_ISR) & FMA_IRQ_PLAY, 0, "PLAY ARM must not immediately trigger PLAY interrupt in ISR");
        assert_ne!(d.get_fma_word(0x02) & FMA_IRQ_PLAY, 0, "PLAY ARM sets playback status bit in register 2");
    }

    #[test]
    fn a_due_frame_without_data_raises_underflow_and_makes_no_sound() {
        let mut d = dvc();
        feed(&mut d, &stream(90_000, Some(99_000), 1));
        feed(&mut d, &pack(99_800, 3528));
        tick(&mut d);
        d.acknowledge_fma_isr();
        d.audio_out.clear();
        feed(&mut d, &audio_packet(Some(99_000 + 2_352), &[]));
        feed(&mut d, &pack(120_000, 3528));
        feed(&mut d, &pack(140_000, 3528));
        let before = d.audio_out.len();
        tick(&mut d);
        assert_eq!(before, 0);
        assert_eq!(d.get_fma_word(FMA_ISR) & 0x08, 0x08);
        assert!(d.fma_demux.due.is_empty());
    }

    #[test]
    fn ticks_without_a_pack_header_keep_raising_underflow() {
        let mut d = dvc();
        feed(&mut d, &stream(90_000, Some(99_000), 1));
        feed(&mut d, &pack(99_800, 3528));
        let mut hits = 0;
        for _ in 0..40 {
            tick(&mut d);
            if d.get_fma_word(FMA_ISR) & 0x08 != 0 {
                hits += 1;
                d.acknowledge_fma_isr();
            }
        }
        assert!(hits >= 5, "underflow repeats while the clock runs: {hits}");
    }

    #[test]
    fn underflow_clears_playback_active_bit_in_status_register() {
        let mut d = dvc();
        feed(&mut d, &stream(90_000, Some(99_000), 1));
        feed(&mut d, &pack(99_800, 3528));
        tick(&mut d);
        assert_ne!(d.get_fma_word(0x02) & FMA_IRQ_PLAY, 0, "Playback active bit must be set when decoding");

        feed(&mut d, &pack(120_000, 3528));
        feed(&mut d, &pack(140_000, 3528));
        tick(&mut d);
        let stat = d.get_fma_word(0x02);
        assert_eq!(stat & FMA_IRQ_PLAY, 0, "Playback active bit 4 must be cleared on underflow");
        assert_ne!(stat & FMA_IRQ_UNF, 0, "Underflow bit 3 must be set on underflow");
    }

    #[test]
    fn playback_active_bit_returns_when_decoding_resumes_after_underflow() {
        let mut d = dvc();
        feed(&mut d, &stream(90_000, Some(99_000), 1));
        feed(&mut d, &pack(99_800, 3528));
        tick(&mut d);
        feed(&mut d, &pack(120_000, 3528));
        feed(&mut d, &pack(140_000, 3528));
        tick(&mut d);
        assert_eq!(d.get_fma_word(0x02) & FMA_IRQ_PLAY, 0);

        feed(&mut d, &stream(140_500, Some(141_000), 1));
        feed(&mut d, &pack(142_000, 3528));
        tick(&mut d);
        assert_ne!(d.get_fma_word(0x02) & FMA_IRQ_PLAY, 0, "a frame decoded after an underflow sets the playback active bit again");
    }

    #[test]
    fn addly_does_not_move_the_schedule() {
        let mut d = dvc();
        feed(&mut d, &stream(90_000, Some(99_000), 1));
        let (due, last) = (d.fma_demux.due.clone(), d.fma_demux.last_due);
        d.set_fma_word(0x18, 5);
        d.handle_fma_write(0x18);
        assert_eq!((d.fma_demux.due.clone(), d.fma_demux.last_due), (due, last));
    }

    #[test]
    fn a_stream_without_pts_decodes_on_arrival() {
        let mut d = dvc();
        feed(&mut d, &stream(90_000, None, 2));
        assert_eq!(d.audio_out.len(), 2 * 1152);
    }

    #[test]
    fn a_state_saved_mid_schedule_decodes_the_same_frames() {
        let mut a = dvc();
        feed(&mut a, &stream(90_000, Some(99_000), 2));
        let mut w = Vec::new();
        opencdi::savestate::State::save(&a, &mut w);
        let mut b = dvc();
        let mut r = opencdi::savestate::Reader::new(&w);
        opencdi::savestate::State::load(&mut b, &mut r).unwrap();
        for d in [&mut a, &mut b] {
            feed(d, &pack(99_800, 3528));
            tick(d);
        }
        assert_eq!(a.audio_out, b.audio_out);
        assert_eq!(a.get_fma_word(FMA_ISR), b.get_fma_word(FMA_ISR));
        assert_eq!(a.fma_demux.due, b.fma_demux.due);
    }

    #[test]
    fn schedule_survives_the_timestamp_wrap() {
        let mut d = dvc();
        let wrap = 1u64 << 33;
        feed(&mut d, &stream(wrap - 9_000, Some(wrap - 1_000), 1));
        assert!(d.audio_out.is_empty());
        feed(&mut d, &pack(wrap - 300, 3528));
        assert_eq!(d.audio_out.len(), 1152);
        feed(&mut d, &pack(500, 3528));
        feed(&mut d, &audio_packet(Some(5_000), &loud_frame()));
        feed(&mut d, &pack(6_000, 3528));
        assert_eq!(d.audio_out.len(), 2 * 1152);
    }

    #[test]
    fn system_reset_clears_buffered_audio_and_the_clock_but_keeps_audio_playing() {
        let mut d = Dvc::new();
        d.audio_enabled = true;
        d.fma_started = true;
        d.fma_stream_fifo.extend_from_slice(&silent_frame());
        d.audio_out.push_back((0.5, 0.5));
        d.dclk = 1234;
        d.set_fmv_word(FMV_SYSCMD, 0x0100);
        d.handle_fmv_write(FMV_SYSCMD);
        assert!(d.fma_stream_fifo.is_empty() && d.audio_out.is_empty());
        assert!(!d.fma_started && d.audio_enabled && d.dclk == 0);
    }

    #[test]
    fn system_reset_preserves_dedicated_fma_audio_stream() {
        let mut d = Dvc::new();
        d.audio_enabled = true;
        d.fma_started = true;
        for &b in &silent_frame() {
            d.push_fma_stream_byte(b);
        }
        d.audio_out.push_back((0.5, 0.5));
        d.dclk = 1234;
        d.set_fmv_word(FMV_SYSCMD, 0x0100);
        d.handle_fmv_write(FMV_SYSCMD);
        assert!(d.fma_dma_seen);
        assert!(!d.fma_stream_fifo.is_empty());
        assert_eq!(d.audio_out.len(), 1);
        assert!(d.fma_started && !d.audio_stopped && d.audio_enabled);
        assert_eq!(d.dclk, 1234);
    }

    #[test]
    fn video_end_does_not_latch_fma_eoi_when_audio_is_stopped() {
        // Video-only ISO program end (0xB9) while FMA is stopped/unarmed must notify FMV only.
        let mut d = Dvc::new();
        assert!(!d.audio_enabled && !d.audio_armed);
        d.demux.program_ends = 1;
        d.process_stream();
        assert_ne!(d.get_fmv_word(FMV_ISR) & (FMV_IRQ_EII | FMV_IRQ_ESI), 0);
        assert_eq!(d.get_fma_word(FMA_ISR) & FMA_IRQ_EOI, 0);

        // Video sequence_end (0xB7) while FMA is stopped must also leave FMA_ISR clean so a later
        // SetStt enabling FMA_IER before starting audio does not fire a spurious FMA interrupt.
        d.acknowledge_fmv_isr();
        let mut es = vec![0, 0, 1, 0xB3, 0x01, 0x00, 0x10, 0x13, 0xFF, 0xFF, 0xE0, 0x00];
        es.extend(std::iter::repeat(0).take(32));
        es.extend([0, 0, 1, 0x00, 0x00, 0x08, 0xFF, 0xF8, 0x90, 0x00]);
        es.extend([0, 0, 1, 0x01, 0x08, 0x00, 0x00, 0x00]);
        es.extend([0, 0, 1, 0xB7]);
        d.video_decoder = Some(Video::new(es));
        d.video_playing = true;
        d.video_armed = true;
        d.decoder_enabled = true;
        d.frames_decoded_count = 1;
        for _ in 0..4 {
            d.on_vsync();
        }
        assert_ne!(d.get_fmv_word(FMV_ISR) & (FMV_IRQ_EOD | FMV_IRQ_ESI), 0);
        assert_eq!(d.get_fma_word(FMA_ISR) & FMA_IRQ_EOI, 0);
        d.set_fma_word(FMA_IER, FMA_IRQ_EOI);
        assert!(!d.irq_pending());

        // When FMA is armed/playing interleaved audio (!fma_dma_seen), program end still signals EOI.
        let mut d_av = dvc();
        d_av.demux.program_ends = 1;
        d_av.process_stream();
        assert_ne!(d_av.get_fma_word(FMA_ISR) & FMA_IRQ_EOI, 0);
    }

    // A picture header with its type (1 intra, 2 predicted, 3 bidirectional) and two bytes of slice data.
    fn picture(kind: u8) -> [u8; 8] {
        [0, 0, 1, 0, 0, kind << 3, 0x55, 0x55]
    }

    #[test]
    fn a_film_entered_mid_group_takes_its_time_from_the_first_intra_picture() {
        let (b, i, p) = (picture(3), picture(1), picture(2));
        let cases: [(&str, Vec<(Option<u64>, Vec<u8>)>, Option<u64>); 4] = [
            ("intra first", vec![(Some(1_000), i.to_vec()), (Some(4_600), b.to_vec())], Some(1_000)),
            ("after skipped pictures", vec![(Some(1_000), b.to_vec()), (Some(11_800), [&i[..], &p].concat()), (Some(4_600), b.to_vec())], Some(11_800)),
            ("header split over packets", vec![(Some(1_000), b.to_vec()), (Some(11_800), i[..4].to_vec()), (Some(4_600), [&i[4..], &b].concat())], Some(11_800)),
            ("intra without its own time", vec![(Some(1_000), [&b[..], &i].concat()), (Some(11_800), i.to_vec())], None),
        ];
        for (name, packets, want) in cases {
            let mut d = MpegSystemDemux::default();
            d.clear();
            for (pts, payload) in &packets {
                d.feed(&video_packet(*pts, payload));
            }
            assert_eq!(d.first_intra_pts, want, "{name}");
            d.clear();
            assert_eq!(d.first_intra_pts, None);
        }
    }

    fn video_packet(pts: Option<u64>, payload: &[u8]) -> Vec<u8> {
        let mut body = Vec::new();
        match pts {
            Some(t) => body.extend_from_slice(&[
                0x21 | (((t >> 30) & 7) as u8) << 1,
                (t >> 22) as u8,
                0x01 | (((t >> 15) & 0x7F) as u8) << 1,
                (t >> 7) as u8,
                0x01 | ((t & 0x7F) as u8) << 1,
            ]),
            None => body.push(0x0F),
        }
        body.extend_from_slice(payload);
        let mut p = vec![0, 0, 1, 0xE0];
        p.extend_from_slice(&(body.len() as u16).to_be_bytes());
        p.extend_from_slice(&body);
        p
    }

    #[test]
    fn play_preserves_preroll_video_pts_base_for_buffered_stream() {
        let mut seq = vec![0, 0, 1, 0xB3, 0x01, 0x00, 0x10, 0x13, 0xFF, 0xFF, 0xE0, 0x00];
        seq.extend(std::iter::repeat(0).take(32));
        let pic = |t: u8| {
            vec![
                0, 0, 1, 0x00, 0x00, t << 3, 0xFF, 0xF8, 0x90, 0x00,
                0, 0, 1, 0x01, 0x08, 0x00, 0x00, 0x00,
            ]
        };
        let mut first_es = seq;
        first_es.extend([0, 0, 1, 0xB8, 0x00, 0x08, 0x00, 0x00]);
        first_es.extend(pic(1));

        let mut d = Dvc::new();
        d.dvc_stream_fifo.extend_from_slice(&pack(60_000, 3528));
        d.dvc_stream_fifo.extend_from_slice(&video_packet(Some(69_596), &first_es));
        d.dvc_stream_fifo.extend_from_slice(&video_packet(Some(116_396), &pic(2)));
        d.process_stream();
        assert_eq!(d.min_video_pts_seen, 69_596);

        // PLAY arrives while pre-rolled stream is already buffered: min_video_pts_seen must survive.
        d.set_fmv_word(FMV_SYSCMD, 0x0008);
        d.handle_fmv_write(FMV_SYSCMD);
        assert!(d.has_min_video_pts && d.min_video_pts_seen == 69_596);

        let mut tail = pic(2);
        tail.extend([0, 0, 1, 0xB8, 0x00, 0x08, 0x00, 0x00]);
        d.dvc_stream_fifo.extend_from_slice(&video_packet(Some(123_596), &tail));
        d.process_stream();
        d.frame_accum = 1.0;
        d.on_vsync();

        assert!(d.video_pts_valid);
        assert_eq!(d.video_pts_base, 69_596);
        assert_eq!(d.frames_presented_count, 1);
    }

    #[test]
    fn scr_master_clock_advances_free_running_during_vbv_drain() {
        let mut d = Dvc::new();
        d.dvc_stream_fifo.extend_from_slice(&pack(513_600, 3528));
        d.process_stream();
        d.video_pts_valid = true;
        d.has_pending_frame = true;
        d.pending_frame_pts = 573_596; // +59_996 ticks (~667 ms) VBV lead after last video pack

        assert!(!d.is_pending_frame_due(), "frame >500ms ahead of SCR must hold initially");
        let step = (d.cpu_hz / 100) as u32;
        for _ in 0..70 {
            d.tick(step);
        }
        assert!(
            d.is_pending_frame_due(),
            "free-running SCR STC must advance across silent audio-only tail sectors so buffered VBV frames drain"
        );
    }

    #[test]
    fn display_period_follows_player_standard_and_survives_reset() {
        let mut d = Dvc::new();
        assert_eq!(d.get_fmv_word(FMV_DISPLAY_PERIOD), 1800);
        d.set_vsync_hz(60.0543);
        assert_eq!(d.get_fmv_word(FMV_DISPLAY_PERIOD), 1500);
        d.reset();
        assert_eq!(d.get_fmv_word(FMV_DISPLAY_PERIOD), 1500);
        d.set_vsync_hz(50.0801);
        assert_eq!(d.get_fmv_word(FMV_DISPLAY_PERIOD), 1800);
    }

    #[test]
    fn picture_period_follows_stream_rate() {
        let mut d = Dvc::new();
        assert_eq!(d.get_fmv_word(FMV_PICTURE_PERIOD), 3600);
        d.sync_picture_period(29.97);
        assert_eq!(d.get_fmv_word(FMV_PICTURE_PERIOD), 3003);
        d.sync_picture_period(23.976);
        assert_eq!(d.get_fmv_word(FMV_PICTURE_PERIOD), 3754);
        d.sync_picture_period(12.5);
        assert_eq!(d.get_fmv_word(FMV_PICTURE_PERIOD), 7200);
        d.sync_picture_period(0.0);
        assert_eq!(d.get_fmv_word(FMV_PICTURE_PERIOD), 7200);
    }

    #[test]
    fn display_prpa_matches_decoder_prpa_not_frame_rate_ratio() {
        // CL450 byte offset 0x56 (word 0x2B) is Display PRPA (matching Decoder PRPA at 0x06),
        // while Frame Rate Ratio (1800 = 0x0708) lives at word 0x56 (byte offset 0xAC).
        // Leaving 0x0708 in byte 0x56 makes vmpega.rom see a permanent picture-rate mismatch
        // (0x08 != 0x03) and emit spurious 0x0200 video-start bits on stream end (BrainDead 13).
        let mut d = Dvc::new();
        assert_eq!(d.get_fmv_word(0x06), 0x0023);
        assert_eq!(d.get_fmv_word(0x56), 0x0023);
        assert_eq!(d.get_fmv_word(0xAC), 1800);

        let mut es = vec![0, 0, 1, 0xB3, 0x01, 0x00, 0x10, 0x83, 0xFF, 0xFF, 0xE0, 0x00];
        es.extend(std::iter::repeat(0).take(32));
        es.extend([0, 0, 1, 0x00, 0x00, 0x08, 0xFF, 0xF8, 0x90, 0x00]);
        es.extend([0, 0, 1, 0x01, 0x08, 0x00, 0x00, 0x00]);
        d.video_decoder = Some(Video::new(es));
        d.cache_sequence_params();
        d.decoder_enabled = true;
        d.video_playing = false;
        for _ in 0..3 {
            d.on_vsync();
        }

        assert_eq!(d.frames_presented_count, 1);
        assert_eq!(d.get_fmv_word(0x06), 0x0083);
        assert_eq!(d.get_fmv_word(0x56), 0x0083);
        assert_eq!(d.get_fmv_word(0xAC), 1800);
    }
}

#[cfg(test)]
mod attenuation_tests {
    use super::*;

    fn dsp(d: &mut Dvc, index: u16, data: u16) {
        d.write_word(0xE03022, index);
        d.write_word(0xE03024, data);
    }

    #[test]
    fn vmpeg_attenuation_powers_up_muted_and_follows_the_dsp_upload() {
        let mut d = Dvc::new();
        assert_eq!(d.audio_gains(), Some([0.0; 4]));
        // Program words on other indexes are not attenuation.
        for (i, v) in [(5, 0x0A), (6, 0xF0), (7, 0x80)] {
            dsp(&mut d, i, v);
        }
        assert_eq!(d.audio_gains(), Some([0.0; 4]));
        dsp(&mut d, 0, 0xF2);
        dsp(&mut d, 1, 0x93);
        for b in [0x00, 0x80, 0x80, 0x00] {
            dsp(&mut d, 7, b);
        }
        assert_eq!(d.audio_gains(), None);
        dsp(&mut d, 1, 0x93);
        for b in [10, 0x80, 0x80, 0x00] {
            dsp(&mut d, 7, b);
        }
        let g = d.audio_gains().unwrap();
        assert!((g[0] - 0.316_227_77).abs() < 1e-4 && g[1] == 0.0 && g[2] == 1.0 && g[3] == 0.0);
    }
}

#[cfg(test)]
mod impeg_tests {
    use super::*;

    #[test]
    fn impeg_audio_bits_and_pio() {
        assert_eq!(Dvc::impeg_bits_from(0x0100 | 0x0008 | 0x0020 | 0x0001 | 0x0004), 0x0800 | 0x0100 | 0x0400 | 0x8000 | 0x0004);
        assert_eq!(Dvc::impeg_bits_to(0x3D14), 0x0100 | 0x0020 | 0x0008 | 0x0010 | 0x0004);
        let mut d = Dvc::new();
        d.impeg = true;
        d.write_word(0xE0421C, 0x3D14);
        assert_eq!(d.read_word(0xE0421C), 0x3D14);
        assert_eq!(d.get_fma_word(FMA_IER), Dvc::impeg_bits_to(0x3D14));
        // Data-port words go to the stream only in PIO mode and only as complete words.
        let before = d.fma_stream_fifo.len();
        d.write_word(0xE0411E, 0x1234);
        assert_eq!(d.fma_stream_fifo.len(), before);
        d.write_word(0xE04200, 0x0100);
        d.write_byte(0xE0411F, 0x56);
        assert_eq!(d.fma_stream_fifo.len(), before);
        d.write_word(0xE0411E, 0xABCD);
        assert_eq!(d.fma_stream_fifo.len(), before + 2);
        let mut buf = Vec::new();
        opencdi::savestate::State::save(&d, &mut buf);
        let mut e = Dvc::new();
        opencdi::savestate::State::load(&mut e, &mut opencdi::savestate::Reader::new(&buf)).unwrap();
        assert_eq!((e.impeg_pio, e.impeg_regs[0x11C], e.impeg_regs[0x11D]), (true, 0x3D, 0x14));
        d.reset();
        assert!(!d.impeg_pio && d.impeg_regs[..IMPEG_ATT].iter().all(|&b| b == 0) && d.impeg_regs[IMPEG_ATT..IMPEG_ATT + 4] == [0x3F; 4]);
    }

    #[test]
    fn impeg_attenuation_powers_up_muted_and_follows_its_registers() {
        let mut d = Dvc::new();
        d.impeg = true;
        d.reset();
        assert_eq!(d.audio_gains(), Some([0.0; 4]));
        d.write_word(0xE0420C, 0x003F);
        d.write_word(0xE0420E, 0x3F00);
        assert_eq!(d.audio_gains(), None);
        d.write_word(0xE0420C, 0x0A3F);
        let g = d.audio_gains().unwrap();
        assert!((g[0] - 0.1).abs() < 1e-4 && g[1] == 0.0 && g[2] == 1.0 && g[3] == 0.0);
    }
}

#[cfg(test)]
mod trick_and_sync_tests {
    use super::*;

    #[test]
    fn live_audio_clock_tracks_decoded_samples_minus_buffered_hint() {
        let mut d = Dvc::new();
        assert!(!d.has_live_audio_clock());
        assert_eq!(d.current_master_pts_90k(), None);
        d.audio_pts_valid = true;
        d.audio_enabled = true;
        d.audio_stopped = false;
        d.audio_pts_base = 90_000;
        d.audio_real_samples_decoded = 44_100; // +1s -> 180_000 in 90kHz
        assert!(d.has_live_audio_clock());
        assert_eq!(d.current_master_pts_90k(), Some(180_000));
        // Subtract queued CDIC audio sample-frames (4_410 frames = 100ms = 9_000 ticks).
        d.audio_buffered_hint = 4_410;
        assert_eq!(d.current_master_pts_90k(), Some(171_000));
    }

    #[test]
    fn paused_idle_flush_waits_for_three_idle_vsyncs_before_flushing_single_frame() {
        let mut d = Dvc::new();
        d.decoder_enabled = true;
        d.video_playing = false;
        let mut es = vec![0, 0, 1, 0xB3, 0x01, 0x00, 0x10, 0x13, 0xFF, 0xFF, 0xE0, 0x00];
        es.extend(std::iter::repeat(0).take(32));
        es.extend([0, 0, 1, 0x00, 0x00, 0x08, 0xFF, 0xF8, 0x90, 0x00]);
        es.extend([0, 0, 1, 0x01, 0x08, 0x00, 0x00, 0x00]);
        d.video_decoder = Some(Video::new(es));
        d.cache_sequence_params();

        // First two idle vsyncs must not flush a potentially incomplete buffered frame.
        d.on_vsync();
        d.on_vsync();
        assert_eq!(d.frames_decoded_count, 0);
        assert_eq!(d.frames_presented_count, 0);

        // Third idle vsync flushes and displays the buffered still/seek frame even while paused.
        d.on_vsync();
        assert_eq!(d.frames_decoded_count, 1);
        assert_eq!(d.frames_presented_count, 1);
    }

    #[test]
    fn pending_frame_hold_does_not_fire_eod_or_ndat() {
        let mut d = Dvc::new();
        d.video_playing = true;
        d.video_armed = true;
        d.decoder_enabled = true;
        d.frames_decoded_count = 1;
        d.video_pts_valid = true;
        d.video_pts_base = 90_000;
        d.frames_presented_count = 10; // frame PTS = 90_000 + 36_000 = 126_000
        d.demux.last_scr = Some(45_000); // lead > 45_000 so is_pending_frame_due() is false
        d.has_pending_frame = true;
        d.pending_frame_idx = 0;
        d.pending_frame_pts = 126_000;
        let mut v = Video::new(Vec::new());
        v.sequence_end_seen = true; // simulate 0xB7 waiting behind the held frame
        d.video_decoder = Some(v);
        d.frame_accum = 1.0;

        d.on_vsync();

        assert!(d.video_playing, "holding a pending frame must not terminate playback");
        assert!(d.video_armed);
        assert_eq!(d.underflow_count, 0);
        assert_eq!(d.get_fmv_word(FMV_ISR) & (FMV_IRQ_EOD | FMV_IRQ_ESI | FMV_IRQ_NDAT), 0);
    }

    #[test]
    fn pictures_away_from_the_stream_clock_are_brought_back() {
        let mut d = Dvc::new();
        (d.fma_dma_seen, d.fma_started, d.audio_enabled, d.audio_stopped) = (true, true, true, false);
        (d.video_pts_valid, d.video_pts_base) = (true, 900_000);
        d.set_fmv_word(FMV_SYNC, 0x882E);
        let check = |d: &mut Dvc, late: i64| {
            d.demux.last_scr = Some((900_000 + late) as u64);
            d.update_sync_step(25.0);
            d.sync_step
        };
        for (late, step) in [(5_000, 0), (60_000, 1), (4_000, 1), (2_600, 0), (-5_000, 0), (-6_000, -1), (-2_800, -1), (-2_600, 0), (-6_000, -1), (6_000, 1), (500_000, 0)] {
            assert_eq!(check(&mut d, late), step, "{late}");
        }
        d.video_idle_vsyncs = 3;
        assert_eq!((check(&mut d, -6_000), check(&mut d, 6_000)), (0, 1));
        d.set_fmv_word(FMV_SYNC, 0x8801);
        assert_eq!(check(&mut d, 60_000), 0);
    }

    #[test]
    fn get_scanline_clips_negative_signed_pos_and_preserves_bd13_fallback() {
        let mut d = Dvc::new();
        d.vsync_hz = 50.0;
        d.has_valid_frame = true;
        d.video_width = 320;
        d.video_height = 200;
        for row in 0..200 {
            d.framebuffer[row * 320..(row + 1) * 320].fill(0xFF00_0000 | (row as u32 + 1));
        }

        // Case 1: signed negative mv_pos (x=32, y=-8 as 0xFFF8), as used by Tetsuo Gaiden.
        d.window = [0xFFF8, 32, 200, 320, 0, 0];
        let mut out = [0u32; 768];
        let mut present = [false; 768];
        d.get_scanline(0, &mut out, &mut present);
        assert!(present[64]);
        assert_eq!(out[64], 0xFF00_0009, "active_line 0 at pos_y=-8 must sample row 8");
        d.get_scanline(191, &mut out, &mut present);
        assert!(present[64]);
        assert_eq!(out[64], 0xFF00_00C8, "active_line 191 at pos_y=-8 must sample row 199");
        d.get_scanline(192, &mut out, &mut present);
        assert!(!present[64], "active_line 192 is past bottom of clipped -8..192 window");

        // Case 2: Brain Dead 13 off-screen positive sentinel (384, 280) still falls back to centered placement.
        d.window = [280, 384, 200, 320, 0, 0];
        d.get_scanline(40, &mut out, &mut present); // centered y = (280-200)/2 = 40, x = (384-320)/2 = 32
        assert!(present[64] && out[64] == 0xFF00_0001);
    }

    #[test]
    fn fmv_picture_info_register_0x5c_exposes_temporal_reference_and_type() {
        let mut es = vec![0, 0, 1, 0xB3, 0x01, 0x00, 0x10, 0x13, 0xFF, 0xFF, 0xE0, 0x00];
        es.extend(std::iter::repeat(0).take(32));
        es.extend([0, 0, 1, 0xB8, 0x00, 0x08, 0x00, 0x00]); // GOP
        let add_pic = |buf: &mut Vec<u8>, tref: u16, ptype: u8| {
            let b0 = ((tref >> 2) & 0xFF) as u8;
            let b1 = (((tref & 0x03) as u8) << 6) | ((ptype & 0x07) << 3);
            buf.extend([0, 0, 1, 0x00, b0, b1, 0xFF, 0xF8, 0x90, 0x00]);
            buf.extend([0, 0, 1, 0x01, 0x08, 0x00, 0x00, 0x00]);
        };
        add_pic(&mut es, 2, 1); // I (tref=2)
        add_pic(&mut es, 5, 2); // P (tref=5)
        add_pic(&mut es, 3, 3); // B (tref=3)
        add_pic(&mut es, 4, 3); // B (tref=4)
        add_pic(&mut es, 8, 2); // P (tref=8)
        es.extend([0, 0, 1, 0xB7]);

        let mut d = Dvc::new();
        d.video_playing = true;
        d.decoder_enabled = true;
        let mut v = Video::new(es);
        let mut observed = Vec::new();
        while let Some(idx) = v.decode() {
            d.video_decoder = Some(v);
            assert!(d.present_decoded_frame(idx));
            observed.push(d.get_fmv_word(0x5C));
            v = d.video_decoder.take().unwrap();
        }
        assert_eq!(
            observed,
            vec![(2 << 2) | 1, (3 << 2) | 3, (4 << 2) | 3, (5 << 2) | 2, (8 << 2) | 2]
        );

        d.reset();
        assert_eq!(d.get_fmv_word(0x5C), 0);
        assert_eq!(d.get_fmv_word(0x0C), 0);
    }

    #[test]
    fn sequence_end_with_drained_fifo_raises_both_eod_and_ndat() {
        // CDI_VCD.APP requires both MV_TRIG_EOI (FMV_IRQ_EII) and MV_TRIG_UNF (FMV_IRQ_NDAT)
        // when a clip ends with Sequence End (0xB7) + Program End (0xB9) and drains the FIFO.
        let mut es = vec![0, 0, 1, 0xB3, 0x01, 0x00, 0x10, 0x13, 0xFF, 0xFF, 0xE0, 0x00];
        es.extend(std::iter::repeat(0).take(32));
        es.extend([0, 0, 1, 0x00, 0x00, 0x08, 0xFF, 0xF8, 0x90, 0x00]);
        es.extend([0, 0, 1, 0x01, 0x08, 0x00, 0x00, 0x00]);
        es.extend([0, 0, 1, 0xB7]);

        // Wrap elementary stream in an ISO 11172 System Pack + video PES packet + Program End (0xB9).
        let pes_len = (1 + es.len()) as u16;
        let mut ps = vec![
            0x00, 0x00, 0x01, 0xBA, 0x21, 0x00, 0x01, 0x00, 0x01, 0x80, 0x00, 0x01,
            0x00, 0x00, 0x01, 0xE0, (pes_len >> 8) as u8, pes_len as u8,
            0x0F, // no STD buffer / PTS / DTS
        ];
        ps.extend_from_slice(&es);
        ps.extend([0x00, 0x00, 0x01, 0xB9]);

        let mut d = Dvc::new();
        d.vsync_hz = 50.0;
        d.decoder_enabled = true;
        d.video_playing = true;
        for b in ps {
            d.push_stream_byte(b);
        }
        d.process_stream();
        // Run enough vsyncs (25fps / 50Hz => 0.5 frames/vsync) to present the frame and hit sequence_end + drained FIFO.
        for _ in 0..8 {
            d.on_vsync();
        }

        let isr = d.get_fmv_word(FMV_ISR);
        assert!(!d.video_playing, "playback must stop after 0xB7 sequence end");
        assert_ne!(isr & FMV_IRQ_EII, 0, "Program End (0xB9) must assert FMV_IRQ_EII");
        assert_ne!(isr & FMV_IRQ_ESI, 0, "Sequence End (0xB7) must assert FMV_IRQ_ESI");
        assert_ne!(isr & FMV_IRQ_EOD, 0, "Sequence End (0xB7) must assert FMV_IRQ_EOD");
        assert_ne!(isr & FMV_IRQ_NDAT, 0, "Drained FIFO at sequence end must assert FMV_IRQ_NDAT");
    }
}
