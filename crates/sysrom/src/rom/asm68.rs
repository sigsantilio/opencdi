// Two-pass assembler for the 68000 subset the cartridge ROM is written in (instruction formats: public 68000 programmer's manual).
use std::collections::HashMap;

type Syms = HashMap<String, i64>;

#[derive(Clone, Debug, PartialEq)]
enum Ea {
    D(u16),
    A(u16),
    Ind(u16),
    Inc(u16),
    Dec(u16),
    Disp(u16, i64),
    Idx(u16, i64, u16),
    AbsW(i64),
    Abs(i64),
    Pc(i64),
    PcIdx(i64, u16),
    Imm(i64),
    Sr,
    Ccr,
}

struct Line<'a> {
    pc: i64,
    syms: &'a Syms,
    last: bool,
}

type R<T> = Result<T, String>;

fn split_args(s: &str) -> Vec<String> {
    let (mut out, mut depth, mut quote, mut cur) = (Vec::new(), 0, false, String::new());
    for c in s.chars() {
        match c {
            '"' => quote = !quote,
            '(' if !quote => depth += 1,
            ')' if !quote => depth -= 1,
            ',' if depth == 0 && !quote => {
                out.push(cur.trim().to_string());
                cur.clear();
                continue;
            }
            _ => {}
        }
        cur.push(c);
    }
    if !cur.trim().is_empty() {
        out.push(cur.trim().to_string());
    }
    out
}

fn reg(s: &str) -> Option<u16> {
    let s = s.trim();
    if s == "sp" {
        return Some(15);
    }
    let n = s.get(1..)?.parse::<u16>().ok().filter(|n| *n < 8)?;
    match s.as_bytes()[0] {
        b'd' => Some(n),
        b'a' => Some(8 + n),
        _ => None,
    }
}

impl Line<'_> {
    // Sums of products, from left to right.
    fn expr(&self, s: &str) -> R<i64> {
        let s = s.trim();
        let (mut sum, mut acc, mut op, mut tok) = (0i64, 0i64, '+', String::new());
        let mut first = true;
        for c in s.chars().chain(std::iter::once('\0')) {
            if matches!(c, '+' | '-' | '*' | '\0') {
                if tok.is_empty() {
                    if first && c == '-' {
                        op = '-';
                        first = false;
                        continue;
                    }
                    if c == '*' {
                        tok.push('*');
                        continue;
                    }
                    return Err(format!("expression {s}"));
                }
                let v = self.atom(tok.trim())?;
                if op == '*' {
                    acc *= v;
                } else {
                    sum += acc;
                    acc = if op == '-' { -v } else { v };
                }
                (op, first) = (c, false);
                tok.clear();
            } else if c != ' ' {
                tok.push(c);
            }
        }
        Ok(sum + acc)
    }

    fn atom(&self, t: &str) -> R<i64> {
        if t == "*" {
            return Ok(self.pc);
        }
        if let Some(h) = t.strip_prefix('$') {
            return i64::from_str_radix(h, 16).map_err(|_| format!("number {t}"));
        }
        if t.as_bytes()[0].is_ascii_digit() {
            return t.parse().map_err(|_| format!("number {t}"));
        }
        match self.syms.get(t) {
            Some(v) => Ok(*v),
            None if !self.last => Ok(0),
            None => Err(format!("unknown symbol {t}")),
        }
    }

    fn ea(&self, s: &str) -> R<Ea> {
        let s = s.trim();
        if let Some(r) = reg(s) {
            return Ok(if r < 8 { Ea::D(r) } else { Ea::A(r - 8) });
        }
        match s {
            "sr" => return Ok(Ea::Sr),
            "ccr" => return Ok(Ea::Ccr),
            _ => {}
        }
        if let Some(i) = s.strip_prefix('#') {
            return Ok(Ea::Imm(self.expr(i)?));
        }
        let an = |t: &str| reg(t).filter(|r| *r >= 8).map(|r| r - 8).ok_or(format!("address register {t}"));
        if let Some(t) = s.strip_prefix("-(").and_then(|t| t.strip_suffix(')')) {
            return Ok(Ea::Dec(an(t)?));
        }
        if let Some(t) = s.strip_prefix('(').and_then(|t| t.strip_suffix(")+")) {
            return Ok(Ea::Inc(an(t)?));
        }
        if let (true, Some(p)) = (s.ends_with(')'), s.rfind('(')) {
            let inner = split_args(&s[p + 1..s.len() - 1]);
            let disp = if p == 0 { 0 } else { self.expr(&s[..p])? };
            let index = |t: &str| {
                let (r, l) = t.split_once('.').unwrap_or((t, "w"));
                reg(r).map(|r| r << 12 | if l == "l" { 0x800 } else { 0 }).ok_or(format!("index {t}"))
            };
            return Ok(match (inner[0].as_str(), inner.len()) {
                ("pc", 1) => Ea::Pc(disp),
                ("pc", 2) => Ea::PcIdx(disp, index(&inner[1])?),
                (r, 1) if p == 0 => Ea::Ind(an(r)?),
                (r, 1) => Ea::Disp(an(r)?, disp),
                (r, 2) => Ea::Idx(an(r)?, disp, index(&inner[1])?),
                _ => return Err(format!("operand {s}")),
            });
        }
        if let Some(t) = s.strip_suffix(".w") {
            return Ok(Ea::AbsW(self.expr(t)?));
        }
        Ok(Ea::Abs(self.expr(s.strip_suffix(".l").unwrap_or(s))?))
    }

    // Mode and register bits; the extension words go to `w`, whose length is the offset of the next word from the instruction.
    fn enc(&self, e: &Ea, size: u16, w: &mut Vec<u16>) -> R<u16> {
        let at = self.pc + 2 * w.len() as i64;
        let near = |v: i64, bits: u32| -> R<u16> {
            let lim = 1i64 << (bits - 1);
            if self.last && !(-lim..lim).contains(&v) {
                return Err(format!("displacement {v} out of range"));
            }
            Ok(v as u16)
        };
        Ok(match *e {
            Ea::D(r) => r,
            Ea::A(r) => 0o10 | r,
            Ea::Ind(r) => 0o20 | r,
            Ea::Inc(r) => 0o30 | r,
            Ea::Dec(r) => 0o40 | r,
            Ea::Disp(r, d) => {
                w.push(near(d, 16)?);
                0o50 | r
            }
            Ea::Idx(r, d, x) => {
                w.push(x | near(d, 8)? & 0xFF);
                0o60 | r
            }
            Ea::AbsW(v) => {
                w.push(v as u16);
                0o70
            }
            Ea::Abs(v) => {
                w.extend([(v >> 16) as u16, v as u16]);
                0o71
            }
            Ea::Pc(v) => {
                w.push(near(v - at, 16)?);
                0o72
            }
            Ea::PcIdx(v, x) => {
                w.push(x | near(v - at, 8)? & 0xFF);
                0o73
            }
            Ea::Imm(v) => {
                match size {
                    2 => w.extend([(v >> 16) as u16, v as u16]),
                    0 => w.push(v as u16 & 0xFF),
                    _ => w.push(v as u16),
                }
                0o74
            }
            Ea::Sr | Ea::Ccr => return Err("status register".into()),
        })
    }
}

fn reg_list(s: &str) -> R<u16> {
    let mut m = 0;
    for part in s.split('/') {
        let (a, b) = part.split_once('-').unwrap_or((part, part));
        let (a, b) = (reg(a).ok_or(format!("register {a}"))?, reg(b).ok_or(format!("register {b}"))?);
        (a..=b).for_each(|i| m |= 1 << i);
    }
    Ok(m)
}

fn cond(s: &str) -> Option<u16> {
    const NAMES: [&str; 16] = ["t", "f", "hi", "ls", "cc", "cs", "ne", "eq", "vc", "vs", "pl", "mi", "ge", "lt", "gt", "le"];
    let s = match s { "hs" => "cc", "lo" => "cs", "ra" => "t", "sr" => "f", s => s };
    NAMES.iter().position(|n| *n == s).map(|i| i as u16)
}

fn instruction(l: &Line, op: &str, args: &[String]) -> R<Vec<u16>> {
    let (name, sz) = op.split_once('.').unwrap_or((op, "w"));
    let size: u16 = match sz { "b" | "s" => 0, "w" => 1, "l" => 2, _ => return Err(format!("size {sz}")) };
    let plain = |v: u16| Ok(vec![v]);
    match name {
        "rts" => return plain(0x4E75),
        "rte" => return plain(0x4E73),
        "nop" => return plain(0x4E71),
        _ => {}
    }
    let mut w = vec![0u16];
    if name == "movem" {
        let store = !args[0].contains('(') ;
        let (list, ea) = if store { (&args[0], &args[1]) } else { (&args[1], &args[0]) };
        let (mut m, e) = (reg_list(list)?, l.ea(ea)?);
        if matches!(e, Ea::Dec(_)) {
            m = m.reverse_bits();
        }
        w.push(m);
        let x = l.enc(&e, size, &mut w)?;
        w[0] = if store { 0x4880 } else { 0x4C80 } | if size == 2 { 0x40 } else { 0 } | x;
        return Ok(w);
    }
    let a: Vec<Ea> = args.iter().map(|s| l.ea(s)).collect::<R<_>>()?;
    let wrong = || Err(format!("operands of {name}"));
    let branch = |c: u16, w: &mut Vec<u16>| -> R<()> {
        let Ea::Abs(t) = a[0] else { return Err("branch target".into()) };
        let d = t - l.pc - 2;
        if sz == "s" {
            if l.last && (!(-128..128).contains(&d) || d == 0) {
                return Err(format!("short branch over {d}"));
            }
            w[0] = 0x6000 | c << 8 | d as u16 & 0xFF;
        } else {
            if l.last && !(-32768..32768).contains(&d) {
                return Err(format!("branch over {d}"));
            }
            w[0] = 0x6000 | c << 8;
            w.push(d as u16);
        }
        Ok(())
    };
    if let Some(c) = name.strip_prefix("db").and_then(cond) {
        let (Ea::D(r), Ea::Abs(t)) = (&a[0], &a[1]) else { return wrong() };
        // dbra counts down without a condition
        let c = if name == "dbra" { 1 } else { c };
        return Ok(vec![0x50C8 | c << 8 | r, (t - l.pc - 2) as u16]);
    }
    if name == "bsr" || name == "bra" || name.len() == 3 && name.starts_with('b') && cond(&name[1..]).is_some() {
        branch(if name == "bsr" { 1 } else { cond(&name[1..]).unwrap() }, &mut w)?;
        return Ok(w);
    }
    if let Some(c) = name.strip_prefix('s').and_then(cond).filter(|_| a.len() == 1) {
        w[0] = 0x50C0 | c << 8 | l.enc(&a[0], 0, &mut w)?;
        return Ok(w);
    }
    let dy = |v: u16, size: u16, r: u16, e: &Ea, mut w: Vec<u16>| -> R<Vec<u16>> {
        w[0] = v | r << 9 | size << 6 | l.enc(e, size, &mut w)?;
        Ok(w)
    };
    match (name, a.as_slice()) {
        ("move", [Ea::Sr, e]) => w[0] = 0x40C0 | l.enc(e, 1, &mut w)?,
        ("move", [e, Ea::Sr]) => w[0] = 0x46C0 | l.enc(e, 1, &mut w)?,
        ("move" | "movea", [s, d]) => {
            if size == 0 && (matches!(s, Ea::A(_)) || matches!(d, Ea::A(_))) {
                return wrong();
            }
            let x = l.enc(s, size, &mut w)?;
            let y = l.enc(d, size, &mut w)?;
            w[0] = [0x1000, 0x3000, 0x2000][size as usize] | (y & 7) << 9 | (y >> 3) << 6 | x;
        }
        ("moveq", [Ea::Imm(v), Ea::D(r)]) => {
            if l.last && !(-128..128).contains(v) {
                return Err("moveq value".into());
            }
            w[0] = 0x7000 | r << 9 | *v as u16 & 0xFF;
        }
        ("lea", [e, Ea::A(r)]) => w[0] = 0x41C0 | r << 9 | l.enc(e, 2, &mut w)?,
        ("jmp", [e]) => w[0] = 0x4EC0 | l.enc(e, 2, &mut w)?,
        ("jsr", [e]) => w[0] = 0x4E80 | l.enc(e, 2, &mut w)?,
        ("clr" | "neg" | "not" | "tst", [e]) => {
            let v = match name { "clr" => 0x4200, "neg" => 0x4400, "not" => 0x4600, _ => 0x4A00 };
            w[0] = v | size << 6 | l.enc(e, size, &mut w)?;
        }
        ("swap", [Ea::D(r)]) => w[0] = 0x4840 | r,
        ("ext", [Ea::D(r)]) => w[0] = if size == 2 { 0x48C0 } else { 0x4880 } | r,
        ("addq" | "subq", [Ea::Imm(v @ 1..=8), e]) => {
            w[0] = if name == "addq" { 0x5000 } else { 0x5100 } | (*v as u16 & 7) << 9 | size << 6 | l.enc(e, size, &mut w)?;
        }
        ("adda" | "suba" | "cmpa", [e, Ea::A(r)]) | ("add" | "sub" | "cmp", [e, Ea::A(r)]) => {
            if size == 0 {
                return wrong();
            }
            let v = match &name[..3] { "add" => 0xD0C0, "sub" => 0x90C0, _ => 0xB0C0 };
            w[0] = v | r << 9 | if size == 2 { 0x100 } else { 0 } | l.enc(e, size, &mut w)?;
        }
        ("ori" | "andi", [Ea::Imm(v), Ea::Sr]) => return Ok(vec![if name == "ori" { 0x007C } else { 0x027C }, *v as u16]),
        ("ori" | "andi", [Ea::Imm(v), Ea::Ccr]) => return Ok(vec![if name == "ori" { 0x003C } else { 0x023C }, *v as u16 & 0xFF]),
        ("add" | "sub" | "cmp" | "and" | "or", [e, Ea::D(r)]) => {
            let v = match name { "add" => 0xD000, "sub" => 0x9000, "cmp" => 0xB000, "and" => 0xC000, _ => 0x8000 };
            return dy(v, size, *r, e, w);
        }
        ("addi" | "subi" | "cmpi" | "andi" | "ori" | "eori" | "add" | "sub" | "cmp" | "and" | "or" | "eor", [i @ Ea::Imm(_), e]) => {
            let v = match name.trim_end_matches('i') { "add" => 0x0600, "sub" => 0x0400, "cmp" => 0x0C00, "and" => 0x0200, "or" => 0, _ => 0x0A00 };
            l.enc(i, size, &mut w)?;
            w[0] = v | size << 6 | l.enc(e, size, &mut w)?;
        }
        ("add" | "sub" | "and" | "or" | "eor", [Ea::D(r), e]) => {
            let v = match name { "add" => 0xD100, "sub" => 0x9100, "and" => 0xC100, "or" => 0x8100, _ => 0xB100 };
            return dy(v, size, *r, e, w);
        }
        ("mulu" | "muls" | "divu" | "divs", [e, Ea::D(r)]) => {
            let v = match name { "mulu" => 0xC0C0, "muls" => 0xC1C0, "divu" => 0x80C0, _ => 0x81C0 };
            w[0] = v | r << 9 | l.enc(e, 1, &mut w)?;
        }
        ("lsl" | "lsr" | "asl" | "asr" | "rol" | "ror", [n, Ea::D(r)]) => {
            let (kind, left) = match name { "lsl" => (1, 1), "lsr" => (1, 0), "asl" => (0, 1), "asr" => (0, 0), "rol" => (3, 1), _ => (3, 0) };
            let c = match n {
                Ea::Imm(v @ 1..=8) => (*v as u16 & 7) << 9,
                Ea::D(c) => c << 9 | 0x20,
                _ => return wrong(),
            };
            w[0] = 0xE000 | c | left << 8 | size << 6 | kind << 3 | r;
        }
        ("btst" | "bchg" | "bclr" | "bset", [n, e]) => {
            let k = match name { "btst" => 0, "bchg" => 1, "bclr" => 2, _ => 3 };
            let v = match n {
                Ea::Imm(b) => {
                    w.push(*b as u16);
                    0x0800
                }
                Ea::D(r) => 0x0100 | r << 9,
                _ => return wrong(),
            };
            w[0] = v | k << 6 | l.enc(e, 0, &mut w)?;
        }
        ("exg", [Ea::D(x), Ea::D(y)]) => w[0] = 0xC140 | x << 9 | y,
        ("exg", [Ea::A(x), Ea::A(y)]) => w[0] = 0xC148 | x << 9 | y,
        ("trap", [Ea::Imm(n)]) => w[0] = 0x4E40 | *n as u16 & 15,
        // a system call: trap 0 and the function code
        ("os9", [Ea::Abs(n)]) => return Ok(vec![0x4E40, *n as u16]),
        _ => return wrong(),
    }
    Ok(w)
}

fn data(l: &Line, op: &str, args: &[String], out: &mut Vec<u8>) -> R<bool> {
    let n = match op {
        "dc.b" => 1,
        "dc.w" => 2,
        "dc.l" => 4,
        "ds.b" => {
            out.extend(std::iter::repeat_n(0, l.expr(&args[0])? as usize));
            return Ok(true);
        }
        "even" => {
            if (l.pc + out.len() as i64) & 1 != 0 {
                out.push(0);
            }
            return Ok(true);
        }
        _ => return Ok(false),
    };
    for a in args {
        if let Some(t) = a.strip_prefix('"').and_then(|t| t.strip_suffix('"')) {
            out.extend(t.bytes());
        } else {
            let v = l.expr(a)?;
            out.extend(&v.to_be_bytes()[8 - n..]);
        }
    }
    Ok(true)
}

// Assembles `src` for address `base`; names starting with a dot belong to the last full label.
pub fn assemble(src: &str, base: u32, defs: &[(&str, i64)]) -> R<(Vec<u8>, Syms)> {
    let mut syms: Syms = defs.iter().map(|(k, v)| (k.to_string(), *v)).collect();
    let mut out = Vec::new();
    for pass in 0..2 {
        out.clear();
        let mut scope = String::new();
        for (no, raw) in src.lines().enumerate() {
            let text = raw.split(';').next().unwrap().trim_end();
            if text.trim().is_empty() || text.starts_with('*') {
                continue;
            }
            let fail = |e: String| format!("line {}: {e}: {}", no + 1, raw.trim());
            let (label, rest) = if text.starts_with([' ', '\t']) { ("", text.trim()) } else { text.split_once([' ', '\t']).map_or((text, ""), |(a, b)| (a, b.trim())) };
            let label = label.trim_end_matches(':');
            let (op, tail) = rest.split_once([' ', '\t']).unwrap_or((rest, ""));
            if !label.is_empty() && !label.starts_with('.') && op != "equ" {
                scope = label.to_string();
            }
            let tail = local_names(tail, &scope);
            let pc = base as i64 + out.len() as i64;
            let value = if op == "equ" { Line { pc, syms: &syms, last: pass == 1 }.expr(&tail).map_err(fail)? } else { pc };
            if !label.is_empty() {
                let full = if label.starts_with('.') { format!("{scope}{label}") } else { label.to_string() };
                let old = syms.insert(full.clone(), value);
                if pass == 0 && old.is_some() {
                    return Err(fail(format!("{full} twice")));
                }
                if pass == 1 && old != Some(value) {
                    return Err(fail(format!("{full} moved")));
                }
            }
            if op.is_empty() || op == "equ" {
                continue;
            }
            let l = Line { pc, syms: &syms, last: pass == 1 };
            let args = split_args(&tail);
            if !data(&l, op, &args, &mut out).map_err(fail)? {
                if pc & 1 != 0 {
                    return Err(fail("odd address".into()));
                }
                for w in instruction(&l, op, &args).map_err(fail)? {
                    out.extend(w.to_be_bytes());
                }
            }
        }
    }
    Ok((out, syms))
}

// Gives every `.name` its full label; sizes like `.w` follow a letter or digit and stay.
fn local_names(s: &str, scope: &str) -> String {
    let (mut out, mut before, mut quote) = (String::new(), ' ', false);
    for c in s.chars() {
        if c == '"' {
            quote = !quote;
        }
        if c == '.' && !quote && !(before.is_ascii_alphanumeric() || before == ')') {
            out.push_str(scope);
        }
        out.push(c);
        before = c;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn words(s: &str) -> Vec<u16> {
        let (b, _) = assemble(s, 0x1000, &[]).unwrap_or_else(|e| panic!("{e}"));
        b.chunks(2).map(|c| (c[0] as u16) << 8 | c[1] as u16).collect()
    }

    // Encodings worked out by hand from the programmer's manual.
    #[test]
    fn instructions_have_the_documented_encodings() {
        for (s, want) in [
            (" move.l 4(a5),d1", &[0x222D, 4][..]),
            (" move.w d0,$E04062", &[0x33C0, 0x00E0, 0x4062]),
            (" movem.l d2-d7/a1-a6,-(sp)", &[0x48E7, 0x3F7E]),
            (" movem.l (sp)+,d2-d7/a1-a6", &[0x4CDF, 0x7EFC]),
            (" lea 112(a0,d0.w),a0", &[0x41F0, 0x0070]),
            (" ori #$700,sr", &[0x007C, 0x0700]),
            (" ori #1,ccr", &[0x003C, 0x0001]),
            (" move.w sr,-(sp)", &[0x40E7]),
            (" move.w (sp)+,sr", &[0x46DF]),
            (" cmpi.w #$FFFF,14(a0,d0.w)", &[0x0C70, 0xFFFF, 0x000E]),
            (" btst #0,(a0)", &[0x0810, 0]),
            (" lsl.l #8,d3", &[0xE18B]),
            (" lsr.l d1,d3", &[0xE2AB]),
            (" divu #10,d2", &[0x84FC, 10]),
            (" ext.l d4", &[0x48C4]),
            (" os9 $2A", &[0x4E40, 0x2A]),
            (" addq.l #8,a1", &[0x5089]),
            (" cmp.l 8(a3),a1", &[0xB3EB, 8]),
            (" st 3(a2)", &[0x50EA, 3]),
            (" or.w d3,(a0)", &[0x8750]),
            (" andi.b #$FE,(a0)", &[0x0210, 0xFE]),
            (" move.b #1,d0", &[0x103C, 1]),
            ("x: dbra d1,x", &[0x51C9, 0xFFFE]),
            ("x: beq.s .y\n nop\n.y rts", &[0x6702, 0x4E71, 0x4E75]),
            ("x: bsr x", &[0x6100, 0xFFFE]),
            ("x: lea x(pc),a0", &[0x41FA, 0xFFFE]),
            ("n equ 3+4*2\n dc.w n*2-1,-1", &[21, 0xFFFF]),
        ] {
            assert_eq!(words(s), want, "{s}");
        }
        assert!(assemble(" move.w nowhere,d0", 0, &[]).is_err());
        assert!(assemble(" frob d0", 0, &[]).is_err());
    }
}
