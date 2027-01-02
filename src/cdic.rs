use log::{info, debug, trace, error};
use crate::cdrom::{CdRom, CD_SECTOR_RAW_SIZE};
use crate::audio::CdiAudio;

pub const CDIC_RAM_SIZE: usize = 0x3C00; // 15360 bytes

// Generate Yellow Book scrambler table (2448 bytes)
pub fn generate_sector_scramble() -> [u8; 2448] {
    let mut table = [0u8; 2448];
    let mut reg: u16 = 0x0001;

    for i in 12..2448 {
        let mut byte_val = 0u8;
        for bit in 0..8 {
            let out_bit = (reg & 1) as u8;
            byte_val |= out_bit << bit;
            let feedback = (reg ^ (reg >> 1)) & 1;
            reg = (reg >> 1) | (feedback << 14);
        }
        table[i] = byte_val;
    }
    table
}

pub const CRC_CCITT_TABLE: [u16; 256] = [
    0x0000, 0x1021, 0x2042, 0x3063, 0x4084, 0x50a5, 0x60c6, 0x70e7,
    0x8108, 0x9129, 0xa14a, 0xb16b, 0xc18c, 0xd1ad, 0xe1ce, 0xf1ef,
    0x1231, 0x0210, 0x3273, 0x2252, 0x52b5, 0x4294, 0x72f7, 0x62d6,
    0x9339, 0x8318, 0xb37b, 0xa35a, 0xd3bd, 0xc39c, 0xf3ff, 0xe3de,
    0x2462, 0x3443, 0x0420, 0x1401, 0x64e6, 0x74c7, 0x44a4, 0x5485,
    0xa56a, 0xb54b, 0x8528, 0x9509, 0xe5ee, 0xf5cf, 0xc5ac, 0xd58d,
    0x3653, 0x2672, 0x1611, 0x0630, 0x76d7, 0x66f6, 0x5695, 0x46b4,
    0xb75b, 0xa77a, 0x9719, 0x8738, 0xf7df, 0xe7fe, 0xd79d, 0xc7bc,
    0x48c4, 0x58e5, 0x6886, 0x78a7, 0x0840, 0x1861, 0x2802, 0x3823,
    0xc9cc, 0xd9ed, 0xe98e, 0xf9af, 0x8948, 0x9969, 0xa90a, 0xb92b,
    0x5af5, 0x4ad4, 0x7ab7, 0x6a96, 0x1a71, 0x0a50, 0x3a33, 0x2a12,
    0xdbfd, 0xcbdc, 0xfbbf, 0xeb9e, 0x9b79, 0x8b58, 0xbb3b, 0xab1a,
    0x6ca6, 0x7c87, 0x4ce4, 0x5cc5, 0x2c22, 0x3c03, 0x0c60, 0x1c41,
    0xedae, 0xfd8f, 0xcdec, 0xddcd, 0xad2a, 0xbd0b, 0x8d68, 0x9d49,
    0x7e97, 0x6eb6, 0x5ed5, 0x4ef4, 0x3e13, 0x2e32, 0x1e51, 0x0e70,
    0xff9f, 0xefbe, 0xdfdd, 0xcffc, 0xbf1b, 0xaf3a, 0x9f59, 0x8f78,
    0x9188, 0x81a9, 0xb1ca, 0xa1eb, 0xd10c, 0xc12d, 0xf14e, 0xe16f,
    0x1080, 0x00a1, 0x30c2, 0x20e3, 0x5004, 0x4025, 0x7046, 0x6067,
    0x83b9, 0x9398, 0xa3fb, 0xb3da, 0xc33d, 0xd31c, 0xe37f, 0xf35e,
    0x02b1, 0x1290, 0x22f3, 0x32d2, 0x4235, 0x5214, 0x6277, 0x7256,
    0xb5ea, 0xa5cb, 0x95a8, 0x8589, 0xf56e, 0xe54f, 0xd52c, 0xc50d,
    0x34e2, 0x24c3, 0x14a0, 0x0481, 0x7466, 0x6447, 0x5424, 0x4405,
    0xa7db, 0xb7fa, 0x8799, 0x97b8, 0xe75f, 0xf77e, 0xc71d, 0xd73c,
    0x26d3, 0x36f2, 0x0691, 0x16b0, 0x6657, 0x7676, 0x4615, 0x5634,
    0xd94c, 0xc96d, 0xf90e, 0xe92f, 0x99c8, 0x89e9, 0xb98a, 0xa9ab,
    0x5844, 0x4865, 0x7806, 0x6827, 0x18c0, 0x08e1, 0x3882, 0x28a3,
    0xcb7d, 0xdb5c, 0xeb3f, 0xfb1e, 0x8bf9, 0x9bd8, 0xabbb, 0xbb9a,
    0x4a75, 0x5a54, 0x6a37, 0x7a16, 0x0af1, 0x1ad0, 0x2ab3, 0x3a92,
    0xfd2e, 0xed0f, 0xdd6c, 0xcd4d, 0xbdaa, 0xad8b, 0x9de8, 0x8dc9,
    0x7c26, 0x6c07, 0x5c64, 0x4c45, 0x3ca2, 0x2c83, 0x1ce0, 0x0cc1,
    0xef1f, 0xff3e, 0xcf5d, 0xdf7c, 0xaf9b, 0xbfba, 0x8fd9, 0x9ff8,
    0x6e17, 0x7e36, 0x4e55, 0x5e74, 0x2e93, 0x3eb2, 0x0ed1, 0x1ef0
];

const DISC_MODE_CDDA: u8 = 3;
const CDDA_SECTOR_BYTES: usize = 2352;

// Raw CD-DA sectors land at byte 0x1400 (bit 0 of DBUF clear) or 0x1E00 (set).
fn cdda_buffer_base(data_buffer: u16) -> usize {
    if data_buffer & 1 != 0 { 0x1E00 } else { 0x1400 }
}

pub struct Cdic {
    pub ram: Box<[u8; CDIC_RAM_SIZE]>,
    pub audio: CdiAudio,

    // Registers (0x303C00..0x303FFF)
    pub command: u16,          // 0x3C00
    pub time: u32,             // 0x3C02 / 0x3C04
    pub file: u16,             // 0x3C06
    pub channel: u32,          // 0x3C08 / 0x3C0A
    pub audio_channel: u16,    // 0x3C0C
    pub audio_buffer: u16,     // 0x3FF4 (ABUF)
    pub x_buffer: u16,         // 0x3FF6 (XBUF)
    pub dma_control: u16,      // 0x3FF8
    pub z_buffer: u16,         // 0x3FFA
    pub interrupt_vector: u16, // 0x3FFC
    pub data_buffer: u16,      // 0x3FFE

    // Disc playback state
    pub disc_command: u8,
    pub disc_mode: u8,
    pub disc_spinup_counter: u8,
    pub curr_lba: u32,

    // Audio Map State
    pub audio_sector_counter: u8,
    // Audio map player: playback on, next buffer, buffer playing (0xFFFF none) with its coding, groups decoded and cycles played.
    pub map_on: bool,
    pub map_next: u16,
    pub buf_addr: u16,
    pub buf_coding: u8,
    pub buf_group: u8,
    pub buf_elapsed: u32,
    pub map_finished: bool,
    pub map_sector_cycles: u32,
    // Set when Mode 2 real-time disc audio is routed to 0x2800/0x3200 (already decoded into `audio.main`), cleared on host writes to map RAM.
    pub disc_audio_in_map_ram: bool,
    // Audio channel the decoder took over with the last command 0x2E.
    pub dsp_achan: u16,
    pub cdda_playing: bool,

    // Timing & Interrupt
    pub cycle_accumulator: u32,
    pub irq_pending: bool,
    pub dma_triggered: bool,

    pub scramble_table: [u8; 2448],
    pub cd_byteswap: bool,

    // Mode 2 stream cadence tracking for CloneCD unreadable-sector (0x55) concealment
    pub last_mode2_data_subheader: [u8; 4],
    pub has_last_mode2_data: bool,
    pub last_mode2_audio_subheader: [u8; 4],
    pub last_audio_lba: u32,
    pub last_audio_interval: u32,
}

impl Cdic {
    pub fn new() -> Self {
        Self {
            ram: Box::new([0; CDIC_RAM_SIZE]),
            audio: CdiAudio::new(),

            command: 0,
            time: 0,
            file: 0,
            channel: 0xFFFF_FFFF,
            audio_channel: 0xFFFF,
            audio_buffer: 0,
            x_buffer: 0,
            dma_control: 0,
            z_buffer: 0,
            interrupt_vector: 0x0F,
            data_buffer: 0,

            disc_command: 0,
            disc_mode: 0,
            disc_spinup_counter: 0,
            curr_lba: 0,

            audio_sector_counter: 0,
            map_on: false,
            map_next: 0x2800,
            buf_addr: 0xFFFF,
            buf_coding: 0,
            buf_group: 0,
            buf_elapsed: 0,
            map_finished: false,
            map_sector_cycles: crate::mcd212::VideoMode::Pal.cycles_per_sector(),
            disc_audio_in_map_ram: false,
            dsp_achan: 0,
            cdda_playing: false,

            cycle_accumulator: 0,
            irq_pending: false,
            dma_triggered: false,

            scramble_table: generate_sector_scramble(),
            cd_byteswap: false,

            last_mode2_data_subheader: [0; 4],
            has_last_mode2_data: false,
            last_mode2_audio_subheader: [0; 4],
            last_audio_lba: 0,
            last_audio_interval: 0,
        }
    }

    pub fn reset(&mut self) {
        self.ram.fill(0);
        self.audio.reset();

        self.command = 0;
        self.time = 0;
        self.file = 0;
        self.channel = 0xFFFF_FFFF;
        self.audio_channel = 0xFFFF;
        self.audio_buffer = 0;
        self.x_buffer = 0;
        self.dma_control = 0;
        self.z_buffer = 0;
        self.interrupt_vector = 0x0F;
        self.data_buffer = 0;

        self.disc_command = 0;
        self.disc_mode = 0;
        self.disc_spinup_counter = 0;
        self.curr_lba = 0;
        self.cd_byteswap = false;

        self.audio_sector_counter = 0;
        self.map_on = false;
        self.map_next = 0x2800;
        self.buf_addr = 0xFFFF;
        self.buf_coding = 0;
        self.buf_group = 0;
        self.buf_elapsed = 0;
        self.map_finished = false;
        self.disc_audio_in_map_ram = false;
        self.dsp_achan = 0;
        self.cdda_playing = false;

        self.cycle_accumulator = 0;
        self.irq_pending = false;
        self.dma_triggered = false;
        self.reset_concealment_state();
    }

    // Host/DMA writes into CDIC RAM 0x2800..0x3C00 supply a sound map rather than mirroring disc Mode 2 sectors.
    pub fn write_ram_byte(&mut self, addr: usize, value: u8) {
        self.ram[addr] = value;
        if addr >= 0x2800 {
            self.disc_audio_in_map_ram = false;
        }
    }

    pub fn write_ram_word(&mut self, addr: usize, value: u16) {
        self.ram[addr] = (value >> 8) as u8;
        self.ram[addr + 1] = value as u8;
        if addr + 1 >= 0x2800 {
            self.disc_audio_in_map_ram = false;
        }
    }

    pub fn read_reg(&mut self, offset: u32) -> u16 {
        match offset {
            0x00 => {
                trace!("CDIC read Command: 0x{:04X}", self.command);
                self.command
            }
            0x02 => (self.time >> 16) as u16,
            0x04 => (self.time & 0xFFFF) as u16,
            0x06 => self.file,
            0x08 => (self.channel >> 16) as u16,
            0x0A => (self.channel & 0xFFFF) as u16,
            0x0C => self.audio_channel,

            0x3F4 => {
                let temp = self.audio_buffer;
                self.audio_buffer &= 0x7FFF;
                self.update_interrupt();
                trace!("CDIC read ABUF: 0x{:04X}", temp);
                temp
            }
            0x3F6 => {
                let temp = self.x_buffer;
                self.x_buffer &= 0x7FFF;
                self.update_interrupt();
                trace!("CDIC read XBUF: 0x{:04X}", temp);
                temp
            }
            0x3FA => {
                // Bit 11 shows playback and bit 0 the finished flag, cleared by the read; with an audio channel set an idle read keeps the old alternating bit 0.
                if self.audio_channel == 0 || self.map_finished || self.map_playing() {
                    let r = (self.z_buffer & !0x0801) | if self.map_playing() { 0x0800 } else { 0 } | self.map_finished as u16;
                    self.map_finished = false;
                    return r;
                }
                if self.buf_addr == 0xFFFF {
                    self.z_buffer ^= 0x0001;
                }
                self.z_buffer
            }
            0x3FE => {
                let temp = self.data_buffer;
                trace!("CDIC read DBUF: 0x{:04X}", temp);
                temp
            }

            _ => 0,
        }
    }

    pub fn write_reg(&mut self, offset: u32, val: u16) {
        match offset {
            0x00 => {
                debug!("CDIC WRITE command = 0x{:04X}", val);
                self.command = val;
            }
            0x02 => self.time = (self.time & 0x0000_FFFF) | ((val as u32) << 16),
            0x04 => self.time = (self.time & 0xFFFF_0000) | (val as u32),
            0x06 => self.file = val,
            0x08 => self.channel = (self.channel & 0x0000_FFFF) | ((val as u32) << 16),
            0x0A => self.channel = (self.channel & 0xFFFF_0000) | (val as u32),
            0x0C => {
                info!("CDIC WRITE audio_channel = 0x{:04X}", val);
                self.audio_channel = val;
            }

            0x3F4 => {
                self.audio_buffer = val;
                self.update_interrupt();
            }
            0x3F6 => {
                self.x_buffer = val;
                self.update_interrupt();
            }
            0x3F8 => {
                info!("CDIC WRITE dma_control = 0x{:04X}", val);
                self.dma_control = val;
                self.dma_triggered = true;
            }
            0x3FA => {
                self.z_buffer = val;
                trace!("CDIC WRITE audio control = 0x{:04X} (on={}, buffer=0x{:04X})", val, self.map_on, self.buf_addr);
                // During a CD-DA read bit 11 starts and stops CD-DA playback.
                if self.disc_mode == DISC_MODE_CDDA && self.disc_command != 0 {
                    self.set_cdda_playing((val & 0x0800) != 0);
                    self.update_interrupt();
                    return;
                }
                // Bit 11 alone starts a host sound map (unless Mode 2 disc audio owns 0x2800/0x3200); an empty map on an idle decoder ends at once with the finished flag.
                let bit11_start = (val & 0x0800) != 0
                    && !self.disc_audio_in_map_ram
                    && (self.audio_channel == 0 || self.ram[0x2800 + 11] != 0xFF)
                    && (val & 0x2000) == 0;
                if bit11_start || (val & 0x2000) != 0 {
                    // A start while a map plays is ignored; over a stopped buffer still playing it waits for that buffer.
                    if !self.map_on {
                        self.map_on = true;
                        self.map_next = if bit11_start { 0x2800 } else { val & 0x3A00 };
                        if self.buf_addr == 0xFFFF && !self.start_map_buffer(0) {
                            self.map_finished = true;
                        }
                    }
                } else {
                    self.stop_audio_map();
                }
                self.update_interrupt();
            }
            0x3FC => {
                trace!("CDIC WRITE interrupt_vector = 0x{:04X}", val);
                self.interrupt_vector = val;
            }
            0x3FE => {
                trace!("CDIC WRITE data_buffer = 0x{:04X}", val);
                self.data_buffer = val;
                if (self.data_buffer & 0x8000) != 0 {
                    self.handle_cdic_command();
                }
                if (self.data_buffer & 0x4000) == 0 {
                    self.cancel_disc_read();
                }
                self.update_interrupt();
            }
            _ => {}
        }
    }

// Stop: the buffer playing finishes, unless the decoder holds an audio channel, then it stops at once without ABUF.
    fn stop_audio_map(&mut self) {
        self.map_on = false;
        if self.dsp_achan != 0 {
            self.buf_addr = 0xFFFF;
        }
    }

    fn map_playing(&self) -> bool {
        self.map_on || self.cdda_playing
    }

    // Playback starts from the buffer that was refreshed last.
    fn set_cdda_playing(&mut self, on: bool) {
        if on && !self.cdda_playing {
            let base = cdda_buffer_base(self.data_buffer);
            self.audio.push_cdda(&self.ram[base..base + CDDA_SECTOR_BYTES]);
        }
        self.cdda_playing = on;
    }

    // XBUF interrupts only while DBUF bit 14 (disc read enabled) is set; ABUF interrupts only while AUDCTL bit 13 is set.
    fn update_interrupt(&mut self) {
        let xbuf = (self.x_buffer & 0x8000) != 0 && (self.data_buffer & 0x4000) != 0;
        let abuf = (self.audio_buffer & 0x8000) != 0 && (self.z_buffer & 0x2000) != 0;
        self.irq_pending = xbuf || abuf;
    }

    fn lba_from_time(&self) -> u32 {
        let bcd_mins = ((self.time >> 24) & 0xFF) as u8;
        let raw_mins = ((bcd_mins >> 4) * 10) + (bcd_mins & 0xF);

        let bcd_secs = ((self.time >> 16) & 0xFF) as u8;
        let raw_secs = ((bcd_secs >> 4) * 10) + (bcd_secs & 0xF);

        let mut lba = ((raw_mins as u32 * 60) + raw_secs as u32) * 75;

        let bcd_frac = ((self.time >> 8) & 0xFF) as u8;
        if (bcd_frac & 0x80) == 0 {
            let raw_frac = ((bcd_frac >> 4) * 10) + (bcd_frac & 0xF);
            lba += raw_frac as u32;
        }

        if lba >= 150 {
            lba -= 150;
        }
        lba
    }

    fn init_disc_read(&mut self, mode: u8) {
        let new_lba = if mode == 4 { 0 } else { self.lba_from_time() };
        let is_seek = (new_lba as i64 - self.curr_lba as i64).abs() > 4;

        self.disc_command = self.command as u8;
        self.disc_mode = mode;
        self.curr_lba = new_lba;
        self.disc_spinup_counter = 0;
        self.cycle_accumulator = 0;

        if is_seek {
            self.audio.left_state.reset();
            self.audio.right_state.reset();
            self.audio.main.clear();
        }
        if is_seek || mode != 2 {
            self.reset_concealment_state();
        }

        info!(
            "CDIC init disc read: cmd=0x{:02X}, mode={}, LBA={}, is_seek={}",
            self.disc_command, self.disc_mode, self.curr_lba, is_seek
        );
    }

    pub fn cancel_disc_read(&mut self) {
        debug!("CDIC cancel_disc_read called (curr_lba={})", self.curr_lba);
        self.disc_command = 0;
        self.disc_mode = 0;
        self.curr_lba = 0;
        self.disc_spinup_counter = 0;
        self.cycle_accumulator = 0;
        self.cdda_playing = false;
        self.reset_concealment_state();
    }

    fn reset_concealment_state(&mut self) {
        self.last_mode2_data_subheader = [0; 4];
        self.has_last_mode2_data = false;
        self.last_mode2_audio_subheader = [0; 4];
        self.last_audio_lba = 0;
        self.last_audio_interval = 0;
    }

    /// Detects CloneCD unreadable-sector placeholders (`mode = 1`, bytes `16..2352` all `0x55`)
    /// found on authentic disc dumps such as Tetris (USA).
    fn is_clonecd_unreadable_placeholder(buf: &[u8]) -> bool {
        buf.len() >= CD_SECTOR_RAW_SIZE
            && buf[15] == 1
            && buf[16..CD_SECTOR_RAW_SIZE].iter().all(|&b| b == 0x55)
    }

    fn conceal_clonecd_placeholder(&mut self, buf: &mut [u8; CD_SECTOR_RAW_SIZE]) -> bool {
        let is_audio_slot = self.last_audio_interval > 0
            && self.curr_lba > self.last_audio_lba
            && (self.curr_lba - self.last_audio_lba) % self.last_audio_interval == 0;
        let subheader = if is_audio_slot {
            self.last_mode2_audio_subheader
        } else if self.has_last_mode2_data {
            self.last_mode2_data_subheader
        } else {
            return false;
        };

        buf[15] = 2;
        buf[16..20].copy_from_slice(&subheader);
        buf[20..24].copy_from_slice(&subheader);
        buf[24..CD_SECTOR_RAW_SIZE].fill(0);
        true
    }

    fn handle_cdic_command(&mut self) {
        info!("CDIC Command 0x{:02X} received (LBA={}, time=0x{:08X})", self.command, self.curr_lba, self.time);
        match self.command {
            0x23 | 0x24 => {
                // Reset Mode 1 / Reset Mode 2: read single sector then cancel in process_sector
                if self.disc_command == 0 {
                    self.init_disc_read(1);
                }
            }
            0x2B => {
                // Stop CDDA
                self.cancel_disc_read();
            }
            0x2E => {
                // Update: the decoder takes over the audio channel; with a channel and AUDCTL bit 11 clear it stops at once.
                self.dsp_achan = self.audio_channel;
                if (self.z_buffer & 0x0800) == 0 {
                    self.stop_audio_map();
                }
            }
            0x27 => {
                // Fetch TOC
                self.init_disc_read(4);
            }
            0x28 => {
                // Play CDDA
                self.init_disc_read(3);
            }
            0x29 | 0x2C => {
                // Read Mode 1 / Seek
                self.init_disc_read(1);
            }
            0x2A => {
                // Read Mode 2
                self.init_disc_read(2);
            }
            _ => {
                debug!("CDIC: Unhandled command 0x{:02X}", self.command);
            }
        }
        self.data_buffer &= !0x8000;
    }
}

pub fn get_sector_count_for_coding(coding: u8) -> u8 {
    let mut base_count = 2u8;
    if (coding & 0x30) == 0x00 {
        base_count *= 2;
    }
    if (coding & 0x0C) == 0x04 {
        base_count *= 2;
    }
    if (coding & 0x03) == 0x00 {
        base_count *= 2;
    }
    base_count
}

impl Cdic {
    // Starts the buffer at `map_next`, `elapsed` cycles in; coding 0xFF ends the map instead (returns false).
    fn start_map_buffer(&mut self, elapsed: u32) -> bool {
        let addr = (self.map_next & 0x3FFE) as usize;
        let coding = if addr + 12 + 2304 <= CDIC_RAM_SIZE { self.ram[addr + 11] } else { 0xFF };
        if coding == 0xFF {
            trace!("CDIC AUDIO MAP END: addr=0x{:04X}, coding=0xFF", addr);
            self.map_on = false;
            return false;
        }
        self.buf_addr = addr as u16;
        self.buf_coding = coding;
        self.buf_group = 0;
        self.buf_elapsed = elapsed;
        self.map_next ^= 0x1A00;
        self.decode_map_groups();
        true
    }

    fn map_buffer_cycles(&self) -> u32 {
        get_sector_count_for_coding(self.buf_coding) as u32 * self.map_sector_cycles
    }

    // The decoder reads buffer RAM as it plays: each of the 18 sound groups is decoded when its time comes.
    fn decode_map_groups(&mut self) {
        let len = self.map_buffer_cycles() as u64;
        let due = ((self.buf_elapsed as u64 * 18 / len) as u8 + 1).min(18);
        if self.buf_group >= due {
            return;
        }
        let coding = self.buf_coding;
        let is_stereo = (coding & 0x03) == 0x01;
        let is_8bit = (coding & 0x30) == 0x10;
        let sample_rate = if (coding & 0x0C) == 0x04 { 18900 } else { 37800 };
        let start = self.buf_addr as usize + 12 + self.buf_group as usize * 128;
        let end = self.buf_addr as usize + 12 + due as usize * 128;
        let first = self.buf_group == 0;
        self.audio.decode_audio_map_groups(&self.ram[start..end], first, is_stereo, is_8bit, sample_rate);
        self.buf_group = due;
    }

    // Plays the audio map buffer in real time; when it has played ABUF bit 15 is set (also after a stop) and the next buffer starts at once, or coding 0xFF ends the map with the finished flag.
    fn step_audio_map(&mut self, cycles: u32) {
        if self.buf_addr == 0xFFFF {
            return;
        }
        self.buf_elapsed += cycles;
        loop {
            let len = self.map_buffer_cycles();
            if self.buf_elapsed < len {
                self.decode_map_groups();
                return;
            }
            self.decode_map_groups();
            let rest = self.buf_elapsed - len;
            self.buf_addr = 0xFFFF;
            self.audio_buffer |= 0x8000;
            self.update_interrupt();
            if !self.map_on {
                return;
            }
            if !self.start_map_buffer(rest) {
                self.map_finished = true;
                return;
            }
        }
    }

    // `sector_cycles` is one sector at 1x speed (75 per second) in CPU cycles of the current video standard.
    pub fn step_cycles(&mut self, cycles: u32, sector_cycles: u32, cdrom: &mut Option<CdRom>) {
        // 1. Audio map playback
        self.map_sector_cycles = sector_cycles;
        self.step_audio_map(cycles);

        // 2. Disc sector read (75 Hz)
        if self.disc_command == 0 {
            return;
        }

        self.cycle_accumulator += cycles;
        while self.cycle_accumulator >= sector_cycles {
            self.cycle_accumulator -= sector_cycles;

            if self.disc_spinup_counter > 0 {
                self.disc_spinup_counter -= 1;
                continue;
            }

            self.process_sector(cdrom);

            if self.disc_command == 0 {
                break;
            }

            self.curr_lba += 1;
        }
    }

    pub fn is_mode2_sector_selected(&mut self, buf: &[u8]) -> bool {
        let file_num = (buf[20] as u16) << 8;
        if file_num != self.file {
            info!("CDIC filter REJECT FILE: LBA={}, buf[20]=0x{:02X} (val=0x{:04X}) vs self.file=0x{:04X}",
                self.curr_lba, buf[20], file_num, self.file);
            return false;
        }

        let submode = buf[22];
        if (submode & 0x80) != 0 {
            debug!("CDIC SUBMODE_EOF at LBA={}", self.curr_lba);
            // SUBMODE_EOF: queue end of read after this sector
            self.disc_command = 0;
        }

        // End-of-File, Trigger, or End-of-Record sectors skip selection beyond initial file selection
        if (submode & (0x80 | 0x10 | 0x01)) != 0 {
            return true;
        }

        // Sectors with no applicable data (RT 0x40, FORM2 0x20, DATA 0x08, AUDIO 0x04, VIDEO 0x02) are skipped.
        // Real-Time and Form 2 sectors contain valid streaming media (video/data) in CD-i.
        if (submode & (0x40 | 0x20 | 0x08 | 0x04 | 0x02)) == 0 {
            info!("CDIC filter REJECT NO APPLICABLE DATA: LBA={}, submode=0x{:02X}", self.curr_lba, submode);
            return false;
        }

        // Channel mask selection
        let chan = (buf[21] & 0x1F) as usize;
        let chan_selected = (self.channel & (1 << chan)) != 0;
        if !chan_selected {
            info!("CDIC filter REJECT CHAN: LBA={}, chan={}, self.channel=0x{:08X}", self.curr_lba, chan, self.channel);
        }
        chan_selected
    }

    pub fn is_mode2_audio_selected(&self, buf: &[u8]) -> bool {
        let submode = buf[22];
        // Must be Form 2 (0x20) and Audio (0x04)
        if (submode & 0x24) != 0x24 {
            return false;
        }

        // Green Book CD-i ADPCM Coding Information check:
        // Byte 23 (sub-header coding information):
        // Bit 6 must be 0 (reserved).
        // Bits 4-5 cannot be 11 (invalid bits/sample).
        // Bits 2-3 cannot be 10 or 11 (invalid sample rate).
        // Bits 0-1 cannot be 10 or 11 (invalid channels).
        // MPEG/DVC audio sectors have coding = 0x7F or start with MPEG sync.
        let coding = buf[23];
        if (coding & 0x40) != 0 || (coding & 0x30) == 0x30 || (coding & 0x0C) >= 0x08 || (coding & 0x03) >= 0x02 {
            return false;
        }

        // Also verify payload does not start with MPEG pack header (00 00 01 BA)
        if buf.len() >= 28 && buf[24] == 0x00 && buf[25] == 0x00 && buf[26] == 0x01 && buf[27] == 0xBA {
            return false;
        }

        // Channel numbers run 0-31 but the mask has 16 bits, so channels 16-31 are never selected
        let chan = (buf[21] & 0x1F) as usize;
        chan < 16 && (self.audio_channel & (1 << chan)) != 0
    }

    pub fn is_valid_sector(&self, buffer: &[u8]) -> bool {
        if buffer.len() < 24 {
            return false;
        }

        let real_lba = self.curr_lba + 150;
        let mins = (real_lba / (60 * 75)) as u8;
        let secs = ((real_lba / 75) % 60) as u8;
        let frac = (real_lba % 75) as u8;
        let mins_bcd = ((mins / 10) << 4) | (mins % 10);
        let secs_bcd = ((secs / 10) << 4) | (secs % 10);
        let frac_bcd = ((frac / 10) << 4) | (frac % 10);

        // Verify MSF
        if buffer[12] != mins_bcd || buffer[13] != secs_bcd || buffer[14] != frac_bcd {
            return false;
        }

        // Verify mode
        if buffer[15] != 1 && buffer[15] != 2 {
            return false;
        }

        // Verify duplicate info if mode 2
        if buffer[15] == 2 {
            if buffer[16] != buffer[20]
                || buffer[17] != buffer[21]
                || buffer[18] != buffer[22]
                || buffer[19] != buffer[23]
            {
                return false;
            }
        }

        true
    }

    pub fn descramble_sector(&self, buffer: &mut [u8]) {
        for i in 12..buffer.len().min(CD_SECTOR_RAW_SIZE) {
            buffer[i] ^= self.scramble_table[i];
        }
    }

    // Q subcode of a data or audio sector inside a track, CRC not yet filled in.
    fn track_q_fields(&self, cd: &CdRom) -> [u8; 12] {
        let real_lba = self.curr_lba + 150;
        let bcd = |v: u32| (((v / 10) << 4) | (v % 10)) as u8;
        let (cur_track_num, cur_track_ctrl, index, rel_lba) = if let Some(t) = cd.track_at_lba(self.curr_lba) {
            if self.curr_lba < t.start_lba {
                (t.number, t.control, 0x00, t.start_lba - self.curr_lba)
            } else {
                (t.number, t.control, 0x01, self.curr_lba - t.start_lba)
            }
        } else {
            (1, 0x41, 0x01, self.curr_lba)
        };
        [
            cur_track_ctrl, // Control
            bcd(cur_track_num as u32), // Track
            index, // Index (0x00 in pregap, 0x01 in track body)
            bcd(rel_lba / (60 * 75)), bcd((rel_lba / 75) % 60), bcd(rel_lba % 75), // Track relative MSF
            0x00,
            bcd(real_lba / (60 * 75)), bcd((real_lba / 75) % 60), bcd(real_lba % 75), // Absolute disc MSF
            0xFF, 0xFF, // CRC (init)
        ]
    }

    fn build_toc_packets(cd: &CdRom) -> Vec<[u8; 5]> {
        let bcd = |v: u32| (((v / 10) << 4) | (v % 10)) as u8;
        let total_abs = cd.total_sectors + 150;
        let total_mins = total_abs / (60 * 75);
        let total_secs = (total_abs / 75) % 60;
        let total_frac = total_abs % 75;

        let first_track = cd.tracks.first().map(|t| t.number).unwrap_or(1);
        let last_track = cd.tracks.last().map(|t| t.number).unwrap_or(1);
        let first_ctrl = cd.tracks.first().map(|t| t.control).unwrap_or(0x41);
        let last_ctrl = cd.tracks.last().map(|t| t.control).unwrap_or(0x41);

        let mut toc_packets: Vec<[u8; 5]> = Vec::with_capacity(3 + cd.tracks.len());
        // Packet A0: First track, Disc type = 0x10 (CD-i / CD-i Ready), 0x20 (CD-ROM XA / Video CD), or 0x00 (CD-DA)
        toc_packets.push([first_ctrl, 0xA0, bcd(first_track as u32), cd.disc_type, 0x00]);
        // Packet A1: Last track
        toc_packets.push([last_ctrl, 0xA1, bcd(last_track as u32), 0x00, 0x00]);
        // Packet A2: Lead-out (absolute disc MSF = total_sectors + 150)
        toc_packets.push([last_ctrl, 0xA2, bcd(total_mins), bcd(total_secs), bcd(total_frac)]);

        // Track start packets (INDEX 01): [Control, Point, PMIN, PSEC, PFRAC]
        for t in &cd.tracks {
            let start_abs = t.start_lba + 150;
            let tm = start_abs / (60 * 75);
            let ts = (start_abs / 75) % 60;
            let tf = start_abs % 75;
            toc_packets.push([t.control, bcd(t.number as u32), bcd(tm), bcd(ts), bcd(tf)]);
        }

        toc_packets
    }

    fn add_q_crc(subcode: &mut [u8; 12]) {
        let mut crc_accum: u16 = 0;
        for i in 0..12 {
            crc_accum = ((crc_accum << 8) | (subcode[i] as u16)) ^ CRC_CCITT_TABLE[(crc_accum >> 8) as usize];
        }
        subcode[10] = (crc_accum >> 8) as u8;
        subcode[11] = (crc_accum & 0xFF) as u8;
    }

    // Raw CD-DA sector into the audio buffers with the Q subcode behind the other buffer; plays at once when started.
    fn process_cdda_sector(&mut self, cd: &mut CdRom) {
        let mut sector_buf = [0u8; CD_SECTOR_RAW_SIZE];
        if !cd.read_sector(self.curr_lba, &mut sector_buf) {
            error!("CDIC CD-DA: read_sector({}) failed, stopping", self.curr_lba);
            self.cancel_disc_read();
            return;
        }

        self.data_buffer ^= 0x0001;
        self.data_buffer &= !0x0004;
        let base = cdda_buffer_base(self.data_buffer);
        self.ram[base..base + CDDA_SECTOR_BYTES].copy_from_slice(&sector_buf[..CDDA_SECTOR_BYTES]);

        let q_base = if self.data_buffer & 1 != 0 { 0x1324 } else { 0x0924 };
        let mut q = self.track_q_fields(cd);
        Self::add_q_crc(&mut q);
        for (i, &b) in q.iter().enumerate() {
            self.ram[q_base + i * 2] = 0;
            self.ram[q_base + i * 2 + 1] = b;
        }

        if self.cdda_playing {
            self.audio.push_cdda(&sector_buf[..CDDA_SECTOR_BYTES]);
            self.audio_buffer |= 0x8000;
        }

        self.x_buffer |= 0x8000;
        self.data_buffer |= 0x4000;
        self.update_interrupt();
        info!("CDIC CD-DA sector ready: LBA={}, XBUF=0x{:04X}, playing={}", self.curr_lba, self.x_buffer, self.cdda_playing);
    }

    fn process_sector(&mut self, cdrom: &mut Option<CdRom>) {
        info!("CDIC process_sector: LBA={}, mode={}", self.curr_lba, self.disc_mode);
        let Some(cd) = cdrom else {
            error!("CDIC process_sector: cdrom is None!");
            return;
        };

        if self.disc_mode == DISC_MODE_CDDA {
            self.process_cdda_sector(cd);
            return;
        }

        let is_toc = self.disc_mode == 4 || self.command == 0x27 || self.disc_command == 0x27;

        let mut sector_buf = [0u8; CD_SECTOR_RAW_SIZE];
        let mut headerless = false;
        if !is_toc {
            if !cd.read_sector(self.curr_lba, &mut sector_buf) {
                error!("CDIC process_sector: read_sector({}) failed!", self.curr_lba);
                return;
            }

            // Detect if dealing with byteswapped loose-bin / CHD image
            if sector_buf[..12] == [0xFF, 0x00, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0x00, 0xFF] {
                info!("CDIC: Byteswapping detected on LBA={}", self.curr_lba);
                self.cd_byteswap = true;
            }

            if self.cd_byteswap {
                for i in (0..CD_SECTOR_RAW_SIZE).step_by(2) {
                    sector_buf.swap(i, i + 1);
                }
            }

            // Validate sector and attempt descrambling if invalid
            if !self.is_valid_sector(&sector_buf) {
                let mut descramble_buf = sector_buf;
                self.descramble_sector(&mut descramble_buf);
                if self.is_valid_sector(&descramble_buf) {
                    sector_buf = descramble_buf;
                }
            }

            // Mode 2 sector filtering (Command 0x2A only delivers Mode 2 sectors; skip non-Mode 2 gap/pad sectors,
            // while concealing CloneCD 0x55 unreadable-sector placeholders to keep real-time frame/audio cadence intact)
            // An audio track has no headers to filter on, so the driver gets its sectors as they are and rejects them.
            headerless = sector_buf[1..11] != [0xFF; 10]
                && !Self::is_clonecd_unreadable_placeholder(&sector_buf)
                && cd.track_at_lba(self.curr_lba).is_some_and(|t| t.control & 0x40 == 0);
            if self.disc_mode == 2 && !headerless {
                if sector_buf[15] != 2 {
                    if self.command == 0x2A
                        && Self::is_clonecd_unreadable_placeholder(&sector_buf)
                        && self.conceal_clonecd_placeholder(&mut sector_buf)
                    {
                        debug!(
                            "CDIC Read Mode 2 concealed CloneCD 0x55 placeholder at LBA={} as Mode 2 subheader={:02X?}",
                            self.curr_lba,
                            &sector_buf[20..24]
                        );
                    } else {
                        debug!("CDIC Read Mode 2 skipped non-Mode 2 sector: LBA={}, mode=0x{:02X}", self.curr_lba, sector_buf[15]);
                        return;
                    }
                }
                let is_audio_sel = self.is_mode2_audio_selected(&sector_buf);
                let is_sector_sel = self.is_mode2_sector_selected(&sector_buf);

                if !is_sector_sel && !is_audio_sel {
                    if self.disc_command == 0 {
                        self.cancel_disc_read();
                    }
                    return;
                }

                if is_audio_sel {
                    let coding = sector_buf[23];
                    let is_stereo = (coding & 0x03) == 0x01;
                    let is_8bit = (coding & 0x30) == 0x10;
                    let sample_rate = if (coding & 0x0C) == 0x04 { 18900 } else { 37800 };
                    let count = get_sector_count_for_coding(coding);

                    self.audio_sector_counter = count;
                    self.last_mode2_audio_subheader.copy_from_slice(&sector_buf[20..24]);
                    self.last_audio_lba = self.curr_lba;
                    self.last_audio_interval = count as u32;

                    self.audio.decode_sector(&sector_buf[24..24 + 2304], is_stereo, is_8bit, sample_rate);
                } else if is_sector_sel && (sector_buf[22] & 0x20) != 0 && (sector_buf[22] & (0x08 | 0x04 | 0x02)) != 0 {
                    self.last_mode2_data_subheader.copy_from_slice(&sector_buf[20..24]);
                    self.last_mode2_data_subheader[2] &= !(0x80 | 0x10 | 0x01);
                    self.has_last_mode2_data = true;
                }

                if !is_sector_sel && !(self.command == 0x2A && is_audio_sel) {
                    if self.disc_command == 0 {
                        self.cancel_disc_read();
                    }
                    return;
                }
            }
        } else {
            let _ = cd.read_sector(0, &mut sector_buf);
        }

        // Q subcode calculation
        let real_lba = self.curr_lba + 150;
        let secs = ((real_lba / 75) % 60) as u8;
        let frac = (real_lba % 75) as u8;
        let secs_bcd = ((secs / 10) << 4) | (secs % 10);
        let frac_bcd = ((frac / 10) << 4) | (frac % 10);

        let mut subcode = if is_toc {
            let toc_packets = Self::build_toc_packets(cd);
            let pkt_idx = ((self.curr_lba as usize) / 3) % toc_packets.len();
            let toc_data = toc_packets[pkt_idx];

            [
                toc_data[0], // [0] Control / ADR (0x41 or 0x01)
                0x00,        // [1] Track (0x00 in lead-in)
                toc_data[1], // [2] Index / Point (0xA0, 0xA1, 0xA2, 0x01, 0x02...)
                0xA0,        // [3] MINS
                secs_bcd,    // [4] SECS
                frac_bcd,    // [5] FRAC
                0x00,        // [6] Zero
                toc_data[2], // [7] PMIN
                toc_data[3], // [8] PSEC
                toc_data[4], // [9] PFRAC
                0xFF,        // [10] CRC0 (init)
                0xFF,        // [11] CRC1 (init)
            ]
        } else {
            self.track_q_fields(cd)
        };

        Self::add_q_crc(&mut subcode);

        // Store into CDIC RAM
        self.data_buffer ^= 0x0001;
        self.data_buffer &= !0x0004;

        let base_offset = ((self.data_buffer & 0x0005) as usize) * 0x0A00;
        let mut dev_idx = base_offset;

        let is_audio_sel = !is_toc && !headerless && sector_buf[15] == 2 && self.is_mode2_audio_selected(&sector_buf);

        // Copy sector header + subheader 1 (bytes 12..20)
        for i in 12..20 {
            if dev_idx < CDIC_RAM_SIZE {
                self.ram[dev_idx] = sector_buf[i];
                dev_idx += 1;
            }
        }

        // If Mode 2 audio selected with command 0x2A: route to ADPCM Sound Map buffer (+0x1400 words = +0x2800 bytes)
        if self.command == 0x2A && is_audio_sel {
            self.data_buffer |= 0x0004;
            self.disc_audio_in_map_ram = true;
            dev_idx += 0x2800;
        }

        // Copy subheader 2 + data payload (bytes 20..2352)
        for i in 20..CD_SECTOR_RAW_SIZE {
            if dev_idx < CDIC_RAM_SIZE {
                self.ram[dev_idx] = sector_buf[i];
                dev_idx += 1;
            }
        }

        // Copy Q subcode (12 words)
        for &b in &subcode {
            if dev_idx + 1 < CDIC_RAM_SIZE {
                self.ram[dev_idx] = 0;
                self.ram[dev_idx + 1] = b;
                dev_idx += 2;
            }
        }

        // Set XBUF ready & Data Buffer ready
        self.x_buffer |= 0x8000;
        self.data_buffer |= 0x4000;
        self.update_interrupt();

        info!(
            "CDIC Sector ready: LBA={}, submode=0x{:02X}, XBUF=0x{:04X}, IRQ4 asserted (audio={})",
            self.curr_lba, sector_buf[22], self.x_buffer, is_audio_sel
        );

        if self.disc_command == 0 || self.command == 0x23 || self.command == 0x24 {
            self.cancel_disc_read();
        }
    }
}

opencdi::impl_state!(Cdic {
    ram, audio,
    command, time, file, channel, audio_channel, audio_buffer, x_buffer, dma_control, z_buffer, interrupt_vector, data_buffer,
    disc_command, disc_mode, disc_spinup_counter, curr_lba,
    audio_sector_counter, map_on, map_next, buf_addr, buf_coding, buf_group, buf_elapsed, map_finished, map_sector_cycles, disc_audio_in_map_ram, dsp_achan, cdda_playing,
    cycle_accumulator, irq_pending, dma_triggered,
    cd_byteswap,
    last_mode2_data_subheader, has_last_mode2_data, last_mode2_audio_subheader, last_audio_lba, last_audio_interval,
} skip {
    scramble_table,
});

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn audio_channels_above_15_are_never_selected() {
        let mut c = Cdic::new();
        c.audio_channel = 0x0002;
        let mut buf = vec![0u8; 2352];
        buf[22] = 0x24;
        buf[23] = 0x05;
        buf[21] = 1;
        assert!(c.is_mode2_audio_selected(&buf));
        buf[21] = 17;
        assert!(!c.is_mode2_audio_selected(&buf));
    }

    fn tick(c: &mut Cdic, n: u32) {
        let mut cd = None;
        for _ in 0..n {
            c.step_cycles(1000, 1000, &mut cd);
        }
    }

    #[test]
    fn a_stopped_buffer_sets_abuf_when_it_has_played_out() {
        let mut c = Cdic::new();
        c.ram[0x2800 + 11] = 0x05;
        c.write_reg(0x3FA, 0x2800);
        assert_eq!(c.read_reg(0x3F4) & 0x8000, 0);
        c.write_reg(0x3FA, 0x0000);
        tick(&mut c, 7);
        assert_eq!(c.read_reg(0x3F4) & 0x8000, 0);
        tick(&mut c, 1);
        assert_eq!(c.read_reg(0x3F4) & 0x8000, 0x8000);
        assert_eq!(c.buf_addr, 0xFFFF);
        assert!(!c.map_on);
    }

    #[test]
    fn the_map_starts_at_the_write_and_decodes_its_sound_groups_as_they_play() {
        let mut c = Cdic::new();
        c.ram[0x2800 + 11] = 0x05;
        tick(&mut c, 1);
        c.write_reg(0x3FA, 0x2800);
        assert_eq!((c.buf_addr, c.buf_group, c.audio.total_sectors_decoded), (0x2800, 1, 1));
        tick(&mut c, 4);
        assert_eq!(c.buf_group, 10);
        tick(&mut c, 3);
        assert_eq!(c.buf_group, 16);
    }

    #[test]
    fn abuf_comes_when_the_first_buffer_has_played_so_the_second_still_plays_after_an_ff_mark() {
        let mut c = Cdic::new();
        c.audio_channel = 0;
        c.ram[0x2800 + 11] = 0x05;
        c.ram[0x3200 + 11] = 0x05;
        tick(&mut c, 1);
        c.write_reg(0x3FA, 0x2800);
        tick(&mut c, 7);
        assert_eq!(c.audio_buffer & 0x8000, 0);
        tick(&mut c, 1);
        assert_eq!(c.read_reg(0x3F4) & 0x8000, 0x8000);
        assert_eq!(c.audio.total_sectors_decoded, 2);
        c.ram[0x2800 + 11] = 0xFF;
        c.ram[0x3200 + 11] = 0xFF;
        tick(&mut c, 8);
        assert_eq!(c.read_reg(0x3F4) & 0x8000, 0x8000);
        assert_eq!(c.audio.total_sectors_decoded, 2);
        assert_eq!(c.read_reg(0x3FA), 0x2001);
        assert_eq!(c.read_reg(0x3FA), 0x2000);
    }

    #[test]
    fn a_running_map_meeting_coding_ff_sets_the_finished_flag_and_clears_bit_11() {
        let mut c = Cdic::new();
        c.audio_channel = 0;
        c.ram[0x2800 + 11] = 0x05;
        c.ram[0x3200 + 11] = 0xFF;
        c.write_reg(0x3FA, 0x2800);
        tick(&mut c, 7);
        assert_eq!(c.read_reg(0x3FA), 0x2800);
        tick(&mut c, 1);
        assert_eq!(c.read_reg(0x3F4) & 0x8000, 0x8000);
        assert!(!c.map_on);
        assert_eq!(c.read_reg(0x3FA), 0x2001);
        assert_eq!(c.read_reg(0x3FA), 0x2000);
    }

    #[test]
    fn audctl_start_with_bit_13_over_an_empty_map_ends_at_once_with_the_finished_flag() {
        let mut c = Cdic::new();
        c.audio_channel = 0;
        c.ram[0x2800 + 11] = 0xFF;
        c.write_reg(0x3FA, 0x2800);
        assert!(!c.map_on);
        assert_eq!(c.read_reg(0x3FA), 0x2001);
        assert_eq!(c.read_reg(0x3FA), 0x2000);
    }

    #[test]
    fn audctl_start_without_channel_ends_an_empty_map_at_once_with_the_finished_flag() {
        let mut c = Cdic::new();
        c.audio_channel = 0;
        c.ram[0x2800 + 11] = 0xFF;
        c.write_reg(0x3FA, 0x0800);
        assert_eq!(c.read_reg(0x3FA), 0x0001);
        assert_eq!(c.read_reg(0x3FA), 0x0000);
        assert!(!c.map_on);
    }

    #[test]
    fn audctl_start_over_a_stopped_buffer_in_flight_reads_as_playing_and_waits() {
        let mut c = Cdic::new();
        c.audio_channel = 0;
        c.ram[0x2800 + 11] = 0x05;
        c.write_reg(0x3FA, 0x2800);
        tick(&mut c, 1);
        c.write_reg(0x3FA, 0x0000);
        c.ram[0x2800 + 11] = 0xFF;
        c.write_reg(0x3FA, 0x0800);
        assert_eq!(c.read_reg(0x3FA), 0x0800);
        c.write_reg(0x3FA, 0x0000);
        assert_eq!(c.read_reg(0x3FA), 0x0000);
    }

    #[test]
    fn audctl_reads_playback_in_bit_11_while_a_map_plays() {
        let mut c = Cdic::new();
        c.audio_channel = 0;
        c.ram[0x2800 + 11] = 0x05;
        c.write_reg(0x3FA, 0x2800);
        assert_eq!(c.read_reg(0x3FA), 0x2800);
        tick(&mut c, 1);
        assert_eq!(c.read_reg(0x3FA), 0x2800);
    }

    #[test]
    fn audctl_bit_13_gates_the_buffer_interrupt() {
        let mut c = Cdic::new();
        c.audio_buffer = 0x8000;
        c.write_reg(0x3FA, 0x0000);
        assert!(!c.irq_pending);
        c.write_reg(0x3FA, 0x2000);
        assert!(c.irq_pending);
    }

    #[test]
    fn a_stop_with_an_audio_channel_taken_over_by_command_2e_ends_the_buffer_at_once() {
        let mut c = Cdic::new();
        c.audio_channel = 0;
        c.ram[0x2800 + 11] = 0x05;
        c.write_reg(0x3FA, 0x2800);
        tick(&mut c, 1);
        c.audio_channel = 2;
        c.command = 0x2E;
        c.write_reg(0x3FE, 0x8000);
        assert_eq!(c.buf_addr, 0x2800);
        c.write_reg(0x3FA, 0x0000);
        assert_eq!(c.buf_addr, 0xFFFF);
        tick(&mut c, 8);
        assert_eq!(c.read_reg(0x3F4) & 0x8000, 0);
    }

    #[test]
    fn audctl_with_an_audio_channel_keeps_the_alternating_idle_bit_0() {
        let mut c = Cdic::new();
        c.audio_channel = 2;
        c.ram[0x2800 + 11] = 0xFF;
        c.write_reg(0x3FA, 0x0800);
        assert!(!c.map_on);
        assert_eq!(c.read_reg(0x3FA), 0x0801);
        assert_eq!(c.read_reg(0x3FA), 0x0800);
    }

    #[test]
    fn audctl_with_an_audio_channel_and_valid_map_starts_playback() {
        let mut c = Cdic::new();
        c.audio_channel = 1;
        c.ram[0x2800 + 11] = 0x10;
        c.write_reg(0x3FA, 0x0800);
        assert!(c.map_on);
        assert_eq!(c.buf_addr, 0x2800);
    }

    #[test]
    fn audctl_bit11_ignores_disc_mode2_buffer_and_re_enables_on_host_write() {
        let mut sector = vec![0u8; 2352];
        sector[15] = 0x02;
        // Subheader (duplicated at 16..20 and 20..24): file=1, channel=5, submode=0x64 (RT+audio+EOR), coding=0x04 (level B mono)
        for base in [16usize, 20] {
            sector[base] = 0x01;
            sector[base + 1] = 0x05;
            sector[base + 2] = 0x64;
            sector[base + 3] = 0x04;
        }
        let mut bin = Vec::with_capacity(sector.len() * 2);
        bin.extend_from_slice(&sector);
        bin.extend_from_slice(&sector);
        let dir = std::env::temp_dir().join(format!("opencdi-mode2-audctl-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("m.bin"), &bin).unwrap();
        std::fs::write(dir.join("m.cue"), "FILE \"m.bin\" BINARY\n  TRACK 01 MODE2/2352\n    INDEX 01 00:00:00\n").unwrap();
        let mut cd = Some(CdRom::open(dir.join("m.cue")).unwrap());
        let _ = std::fs::remove_dir_all(&dir);

        let mut c = Cdic::new();
        c.command = 0x2A;
        c.disc_command = 0x2A;
        c.disc_mode = 2;
        c.audio_channel = 1 << 5;
        c.channel = 0xFFFF_FFFF;
        c.process_sector(&mut cd);
        c.curr_lba = 1;
        c.process_sector(&mut cd);
        assert!(c.disc_audio_in_map_ram);
        assert_eq!(c.audio.total_sectors_decoded, 2);
        assert_eq!((c.ram[0x2800 + 11], c.ram[0x3200 + 11]), (0x04, 0x04));

        c.write_reg(0x3FA, 0x0800);
        assert!(!c.map_on);
        assert_eq!(c.buf_addr, 0xFFFF);
        assert_eq!(c.audio.total_sectors_decoded, 2);

        // Once host CPU/DMA writes a sound map descriptor into 0x2800..0x3C00, AUDCTL 0x0800 plays it.
        c.write_ram_byte(0x2800 + 11, 0x10);
        assert!(!c.disc_audio_in_map_ram);
        c.write_reg(0x3FA, 0x0800);
        assert!(c.map_on);
        assert_eq!(c.buf_addr, 0x2800);
    }

    const CD_SECTOR: u32 = 200_000;

    fn audio_disc(tag: &str, sectors: usize) -> CdRom {
        let dir = std::env::temp_dir().join(format!("opencdi-cdda-{}-{}", tag, std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let mut bin = Vec::new();
        for n in 0..sectors * 588 {
            bin.extend_from_slice(&((n % 30000) as i16).to_le_bytes());
            bin.extend_from_slice(&(-((n % 30000) as i16)).to_le_bytes());
        }
        std::fs::write(dir.join("a.bin"), bin).unwrap();
        std::fs::write(dir.join("a.cue"), "FILE \"a.bin\" BINARY\n  TRACK 01 AUDIO\n    INDEX 01 00:00:00\n").unwrap();
        let cd = CdRom::open(dir.join("a.cue")).unwrap();
        let _ = std::fs::remove_dir_all(&dir);
        cd
    }

    fn start_cdda(c: &mut Cdic) {
        c.audio_channel = 0;
        c.write_reg(0x00, 0x28);
        c.write_reg(0x02, 0x0002);
        c.write_reg(0x04, 0x0000);
        c.write_reg(0x3FE, 0xC000);
    }

    #[test]
    fn cdda_sector_lands_raw_in_the_audio_buffers() {
        let mut c = Cdic::new();
        let mut cd = Some(audio_disc("raw", 6));
        start_cdda(&mut c);
        c.step_cycles(CD_SECTOR, CD_SECTOR, &mut cd);
        assert_ne!(c.x_buffer & 0x8000, 0);
        assert_ne!(c.data_buffer & 0x4000, 0);
        let base = cdda_buffer_base(c.data_buffer);
        assert_eq!(&c.ram[base..base + 8], &[0, 0, 0, 0, 1, 0, 0xFF, 0xFF]);
        assert_eq!(c.audio.main.len(), 0);
    }

    #[test]
    fn cdda_plays_from_the_buffer_refreshed_last_once_started() {
        let mut c = Cdic::new();
        let mut cd = Some(audio_disc("play", 8));
        start_cdda(&mut c);
        c.step_cycles(CD_SECTOR, CD_SECTOR, &mut cd);
        c.write_reg(0x3FA, 0x0800);
        assert!(c.cdda_playing);
        assert!(!c.map_on);
        assert_eq!(c.read_reg(0x3FA) & 0x0800, 0x0800);
        let queued = c.audio.main.len();
        assert!(queued >= 588);
        c.step_cycles(CD_SECTOR * 3, CD_SECTOR, &mut cd);
        assert!(c.audio.main.len() >= queued + 3 * 588);
        c.write_reg(0x3FA, 0x0000);
        assert!(!c.cdda_playing);
    }

    #[test]
    fn cdda_stops_with_the_disc_read() {
        let mut c = Cdic::new();
        let mut cd = Some(audio_disc("stop", 6));
        start_cdda(&mut c);
        c.step_cycles(CD_SECTOR, CD_SECTOR, &mut cd);
        c.write_reg(0x3FA, 0x0800);
        c.write_reg(0x3FE, 0x0000);
        assert!(!c.cdda_playing);
    }

    #[test]
    fn clearing_dbuf_bit_14_drops_a_pending_sector_interrupt() {
        let mut c = Cdic::new();
        c.x_buffer = 0x8000;
        c.write_reg(0x3FE, 0x4001);
        assert!(c.irq_pending);
        c.write_reg(0x3FE, 0x0001);
        assert!(!c.irq_pending);
        assert_eq!(c.read_reg(0x3F6), 0x8000);
    }

    #[test]
    fn cdi_ready_subcode_q_reports_pregap_index0_and_toc_idx01() {
        let dir = std::env::temp_dir().join("opencdi_test_cdi_ready_cdic");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();

        let mut bin = vec![0u8; 32 * crate::cdrom::CD_SECTOR_RAW_SIZE];
        let pvd = &mut bin[16 * crate::cdrom::CD_SECTOR_RAW_SIZE..(16 + 1) * crate::cdrom::CD_SECTOR_RAW_SIZE];
        pvd[0..12].copy_from_slice(&crate::cdrom::CD_SYNC_HEADER);
        pvd[15] = 2;
        pvd[24..24 + 7].copy_from_slice(b"\x01CD-I  ");
        pvd[24 + 8..24 + 15].copy_from_slice(b"CD-RTOS");
        std::fs::write(dir.join("ready.bin"), &bin).unwrap();
        std::fs::write(
            dir.join("ready.cue"),
            "FILE \"ready.bin\" BINARY\n  TRACK 01 AUDIO\n    INDEX 00 00:00:00\n    INDEX 01 00:00:20\n  TRACK 02 AUDIO\n    INDEX 00 00:00:24\n    INDEX 01 00:00:26\n",
        )
        .unwrap();

        let cd = CdRom::open(dir.join("ready.cue")).unwrap();
        let _ = std::fs::remove_dir_all(&dir);

        // TOC packets should list Track 1 at LBA 20 + 150 = 170 (00:02:20) and Track 2 at LBA 26 + 150 = 176 (00:02:26)
        let toc = Cdic::build_toc_packets(&cd);
        assert_eq!(toc.len(), 5);
        assert_eq!(toc[0], [0x01, 0xA0, 0x01, 0x00, 0x00]); // Track 1 audio, CD-i Ready disc_type=0x00 (Green Book Ch. VIII)
        assert_eq!(toc[1], [0x01, 0xA1, 0x02, 0x00, 0x00]);
        assert_eq!(toc[2], [0x01, 0xA2, 0x00, 0x02, 0x32]); // 32 + 150 = 182 frames = 00:02:32
        assert_eq!(toc[3], [0x01, 0x01, 0x00, 0x02, 0x20]); // Track 1 INDEX 01
        assert_eq!(toc[4], [0x01, 0x02, 0x00, 0x02, 0x26]); // Track 2 INDEX 01

        let mut c = Cdic::new();
        // Inside Track 1 pregap (LBA 16): Index 00, countdown = 20 - 16 = 4 frames
        c.curr_lba = 16;
        let q_pregap1 = c.track_q_fields(&cd);
        assert_eq!(q_pregap1[0..6], [0x01, 0x01, 0x00, 0x00, 0x00, 0x04]);

        // Inside Track 2 pregap (LBA 24): Index 00, Track 2, countdown = 2 frames
        c.curr_lba = 24;
        let q_pregap2 = c.track_q_fields(&cd);
        assert_eq!(q_pregap2[0..6], [0x01, 0x02, 0x00, 0x00, 0x00, 0x02]);

        // Track 2 INDEX 01 (LBA 27): Index 01, Track 2, rel = 1 frame
        c.curr_lba = 27;
        let q_t2 = c.track_q_fields(&cd);
        assert_eq!(q_t2[0..6], [0x01, 0x02, 0x01, 0x00, 0x00, 0x01]);
    }

    #[test]
    fn chd_cdi_ready_apprentice_toc_reports_audio_type_and_track1_idx01() {
        let entries = [
            crate::cdrom::parse_chd_track_entry(
                "TRACK:1 TYPE:AUDIO SUBTYPE:NONE FRAMES:81650 PREGAP:69150 PGTYPE:VAUDIO PGSUB:NONE POSTGAP:0\0",
            )
            .unwrap(),
            crate::cdrom::parse_chd_track_entry(
                "TRACK:2 TYPE:AUDIO SUBTYPE:NONE FRAMES:12000 PREGAP:150 PGTYPE:VAUDIO PGSUB:NONE POSTGAP:0\0",
            )
            .unwrap(),
        ];
        let (tracks, total_sectors) = crate::cdrom::build_chd_tracks(&entries);
        assert!(CdRom::is_cdi_ready_layout(&tracks));
        // Once LBA 16 decodes CD-RTOS on a CD-i Ready CHD, detect_disc_type sets disc_type = 0x00.
        let cd = CdRom::from_tracks_for_test(tracks, total_sectors, 0x00);
        let toc = Cdic::build_toc_packets(&cd);
        assert_eq!(toc[0], [0x01, 0xA0, 0x01, 0x00, 0x00]); // Track 1 audio, A0 PSEC = 0x00 (CD-i Ready)
        assert_eq!(toc[3], [0x01, 0x01, 0x15, 0x24, 0x00]); // Track 1 INDEX 01 = 69150 + 150 = 69300 = 15:24:00
    }

    fn music_disc(name: &str, sector: &[u8; 2352]) -> Option<CdRom> {
        let dir = std::env::temp_dir().join(format!("opencdi-{name}-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("m.bin"), sector.repeat(40)).unwrap();
        std::fs::write(dir.join("m.cue"), "FILE \"m.bin\" BINARY\n  TRACK 01 AUDIO\n    INDEX 01 00:00:00\n").unwrap();
        let cd = CdRom::open(dir.join("m.cue")).unwrap();
        let _ = std::fs::remove_dir_all(&dir);
        Some(cd)
    }

    #[test]
    fn a_data_read_on_an_audio_track_delivers_its_sectors() {
        let mut cd = music_disc("cdic-music", &[0x11; 2352]);
        let mut c = Cdic::new();
        c.write_reg(0x00, 0x2A);
        c.write_reg(0x02, 0x0002);
        c.write_reg(0x04, 0x0000);
        c.write_reg(0x3FE, 0xC000);
        c.step_cycles(CD_SECTOR, CD_SECTOR, &mut cd);
        assert_ne!(c.x_buffer & 0x8000, 0);
        assert_eq!(c.audio.total_sectors_decoded, 0);
    }

    #[test]
    fn music_that_starts_like_a_swapped_sync_pattern_is_not_swapped() {
        let mut sector = [0x11; 2352];
        sector[..2].copy_from_slice(&[0xFF, 0x00]);
        let mut cd = music_disc("cdic-swap", &sector);
        let mut c = Cdic::new();
        c.write_reg(0x00, 0x2A);
        c.write_reg(0x02, 0x0002);
        c.write_reg(0x04, 0x0000);
        c.write_reg(0x3FE, 0xC000);
        c.step_cycles(CD_SECTOR, CD_SECTOR, &mut cd);
        assert!(!c.cd_byteswap);
    }

    #[test]
    fn read_mode2_skips_non_mode2_gap_sectors() {
        let dir = std::env::temp_dir().join(format!("opencdi-mode2-skip-nonm2-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();

        let make_hdr = |sec: &mut [u8], lba: u32, mode: u8| {
            let abs = lba + 150;
            let bcd = |v: u32| (((v / 10) << 4) | (v % 10)) as u8;
            sec[0..12].copy_from_slice(&crate::cdrom::CD_SYNC_HEADER);
            sec[12] = bcd(abs / (60 * 75));
            sec[13] = bcd((abs / 75) % 60);
            sec[14] = bcd(abs % 75);
            sec[15] = mode;
        };

        let mut s0 = [0u8; 2352];
        make_hdr(&mut s0, 0, 2);
        for base in [16usize, 20] {
            s0[base] = 0x01;
            s0[base + 1] = 0x00;
            s0[base + 2] = 0x62; // RT + Form 2 + Video
            s0[base + 3] = 0x04;
        }
        s0[24] = 0x11;

        // Sector 1: Genuine Mode 1 gap/pad sector (non-0x55 payload)
        let mut s1 = [0u8; 2352];
        make_hdr(&mut s1, 1, 1);

        let mut s2 = [0u8; 2352];
        make_hdr(&mut s2, 2, 2);
        for base in [16usize, 20] {
            s2[base] = 0x01;
            s2[base + 1] = 0x01;
            s2[base + 2] = 0x64; // RT + Form 2 + Audio
            s2[base + 3] = 0x05;
        }

        let mut bin = Vec::with_capacity(2352 * 3);
        bin.extend_from_slice(&s0);
        bin.extend_from_slice(&s1);
        bin.extend_from_slice(&s2);
        std::fs::write(dir.join("gap.bin"), &bin).unwrap();
        std::fs::write(dir.join("gap.cue"), "FILE \"gap.bin\" BINARY\n  TRACK 01 MODE2/2352\n    INDEX 01 00:00:00\n").unwrap();
        let mut cd = Some(CdRom::open(dir.join("gap.cue")).unwrap());
        let _ = std::fs::remove_dir_all(&dir);

        let mut c = Cdic::new();
        c.file = 0x0100;
        c.channel = 0xFFFF_FFFF;
        c.audio_channel = 1 << 1;
        c.write_reg(0x00, 0x2A);
        c.write_reg(0x02, 0x0002); // MSF 00:02:00 -> LBA 0
        c.write_reg(0x04, 0x0000);
        c.write_reg(0x3FE, 0xC000); // Execute Read Mode 2 (DBUF IRQ4 enabled)

        // Sector 0 (Mode 2 selected): delivered with XBUF + IRQ4
        c.step_cycles(CD_SECTOR, CD_SECTOR, &mut cd);
        assert_ne!(c.read_reg(0x3F6) & 0x8000, 0);
        assert!(!c.irq_pending);

        // Sector 1 (genuine Mode 1 gap): must be skipped without delivering into XBUF/IRQ4 or stopping read
        c.step_cycles(CD_SECTOR, CD_SECTOR, &mut cd);
        assert_eq!(c.x_buffer & 0x8000, 0);
        assert!(!c.irq_pending);
        assert_eq!(c.disc_command, 0x2A);

        // Sector 2 (Mode 2 audio): stream continues cleanly and decodes audio
        c.step_cycles(CD_SECTOR, CD_SECTOR, &mut cd);
        assert_ne!(c.x_buffer & 0x8000, 0);
        assert!(c.irq_pending);
        assert_eq!(c.audio.total_sectors_decoded, 1);
    }

    #[test]
    fn read_mode2_conceals_clonecd_0x55_placeholders_by_stream_cadence() {
        let dir = std::env::temp_dir().join(format!("opencdi-mode2-conceal-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();

        let make_hdr = |sec: &mut [u8], lba: u32, mode: u8| {
            let abs = lba + 150;
            let bcd = |v: u32| (((v / 10) << 4) | (v % 10)) as u8;
            sec[0..12].copy_from_slice(&crate::cdrom::CD_SYNC_HEADER);
            sec[12] = bcd(abs / (60 * 75));
            sec[13] = bcd((abs / 75) % 60);
            sec[14] = bcd(abs % 75);
            sec[15] = mode;
        };
        let make_mode2 = |lba: u32, subhdr: [u8; 4], fill: u8| {
            let mut s = [fill; 2352];
            make_hdr(&mut s, lba, 2);
            s[16..20].copy_from_slice(&subhdr);
            s[20..24].copy_from_slice(&subhdr);
            s
        };
        let make_placeholder = |lba: u32| {
            let mut s = [0x55u8; 2352];
            make_hdr(&mut s, lba, 1);
            s
        };

        // LBA 0: ADPCM Level C stereo audio (coding=0x05 -> 8-sector cadence)
        // LBA 1..6: RL7 video (subheader 01 00 62 04); LBA 5 is a CloneCD 0x55 placeholder (video slot)
        // LBA 7: video; LBA 8: CloneCD 0x55 placeholder on exact +8 audio slot
        let mut bin = Vec::with_capacity(2352 * 9);
        bin.extend_from_slice(&make_mode2(0, [0x01, 0x01, 0x64, 0x05], 0x10));
        for lba in 1..=7 {
            if lba == 5 {
                bin.extend_from_slice(&make_placeholder(lba));
            } else {
                bin.extend_from_slice(&make_mode2(lba, [0x01, 0x00, 0x62, 0x04], 0x22));
            }
        }
        bin.extend_from_slice(&make_placeholder(8));

        std::fs::write(dir.join("tet.bin"), &bin).unwrap();
        std::fs::write(dir.join("tet.cue"), "FILE \"tet.bin\" BINARY\n  TRACK 01 MODE2/2352\n    INDEX 01 00:00:00\n").unwrap();
        let mut cd = Some(CdRom::open(dir.join("tet.cue")).unwrap());
        let _ = std::fs::remove_dir_all(&dir);

        let mut c = Cdic::new();
        c.file = 0x0100;
        c.channel = 0xFFFF_FFFF;
        c.audio_channel = 1 << 1;
        c.write_reg(0x00, 0x2A);
        c.write_reg(0x02, 0x0002); // LBA 0
        c.write_reg(0x04, 0x0000);
        c.write_reg(0x3FE, 0xC000);

        // Advance LBA 0..4 (1 audio + 4 video)
        for _ in 0..5 {
            c.step_cycles(CD_SECTOR, CD_SECTOR, &mut cd);
            let _ = c.read_reg(0x3F6);
        }
        assert_eq!(c.audio.total_sectors_decoded, 1);

        // LBA 5: CloneCD 0x55 on a video slot must be concealed as Mode 2 video with zeroed payload
        c.step_cycles(CD_SECTOR, CD_SECTOR, &mut cd);
        assert_ne!(c.x_buffer & 0x8000, 0);
        assert!(c.irq_pending);
        assert_eq!(c.audio.total_sectors_decoded, 1);
        let base = ((c.data_buffer & 0x0005) as usize) * 0x0A00;
        assert_eq!(c.ram[base + 3], 2); // Mode 2 header
        assert_eq!(&c.ram[base + 8..base + 12], &[0x01, 0x00, 0x62, 0x04]); // Video subheader
        assert!(c.ram[base + 12..base + 12 + 32].iter().all(|&b| b == 0), "concealed video payload must be zeroed");
        let _ = c.read_reg(0x3F6);

        // LBA 6..7: normal video sectors
        for _ in 0..2 {
            c.step_cycles(CD_SECTOR, CD_SECTOR, &mut cd);
            let _ = c.read_reg(0x3F6);
        }

        // LBA 8: CloneCD 0x55 on exact +8 audio slot must conceal as silent Mode 2 audio
        c.step_cycles(CD_SECTOR, CD_SECTOR, &mut cd);
        assert_ne!(c.x_buffer & 0x8000, 0);
        assert_eq!(c.audio.total_sectors_decoded, 2);
        assert_eq!(c.disc_command, 0x2A);
    }

    #[test]
    fn init_disc_read_waits_full_sector_period_before_first_sector_irq() {
        let dir = std::env::temp_dir().join(format!("opencdi-init-sector-timing-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();

        let mut sec = [0u8; 2352];
        sec[0..12].copy_from_slice(&crate::cdrom::CD_SYNC_HEADER);
        sec[12] = 0x00;
        sec[13] = 0x02;
        sec[14] = 0x00;
        sec[15] = 2;
        // Mode 2 Form 1 + EOF (0x80)
        sec[16..20].copy_from_slice(&[0x00, 0x00, 0x89, 0x00]);
        sec[20..24].copy_from_slice(&[0x00, 0x00, 0x89, 0x00]);

        std::fs::write(dir.join("single.bin"), &sec).unwrap();
        std::fs::write(dir.join("single.cue"), "FILE \"single.bin\" BINARY\n  TRACK 01 MODE2/2352\n    INDEX 01 00:00:00\n").unwrap();
        let mut cd = Some(CdRom::open(dir.join("single.cue")).unwrap());
        let _ = std::fs::remove_dir_all(&dir);

        let mut c = Cdic::new();
        c.file = 0;
        c.channel = 0xFFFF_FFFF;
        c.write_reg(0x00, 0x2A); // Read Mode 2
        c.write_reg(0x02, 0x0002); // 00:02:00 (LBA 0)
        c.write_reg(0x04, 0x0000);
        c.write_reg(0x3FE, 0xC000); // Execute Read Mode 2 (DBUF IRQ4 enabled)

        // Freshly started disc read must wait a full 1x sector period before firing IRQ4
        c.step_cycles(CD_SECTOR - 1, CD_SECTOR, &mut cd);
        assert!(!c.irq_pending, "first sector IRQ4 fired prematurely before 1x sector period");
        assert_eq!(c.x_buffer & 0x8000, 0);

        c.step_cycles(1, CD_SECTOR, &mut cd);
        assert!(c.irq_pending, "first sector IRQ4 did not assert after full 1x sector period");
        assert_ne!(c.x_buffer & 0x8000, 0);
    }
}
