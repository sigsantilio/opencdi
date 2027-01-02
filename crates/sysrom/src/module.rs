// Module headers and the module directory (OS-9 Technical Manual, figures 1-4 and 1-5).
use crate::host::Mem;

pub const SYNC: u16 = 0x4AFC;
pub const OFF_SIZE: u32 = 4;
pub const OFF_NAME: u32 = 0x0C;
pub const OFF_TYPE: u32 = 0x12;
pub const OFF_ATTR: u32 = 0x14;
pub const OFF_PARITY: u32 = 0x2E;
pub const OFF_EXEC: u32 = 0x30;
pub const OFF_MEM: u32 = 0x38;
pub const OFF_STACK: u32 = 0x3C;
pub const OFF_IDATA: u32 = 0x40;

#[derive(Clone, Debug)]
pub struct Header {
    pub size: u32,
    pub name: String,
    pub type_lang: u16,
    pub attr_rev: u16,
    pub exec: u32,
    pub mem: u32,
    pub stack: u32,
    pub idata: u32,
    pub irefs: u32,
}

#[derive(Clone, Debug)]
pub struct Entry {
    pub addr: u32,
    pub hdr: Header,
    pub links: u32,
    pub block: Option<(u32, u32)>,
}

pub fn be16(b: &[u8], o: usize) -> u16 {
    u16::from_be_bytes([b[o], b[o + 1]])
}

pub fn be32(b: &[u8], o: usize) -> u32 {
    u32::from_be_bytes([b[o], b[o + 1], b[o + 2], b[o + 3]])
}

// Reads a module name: ASCII with the last character's high bit set, or NUL-terminated.
pub fn cname(b: &[u8], mut o: usize) -> String {
    let mut s = String::new();
    while o < b.len() {
        let c = b[o];
        s.push((c & 0x7F) as char);
        if c & 0x80 != 0 || c == 0 {
            if c == 0 {
                s.pop();
            }
            break;
        }
        o += 1;
    }
    s
}

// Header parity: the XOR of the first 24 words is 0xFFFF.
pub fn parity_ok(b: &[u8]) -> bool {
    b.len() >= 0x30 && (0..24).fold(0u16, |x, i| x ^ be16(b, i * 2)) == 0xFFFF
}

// OS-9 module CRC: 24 bits, polynomial 0x800063, initial value 0xFFFFFF, result complemented.
pub fn crc24(b: &[u8]) -> u32 {
    !crc_raw(b) & 0xFF_FFFF
}

fn crc_raw(b: &[u8]) -> u32 {
    let mut crc: u32 = 0xFF_FFFF;
    for &byte in b {
        crc ^= (byte as u32) << 16;
        for _ in 0..8 {
            crc <<= 1;
            if crc & 0x100_0000 != 0 {
                crc ^= 0x80_0063;
            }
        }
        crc &= 0xFF_FFFF;
    }
    crc
}

pub fn crc_ok(module: &[u8]) -> bool {
    crc_raw(module) == 0x80_0FE3
}

// Parses and checks the header at the start of `b`; `check_crc` also verifies the whole module.
pub fn parse(b: &[u8], check_crc: bool) -> Result<Header, u16> {
    if b.len() < 0x30 || be16(b, 0) != SYNC || !parity_ok(b) {
        return Err(crate::err::E_BMID);
    }
    let size = be32(b, OFF_SIZE as usize);
    if (size as usize) > b.len() || size < 0x34 {
        return Err(crate::err::E_BMID);
    }
    if check_crc && !crc_ok(&b[..size as usize]) {
        return Err(crate::err::E_BMCRC);
    }
    let long = |o: u32| if b.len() >= o as usize + 4 { be32(b, o as usize) } else { 0 };
    Ok(Header {
        size,
        name: cname(b, be32(b, OFF_NAME as usize) as usize),
        type_lang: be16(b, OFF_TYPE as usize),
        attr_rev: be16(b, OFF_ATTR as usize),
        exec: long(OFF_EXEC),
        mem: long(OFF_MEM),
        stack: long(OFF_STACK),
        idata: long(OFF_IDATA),
        irefs: long(OFF_IDATA + 4),
    })
}

#[derive(Default)]
pub struct Directory {
    pub entries: Vec<Entry>,
}

impl Directory {
    pub fn find(&self, name: &str) -> Option<usize> {
        self.entries.iter().position(|e| e.hdr.name.eq_ignore_ascii_case(name))
    }

    pub fn find_addr(&self, addr: u32) -> Option<usize> {
        self.entries.iter().position(|e| e.addr == addr)
    }

    pub fn add(&mut self, e: Entry) -> usize {
        self.entries.push(e);
        self.entries.len() - 1
    }

    // Drops one link; returns the memory block of an entry that left the directory (a module in ROM stays at no links).
    pub fn unlink(&mut self, i: usize) -> Option<(u32, u32)> {
        let e = &mut self.entries[i];
        e.links = e.links.saturating_sub(1);
        let Some(b) = e.block.filter(|_| e.links == 0) else { return None };
        // OS-9 Technical Manual (F$UnLink, module groups): the memory of modules loaded together goes when none of them is linked
        if self.entries.iter().any(|x| x.block == Some(b) && x.links > 0) {
            return None;
        }
        self.entries.retain(|x| x.block != Some(b));
        Some(b)
    }

    // Takes an entry out; returns its block once no other module of the same load lives in it.
    pub fn remove(&mut self, i: usize) -> Option<(u32, u32)> {
        let b = self.entries.remove(i).block?;
        if self.entries.iter().any(|e| e.block == Some(b)) { None } else { Some(b) }
    }
}

// Builds a minimal valid module (tests and generated headers): header, name, body, CRC.
pub fn build(name: &str, type_lang: u16, attr_rev: u16, exec: u32, mem: u32, stack: u32, body: &[u8]) -> Vec<u8> {
    build_at(0x48, name, type_lang, attr_rev, exec, mem, stack, body)
}

// A module whose name starts at name_off, after the header fields its type uses.
pub fn build_at(name_off: u32, name: &str, type_lang: u16, attr_rev: u16, exec: u32, mem: u32, stack: u32, body: &[u8]) -> Vec<u8> {
    let body_off = (name_off + name.len() as u32 + 2) & !1; // body starts on an even address (data modules are written with long moves)
    let size = body_off + body.len() as u32 + 3;
    let mut m = vec![0u8; size as usize];
    m[0..2].copy_from_slice(&SYNC.to_be_bytes());
    m[4..8].copy_from_slice(&size.to_be_bytes());
    m[0x0C..0x10].copy_from_slice(&name_off.to_be_bytes());
    m[0x12..0x14].copy_from_slice(&type_lang.to_be_bytes());
    m[0x14..0x16].copy_from_slice(&attr_rev.to_be_bytes());
    m[0x30..0x34].copy_from_slice(&(body_off + exec).to_be_bytes());
    if name_off >= 0x48 {
        m[0x38..0x3C].copy_from_slice(&mem.to_be_bytes());
        m[0x3C..0x40].copy_from_slice(&stack.to_be_bytes());
    }
    let n = name.as_bytes();
    m[name_off as usize..name_off as usize + n.len()].copy_from_slice(n);
    m[name_off as usize + n.len() - 1] |= 0x80;
    m[body_off as usize..body_off as usize + body.len()].copy_from_slice(body);
    let x = (0..23).fold(0u16, |x, i| x ^ be16(&m, i * 2));
    m[0x2E..0x30].copy_from_slice(&(!x).to_be_bytes());
    let n = m.len() - 3;
    let c = crc24(&m[..n]);
    m[n..].copy_from_slice(&c.to_be_bytes()[1..]);
    m
}

pub fn read_header<M: Mem + ?Sized>(m: &mut M, addr: u32) -> Option<Header> {
    let mut b = vec![0u8; 0x50];
    for (i, x) in b.iter_mut().enumerate() {
        *x = m.read_u8(addr + i as u32);
    }
    if be16(&b, 0) != SYNC {
        return None;
    }
    let size = be32(&b, 4) as usize;
    let mut full = vec![0u8; size.min(0x100000)];
    for (i, x) in full.iter_mut().enumerate() {
        *x = m.read_u8(addr + i as u32);
    }
    parse(&full, false).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn built_module_parses_and_crc_checks() {
        let m = build("cdi_test", 0x0101, 0x8001, 0, 0x2600, 0xC00, &[1, 2, 3, 4, 5]);
        assert!(parity_ok(&m));
        let h = parse(&m, false).unwrap();
        assert_eq!(h.name, "cdi_test");
        assert_eq!((h.type_lang, h.attr_rev, h.mem, h.stack), (0x0101, 0x8001, 0x2600, 0xC00));
        assert_eq!(h.exec, 0x48 + 10);
        assert!(parse(&m, true).is_ok());
        let mut bad = m.clone();
        bad[0x50] ^= 1;
        assert_eq!(parse(&bad, true).unwrap_err(), crate::err::E_BMCRC);
    }

    #[test]
    fn bad_sync_and_parity_are_refused() {
        let mut m = build("x", 0x0101, 0x8001, 0, 0, 0, &[0; 4]);
        m[0x10] ^= 1;
        assert_eq!(parse(&m, false).unwrap_err(), crate::err::E_BMID);
        let mut m = build("x", 0x0101, 0x8001, 0, 0, 0, &[0; 4]);
        m[0] = 0;
        assert_eq!(parse(&m, false).unwrap_err(), crate::err::E_BMID);
    }

    #[test]
    fn directory_counts_links() {
        let h = parse(&build("m", 0x0101, 0x8001, 0, 0, 0, &[0; 4]), false).unwrap();
        let mut d = Directory::default();
        let i = d.add(Entry { addr: 0x1000, hdr: h, links: 2, block: Some((0x1000, 0x80)) });
        assert_eq!(d.find("M"), Some(i));
        assert_eq!(d.unlink(i), None);
        assert_eq!(d.unlink(0), Some((0x1000, 0x80)));
        assert!(d.find("m").is_none());
    }
}
