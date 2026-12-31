// Address map of the Mono-I board as the OpenCDI bus models it (src/bus.rs).
pub const PLANE_A: u32 = 0x00_0000;
pub const PLANE_B: u32 = 0x20_0000;
pub const BANK_SIZE: u32 = 0x8_0000;
pub const ROM_BASE: u32 = 0x40_0000;
pub const ROM_SIZE: usize = 0x8_0000;
pub const NVRAM_BASE: u32 = 0x32_0000;
pub const NVRAM_LOGICAL_SIZE: u32 = 0x1FF8;
// First byte of each bank the colored memory list hands out.
pub const BANK_FIRST_FREE: u32 = 0x500;
// Field program entry words of the display chip, even and odd field.
pub const ICA_EVEN: u32 = 0x400;
pub const ICA_ODD: u32 = 0x404;
// System global area (0x80 bytes) in the unused words between the field program entries and the first free byte.
pub const GLOBALS: u32 = PLANE_A + 0x480;
// Supervisor stack: top of the unused first 0x400 bytes of plane B.
pub const SSP_INIT: u32 = PLANE_B + 0x400;
pub const VECTOR_COUNT: usize = 256;
// A zero word the idle field program points its line program at.
pub const IDLE_PROGRAM: u32 = 0x408;
// Line program of the idle field program: shows the blank line and reloads itself.
pub const IDLE_LINE: u32 = IDLE_PROGRAM + 0x20;
// One run-length coded line of colour 0.
pub const IDLE_PIXELS: u32 = IDLE_PROGRAM + 0x28;
// Line program of a field table without a line table: reloads only itself, the picture address runs on.
pub const HOLD_LINE: u32 = IDLE_PROGRAM + 0x2C;

// System extents per board, as they appear in the memory-area list when the application starts, and the extent the launcher frees at that point.
// 220 board: 0x27A8E0 to 0x27B270 is already free when the application is loaded, so a small module can sit there.
pub fn system_extents(mono4: bool, cart: bool) -> (&'static [(u32, u32)], Option<(u32, u32)>) {
    match (mono4, cart) {
        (false, false) => (&[(0x500, 0x3D00), (0x3F00, 0x4000), (0x7_FFB0, 0x8_0000), (0x27_A0D0, 0x27_A8E0), (0x27_CC60, 0x27_F400), (0x27_F400, 0x27_F900), (0x27_F900, 0x27_F950), (0x27_F950, 0x28_0000)], Some((0x27_B270, 0x27_CC60))),
        (true, false) => (&[(0x500, 0x3D00), (0x3F00, 0x4000), (0x7_E560, 0x7_FDC0), (0x7_FE10, 0x8_0000), (0x20_0500, 0x20_1650), (0x27_AC20, 0x27_B430), (0x27_BDF0, 0x27_F900), (0x27_F900, 0x27_FD00), (0x27_FD20, 0x28_0000)], Some((0x27_B430, 0x27_BDF0))),
        (false, true) => (&[(0x500, 0x3D00), (0x3D00, 0x3F00), (0x3F00, 0x4000), (0x7_FFB0, 0x8_0000), (0xDF_89D0, 0xDF_91E0), (0xDF_CB60, 0xDF_FA00), (0xDF_FA00, 0xE0_0000)], None),
        (true, true) => (&[(0x500, 0x3D00), (0x3D00, 0x3F00), (0x3F00, 0x4000), (0x7_FFB0, 0x8_0000), (0xD0_0000, 0xD0_1150), (0xDF_8CC0, 0xDF_AD50), (0xDF_ADD0, 0xDF_AF40), (0xDF_B4D0, 0xDF_F400), (0xDF_F400, 0xDF_F900), (0xDF_F900, 0xE0_0000)], None),
    }
}

// Top of the stack a title's own interrupt-time routine starts on, in the system's extents (observed: The Apprentice on both boards, Uncover with a cartridge on both; Uncover's routine compares it with the end of its program's stack).
pub fn hook_stack_top(mono4: bool, cart: bool) -> u32 {
    match (mono4, cart) {
        (false, false) => 0x27_F19C,
        (true, false) => 0x27_F34C,
        (false, true) => 0xDF_F33C,
        (true, true) => 0xDF_F19C,
    }
}

// 220 board: the extent that is free once the disc driver was attached again.
pub const REATTACH_HOLE: u32 = 0x27_F900;

// The module directory at start-up: address, bytes, and entries the system's own modules take (F$SetSys 0x3C and 0x40 values).
pub fn module_dir(mono4: bool, cart: bool) -> (u32, u32, u32) {
    match (mono4, cart) {
        (false, false) => (0x27_F400, 0x500, 72),
        (true, false) => (0x27_F900, 0x400, 61),
        (false, true) => (0xDF_FA00, 0x600, 85),
        (true, true) => (0xDF_F400, 0x500, 75),
    }
}

// Bytes the disc file manager keeps for a mounted disc: 0x800 plus the path table.
pub const DISC_BLOCK: u32 = 0x800;

// End of that block; system_extents holds it with a path table of up to 0x10 bytes.
pub fn disc_block_end(mono4: bool, cart: bool) -> u32 {
    match (mono4, cart) {
        (false, false) => 0x27_A8E0,
        (true, false) => 0x27_B430,
        (false, true) => 0xDF_91E0,
        (true, true) => 0xDF_94D0,
    }
}
