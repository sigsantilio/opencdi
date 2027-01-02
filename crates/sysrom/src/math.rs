// The math library behind trap 15 (OS-9 Technical Manual, chapter 6); numbers in the manual's order, observed: 14 of them in the calls of three programs on the 220 with their results.
use crate::host::{Host, Regs};
use crate::kernel::{Kernel, Out};

pub const MATH_TRAP: u8 = 15;
const E_FMTERR: u16 = 65;
const E_NOTNUM: u16 = 66;
const E_ILLARG: u16 = 67;
const N: u32 = 8;
const Z: u32 = 4;
const V: u32 = 2;
const C: u32 = 1;

// The library has no negative zero and no numbers without a leading one; the second value is the V flag.
fn normal(v: f64) -> (f64, bool) {
    match v {
        v if v.is_subnormal() => (0.0, true),
        v if v == 0.0 => (0.0, false),
        v => (v, !v.is_finite()),
    }
}

fn single(v: f64) -> (f32, bool) {
    let f = v as f32;
    match f {
        f if f.is_subnormal() || f == 0.0 && v != 0.0 => (0.0, true),
        f if f == 0.0 => (0.0, false),
        f => (f, !f.is_finite()),
    }
}

fn sign_flags(v: f64) -> u32 {
    if v < 0.0 { N } else if v == 0.0 { Z } else { 0 }
}

fn long_flags(v: u32) -> u32 {
    if (v as i32) < 0 { N } else if v == 0 { Z } else { 0 }
}

// The digits of a number with at most `digits` of them and `after` behind the point, and the place of the point.
fn digits(v: f64, digits: usize, after: i16) -> (String, i32) {
    // an infinite number prints as the largest one, and what is no number as zero
    let v = if v.is_nan() { 0.0 } else { v.abs().min(f64::MAX) };
    if v == 0.0 {
        return ("0".repeat(digits.min(after.max(0) as usize)), 0);
    }
    let point = |s: &str| s.split_once('e').map(|(m, e)| (m.replace('.', ""), e.parse::<i32>().unwrap_or(0) + 1)).unwrap();
    let (_, exp) = point(&format!("{v:.16e}"));
    let n = (exp + after as i32).clamp(0, digits as i32) as usize;
    match n {
        0 => (String::new(), exp),
        _ => point(&format!("{v:.*e}", n - 1)),
    }
}

impl Kernel {
    // One call; the result goes back to the instruction behind the function word (observed: calls stand inside the programs' own code).
    pub fn math_call(&mut self, h: &mut dyn Host, func: u16, r: &mut Regs) -> Out {
        let (a, b) = (r.d[0], r.d[1]);
        let pair = |i: usize| f64::from_bits((r.d[i] as u64) << 32 | r.d[i + 1] as u64);
        let (x, y, z) = (pair(0), pair(2), pair(4));
        let (fx, fy) = (f32::from_bits(a) as f64, f32::from_bits(b) as f64);
        let mut flags = 0;
        let put = |r: &mut Regs, i: usize, v: f64| {
            let b = v.to_bits();
            (r.d[i], r.d[i + 1]) = ((b >> 32) as u32, b as u32);
        };
        let whole = |v: f64, lo: f64, hi: f64| if v.is_nan() { (0.0, true) } else { (v.trunc().clamp(lo, hi), v.trunc() < lo || v.trunc() > hi) };
        match func {
            // long and unsigned multiply, divide and remainder
            0x00 => {
                let (v, over) = (a as i32).overflowing_mul(b as i32);
                let sign = (a as i32 as i64) * (b as i32 as i64);
                r.d[0] = v as u32;
                flags = if sign < 0 { N } else if sign == 0 { Z } else { 0 } | if over { V } else { 0 };
            }
            0x01 => {
                let (v, over) = a.overflowing_mul(b);
                r.d[0] = v;
                flags = if v == 0 { Z } else { 0 } | if over { V } else { 0 };
            }
            0x02 | 0x03 if b == 0 => {
                r.d[0] = if func == 0x03 { 0 } else if (a as i32) < 0 { 0x8000_0000 } else { 0x7FFF_FFFF };
                flags = long_flags(r.d[0]) | V;
            }
            0x02 | 0x03 => {
                let (n, d) = (a as i32, b as i32);
                r.d[0] = if func == 0x02 { n.wrapping_div(d) } else { n.wrapping_rem(d) } as u32;
                flags = long_flags(r.d[0]);
            }
            0x04 | 0x05 => {
                let v = if func == 0x04 { a.checked_div(b) } else { a.checked_rem(b) };
                r.d[0] = v.unwrap_or(if func == 0x04 { u32::MAX } else { 0 });
                flags = if r.d[0] == 0 { Z } else { 0 } | if v.is_none() { V } else { 0 };
            }
            // add, increment, subtract, decrement, multiply, divide, compare and negate, for a float and for a double
            0x0C | 0x14 => {
                let (p, q) = if func == 0x0C { (fx, fy) } else { (x, y) };
                flags = if q > p { N } else if p == q { Z } else { 0 };
            }
            0x06..=0x0D | 0x0E..=0x15 => {
                let float = func < 0x0E;
                let (p, q) = if float { (fx, fy) } else { (x, y) };
                let v = match (func - 6) % 8 {
                    0 => p + q,
                    1 => p + 1.0,
                    2 => p - q,
                    3 => p - 1.0,
                    4 => p * q,
                    5 if q == 0.0 => {
                        flags = C;
                        if p < 0.0 { f64::NEG_INFINITY } else { f64::INFINITY }
                    }
                    5 => p / q,
                    _ => -p,
                };
                let over = if float {
                    let (f, over) = single(v);
                    r.d[0] = f.to_bits();
                    flags |= sign_flags(f as f64);
                    over
                } else {
                    // a product or quotient of two numbers that comes out as zero was too small
                    let small = v == 0.0 && p != 0.0 && matches!(func, 0x12 | 0x13);
                    let (v, over) = normal(v);
                    put(r, 0, v);
                    flags |= sign_flags(v);
                    over || small
                };
                flags |= if over { V } else { 0 };
            }
            0x16..=0x1A => return self.math_text(h, func, r),
            // integers and floating-point numbers to decimal digits
            0x1B | 0x1C => {
                let minus = func == 0x1B && (a as i32) < 0;
                let text = format!("{:010}\0", if minus { a.wrapping_neg() } else { a });
                text.bytes().enumerate().for_each(|(i, c)| h.write_u8(r.a[0].wrapping_add(i as u32), c));
                flags = if minus { N } else { 0 };
            }
            0x1D | 0x1E => {
                let v = if func == 0x1D { fx } else { x };
                let (text, exp) = digits(v, (r.d[2] & 0xFFFF) as usize, (r.d[2] >> 16) as i16);
                text.bytes().chain([0]).enumerate().for_each(|(i, c)| h.write_u8(r.a[0].wrapping_add(i as u32), c));
                r.d[0] = exp as u32;
                flags = if v < 0.0 { N } else { 0 };
            }
            // between the number formats
            0x1F => r.d[0] = (a as i32 as f32).to_bits(),
            0x20 => put(r, 0, a as i32 as f64),
            0x21 => r.d[0] = (a as f32).to_bits(),
            0x22 => put(r, 0, a as f64),
            0x23 | 0x24 => {
                let (v, over) = whole(if func == 0x23 { fx } else { x }, i32::MIN as f64, i32::MAX as f64);
                r.d[0] = v as i32 as u32;
                flags = if over { V } else { 0 };
            }
            0x25 | 0x26 => {
                let (v, over) = whole(if func == 0x25 { fx } else { x }, 0.0, u32::MAX as f64);
                r.d[0] = v as u32;
                flags = if over { V } else { 0 };
            }
            0x27 => put(r, 0, normal(fx).0),
            0x28 => {
                let (f, over) = single(x);
                r.d[0] = f.to_bits();
                flags = if over { V } else { 0 };
            }
            0x29 => r.d[0] = single(fx.trunc()).0.to_bits(),
            0x2A => {
                put(r, 0, normal(x.trunc()).0);
                put(r, 2, normal(x - x.trunc()).0);
            }
            0x2B => r.d[0] = single(fx.round_ties_even()).0.to_bits(),
            0x2C => put(r, 0, normal(x.round_ties_even()).0),
            // inferred: the exponent counts in powers of two from the integer's own value
            0x2D => {
                let (v, over) = normal(x.to_bits() as f64 * 2f64.powi(r.d[2] as i32));
                put(r, 0, v);
                flags = if over { V } else { 0 };
            }
            // functions to the precision of a double, whatever precision the program asks for
            0x2E..=0x38 => {
                let v = match func {
                    0x2E => x.sin(),
                    0x2F => x.cos(),
                    0x30 => x.tan(),
                    0x31 => x.asin(),
                    0x32 => x.acos(),
                    0x33 => x.atan(),
                    0x34 if x > 0.0 => x.ln(),
                    0x35 if x > 0.0 => x.log10(),
                    0x36 => x.sqrt(),
                    0x37 => x.exp(),
                    0x38 => {
                        let _ = z;
                        x.powf(y)
                    }
                    _ => f64::NAN,
                };
                if v.is_nan() {
                    return Out::Err(E_ILLARG);
                }
                put(r, 0, normal(v).0);
            }
            _ => return Out::Err(crate::err::E_UNKSVC),
        }
        r.ccr = (r.ccr as u32 & !15 | flags) as _;
        Out::Done
    }

    // Decimal text at a0 to a number: any kind, long, unsigned, float or double; a0 ends behind it.
    fn math_text(&mut self, h: &mut dyn Host, func: u16, r: &mut Regs) -> Out {
        let start = r.a[0];
        let mut text = String::new();
        let mut take = |h: &mut dyn Host, text: &mut String, set: &str| {
            let c = h.read_u8(r.a[0]) as char;
            let ok = set.contains(c);
            if ok {
                text.push(c);
                r.a[0] = r.a[0].wrapping_add(1);
            }
            ok
        };
        const DIGITS: &str = "0123456789";
        if func != 0x18 {
            take(h, &mut text, "+-");
        }
        while text.len() < 400 && take(h, &mut text, DIGITS) {}
        let real = matches!(func, 0x16 | 0x19 | 0x1A);
        let mut point = false;
        if real && take(h, &mut text, ".") {
            point = true;
            while text.len() < 400 && take(h, &mut text, DIGITS) {}
        }
        if !text.bytes().any(|c| c.is_ascii_digit()) {
            r.a[0] = start;
            return Out::Err(E_NOTNUM);
        }
        if real && take(h, &mut text, "eE") {
            point = true;
            let mut any = take(h, &mut text, "+-");
            while text.len() < 400 && take(h, &mut text, DIGITS) {
                any = true;
            }
            if !any {
                return Out::Err(E_FMTERR);
            }
        }
        let v = text.parse::<f64>().unwrap_or(0.0);
        let fits = v >= i32::MIN as f64 && v <= u32::MAX as f64;
        let mut flags = 0;
        match func {
            0x17 | 0x18 => {
                let (lo, hi) = if func == 0x17 { (i32::MIN as f64, i32::MAX as f64) } else { (0.0, u32::MAX as f64) };
                r.d[0] = v.clamp(lo, hi) as i64 as u32;
                flags = if v < lo || v > hi { V } else { 0 };
            }
            0x16 if !point && fits => {
                r.d[0] = v as i64 as u32;
                flags = if v < 0.0 { N } else { 0 };
            }
            0x19 => {
                let (f, over) = single(v);
                r.d[0] = f.to_bits();
                flags = if over { V } else { 0 };
            }
            _ => {
                let (v, over) = normal(v);
                (r.d[0], r.d[1]) = ((v.to_bits() >> 32) as u32, v.to_bits() as u32);
                flags |= if over || func == 0x16 { V } else { 0 };
            }
        }
        r.ccr = (r.ccr as u32 & !15 | flags) as _;
        Out::Done
    }
}
