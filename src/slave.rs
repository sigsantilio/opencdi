use log::{info, trace};
use crate::mcd212::VideoMode;

#[derive(Clone, Copy)]
pub struct SlaveChannel {
    pub out_buf: [u8; 8],
    pub out_count: usize,
    pub out_index: usize,
    pub out_cmd: u8,

    pub in_buf: [u8; 18],
    pub in_count: usize,
    pub in_index: usize,

    // Pacchetto CH0 in attesa di promozione (arrivato durante una lettura in corso)
    pub pending_buf: [u8; 8],
    pub pending_count: usize,
    pub pending_cmd: u8,
}

impl Default for SlaveChannel {
    fn default() -> Self {
        Self {
            out_buf: [0; 8],
            out_count: 0,
            out_index: 0,
            out_cmd: 0,
            in_buf: [0; 18],
            in_count: 0,
            in_index: 0,
            pending_buf: [0; 8],
            pending_count: 0,
            pending_cmd: 0,
        }
    }
}

const ATTENUATION_TABLE: [u8; 46] = [
    0xff, 0xe4, 0xcb, 0xb5, 0xa2, 0x90, 0x80, 0x72,
    0x66, 0x5b, 0x51, 0x48, 0x40, 0x39, 0x33, 0x2e,
    0x29, 0x24, 0x20, 0x1d, 0x1a, 0x17, 0x14, 0x12,
    0x10, 0x0e, 0x0d, 0x0b, 0x0a, 0x09, 0x08, 0x07,
    0x06, 0x06, 0x05, 0x05, 0x04, 0x04, 0x03, 0x03,
    0x03, 0x02, 0x02, 0x02, 0x02, 0x01,
];

// Drive status once the tray has been open and there is no disc; the player's own screen ignores 0 there.
const NO_DISC: u8 = 0x03;

pub struct SlaveHle {
    pub channels: [SlaveChannel; 4],
    pub attenuation: [u8; 4],

    // Mouse coordinates (0..767, 0..559)
    pub device_mouse_x: i32,
    pub device_mouse_y: i32,
    pub device_mouse_updated: bool,
    pub mouse_btn: u8,

    pub center_x: i32,
    pub center_y: i32,

    // Previous input values to detect changes
    pub input_mouse_x: i32,
    pub input_mouse_y: i32,
    pub input_mouse_btn: u8,

    pub irq_pending: bool,
    // Reply interrupt raised at the next scanline tick, so it never lands inside the command write sequence.
    pub irq_deferred: bool,
    pub has_disc: bool,
    pub disc_kind: u8, // Ready status: 1 music, 2 CD-i, 4 bridge disc
    pub disc_state: u8,
    pub tray_open: bool,
    pub disc_timer: u32,
    pub xbus_interrupt_enable: bool,
    pub video_mode: VideoMode,
    pub debug_log: bool,
    pub stream_counter: u32,
    // Set by the channel 2 reset command, cleared by the machine when it resets the player
    pub reset_request: bool,
}

impl SlaveHle {
    pub fn new() -> Self {
        Self {
            channels: [SlaveChannel::default(); 4],
            attenuation: [0xFF, 0, 0xFF, 0],

            device_mouse_x: 384,
            device_mouse_y: 280,
            center_x: 384,
            center_y: 280,
            device_mouse_updated: false,
            mouse_btn: 0,

            input_mouse_x: -1,
            input_mouse_y: -1,
            input_mouse_btn: 0,

            irq_pending: false,
            irq_deferred: false,
            has_disc: false,
            disc_kind: 0x02,
            disc_state: 0x00,
            tray_open: false,
            disc_timer: 0,
            xbus_interrupt_enable: false,
            video_mode: VideoMode::Pal,
            debug_log: false,
            stream_counter: 0,
            reset_request: false,
        }
    }

    pub fn reset(&mut self) {
        for ch in &mut self.channels {
            *ch = SlaveChannel::default();
        }
        self.device_mouse_x = 384;
        self.device_mouse_y = 280;
        self.center_x = 384;
        self.center_y = 280;
        self.input_mouse_btn = 0;
        self.input_mouse_x = -1;
        self.input_mouse_y = -1;
        self.irq_pending = false;
        self.irq_deferred = false;
        self.reset_request = false;
        self.disc_timer = 0;
        // A reset does not move the tray; a disc in a closed one spins up again.
        self.disc_state = if self.tray_open { NO_DISC } else if self.has_disc { 0x41 } else { 0x00 };
    }

    pub fn set_disc_inserted(&mut self, inserted: bool, disc_kind: u8) {
        self.has_disc = inserted;
        self.disc_kind = disc_kind;
        self.disc_timer = 0;
        self.disc_state = if inserted { 0x41 } else { NO_DISC };
        self.tray_open = !inserted;
        info!("Slave: set_disc_inserted({}, kind={}) -> state 0x{:02X}, pushing to Ch3 with IRQ2", inserted, disc_kind, self.disc_state);
        self.report_drive();
    }

    // Drive status: the disc kind, then 0x11 with the tray open or 0x15 with it closed.
    pub fn report_drive(&mut self) {
        self.prepare_readback(3, &[0xB0, 0x00, self.disc_state, if self.tray_open { 0x11 } else { 0x15 }], 0xB0, true);
    }

    pub fn notify_disc_swapped(&mut self, disc_kind: u8) {
        self.has_disc = true;
        self.disc_kind = disc_kind;
        self.disc_timer = 0;
        (self.disc_state, self.tray_open) = (NO_DISC, true);
        info!("Slave: notify_disc_swapped (kind={}) -> sending tray open (0x03) then spinup (0x41 -> ready)", disc_kind);
        self.report_drive();
        (self.disc_state, self.tray_open) = (0x41, false);
    }

    pub fn tick(&mut self, cycles: u32) {
        if self.irq_deferred {
            self.irq_deferred = false;
            self.irq_pending = true;
        }
        if self.has_disc && self.disc_state == 0x41 {
            self.disc_timer += cycles;
            if self.disc_timer >= 4_500_000 {
                // Kind 4 starts the cartridge's Video CD check, kind 1 the shell's music player.
                self.disc_state = self.disc_kind;
                let state = self.disc_state;
                info!("Slave: disc TOC ready (0x41 -> 0x{:02X}) -> pushing status packet to Ch3 with IRQ2", state);
                self.report_drive();
            }
        }
    }

    #[inline]
    fn channel_has_pending_irq(ch: &SlaveChannel) -> bool {
        ch.out_count > 0 && ch.out_index == 0 && ch.out_cmd != 0xF6
    }

    pub fn read(&mut self, offset: u32) -> u16 {
        let ch_idx = ((offset >> 1) & 3) as usize;
        if self.channels[ch_idx].out_count > 0 {
            let val = self.channels[ch_idx].out_buf[self.channels[ch_idx].out_index];
            let was_first_byte = self.channels[ch_idx].out_index == 0;
            let was_irq_channel = self.channels[ch_idx].out_cmd != 0xF6;

            let ch = &mut self.channels[ch_idx];
            ch.out_index += 1;
            ch.out_count -= 1;

            if self.debug_log && ch_idx == 0 {
                println!("[SLAVE R CH0] val=0x{:02X} (left={})", val, ch.out_count);
            }

            if was_first_byte && was_irq_channel {
                // Only drop IRQ2 when no other channel still holds an unread IRQ-bearing reply.
                // Synchronous polled reads (e.g. 0xF6 NTSC/PAL on Ch2) must never clear another channel's IRQ.
                self.irq_pending = self.channels.iter().any(Self::channel_has_pending_irq);
            }

            let ch = &mut self.channels[ch_idx];
            if ch.out_count == 0 {
                ch.out_index = 0;
                ch.out_cmd = 0;
                // Fine lettura CH0: promuovi il pacchetto in attesa (se presente)
                if ch_idx == 0 && ch.pending_count > 0 {
                    ch.out_index = 0;
                    ch.out_count = ch.pending_count;
                    ch.out_cmd = ch.pending_cmd;
                    ch.out_buf[..ch.pending_count].copy_from_slice(&ch.pending_buf[..ch.pending_count]);
                    ch.pending_count = 0;
                    ch.pending_cmd = 0;
                    ch.pending_buf = [0; 8];
                    self.irq_pending = true;
                }
            }

            return (val as u16) | ((val as u16) << 8);
        }

        0x00FF
    }

    pub fn write(&mut self, offset: u32, data: u16) {
        let ch_idx = ((offset >> 1) & 3) as usize;
        let byte_val = ((data >> 8) | (data & 0xFF)) as u8;
        if self.debug_log && ch_idx == 0 {
            println!("[SLAVE W CH0] byte=0x{:02X}", byte_val);
        }
        trace!("SLAVE WRITE ch{} (offset 0x{:X}) = 0x{:02X} (raw 0x{:04X})", ch_idx, offset, byte_val, data);

        match ch_idx {
            0 => {
                // Channel 0: Mouse
                let ch = &mut self.channels[0];
                if ch.in_index < ch.in_buf.len() {
                    ch.in_buf[ch.in_index] = byte_val;
                    ch.in_index += 1;
                }
                if ch.in_buf[0] >= 0xC0 {
                    if ch.in_index == 1 {
                        ch.in_count = 3;
                    } else if ch.in_count == 3 && ch.in_index == ch.in_count {
                        // Pacchetto completo (3 byte): decodifica ora, come MAME set_mouse_position()
                        self.device_mouse_x = (((ch.in_buf[1] & 0x70) as i32) << 3) | ((ch.in_buf[2] & 0x7F) as i32);
                        self.device_mouse_y = (((ch.in_buf[1] & 0x0F) as i32) << 6) | ((ch.in_buf[0] & 0x3F) as i32);
                        self.input_mouse_x = -1;
                        self.input_mouse_y = -1;
                        self.device_mouse_updated = true;
                        if self.debug_log {
                            println!(
                                "[SLAVE CH0 WARP] bytes=0x{:02X} 0x{:02X} 0x{:02X} -> device ({}, {})",
                                ch.in_buf[0], ch.in_buf[1], ch.in_buf[2], self.device_mouse_x, self.device_mouse_y
                            );
                        }
                        ch.in_buf = [0; 18];
                        ch.in_index = 0;
                        ch.in_count = 0;
                    }
                } else {
                    ch.in_index = 0;
                    ch.in_count = 0;
                }
            }
            1 => {
                // Channel 1: Front Panel LCD
                let ch = &mut self.channels[1];
                if ch.in_index == 0 && byte_val != 0xF0 {
                    return;
                }
                if ch.in_index < ch.in_buf.len() {
                    ch.in_buf[ch.in_index] = byte_val;
                    ch.in_index += 1;
                }
                if ch.in_index == 1 {
                    if byte_val == 0xF0 {
                        ch.in_count = 17;
                    } else {
                        ch.in_index = 0;
                        ch.in_count = 0;
                    }
                } else if ch.in_index == ch.in_count {
                    ch.in_index = 0;
                    ch.in_count = 0;
                }
            }
            2 => {
                // Channel 2: Audio Volume / Attenuation
                let ch = &mut self.channels[2];
                if ch.in_index < ch.in_buf.len() {
                    ch.in_buf[ch.in_index] = byte_val;
                    ch.in_index += 1;
                }
                if ch.in_index == 1 {
                    match byte_val {
                        0x82 | 0x83 => {
                            ch.in_index = 0;
                            ch.in_count = 0;
                        }
                        // Open the tray; close it and spin the disc up again if there is one.
                        0x89 => {
                            (ch.in_index, ch.in_count) = (0, 0);
                            (self.disc_state, self.tray_open) = (NO_DISC, true);
                            self.report_drive();
                        }
                        0x92 => {
                            (ch.in_index, ch.in_count) = (0, 0);
                            (self.disc_state, self.disc_timer, self.tray_open) = (if self.has_disc { 0x41 } else { NO_DISC }, 0, false);
                            self.report_drive();
                        }
                        0x8A => {
                            // Reset player: the slave pulls the system reset line; the machine acts on it after this access
                            ch.in_index = 0;
                            ch.in_count = 0;
                            self.reset_request = true;
                        }
                        0xC0..=0xCF => {
                            ch.in_count = 5;
                        }
                        // Includes 0xF0 (front panel write position): its display bytes arrive on channel 1
                        _ => {
                            ch.in_index = 0;
                            ch.in_count = 0;
                        }
                    }
                } else if ch.in_index == ch.in_count {
                    if (ch.in_buf[0] & 0xF0) == 0xC0 {
                        // cdapdriv encodes the 4 mute flags (bit 7 of LL, LR, RR, RL) into bits 3..0
                        // of the 0xC0..0xCF command byte and masks the 4 payload bytes with 0x7F.
                        let mute_mask = ch.in_buf[0] & 0x0F;
                        for i in 0..4 {
                            let muted = (mute_mask & (1 << (3 - i))) != 0;
                            let idx = (ch.in_buf[i + 1] & 0x7F) as usize;
                            self.attenuation[i] = if muted || idx >= ATTENUATION_TABLE.len() {
                                0
                            } else {
                                ATTENUATION_TABLE[idx]
                            };
                        }
                    }
                    ch.in_index = 0;
                    ch.in_count = 0;
                }
            }
            3 => {
                // Channel 3: CD / System
                let ch = &mut self.channels[3];
                if ch.in_index < ch.in_buf.len() {
                    ch.in_buf[ch.in_index] = byte_val;
                    ch.in_index += 1;
                }
                if ch.in_index == 1 {
                    match byte_val {
                        0x80 | 0x81 | 0xB0 | 0xB1 => {
                            ch.in_count = 4;
                        }
                        0xF0 => {
                            info!("Slave CMD 0xF0: Request Slave Revision");
                            self.prepare_readback(2, &[0xF0, 0x32, 0x31], 0xF0, true);
                            self.channels[3].in_index = 0;
                            self.channels[3].in_count = 0;
                        }
                        0xF3 => {
                            info!("Slave CMD 0xF3: Request Pointer Type");
                            self.prepare_readback(2, &[0xF3, 0x01], 0xF3, true);
                            self.channels[3].in_index = 0;
                            self.channels[3].in_count = 0;
                        }
                        0xF4 => {
                            info!("Slave CMD 0xF4: Request Test Plug Status");
                            self.prepare_readback(2, &[0xF4, 0x00], 0xF4, true);
                            self.channels[3].in_index = 0;
                            self.channels[3].in_count = 0;
                        }
                        0xF6 => {
                            // Authentic CD-i Slave 68HC05 response: 0x01 for NTSC (525 lines), 0x02 for PAL (625 lines)
                            let val = match self.video_mode {
                                VideoMode::Pal => 0x02,
                                VideoMode::Ntsc => 0x01,
                            };
                            trace!("Slave CMD 0xF6: Request NTSC/PAL Status -> 0x{:02X} ({:?})", val, self.video_mode);
                            // Polled synchronously by CPU; do NOT assert IRQ2
                            self.prepare_readback(2, &[0xF6, val], 0xF6, false);
                            self.channels[3].in_index = 0;
                            self.channels[3].in_count = 0;
                        }
                        0xF7 => {
                            info!("Slave CMD 0xF7: Arm Developer Mode");
                            self.channels[3].in_index = 0;
                            self.channels[3].in_count = 0;
                        }
                        0xFA => {
                            info!("Slave CMD 0xFA: Enable X-Bus Interrupts");
                            self.xbus_interrupt_enable = true;
                            self.channels[3].in_index = 0;
                            self.channels[3].in_count = 0;
                        }
                        _ => {
                            self.channels[3].in_index = 0;
                            self.channels[3].in_count = 0;
                        }
                    }
                } else if ch.in_index == ch.in_count {
                    match ch.in_buf[0] {
                        0xB0 => {
                            let disc_byte = self.disc_state;
                            info!("Slave CMD 0xB0 completed: Request Disc Status (has_disc={}) -> byte=0x{:02X}", self.has_disc, disc_byte);
                            self.report_drive();
                        }
                        0xB1 => {
                            self.prepare_readback(3, &[0xB1, 0x00, 0x00, 0x00], 0xB1, true);
                        }
                        _ => {}
                    }
                    self.channels[3].in_index = 0;
                    self.channels[3].in_count = 0;
                }
            }
            _ => {}
        }
    }

    pub fn prepare_readback(&mut self, ch_idx: usize, data: &[u8], cmd: u8, assert_irq: bool) {
        let ch = &mut self.channels[ch_idx];
        if ch_idx == 0 {
            let in_flight_read = ch.out_index > 0 && ch.out_count > 0;
            let old_has_btn = ch.out_count > 0 && (ch.out_buf[0] & 0x38) != 0x08;
            let new_has_btn = (data[0] & 0x38) != 0x08;

            // Se una lettura è ATTIVAMENTE in corso (out_index > 0), non sovrascrivere out_buf
            // per evitare di corrompere la lettura multi-byte in transito.
            // Oppure, se out_buf contiene già un click (old_has_btn) non ancora letto (out_index == 0)
            // e il nuovo pacchetto è un rilascio (!new_has_btn), accoda il rilascio in pending_buf
            // per non cancellare il click prima che la CPU lo legga.
            if in_flight_read || (old_has_btn && !new_has_btn) {
                let pending_has_btn = ch.pending_count > 0 && (ch.pending_buf[0] & 0x38) != 0x08;

                if !pending_has_btn || new_has_btn {
                    ch.pending_count = data.len().min(ch.pending_buf.len());
                    ch.pending_cmd = cmd;
                    for (i, &b) in data.iter().take(ch.pending_count).enumerate() {
                        ch.pending_buf[i] = b;
                    }
                } else {
                    // Preserva il bottone già in attesa in pending_buf, aggiornando solo le coordinate di puntamento
                    ch.pending_buf[0] = (ch.pending_buf[0] & 0x38) | (data[0] & !0x38);
                    ch.pending_buf[1] = data[1];
                    ch.pending_buf[2] = data[2];
                    ch.pending_buf[3] = data[3];
                }
                if !in_flight_read && assert_irq {
                    self.irq_pending = true;
                }
                return;
            }
        }
        ch.out_index = 0;
        ch.out_count = data.len().min(ch.out_buf.len());
        ch.out_cmd = cmd;
        for (i, &b) in data.iter().take(ch.out_count).enumerate() {
            ch.out_buf[i] = b;
        }
        if ch_idx == 0 {
            ch.pending_count = 0;
            ch.pending_cmd = 0;
        }
        if assert_irq {
            if ch_idx == 0 {
                self.irq_pending = true;
            } else {
                self.irq_deferred = true;
            }
        }
    }

    pub fn update_mouse(&mut self, x: i32, y: i32, btn: u8) {
        if x == self.input_mouse_x && y == self.input_mouse_y && btn == self.input_mouse_btn {
            return;
        }

        self.input_mouse_btn = btn;

        let mut button_bits = 0x01u8;
        if (btn & 1) != 0 { button_bits |= 0x02; }
        if (btn & 2) != 0 { button_bits |= 0x04; }
        if (btn & 4) != 0 { button_bits |= 0x06; }
        let b = button_bits << 3;

        self.device_mouse_x = x.clamp(0, 767);
        self.device_mouse_y = y.clamp(0, 559);

        self.input_mouse_x = x;
        self.input_mouse_y = y;

        let b0 = (((self.device_mouse_x & 0x380) >> 7) as u8) | b;
        let b1 = (self.device_mouse_x & 0x7F) as u8;
        let b2 = ((self.device_mouse_y & 0x380) >> 7) as u8;
        let b3 = (self.device_mouse_y & 0x7F) as u8;

        self.prepare_readback(0, &[b0, b1, b2, b3], 0xF7, true);
    }

    /// Drops any unread CH0 pointer packet left over from BIOS shell auto-boot before the disc opens `/ptr`,
    /// without disturbing an active multi-byte read (`out_index > 0`) or pending replies on CH1..CH3.
    pub fn clear_unread_pointer_click(&mut self) {
        let ch = &mut self.channels[0];
        if ch.out_index == 0 {
            ch.out_count = 0;
            ch.out_cmd = 0;
            ch.pending_count = 0;
            ch.pending_cmd = 0;
            ch.pending_buf = [0; 8];
            self.input_mouse_btn = 0;
            self.irq_pending = self.channels.iter().any(Self::channel_has_pending_irq);
        }
    }
}

opencdi::impl_state!(SlaveChannel {
    out_buf, out_count, out_index, out_cmd, in_buf, in_count, in_index, pending_buf, pending_count, pending_cmd,
} skip {});

opencdi::impl_state!(SlaveHle {
    channels, attenuation, device_mouse_x, device_mouse_y, device_mouse_updated, mouse_btn, center_x, center_y,
    input_mouse_x, input_mouse_y, input_mouse_btn,
    irq_pending, irq_deferred, has_disc, disc_kind, disc_state, disc_timer, tray_open, xbus_interrupt_enable, video_mode, stream_counter, reset_request,
} skip {
    debug_log,
});

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn disc_ready_status_carries_the_disc_kind() {
        for ready in [0x01, 0x02, 0x04] {
            let mut s = SlaveHle::new();
            s.set_disc_inserted(true, ready);
            s.tick(4_500_000);
            assert_eq!(s.disc_state, ready);
            assert_eq!(&s.channels[3].out_buf[..4], &[0xB0, 0x00, ready, 0x15]);
        }
    }

    #[test]
    fn a_removed_disc_reports_its_own_status_until_the_next_one_is_ready() {
        let mut s = SlaveHle::new();
        assert_eq!(s.disc_state, 0x00, "a player started without a disc");
        s.set_disc_inserted(false, 0x02);
        assert_eq!(&s.channels[3].out_buf[..4], &[0xB0, 0x00, 0x03, 0x11]);
        s.notify_disc_swapped(0x01);
        assert_eq!(&s.channels[3].out_buf[..4], &[0xB0, 0x00, 0x03, 0x11]);
        s.tick(4_500_000);
        assert_eq!(&s.channels[3].out_buf[..4], &[0xB0, 0x00, 0x01, 0x15]);
    }

    #[test]
    fn open_and_close_report_the_tray() {
        let mut s = SlaveHle::new();
        s.set_disc_inserted(true, 0x02);
        s.tick(4_500_000);
        s.write(4, 0x89);
        s.tick(4_500_000);
        assert_eq!(&s.channels[3].out_buf[..4], &[0xB0, 0x00, 0x03, 0x11]);
        s.write(4, 0x92);
        s.tick(4_500_000);
        assert_eq!(&s.channels[3].out_buf[..4], &[0xB0, 0x00, 0x02, 0x15]);
    }

    #[test]
    fn a_reset_leaves_the_tray_as_it_is() {
        let mut bus = crate::bus::CdiBus::new();
        bus.reset_system();
        assert_eq!(&bus.slave.channels[3].out_buf[..4], &[0xB0, 0x00, 0x00, 0x15], "empty and closed");
        bus.slave.write(4, 0x89);
        bus.reset_system();
        assert_eq!(&bus.slave.channels[3].out_buf[..4], &[0xB0, 0x00, 0x03, 0x11], "empty and open");

        let mut s = SlaveHle::new();
        s.set_disc_inserted(true, 0x02);
        s.write(4, 0x89);
        s.reset();
        s.tick(4_500_000);
        assert_eq!((s.disc_state, s.tray_open), (0x03, true), "a disc in an open tray does not spin up");
        s.write(4, 0x92);
        s.reset();
        s.tick(4_500_000);
        assert_eq!((s.disc_state, s.tray_open), (0x02, false));
    }

    #[test]
    fn ch0_mouse_protocol_and_immediate_irq() {
        let mut s = SlaveHle::new();
        s.update_mouse(300, 280, 0);
        assert!(s.irq_pending, "ch0 mouse packet must raise IRQ2 immediately without waiting for tick()");

        let read_byte = |slave: &mut SlaveHle| (slave.read(0) & 0xFF) as u8;
        let expected_hdr = (((300 & 0x380) >> 7) as u8) | (0x01 << 3);
        assert_eq!(read_byte(&mut s), expected_hdr);
        assert!(!s.irq_pending, "reading first byte clears irq_pending");

        // Update mid-transfer stages in pending_buf without corrupting remaining bytes.
        s.update_mouse(340, 280, 0);
        assert!(!s.irq_pending);
        assert_eq!(read_byte(&mut s), (300 & 0x7F) as u8);
        assert_eq!(read_byte(&mut s), ((280 & 0x380) >> 7) as u8);
        assert_eq!(read_byte(&mut s), (280 & 0x7F) as u8);
        assert!(s.irq_pending, "promoting staged packet at end of read reasserts irq_pending");
        assert_eq!(read_byte(&mut s), (((340 & 0x380) >> 7) as u8) | (0x01 << 3));
        assert_eq!(read_byte(&mut s), (340 & 0x7F) as u8);
        let _ = read_byte(&mut s);
        let _ = read_byte(&mut s);

        // Quick click (press then release before CPU reads byte 0) preserves both packets in order.
        s.update_mouse(400, 250, 1);
        s.update_mouse(400, 250, 0);
        assert!(s.irq_pending);
        let b0_down = read_byte(&mut s);
        assert_ne!(b0_down & 0x38, 0x08, "first packet must retain button press");
        for _ in 0..3 { let _ = read_byte(&mut s); }
        assert!(s.irq_pending, "release packet promoted with IRQ");
        let b0_up = read_byte(&mut s);
        assert_eq!(b0_up & 0x38, 0x08, "second packet must deliver button release");
    }

    #[test]
    fn ch2_attenuation_honors_mute_bits_in_command_nibble() {
        let mut s = SlaveHle::new();
        let send = |slave: &mut SlaveHle, pkt: [u8; 5]| {
            for b in pkt {
                slave.write(4, b as u16);
            }
        };

        // SS_Atten(0x00800080) -> LL=0dB, LR=mute, RR=0dB, RL=mute -> cmd=0xC5, payload=[0,0,0,0]
        send(&mut s, [0xC5, 0x00, 0x00, 0x00, 0x00]);
        assert_eq!(s.attenuation, [0xFF, 0, 0xFF, 0]);

        // SS_Atten(0x01800180) -> LL=-1dB (0xE4), LR=mute, RR=-1dB (0xE4), RL=mute
        send(&mut s, [0xC5, 0x01, 0x00, 0x01, 0x00]);
        assert_eq!(s.attenuation, [0xE4, 0, 0xE4, 0]);

        // SS_Atten(0x80808080) -> all 4 paths muted -> cmd=0xCF, payload=[0,0,0,0]
        send(&mut s, [0xCF, 0x00, 0x00, 0x00, 0x00]);
        assert_eq!(s.attenuation, [0, 0, 0, 0]);

        // Unmuted cross-mix -> cmd=0xC0, payload=[0, 6, 0, 6]
        send(&mut s, [0xC0, 0x00, 0x06, 0x00, 0x06]);
        assert_eq!(s.attenuation, [0xFF, 0x80, 0xFF, 0x80]);
    }

    #[test]
    fn ch2_front_panel_command_takes_no_ch2_bytes() {
        let mut s = SlaveHle::new();
        s.write(4, 0xF0);
        for _ in 0..16 {
            s.write(2, 0x20);
        }
        for b in [0xC5, 0x01, 0x00, 0x01, 0x00] {
            s.write(4, b);
        }
        assert_eq!(s.attenuation, [0xE4, 0, 0xE4, 0]);
    }

    #[test]
    fn synchronous_ch2_poll_and_ch3_read_preserve_pending_ch0_pointer_irq() {
        let mut s = SlaveHle::new();
        // Queue a CH0 button press packet (raises IRQ2).
        s.update_mouse(320, 240, 1);
        assert!(s.irq_pending);

        // Synchronous polled 0xF6 (NTSC/PAL status) on CH3 -> reply on CH2 without IRQ.
        // Reading CH2 must NOT clear the pending CH0 IRQ2!
        s.write(6, 0xF6);
        assert_eq!((s.read(4) & 0xFF) as u8, 0xF6);
        assert_eq!((s.read(4) & 0xFF) as u8, 0x02);
        assert!(s.irq_pending, "synchronous Ch2 0xF6 read must preserve unread Ch0 pointer IRQ");

        // Even if a CH3 status reply is also pending and read first, CH0 IRQ2 must stay asserted.
        s.prepare_readback(3, &[0xB0, 0x00, 0x02, 0x15], 0xB0, true);
        assert_eq!((s.read(6) & 0xFF) as u8, 0xB0);
        assert!(s.irq_pending, "reading Ch3 while Ch0 still has an unread packet must keep IRQ2 asserted");

        // Now reading CH0 drains the click and promotes any staged release packet cleanly.
        s.update_mouse(350, 240, 0);
        for _ in 0..4 {
            let _ = s.read(0);
        }
        assert!(s.irq_pending, "staged release packet promoted after Ch0 click drained");
    }

    #[test]
    fn clear_unread_pointer_click_drops_stale_boot_click_but_preserves_inflight_transfer() {
        let mut s = SlaveHle::new();
        // Simulate BIOS shell auto-boot click queued after shell closed /ptr
        s.update_mouse(575, 335, 1);
        assert!(s.irq_pending);
        s.clear_unread_pointer_click();
        assert!(!s.irq_pending);

        // Centering at disc launch must deliver button=0 (no leaked click)
        s.update_mouse(384, 280, 0);
        assert!(s.irq_pending);
        let b0 = (s.read(0) & 0xFF) as u8;
        assert_eq!(b0 & 0x38, 0x08, "disc launch pointer must have button released");
        for _ in 0..3 { let _ = s.read(0); }

        // Mid-transfer read (`out_index > 0`) must NOT be truncated by clear_unread_pointer_click
        s.update_mouse(400, 250, 1);
        let first = (s.read(0) & 0xFF) as u8;
        assert_ne!(first & 0x38, 0x08);
        s.clear_unread_pointer_click();
        assert_eq!(s.channels[0].out_index, 1);
        assert_eq!(s.channels[0].out_count, 3);
        for _ in 0..3 { let _ = s.read(0); }

        // Pending CH3 IRQ must be preserved when clearing CH0
        s.update_mouse(575, 335, 1);
        s.prepare_readback(3, &[0xB0, 0x00, 0x02, 0x15], 0xB0, true);
        s.clear_unread_pointer_click();
        assert!(s.irq_pending, "CH3 pending IRQ must survive CH0 clear");
    }
}
