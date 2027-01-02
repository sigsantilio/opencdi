// The C I/O trap library bound with F$TLink: functions run on the host behind user trap 13.
use crate::err::*;
use crate::host::*;
use crate::kernel::{cstr, Kernel, Out};

pub const CIO_TRAP: u8 = 13;
// Longest text the formatted calls read or build.
const TEXT_MOST: usize = 0x8000;
pub const CIO_VERSION_CLEAR: u16 = 0;
pub const MATH_TRAP: u8 = 15;

// Static storage of the C I/O library's trap handler.
const CIO_STATIC: u32 = 0x1600;

impl Kernel {
    // F$TLink: binds `cio` (trap 13); the version cell is cleared (version handshake).
    pub fn f_tlink(&mut self, h: &mut dyn Host, ci: usize, r: &mut Regs) -> Out {
        let name = cstr(h, r.a[0], 64);
        if name == "math" && (r.d[0] & 0xFFFF) == MATH_TRAP as u32 {
            return self.tlink_builtin(h, r, "math", 0x0B00);
        }
        if name != "cio" {
            return self.tlink_handler(h, ci, r);
        }
        if (r.d[0] & 0xFFFF) as u8 != CIO_TRAP {
            return Out::Err(E_MNF);
        }
        let i = match self.dir.find("cio") {
            Some(i) => i,
            None => {
                let m = crate::module::build("cio", 0x0B00, 0x8001, 0, 0, 0, &[0x4E, 0x75]);
                match self.enter_library(h, &m) {
                    Ok(i) => i,
                    Err(e) => return Out::Err(e),
                }
            }
        };
        // Binding the library takes 0x1600 bytes of general memory for the process.
        if let Some((a, s)) = self.mem.alloc_user(0, CIO_STATIC) {
            self.srq_blocks.push((ci, a, s));
        }
        // A program may store 9 as a long at (a3) before the bind and test it after; the handler clears it for values below 10.
        if r.a[3] != 0 && h.read_u32(r.a[3]) < 10 {
            h.write_u32(r.a[3], CIO_VERSION_CLEAR as u32);
        }
        let e = &self.dir.entries[i];
        r.a[1] = e.addr + e.hdr.exec;
        r.a[2] = e.addr;
        r.a[0] = r.a[0].wrapping_add(name.len() as u32);
        Out::Done
    }

    // Binds a library the kernel implements itself: a header-only module so a later link finds it.
    fn tlink_builtin(&mut self, h: &mut dyn Host, r: &mut Regs, name: &str, type_lang: u16) -> Out {
        let i = match self.dir.find(name) {
            Some(i) => i,
            None => {
                let m = crate::module::build(name, type_lang, 0x8001, 0, 0, 0, &[0x4E, 0x75]);
                match self.enter_library(h, &m) {
                    Ok(i) => i,
                    Err(e) => return Out::Err(e),
                }
            }
        };
        let e = &self.dir.entries[i];
        r.a[1] = e.addr + e.hdr.exec;
        r.a[2] = e.addr;
        r.a[0] = r.a[0].wrapping_add(name.len() as u32);
        Out::Done
    }

    // A library stays when its last user unlinks it, as one in a player's ROM does.
    fn enter_library(&mut self, h: &mut dyn Host, m: &[u8]) -> Result<usize, u16> {
        let i = self.enter_modules(h, m)?;
        self.dir.entries[i].block = None;
        Ok(i)
    }

    fn cio_alloc(&mut self, h: &mut dyn Host, ci: usize, n: u32) -> u32 {
        let Some((a, sz)) = self.mem.alloc(0, n.max(1)) else { return 0 };
        for i in 0..sz {
            h.write_u8(a + i, 0);
        }
        self.srq_blocks.push((ci, a, sz));
        a
    }

    fn cio_free(&mut self, a: u32) {
        if let Some(k) = self.srq_blocks.iter().position(|b| b.1 == a) {
            let (_, a, sz) = self.srq_blocks.remove(k);
            self.mem.free(a, sz);
        }
    }

    fn stack_arg(h: &mut dyn Host, r: &Regs, n: u32) -> u32 {
        h.read_u32(r.a[7].wrapping_add(4 + n * 4))
    }

    // A call that a cartridge's driver answers: its result comes in cio_result; observed (Lucky Luke opens and closes /mv and /ma through the library).
    fn cio_wait(&mut self, ci: usize, func: u16, pos: u32, r: Regs) -> Out {
        self.procs[ci].as_mut().unwrap().lib = Some((func, (pos, r)));
        Out::Switched
    }

    // The registers the title gets back when the driver has answered `x` to a library call.
    pub fn cio_result(&mut self, h: &mut dyn Host, ci: usize, x: Regs) -> Regs {
        let Some((func, (pos, mut r))) = self.procs[ci].as_mut().unwrap().lib.take() else { return x };
        r.d[0] = match func {
            _ if x.ccr & 1 != 0 => 0xFFFF_FFFF,
            0x23..=0x26 => x.d[1],
            0x27 => pos,
            0x2A => 0,
            _ => x.d[0] & 0xFFFF,
        };
        r.pc = h.read_u32(r.a[7]);
        r.a[7] = r.a[7].wrapping_add(4);
        r
    }

    // One library call; the function number is the word after the trap.
    pub fn cio_call(&mut self, h: &mut dyn Host, ci: usize, func: u16, r: &mut Regs) -> Out {
        let o = self.cio_inner(h, ci, func, r);
        if matches!(o, Out::Switched | Out::Block(_)) {
            return o;
        }
        // Typical times of library calls made by titles.
        let cart = self.cart.is_some();
        self.extra_lines += match func {
            // 8 to 11 lines, 9 and 53 to 59
            0x0E => 9,
            0x27 => 9,
            0x1E => if cart { 4 } else { 5 },
            0x2B => if cart { 45 } else { 56 },
            0x1B => 197,
            0x1C => 269,
            0x23 => if cart { 0 } else { 8 },
            0x24 => 10,
            // 86 and 88 lines in all
            0x25 => 7,
            0x2A => if cart { 35 } else { 46 },
            _ => 0,
        };
        if self.debug {
            self.log(&format!("  -> d0={:08X}", r.d[0]));
        }
        o
    }

    fn cio_inner(&mut self, h: &mut dyn Host, ci: usize, func: u16, r: &mut Regs) -> Out {
        let fail = |r: &mut Regs| r.d[0] = 0xFFFF_FFFF;
        if self.debug {
            let arg = if matches!(func, 0x1E | 0x1B | 0x1C | 0x1D) { cstr(h, r.d[0], 64) } else { String::new() };
            self.log(&format!("f={} cio {func:02X} d0={:08X} d1={:08X} {arg}", h.field() + 1, r.d[0], r.d[1]));
        }
        match func {
            0x1E | 0x1B => {
                let mut x = *r;
                x.d[0] = r.d[1] & 0xFF;
                x.a[0] = r.d[0];
                let o = self.io_call(h, ci, 0x84, &mut x);
                if matches!(o, Out::Switched) {
                    return self.cio_wait(ci, func, 0, *r);
                }
                let done = matches!(o, Out::Done);
                if func == 0x1E {
                    // Each takes the time of a direct open of the same device
                    x.ccr = (x.ccr & !1) | !done as u8;
                    self.extra_lines += self.open_lines(&x).saturating_add_signed(if h.mono4() { -self.open_saving_490(&x) } else { 0 });
                }
                match done {
                    true => {
                        let path = x.d[0] & 0xFFFF;
                        if func == 0x1B {
                            let mut c = x;
                            c.d[0] = path;
                            let _ = self.io_call(h, ci, 0x8F, &mut c);
                            r.d[0] = 0;
                        } else {
                            r.d[0] = path;
                        }
                    }
                    false => fail(r),
                }
                Out::Done
            }
            0x1C | 0x1D => {
                let mut x = *r;
                x.d[0] = r.d[1] & 0xFF;
                x.d[1] = if func == 0x1C { Self::stack_arg(h, r, 0) } else { 0x0B };
                x.a[0] = r.d[0];
                // With mode bit 5 the create gets a fourth argument as its initial size
                x.d[2] = if func == 0x1C && x.d[0] & 0x20 != 0 { Self::stack_arg(h, r, 1) } else { 0 };
                match self.io_call(h, ci, 0x83, &mut x) {
                    Out::Done => r.d[0] = x.d[0] & 0xFFFF,
                    _ => fail(r),
                }
                Out::Done
            }
            0x23 | 0x24 | 0x25 | 0x26 => {
                let count = Self::stack_arg(h, r, 0);
                let mut x = *r;
                x.d[0] = r.d[0] & 0xFFFF;
                x.d[1] = count;
                x.a[0] = r.d[1];
                let call = match func {
                    0x23 => 0x89,
                    0x24 => 0x8B,
                    0x25 => 0x8A,
                    _ => 0x8C,
                };
                match self.io_call(h, ci, call, &mut x) {
                    Out::Switched => return self.cio_wait(ci, func, 0, *r),
                    // a wait at a pipe makes the whole call again
                    Out::Block(s) => {
                        r.pc = x.pc;
                        return Out::Block(s);
                    }
                    Out::Done => r.d[0] = x.d[1],
                    _ => fail(r),
                }
                Out::Done
            }
            0x27 => {
                let mode = Self::stack_arg(h, r, 0);
                let path = r.d[0] & 0xFFFF;
                let mut pos = r.d[1];
                if mode != 0 {
                    let mut g = *r;
                    g.d[0] = path;
                    g.d[1] = if mode == 1 { 5 } else { 2 };
                    if !matches!(self.io_call(h, ci, 0x8D, &mut g), Out::Done) {
                        fail(r);
                        return Out::Done;
                    }
                    pos = g.d[2].wrapping_add(pos);
                }
                let mut x = *r;
                x.d[0] = path;
                x.d[1] = pos;
                match self.io_call(h, ci, 0x88, &mut x) {
                    Out::Switched => return self.cio_wait(ci, func, pos, *r),
                    Out::Done => r.d[0] = pos,
                    _ => fail(r),
                }
                Out::Done
            }
            0x2A => {
                let mut x = *r;
                x.d[0] = r.d[0] & 0xFFFF;
                match self.io_call(h, ci, 0x8F, &mut x) {
                    Out::Switched => return self.cio_wait(ci, func, 0, *r),
                    Out::Done => r.d[0] = 0,
                    _ => fail(r),
                }
                Out::Done
            }
            0x2B => {
                // The library closes the three standard paths before the program's F$Exit
                let std: Vec<usize> = self.procs[ci].as_mut().map_or(Vec::new(), |p| p.paths.iter_mut().take(3).filter_map(|x| x.take()).collect());
                for pi in std {
                    self.close_path(h, pi);
                }
                r.d[0] = 0;
                Out::Done
            }
            // malloc, calloc, realloc, free (functions 3B to 3E); blocks come from the system and go back at the process's exit.
            0x3B | 0x3C => {
                let n = if func == 0x3C { r.d[0].saturating_mul(r.d[1]) } else { r.d[0] };
                r.d[0] = self.cio_alloc(h, ci, n);
                Out::Done
            }
            0x3D => {
                let old = self.srq_blocks.iter().find(|b| b.0 == ci && b.1 == r.d[0]).copied();
                let p = self.cio_alloc(h, ci, r.d[1]);
                if let (Some((_, a, sz)), true) = (old, p != 0) {
                    for i in 0..sz.min(r.d[1]) {
                        let v = h.read_u8(a + i);
                        h.write_u8(p + i, v);
                    }
                    self.cio_free(a);
                }
                r.d[0] = p;
                Out::Done
            }
            0x3E => {
                self.cio_free(r.d[0]);
                r.d[0] = 0;
                Out::Done
            }
            0x0E => {
                let buf = r.d[0];
                let n = self.cio_sprintf(h, r);
                if self.debug {
                    let t = cstr(h, buf, 80);
                    self.log(&format!("  sprintf -> {t:?}"));
                }
                r.d[0] = n;
                Out::Done
            }
            0x00 | 0x04..=0x06 | 0x08 | 0x09 | 0x0F | 0x11 | 0x12 | 0x14..=0x16 => self.cio_stream(h, ci, func, r),
            0x1A => {
                r.d[0] = Self::cio_sscanf(h, r);
                Out::Done
            }
            0x2C..=0x2F => self.cio_dir(h, ci, func, r),
            0x32 => self.cio_exec(h, ci, r),
            // modload(name, mode), observed (Demonstration Disc on the 220, f=579): F$Load, and the program takes the address of the module's header
            0x34 => {
                let mut x = *r;
                (x.a[0], x.d[0]) = (r.d[0], r.d[1]);
                match self.f_load(h, ci, &mut x) {
                    Out::Done => r.d[0] = x.a[2],
                    _ => fail(r),
                }
                Out::Done
            }
            // a function of the library that is not here fails to its caller; the title's stubs follow each other, so it may not go on after the trap
            0x00..=0x45 => {
                self.log(&format!("cio {func:02X} is not supported"));
                fail(r);
                Out::Done
            }
            _ => Out::Err(E_UNKSVC),
        }
    }

    // sscanf(string, format, pointers ...): the count of values stored, or -1 when the string ends before the first; the conversions of the public C library (d i u x o s c, a width, `*`, `h` and `l`).
    fn cio_sscanf(h: &mut dyn Host, r: &Regs) -> u32 {
        let (mut s, mut f, mut arg, mut n) = (r.d[0], r.d[1], 0, 0u32);
        // no end within this many steps: the text lies outside memory
        for _ in 0..TEXT_MOST {
            let c = h.read_u8(f);
            f = f.wrapping_add(1);
            match c {
                0 => return n,
                b'%' => {}
                c if c.is_ascii_whitespace() => {
                    while h.read_u8(s).is_ascii_whitespace() {
                        s = s.wrapping_add(1);
                    }
                    continue;
                }
                c if c == h.read_u8(s) => {
                    s = s.wrapping_add(1);
                    continue;
                }
                _ => return n,
            }
            let mut c = h.read_u8(f);
            let skip = c == b'*';
            if skip {
                f = f.wrapping_add(1);
                c = h.read_u8(f);
            }
            let mut width = 0;
            while c.is_ascii_digit() {
                width = (width * 10 + (c - b'0') as u32).min(4096);
                f = f.wrapping_add(1);
                c = h.read_u8(f);
            }
            let short = c == b'h';
            if matches!(c, b'h' | b'l') {
                f = f.wrapping_add(1);
                c = h.read_u8(f);
            }
            f = f.wrapping_add(1);
            if c != b'c' {
                while h.read_u8(s).is_ascii_whitespace() {
                    s = s.wrapping_add(1);
                }
            }
            if h.read_u8(s) == 0 {
                return if n == 0 { 0xFFFF_FFFF } else { n };
            }
            let width = match (width, c) {
                (0, b'c') => 1,
                (0, _) => 4096,
                (w, _) => w,
            };
            let radix = match c.to_ascii_lowercase() {
                b'x' => 16,
                b'o' => 8,
                _ => 10,
            };
            let mut text = Vec::new();
            while (text.len() as u32) < width {
                let b = h.read_u8(s);
                let sign = text.is_empty() && matches!(b, b'-' | b'+');
                let ok = match c {
                    b'c' => b != 0,
                    b's' => b != 0 && !b.is_ascii_whitespace(),
                    _ => sign || (b as char).is_digit(radix),
                };
                if !ok {
                    break;
                }
                text.push(b);
                s = s.wrapping_add(1);
            }
            let to = if skip { 0 } else { Self::stack_arg(h, r, arg) };
            arg += !skip as u32;
            if matches!(c, b'c' | b's') {
                if c == b's' {
                    text.push(0);
                }
                text.iter().enumerate().filter(|_| !skip).for_each(|(i, &b)| h.write_u8(to.wrapping_add(i as u32), b));
            } else {
                let Ok(v) = i64::from_str_radix(&String::from_utf8_lossy(&text), radix) else { return n };
                match (skip, short) {
                    (true, _) => {}
                    (_, true) => h.write_u16(to, v as u16),
                    _ => h.write_u32(to, v as u32),
                }
            }
            n += !skip as u32;
        }
        n
    }

    // os9exec(func, modname, argv, envp, datasize, priority, pathcnt) (Microware release notes for OS-9/68000 1.2): the program's own fork or chain function gets the parameter block and its result is the caller's.
    // observed (eight blocks of five programs on the 220): the arguments as text, FC01, the place of the module name, the name, 000D, then the places of the arguments and two zeros; an environment is left out, no program gave one
    fn cio_exec(&mut self, h: &mut dyn Host, ci: usize, r: &mut Regs) -> Out {
        let (func, name, argv) = (r.d[0], r.d[1], Self::stack_arg(h, r, 0));
        let ptrs: Vec<u32> = (1..64).map(|i| if argv == 0 { 0 } else { h.read_u32(argv.wrapping_add(i * 4)) }).take_while(|&p| argv != 0 && p != 0).collect();
        let ptrs = if argv != 0 && h.read_u32(argv) == 0 { Vec::new() } else { ptrs };
        let args: Vec<Vec<u8>> = ptrs.iter().map(|&p| (0..256).map(|i| h.read_u8(p.wrapping_add(i))).take_while(|&c| c != 0).collect()).collect();
        let mut b: Vec<u8> = Vec::new();
        let mut places = vec![0u32];
        for a in &args {
            places.push(b.len() as u32);
            b.extend(a);
            b.push(b' ');
        }
        if let Some(last) = b.last_mut() {
            *last = 0;
        }
        b.extend(if b.len() % 2 == 0 { &[0x0D, 0][..] } else { &[0][..] });
        b.extend([0xFC, 0x01]);
        b.extend((b.len() as u32 + 4).to_be_bytes());
        b.extend(cstr(h, name, 64).bytes());
        b.push(0);
        b.resize(b.len().next_multiple_of(2), 0);
        b.extend([0x00, 0x0D]);
        places.extend([0, 0]);
        places.iter().for_each(|p| b.extend(p.to_be_bytes()));
        let size = b.len() as u32;
        // behind the block: LEA 24(A7),A7 and RTS, which take the function's arguments off the stack
        b.extend([0x4F, 0xEF, 0x00, 0x18, 0x4E, 0x75]);
        let at = self.cio_alloc(h, ci, b.len() as u32);
        if at == 0 {
            r.d[0] = 0xFFFF_FFFF;
            return Out::Done;
        }
        b.iter().enumerate().for_each(|(i, v)| h.write_u8(at + i as u32, *v));
        let [data, prio, paths] = [2, 3, 4].map(|n| Self::stack_arg(h, r, n));
        r.a[7] = r.a[7].wrapping_sub(32);
        for (i, v) in [func, at + size, at, 0, 0, data, prio, paths].into_iter().enumerate() {
            h.write_u32(r.a[7].wrapping_add(i as u32 * 4), v);
        }
        (r.d[0], r.d[1]) = (name, size);
        Out::Done
    }

    // closedir, opendir, readdir and rewinddir: the records as they are on the disc; a title takes the name 8 bytes into the entry (Super Game 300)
    fn cio_dir(&mut self, h: &mut dyn Host, ci: usize, func: u16, r: &mut Regs) -> Out {
        const ENTRY: u32 = 12;
        const NAME: u32 = ENTRY + 8;
        let mut x = *r;
        if func == 0x2D {
            (x.a[0], x.d[0]) = (r.d[0], 0x81);
            r.d[0] = 0;
            if matches!(self.io_call(h, ci, 0x84, &mut x), Out::Done) {
                r.d[0] = self.cio_alloc(h, ci, NAME + 256);
                if r.d[0] != 0 {
                    h.write_u32(r.d[0], x.d[0] & 0xFFFF);
                }
            }
            return Out::Done;
        }
        let dir = r.d[0];
        if !self.srq_blocks.iter().any(|b| b.0 == ci && b.1 == dir) {
            r.d[0] = if func == 0x2E { 0 } else { 0xFFFF_FFFF };
            return Out::Done;
        }
        x.d[0] = h.read_u32(dir);
        r.d[0] = 0;
        match func {
            0x2C => {
                let _ = self.io_call(h, ci, 0x8F, &mut x);
                self.cio_free(dir);
            }
            0x2F => h.write_u32(dir + 4, 0),
            _ => loop {
                let pos = h.read_u32(dir + 4);
                (x.d[1], x.a[0]) = (33, dir + NAME);
                let (mut seek, path) = (x, x.d[0]);
                seek.d[1] = pos;
                if !matches!(self.io_call(h, ci, 0x88, &mut seek), Out::Done) || !matches!(self.io_call(h, ci, 0x89, &mut x), Out::Done) || x.d[1] < 33 {
                    break;
                }
                let (len, name) = (h.read_u8(dir + NAME) as u32, h.read_u8(dir + NAME + 32) as u32);
                // ISO 9660: a record never crosses a sector's end, zeros fill the rest
                h.write_u32(dir + 4, if len == 0 { (pos / 2048 + 1) * 2048 } else { pos + len });
                (x.d[0], x.d[1]) = (path, name);
                if len == 0 {
                    continue;
                }
                let extent = h.read_u32(dir + NAME + 6);
                h.write_u32(dir + ENTRY, extent);
                if !matches!(self.io_call(h, ci, 0x89, &mut x), Out::Done) {
                    break;
                }
                // The first two records, named 0 and 1 on the disc, are `.` and `..`
                let dots = if name == 1 && h.read_u8(dir + NAME) < 2 { h.read_u8(dir + NAME) as u32 + 1 } else { 0 };
                (0..dots).for_each(|k| h.write_u8(dir + NAME + k, b'.'));
                h.write_u8(dir + NAME + name.max(dots), 0);
                r.d[0] = dir + ENTRY;
                break;
            },
        }
        Out::Done
    }

    // C streams, without a buffer: a stream is a block of its own that holds the path number
    fn cio_stream(&mut self, h: &mut dyn Host, ci: usize, func: u16, r: &mut Regs) -> Out {
        const EOF: u32 = 0xFFFF_FFFF;
        const PATH: u32 = 12;
        if func == 0 {
            let mode = cstr(h, r.d[1], 8);
            let plus = mode.contains('+');
            let mut x = *r;
            x.a[0] = r.d[0];
            x.d[0] = if plus { 3 } else if mode.starts_with('r') { 1 } else { 2 };
            let mut o = Out::Err(E_UNKSVC);
            if !mode.starts_with('w') {
                o = self.io_call(h, ci, 0x84, &mut x);
            }
            if mode.starts_with('w') || mode.starts_with('a') && matches!(o, Out::Err(_)) {
                // Mode 2 and owner read and write for "w".
                x = *r;
                (x.a[0], x.d[0], x.d[1], x.d[2]) = (r.d[0], if plus { 3 } else { 2 }, 3, 0);
                o = self.io_call(h, ci, 0x83, &mut x);
            }
            r.d[0] = 0;
            if matches!(o, Out::Done) {
                let path = x.d[0] & 0xFFFF;
                r.d[0] = self.cio_alloc(h, ci, 16);
                if r.d[0] != 0 {
                    h.write_u32(r.d[0].wrapping_add(PATH), path);
                }
                if mode.starts_with('a') {
                    let mut g = *r;
                    (g.d[0], g.d[1]) = (path, 2);
                    if matches!(self.io_call(h, ci, 0x8D, &mut g), Out::Done) {
                        (g.d[0], g.d[1]) = (path, g.d[2]);
                        let _ = self.io_call(h, ci, 0x88, &mut g);
                    }
                }
            }
            return Out::Done;
        }
        let fp = match func {
            0x06 | 0x0F => Self::stack_arg(h, r, 1),
            0x08 => Self::stack_arg(h, r, 0),
            0x11 | 0x12 => r.d[1],
            _ => r.d[0],
        };
        if !self.srq_blocks.iter().any(|b| b.0 == ci && b.1 == fp) {
            // the standard streams live in the title's own memory
            r.d[0] = if matches!(func, 0x06 | 0x08 | 0x0F) { 0 } else { EOF };
            return Out::Done;
        }
        let path = h.read_u32(fp + PATH);
        let mut x = *r;
        x.d[0] = path;
        match func {
            0x06 | 0x0F => {
                let (size, count) = (r.d[1], Self::stack_arg(h, r, 0));
                (x.a[0], x.d[1]) = (r.d[0], size.saturating_mul(count));
                let call = if func == 0x06 { 0x89 } else { 0x8A };
                let done = x.d[1] != 0 && matches!(self.io_call(h, ci, call, &mut x), Out::Done);
                let n = if done { x.d[1] } else { 0 };
                r.d[0] = n / size.max(1);
            }
            0x08 => {
                (x.a[0], x.d[1]) = (r.d[0], r.d[1].saturating_sub(1));
                match self.io_call(h, ci, 0x8B, &mut x) {
                    Out::Done if x.d[1] > 0 => h.write_u8(r.d[0] + x.d[1], 0),
                    _ => r.d[0] = 0,
                }
            }
            0x09 | 0x12 => {
                // one byte through the first byte of the stream's block
                h.write_u8(fp, r.d[0] as u8);
                (x.a[0], x.d[1]) = (fp, 1);
                let call = if func == 0x09 { 0x89 } else { 0x8A };
                let c = r.d[0] & 0xFF;
                r.d[0] = match self.io_call(h, ci, call, &mut x) {
                    Out::Done if x.d[1] == 1 => if func == 0x09 { h.read_u8(fp) as u32 } else { c },
                    _ => EOF,
                };
            }
            0x11 => {
                let n = (0..0x1_0000).find(|&i| h.read_u8(r.d[0].wrapping_add(i)) == 0).unwrap_or(0);
                (x.a[0], x.d[1]) = (r.d[0], n);
                r.d[0] = if n == 0 || matches!(self.io_call(h, ci, 0x8A, &mut x), Out::Done) { 0 } else { EOF };
            }
            0x04 | 0x05 => {
                let (mut to, from) = if func == 0x04 { (r.d[1], Self::stack_arg(h, r, 0)) } else { (0, 0) };
                if from != 0 {
                    x.d[1] = if from == 1 { 5 } else { 2 };
                    if !matches!(self.io_call(h, ci, 0x8D, &mut x), Out::Done) {
                        r.d[0] = EOF;
                        return Out::Done;
                    }
                    to = to.wrapping_add(x.d[2]);
                }
                (x.d[0], x.d[1]) = (path, to);
                r.d[0] = if matches!(self.io_call(h, ci, 0x88, &mut x), Out::Done) { 0 } else { EOF };
            }
            0x16 => {
                x.d[1] = 5;
                r.d[0] = if matches!(self.io_call(h, ci, 0x8D, &mut x), Out::Done) { x.d[2] } else { EOF };
            }
            0x15 => {
                r.d[0] = if matches!(self.io_call(h, ci, 0x8F, &mut x), Out::Done) { 0 } else { EOF };
                self.cio_free(fp);
            }
            // flush: nothing waits
            _ => r.d[0] = 0,
        }
        Out::Done
    }

    // sprintf(buf, fmt, ...): arguments follow on the stack; an int takes a long slot (a word variable pushed as a long prints by its value).
    pub(crate) fn cio_sprintf(&mut self, h: &mut dyn Host, r: &Regs) -> u32 {
        let (buf, fmt) = (r.d[0], r.d[1]);
        let mut sp = r.a[7].wrapping_add(4);
        let mut out = Vec::new();
        let mut i = fmt;
        while out.len() < TEXT_MOST {
            let c = h.read_u8(i);
            i = i.wrapping_add(1);
            if c == 0 {
                break;
            }
            if c != b'%' {
                out.push(c);
                continue;
            }
            let mut left = false;
            let mut zero = false;
            let mut width = 0usize;
            let mut long = false;
            let mut c = h.read_u8(i);
            i = i.wrapping_add(1);
            while c == b'-' || c == b'0' {
                if c == b'-' {
                    left = true;
                } else {
                    zero = true;
                }
                c = h.read_u8(i);
                i = i.wrapping_add(1);
            }
            while c.is_ascii_digit() {
                width = (width * 10 + (c - b'0') as usize).min(4096);
                c = h.read_u8(i);
                i = i.wrapping_add(1);
            }
            if c == b'l' {
                long = true;
                c = h.read_u8(i);
                i = i.wrapping_add(1);
            }
            let text: Vec<u8> = match c {
                b'%' => vec![b'%'],
                b'd' | b'i' | b'u' | b'x' | b'X' | b'o' => {
                    let v = h.read_u32(sp);
                    sp = sp.wrapping_add(4);
                    let _ = long;
                    match c {
                        b'd' | b'i' => (v as i32).to_string().into_bytes(),
                        b'u' => v.to_string().into_bytes(),
                        b'x' => format!("{v:x}").into_bytes(),
                        b'X' => format!("{v:X}").into_bytes(),
                        _ => format!("{v:o}").into_bytes(),
                    }
                }
                b'c' => {
                    let v = h.read_u16(sp);
                    sp = sp.wrapping_add(2);
                    vec![v as u8]
                }
                b's' => {
                    let p = h.read_u32(sp);
                    sp = sp.wrapping_add(4);
                    let mut s = Vec::new();
                    let mut a = p;
                    while s.len() < 4096 {
                        let b = h.read_u8(a);
                        if b == 0 {
                            break;
                        }
                        s.push(b);
                        a = a.wrapping_add(1);
                    }
                    s
                }
                _ => vec![b'%', c],
            };
            let pad = width.saturating_sub(text.len());
            if left {
                out.extend_from_slice(&text);
                out.extend(std::iter::repeat_n(b' ', pad));
            } else {
                out.extend(std::iter::repeat_n(if zero { b'0' } else { b' ' }, pad));
                out.extend_from_slice(&text);
            }
        }
        for (k, b) in out.iter().enumerate() {
            h.write_u8(buf.wrapping_add(k as u32), *b);
        }
        h.write_u8(buf.wrapping_add(out.len() as u32), 0);
        out.len() as u32
    }
}
