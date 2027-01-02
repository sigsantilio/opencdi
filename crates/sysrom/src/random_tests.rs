// Random system calls from a title, with plausible and wild arguments; no call may panic or take long on the host.
use crate::host::*;
use crate::kernel::*;
use crate::testhost::TestHost;
use std::panic::{catch_unwind, AssertUnwindSafe};

struct Rng(u64);
impl Rng {
    fn next(&mut self) -> u32 { self.0 ^= self.0 << 13; self.0 ^= self.0 >> 7; self.0 ^= self.0 << 17; (self.0 >> 16) as u32 }
    fn of(&mut self, n: usize) -> usize { self.next() as usize % n }
}

fn value(r: &mut Rng, seen: &[u32]) -> u32 {
    match r.of(12) {
        0..=2 => r.of(12) as u32,
        3 => [0xFFFF_FFFF, 0xFFFF, 0x7FFF_FFFF, 0x8000_0000, 0x8000, 0x7FFF, 0xFFFF_FFFE, 0x1_0000][r.of(8)],
        4 => r.next(),
        5 => 0x7000 + 2 * r.of(0x380) as u32,
        6 => r.of(0x10_0000) as u32,
        7 => r.of(0x300) as u32,
        8 => 1 << r.of(32),
        _ if !seen.is_empty() => seen[r.of(seen.len())],
        _ => 0,
    }
}

fn run(seed: u64, n: usize, build: &dyn Fn() -> (TestHost, Kernel)) -> Option<String> {
    let mut r = Rng(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1);
    crate::testhost::BOARD.set((seed & 1 != 0, seed & 2 != 0));
    let (mut h, mut k) = build();
    k.cost = seed & 4 != 0;
    let mut seen: Vec<u32> = vec![];
    let mut last = vec![];
    for _ in 0..n {
        let call = match r.of(10) { 0..=4 => [0x8E, 0x8D, 0x56, 0x8E][r.of(4)], 5 | 6 => 0x80 + r.of(16) as u16, 7 => [0x53, 0x28, 0x29, 0x5C, 0x00, 0x01][r.of(6)], _ => r.of(0x60) as u16 };
        if call == 0x06 || call == 0x05 && r.of(8) != 0 { continue; }
        let mut regs = Regs { pc: 0x7802, ..save_regs(&h) };
        for i in 0..8 { regs.d[i] = value(&mut r, &seen); }
        for i in 0..3 { regs.a[i] = if r.of(4) != 0 { 0x7000 + 2 * r.of(0x300) as u32 } else { value(&mut r, &seen) }; }
        if matches!(call, 0x8D | 0x8E) {
            regs.d[0] = r.of(7) as u32;
            regs.d[1] = match r.of(6) { 0 => 0x56, 1 => 0x100 + r.of(0x42) as u32, 2 => r.of(0x40) as u32, 3 => [0x2D, 0x31, 0x3B, 0x52, 0x51, 0x59, 0x56, 0x1A, 0x3A, 0x3D][r.of(10)], 4 => 0x56, _ => value(&mut r, &seen) };
            if regs.d[1] == 0x56 && r.of(5) != 0 { regs.d[2] = r.of(0x22) as u32; }
        }
        // names, lists and numbers in the title's buffer
        for _ in 0..r.of(6) {
            let at = 0x7000 + 4 * r.of(0x180) as u32;
            match r.of(3) {
                0 => for (j, b) in [&b"/cd/a"[..], b"ma", b"/ma", b"/mv", b"/vid", b"/ptr", b"/nvr/x", b"/cd/cdi_t", b"/nil", b"/kb1", b"ucm", b"/cd", b"/nvr", b"/cd0/ma\r"][r.of(14)].iter().chain(&[0]).enumerate() { h.write_u8(at + j as u32, *b) },
                _ => { let v = value(&mut r, &seen); h.write_u32(at, v) }
            }
        }
        for (i, w) in [0x4E40, call, 0x60FE].iter().enumerate() { h.write_u16(0x7800 + 2 * i as u32, *w); }
        regs.sup = false;
        // now and then a call of the C library or the maths library, whose module this title has linked
        let trap = match r.of(8) { 0 => crate::cio::CIO_TRAP, 1 => crate::math::MATH_TRAP, _ => 0 };
        if trap == crate::cio::CIO_TRAP {
            h.write_u16(0x7802, r.of(0x50) as u16);
            regs.a[7] = regs.a[7].wrapping_sub(16);
            h.write_u32(regs.a[7], 0x7804);
            for i in 1..4 { let v = value(&mut r, &seen); h.write_u32(regs.a[7] + 4 * i, v); }
        } else if trap != 0 {
            h.write_u16(0x7802, r.of(0x50) as u16);
        }
        load_regs(&mut h, &regs);
        last.push(format!("trap {trap} call {call:02X} d {:X?} a {:X?}", regs.d, &regs.a[..3]));
        if last.len() > 5 { last.remove(0); }
        let done = catch_unwind(AssertUnwindSafe(|| {
            k.on_trap(&mut h, trap);
            for _ in 0..700 {
                if k.cur.is_some() && h.pc() == 0x7804 && h.sr() & 0x2000 == 0 { return true; }
                h.run_lines(&mut k, 1);
            }
            false
        }));
        // a title writes over the NVRAM
        if r.of(40) == 0 { let n = h.bus.nvram.len().min(0x400); for _ in 0..r.of(8) { let (at, v) = (8 + r.of(n - 8), r.next() as u8); h.bus.nvram[at] = v; } }
        match done {
            Err(_) => return Some(format!("the system panics after {last:#?}")),
            Ok(false) => {
                let Some(p) = k.procs.get_mut(2).and_then(|p| p.as_mut()).filter(|p| !matches!(p.state, State::Dead(_))) else { return None };
                (p.state, p.regs.sup) = (State::Ready, false);
                k.busy = None;
                k.cur = None;
                k.schedule(&mut h);
            }
            Ok(true) => for i in 0..8 { if r.of(3) == 0 { seen.push(h.d(i)) } if i < 3 && r.of(3) == 0 { seen.push(h.a(i)) } },
        }
        if seen.len() > 40 { seen.drain(..20); }
    }
    None
}

// Longer runs: SEEDS=from:count; the failure names the seed and the last calls.
#[test]
fn random_calls_of_a_title_never_bring_the_system_down() {
    let seeds = std::env::var("SEEDS").unwrap_or("0:60".into());
    let (from, count) = seeds.split_once(':').map(|(a, b)| (a.parse::<u64>().unwrap(), b.parse::<u64>().unwrap())).unwrap();
    for seed in from..from + count {
        let build = crate::kernel_tests::started;
        if let Some(m) = run(seed, 400, &build) {
            panic!("seed {seed}: {m}");
        }
    }
    crate::testhost::BOARD.set((false, false));
}
