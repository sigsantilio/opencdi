// Mono-IV (CD-i 470/490) board peripherals: CIAP disc and audio interface, IKAT system controller, 32 KB NVRAM.
pub mod ciap;
pub mod ikat;
pub mod nvram;

use std::collections::HashSet;

use crate::bus::CdiBus;
use crate::mcd212::CURCNT_EN;

/// Most distinct unmodelled accesses each device reports before it only counts them.
pub const LOUD_LIMIT: usize = 64;

/// Reports each unmodelled register or address once on stderr, up to `LOUD_LIMIT` keys.
#[derive(Debug, Default, Clone)]
pub struct Loud {
    seen: HashSet<u32>,
    pub count: u64,
}

impl Loud {
    /// Counts the access; true when it should be printed (first time for this key, below the limit).
    pub fn first(&mut self, key: u32) -> bool {
        self.count += 1;
        self.seen.len() < LOUD_LIMIT && self.seen.insert(key)
    }
}

/// The peripherals that exist only on the Mono-IV board.
#[derive(Default)]
pub struct Mono4 {
    pub ciap: ciap::Ciap,
    pub ikat: ikat::Ikat,
    pub nvram: nvram::Nvram32,
    pub unmapped: Loud,
    pub unmapped_w: Loud,
}

impl Mono4 {
    /// Power-on state of the chips; NVRAM keeps its contents.
    pub fn reset(&mut self) {
        self.ciap.reset();
        self.ikat.reset();
    }
}

opencdi::impl_state!(Mono4 { ciap, ikat, nvram } skip { unmapped, unmapped_w });

/// Presses Play in the player's shell once its pointer has been on screen for three seconds, called once a frame; true on the frame of the press.
pub fn press_play(bus: &mut CdiBus, ready: &mut u32) -> bool {
    const PLAY: (i32, i32) = (628, 368);
    let cursor = bus.mcd212.cursor_control & CURCNT_EN != 0;
    let Some(m4) = bus.mono4.as_deref_mut() else { return false };
    let shell_waits = cursor && m4.ikat.pointer_enabled();
    if *ready >= 240 || (*ready < 150 && !shell_waits) {
        return false;
    }
    *ready += 1;
    match *ready {
        1 | 170 => m4.ikat.update_pointer(PLAY.0, PLAY.1, 0),
        150 => m4.ikat.update_pointer(PLAY.0, PLAY.1, 4),
        _ => {}
    }
    *ready == 150
}

#[cfg(test)]
mod press_play_tests {
    use super::*;

    #[test]
    fn play_is_pressed_once_after_the_shell_pointer_has_been_shown() {
        let mut bus = CdiBus::new();
        bus.mono4 = Some(Box::default());
        let mut ready = 0;
        for _ in 0..300 {
            assert!(!press_play(&mut bus, &mut ready));
        }
        assert_eq!(ready, 0);
        bus.mcd212.cursor_control |= CURCNT_EN;
        bus.mono4.as_deref_mut().unwrap().ikat.imr |= 8;
        let presses: Vec<u32> = (1..1000).filter(|_| press_play(&mut bus, &mut ready)).collect();
        assert_eq!(presses, [150]);
    }
}
