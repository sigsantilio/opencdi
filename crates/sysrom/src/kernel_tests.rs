// End-to-end tests: a hand-assembled title program on the m68k core, the stub ROM and a synthetic disc.
use crate::play::Sector;
use crate::host::*;
use crate::kernel::*;
use crate::module;
use crate::testhost::TestHost;
use crate::volume::tests::synthetic;

fn w(v: &mut Vec<u8>, x: u16) {
    v.extend_from_slice(&x.to_be_bytes());
}

fn l(v: &mut Vec<u8>, x: u32) {
    v.extend_from_slice(&x.to_be_bytes());
}

fn moveq_l(v: &mut Vec<u8>, dn: u16, imm: u32) {
    w(v, 0x203C | (dn << 9));
    l(v, imm);
}

fn os9(v: &mut Vec<u8>, call: u16) {
    w(v, 0x4E40);
    w(v, call);
}

fn store_d(v: &mut Vec<u8>, dn: u16, addr: u32) {
    w(v, 0x23C0 | dn);
    l(v, addr);
}

fn store_a(v: &mut Vec<u8>, an: u16, addr: u32) {
    w(v, 0x23C8 | an);
    l(v, addr);
}

fn boot_with(body: &[u8], extra: &[(&str, &[u8])]) -> (TestHost, Kernel) {
    let m = module::build("cdi_t", 0x0101, 0x8001, 0, 0x1000, 0x400, body);
    let mut files: Vec<(&str, &[u8])> = vec![("cdi_t", &m)];
    files.extend_from_slice(extra);
    let img = synthetic("cdi_t", &files);
    let mut h = TestHost::new();
    h.bus.sectors = img.0;
    let k = h.power_on();
    (h, k)
}

#[test]
fn the_application_waits_for_the_boot_trap() {
    let (mut h, _) = boot_with(&[0x60, 0xFE], &[]);
    let mut k = Kernel::new(0);
    k.on_scanline(&mut h);
    assert!(!k.started, "no start before boot has laid out memory");
    k.boot(&mut h);
    k.on_scanline(&mut h);
    assert!(k.started);
}

#[test]
fn application_starts_with_the_documented_registers_and_memory_calls_work() {
    let mut p = Vec::new();
    store_d(&mut p, 0, 0x7000);
    store_d(&mut p, 1, 0x7004);
    store_d(&mut p, 3, 0x7008);
    store_d(&mut p, 5, 0x700C);
    store_d(&mut p, 6, 0x7010);
    store_a(&mut p, 3, 0x7014);
    store_a(&mut p, 5, 0x7018);
    store_a(&mut p, 6, 0x701C);
    moveq_l(&mut p, 0, 0x3E);
    os9(&mut p, 0x28);
    store_d(&mut p, 0, 0x7020);
    store_a(&mut p, 2, 0x7024);
    w(&mut p, 0x60FE);
    let (mut h, mut k) = boot_with(&p, &[]);
    h.run_lines(&mut k, 40);
    let rd = |h: &mut TestHost, a: u32| h.bus.a[a as usize..a as usize + 4].try_into().map(u32::from_be_bytes).unwrap();
    assert_eq!(rd(&mut h, 0x7000), 2);
    assert_eq!(rd(&mut h, 0x7004), 0);
    assert_eq!(rd(&mut h, 0x7008), 3);
    assert_eq!(rd(&mut h, 0x700C), 28);
    assert_eq!(rd(&mut h, 0x7010), 0x1000 + 0x400 + 32);
    let a3 = rd(&mut h, 0x7014);
    assert_eq!(h.bus.b[(a3 - 0x20_0000) as usize..][..2], [0x4A, 0xFC]);
    assert_eq!(rd(&mut h, 0x7018) % 4, 0);
    assert_eq!(rd(&mut h, 0x701C), 0x4000 + 0x8000);
    assert_eq!(rd(&mut h, 0x7020), 0x40);
    // so small an application leaves plane B with more free memory than plane A, so a plain request goes there
    assert_eq!(rd(&mut h, 0x7024), 0x27_CC20);
}

#[test]
fn sleep_returns_after_ticks_and_exit_wakes_wait() {
    let mut p = Vec::new();
    moveq_l(&mut p, 0, 4);
    os9(&mut p, 0x0A);
    store_d(&mut p, 0, 0x7000);
    w(&mut p, 0x303C);
    w(&mut p, 1);
    store_d(&mut p, 0, 0x7004);
    w(&mut p, 0x323C);
    w(&mut p, 7);
    os9(&mut p, 0x06);
    let (mut h, mut k) = boot_with(&p, &[]);
    h.run_lines(&mut k, 100);
    assert_eq!(h.bus.a[0x7004..0x7008], [0, 0, 0, 0], "sleep of 4 ticks must not return within 100 lines");
    h.run_lines(&mut k, 600);
    assert_eq!(h.bus.a[0x7004..0x7008], [0, 0, 0, 1]);
    assert!(matches!(k.procs[2].as_ref().unwrap().state, State::Dead(7)));
    let t = k.procs[2].as_ref().unwrap().state.clone();
    let _ = t;
}

#[test]
fn sleep_in_256ths_of_a_second_returns_at_once_and_bit_31_alone_sleeps_forever() {
    let mut p = Vec::new();
    moveq_l(&mut p, 0, 0x8000_0001);
    os9(&mut p, 0x0A);
    store_d(&mut p, 0, 0x7000);
    w(&mut p, 0x323C);
    w(&mut p, 0);
    store_d(&mut p, 1, 0x7004);
    moveq_l(&mut p, 0, 0x8000_0000);
    os9(&mut p, 0x0A);
    w(&mut p, 0x323C);
    w(&mut p, 1);
    store_d(&mut p, 1, 0x7008);
    let (mut h, mut k) = boot_with(&p, &[]);
    h.run_lines(&mut k, 2000);
    assert_eq!(h.bus.a[0x7000..0x7004], [0, 0, 0, 0]);
    assert_eq!(h.bus.a[0x7008..0x700C], [0, 0, 0, 0], "d0 = 0x80000000 waits for a signal");
}

#[test]
fn modules_link_load_and_unlink_through_the_call_table() {
    let data = module::build("cdi_t_data", 0x0400, 0x8001, 0, 0, 0, &[9; 40]);
    let mut p = Vec::new();
    w(&mut p, 0x41F9);
    l(&mut p, 0x8000);
    os9(&mut p, 0x01);
    store_d(&mut p, 0, 0x7000);
    store_d(&mut p, 1, 0x7004);
    store_a(&mut p, 2, 0x7008);
    w(&mut p, 0x41F9);
    l(&mut p, 0x8000);
    os9(&mut p, 0x00);
    store_d(&mut p, 1, 0x700C);
    w(&mut p, 0x41F9);
    l(&mut p, 0x8010);
    os9(&mut p, 0x00);
    w(&mut p, 0x6500 | 0x02);
    w(&mut p, 0x4E71);
    store_d(&mut p, 1, 0x7010);
    w(&mut p, 0x60FE);
    let (mut h, mut k) = boot_with(&p, &[("cdi_t_data", &data)]);
    for (i, c) in b"cdi_t_data\0".iter().enumerate() {
        h.bus.a[0x8000 + i] = *c;
    }
    for (i, c) in b"nothere\0".iter().enumerate() {
        h.bus.a[0x8010 + i] = *c;
    }
    h.run_lines(&mut k, 3000);
    let rd = |h: &TestHost, a: usize| u32::from_be_bytes(h.bus.a[a..a + 4].try_into().unwrap());
    assert_eq!(rd(&h, 0x7000) & 0xFFFF, 0x0400);
    assert_eq!(rd(&h, 0x7004) & 0xFFFF, 0x8001);
    assert_eq!(rd(&h, 0x700C) & 0xFFFF, 0x8001, "link of a resident module succeeds");
    assert_eq!(rd(&h, 0x7010) & 0xFFFF, 0xDD, "link of a missing name sets E$MNF");
    assert_eq!(k.dir.find("cdi_t_data").map(|i| k.dir.entries[i].links), Some(2));
}

#[test]
fn csd_is_readable_line_by_line_from_nvram() {
    let mut p = Vec::new();
    w(&mut p, 0x41F9);
    l(&mut p, 0x8000);
    moveq_l(&mut p, 0, 1);
    os9(&mut p, 0x84);
    store_d(&mut p, 0, 0x7000);
    // d0 now holds the path; read a line into 0x8100
    w(&mut p, 0x41F9);
    l(&mut p, 0x8100);
    moveq_l(&mut p, 1, 0x100);
    os9(&mut p, 0x8B);
    store_d(&mut p, 1, 0x7004);
    w(&mut p, 0x60FE);
    let (mut h, mut k) = boot_with(&p, &[]);
    for (i, c) in b"/nvr/csd\0".iter().enumerate() {
        h.bus.a[0x8000 + i] = *c;
    }
    h.run_lines(&mut k, 1500);
    let rd = |h: &TestHost, a: usize| u32::from_be_bytes(h.bus.a[a..a + 4].try_into().unwrap());
    assert_eq!(rd(&h, 0x7000) & 0xFFFF, 3, "first path number is 3");
    let n = rd(&h, 0x7004) as usize;
    assert_eq!(&h.bus.a[0x8100..0x8100 + n], b"0:sys:RV=\"1.1\":\r");
}

#[test]
fn video_interrupt_pulses_line_event_and_wakes_a_waiter() {
    let mut p = Vec::new();
    w(&mut p, 0x41F9);
    l(&mut p, 0x8000);
    w(&mut p, 0x323C);
    w(&mut p, 0);
    os9(&mut p, 0x53);
    w(&mut p, 0x2F00 | 0x00);
    p.truncate(p.len() - 2);
    store_d(&mut p, 0, 0x7000);
    w(&mut p, 0x323C);
    w(&mut p, 4);
    moveq_l(&mut p, 2, 1);
    moveq_l(&mut p, 3, 1);
    os9(&mut p, 0x53);
    store_d(&mut p, 1, 0x7004);
    w(&mut p, 0x60FE);
    let (mut h, mut k) = boot_with(&p, &[]);
    for (i, c) in b"line_event\0".iter().enumerate() {
        h.bus.a[0x8000 + i] = *c;
    }
    h.run_lines(&mut k, 400);
    assert_eq!(u32::from_be_bytes(h.bus.a[0x7000..0x7004].try_into().unwrap()), 0x0001_0000);
    assert_eq!(h.bus.a[0x7004..0x7008], [0, 0, 0, 0], "waiting for the pulse");
    h.bus.video_irq = true;
    h.run_lines(&mut k, 400);
    assert_eq!(u32::from_be_bytes(h.bus.a[0x7004..0x7008].try_into().unwrap()) & 0xFFFF, 1);
}

#[test]
fn signal_runs_the_intercept_routine_and_rte_resumes() {
    // main: F$Icpt, then F$Sleep 0; handler stores d1 and RTEs
    let mut p = Vec::new();
    let handler_at = 0x60;
    w(&mut p, 0x41FA);
    w(&mut p, (handler_at - 2) as u16);
    os9(&mut p, 0x09);
    moveq_l(&mut p, 2, 0x55);
    moveq_l(&mut p, 0, 0);
    os9(&mut p, 0x0A);
    w(&mut p, 0x303C);
    w(&mut p, 0xAA);
    store_d(&mut p, 0, 0x7008);
    store_d(&mut p, 2, 0x700C);
    w(&mut p, 0x60FE);
    while p.len() < handler_at {
        w(&mut p, 0x4E71);
    }
    store_d(&mut p, 1, 0x7000);
    store_d(&mut p, 2, 0x7004);
    os9(&mut p, 0x1E);
    let (mut h, mut k) = boot_with(&p, &[]);
    h.bus.a[0x7004..0x7008].fill(0xFF);
    h.run_lines(&mut k, 50);
    k.send_signal(&mut h, 2, 0x200);
    h.run_lines(&mut k, 50);
    assert_eq!(u32::from_be_bytes(h.bus.a[0x7000..0x7004].try_into().unwrap()) & 0xFFFF, 0x200);
    assert_eq!(h.bus.a[0x7008..0x700C][3], 0xAA, "execution continued after F$RTE");
    assert_eq!((h.bus.a[0x7004..0x7008].to_vec(), h.bus.a[0x700F]), (vec![0; 4], 0x55), "the handler starts with a clear d2, the title gets its own back");
}

#[test]
fn a_pointer_poll_costs_nine_scanlines() {
    let mut p = Vec::new();
    w(&mut p, 0x303C);
    w(&mut p, 3);
    w(&mut p, 0x323C);
    w(&mut p, 0x59);
    w(&mut p, 0x343C);
    w(&mut p, 0);
    os9(&mut p, 0x8D);
    store_d(&mut p, 1, 0x7000);
    w(&mut p, 0x60FE);
    let (mut h, mut k) = boot_with(&p, &[]);
    k.try_start(&mut h);
    let pi = k.io.open_path(crate::io::Dev::Vid);
    k.procs[2].as_mut().unwrap().paths.push(Some(pi));
    h.bus.ptr = (300, 200, 1);
    h.run_lines(&mut k, 3);
    let before = u32::from_be_bytes(h.bus.a[0x7000..0x7004].try_into().unwrap());
    assert_eq!(before, 0);
    h.run_lines(&mut k, 12);
    let d1 = u32::from_be_bytes(h.bus.a[0x7000..0x7004].try_into().unwrap());
    assert_eq!(d1, (300 << 16) | 200);
}

#[test]
fn set_position_moves_the_pointer_the_next_read_sees() {
    let mut p = Vec::new();
    w(&mut p, 0x303C);
    w(&mut p, 3);
    w(&mut p, 0x323C);
    w(&mut p, 0x59);
    w(&mut p, 0x343C);
    w(&mut p, 3);
    w(&mut p, 0x263C);
    l(&mut p, 0x017F_00EA);
    os9(&mut p, 0x8E);
    w(&mut p, 0x343C);
    w(&mut p, 0);
    os9(&mut p, 0x8D);
    store_d(&mut p, 1, 0x7000);
    w(&mut p, 0x60FE);
    let (mut h, mut k) = boot_with(&p, &[]);
    k.try_start(&mut h);
    let pi = k.io.open_path(crate::io::Dev::Vid);
    k.procs[2].as_mut().unwrap().paths.push(Some(pi));
    h.bus.ptr = (0, 5, 0);
    h.run_lines(&mut k, 30);
    assert_eq!(u32::from_be_bytes(h.bus.a[0x7000..0x7004].try_into().unwrap()), 0x017F_00EA);
    assert_eq!((h.bus.ptr.0, h.bus.ptr.1), (0x17F, 0xEA));
}

#[test]
fn raw_disc_audio_starts_on_the_second_boundary_and_runs_at_sector_rate() {
    let (mut h, mut k) = boot_with(&[0x60, 0xFE], &[]);
    h.bus.sectors.resize(400, [0u8; crate::host::SECTOR_RAW]);
    h.bus.adpcm.clear();
    h.bus.cycles = 1_000_000;
    k.ss_cdda(&mut h, 200 * 2048, 3, 0x7000);
    assert_eq!(k.cdda.as_ref().map(|c| c.lba), Some(150), "position 200 maps to the whole second at or before it");
    let first = 29 * h.cycles_per_line() as u64 + h.cycles_per_sector() as u64;
    h.bus.cycles += first - 1;
    k.run_cdda(&mut h);
    assert_eq!(h.bus.adpcm.len(), 0, "the first sector comes 29 lines and a sector time after the call");
    h.bus.cycles += 1;
    k.run_cdda(&mut h);
    assert_eq!(h.bus.adpcm.len(), 1);
    h.bus.cycles += 2 * 200_000;
    k.run_cdda(&mut h);
    assert_eq!(h.bus.adpcm.len(), 3);
    assert!(k.cdda.is_none());
}

fn open_name(h: &mut TestHost, k: &mut Kernel, name: &str) -> Result<u32, u16> {
    for (j, b) in name.bytes().chain([0]).enumerate() {
        h.write_u8(0x7000 + j as u32, b);
    }
    sys(h, k, 0x84, [3, 0], [0x7000, 0, 0]).map(|r| r.d[0])
}

#[test]
fn a_raw_read_gives_sectors_from_byte_12_up_to_the_end_of_the_file() {
    let (mut h, mut k) = boot_with(&[0x60, 0xFE], &[]);
    h.bus.sectors.resize(400, [0u8; crate::host::SECTOR_RAW]);
    for n in 0..400 {
        h.bus.sectors[n][12] = n as u8;
    }
    h.run_lines(&mut k, 50);
    let ci = k.cur.unwrap();
    let path = open_name(&mut h, &mut k, "/cd@").unwrap();
    let mut call = |h: &mut TestHost, k: &mut Kernel, op: u16, d1: u32, d2: u32| {
        let mut r = Regs::default();
        (r.d[0], r.d[1], r.d[2], r.a[0]) = (path, d1, d2, 0x8000);
        match k.call(h, ci, op, &mut r) {
            Out::Err(e) => Err(e),
            _ => Ok((r.d[1], r.d[2])),
        }
    };
    call(&mut h, &mut k, 0x88, 300 * 2048 + 100, 0).unwrap();
    assert_eq!(call(&mut h, &mut k, 0x8E, 0x2F, 2 * 2340).map(|r| r.0), Ok(4680));
    assert_eq!((h.read_u8(0x8000), h.read_u8(0x8000 + 2340)), (300u32 as u8, 301u32 as u8));
    assert_eq!(call(&mut h, &mut k, 0x8D, 5, 0).map(|r| r.1), Ok(302 * 2048));
    assert_eq!(call(&mut h, &mut k, 0x8E, 0x2F, 1000).err(), Some(crate::err::E_DCPRM));
    assert_eq!(call(&mut h, &mut k, 0x8E, 0x2E, 0).err(), Some(crate::err::E_UNKSVC));
    assert_eq!(call(&mut h, &mut k, 0x8E, 0x33, 0).err(), Some(crate::err::E_ILLARG));
}

#[test]
fn aborting_raw_disc_audio_marks_its_status_block_aborted() {
    let (mut h, mut k) = boot_with(&[0x60, 0xFE], &[]);
    h.bus.sectors.resize(400, [0u8; crate::host::SECTOR_RAW]);
    k.ss_cdda(&mut h, 0, 100, 0x7000);
    k.end_cdda(&mut h);
    assert_eq!(h.read_u16(0x7000), 0x8001);
    assert_eq!(h.read_u16(0x7002), crate::err::E_ABORT);
    assert!(k.cdda.is_none());
}

#[test]
fn service_routine_installed_with_ssvc_runs_in_system_state() {
    let mut p = Vec::new();
    w(&mut p, 0x43F9);
    l(&mut p, 0x8000);
    os9(&mut p, 0x32);
    os9(&mut p, 0x40);
    store_d(&mut p, 3, 0x7000);
    store_d(&mut p, 4, 0x7004);
    w(&mut p, 0x60FE);
    let (mut h, mut k) = boot_with(&p, &[]);
    // table: code 0x40, offset to the routine at 0x8010 (end of the offset word + offset), end mark
    for (i, b) in [0x00u8, 0x40, 0x00, 0x0C, 0xFF, 0xFF].iter().enumerate() {
        h.bus.a[0x8000 + i] = *b;
    }
    // routine: move.l #$CAFE,d3; move.w sr,d4; rts
    for (i, b) in [0x26u8, 0x3C, 0x00, 0x00, 0xCA, 0xFE, 0x40, 0xC4, 0x4E, 0x75].iter().enumerate() {
        h.bus.a[0x8010 + i] = *b;
    }
    h.run_lines(&mut k, 200);
    let rd = |h: &TestHost, a: usize| u32::from_be_bytes(h.bus.a[a..a + 4].try_into().unwrap());
    assert_eq!(rd(&h, 0x7000), 0xCAFE);
    assert_eq!(rd(&h, 0x7004) & 0x2000, 0x2000, "the routine must run in system state");
}

#[test]
fn a_sound_map_plays_once_queues_the_next_and_marks_its_status_block() {
    let (mut h, mut k) = boot_with(&[0x60, 0xFE], &[]);
    let mut call = |h: &mut TestHost, k: &mut Kernel, d2: u32, d3: u32, d4: u32, a0: u32| {
        let mut r = Regs::default();
        (r.d[1], r.d[2], r.d[3], r.d[4], r.a[0]) = (0x3B, d2, d3, d4, a0);
        let o = k.ap_stat(h, 1, &mut r, true);
        assert!(matches!(o, Out::Done), "call failed");
    };
    call(&mut h, &mut k, 0, 5, 18, 0);
    call(&mut h, &mut k, 0, 5, 18, 0);
    h.write_u16(0x8002, 0x133);
    call(&mut h, &mut k, 1, 1, 0, 0x8000);
    call(&mut h, &mut k, 1, 2, 0, 0x8004);
    assert_eq!(h.bus.adpcm.len(), 1, "the second map waits for the end of the first pass");
    let t0 = h.bus.cycles + MAP_START * h.cycles_per_line() as u64;
    let pass = 2016u64 * 75 * 200_000 / 18900;
    assert_eq!(h.read_u16(0x8000) & 1, 1, "the first map's only sector has started");
    h.bus.cycles = t0 + pass - 60_000;
    k.run_map_out(&mut h);
    assert_eq!(h.read_u16(0x8004) & 1, 0, "the second map has not started yet");
    h.bus.cycles = t0 + pass + 1;
    k.run_map_out(&mut h);
    assert_eq!(h.bus.adpcm.len(), 2, "the second map starts when the first pass ends");
    assert_eq!(h.read_u16(0x8004) & 1, 1, "its block is marked finished when it starts");
    h.bus.cycles = t0 + 3 * pass;
    k.run_map_out(&mut h);
    assert_eq!(h.bus.adpcm.len(), 2, "a map without loop count plays once");
}

#[test]
fn the_graphics_cursor_calls_set_position_and_control_words_of_the_chip() {
    let (mut h, mut k) = boot_with(&[0x60, 0xFE], &[]);
    let mut gc = |h: &mut TestHost, k: &mut Kernel, sub: u32, d3: u32| {
        let mut r = Regs::default();
        (r.d[1], r.d[2], r.d[3]) = (0x52, sub, d3);
        let o = k.vid_stat(h, 1, &mut r, true);
        assert!(matches!(o, Out::Done), "call failed");
    };
    gc(&mut h, &mut k, 3, 0x0008_0008);
    gc(&mut h, &mut k, 4, 0x8010_1010);
    gc(&mut h, &mut k, 0, 0x0180_00F0);
    assert_eq!(h.bus.cursor, ((0x74 << 12) | 0x178, 0x08_0008), "pointer 384:240 with hit 8:8 gives x 376, y 116, shown off");
    gc(&mut h, &mut k, 1, 0);
    assert_eq!(h.bus.cursor.1, 0x88_0008);
    gc(&mut h, &mut k, 2, 0);
    assert_eq!(h.bus.cursor.1, 0x08_0008);
}

#[test]
fn the_display_signal_reaches_the_title_fourteen_lines_after_the_interrupt() {
    let mut p = Vec::new();
    let handler_at = 0x60;
    w(&mut p, 0x41FA);
    w(&mut p, (handler_at - 2) as u16);
    os9(&mut p, 0x09);
    moveq_l(&mut p, 0, 0);
    os9(&mut p, 0x0A);
    w(&mut p, 0x60FE);
    while p.len() < handler_at {
        w(&mut p, 0x4E71);
    }
    store_d(&mut p, 1, 0x7000);
    os9(&mut p, 0x1E);
    let (mut h, mut k) = boot_with(&p, &[]);
    h.run_lines(&mut k, 50);
    k.ucm.ssig = Some((2, 0x200, 0));
    k.ucm_irq(&mut h, 0);
    h.run_lines(&mut k, 8);
    assert_eq!(h.bus.a[0x7000..0x7004], [0, 0, 0, 0], "not yet");
    h.run_lines(&mut k, 12);
    assert_eq!(u32::from_be_bytes(h.bus.a[0x7000..0x7004].try_into().unwrap()) & 0xFFFF, 0x200);
}

#[test]
fn a_sound_map_plays_the_data_and_loop_points_its_descriptor_names() {
    let (mut h, mut k) = boot_with(&[0x60, 0xFE], &[]);
    let mut r = Regs::default();
    (r.d[1], r.d[2], r.d[3], r.d[4]) = (0x3B, 0, 4, 18);
    assert!(matches!(k.ap_stat(&mut h, 1, &mut r, true), Out::Done));
    let desc = k.ucm.maps[0].desc;
    for (at, v) in [(2, 40), (4, 71), (6, 1), (26, 90)] {
        h.write_u16(desc + at, v);
    }
    h.write_u32(desc + 10, 0x10000);
    (r.d[2], r.d[3], r.a[0]) = (1, 1, 0);
    assert!(matches!(k.ap_stat(&mut h, 1, &mut r, true), Out::Done));
    assert_eq!(h.bus.adpcm, [(1_000_000 + 18 * 128, false, false, 18900)]);
    let sector = 4032 * 75 * 200_000 / 18900;
    assert_eq!(k.ucm.map_out.as_ref().unwrap().due - h.bus.cycles, sector + MAP_START * h.cycles_per_line() as u64);
    h.bus.cycles += 3 * sector;
    k.run_map_out(&mut h);
    assert_eq!(h.bus.adpcm.len(), 2, "groups 36 to 71 are two sectors, played once");
    assert_eq!(h.bus.adpcm[1], (1_000_000 + 18 * 128, false, false, 18900));
}

// Lines from a call that starts a sound map on a silent chip to the start of the sound.
const MAP_START: u64 = 22;

#[test]
fn a_new_sound_map_cuts_the_playing_one_off_at_the_next_sector() {
    let (mut h, mut k) = boot_with(&[0x60, 0xFE], &[]);
    let call = |h: &mut TestHost, k: &mut Kernel, d2: u32, d3: u32, d4: u32, a0: u32| {
        let mut r = Regs::default();
        (r.d[1], r.d[2], r.d[3], r.d[4], r.a[0]) = (0x3B, d2, d3, d4, a0);
        assert!(matches!(k.ap_stat(h, 1, &mut r, true), Out::Done));
    };
    call(&mut h, &mut k, 0, 4, 90, 0);
    let sector = 4032 * 75 * 200_000 / 18900;
    let t0 = h.bus.cycles + MAP_START * h.cycles_per_line() as u64;
    call(&mut h, &mut k, 1, 1, 0, 0x8000);
    h.bus.cycles = t0 + sector + sector / 2;
    k.run_map_out(&mut h);
    assert_eq!(h.bus.adpcm.len(), 2);
    call(&mut h, &mut k, 1, 1, 0, 0x8004);
    assert_eq!(h.read_u16(0x8000) & 1, 1, "the cut map's block is marked at the call");
    assert_eq!(h.bus.adpcm.len(), 2, "the new map waits for the sector");
    h.bus.cycles = t0 + 2 * sector + 1;
    k.run_map_out(&mut h);
    assert_eq!(h.bus.adpcm.len(), 3);
    let m = k.ucm.map_out.as_ref().unwrap();
    assert_eq!((m.asy, m.group, m.due), (0x8004, 18, t0 + 3 * sector));
}

#[test]
fn a_second_display_signal_request_is_refused_while_one_is_armed() {
    let (mut h, mut k) = boot_with(&[0x60, 0xFE], &[]);
    k.ucm.ssig = Some((2, 0x200, 0));
    let mut r = Regs::default();
    (r.d[1], r.d[2], r.d[3]) = (0x56, 0x11, 0x281);
    assert!(matches!(k.vid_driver(&mut h, 2, &mut r, true), Out::Err(0xF6)));
    assert_eq!(k.ucm.ssig, Some((2, 0x200, 0)));
}

#[test]
fn sprintf_reads_an_int_argument_from_a_long_slot() {
    let (mut h, mut k) = boot_with(&[0x60, 0xFE], &[]);
    for (i, c) in b"intro%d.dat\0".iter().enumerate() {
        h.write_u8(0x8000 + i as u32, *c);
    }
    h.write_u32(0x8100, 0x0000_0001);
    let mut r = crate::host::Regs::default();
    r.d[0] = 0x8200;
    r.d[1] = 0x8000;
    r.a[7] = 0x80FC;
    k.cio_sprintf(&mut h, &r);
    let got: Vec<u8> = (0..14).map(|i| h.read_u8(0x8200 + i)).collect();
    assert_eq!(&got[..11], b"intro1.dat\0".as_slice().get(..11).unwrap());
}

#[test]
fn the_cursor_position_word_is_written_by_gc_pos_only() {
    let (mut h, mut k) = boot_with(&[0x60, 0xFE], &[]);
    let mut r = Regs::default();
    (r.d[1], r.d[2], r.d[3]) = (0x52, 0, 384 << 16 | 240);
    assert!(matches!(k.vid_stat(&mut h, 1, &mut r, true), Out::Done));
    let mut p = Regs::default();
    (p.d[1], p.d[2], p.d[3]) = (0x52, 3, 0);
    assert!(matches!(k.vid_stat(&mut h, 1, &mut p, true), Out::Done));
    assert_eq!(h.bus.cursor.0, ((120 << 12) | 384) as u32, "a later hit point change leaves the position word");
}

#[test]
fn a_drawmap_create_returns_a_descriptor_that_holds_the_bitmap_address_and_size() {
    let (mut h, mut k) = boot_with(&[0x60, 0xFE], &[]);
    let mut r = Regs::default();
    (r.d[1], r.d[2], r.d[3], r.d[4], r.d[5], r.d[6]) = (0x51, 0, 1, 4, 0x2_0002, 0x4000);
    assert!(matches!(k.vid_stat(&mut h, 1, &mut r, true), Out::Done));
    assert_eq!(r.d[0], 1);
    let d = r.a[0];
    assert_ne!(h.read_u32(d + 4), 0);
    assert_eq!(h.read_u32(d + 12), 0x4000);
    assert_eq!(h.read_u16(d), 1);
    // a title's drawmap values
    (r.d[1], r.d[2], r.d[3], r.d[4], r.d[5], r.d[6]) = (0x51, 0, 0, 0x13, 0x8_01E0, 0);
    assert!(matches!(k.vid_stat(&mut h, 1, &mut r, true), Out::Done));
    let d = r.a[0];
    let (bitmap, table) = (h.read_u32(d + 4), h.read_u32(d + 8));
    assert_eq!((h.read_u32(d + 12), h.read_u32(d + 0x14)), (0x3C0, 0x8_00F0));
    assert_eq!((h.read_u32(table), h.read_u32(table + 0xEF * 4)), (bitmap, bitmap + 0x3BC));
}

#[test]
fn an_event_is_deleted_by_name_without_links_and_its_waiter_goes_on_with_an_error() {
    let (mut h, mut k) = boot_with(&[0x60, 0xFE], &[]);
    h.run_lines(&mut k, 50);
    let ci = k.cur.unwrap();
    let mut event = |h: &mut TestHost, k: &mut Kernel, func: u32, name: &str, id: u32| {
        for (i, b) in name.bytes().chain([0]).enumerate() {
            h.write_u8(0x9000 + i as u32, b);
        }
        let mut r = Regs::default();
        (r.d[0], r.d[1], r.a[0]) = (id, func, 0x9000);
        let e = match k.f_event(h, ci, &mut r) {
            Out::Err(e) => e,
            _ => 0,
        };
        (e, r.d[0])
    };
    assert_eq!(event(&mut h, &mut k, 2, "one", 0), (0, 0x20001));
    assert_eq!(event(&mut h, &mut k, 2, "one", 0).0, 0xA9);
    assert_eq!(event(&mut h, &mut k, 2, "two", 0), (0, 0x30002));
    assert_eq!(event(&mut h, &mut k, 3, "one", 0).0, 0xA9);
    assert_eq!(event(&mut h, &mut k, 1, "", 0x20001).0, 0);
    let mut waiter = k.procs[ci].as_ref().unwrap().clone();
    waiter.state = State::Event { id: 0x20001, min: 1, max: 1 };
    k.procs.push(Some(waiter));
    assert_eq!(event(&mut h, &mut k, 3, "one", 0).0, 0);
    let w = k.procs.last().unwrap().as_ref().unwrap();
    assert_eq!((w.state.clone(), w.regs.d[1], w.regs.ccr & 1), (State::Ready, 0xA7, 1));
    assert_eq!(event(&mut h, &mut k, 3, "one", 0).0, 0xA8);
    assert_eq!(event(&mut h, &mut k, 1, "", 0x20001).0, 0xA7);
    assert_eq!(event(&mut h, &mut k, 2, "new", 0), (0, 0x40001), "the free place in the table, the next number");
}

#[test]
fn clearing_the_mask_inside_a_handler_lets_the_next_signal_in() {
    let (mut h, mut k) = boot_with(&[0x60, 0xFE], &[]);
    h.run_lines(&mut k, 50);
    let ci = k.cur.unwrap();
    k.procs[ci].as_mut().unwrap().icpt = Some((0x1234, 0x5678));
    k.send_signal(&mut h, ci as u16, 0x100);
    k.send_signal(&mut h, ci as u16, 0x200);
    let p = k.procs[ci].as_ref().unwrap();
    assert_eq!((p.frames.len(), p.mask, p.pending.len()), (1, 1, 1));
    let mut r = Regs::default();
    assert!(matches!(k.call(&mut h, ci, 0x57, &mut r), Out::Done));
    k.try_deliver(&mut h, ci);
    let p = k.procs[ci].as_ref().unwrap();
    assert_eq!((p.frames.len(), p.mask, p.pending.len()), (2, 1, 0));
    k.f_rte(&mut h, ci, &mut r);
    let p = k.procs[ci].as_ref().unwrap();
    assert_eq!((p.frames.len(), p.mask), (1, 0));
}

#[test]
fn a_play_that_ends_on_a_sector_without_data_sends_its_signal_sooner() {
    let lines = |submode: u8| {
        let (mut h, mut k) = boot_with(&[0x60, 0xFE], &[]);
        h.run_lines(&mut k, 50);
        let mut raw = [0u8; crate::host::SECTOR_RAW];
        raw[18] = submode;
        h.bus.sectors = vec![raw];
        h.write_u16(0x7002, 0x0284);
        h.write_u32(0x7004, 1);
        h.write_u32(0x7008, 1);
        let now = h.cycles();
        k.plays.push(crate::play::Play { pid: 2, pcb: 0x7000, path: 4, lbn: 0, start: 0, at: 0, sound: false, sound_end: 0, next_due: now, filled: Default::default(), counted: false, kind: Sector::Skipped });
        k.run_plays(&mut h);
        assert!(k.plays.is_empty());
        (k.ucm.sig_due[0].0 - now) / h.cycles_per_line() as u64
    };
    let (empty, data) = (lines(0x61), lines(0x69));
    assert_eq!(empty, 18);
    assert!(data >= empty + 10, "{data}");
}

#[test]
fn a_record_end_without_data_sends_its_signal_sooner_when_the_play_goes_on() {
    let lines = |submode: u8| {
        let (mut h, mut k) = boot_with(&[0x60, 0xFE], &[]);
        h.run_lines(&mut k, 50);
        let mut raw = [0u8; crate::host::SECTOR_RAW];
        raw[18] = submode;
        h.bus.sectors = vec![raw];
        h.write_u16(0x7002, 0x01F5);
        h.write_u32(0x7004, 3);
        h.write_u32(0x7008, 1);
        let now = h.cycles();
        k.plays.push(crate::play::Play { pid: 2, pcb: 0x7000, path: 4, lbn: 0, start: 0, at: 0, sound: false, sound_end: 0, next_due: now, filled: Default::default(), counted: false, kind: Sector::Skipped });
        k.run_plays(&mut h);
        assert_eq!(k.plays.len(), 1, "two records are left");
        (k.ucm.sig_due[0].0 - now) / h.cycles_per_line() as u64
    };
    assert_eq!(lines(0x61), 18);
    assert!(lines(0x70) >= 28, "a trigger keeps its time");
}

#[test]
fn aborting_a_play_marks_its_block_and_queues_its_signal() {
    let (mut h, mut k) = boot_with(&[0x60, 0xFE], &[]);
    h.run_lines(&mut k, 50);
    h.write_u16(0x7000, 0x0048);
    h.write_u16(0x7002, 0x0284);
    k.plays.push(crate::play::Play { pid: 2, pcb: 0x7000, path: 4, lbn: 10, start: 10, at: 10, sound: false, sound_end: 0, next_due: 0, filled: Default::default(), counted: false, kind: Sector::Skipped });
    k.abort_play(&mut h, 2, 0);
    assert!(k.plays.is_empty());
    assert_eq!(h.read_u16(0x7000), 0x8148);
    assert_eq!(k.procs[2].as_ref().unwrap().pending.back(), Some(&0x0284));
}

#[test]
fn an_abort_while_much_sound_is_left_takes_longer_until_the_title_sets_the_volume() {
    let (mut h, mut k) = boot_with(&[0x60, 0xFE], &[]);
    let line = h.cycles_per_line() as u64;
    let mut lines = |left: u64, volume: bool, mono4: bool| {
        (k.ucm.volume_set, h.bus.mono4, k.extra_lines) = (false, mono4, 0);
        let mut r = Regs::default();
        r.d[1] = 0x3D;
        if volume {
            k.ap_stat(&mut h, 1, &mut r, true);
        }
        k.plays = vec![crate::play::Play { pid: 1, pcb: 0x7000, path: 4, lbn: 10, start: 10, at: 10, sound: true, sound_end: h.cycles() + left * line, next_due: 0, filled: Default::default(), counted: false, kind: Sector::Heard }];
        assert!(matches!(k.ss_abort(&mut h, 1, 4), Out::Done));
        k.extra_lines
    };
    assert_eq!((lines(1400, false, false), lines(800, false, false), lines(1400, true, false)), (33, 3, 3));
    assert_eq!(lines(1400, false, true), lines(0, false, true), "not measured on the 490");
}

#[test]
fn dc_function_0x10_clears_the_title_columns_of_a_line_range_to_nop() {
    let (mut h, mut k) = boot_with(&[0x60, 0xFE], &[]);
    let mut r = Regs::default();
    r.d[3] = 1;
    r.d[4] = 560;
    k.ss_dc(&mut h, 2, 0x06, &mut r);
    let id = r.d[0] & 0xFFFF;
    let mut w = Regs::default();
    (w.d[3], w.d[4], w.d[5], w.d[6]) = (id, 518, 7, 0x6000_0000);
    k.ss_dc(&mut h, 2, 0x0A, &mut w);
    let at = k.ucm.lcts[0].addr + 259 * crate::ucm::ROW_BYTES + 7 * 4;
    assert_eq!(h.read_u32(at), 0x6000_0000);
    let row = |n: u32, c: u32| k.ucm.lcts[0].addr + n * crate::ucm::ROW_BYTES + c * 4;
    let (matte, picture, below, column) = (row(20, 5), row(20, 7), row(260, 7), row(20, 4));
    for a in [matte, picture, below, column] {
        h.write_u32(a, 0xD000_0000);
    }
    let mut c = Regs::default();
    (c.d[3], c.d[4], c.d[5], c.d[6], c.d[7]) = (id, 0x28, 5, 480, 3);
    k.ss_dc(&mut h, 2, 0x10, &mut c);
    assert_eq!([at, matte, picture].map(|a| h.read_u32(a)), [0x1000_0000; 3], "every instruction in the range goes");
    assert_eq!([below, column].map(|a| h.read_u32(a)), [0xD000_0000; 2], "lines and columns outside stay");
}

#[test]
fn attenuation_bytes_carry_a_mute_flag_in_bit_7() {
    let (mut h, mut k) = boot_with(&[0x60, 0xFE], &[]);
    for (d3, want) in [(0x0080_0080, [0xFF, 0, 0xFF, 0]), (0xFF01_FF01, [0, 0xE4, 0, 0xE4]), (0x0000_0000, [0xFF; 4]), (0x2E00_7F2D, [0, 0xFF, 0, 0x01])] {
        let mut r = Regs::default();
        (r.d[1], r.d[3]) = (0x3D, d3);
        assert!(matches!(k.ap_stat(&mut h, 1, &mut r, true), Out::Done));
        assert_eq!(h.bus.gains, want, "{d3:08X}");
    }
}

#[test]
fn a_caller_keeps_the_cpu_while_its_call_cost_elapses() {
    for sr in [0x2000u16, 0x0000] {
        let (mut h, mut k) = boot_with(&[0x60, 0xFE], &[]);
        h.run_lines(&mut k, 4);
        let ci = k.cur.unwrap();
        let mut other = k.procs[ci].clone().unwrap();
        (other.pid, other.state) = (3, State::Ready);
        k.procs.push(Some(other));
        h.set_sr(sr);
        h.write_u16(0x8000, 0x09);
        h.set_pc(0x8000);
        k.on_trap(&mut h, 0);
        assert!(matches!(k.procs[ci].as_ref().unwrap().state, State::Delay(_)));
        assert_eq!(k.cur, None, "sr {sr:04X}");
    }
}

#[test]
fn a_field_table_without_line_table_carries_its_picture_address_last_and_id_0_runs_the_blank_program() {
    let (mut h, mut k) = boot_with(&[0x60, 0xFE], &[]);
    let mut r = Regs::default();
    (r.d[3], r.d[4]) = (0, 20);
    assert!(matches!(k.ss_dc(&mut h, 2, 0x00, &mut r), Out::Done));
    let (id, f) = (r.d[0], k.ucm.fcts[0].clone());
    let hold = h.read_u32(f.addr + f.len * 4) & 0x003F_FFFF;
    assert_eq!(h.read_u32(f.addr + f.len * 4) >> 28, 2);
    assert_eq!(h.read_u32(hold), 0x3000_0000 | hold, "the line program reloads only itself");
    (r.d[3], r.d[4], r.d[5]) = (id, 5, 0x4005_F78C);
    assert!(matches!(k.ss_dc(&mut h, 2, 0x04, &mut r), Out::Done));
    assert_eq!(h.read_u32(f.addr + 5 * 4) >> 28, 1);
    (r.d[3], r.d[4]) = (id, 0);
    assert!(matches!(k.ss_dc(&mut h, 2, 0x0E, &mut r), Out::Block(_)));
    let run = k.ucm.fcts[0].run;
    assert_eq!(h.read_u32(0x400), 0x4000_0000 | run.0, "the plane runs the copy");
    assert_eq!(run.1, crate::mem::round((20 + 11) * 4));
    assert_eq!(h.read_u32(run.0 + 20 * 4) & 0x003F_FFFF, hold);
    assert_eq!(h.read_u32(run.0 + 29 * 4), 0x5005_F78C);
    for (v, shown) in [(0x0000_0480, 0x1000_0000), (0xC100_0809, 0xC100_0809)] {
        (r.d[3], r.d[4], r.d[5]) = (id, 7, v);
        assert!(matches!(k.ss_dc(&mut h, 2, 0x04, &mut r), Out::Done));
        assert_eq!((h.read_u32(f.addr + 7 * 4), h.read_u32(run.0 + 7 * 4)), (v, shown), "a stop word does not reach the running copy");
    }
    let idle = 0x20_0000 + (h.read_u32(0x20_0400) & 0x003F_FFFF);
    assert_eq!((h.read_u32(idle), h.read_u32(idle + 4)), (0xC300_0003, 0xC607_0707), "the blank program leaves plane B on colour bank 3");
    assert_eq!(h.read_u32(idle + 16) >> 24, 0x78);
}

fn ext_title() -> (TestHost, Kernel) {
    let mut m = Vec::new();
    for e in [8u16, 10, 8, 8] {
        w(&mut m, e);
    }
    w(&mut m, 0x4E75);
    w(&mut m, 0x3ABC);
    w(&mut m, 0x2000);
    w(&mut m, 0x41F9);
    l(&mut m, 0x8100);
    moveq_l(&mut m, 1, 2);
    moveq_l(&mut m, 3, 3);
    os9(&mut m, 0x56);
    w(&mut m, 0x4E75);
    let ext = module::build("cdi_x", 0x0201, 0x8001, 0, 0, 0, &m);
    let mut p = Vec::new();
    let name = |p: &mut Vec<u8>, a: u32| {
        w(p, 0x41F9);
        l(p, a);
    };
    name(&mut p, 0x8010);
    os9(&mut p, 0x01);
    name(&mut p, 0x8000);
    moveq_l(&mut p, 0, 3);
    os9(&mut p, 0x84);
    name(&mut p, 0x8010);
    moveq_l(&mut p, 1, 0x5A);
    os9(&mut p, 0x8E);
    moveq_l(&mut p, 1, 0x51);
    moveq_l(&mut p, 2, 0x4200);
    moveq_l(&mut p, 0, 3);
    os9(&mut p, 0x8E);
    store_d(&mut p, 0, 0x7000);
    store_d(&mut p, 1, 0x7004);
    w(&mut p, 0x60FE);
    let (mut h, k) = boot_with(&p, &[("cdi_x", &ext)]);
    for (at, s) in [(0x8000, &b"/vid\0"[..]), (0x8010, &b"cdi_x\0"[..])] {
        for (i, c) in s.iter().enumerate() {
            h.bus.a[at + i] = *c;
        }
    }
    h.write_u32(0x8142, 0x8200);
    for (i, x) in [0x52B9u16, 0, 0x7010, 0x4E75].iter().enumerate() {
        h.write_u16(0x8200 + i as u32 * 2, *x);
    }
    (h, k)
}

#[test]
fn the_extension_module_answers_its_requests_and_its_system_alarm_runs_every_period() {
    let (mut h, mut k) = ext_title();
    h.run_lines(&mut k, 3000);
    assert_eq!(h.read_u32(0x7000), 0x2000_0003, "the module's word goes into the high half of d0");
    assert_eq!(h.read_u32(0x7004), 0x51, "the other registers come back as passed");
    let n = h.read_u32(0x7010);
    h.run_lines(&mut k, 1500);
    let per = h.read_u32(0x7010) - n;
    let want = (1500 * h.cycles_per_line() as u64 / TICK_CYCLES / 3) as u32;
    assert!(n > 0 && per.abs_diff(want) <= 1, "routine ran {per} times, expected {want}");
}

#[test]
fn a_request_to_the_extension_module_takes_six_lines_after_its_code() {
    let (mut h, mut k) = ext_title();
    k.cost = true;
    let line = h.cycles_per_line() as u64;
    let done = |k: &Kernel| k.ext.and_then(|e| k.procs[e.owner].as_ref()).filter(|p| p.regs.d[0] == 0x2000_0003).map(|p| p.state.clone());
    let state = (0..3000).find_map(|_| {
        h.run_lines(&mut k, 1);
        done(&k)
    });
    let Some(State::Delay(due)) = state else { panic!("the title does not wait after its request") };
    assert!((4..=6).contains(&((due - h.cycles()) / line)));
}

#[test]
fn with_a_cartridge_the_extension_module_s_storage_lies_in_the_cartridge_ram() {
    let (mut h, mut k) = ext_title();
    k.cart = Some(Default::default());
    k.mem.add_bank_first(crate::mem::Bank::new(crate::cart::RAM_COLOR, 0x9000, 0xA000));
    h.run_lines(&mut k, 3000);
    let e = k.ext.unwrap();
    assert!((0x9000..0x9F01).contains(&e.stat.0) && e.stat.1 == 0x100 && h.read_u32(e.stat.0 + 0x46) != 0, "{e:X?}");
    assert_eq!(h.read_u32(0x7000), 0x2000_0003);
    k.release_ext(&mut h);
    assert_eq!(k.mem.alloc_user(crate::cart::RAM_COLOR, 0x100), Some(e.stat), "the storage is returned");
}

#[test]
fn the_extension_module_stays_until_its_own_path_closes() {
    let (mut h, mut k) = ext_title();
    h.run_lines(&mut k, 3000);
    let (ci, own) = (k.ext.unwrap().owner, k.ext.unwrap().path);
    let slot = k.procs[ci].as_ref().unwrap().paths.iter().position(|p| *p == Some(own)).unwrap();
    let other = k.io.paths.len();
    let copy = k.io.paths[own].clone();
    k.io.paths.push(copy);
    let paths = &mut k.procs[ci].as_mut().unwrap().paths;
    paths.push(Some(other));
    let free = paths.len() - 1;
    let mut close = |k: &mut Kernel, n: usize| {
        let mut r = Regs::default();
        r.d[0] = n as u32;
        k.io_call(&mut h, ci, 0x8F, &mut r);
        (k.ext.is_some(), k.alarms.len())
    };
    assert_eq!(close(&mut k, free), (true, 1));
    assert_eq!(close(&mut k, slot), (false, 0));
}

#[test]
fn a_write_past_the_last_line_of_a_line_table_fails() {
    let (mut h, mut k) = boot_with(&[0x60, 0xFE], &[]);
    let mut r = Regs::default();
    r.d[4] = 560;
    assert!(matches!(k.ss_dc(&mut h, 2, 0x06, &mut r), Out::Done));
    let mut write = |line: u32| {
        let mut w = Regs::default();
        (w.d[3], w.d[4]) = (r.d[0], line);
        k.ss_dc(&mut h, 2, 0x0A, &mut w)
    };
    assert!(matches!(write(558), Out::Done));
    assert!(matches!(write(560), Out::Err(0x0600)));
}

#[test]
fn the_clock_interrupt_takes_its_lines_from_the_running_process() {
    let mut count = [0u32; 2];
    for (i, cost) in [false, true].into_iter().enumerate() {
        // addq.l #1,$2000; bra.s back to it
        let mut p = Vec::new();
        for x in [0x52B9u16, 0, 0x7000, 0x60F8] {
            w(&mut p, x);
        }
        let (mut h, mut k) = boot_with(&p, &[]);
        k.cost = cost;
        // the clock interrupt comes where the tick counter steps, which starts long after this short run
        k.boot_tick = 0;
        h.run_lines(&mut k, 3000);
        let n = h.read_u32(0x7000);
        h.run_lines(&mut k, 3000);
        count[i] = h.read_u32(0x7000) - n;
    }
    let share = 1.0 - count[1] as f64 / count[0] as f64;
    assert!((0.02..0.05).contains(&share), "the clock took {share:.3} of the CPU");
}

#[test]
fn the_interrupt_context_runs_before_a_process_of_the_highest_priority() {
    let (mut h, mut k) = boot_with(&[0x60, 0xFE], &[]);
    h.run_lines(&mut k, 4);
    let ci = k.cur.unwrap();
    let mut top = k.procs[ci].clone().unwrap();
    (top.prio, top.state) = (u16::MAX, State::Ready);
    k.procs.push(Some(top.clone()));
    k.procs[crate::sysstate::SYS_PID] = Some(top);
    assert_eq!(k.best_ready(2, None), Some(crate::sysstate::SYS_PID));
}

#[test]
fn a_kernel_loaded_from_a_saved_state_runs_on_like_the_original() {
    let (mut h1, mut k1) = ext_title();
    let (mut h2, mut k2) = ext_title();
    h1.run_lines(&mut k1, 2000);
    h2.run_lines(&mut k2, 2000);
    let s = k2.save_state();
    assert_eq!(s, k1.save_state(), "the same state gives the same bytes");
    let mut k3 = Kernel::new(0);
    k3.load_state(&s).unwrap();
    assert_eq!(k3.save_state(), s);
    h1.run_lines(&mut k1, 1500);
    h2.run_lines(&mut k3, 1500);
    assert!(h1.bus.a == h2.bus.a && h1.bus.b == h2.bus.b, "RAM differs after the load");
    assert_eq!(k1.save_state(), k3.save_state());
    let mut bad = s.clone();
    bad[4] = 99;
    assert!(k3.load_state(&bad).unwrap_err().contains("version 99"));
    assert!(k3.load_state(&s[..s.len() - 1]).is_err());
    assert_eq!(k3.save_state(), k1.save_state(), "a refused load changes nothing");
}

#[test]
fn interrupt_routines_on_one_vector_are_polled_until_one_clears_carry() {
    let mut p = Vec::new();
    w(&mut p, 0x60FE);
    let (mut h, mut k) = boot_with(&p, &[]);
    h.run_lines(&mut k, 40);
    // first routine: addq.b #1,$8200; ori #1,ccr; rts (not its device). Second: addq.b #1,$8201; andi #$FE,ccr; rts
    let a = [0x52u8, 0x39, 0, 0, 0x82, 0x00, 0x00, 0x3C, 0x00, 0x01, 0x4E, 0x75];
    let b = [0x52u8, 0x39, 0, 0, 0x82, 0x01, 0x02, 0x3C, 0x00, 0xFE, 0x4E, 0x75];
    h.bus.a[0x8100..0x810C].copy_from_slice(&a);
    h.bus.a[0x8120..0x812C].copy_from_slice(&b);
    let irq = |entry, prio| crate::gio::Irq { vector: 0x5A, prio, entry, stat: 0, port: 0 };
    k.cart = Some(crate::cart::Cart { irqs: vec![irq(0x8100, 1), irq(0x8120, 2)], ..Default::default() });
    h.bus.cart = Some((0x5A, 0x8201));
    h.run_lines(&mut k, 20);
    assert_eq!(h.bus.a[0x8200], 1, "the first routine on the vector runs once");
    assert_eq!(h.bus.a[0x8201], 1, "carry set from the first routine polls the second");
}

// A started title program that only loops, and a caller for its system calls.
pub fn started() -> (TestHost, Kernel) {
    let (mut h, mut k) = boot_with(&[0x60, 0xFE], &[]);
    k.try_start(&mut h);
    (h, k)
}

fn sys(h: &mut TestHost, k: &mut Kernel, call: u16, d: [u32; 2], a: [u32; 3]) -> Result<Regs, u16> {
    let mut r = Regs::default();
    (r.d[0], r.d[1]) = (d[0], d[1]);
    (r.a[0], r.a[1], r.a[2]) = (a[0], a[1], a[2]);
    match k.call(h, 2, call, &mut r) {
        Out::Err(e) => Err(e),
        _ => Ok(r),
    }
}

#[test]
fn the_first_return_to_a_colour_takes_a_block_and_later_ones_do_not() {
    let (mut h, mut k) = started();
    let mut cost = |color: u32| {
        let r = sys(&mut h, &mut k, 0x5C, [0x1000, color], [0; 3]).unwrap();
        let before = k.mem.total_free();
        sys(&mut h, &mut k, 0x29, [0x1000, 0], [0, 0, r.a[2]]).unwrap();
        before + 0x1000 - k.mem.total_free()
    };
    assert_eq!((cost(0x80), cost(0x80), cost(0x81), cost(0x81)), (0x30, 0, 0x30, 0));
}

#[test]
fn memory_a_program_returns_for_a_driver_serves_its_own_next_request() {
    let (mut h, mut k) = started();
    let (a, n) = k.mem.alloc_user(0x80, 0x900).unwrap();
    sys(&mut h, &mut k, 0x29, [n, 0], [0, 0, a]).unwrap();
    assert_ne!(k.mem.alloc_user(0x80, 0x900).unwrap().0, a, "the system does not get it back");
    let r = sys(&mut h, &mut k, 0x5C, [0x20, 0x80], [0; 3]).unwrap();
    assert_eq!(r.a[2], a + 0x900 - 0x20);
}

#[test]
fn a_very_large_block_a_program_returns_stays_with_it() {
    // as Lost Eden with a cartridge: the largest block back, then a request out of it from the top
    let back = |size: u32| {
        let (mut h, mut k) = started();
        k.mem.add_bank(crate::mem::Bank::new(1, 0xD0_0000, 0xE0_0000));
        let a = sys(&mut h, &mut k, 0x5C, [size, 1], [0; 3]).unwrap().a[2];
        sys(&mut h, &mut k, 0x29, [size, 0], [0, 0, a]).unwrap();
        let system = k.mem.alloc_user(1, 0x1000).unwrap().0;
        (system >= a, sys(&mut h, &mut k, 0x5C, [0x2000, 1], [0; 3]).unwrap().a[2] == a + size - 0x2000)
    };
    assert_eq!((back(0x4_0000), back(0xB_FEB0)), ((true, false), (false, true)));
}

#[test]
fn a_full_module_directory_moves_to_a_larger_block() {
    let (mut h, mut k) = started();
    let (old, size) = k.dirblock;
    for i in 0..size / 16 {
        for (j, b) in format!("m{i}\0").bytes().enumerate() {
            h.write_u8(0x7000 + j as u32, b);
        }
        sys(&mut h, &mut k, 0x25, [16, 0x8001], [0x7000, 0, 0]).unwrap();
    }
    assert_ne!(k.dirblock.0, old);
    assert!(k.dirblock.1 > size);
}

#[test]
fn a_display_path_takes_its_blocks_and_gives_them_back() {
    let (mut h, mut k) = started();
    for (j, b) in b"/vid\0".iter().enumerate() {
        h.write_u8(0x7000 + j as u32, *b);
    }
    let before = k.mem.total_free();
    let r = sys(&mut h, &mut k, 0x84, [3, 0], [0x7000, 0, 0]).unwrap();
    assert_eq!(before - k.mem.total_free(), 0x130);
    sys(&mut h, &mut k, 0x8F, [r.d[0], 0], [0; 3]).unwrap();
    assert_eq!(k.mem.total_free(), before);
}

#[test]
fn a_wake_up_signal_gives_an_idle_cpu_to_the_waiting_process() {
    let (mut h, mut k) = boot_with(&[0x60, 0xFE], &[]);
    h.run_lines(&mut k, 50);
    let ci = k.cur.unwrap();
    k.procs[ci].as_mut().unwrap().state = State::Child;
    k.cur = None;
    k.send_signal(&mut h, ci as u16, 1);
    assert_eq!((k.cur, k.procs[ci].as_ref().unwrap().regs.d[0]), (Some(ci), 0));
}

#[test]
fn an_interrupt_inside_a_call_delays_its_return_without_a_cartridge() {
    let (mut h, mut k) = boot_with(&[0x60, 0xFE], &[]);
    h.run_lines(&mut k, 50);
    let ci = k.cur.take().unwrap();
    k.cost = true;
    let due = h.cycles() + 1000;
    k.procs[ci].as_mut().unwrap().state = State::Delay(due);
    k.sector_irq(&mut h, Sector::Copied, 0);
    k.sector_irq(&mut h, Sector::Skipped, 0);
    let want = due + 16 * h.cycles_per_line() as u64;
    assert!(k.cart.is_none() && k.procs[ci].as_ref().unwrap().state == State::Delay(want));
}

#[test]
fn a_clock_tick_lengthens_a_short_call_and_not_a_load() {
    let after = |lines: u64| {
        let (mut h, mut k) = boot_with(&[0x60, 0xFE], &[]);
        h.run_lines(&mut k, 50);
        let ci = k.cur.take().unwrap();
        (k.cost, k.boot_tick, k.last_tick, k.disc_alarm) = (true, 0, u64::MAX, u64::MAX);
        let line = h.cycles_per_line() as u64;
        let due = h.cycles() + lines * line;
        k.procs[ci].as_mut().unwrap().state = State::Delay(due);
        k.on_scanline(&mut h);
        let State::Delay(t) = k.procs[ci].as_ref().unwrap().state else { panic!("no call in progress") };
        (t - due) as f64 / line as f64
    };
    assert_eq!((after(20), after(900)), (2.5, 0.0));
}

#[test]
fn a_display_interrupt_nobody_waits_for_takes_eight_lines_from_a_program() {
    let (mut h, mut k) = boot_with(&[0x60, 0xFE], &[]);
    h.run_lines(&mut k, 50);
    let ci = k.cur.unwrap();
    k.cost = true;
    let due = h.cycles() + 8 * h.cycles_per_line() as u64;
    k.video_isr_start(&mut h);
    assert!(k.procs[ci].as_ref().unwrap().state == State::Delay(due));
}

#[test]
fn a_cartridge_interrupt_takes_less_from_a_program_without_a_play_from_disc() {
    let lost = |disc: bool| {
        let (mut h, mut k) = boot_with(&[0x60, 0xFE], &[]);
        h.run_lines(&mut k, 50);
        let ci = k.cur.unwrap();
        k.cost = true;
        if disc {
            k.plays.push(crate::play::Play { pid: 2, pcb: 0x7000, path: 4, lbn: 0, start: 0, at: 0, sound: false, sound_end: 0, next_due: u64::MAX, filled: Default::default(), counted: false, kind: Sector::Skipped });
        }
        let start = h.cycles();
        k.guest_irq_time(&mut h);
        let State::Delay(t) = k.procs[ci].as_ref().unwrap().state else { panic!("the program goes on at once") };
        (t - start) as f64 / h.cycles_per_line() as f64
    };
    assert_eq!((lost(false), lost(true)), (1.5, 2.6));
}

#[test]
fn a_disc_sector_takes_time_by_what_the_play_does_with_it() {
    let lost = |kind: Sector, signals: usize| {
        let (mut h, mut k) = boot_with(&[0x60, 0xFE], &[]);
        h.run_lines(&mut k, 50);
        let ci = k.cur.unwrap();
        k.cost = true;
        let start = h.cycles();
        k.sector_irq(&mut h, kind, signals);
        match k.procs[ci].as_ref().unwrap().state {
            State::Delay(t) => (t - start) as f64 / h.cycles_per_line() as f64,
            _ => 0.0,
        }
    };
    assert_eq!((lost(Sector::Skipped, 0), lost(Sector::Copied, 0)), (0.0, 16.0));
    assert!((6.0..=7.0).contains(&lost(Sector::Heard, 0)));
    assert_eq!((lost(Sector::Skipped, 1), lost(Sector::Copied, 1)), (13.5, 23.8));
    assert_eq!(lost(Sector::Copied, 2), 30.8, "a second signal takes 7 lines more");
}

#[test]
fn a_disc_sector_takes_less_time_in_the_vertical_blank() {
    let lost = |at: u32, kind: Sector, signals: usize| {
        let (mut h, mut k) = boot_with(&[0x60, 0xFE], &[]);
        h.run_lines(&mut k, 50);
        while h.scanline() != at {
            h.run_lines(&mut k, 1);
        }
        let ci = k.cur.unwrap();
        k.cost = true;
        let start = h.cycles();
        k.sector_irq(&mut h, kind, signals);
        match k.procs[ci].as_ref().unwrap().state {
            State::Delay(t) => (t - start) as f64 / h.cycles_per_line() as f64,
            _ => 0.0,
        }
    };
    let heard = |at: u32| lost(at, Sector::Heard, 0);
    assert!((5.4..5.6).contains(&heard(5)), "{}", heard(5));
    assert!(heard(100) >= 6.0);
    let copied = [0, 100, 304].map(|at| lost(at, Sector::Copied, 1));
    assert!(copied[0] < 18.2 && copied[1] == 23.8 && copied[2] > 19.0 && copied[2] < 21.0, "{copied:?}, the last one runs into the next field's blank");
}

#[test]
fn a_module_search_takes_longer_with_more_modules_and_shared_letters() {
    let (h, mut k) = boot_with(&[0x60, 0xFE], &[]);
    k.dir.entries.clear();
    assert_eq!((k.link_lines(&h, "mv"), k.link_lines(&h, "cdi_intro.map")), (63, 69));
    let empty = k.search_lines("cdi_x");
    let add = |k: &mut Kernel, name: &str| {
        let m = module::build(name, 0x0101, 0x8001, 0, 0x1000, 0x400, &[0; 16]);
        let hdr = module::parse(&m, false).unwrap();
        k.dir.add(module::Entry { addr: 0, hdr, links: 1, block: None });
    };
    (0..10).for_each(|_| add(&mut k, "cdi_a"));
    assert_eq!((empty, k.search_lines("other"), k.search_lines("cdi_x")), (43, 51, 57));
    add(&mut k, "cdi_x");
    assert_eq!((k.search_lines("cdi_x"), k.link_lines(&h, "cdi_x")), (63, 89));
}

#[test]
fn a_line_table_costs_by_its_rows() {
    let (_h, k) = boot_with(&[0x60, 0xFE], &[]);
    let cost = |rows: u32| {
        let mut r = Regs::default();
        (r.d[1], r.d[2], r.d[4]) = (0x56, 6, rows);
        k.cost_lines(0x8E, 0x56, &r)
    };
    assert_eq!((cost(2), cost(308), cost(560)), (27, 195, 334));
}

#[test]
fn a_load_costs_by_sectors_module_bytes_and_modules() {
    let (_h, k) = boot_with(&[0x60, 0xFE], &[]);
    let m = module::build("m0", 0x0101, 0x8001, 0, 0x1000, 0x400, &[0; 950 - 0x60]);
    let mut file: Vec<u8> = (0..16).flat_map(|_| m.clone()).collect();
    let bytes = file.len() as u32;
    file.resize(16384, 0);
    assert_eq!(k.load_lines(&file, false), 470 + 8 * 208 + bytes * 159 / 1000 + 1500);
    assert_eq!(k.load_lines(&file, true), 470 + 8 * 208 + bytes * 136 / 1000 + 1500);
}

#[test]
fn writing_a_line_table_costs_by_its_words() {
    let (_h, k) = boot_with(&[0x60, 0xFE], &[]);
    let cost = |lines: u32, cols: u32| {
        let mut r = Regs::default();
        (r.d[1], r.d[2], r.d[6], r.d[7]) = (0x56, 8, lines, cols);
        k.cost_lines(0x8E, 0x56, &r)
    };
    assert_eq!((cost(1, 1), cost(1, 8), cost(560, 8)), (9, 9, 315));
}

#[test]
fn a_sector_with_a_signal_takes_its_lines_from_the_running_title() {
    let (mut h, mut k) = boot_with(&[0x60, 0xFE], &[]);
    h.run_lines(&mut k, 50);
    let ci = k.cur.unwrap();
    k.cost = true;
    k.procs[ci].as_mut().unwrap().icpt = Some((0x1234, 0x5678));
    k.sector_irq(&mut h, Sector::Copied, 1);
    k.send_signal(&mut h, ci as u16, 0x100);
    let p = k.procs[ci].as_ref().unwrap();
    assert_eq!((k.cur, p.frames.len(), k.busy), (None, 0, Some(ci)));
    assert!(p.state == State::Delay(h.cycles() + 238 * h.cycles_per_line() as u64 / 10));
    h.run_lines(&mut k, 30);
    assert_eq!(k.procs[ci].as_ref().unwrap().frames.len(), 1);
}

#[test]
fn a_signal_from_a_cartridge_interrupt_reaches_the_title_eleven_lines_after_the_routine_returns_and_five_at_the_display_interrupt() {
    let (mut h, mut k) = boot_with(&[0x60, 0xFE], &[]);
    h.run_lines(&mut k, 50);
    let ci = k.cur.unwrap();
    k.cost = true;
    assert!(!k.late_signal(&mut h, Some(ci)));
    k.procs[ci].as_mut().unwrap().regs = save_regs(&mut h);
    k.procs[ci].as_mut().unwrap().icpt = Some((0x1234, 0x5678));
    k.procs[ci].as_mut().unwrap().pending.push_back(0x100);
    k.cur = None;
    assert!(k.late_signal(&mut h, Some(ci)));
    assert!(k.procs[ci].as_ref().unwrap().state == State::Delay(h.cycles() + 11 * h.cycles_per_line() as u64));
    k.procs[ci].as_mut().unwrap().state = State::Ready;
    k.video_at = h.cycles();
    assert!(k.late_signal(&mut h, Some(ci)));
    assert!(k.procs[ci].as_ref().unwrap().state == State::Delay(h.cycles() + 5 * h.cycles_per_line() as u64));
    h.run_lines(&mut k, 12);
    assert_eq!(k.procs[ci].as_ref().unwrap().frames.len(), 1);
}

#[test]
fn a_handler_about_to_start_waits_for_the_next_cartridge_interrupt_and_no_longer() {
    let (mut h, mut k) = boot_with(&[0x60, 0xFE], &[]);
    h.run_lines(&mut k, 50);
    let (ci, line) = (k.cur.unwrap(), h.cycles_per_line() as u64);
    k.cost = true;
    let p = k.procs[ci].as_mut().unwrap();
    (p.icpt, p.sig_room) = (Some((0x1234, 0x5678)), 1);
    p.pending.push_back(0x100);
    p.regs = save_regs(&mut h);
    k.cur = None;
    let now = h.cycles();
    for (left, kept) in [(9, 9 * line), (1, 26 * line / 10)] {
        k.procs[ci].as_mut().unwrap().state = State::Delay(now + left * line);
        let mut r = Regs::default();
        (r.d[0], r.d[1]) = (k.procs[ci].as_ref().unwrap().pid as u32, 0x8040);
        k.call(&mut h, crate::sysstate::SYS_PID, 8, &mut r);
        k.guest_irq_in_call(&mut h, None);
        assert!(k.procs[ci].as_ref().unwrap().state == State::Delay(now + kept));
    }
}

#[test]
fn a_refused_memory_request_takes_longer() {
    let (mut h, mut k) = boot_with(&[0x60, 0xFE], &[]);
    h.run_lines(&mut k, 50);
    let ci = k.cur.unwrap();
    let mut r = Regs::default();
    (r.d[0], r.d[1]) = (0x0100_0000, 0x80);
    assert!(matches!(k.call(&mut h, ci, 0x5C, &mut r), Out::Err(_)));
    assert_eq!(k.extra_lines, 168);
}

#[test]
fn a_missing_file_and_a_data_module_take_their_measured_time() {
    let (mut h, mut k) = boot_with(&[0x60, 0xFE], &[]);
    h.run_lines(&mut k, 50);
    let ci = k.cur.unwrap();
    let mut r = Regs::default();
    r.a[0] = 0x9000;
    r.d[1] = 0x80;
    for (i, b) in b"nofile\0".iter().enumerate() {
        h.write_u8(0x9000 + i as u32, *b);
    }
    assert!(matches!(k.call(&mut h, ci, 0x01, &mut r), Out::Err(crate::err::E_PNNF)));
    assert_eq!(std::mem::take(&mut k.extra_lines), 306);
    (r.d[0], r.d[1]) = (766, 0x8000);
    assert!(matches!(k.call(&mut h, ci, 0x25, &mut r), Out::Done));
    assert_eq!(k.extra_lines, 322);
}

#[test]
fn a_poll_is_shorter_in_the_vertical_blank_and_takes_a_part_of_a_line_more_in_the_picture() {
    let (mut h, mut k) = boot_with(&[0x60, 0xFE], &[]);
    let line = h.cycles_per_line() as i64;
    let (mut seen, mut late) = (0, 0);
    for _ in 0..312 {
        h.run_lines(&mut k, 1);
        let adj = k.poll_adjust(&h, 0x8D, 0x59, false, 8);
        // a poll partly in the blank saves in proportion, at both ends
        match h.scanline() {
            0..=23 => assert_eq!(adj, line * -173 / 100),
            32..=303 => {
                assert_eq!(adj, line * 37 / 100);
                seen += 1;
            }
            _ => assert!((line * -173 / 100..line * 37 / 100).contains(&adj), "{adj}"),
        }
        assert_eq!(k.poll_adjust(&h, 0x8D, 0x59, true, 6), 0);
        // a short call saves a quarter of its time in the blank, a longer one only for its part in it, a long one nothing; the same for the part after the field edge
        let short = k.poll_adjust(&h, 0x8E, 0x59, false, 8) as f64 / line as f64;
        assert!(if h.scanline() < 26 { (-1.93..-1.91).contains(&short) } else { short <= 0.0 && (short == 0.0) == (32..=304).contains(&h.scanline()) }, "{short}");
        late += k.poll_adjust(&h, 0x84, 0, false, 101);
    }
    assert!(seen > 200, "{seen}");
    assert_eq!(late, 312 * (line / 2));
}

#[test]
fn stopping_and_starting_the_disc_driver_takes_longer_than_other_attaches() {
    let (mut h, mut k) = boot_with(&[0x60, 0xFE], &[]);
    h.run_lines(&mut k, 50);
    let ci = k.cur.unwrap();
    for (i, b) in b"/cd\0".iter().enumerate() {
        h.write_u8(0x9000 + i as u32, *b);
    }
    let mut extra = |k: &mut Kernel, call: u16, entry: u32| {
        let mut r = Regs::default();
        (r.a[0], r.d[0]) = (0x9000, entry);
        k.extra_lines = 0;
        assert!(matches!(k.call(&mut h, ci, call, &mut r), Out::Done));
        (k.extra_lines, r.a[2])
    };
    let (first, entry) = extra(&mut k, 0x80, 0);
    assert_eq!(first, 0);
    let detaches: Vec<u32> = (0..4).map(|_| extra(&mut k, 0x81, entry).0).collect();
    assert_eq!(detaches, [0, 0, 0, 7]);
    assert_eq!(extra(&mut k, 0x80, 0).0, 87);
}

#[test]
fn a_parent_goes_on_after_the_time_its_childs_exit_takes() {
    for (blocks, extra, want) in [(0, 0, 55), (2, 0, 73), (3, 290, 372)] {
        let (mut h, mut k) = boot_with(&[0x60, 0xFE], &[]);
        h.run_lines(&mut k, 50);
        let ci = k.cur.unwrap();
        k.cost = true;
        let mut child = k.procs[ci].as_ref().unwrap().clone();
        (child.parent, child.paths, child.module, child.block) = (ci as u16, Vec::new(), None, k.mem.alloc_user(0, 0x100).unwrap());
        k.procs[ci].as_mut().unwrap().state = State::Child;
        let i = k.procs.len();
        k.procs.push(Some(child));
        for _ in 0..blocks {
            let b = k.mem.alloc_user(0, 0x100).unwrap();
            k.srq_blocks.push((i, b.0, b.1));
        }
        k.extra_lines = extra;
        k.cur = Some(i);
        k.exit_proc(&mut h, i, 0);
        let due = h.cycles() + want * h.cycles_per_line() as u64;
        assert!(k.procs[ci].as_ref().unwrap().state == State::Delay(due) && k.extra_lines == 0);
    }
}

#[test]
fn an_exit_takes_the_time_of_each_close_and_little_for_a_path_that_is_still_shared() {
    use crate::io::{Dev, PathEnt};
    let (_h, mut k) = boot_with(&[0x60, 0xFE], &[]);
    let base = k.io.paths.len();
    for (dev, refs) in [(Dev::Vid, 1), (Dev::Ap, 2), (Dev::CdRaw { pos: 0 }, 1)] {
        k.io.paths.push(Some(PathEnt { dev, refs, mem: Vec::new() }));
    }
    let lines = |v: &[usize]| k.exit_path_lines(false, &v.iter().map(|&n| Some(base + n)).collect::<Vec<_>>());
    assert_eq!((lines(&[0]), lines(&[1]), lines(&[2])), (76, 5, 60));
    assert_eq!(lines(&[1, 1]), 40);
    assert_eq!(lines(&[0, 1, 2]), 141);
}

#[test]
fn a_process_that_waits_for_the_display_wakes_before_the_running_program_goes_on() {
    let (mut h, mut k) = boot_with(&[0x60, 0xFE], &[]);
    h.run_lines(&mut k, 50);
    let ci = k.cur.unwrap();
    k.cost = true;
    k.events.push(Event { id: 0x10000, name: "line_event".into(), value: 0, links: 1, wait_inc: 0, sig_inc: 0 });
    let mut waiter = k.procs[ci].as_ref().unwrap().clone();
    waiter.state = State::Event { id: 0x10000, min: 1, max: 1 };
    let w = k.procs.len();
    k.procs.push(Some(waiter));
    let (line, start) = (h.cycles_per_line() as u64, h.cycles());
    k.video_pending = true;
    k.on_scanline(&mut h);
    assert_eq!(k.video_due, Some(start + 10 * line));
    assert!(k.procs[ci].as_ref().unwrap().state == State::Delay(start + 13 * line));
    k.video_due = Some(h.cycles());
    k.on_scanline(&mut h);
    assert_eq!(k.cur, Some(w));
    assert!(k.procs[ci].as_ref().unwrap().state == State::Delay(start + 16 * line));
}

#[test]
fn a_wait_that_starts_after_the_display_signal_lasts_until_the_next_one() {
    for (after, woken) in [(1u32, true), (7, false)] {
        let (mut h, mut k) = boot_with(&[0x60, 0xFE], &[]);
        h.run_lines(&mut k, 50);
        let ci = k.cur.unwrap();
        k.cost = true;
        k.events.push(Event { id: 0x10000, name: "line_event".into(), value: 0, links: 1, wait_inc: 0, sig_inc: 0 });
        k.video_due = Some(h.cycles() + 3 * h.cycles_per_line() as u64);
        k.video_at = h.cycles() - after as u64 * h.cycles_per_line() as u64;
        let mut r = Regs::default();
        (r.d[0], r.d[1], r.d[2], r.d[3]) = (0x10000, 4, 1, 1);
        let Out::Block(s) = k.f_event(&mut h, ci, &mut r) else { panic!("the wait blocks") };
        k.procs[ci].as_mut().unwrap().state = s;
        assert_eq!(k.pulse_event(&mut h, "line_event", 1), woken);
        // the next signal ends it in any case
        assert_eq!(k.pulse_event(&mut h, "line_event", 1), !woken);
    }
}

#[test]
fn an_interrupt_takes_less_from_a_system_process_than_from_a_program() {
    let lost = |sysnum: bool| {
        let (mut h, mut k) = boot_with(&[0x60, 0xFE], &[]);
        h.run_lines(&mut k, 50);
        let ci = k.cur.unwrap();
        (k.cost, k.boot_tick, k.disc_alarm) = (true, 0, u64::MAX);
        k.procs[ci].as_mut().unwrap().sysnum = sysnum;
        let start = h.cycles();
        k.last_tick = u64::MAX;
        k.on_scanline(&mut h);
        let State::Delay(t) = k.procs[ci].as_ref().unwrap().state else { panic!("no time taken") };
        (t - start) as f64 / h.cycles_per_line() as f64
    };
    assert_eq!(lost(true), 2.5);
    assert!((3.0..=5.0).contains(&lost(false)));
}

#[test]
fn a_title_goes_on_four_lines_after_its_system_process_waits() {
    let (mut h, mut k) = boot_with(&[0x60, 0xFE], &[]);
    h.run_lines(&mut k, 50);
    let ci = k.cur.unwrap();
    k.cost = true;
    let mut helper = k.procs[ci].as_ref().unwrap().clone();
    helper.sysnum = true;
    let w = k.procs.len();
    k.procs.push(Some(helper));
    k.cur = Some(w);
    let r = k.procs[w].as_ref().unwrap().regs;
    k.finish(&mut h, w, 0x53, 4, r, Out::Block(State::Event { id: 1, min: 1, max: 1 }));
    let due = h.cycles() + 38 * h.cycles_per_line() as u64 / 10;
    assert!(k.cur.is_none() && k.procs[ci].as_ref().unwrap().state == State::Delay(due));
}

#[test]
fn with_a_cartridge_a_computing_title_goes_on_a_fixed_time_after_its_system_process_waits() {
    for left in [0, 3] {
        let (mut h, mut k) = boot_with(&[0x60, 0xFE], &[]);
        h.run_lines(&mut k, 50);
        let ci = k.cur.unwrap();
        (k.cost, k.cart, k.video_held) = (true, Some(Default::default()), Some(ci));
        let mut helper = k.procs[ci].as_ref().unwrap().clone();
        helper.sysnum = true;
        let (w, line, now) = (k.procs.len(), h.cycles_per_line() as u64, h.cycles());
        // what is left of the interrupt's time does not count
        k.procs[ci].as_mut().unwrap().state = if left > 0 { State::Delay(now + left * line) } else { State::Ready };
        k.procs.push(Some(helper));
        k.cur = Some(w);
        let r = k.procs[w].as_ref().unwrap().regs;
        k.finish(&mut h, w, 0x53, 4, r, Out::Block(State::Event { id: 1, min: 1, max: 1 }));
        assert!(k.procs[ci].as_ref().unwrap().state == State::Delay(now + 58 * line / 10));
    }
}

#[test]
fn a_system_alarm_that_still_runs_puts_off_the_display_interrupt() {
    // lines to the display's process, and to the program the alarm stopped, for an alarm that many lines before the interrupt
    let due = |before: u64| {
        let (mut h, mut k) = boot_with(&[0x60, 0xFE], &[]);
        h.run_lines(&mut k, 50);
        let (ci, line) = (k.cur.unwrap(), h.cycles_per_line() as u64);
        (k.cost, k.cart, k.alarm_held, k.cur) = (true, Some(Default::default()), Some(ci), None);
        k.alarm_until = (h.cycles() + 27 * line).saturating_sub(before * line);
        k.procs[ci].as_mut().unwrap().state = State::Delay(h.cycles() + line);
        k.video_isr_start(&mut h);
        let State::Delay(t) = k.procs[ci].as_ref().unwrap().state else { panic!("the program does not wait") };
        ((k.video_due.unwrap() - h.cycles()) / line, (t - h.cycles()) / line)
    };
    let (usual, near) = (due(40), due(6));
    assert_eq!(near.0 - usual.0, 16);
    assert!(near.1 >= usual.1 + 15, "{usual:?} {near:?}");
}

#[test]
fn a_call_in_progress_loses_the_time_of_a_system_process_too() {
    let (mut h, mut k) = boot_with(&[0x60, 0xFE], &[]);
    h.run_lines(&mut k, 50);
    let ci = k.cur.unwrap();
    k.cost = true;
    let mut helper = k.procs[ci].as_ref().unwrap().clone();
    helper.sysnum = true;
    let (w, line, now) = (k.procs.len(), h.cycles_per_line() as u64, h.cycles());
    // the instruction before the return address is `trap #0`
    h.write_u16(0x9000, 0x4E40);
    k.procs[ci].as_mut().unwrap().regs.pc = 0x9004;
    k.procs[ci].as_mut().unwrap().state = State::Delay(now + 7 * line);
    k.procs.push(Some(helper));
    k.cur = Some(w);
    let r = k.procs[w].as_ref().unwrap().regs;
    k.finish(&mut h, w, 0x53, 4, r, Out::Block(State::Event { id: 1, min: 1, max: 1 }));
    assert!(k.procs[ci].as_ref().unwrap().state == State::Delay(now + 13 * line));
}

#[test]
fn a_clock_tick_puts_off_the_title_s_event_routine() {
    // lines from the display interrupt to the routine, with the last tick that many lines before it, and with one in between
    let due = |before: u64, during: bool| {
        let (mut h, mut k) = boot_with(&[0x60, 0xFE], &[]);
        h.run_lines(&mut k, 50);
        k.events.push(Event { id: 0x10000, name: "line_event".into(), value: 0, links: 1, wait_inc: 0, sig_inc: 0 });
        k.svc = Some(crate::sysstate::SvcTables { sys: 0x7000, usr: 0x7400, hook_stack: (0, 0), a3: vec![[0; 2]; 256], owner: 0 });
        h.write_u32(0x7000 + 0x53 * 4, 0x6000);
        let line = h.cycles_per_line() as u64;
        (k.cost, k.boot_tick) = (true, h.cycles() - before * line);
        k.video_isr_start(&mut h);
        if during {
            k.tick_in_call(&mut h);
        }
        (k.video_due.unwrap() - h.cycles()) / line
    };
    let plain = due(50, false);
    assert_eq!((due(1, false) - plain, due(50, true) - plain), (1, 2));
}

#[test]
fn a_disc_read_with_a_part_sector_at_its_end_seeks_twice_on_the_490() {
    assert_eq!(Kernel::tail_lines(135_856, true), 1190);
    assert_eq!(Kernel::tail_lines(14_336, true), 0);
    assert_eq!(Kernel::tail_lines(1_374, true), 0);
    assert_eq!(Kernel::tail_lines(135_856, false), 0);
}

#[test]
fn interrupts_take_no_time_from_a_wait_for_the_drive() {
    let (mut h, mut k) = boot_with(&[0x60, 0xFE], &[]);
    h.run_lines(&mut k, 50);
    let ci = k.cur.take().unwrap();
    k.cost = true;
    let due = h.cycles() + 100 * h.cycles_per_line() as u64;
    k.procs[ci].as_mut().unwrap().state = State::Disc(due);
    k.sector_irq(&mut h, Sector::Copied, 0);
    assert!(k.procs[ci].as_ref().unwrap().state == State::Disc(due));
}

#[test]
fn the_tick_counter_starts_with_the_system_clock() {
    let (mut h, mut k) = boot_with(&[0x60, 0xFE], &[]);
    let start = (Kernel::tick_start(&h, false) / h.cycles_per_line() as u64) as u32;
    let count = |h: &mut TestHost, k: &Kernel| h.read_u32(k.globals + GLOBAL_TICK);
    h.run_lines(&mut k, start - 100);
    assert_eq!(count(&mut h, &k), 0);
    h.run_lines(&mut k, 100 + 1562);
    assert!(count(&mut h, &k).abs_diff(10) <= 1);
    assert_eq!(Kernel::tick_start(&h, true) / 960, 51_710);
}

#[test]
fn a_program_with_more_memory_data_and_pointers_takes_longer_to_start() {
    let (mut h, k) = boot_with(&[0x60, 0xFE], &[]);
    let m = 0x4_0000;
    for a in (m..m + 0x200).step_by(4) {
        h.write_u32(a, 0);
    }
    h.write_u32(m + 4, 0x200);
    assert_eq!(k.fork_lines(&mut h, m, 8500), 115 + 100);
    h.write_u32(m + 0x40, 0x80);
    h.write_u32(m + 0x44, 0x90);
    h.write_u32(m + 0x84, 1130);
    // code list of 20 pointers, then a data list of 10
    h.write_u32(m + 0x90, 20);
    h.write_u32(m + 0x90 + 4 + 40 + 4, 10);
    assert_eq!(k.fork_lines(&mut h, m, 8500), 115 + 100 + 10 + 3);
    // the 490 without a cartridge starts it 8 lines sooner
    h.bus.mono4 = true;
    assert_eq!(k.fork_lines(&mut h, m, 8500), 115 + 100 + 10 + 3 - 8);
}

#[test]
fn a_system_process_inside_a_call_keeps_the_cpu_after_an_interrupt_routine_that_makes_calls() {
    let (mut h, mut k) = boot_with(&[0x60, 0xFE], &[]);
    h.run_lines(&mut k, 50);
    let ci = k.cur.unwrap();
    k.cost = true;
    let mut sys = k.procs[ci].clone().unwrap();
    (sys.sysnum, sys.state) = (true, State::Delay(h.cycles() + 100 * h.cycles_per_line() as u64));
    k.procs.push(Some(sys));
    let si = k.procs.len() - 1;
    k.cur = None;
    let entry = k.stubs.0;
    k.start_system(&mut h, Regs { sup: true, pc: entry, a: [0, 0, 0, 0, 0, 0, 0, 0x7000], ..Default::default() });
    k.busy = Some(crate::sysstate::SYS_PID);
    k.nest_return(&mut h);
    assert_eq!((k.busy, k.cur), (Some(si), None));
}

#[test]
fn a_program_inside_a_drivers_code_goes_before_a_process_of_higher_priority() {
    let (mut h, mut k) = boot_with(&[0x60, 0xFE], &[]);
    h.run_lines(&mut k, 4);
    let ci = k.cur.unwrap();
    let mut other = k.procs[ci].clone().unwrap();
    (other.pid, other.prio, other.state) = (3, 0xFFFF, State::Ready);
    k.procs.push(Some(other));
    let oi = k.procs.len() - 1;
    assert_eq!(k.best_ready(ci, None), Some(oi));
    let p = k.procs[ci].as_mut().unwrap();
    p.state = State::Ready;
    p.regs.sup = true;
    p.nest.push(crate::sysstate::Nest { saved: Regs::default(), then: crate::sysstate::Then::Svc, prev: None, stack: None });
    assert_eq!(k.best_ready(ci, None), Some(ci));
    assert_eq!(k.best_ready(ci, Some(1)), None, "no preemption in system state");
}

#[test]
fn a_display_interrupt_in_the_titles_own_code_clears_the_mark_of_its_last_call() {
    let (mut h, mut k) = boot_with(&[0x60, 0xFE], &[]);
    h.run_lines(&mut k, 4);
    let ci = k.cur.unwrap();
    h.set_sr(0);
    k.busy = Some(ci);
    k.video_isr_start(&mut h);
    assert!(matches!(k.procs[ci].as_ref().unwrap().state, State::Delay(_)));
    assert_eq!(k.busy, None);
}

#[test]
fn a_display_interrupt_just_after_a_tick_takes_both_times_from_the_computing_title() {
    let (mut h, mut k) = boot_with(&[0x60, 0xFE], &[]);
    h.run_lines(&mut k, 4);
    let ci = k.cur.take().unwrap();
    h.set_sr(0);
    let line = h.cycles_per_line() as u64;
    let tick_end = h.cycles() + 3 * line;
    k.procs[ci].as_mut().unwrap().state = State::Delay(tick_end);
    k.stolen = Some(ci);
    k.busy = Some(ci);
    k.video_isr_start(&mut h);
    let isr = k.procs[ci].as_ref().unwrap().state.clone();
    assert!(matches!(isr, State::Delay(t) if t == tick_end + 13 * line || t == tick_end + 8 * line));
    assert_eq!(k.busy, None);
}

#[test]
fn a_cartridge_signal_does_not_let_the_title_into_another_process_system_call() {
    let (mut h, mut k) = boot_with(&[0x60, 0xFE], &[]);
    h.run_lines(&mut k, 4);
    let ci = k.cur.take().unwrap();
    let title = k.procs[ci].as_mut().unwrap();
    title.state = State::Ready;
    title.icpt = Some((0x1000, 0));
    title.pending.push_back(0x100);
    let mut other = title.clone();
    (other.icpt, other.regs.sup, other.state) = (None, true, State::Delay(h.cycles() + 1000));
    other.pending.clear();
    k.procs.push(Some(other));
    let oi = k.procs.len() - 1;
    k.busy = Some(oi);
    assert!(!k.late_signal(&mut h, None));
    assert_eq!(k.busy, Some(oi));
    k.busy = None;
    assert!(k.late_signal(&mut h, None));
    assert_eq!(k.busy, Some(ci));
}

#[test]
fn executing_no_tables_waits_only_while_a_plane_shows_one() {
    let (mut h, mut k) = boot_with(&[0x60, 0xFE], &[]);
    h.run_lines(&mut k, 4);
    let mut r = Regs::default();
    (r.d[1], r.d[2]) = (0x56, 0x0E);
    k.ucm.fcts.clear();
    assert!(matches!(k.ss_dc(&mut h, 2, 0x0E, &mut r), Out::Done));
    // only the low half of d3 and d4 is a table number
    let (d3, d4) = (r.d[3], r.d[4]);
    (r.d[3], r.d[4]) = (d3 | 0xFFFF_0000, d4 | 0xFFFF_0000);
    assert!(matches!(k.ss_dc(&mut h, 2, 0x0E, &mut r), Out::Done));
    (r.d[3], r.d[4]) = (d3, d4);
    let shown = crate::ucm::Fct { id: 1, plane: 1, addr: 0, len: 0, lct: None, vsr: None, bytes: 0, run: (0x20_0000, 0x100) };
    k.ucm.fcts.push(shown);
    assert!(matches!(k.ss_dc(&mut h, 2, 0x0E, &mut r), Out::Block(_)));
}

#[test]
fn an_alarm_or_a_late_signal_line_makes_a_display_wait_return_later() {
    let (mut h, mut k) = boot_with(&[0x60, 0xFE], &[]);
    h.run_lines(&mut k, 4);
    k.cost = true;
    let line = h.cycles_per_line() as u64;
    let c = k.cur.unwrap();
    let mut later = |sub: u32, sup: bool, left: u64, alarm: bool| {
        let t = h.cycles() + left * line;
        let p = k.procs[c].as_mut().unwrap();
        (p.regs.d[2], p.regs.sup, p.state) = (sub, sup, State::Until(t));
        if alarm { k.alarm_in_display_wait(&mut h) } else { k.signal_in_display_wait(&mut h) }
        let State::Until(n) = k.procs[c].as_ref().unwrap().state else { panic!("the wait ended") };
        (n - t) / line
    };
    assert_eq!((later(0x0F, false, 100, true), later(0x0E, false, 100, true)), (20, 16));
    assert_eq!(later(0x0E, true, 100, true), 0, "a wait of the module's own is not longer");
    assert_eq!((later(0x0E, false, 2, false), later(0x0E, false, 18, false), later(0x0E, false, 35, false)), (6, 6, 0));
}

#[test]
fn a_titles_blank_program_call_returns_seven_lines_later_with_the_extension_module_open() {
    let (mut h, mut k) = ext_title();
    h.run_lines(&mut k, 3000);
    k.cost = true;
    let line = h.cycles_per_line() as u64;
    let mut wait = |k: &mut Kernel, sup: bool| {
        let mut r = Regs { sup, ..Default::default() };
        r.d[2] = 0x0F;
        let Out::Block(State::Until(t)) = k.ss_dc(&mut h, 2, 0x0F, &mut r) else { panic!("the call does not wait") };
        t / line
    };
    let (own, module) = (wait(&mut k, false), wait(&mut k, true));
    assert_eq!(own - module, 7);
    k.ext = None;
    assert_eq!(wait(&mut k, false), module);
}

#[test]
fn cursor_calls_of_the_modules_alarm_lengthen_the_call_it_lands_in() {
    let (mut h, mut k) = boot_with(&[0x60, 0xFE], &[]);
    h.run_lines(&mut k, 4);
    (k.cost, k.alarm_runs) = (true, true);
    let line = h.cycles_per_line() as u64;
    let c = k.cur.unwrap();
    let mut longer = |k: &mut Kernel, code: u32, sub: u32| {
        k.procs[c].as_mut().unwrap().state = State::Delay(10_000 * line);
        let mut r = Regs::default();
        (r.d[1], r.d[2]) = (code, sub);
        k.vid_driver(&mut h, c, &mut r, code == 0x52);
        let State::Delay(t) = k.procs[c].as_ref().unwrap().state else { panic!("the call ended") };
        t / line - 10_000
    };
    assert_eq!([longer(&mut k, 0x59, 0), longer(&mut k, 0x52, 3), longer(&mut k, 0x52, 4), longer(&mut k, 0x52, 6)], [2, 4, 4, 0]);
    k.alarm_runs = false;
    assert_eq!(longer(&mut k, 0x52, 3), 0);
    // trap #0, F$Load
    let pc = k.procs[c].as_ref().unwrap().regs.pc;
    k.alarm_runs = true;
    h.write_u32(pc - 4, 0x4E40_0001);
    k.procs[c].as_mut().unwrap().state = State::Delay(10_000 * line);
    k.extend_call_or_load(&mut h, 4, 0);
    assert_eq!(k.procs[c].as_ref().unwrap().state, State::Delay(10_000 * line), "a load keeps its time");
    k.extend_call_or_load(&mut h, 4, LOAD_IRQ_LINES);
    assert_eq!(k.procs[c].as_ref().unwrap().state, State::Delay(10_003 * line), "the interrupt itself lengthens it");
}

#[test]
fn a_close_of_a_path_another_process_holds_is_short() {
    let (mut h, mut k) = started();
    for (j, b) in b"/vid\0".iter().enumerate() {
        h.write_u8(0x7000 + j as u32, *b);
    }
    let n = sys(&mut h, &mut k, 0x84, [3, 0], [0x7000, 0, 0]).unwrap().d[0];
    let ci = k.cur.unwrap();
    let pi = k.procs[ci].as_ref().unwrap().paths[n as usize & 0xFFFF].unwrap();
    k.io.dup(pi);
    let mut close = |k: &mut Kernel| {
        k.extra_lines = 0;
        let mut r = Regs::default();
        r.d[0] = n;
        r.ccr = matches!(k.io_call(&mut h, ci, 0x8F, &mut r), Out::Err(_)) as u8 as _;
        (k.cost_lines(0x8F, 0, &r), k.extra_lines)
    };
    assert_eq!(close(&mut k), (5, 0));
    k.procs[ci].as_mut().unwrap().paths[n as usize & 0xFFFF] = Some(pi);
    assert_eq!((close(&mut k), close(&mut k)), ((44, 38), (2, 0)));
}

#[test]
fn the_first_return_to_a_colour_takes_longer_and_a_refused_one_is_short() {
    let (mut h, mut k) = started();
    let ci = k.cur.unwrap();
    let mut back = |k: &mut Kernel| {
        let a = sys(&mut h, k, 0x28, [0x1000, 0], [0, 0, 0]).unwrap().a[2];
        let mut r = Regs::default();
        (r.d[0], r.a[2]) = (0x1000, a);
        k.extra_lines = 0;
        assert!(matches!(k.f_srtmem(ci, &mut r), Out::Done));
        k.extra_lines
    };
    assert_eq!((back(&mut k), back(&mut k)), (12, 0));
    let refused = Regs { ccr: 1, ..Default::default() };
    assert_eq!((k.cost_lines(0x29, 0, &refused), k.cost_lines(0x29, 0, &Regs::default())), (4, 18));
}

#[test]
fn an_abort_costs_by_the_play_it_ends_and_the_cartridge() {
    let (_, mut k) = started();
    let mut r = Regs::default();
    r.d[1] = 0x31;
    let plain = k.cost_lines(0x8E, 0x31, &r);
    k.cart = Some(Default::default());
    assert_eq!((plain, k.cost_lines(0x8E, 0x31, &r)), (17, 11));
}

#[test]
fn a_wait_for_the_display_returns_after_the_handler_of_the_armed_display_signal() {
    let mut p = Vec::new();
    let handler_at = 0x80;
    w(&mut p, 0x41FA);
    w(&mut p, (handler_at - 2) as u16);
    os9(&mut p, 0x09);
    w(&mut p, 0x41F9);
    l(&mut p, 0x8000);
    w(&mut p, 0x323C);
    w(&mut p, 0);
    os9(&mut p, 0x53);
    w(&mut p, 0x323C);
    w(&mut p, 4);
    moveq_l(&mut p, 2, 1);
    moveq_l(&mut p, 3, 1);
    os9(&mut p, 0x53);
    // move.l $7000,$7004: what the handler had written when the wait returned
    w(&mut p, 0x23F9);
    l(&mut p, 0x7000);
    l(&mut p, 0x7004);
    w(&mut p, 0x60FE);
    while p.len() < handler_at {
        w(&mut p, 0x4E71);
    }
    store_d(&mut p, 1, 0x7000);
    os9(&mut p, 0x1E);
    let (mut h, mut k) = boot_with(&p, &[]);
    for (i, c) in b"line_event\0".iter().enumerate() {
        h.bus.a[0x8000 + i] = *c;
    }
    k.cost = true;
    h.run_lines(&mut k, 400);
    let ci = k.procs.iter().flatten().find(|p| matches!(p.state, State::Event { .. })).unwrap().pid;
    k.ucm.ssig = Some((ci, 0x200, 0));
    h.bus.video_irq = true;
    h.run_lines(&mut k, 400);
    assert_eq!(u32::from_be_bytes(h.bus.a[0x7004..0x7008].try_into().unwrap()) & 0xFFFF, 0x200);
}

#[test]
fn a_sound_map_of_more_sectors_is_finished_when_its_last_sector_starts() {
    let (mut h, mut k) = boot_with(&[0x60, 0xFE], &[]);
    let mut r = Regs::default();
    (r.d[1], r.d[2], r.d[3], r.d[4]) = (0x3B, 0, 4, 54);
    assert!(matches!(k.ap_stat(&mut h, 1, &mut r, true), Out::Done));
    let desc = k.ucm.maps[0].desc;
    let addr = h.read_u32(desc + 10);
    h.write_u32(0x7000, 0);
    (r.d[2], r.d[3], r.a[0]) = (1, 1, 0x7000);
    assert!(matches!(k.ap_stat(&mut h, 1, &mut r, true), Out::Done));
    assert_eq!((h.read_u16(desc + 28), h.read_u32(desc + 18), h.read_u32(desc + 22)), (36, addr + 36 * 128, 0x7000));
    let sector = 4032 * 75 * 200_000 / 18900;
    h.bus.cycles += sector + MAP_START * h.cycles_per_line() as u64;
    k.run_map_out(&mut h);
    assert_eq!((h.read_u16(0x7000), h.read_u16(desc + 28), h.read_u32(desc + 18)), (0, 54, 0));
    h.bus.cycles += sector;
    k.run_map_out(&mut h);
    assert_eq!(h.read_u16(0x7000), 1, "the third sector starts");
    assert!(k.ucm.map_out.is_some(), "and still plays");
}

#[test]
fn a_cyclic_alarm_holds_up_the_call_in_progress() {
    let (mut h, mut k) = started();
    k.cost = true;
    let ci = k.cur.unwrap();
    let line = h.cycles_per_line() as u64;
    let due = h.cycles() + 10 * line;
    k.procs[ci].as_mut().unwrap().state = State::Delay(due);
    k.cur = None;
    let tick = k.tick(&mut h);
    let pid = k.procs[ci].as_ref().unwrap().pid;
    k.alarms.push(crate::kernel::Alarm { id: 1, pid, sig: 0x300, due: tick, period: 2, routine: None });
    k.run_alarms(&mut h);
    let State::Delay(t) = k.procs[ci].as_ref().unwrap().state else { panic!() };
    assert_eq!((t - due) / line, 18);
}

#[test]
fn a_call_hit_by_an_armed_display_signal_keeps_its_remaining_time() {
    let (mut h, mut k) = started();
    k.cost = true;
    let ci = k.cur.unwrap();
    let pid = k.procs[ci].as_ref().unwrap().pid;
    let line = h.cycles_per_line() as u64;
    let mut hit = |left: u64, armed: bool| {
        let now = h.cycles();
        k.cur = None;
        k.stolen = None;
        k.ucm.ssig = armed.then_some((pid, 0x200, 0));
        k.procs[ci].as_mut().unwrap().state = State::Delay(now + left * line);
        k.video_isr_start(&mut h);
        let State::Delay(t) = k.procs[ci].as_ref().unwrap().state else { panic!() };
        (t - now) / line
    };
    assert_eq!((hit(8, false), hit(8, true)), (13, 20));
    assert_eq!(hit(1, true), 14, "not before the signal is out");
}

#[test]
fn a_sound_map_create_costs_by_whole_sectors() {
    let (_, k) = started();
    let cost = |groups: u32| {
        let mut r = Regs::default();
        (r.d[1], r.d[2], r.d[4]) = (0x3B, 0, groups);
        k.cost_lines(0x8E, 0x3B, &r)
    };
    assert_eq!([1, 18, 19, 37, 54, 72, 92].map(cost), [67, 67, 94, 122, 122, 151, 208]);
}

#[test]
fn a_tick_just_before_the_display_interrupt_holds_its_signal_until_the_next_one() {
    let (mut h, mut k) = started();
    k.cost = true;
    let ci = k.cur.unwrap();
    let pid = k.procs[ci].as_ref().unwrap().pid;
    let line = h.cycles_per_line() as u64;
    let tick = Kernel::tick_cycles(&h);
    let mut due = |tenths: u64, computing: bool| {
        k.ucm.sig_due.clear();
        k.ucm.ssig = Some((pid, 0x200, 0));
        k.boot_tick = 0;
        h.bus.cycles = 10 * tick + 10 * line;
        k.video_at = 10 * tick + line * tenths / 10;
        k.video_held = Some(ci).filter(|_| computing && k.in_tick(&h));
        k.ucm_irq(&mut h, 10);
        (k.ucm.sig_due[0].0 - 10 * tick) / line
    };
    let next = tick / line + 3;
    assert_eq!([due(20, true), due(22, true), due(28, true), due(30, true), due(24, false)], [14, next, next, 14, 14]);
    drop(due);
    let held = 11 * tick + 3 * line;
    k.ucm.sig_due = vec![(held, pid, 0x200)];
    k.release_held_signal(&h, pid);
    assert_eq!(k.ucm.sig_due[0].0, h.bus.cycles, "a call of the title lets it through");
    for (kind, freed) in [(crate::play::Sector::Skipped, false), (crate::play::Sector::Copied, true)] {
        k.cur = Some(ci);
        k.ucm.sig_due = vec![(held, pid, 0x200)];
        k.sector_irq(&mut h, kind, 0);
        assert_eq!(k.ucm.sig_due[0].0 == h.bus.cycles, freed, "a disc sector's interrupt does too");
    }
    k.cur = Some(ci);
    k.ucm.sig_due = vec![(h.bus.cycles + 27 * line, pid, 0x200)];
    k.release_held_signal(&h, pid);
    assert_eq!(k.ucm.sig_due[0].0, h.bus.cycles + 27 * line, "an alarm's signal on its way keeps its time");
}

#[test]
fn a_title_that_sets_the_pointer_position_gets_no_signal_for_it() {
    let (mut h, mut k) = started();
    let ci = k.cur.unwrap();
    let pid = k.procs[ci].as_ref().unwrap().pid;
    k.field_start(&mut h);
    k.ucm.pt_sig = Some((pid, 0x282));
    let mut r = Regs::default();
    (r.d[1], r.d[2], r.d[3]) = (0x59, 3, 0x0180_01B5);
    k.vid_stat(&mut h, ci, &mut r, true);
    k.field_start(&mut h);
    assert!(k.ucm.pt_sig.is_some(), "still armed");
    h.set_pointer(10, 20);
    k.field_start(&mut h);
    assert!(k.ucm.pt_sig.is_none(), "a real move sends it");
}

#[test]
fn the_490_counts_short_pointer_moves_from_the_position_the_title_set() {
    let (mut h, mut k) = started();
    let ci = k.cur.unwrap();
    let read = |h: &mut TestHost, k: &mut Kernel| {
        let mut r = Regs::default();
        r.d[1] = 0x59;
        k.ss_pt(h, ci, 0, &mut r, false);
        (r.d[1] >> 16, r.d[1] & 0xFFFF)
    };
    h.set_pointer(580, 143);
    assert_eq!(read(&mut h, &mut k), (580, 143));
    h.bus.mono4 = true;
    h.set_pointer(384, 280);
    assert_eq!(read(&mut h, &mut k), (383, 279));
    h.set_pointer(580, 143);
    assert_eq!(read(&mut h, &mut k), (579, 142));
    let mut r = Regs::default();
    (r.d[1], r.d[3]) = (0x59, 0x012C_00C8);
    k.ss_pt(&mut h, ci, 3, &mut r, true);
    assert_eq!(read(&mut h, &mut k), (300, 200));
    h.set_pointer(606, 149);
    assert_eq!(read(&mut h, &mut k), (326, 206));
    h.set_pointer(767, 559);
    assert_eq!(read(&mut h, &mut k), (767, 559));
    h.set_pointer(766, 558);
    assert_eq!(read(&mut h, &mut k), (766, 558));
}

#[test]
fn a_signal_puts_the_interrupted_registers_on_the_title_stack() {
    let (mut h, mut k) = boot_with(&[0x60, 0xFE], &[]);
    h.run_lines(&mut k, 50);
    let ci = k.cur.unwrap();
    let before = save_regs(&h);
    k.procs[ci].as_mut().unwrap().icpt = Some((0x1234, 0x5678));
    k.procs[ci].as_mut().unwrap().pending.push_back(0x100);
    k.cost = false;
    k.try_deliver(&mut h, ci);
    let (now, sp) = (save_regs(&h), before.a[7] - 72);
    assert_eq!((now.a[7], now.a[6], now.d[1], now.pc), (sp, 0x5678, 0x100, 0x1234));
    assert_eq!((h.read_u32(sp + 4), h.read_u32(sp + 60), h.read_u16(sp + 64), h.read_u32(sp + 66)), (before.d[1], before.a[7], before.ccr as u16, before.pc));
    let mut r = now;
    k.f_rte(&mut h, ci, &mut r);
    let back = save_regs(&h);
    assert_eq!((back.a, back.d, back.pc), (before.a, before.d, before.pc));
}

#[test]
fn a_tick_just_before_the_display_interrupt_keeps_the_title_computing_until_the_next_one() {
    let (mut h, mut k) = started();
    k.cost = true;
    let ci = k.cur.unwrap();
    let mut other = k.new_sys_proc();
    (other.state, other.prio) = (State::Ready, 0xFFFF);
    let w = k.procs.len();
    k.procs.push(Some(other));
    let (line, tick) = (h.cycles_per_line() as u64, Kernel::tick_cycles(&h));
    let mut runs = |tenths: u64, later: u64| {
        k.boot_tick = 0;
        k.video_at = 10 * tick + line * tenths / 10;
        k.video_held = Some(ci).filter(|_| k.in_tick(&h));
        h.bus.cycles = 10 * tick + later * line;
        k.cur = None;
        k.schedule(&mut h);
        k.cur
    };
    assert_eq!([runs(24, 10), runs(24, 170), runs(40, 10)], [Some(ci), Some(w), Some(w)]);
}

#[test]
fn a_sector_change_of_a_sound_map_takes_time_from_the_running_title() {
    let (mut h, mut k) = started();
    k.cost = true;
    let ci = k.cur.unwrap();
    let mut r = Regs::default();
    (r.d[1], r.d[2], r.d[3], r.d[4]) = (0x3B, 0, 4, 54);
    assert!(matches!(k.ap_stat(&mut h, 1, &mut r, true), Out::Done));
    (r.d[2], r.d[3], r.a[0]) = (1, 1, 0x7000);
    assert!(matches!(k.ap_stat(&mut h, 1, &mut r, true), Out::Done));
    assert_eq!(k.cur, Some(ci));
    h.bus.cycles += 4032 * 75 * 200_000 / 18900 + MAP_START * h.cycles_per_line() as u64;
    k.run_map_out(&mut h);
    let State::Delay(t) = k.procs[ci].as_ref().unwrap().state else { panic!("the title still runs") };
    assert!((6..=7).contains(&((t - h.cycles()) / h.cycles_per_line() as u64)));
}

#[test]
fn the_signal_of_a_sound_map_started_by_the_interrupt_comes_after_its_time_is_taken_from_the_title() {
    let (mut h, mut k) = started();
    k.cost = true;
    let ci = k.cur.unwrap();
    let line = h.cycles_per_line() as u64;
    let mut r = Regs::default();
    (r.d[1], r.d[2], r.d[3], r.d[4]) = (0x3B, 0, 4, 18);
    assert!(matches!(k.ap_stat(&mut h, 1, &mut r, true), Out::Done));
    h.write_u32(0x7000, 0x0000_0133);
    for _ in 0..2 {
        (r.d[1], r.d[2], r.d[3], r.a[0]) = (0x3B, 1, 1, 0x7000);
        assert!(matches!(k.ap_stat(&mut h, 1, &mut r, true), Out::Done));
    }
    assert_eq!(k.ucm.map_out.as_ref().unwrap().due - h.cycles(), 4032 * 75 * 200_000 / 18900 + MAP_START * line);
    k.ucm.sig_due.clear();
    k.procs[ci].as_mut().unwrap().pending.clear();
    h.bus.cycles = k.ucm.map_out.as_ref().unwrap().due;
    k.run_map_out(&mut h);
    let State::Delay(t) = k.procs[ci].as_ref().unwrap().state else { panic!("the title still runs") };
    assert_eq!(((t - h.cycles()) / line, k.ucm.sig_due.len()), (38, 1));
    assert_eq!((k.ucm.sig_due[0].0 - h.cycles()) / line, 38);
}

#[test]
fn an_open_of_a_missing_name_takes_longer_and_does_not_read_its_mode_as_a_path() {
    let (mut h, mut k) = boot_with(&[0x60, 0xFE], &[]);
    h.run_lines(&mut k, 50);
    let lines = |mode: u32| {
        let mut r = Regs::default();
        (r.d[0], r.ccr) = (mode, 1);
        (k.open_lines(&r), k.open_saving_490(&r))
    };
    assert_eq!([lines(0), lines(1), lines(3), lines(0x81)], [(185, 0); 4]);
}

#[test]
fn the_first_open_of_the_display_takes_longer_on_the_490() {
    let (mut h, mut k) = started();
    for (j, b) in b"/vid\0".iter().enumerate() {
        h.write_u8(0x7000 + j as u32, *b);
    }
    let r = sys(&mut h, &mut k, 0x84, [3, 0], [0x7000, 0, 0]).unwrap();
    assert_eq!((k.open_lines(&r), k.open_saving_490(&r)), (242, -6));
    let r = sys(&mut h, &mut k, 0x84, [3, 0], [0x7000, 0, 0]).unwrap();
    assert_eq!((k.open_lines(&r), k.open_saving_490(&r)), (242, 18));
}

#[test]
fn an_event_signal_returns_the_value_before_it() {
    let (mut h, mut k) = boot_with(&[0x60, 0xFE], &[]);
    h.run_lines(&mut k, 50);
    let ci = k.cur.unwrap();
    for (i, c) in b"test_ev\0".iter().enumerate() {
        h.write_u8(0x9000 + i as u32, *c);
    }
    let mut r = Regs::default();
    (r.d[0], r.d[1], r.d[2], r.d[3], r.a[0]) = (0, 2, 0xFFFF, 1, 0x9000);
    assert!(matches!(k.f_event(&mut h, ci, &mut r), Out::Done));
    let id = r.d[0];
    for (func, value) in [(8, 0), (8, 1), (6, 2)] {
        (r.d[0], r.d[1]) = (id, func);
        assert!(matches!(k.f_event(&mut h, ci, &mut r), Out::Done));
        assert_eq!(r.d[1] & 0xFFFF, value);
    }
    let cost = |f: u16| k.cost_lines(0x53, f, &Regs::default());
    assert_eq!([0, 1, 2, 4, 6, 8].map(cost), [9, 3, 7, 4, 4, 4]);
}

#[test]
fn a_field_table_counts_up_to_its_stop_word() {
    let (mut h, _) = boot_with(&[0x60, 0xFE], &[]);
    for k in 0..150 {
        h.write_u32(0x9000 + k * 4, 0x1000_0000);
    }
    assert_eq!(Kernel::walked(&mut h, 0x9000, 150), 150);
    h.write_u32(0x9000 + 13 * 4, 0);
    assert_eq!(Kernel::walked(&mut h, 0x9000, 150), 14);
    assert_eq!(Kernel::walked(&mut h, 0x9000 + 13 * 4, 100), 1);
}

#[test]
fn a_read_of_an_nvram_file_takes_time_by_its_bytes() {
    let (mut h, mut k) = boot_with(&[0x60, 0xFE], &[]);
    h.run_lines(&mut k, 50);
    let ci = k.cur.unwrap();
    for (i, c) in b"/nvr/csd\0".iter().enumerate() {
        h.write_u8(0x9000 + i as u32, *c);
    }
    let mut r = Regs::default();
    (r.d[0], r.a[0]) = (1, 0x9000);
    assert!(matches!(k.io_call(&mut h, ci, 0x84, &mut r), Out::Done));
    k.extra_lines = 0;
    (r.d[1], r.a[0]) = (100, 0x9100);
    assert!(matches!(k.io_call(&mut h, ci, 0x89, &mut r), Out::Done));
    assert_eq!((r.d[1], k.extra_lines), (100, 55));
}

#[test]
fn an_open_of_an_nvram_file_takes_longer_behind_other_files() {
    let (mut h, mut k) = boot_with(&[0x60, 0xFE], &[]);
    h.run_lines(&mut k, 50);
    let ci = k.cur.unwrap();
    for (at, name) in [(0x9000, &b"/nvr/csd\0"[..]), (0x9020, b"/nvr/one\0"), (0x9040, b"/nvr/two\0")] {
        for (i, c) in name.iter().enumerate() {
            h.write_u8(at + i as u32, *c);
        }
    }
    let mut call = |k: &mut Kernel, code: u16, at: u32| {
        let mut r = Regs::default();
        (r.d[0], r.d[1], r.a[0]) = (1, 3, at);
        k.extra_lines = 0;
        (matches!(k.io_call(&mut h, ci, code, &mut r), Out::Done), k.extra_lines)
    };
    assert!(call(&mut k, 0x83, 0x9020).0 && call(&mut k, 0x83, 0x9040).0);
    assert!(!call(&mut k, 0x83, 0x9040).0, "the name exists");
    assert_eq!([0x9000, 0x9020, 0x9040].map(|a| call(&mut k, 0x84, a)), [(true, 0), (true, 24), (true, 37)]);
}

#[test]
fn a_library_of_the_system_stays_after_its_last_unlink() {
    let (mut h, mut k) = boot_with(&[0x60, 0xFE], &[]);
    h.run_lines(&mut k, 50);
    let ci = k.cur.unwrap();
    for (i, c) in b"math\0".iter().enumerate() {
        h.write_u8(0x9000 + i as u32, *c);
    }
    let mut r = Regs::default();
    (r.d[0], r.a[0]) = (15, 0x9000);
    assert!(matches!(k.f_tlink(&mut h, ci, &mut r), Out::Done));
    k.extra_lines = 0;
    let at = r.a[2];
    assert!(matches!(k.call(&mut h, ci, 0x02, &mut r), Out::Done));
    assert_eq!((k.dir.find_addr(at).is_some(), k.extra_lines), (true, 0));
}

#[test]
fn a_line_table_of_560_rows_takes_less_time_on_pal_without_a_cartridge() {
    let lines = |cart: bool| {
        let (mut h, mut k) = boot_with(&[0x60, 0xFE], &[]);
        h.run_lines(&mut k, 50);
        let ci = k.cur.unwrap();
        k.cost = true;
        k.cart = cart.then(Default::default);
        let mut r = k.procs[ci].as_ref().unwrap().regs;
        (r.d[1], r.d[2], r.d[4], r.d[5]) = (0x56, 6, 560, 0);
        let now = h.cycles();
        k.finish(&mut h, ci, 0x8E, 0x56, r, Out::Done);
        let State::Delay(t) = k.procs[ci].as_ref().unwrap().state else { panic!("the call takes no time") };
        (t - now) / h.cycles_per_line() as u64
    };
    // 334 and 322 by the rule for both standards
    assert_eq!((lines(false), lines(true)), (329, 323));
}

#[test]
fn unlinking_a_module_of_the_cartridge_rom_takes_longer() {
    let (mut h, mut k) = boot_with(&[0x60, 0xFE], &[]);
    h.run_lines(&mut k, 50);
    let ci = k.cur.unwrap();
    for (i, c) in b"math\0".iter().enumerate() {
        h.write_u8(0x9000 + i as u32, *c);
    }
    let mut r = Regs::default();
    (r.d[0], r.a[0]) = (15, 0x9000);
    assert!(matches!(k.f_tlink(&mut h, ci, &mut r), Out::Done));
    let i = k.dir.find_addr(r.a[2]).unwrap();
    r.a[2] = crate::cart::ROM + 0x100;
    (k.dir.entries[i].addr, k.dir.entries[i].links, k.extra_lines) = (r.a[2], 2, 0);
    assert!(matches!(k.call(&mut h, ci, 0x02, &mut r), Out::Done));
    assert_eq!(k.extra_lines, 15);
}

#[test]
fn a_line_read_counts_its_bytes_in_a_word() {
    let (mut h, mut k) = boot_with(&[0x60, 0xFE], &[]);
    h.run_lines(&mut k, 50);
    let ci = k.cur.unwrap();
    for (i, c) in b"/nvr/csd\0".iter().enumerate() {
        h.write_u8(0x9000 + i as u32, *c);
    }
    let mut time = |n: u32| {
        let mut r = Regs::default();
        (r.d[0], r.a[0]) = (1, 0x9000);
        assert!(matches!(k.io_call(&mut h, ci, 0x84, &mut r), Out::Done));
        k.extra_lines = 0;
        (r.d[1], r.a[0]) = (n, 0x9100);
        assert!(matches!(k.io_call(&mut h, ci, 0x8B, &mut r), Out::Done));
        k.extra_lines
    };
    assert_eq!(time(0xFFFF_0020), time(0x20));
}

#[test]
fn only_the_last_directory_of_the_disc_is_remembered() {
    let (mut h, mut k) = boot_with(&[0x60, 0xFE], &[]);
    let mut lines = |p: &str| k.new_dir_lines(&mut h, p, false);
    assert_eq!([lines("a.dat"), lines("cmds/b"), lines("CMDS/c"), lines("a.dat"), lines("/a.dat"), lines("cmds/b")], [0, 259, 0, 259, 0, 259]);
    assert!(k.dir_wait, "the open waits for the drive");
}

#[test]
fn a_directory_is_searched_sector_by_sector_from_its_start() {
    let (_, mut k) = boot_with(&[0x60, 0xFE], &[]);
    k.read_dir("", 0);
    // the order of Mutant Rampage: sectors 2, 1 and 3, then the last one again
    assert_eq!([1, 0, 2, 2].map(|s| k.read_dir("", s)), [1, 1, 2, 3]);
    assert_eq!(k.read_dir("cmds", 0), 1);
}

#[test]
fn a_call_that_ends_inside_a_line_takes_the_rest_off_the_next_one() {
    let (mut h, mut k) = started();
    k.cost = true;
    let ci = k.cur.unwrap();
    let line = h.cycles_per_line() as i64;
    k.procs[ci].as_mut().unwrap().state = State::Delay(h.cycles() - line as u64 / 4);
    k.on_scanline(&mut h);
    assert_eq!(k.procs[ci].as_ref().unwrap().late, line / 4);
    assert_eq!(k.carried(&h, ci, false), line / 4 - line / 2, "whole costs were taken half a line long");
    assert_eq!(k.carried(&h, ci, true), 0, "a call in system state keeps its time");
}

#[test]
fn a_computing_title_loses_most_of_a_line_more_to_its_display_signal() {
    let (mut h, mut k) = started();
    k.cost = true;
    let ci = k.cur.unwrap();
    let pid = k.procs[ci].as_ref().unwrap().pid;
    k.ucm.ssig = Some((pid, 0x200, 0));
    h.set_sr(0);
    k.video_isr_start(&mut h);
    assert_eq!(k.procs[ci].as_ref().unwrap().late, -(h.cycles_per_line() as i64 * 7 / 8));
}

#[test]
fn a_display_interrupt_early_in_a_play_command_puts_the_play_off() {
    let (mut h, mut k) = boot_with(&[0x60, 0xFE], &[]);
    k.cost = true;
    h.run_lines(&mut k, 50);
    let pid = k.procs.iter().position(|p| p.is_some()).unwrap();
    let line = h.cycles_per_line() as u64;
    let put_off = |k: &mut Kernel, h: &mut dyn Host, into: u64| {
        let due = h.cycles() + (crate::play::PLAY_START_LINES - into) * line;
        k.plays = vec![crate::play::Play { pid: pid as u16, pcb: 0x7000, path: 4, lbn: 10, start: 10, at: 10, sound: false, sound_end: 0, next_due: due, filled: Default::default(), counted: false, kind: Sector::Skipped }];
        k.procs[pid].as_mut().unwrap().state = State::Delay(h.cycles() + 10 * line);
        k.cur = None;
        k.video_isr_start(h);
        k.plays[0].next_due - due
    };
    assert_eq!(put_off(&mut k, &mut h, 4), 5 * line);
    assert_eq!(put_off(&mut k, &mut h, 17), 0);
    // a program that computes is not in the call any more: the time the interrupt takes from it says nothing about the play
    let due = h.cycles() + 2 * h.cycles_per_sector() as u64;
    k.plays[0].next_due = due;
    k.procs[pid].as_mut().unwrap().state = State::Ready;
    k.cur = Some(pid);
    k.video_isr_start(&mut h);
    assert!(matches!(k.procs[pid].as_ref().unwrap().state, State::Delay(_)));
    assert_eq!(k.plays[0].next_due, due);
}

#[test]
fn a_control_table_costs_by_its_length() {
    let (_h, k) = boot_with(&[0x60, 0xFE], &[]);
    let cost = |n: u32| {
        let mut r = Regs::default();
        (r.d[1], r.d[4]) = (0x56, n);
        k.cost_lines(0x8E, 0x56, &r)
    };
    assert_eq!((cost(3), cost(140), cost(350)), (23, 33, 49));
}

#[test]
fn a_process_descriptor_read_costs_by_its_bytes() {
    let (_h, k) = boot_with(&[0x60, 0xFE], &[]);
    let cost = |n: u32| {
        let mut r = Regs::default();
        r.d[1] = n;
        k.cost_lines(0x18, 0, &r)
    };
    assert_eq!((cost(0x800), cost(0x1000), cost(0x400)), (41, 41, 21));
}

#[test]
fn a_programs_own_pool_serves_a_request_in_fewer_lines() {
    let (mut h, mut k) = started();
    let ci = k.cur.unwrap();
    let (a, n) = k.mem.alloc_user(0, 0x900).unwrap();
    let mut ret = Regs::default();
    ret.d[0] = n;
    ret.a[2] = a;
    assert!(matches!(k.call(&mut h, ci, 0x29, &mut ret), Out::Done));
    assert_eq!(k.cost_lines(0x29, 0, &ret), 9, "a driver's block goes to the pool of the program");
    let mut ask = Regs::default();
    ask.d[0] = 0x800;
    assert!(matches!(k.call(&mut h, ci, 0x28, &mut ask), Out::Done));
    assert_eq!((ask.a[2], k.cost_lines(0x28, 0, &ask)), (a + 0x100, 8));
    ask.d[0] = 0x800;
    assert!(matches!(k.call(&mut h, ci, 0x28, &mut ask), Out::Done));
    assert_eq!(k.cost_lines(0x28, 0, &ask), 14, "too large for what is left of the pool");
}

#[test]
fn the_table_of_contents_goes_to_the_callers_buffer_up_to_its_length() {
    let (mut h, mut k) = started();
    let ci = k.cur.unwrap();
    let pi = k.io.open_path(crate::io::Dev::CdRaw { pos: 0 });
    k.procs[ci].as_mut().unwrap().paths.push(Some(pi));
    let path = k.procs[ci].as_ref().unwrap().paths.len() as u32 - 1;
    for i in 0..32 {
        h.write_u8(0x7000 + i, 0xEE);
    }
    let mut r = Regs::default();
    (r.d[0], r.d[1], r.d[2], r.a[0]) = (path, 0x3A, 12, 0x7000);
    assert!(matches!(k.call(&mut h, ci, 0x8E, &mut r), Out::Done));
    let got: Vec<u8> = (0..14).map(|i| h.read_u8(0x7000 + i)).collect();
    assert_eq!(got, [1, 0xA0, 1, 0, 0, 1, 0xA1, 1, 0, 0, 1, 0xA2, 0xEE, 0xEE]);
}

#[test]
fn a_long_computation_gets_back_the_part_of_a_line_at_the_next_interrupt() {
    let (_, k) = started();
    let mut p = k.procs[k.cur.unwrap()].clone().unwrap();
    p.late = 300;
    assert_eq!((p.pay_back(10_000, 2_000), p.late), (11_700, 0));
    p.late = 2_500;
    assert_eq!((p.pay_back(10_000, 2_000), p.late), (10_000, 500), "what does not fit stays for the next one");
}

#[test]
fn a_red_book_sector_takes_more_on_the_490() {
    let lost = |mono4: bool| {
        let (mut h, mut k) = boot_with(&[0x60, 0xFE], &[]);
        h.bus.mono4 = mono4;
        h.run_lines(&mut k, 50);
        let ci = k.cur.unwrap();
        k.cost = true;
        let start = h.cycles();
        k.sector_irq(&mut h, Sector::Music, 0);
        match k.procs[ci].as_ref().unwrap().state {
            State::Delay(t) => (t - start) as f64 / h.cycles_per_line() as f64,
            _ => 0.0,
        }
    };
    assert_eq!((lost(false), lost(true)), (8.1, 9.7));
}

#[test]
fn red_book_sectors_follow_the_running_sector_clock_on_the_490() {
    let (mut h, mut k) = boot_with(&[0x60, 0xFE], &[]);
    h.bus.mono4 = true;
    for start in [1_000_000, 1_123_456, 1_199_999] {
        h.bus.cycles = start;
        k.ss_cdda(&mut h, 0, 3, 0x7000);
        let due = k.cdda.as_ref().unwrap().next_due;
        let cps = h.cycles_per_sector() as u64;
        assert_eq!(due % cps, 0);
        assert!(due >= start + cps + 29 * h.cycles_per_line() as u64);
    }
}

#[test]
fn the_window_of_a_held_wake_lies_earlier_on_the_490() {
    let (mut h, mut k) = started();
    k.cost = true;
    let line = h.cycles_per_line() as u64;
    let tick = Kernel::tick_cycles(&h);
    k.boot_tick = 0;
    k.video_held = k.cur;
    let mut held = |mono4: bool, hundredths: u64| {
        h.bus.mono4 = mono4;
        k.video_at = 10 * tick + line * hundredths / 100;
        h.bus.cycles = k.video_at;
        k.slice_end = k.tick(&h) + 2;
        k.in_tick(&h)
    };
    assert_eq!([130, 150, 230, 250].map(|x| held(true, x)), [false, true, true, false]);
    assert_eq!([200, 220, 280, 300].map(|x| held(false, x)), [false, true, true, false]);
}

#[test]
fn a_fresh_time_slice_and_a_music_sector_move_the_window_of_a_held_wake() {
    let (mut h, mut k) = started();
    k.cost = true;
    h.bus.ntsc = true;
    let (line, tick, cps) = (h.cycles_per_line() as u64, Kernel::tick_cycles(&h), h.cycles_per_sector() as u64);
    k.boot_tick = 0;
    let mut held = |hundredths: u64, ticks: u64, sector: Option<u64>| {
        k.video_at = 10 * tick + line * hundredths / 100;
        h.bus.cycles = k.video_at;
        k.slice_end = k.tick(&h) + ticks;
        k.cdda = sector.map(|s| crate::play::Cdda { block: 0, lba: 0, left: 5, next_due: k.video_at + cps - s * line / 10 });
        k.in_tick(&h)
    };
    assert_eq!([held(230, 2, None), held(90, 2, None), held(230, 1, None), held(90, 1, None)], [true, false, false, true]);
    assert_eq!([held(1035, 2, None), held(1035, 2, Some(139)), held(435, 2, Some(64)), held(205, 2, Some(103))], [false, true, true, false]);
}

#[test]
fn an_ntsc_player_scales_the_pointer_to_480_lines_and_counts_from_the_origin() {
    let (mut h, mut k) = started();
    let ci = k.cur.unwrap();
    let mut call = |h: &mut TestHost, sub: u32, v: u32, set: bool| {
        let mut r = Regs::default();
        (r.d[1], r.d[2], r.d[3]) = (0x59, sub, v);
        k.vid_stat(h, ci, &mut r, set);
        r.d[1]
    };
    h.bus.ptr = (384, 280, 0);
    assert_eq!(call(&mut h, 0, 0, false), 0x0180_0118, "PAL keeps the device's lines");
    h.bus.ntsc = true;
    for (y, seen) in [(0, 0), (30, 26), (45, 39), (100, 86), (280, 240), (519, 445), (530, 454), (559, 479)] {
        h.bus.ptr.1 = y;
        assert_eq!(call(&mut h, 0, 0, false) & 0xFFFF, seen);
    }
    call(&mut h, 4, 0x0000_FFD8, true);
    h.bus.ptr.1 = 335;
    assert_eq!(call(&mut h, 0, 0, false) & 0xFFFF, 327);
    for y in [40, 332, 465, 519] {
        call(&mut h, 3, 0x0100_0000 | y, true);
        assert_eq!(call(&mut h, 0, 0, false), 0x0100_0000 | y, "a set position reads back");
    }
}

#[test]
fn the_library_exit_closes_the_standard_paths_and_keeps_the_others() {
    let (mut h, mut k) = started();
    let ci = k.cur.unwrap();
    let term = k.io.open_path(crate::io::Dev::Term);
    let vid = k.io.open_path(crate::io::Dev::Vid);
    k.procs[ci].as_mut().unwrap().paths = vec![None, Some(term), None, Some(vid)];
    let mut r = Regs::default();
    k.cio_call(&mut h, ci, 0x2B, &mut r);
    assert_eq!(k.procs[ci].as_ref().unwrap().paths, vec![None, None, None, Some(vid)]);
    assert!(k.io.paths[term].is_none() && k.io.paths[vid].is_some());
}

#[test]
fn a_c_stream_writes_a_file_and_reads_it_back() {
    let (mut h, mut k) = started();
    let ci = k.cur.unwrap();
    let base = k.mem.alloc(0, 0x400).unwrap().0;
    for (at, t) in [(0, "/nvr/test"), (0x20, "r"), (0x28, "w"), (0x30, "a"), (0x40, "hello stream")] {
        t.bytes().chain([0]).enumerate().for_each(|(i, b)| h.write_u8(base + at + i as u32, b));
    }
    let mut call = |h: &mut TestHost, func: u16, d0: u32, d1: u32, more: [u32; 2]| {
        let mut r = Regs::default();
        (r.d[0], r.d[1], r.a[7]) = (d0, d1, base + 0x200);
        more.iter().enumerate().for_each(|(i, v)| h.write_u32(base + 0x204 + 4 * i as u32, *v));
        assert!(matches!(k.cio_call(h, ci, func, &mut r), crate::kernel::Out::Done));
        r.d[0]
    };
    assert_eq!(call(&mut h, 0x00, base, base + 0x20, [0; 2]), 0, "no such file");
    let f = call(&mut h, 0x00, base, base + 0x28, [0; 2]);
    assert_eq!(call(&mut h, 0x0F, base + 0x40, 4, [3, f]), 3);
    assert_eq!(call(&mut h, 0x15, f, 0, [0; 2]), 0);
    let f = call(&mut h, 0x00, base, base + 0x30, [0; 2]);
    assert_eq!(call(&mut h, 0x12, b'!' as u32, f, [0; 2]), b'!' as u32);
    assert_eq!(call(&mut h, 0x15, f, 0, [0; 2]), 0);
    let f = call(&mut h, 0x00, base, base + 0x20, [0; 2]);
    assert_eq!(call(&mut h, 0x04, f, 6, [0, 0]), 0);
    assert_eq!(call(&mut h, 0x06, base + 0x100, 1, [20, f]), 7);
    let got: Vec<u8> = (0..7).map(|i| h.read_u8(base + 0x100 + i)).collect();
    assert_eq!(got, b"stream!");
    assert_eq!(call(&mut h, 0x09, f, 0, [0; 2]), u32::MAX, "end of the file");
    assert_eq!(call(&mut h, 0x16, f, 0, [0; 2]), 13);
    assert_eq!(call(&mut h, 0x15, f, 0, [0; 2]), 0);
    assert_eq!(call(&mut h, 0x15, f, 0, [0; 2]), u32::MAX, "closed already");
    assert_eq!(call(&mut h, 0x18, base, 0, [0; 2]), u32::MAX, "not there, but back to the caller");
}

#[test]
fn stopping_a_sound_map_returns_when_the_sector_that_sounds_ends() {
    let (mut h, mut k) = started();
    let ci = k.cur.unwrap();
    k.extra_lines = 0;
    let mut r = Regs::default();
    (r.d[1], r.d[2]) = (0x3B, 2);
    k.ap_stat(&mut h, ci, &mut r, true);
    assert_eq!(k.extra_lines, 0, "nothing sounds");
    k.ucm.map_out = Some(crate::ucm::MapOut { idx: 0, group: 18, due: h.cycles() + 162 * h.cycles_per_line() as u64, left: 1, asy: 0, pid: 3, signalled: false, queued: false });
    k.ap_stat(&mut h, ci, &mut r, true);
    assert!(k.extra_lines == 162 && k.ucm.map_out.is_none());
}

#[test]
fn a_set_system_variable_keeps_its_value_and_returns_the_old_one() {
    let (mut h, mut k) = started();
    let ci = k.cur.unwrap();
    let mut call = |d1: u32, d2: u32| {
        let mut r = Regs::default();
        (r.d[0], r.d[1], r.d[2]) = (0x0002_08A6, d1, d2);
        k.call(&mut h, ci, 0x27, &mut r);
        r.d[2]
    };
    assert_eq!([call(2, 0xFFFF), call(2, 0x0101_0000), call(2, 0x1234), call(0x8000_0002, 0), call(0x8000_0002, 0)], [0, 0xFFFF, 0, 0x1234, 0x1234]);
}

#[test]
fn an_unselected_sector_interrupts_on_the_490_only() {
    let lost = |mono4: bool, kind: Sector| {
        let (mut h, mut k) = boot_with(&[0x60, 0xFE], &[]);
        h.bus.mono4 = mono4;
        h.run_lines(&mut k, 50);
        let ci = k.cur.unwrap();
        k.cost = true;
        let start = h.cycles();
        k.sector_irq(&mut h, kind, 0);
        match k.procs[ci].as_ref().unwrap().state {
            State::Delay(t) => (t - start) as f64 / h.cycles_per_line() as f64,
            _ => 0.0,
        }
    };
    assert_eq!((lost(false, Sector::Skipped), lost(true, Sector::Skipped), lost(true, Sector::Heard)), (0.0, 5.5, 5.5));
}

#[test]
fn a_second_display_interrupt_during_the_first_costs_a_call_six_lines() {
    let ends = |again: bool| {
        let (mut h, mut k) = boot_with(&[0x60, 0xFE], &[]);
        h.run_lines(&mut k, 50);
        let ci = k.cur.take().unwrap();
        k.cost = true;
        let line = h.cycles_per_line() as u64;
        let start = h.cycles();
        k.procs[ci].as_mut().unwrap().state = State::Delay(start + 100 * line);
        h.bus.video_irq = true;
        h.run_lines(&mut k, 3);
        h.bus.video_irq = again;
        h.run_lines(&mut k, 20);
        match k.procs[ci].as_ref().unwrap().state {
            State::Delay(t) => (t - start) / line,
            _ => 0,
        }
    };
    assert_eq!(ends(true) - ends(false), 6);
}

#[test]
fn a_sector_for_a_buffer_that_is_still_full_ends_the_play_with_an_overrun() {
    let (mut h, mut k) = boot_with(&[0x60, 0xFE], &[]);
    h.run_lines(&mut k, 50);
    let mut raw = [0x55u8; crate::host::SECTOR_RAW];
    (raw[17], raw[18]) = (0, 0x08);
    h.bus.sectors = vec![raw, raw];
    h.write_u16(0x7002, 0x0284);
    h.write_u32(0x7004, 2);
    h.write_u32(0x7008, 1);
    // the data list of channel 0 at 0x7100, its one buffer block at 0x7200
    h.write_u32(0x7016, 0x7100);
    h.write_u32(0x7100, 0x7200);
    h.write_u8(0x7200, 1);
    h.write_u32(0x720A, 0x7400);
    h.write_u32(0x720E, 1);
    let now = h.cycles();
    k.plays.push(crate::play::Play { pid: 2, pcb: 0x7000, path: 4, lbn: 0, start: 0, at: 0, sound: false, sound_end: 0, next_due: now, filled: Default::default(), counted: false, kind: Sector::Skipped });
    k.run_plays(&mut h);
    assert!(k.plays.is_empty());
    assert_eq!((h.read_u16(0x7000), h.read_u16(0x7002)), (0x8108, 0xF4));
    assert_eq!(h.read_u8(0x7400), 0, "nothing goes into the full buffer");
    assert_eq!((k.ucm.sig_due[0].0 - now) / h.cycles_per_line() as u64, 10, "the signal does not wait for a copy");
}

#[test]
fn nvram_files_are_made_with_their_size_deleted_and_followed_when_they_move() {
    let (mut h, mut k) = boot_with(&[0x60, 0xFE], &[]);
    h.run_lines(&mut k, 50);
    let ci = k.cur.unwrap();
    let mut call = |k: &mut Kernel, n: u16, name: &str, d: [u32; 3]| {
        for (i, c) in name.bytes().chain([0]).enumerate() {
            h.write_u8(0x9000 + i as u32, c);
        }
        let mut r = Regs::default();
        r.d[..3].copy_from_slice(&d);
        r.a[0] = 0x9000;
        match k.io_call(&mut h, ci, n, &mut r) {
            Out::Err(e) => Err(e),
            _ => Ok(r.d),
        }
    };
    let one = call(&mut k, 0x83, "/nvr/one", [3, 0x1B, 20]).unwrap()[0];
    assert_eq!(call(&mut k, 0x8D, "", [one, 2, 0]).unwrap()[2], 20);
    assert_eq!(call(&mut k, 0x83, "/nvr/one", [3, 0x1B, 20]).unwrap_err(), 0xDA);
    let two = call(&mut k, 0x83, "/nvr/two", [3, 0x1B, 0]).unwrap()[0];
    k.extra_lines = 0;
    call(&mut k, 0x8A, "first", [one, 5, 0]).unwrap();
    let inside = std::mem::take(&mut k.extra_lines);
    call(&mut k, 0x8A, "two", [two, 3, 0]).unwrap();
    assert!(k.extra_lines > inside + 80, "a write that grows the file takes longer");
    // the first file grows and goes behind the second, both paths follow
    call(&mut k, 0x8E, "", [one, 2, 40]).unwrap();
    assert_eq!(call(&mut k, 0x8D, "", [one, 2, 0]).unwrap()[2], 40);
    assert_eq!(call(&mut k, 0x8D, "", [two, 2, 0]).unwrap()[2], 3);
    assert_eq!(call(&mut k, 0x87, "/nvr/two", [2, 0, 0]).unwrap_err(), 0xFD);
    call(&mut k, 0x8F, "", [two, 0, 0]).unwrap();
    call(&mut k, 0x87, "/nvr/two", [2, 0, 0]).unwrap();
    assert_eq!(call(&mut k, 0x87, "/nvr/two", [2, 0, 0]).unwrap_err(), 0xD8);
    assert_eq!(call(&mut k, 0x84, "/nvr/two", [1, 0, 0]).unwrap_err(), 0xD8);
    assert_eq!(call(&mut k, 0x8D, "", [one, 2, 0]).unwrap()[2], 40);
    // csd and the file, 32 bytes each
    let dir = call(&mut k, 0x84, "/nvr", [0x81, 0, 0]).unwrap()[0];
    assert_eq!(call(&mut k, 0x89, "", [dir, 256, 0]).unwrap()[1], 64);
    assert_eq!(call(&mut k, 0x89, "", [dir, 256, 0]).unwrap_err(), 0xD3);
}

#[test]
fn a_disc_path_gives_the_file_managers_device_class() {
    let (mut h, mut k) = boot_with(&[0x60, 0xFE], &[]);
    h.run_lines(&mut k, 50);
    let ci = k.cur.unwrap();
    for (i, c) in b"/cd/cdi_t\0".iter().enumerate() {
        h.write_u8(0x9000 + i as u32, *c);
    }
    let mut r = Regs::default();
    (r.d[0], r.a[0]) = (1, 0x9000);
    assert!(matches!(k.io_call(&mut h, ci, 0x84, &mut r), Out::Done));
    (r.d[1], r.a[0]) = (0, 0x9100);
    assert!(matches!(k.io_call(&mut h, ci, 0x8D, &mut r), Out::Done));
    assert_eq!((h.read_u8(0x9100), h.read_u8(0x9100 + 18)), (5, b'c'));
}

#[test]
fn a_high_resolution_table_keeps_the_even_lines_before_the_odd_ones() {
    let (mut h, mut k) = boot_with(&[0x60, 0xFE], &[]);
    let mut dc = |h: &mut TestHost, k: &mut Kernel, sub: u16, d: [u32; 5]| {
        let mut r = Regs::default();
        r.d[3..].copy_from_slice(&d);
        assert!(!matches!(k.ss_dc(h, 2, sub, &mut r), Out::Err(_)), "function {sub}");
        r.d[0] & 0xFFFF
    };
    let lct = dc(&mut h, &mut k, 0x06, [0, 474, 1, 0, 0]);
    let fct = dc(&mut h, &mut k, 0x00, [0, 15, 1, 0, 0]);
    let l = k.ucm.lcts[0].clone();
    assert_eq!((l.rows, l.high), (238, true));
    for (line, v) in [(0, 0xD000_0001), (1, 0xD000_0002), (473, 0xD000_0003)] {
        dc(&mut h, &mut k, 0x0A, [lct, line, 0, v, 0]);
    }
    let row = |n: u32| l.addr + n * crate::ucm::ROW_BYTES;
    assert_eq!([row(0), row(238), row(238 + 236)].map(|a| h.read_u32(a)), [0xD000_0001, 0xD000_0002, 0xD000_0003]);
    assert_eq!(dc(&mut h, &mut k, 0x09, [lct, 473, 0, 0, 0]), 3);
    dc(&mut h, &mut k, 0x0C, [fct, lct, 0, 0, 0]);
    dc(&mut h, &mut k, 0x0E, [fct, 0, 0, 0, 0]);
    // each field runs its own copy of the field table, which goes on into its own half of the line table
    let base = crate::layout::PLANE_A;
    let (first, second) = (h.read_u32(base + 0x404) & 0x3F_FFFF, h.read_u32(base + 0x400) & 0x3F_FFFF);
    assert_eq!(second - first, 26 * 4);
    let link = |h: &mut TestHost, a: u32| h.read_u32(base + a + 15 * 4) & 0x3F_FFFF;
    assert_eq!((link(&mut h, first), link(&mut h, second)), (row(1) - base, row(239) - base));
    let mut w = Regs::default();
    (w.d[3], w.d[5], w.a[0]) = (fct, 1, 0x9000);
    h.write_u32(0x9000, 0xC300_0001);
    k.ss_dc(&mut h, 2, 0x02, &mut w);
    assert_eq!([first, second].map(|a| h.read_u32(base + a)), [0xC300_0001; 2]);
}

#[test]
fn the_interlace_mode_changes_when_the_call_returns() {
    let (mut h, mut k) = boot_with(&[0x60, 0xFE], &[]);
    let mut r = Regs::default();
    r.d[3] = 1;
    assert!(matches!(k.ss_dc(&mut h, 2, 0x0F, &mut r), Out::Block(_)));
    let (due, on) = k.ucm.intl.unwrap();
    assert!(on && due > h.cycles());
    k.run_interlace(&mut h);
    assert!(k.ucm.intl.is_some());
    k.ucm.intl = Some((h.cycles(), on));
    k.run_interlace(&mut h);
    assert!(k.ucm.intl.is_none());
}

#[test]
fn a_chain_costs_by_its_block_and_its_initialized_data() {
    let (mut h, mut k) = boot_with(&[0x60, 0xFE], &[]);
    let module = 0x9000;
    for (o, v) in [(4, 0x200), (0x40, 0x100), (0x104, 65284)] {
        h.write_u32(module + o, v);
    }
    assert_eq!(k.chain_lines(&mut h, module, 67376), 205 + 67376 / 104 + 65284 / 117);
    k.cart = Some(Default::default());
    assert_eq!(k.chain_lines(&mut h, module, 67376), 205 + 67376 / 136 + 65284 / 170);
}

#[test]
fn a_memory_colour_counts_in_a_load_only_with_bit_7_of_the_mode() {
    assert_eq!((crate::err::E_NORAM, crate::err::E_MEMFUL, crate::err::E_KWNMOD), (237, 207, 231));
    let color = |d0: u32, d1: u32| Kernel::load_color(&Regs { d: [d0, d1, 0, 0, 0, 0, 0, 0], ..Default::default() });
    assert_eq!((color(0x81, 1), color(0x80, 0x81), color(4, 1), color(0, 0x96)), (1, 0x81, 0, 0));
}

#[test]
fn a_name_ends_at_a_colon() {
    let (mut h, _) = boot_with(&[0x60, 0xFE], &[]);
    for (i, b) in b"/ap:\rV=\"1.1\":\0".iter().enumerate() {
        h.write_u8(0x9000 + i as u32, *b);
    }
    assert_eq!(crate::kernel::cstr(&mut h, 0x9000, 64), "/ap");
}

#[test]
fn a_cartridge_interrupt_lengthens_a_short_call_unless_a_signal_waits() {
    let (mut h, mut k) = boot_with(&[0x60, 0xFE], &[]);
    h.run_lines(&mut k, 50);
    let ci = k.cur.unwrap();
    let line = h.cycles_per_line() as u64;
    let mut hit = |k: &mut Kernel, lines: u64, signal: bool, mask: u32| {
        let due = h.cycles() + lines * line;
        let p = k.procs[ci].as_mut().unwrap();
        p.state = State::Delay(due);
        p.mask = mask as _;
        p.pending.clear();
        if signal {
            p.pending.push_back(0x100);
        }
        k.guest_irq_in_call(&mut h, None);
        let State::Delay(t) = k.procs[ci].as_ref().unwrap().state else { panic!() };
        t - due
    };
    assert_eq!(hit(&mut k, 7, false, 0), line * 48 / 10);
    assert_eq!(hit(&mut k, 7, true, 0), 0);
    assert_eq!(hit(&mut k, 7, true, 1), line * 48 / 10, "a masked signal waits on");
    assert_eq!(hit(&mut k, 400, false, 0), 0);
}

#[test]
fn a_display_signal_asked_for_just_before_the_interrupt_waits_for_the_next() {
    let (mut h, mut k) = boot_with(&[0x60, 0xFE], &[]);
    h.run_lines(&mut k, 50);
    let (ci, line) = (k.cur.unwrap() as u16, h.cycles_per_line() as u64);
    k.cost = true;
    for (before, sent) in [(12, true), (4, false)] {
        (k.ucm.ssig, k.ucm.ssig_at, k.video_at) = (Some((ci, 0x200, 0)), h.cycles(), h.cycles() + before * line);
        k.ucm.sig_due.clear();
        k.ucm_irq(&mut h, 0);
        assert_eq!((k.ucm.sig_due.len() == 1, k.ucm.ssig.is_none()), (sent, sent), "{before} lines before");
    }
}

#[test]
fn the_second_of_two_cartridge_interrupts_takes_less_from_a_computing_program() {
    let (mut h, mut k) = boot_with(&[0x60, 0xFE], &[]);
    h.run_lines(&mut k, 50);
    let ci = k.cur.unwrap();
    let line = h.cycles_per_line() as u64;
    for (stolen, tenths) in [(Some(ci), 24), (None, 34)] {
        k.procs[ci].as_mut().unwrap().state = State::Ready;
        (k.cost, k.busy, k.stolen) = (true, Some(ci), stolen);
        k.guest_irq_in_call(&mut h, None);
        let State::Delay(t) = k.procs[ci].as_ref().unwrap().state else { panic!() };
        assert_eq!(t - h.cycles(), line * tenths / 10);
    }
}

#[test]
fn a_picture_address_in_any_column_of_the_first_line_ends_the_running_list() {
    let (mut h, mut k) = boot_with(&[0x60, 0xFE], &[]);
    h.run_lines(&mut k, 4);
    let ci = k.cur.unwrap();
    let mut dc = |sub: u16, d: [u32; 4]| {
        let mut r = Regs::default();
        (r.d[1], r.d[2], r.d[3], r.d[4], r.d[5], r.d[6]) = (0x56, sub as u32, d[0], d[1], d[2], d[3]);
        assert!(!matches!(k.ss_dc(&mut h, ci, sub, &mut r), Out::Err(_)));
        r.d[0] & 0xFFFF
    };
    let fct = dc(0x00, [0, 20, 0, 0]);
    let lct = dc(0x06, [0, 0x230, 0, 0]);
    dc(0x0C, [fct, lct, 0, 0]);
    dc(0x0E, [fct, 0, 0, 0]);
    // the first line of Lost Eden's title picture
    for (col, v) in [0xC000_1513, 0x7800_0402, 0x4003_1C70].into_iter().enumerate() {
        dc(0x0A, [lct, 0, col as u32, v]);
    }
    let run = k.ucm.fcts.iter().find(|f| f.id as u32 == fct).unwrap().run.0;
    let tail: Vec<u32> = (21..30).map(|n| h.read_u32(run + n * 4)).collect();
    assert_eq!(tail, [0xC000_1513, 0x7800_0402, 0x1000_0000, 0x1000_0000, 0x1000_0000, 0x1000_0000, 0x1000_0000, 0x1000_0000, 0x5003_1C70]);
}

#[test]
fn a_send_that_makes_the_signal_queue_longer_than_ever_takes_more_time() {
    let (mut h, mut k) = boot_with(&[0x60, 0xFE], &[]);
    h.run_lines(&mut k, 50);
    let pid = k.cur.unwrap();
    k.cost = true;
    k.procs[pid].as_mut().unwrap().icpt = Some((0x6000, 0));
    let line = h.cycles_per_line() as u64;
    let due = h.cycles() + 28 * line;
    let mut send = |k: &mut Kernel| {
        let room = k.queue_room(&mut h, pid as u16, due);
        k.ucm.sig_due.push((due + room * line, pid as u16, 0x104));
        room
    };
    assert_eq!((send(&mut k), send(&mut k)), (0, 11));
    // the first signal waits too
    assert_eq!(k.ucm.sig_due[0].0, due + 11 * line);
    k.ucm.sig_due.clear();
    assert_eq!((send(&mut k), send(&mut k), send(&mut k)), (0, 0, 11));
}

#[test]
fn a_program_goes_on_sooner_when_the_title_s_event_routine_wakes_no_process() {
    // lines the computing program loses to a display interrupt whose routine returns at once, with and without a system process it woke
    let lost = |woke: bool| {
        let (mut h, mut k) = boot_with(&[0x60, 0xFE], &[]);
        h.run_lines(&mut k, 50);
        let ci = k.cur.take().unwrap();
        let line = h.cycles_per_line() as u64;
        (k.cost, k.video_at) = (true, h.cycles());
        k.procs[ci].as_mut().unwrap().state = State::Delay(h.cycles() + 13 * line);
        if woke {
            let mut p = k.new_sys_proc();
            (p.pid, p.sysnum) = (3, true);
            k.procs.resize_with(4, || None);
            k.procs[3] = Some(p);
        }
        k.hook_ends(&mut h);
        let State::Delay(t) = k.procs[ci].as_ref().unwrap().state else { panic!() };
        (t - h.cycles()) / line
    };
    assert_eq!((lost(true), lost(false) < 5), (13, true));
}

#[test]
fn the_disc_driver_s_alarm_lengthens_the_call_it_lands_in() {
    let after = |alarm: u64| {
        let (mut h, mut k) = boot_with(&[0x60, 0xFE], &[]);
        h.run_lines(&mut k, 50);
        let ci = k.cur.take().unwrap();
        (k.cost, k.boot_tick, k.last_tick) = (true, 0, u64::MAX);
        k.disc_alarm = k.tick_count(&h) % 500 + alarm;
        let line = h.cycles_per_line() as u64;
        let due = h.cycles() + 20 * line;
        k.procs[ci].as_mut().unwrap().state = State::Delay(due);
        k.on_scanline(&mut h);
        let State::Delay(t) = k.procs[ci].as_ref().unwrap().state else { panic!("no call in progress") };
        (t - due) as f64 / line as f64
    };
    assert_eq!((after(0), after(1)), (18.0, 2.5));
}

// A title opens both devices of the generated cartridge ROM and closes them; the ROM's own 68000 file manager and driver answer.
#[test]
fn the_generated_cartridge_rom_runs_on_this_system() {
    let source = "
start     lea $7000,a4
          lea mv(pc),a0
          bsr.s open
          lea ma(pc),a0
          bsr.s open
          moveq #3,d0
          bsr.s close
          moveq #4,d0
          bsr.s close
.stay     bra.s .stay
open      moveq #3,d0
          os9 $84
          bra.s step
close     os9 $8F
step      bcs.s step
          addq.b #1,(a4)
.wait     tst.b 1(a4)
          beq.s .wait
          clr.b 1(a4)
          rts
mv        dc.b \"/mv\",0
ma        dc.b \"/ma\",0
";
    let (code, _) = crate::rom::asm68::assemble(source, 0, &[]).unwrap();
    let (mut h, mut k) = boot_with(&code, &[]);
    h.bus.dvc = vec![0; 0x20_0000];
    h.bus.dvc[0x14_0000..0x18_0000].copy_from_slice(&crate::rom::build(false).unwrap());
    assert_eq!(k.scan_cartridge(&mut h), 13);
    assert!(k.mem.alloc(0x90, 0x78000).is_some());
    h.write_u16(0x7000, 0);
    k.try_start(&mut h);
    let mut seen = Vec::new();
    for step in 1..=4 {
        for _ in 0..2000 {
            if h.read_u8(0x7000) == step {
                break;
            }
            h.run_lines(&mut k, 1);
        }
        let c = k.cart.as_ref().unwrap();
        let s: Vec<u32> = c.gdevs.iter().map(|d| d.stat.0).collect();
        assert!(s.iter().all(|&a| a == 0 || a == s[s.len() - 1]), "one storage for one port: {s:X?}");
        seen.push((h.read_u8(0x7000), c.gpaths.iter().flatten().count(), s.iter().filter(|&&a| a != 0).count()));
        h.write_u8(0x7001, 1);
    }
    assert_eq!(seen, [(1, 1, 1), (2, 2, 2), (3, 1, 1), (4, 0, 0)]);
}

#[test]
fn a_library_call_answered_by_a_cartridge_driver_returns_as_the_library_does() {
    let (mut h, mut k) = boot_with(&[0x60, 0xFE], &[]);
    h.run_lines(&mut k, 50);
    let ci = k.cur.unwrap();
    h.write_u32(0x9000, 0x0012_3456);
    let mut at = Regs::default();
    (at.d[0], at.d[1], at.a[7]) = (0x9100, 3, 0x9000);
    let mut answer = |func: u16, pos: u32, d0: u32, d1: u32, ccr: u8| {
        k.procs[ci].as_mut().unwrap().lib = Some((func, (pos, at)));
        let mut x = Regs::default();
        (x.d[0], x.d[1], x.ccr) = (d0, d1, ccr as _);
        let r = k.cio_result(&mut h, ci, x);
        assert_eq!((r.pc, r.a[7]), (0x0012_3456, 0x9004));
        r.d[0]
    };
    assert_eq!(answer(0x1E, 0, 8, 3, 0), 8);
    assert_eq!(answer(0x1E, 0, 8, 0xDD, 1), 0xFFFF_FFFF);
    assert_eq!(answer(0x23, 0, 8, 100, 0), 100);
    assert_eq!(answer(0x27, 77, 8, 0, 0), 77);
    assert_eq!(answer(0x2A, 0, 8, 0, 0), 0);
    let plain = Regs { pc: 0x500, ..Regs::default() };
    assert_eq!(k.cio_result(&mut h, ci, plain).pc, 0x500);
}

#[test]
fn the_c_library_reads_a_directory() {
    let (mut h, mut k) = boot_with(&[0x60, 0xFE], &[("ONE.DAT;1", b"1"), ("AVSEQ01.DAT;1", b"2")]);
    k.try_start(&mut h);
    let ci = k.cur.unwrap();
    let base = k.mem.alloc(0, 0x400).unwrap().0;
    b"/cd/\0/cd/none\0".iter().enumerate().for_each(|(i, b)| h.write_u8(base + i as u32, *b));
    let mut call = |h: &mut TestHost, func: u16, d0: u32| {
        let mut r = Regs::default();
        (r.d[0], r.a[7]) = (d0, base + 0x200);
        assert!(matches!(k.cio_call(h, ci, func, &mut r), crate::kernel::Out::Done));
        r.d[0]
    };
    assert_eq!(call(&mut h, 0x2D, base + 5), 0, "no such directory");
    let d = call(&mut h, 0x2D, base);
    assert_ne!(d, 0);
    let mut names = Vec::new();
    for _ in 0..9 {
        match call(&mut h, 0x2E, d) {
            0 => break,
            e => names.push(crate::kernel::cstr(&mut h, e + 8, 32)),
        }
    }
    assert!(names.starts_with(&[".".into(), "..".into()]) && names.ends_with(&["ONE.DAT;1".into(), "AVSEQ01.DAT;1".into()]), "{names:?}");
    assert_eq!(call(&mut h, 0x2F, d), 0);
    assert_ne!(call(&mut h, 0x2E, d), 0, "from the start again");
    assert_eq!((call(&mut h, 0x2C, d), call(&mut h, 0x2C, d), call(&mut h, 0x2E, d)), (0, u32::MAX, 0));
}

#[test]
fn the_c_library_starts_a_program_through_the_callers_function() {
    let (mut h, mut k) = boot_with(&[0x60, 0xFE], &[]);
    k.try_start(&mut h);
    let ci = k.cur.unwrap();
    let base = k.mem.alloc(0, 0x400).unwrap().0;
    b"cdi_audiopro\0\0  13636194\0\x003\x002\0".iter().enumerate().for_each(|(i, b)| h.write_u8(base + i as u32, *b));
    let argv = base + 0x100;
    for (i, v) in [base, base + 14, base + 26, base + 28, 0].into_iter().enumerate() {
        h.write_u32(argv + i as u32 * 4, v);
    }
    let sp = base + 0x300;
    for (i, v) in [0x1234, argv, 0, 0, 0x200, 8].into_iter().enumerate() {
        h.write_u32(sp + i as u32 * 4, v);
    }
    let mut r = Regs::default();
    (r.d[0], r.d[1], r.a[7]) = (0x5678, base, sp);
    assert!(matches!(k.cio_call(&mut h, ci, 0x32, &mut r), crate::kernel::Out::Done));
    assert_eq!((h.read_u32(r.a[7]), r.d[0], r.d[1]), (0x5678, base, 0x3E));
    let args: Vec<u32> = (2..8).map(|i| h.read_u32(r.a[7] + i * 4)).collect();
    assert_eq!(args[1..], [0, 0, 0, 0x200, 8]);
    let block: String = (0..0x3E).map(|i| format!("{:02X}", h.read_u8(args[0] + i))).collect();
    // observed (CD-i Demonstration Disc on the 220): the block of this very start
    assert_eq!(block, "20203133363336313934203320320000FC01000000166364695F617564696F70726F0000000D00000000000000000000000B0000000D0000000000000000");
    // the function's return pops itself and lands behind the block; LEA 24(A7),A7 leaves the caller's return address on top
    assert_eq!(h.read_u32(r.a[7] + 4), args[0] + 0x3E);
    assert_eq!(r.a[7] + 8 + 24, sp);
}

#[test]
fn a_named_pipe_carries_bytes_and_signals_its_reader() {
    let (mut h, mut k) = boot_with(&[0x60, 0xFE], &[]);
    k.try_start(&mut h);
    let ci = k.cur.unwrap();
    let base = k.mem.alloc(0, 0x400).unwrap().0;
    b"/pipe/state\0".iter().enumerate().for_each(|(i, b)| h.write_u8(base + i as u32, *b));
    let mut call = |h: &mut TestHost, code: u16, d0: u32, d1: u32, d2: u32, a0: u32| {
        let mut r = Regs::default();
        (r.d[0], r.d[1], r.d[2], r.a[0]) = (d0, d1, d2, a0);
        let o = k.io_call(h, ci, code, &mut r);
        (o, r)
    };
    assert!(matches!(call(&mut h, 0x84, 3, 0, 0, base).0, Out::Err(0xD8)), "no such pipe yet");
    let (_, a) = call(&mut h, 0x83, 3, 3, 0, base);
    assert!(matches!(call(&mut h, 0x83, 3, 3, 0, base).0, Out::Err(0xDA)), "the name exists");
    let (_, b) = call(&mut h, 0x84, 3, 0, 0, base);
    assert_ne!(a.d[0], b.d[0]);
    assert!(matches!(call(&mut h, 0x89, b.d[0], 5, 0, base + 0x100).0, Out::Block(_)), "the reader waits");
    assert!(matches!(call(&mut h, 0x8D, b.d[0], 1, 0, base).0, Out::Err(0xF6)));
    assert!(matches!(call(&mut h, 0x8A, a.d[0], 5, 0, base).0, Out::Done));
    assert_eq!(call(&mut h, 0x8D, b.d[0], 1, 0, base).1.d[1], 5);
    let (o, r) = call(&mut h, 0x89, b.d[0], 5, 0, base + 0x100);
    assert!(matches!(o, Out::Done) && r.d[1] == 5);
    assert_eq!((0..5).map(|i| h.read_u8(base + 0x100 + i)).collect::<Vec<_>>(), b"/pipe");
    assert!(matches!(call(&mut h, 0x8F, a.d[0], 0, 0, 0).0, Out::Done));
    assert!(matches!(call(&mut h, 0x89, b.d[0], 5, 0, base + 0x100).0, Out::Err(0xD3)), "nobody is left to write");
}

#[test]
fn the_c_library_reads_values_from_a_string() {
    let (mut h, mut k) = boot_with(&[0x60, 0xFE], &[]);
    k.try_start(&mut h);
    let ci = k.cur.unwrap();
    let base = k.mem.alloc(0, 0x400).unwrap().0;
    b"64, -7 name 1F\0%d,%hd %s %x\0".iter().enumerate().for_each(|(i, b)| h.write_u8(base + i as u32, *b));
    let mut r = Regs::default();
    (r.d[0], r.d[1], r.a[7]) = (base, base + 15, base + 0x200);
    for i in 0..4 {
        h.write_u32(base + 0x204 + i * 4, base + 0x100 + i * 16);
    }
    assert!(matches!(k.cio_call(&mut h, ci, 0x1A, &mut r), Out::Done));
    assert_eq!((r.d[0], h.read_u32(base + 0x100), h.read_u16(base + 0x110), h.read_u32(base + 0x130)), (4, 64, 0xFFF9, 0x1F));
    assert_eq!((0..5).map(|i| h.read_u8(base + 0x120 + i)).collect::<Vec<_>>(), b"name\0");
    r.d[0] = base + 14;
    assert!(matches!(k.cio_call(&mut h, ci, 0x1A, &mut r), Out::Done));
    assert_eq!(r.d[0], 0xFFFF_FFFF, "an empty string");
}

#[test]
fn the_math_library_gives_the_logged_results() {
    let (mut h, mut k) = boot_with(&[0x60, 0xFE], &[]);
    let mut call = |h: &mut TestHost, func: u16, d: [u32; 4]| {
        let mut r = Regs::default();
        r.d[..4].copy_from_slice(&d);
        r.a[0] = 0x9000;
        let o = k.math_call(h, func, &mut r);
        (matches!(o, Out::Done), r.d, r.ccr as u32 & 15, r.a[0])
    };
    // observed (three programs on the 220): function, operands, result
    for (func, d, want) in [
        (0x06u16, [0x41FC_0003u32, 0x3FC9_999A, 0, 0], vec![0x4204_4CCEu32]),
        (0x0B, [0x427C_0000, 0x4220_0000, 0, 0], vec![0x3FC9_999A]),
        (0x10, [0x3FE0_0000, 0, 0x3FD2_79A7, 0x4590_331C], vec![0x3FCB_0CB1, 0x74DF_99C8]),
        (0x11, [0xC1A8_EB24, 0x5C00_0000, 0, 0], vec![0xC1A8_EB24, 0x5E00_0000]),
        (0x12, [0x3FF8_EB24, 0x5CBE_E3A7, 0x41D0_0000, 0], vec![0x41D8_EB24, 0x5CBE_E3A7]),
        (0x13, [0x3FFB_B67A, 0xE858_4CAA, 0x4018_0000, 0], vec![0x3FD2_79A7, 0x4590_331C]),
        (0x1F, [0x23, 0, 0, 0], vec![0x420C_0000]),
        (0x20, [0x4000_0000, 0, 0, 0], vec![0x41D0_0000, 0]),
        (0x23, [0x4233_FFFD, 0, 0, 0], vec![0x2C]),
        (0x24, [0x41A8_EB24, 0x5E00_0000, 0, 0], vec![0x0C75_922F]),
        (0x28, [0x3E00_0000, 0, 0, 0], vec![0x3000_0000]),
        (0x2A, [0xC1A8_EB24, 0x5CBE_E3A7, 0, 0], vec![0xC1A8_EB24, 0x5C00_0000, 0xBFD7_DC74, 0xE000_0000]),
        (0x30, [0x3FF0_0000, 0, 0x3D06_849B, 0x86A1_2B9C], vec![0x3FF8_EB24, 0x5CBE_E3A7]),
        (0x36, [0x4008_0000, 0, 0x3D06_849B, 0x86A1_2B9C], vec![0x3FFB_B67A, 0xE858_4CAA]),
    ] {
        let (ok, got, _, _) = call(&mut h, func, d);
        assert!(ok);
        // the original's own rounding may differ in the last bits of a double
        let near = got[..want.len()].iter().zip(&want).enumerate().all(|(i, (a, b))| if i % 2 == 1 { a.abs_diff(*b) < 8 } else { a == b });
        assert!(near, "{func:02X}: {:08X?} for {want:08X?}", &got[..want.len()]);
    }
    let two = [0x4000_0000, 0, 0x4008_0000, 0];
    assert_eq!(call(&mut h, 0x14, two).2, 8, "the second is larger");
    assert_eq!(call(&mut h, 0x14, [two[0], 0, two[0], 0]).2, 4);
    assert_eq!((call(&mut h, 0x02, [0xFFFF_FFF9, 2, 0, 0]).1[0], call(&mut h, 0x03, [0xFFFF_FFF9, 2, 0, 0]).1[0]), (0xFFFF_FFFD, 0xFFFF_FFFF));
    assert_eq!((call(&mut h, 0x02, [5, 0, 0, 0]).1[0], call(&mut h, 0x02, [5, 0, 0, 0]).2), (0x7FFF_FFFF, 2));
    b"-12.5e1x".iter().enumerate().for_each(|(i, b)| h.write_u8(0x9000 + i as u32, *b));
    let (ok, d, _, a0) = call(&mut h, 0x1A, [0; 4]);
    assert_eq!((ok, d[0], d[1], a0), (true, 0xC05F_4000, 0, 0x9007));
    assert!(!call(&mut h, 0x18, [0; 4]).0, "no digit first");
    let text = |h: &mut TestHost| (0..11).map(|i| h.read_u8(0x9000 + i) as char).collect::<String>();
    assert_eq!(call(&mut h, 0x1B, [0xFFFF_FFFE, 0, 0, 0]).2, 8);
    assert_eq!(text(&mut h), "0000000002\0");
    let (_, d, n, _) = call(&mut h, 0x1E, [0xC05F_4000, 0, 0x0001_0008, 0]);
    assert_eq!((d[0], n, &text(&mut h)[..5]), (3, 8, "1250\0"));
    assert!(!call(&mut h, 0x36, [0xC000_0000, 0, 0, 0]).0, "no root of a negative number");
}

#[test]
fn the_title_has_ended_when_it_and_the_programs_it_started_are_gone() {
    let mut p = Vec::new();
    moveq_l(&mut p, 0, 4);
    os9(&mut p, 0x0A);
    w(&mut p, 0x7200);
    os9(&mut p, 0x06);
    let (mut h, mut k) = boot_with(&p, &[]);
    assert!(!k.title_ended(), "not before the application has started");
    h.run_lines(&mut k, 100);
    assert!(!k.title_ended(), "a sleeping title runs");
    h.run_lines(&mut k, 1500);
    assert!(k.title_ended());
    k.started = false;
    assert!(!k.title_ended(), "a start-up program of the cartridge that is gone is no title");
    k.started = true;
    let (mut h2, mut other) = boot_with(&[0x60, 0xFE], &[]);
    h2.run_lines(&mut other, 100);
    k.procs.push(other.procs[2].take());
    assert!(!k.title_ended(), "a program the title started still runs");
}

#[test]
fn an_abort_on_the_490_waits_for_a_sound_map_in_its_last_sector_but_one() {
    let (mut h, mut k) = boot_with(&[0x60, 0xFE], &[]);
    h.bus.mono4 = true;
    k.cost = true;
    let line = h.cycles_per_line() as u64;
    // a map of three sectors of 18.9 kHz mono
    let mut r = Regs::default();
    (r.d[1], r.d[3], r.d[4]) = (0x3B, 4, 54);
    assert!(matches!(k.ap_stat(&mut h, 1, &mut r, true), Out::Done));
    (r.d[1], r.d[2], r.d[3], r.a[0]) = (0x3B, 1, 1, 0x8000);
    assert!(matches!(k.ap_stat(&mut h, 1, &mut r, true), Out::Done));
    let (t0, sector) = (h.bus.cycles, 4032 * 75 * h.cycles_per_sector() as u64 / 18900);
    let mut wait = |lines: u64| {
        h.bus.cycles = t0 + lines * line;
        k.run_map_out(&mut h);
        k.map_wait_490(&mut h) as u64
    };
    assert_eq!((wait(100), wait(3200)), (0, 0), "the first sector sounds");
    for at in [3600, 6700] {
        let end = at + wait(at);
        assert!((3 * sector / line..3 * sector / line + 340).contains(&end), "the abort at {at} ends at {end}");
    }
    assert_eq!((wait(6950), wait(9900)), (0, 0), "the last sector sounds");
}

#[test]
fn an_open_waits_for_the_drive_between_two_parts_of_computing() {
    let (mut h, mut k) = started();
    k.cost = true;
    let ci = k.cur.unwrap();
    let line = h.cycles_per_line() as u64;
    let now = h.cycles();
    let p = k.procs[ci].as_mut().unwrap();
    (p.state, p.drive) = (State::Delay(now), Some((218 * line, 25 * line)));
    k.on_scanline(&mut h);
    assert!(matches!(k.procs[ci].as_ref().unwrap().state, State::Disc(t) if t == now + 218 * line));
    k.procs[ci].as_mut().unwrap().state = State::Disc(now);
    k.on_scanline(&mut h);
    let p = k.procs[ci].as_ref().unwrap();
    assert!(matches!(p.state, State::Delay(t) if t == now + 25 * line) && p.drive.is_none());
}

#[test]
fn an_exit_counts_the_cartridge_paths_it_has_closed() {
    assert_eq!([0, 0xFFFF_FFFF, EXIT_MARK, EXIT_MARK + 1, EXIT_MARK + 2].map(Kernel::exit_closed), [0, 0, 0, 1, 2]);
}

#[test]
fn a_fork_returns_early_for_its_own_child_only() {
    let (mut h, mut k) = started();
    k.cost = true;
    let c = k.cur.unwrap();
    let parent = (0..k.procs.len()).find(|&i| i != c && k.procs[i].is_some()).unwrap_or_else(|| {
        k.procs.push(k.procs[c].clone());
        k.procs.len() - 1
    });
    k.procs[parent].as_mut().unwrap().state = State::Delay(u64::MAX);
    let due = |k: &Kernel| match k.procs[parent].as_ref().unwrap().state { State::Delay(t) => t, _ => 0 };
    k.forking = Some((parent, c));
    k.fork_returns(&mut h, parent, 5);
    assert_eq!(due(&k), u64::MAX, "only the new program's own calls count");
    k.fork_returns(&mut h, c, 5);
    assert_eq!((due(&k), k.forking), (h.cycles() + 5 * h.cycles_per_line() as u64, None));
}

#[test]
fn an_alarm_set_just_before_a_tick_counts_from_that_tick() {
    let (mut h, mut k) = boot_with(&[0x60, 0xFE], &[]);
    h.run_lines(&mut k, 50);
    let ci = k.cur.unwrap();
    let line = h.cycles_per_line() as u64;
    let mut due = |h: &mut TestHost, k: &mut Kernel| {
        let mut r = Regs::default();
        (r.d[1], r.d[2], r.d[3]) = (1, 0x100, 2);
        assert!(matches!(k.call(h, ci, 0x56, &mut r), Out::Done));
        k.alarms.last().unwrap().due
    };
    let next = k.tick(&h);
    while k.tick(&h) == next {
        h.run_lines(&mut k, 1);
    }
    assert_eq!(due(&mut h, &mut k), next + 3, "just after a tick");
    while k.tick_at(&h, h.cycles() + 10 * line) == next + 1 {
        h.run_lines(&mut k, 1);
    }
    assert_eq!((k.tick(&h), due(&mut h, &mut k)), (next + 1, next + 4), "ten lines before the next one");
}

#[test]
fn a_fork_runs_the_new_program_first_when_the_parents_two_ticks_are_over() {
    let (mut h, mut k) = started();
    k.cost = true;
    k.boot_tick = 0;
    let c = k.cur.unwrap();
    let (tick, line) = (Kernel::tick_cycles(&h), h.cycles_per_line() as u64);
    k.ran.0 = usize::MAX;
    h.bus.cycles = 20 * tick + 10 * line;
    k.procs[c].as_mut().unwrap().state = State::Ready;
    k.schedule(&mut h);
    assert_eq!([k.child_first(&h, 170), k.child_first(&h, 320)], [false, true], "one tick inside the call, two inside it");
    h.bus.cycles += 100 * line;
    k.schedule(&mut h);
    assert!(!k.child_first(&h, 170), "still before the first tick");
    h.bus.cycles += 60 * line;
    assert!(k.child_first(&h, 170), "a call in between starts nothing new");
}

#[test]
fn a_pointer_call_that_starts_just_before_the_field_meets_the_new_report() {
    for (lines, late) in [(4, true), (5, false)] {
        let (mut h, mut k) = started();
        k.cost = true;
        let c = k.cur.unwrap();
        let mut r = Regs::default();
        h.bus.ptr = (10, 20, 0);
        k.ss_pt(&mut h, c, 0, &mut r, false);
        k.procs[c].as_mut().unwrap().regs.d[1] = r.d[1];
        h.bus.cycles += lines * h.cycles_per_line() as u64;
        h.bus.ptr = (300, 200, 1);
        k.field_start(&mut h);
        let d = k.procs[c].as_ref().unwrap().regs.d;
        assert_eq!(d[1], if late { (300 << 16) | 200 } else { (10 << 16) | 20 }, "{lines} lines");
        assert_eq!(d[0] & 1, late as u32, "{lines} lines");
        r.d[3] = (50 << 16) | 60;
        k.ss_pt(&mut h, c, 3, &mut r, true);
        h.bus.cycles += lines * h.cycles_per_line() as u64;
        h.bus.ptr = (400, 300, 1);
        k.field_start(&mut h);
        k.ss_pt(&mut h, c, 0, &mut r, false);
        assert_eq!(r.d[1], if late { (50 << 16) | 60 } else { (400 << 16) | 300 }, "{lines} lines");
    }
}

#[test]
fn a_copied_sector_signals_sooner_with_a_cartridge_and_the_players_driver() {
    let lost = |cart: bool, signals: usize| {
        let (mut h, mut k) = boot_with(&[0x60, 0xFE], &[]);
        h.run_lines(&mut k, 50);
        let ci = k.cur.unwrap();
        k.cost = true;
        if cart {
            k.cart = Some(Default::default());
        }
        let start = h.cycles();
        k.sector_irq(&mut h, Sector::Copied, signals);
        match k.procs[ci].as_ref().unwrap().state {
            State::Delay(t) => (t - start) as f64 / h.cycles_per_line() as f64,
            _ => 0.0,
        }
    };
    assert_eq!((lost(false, 1), lost(true, 1)), (23.8, 21.0));
    assert_eq!(lost(true, 0), 16.0, "without a signal as before");
}

// A program in system state that goes through the reset code starts the player anew on the original.
#[test]
fn a_jump_through_the_reset_code_ends_the_title() {
    let (mut h, mut k) = started();
    h.run_lines(&mut k, 20);
    assert!(!k.title_ended());
    h.cpu.pc = crate::layout::ROM_BASE + 0x416;
    k.on_trap(&mut h, crate::stubrom::TRAP_BOOT);
    assert!(k.title_ended() && k.cur.is_none());
}
