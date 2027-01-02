// Read-only CD-i disc volume: label, path table and directory records (Green Book chapter III, figures III.1 and III.8).
use crate::host::{Disc, SECTOR_RAW};
use crate::module::{be16, be32};

const DATA_AT: usize = 24;
pub const SECTOR_DATA: usize = 2048;

#[derive(Clone, Debug)]
pub struct DirEntry {
    pub name: String,
    pub lbn: u32,
    pub size: u32,
    pub dir: bool,
}

#[derive(Clone, Debug)]
pub struct Volume {
    pub root_lbn: u32,
    pub root_size: u32,
    pub application: String,
    pub path_table: u32,
}

pub fn read_data(d: &mut dyn Disc, lbn: u32, out: &mut [u8; SECTOR_DATA]) -> bool {
    let mut raw = [0u8; SECTOR_RAW];
    if !d.read_sector(lbn, &mut raw) {
        return false;
    }
    out.copy_from_slice(&raw[DATA_AT..DATA_AT + SECTOR_DATA]);
    true
}

// The label of a CD-i disc, or of a bridge disc such as a Video CD: ISO 9660 with the same fields in the same places
fn is_label(s: &[u8; SECTOR_DATA]) -> bool {
    s[0] == 1 && (&s[1..6] == b"CD-I " || &s[1..6] == b"CD001" && s[8..].starts_with(b"CD-RTOS"))
}

// Reads the disc label at sector 16; none for a disc without the CD-i label.
pub fn mount(d: &mut dyn Disc) -> Option<Volume> {
    let mut s = [0u8; SECTOR_DATA];
    if !read_data(d, 16, &mut s) || !is_label(&s) {
        return None;
    }
    let pt_lbn = be32(&s, 148);
    let application = String::from_utf8_lossy(&s[574..574 + 128]).split(' ').next().unwrap_or("").trim_end_matches('\0').to_string();
    let mut p = [0u8; SECTOR_DATA];
    if !read_data(d, pt_lbn, &mut p) {
        return None;
    }
    let root_lbn = be32(&p, 2);
    let mut r = [0u8; SECTOR_DATA];
    if !read_data(d, root_lbn, &mut r) {
        return None;
    }
    Some(Volume { root_lbn, root_size: be32(&r, 14), application, path_table: be32(&s, 136) })
}

pub fn list(d: &mut dyn Disc, lbn: u32, size: u32) -> Vec<DirEntry> {
    let mut out = Vec::new();
    let mut s = [0u8; SECTOR_DATA];
    for n in 0..size.div_ceil(SECTOR_DATA as u32) {
        if !read_data(d, lbn + n, &mut s) {
            break;
        }
        let mut o = 0usize;
        while o + 34 <= SECTOR_DATA && s[o] != 0 {
            let len = s[o] as usize;
            let nl = s[o + 32] as usize;
            if o + 33 + nl > SECTOR_DATA || len < 34 {
                break;
            }
            let pad = if nl % 2 == 0 { 1 } else { 0 };
            let at = o + 33 + nl + pad + 4;
            let attr = if at + 2 <= SECTOR_DATA { be16(&s, at) } else { 0 };
            let name = String::from_utf8_lossy(&s[o + 33..o + 33 + nl]).to_string();
            if !(nl == 1 && (s[o + 33] == 0 || s[o + 33] == 1)) {
                out.push(DirEntry { name, lbn: be32(&s, o + 6), size: be32(&s, o + 14), dir: attr & 0x8000 != 0 || s[o + 25] & 2 != 0 });
            }
            o += len;
        }
    }
    out
}

// Names match in any case, and the `;1` that ends a bridge disc's names may be left out (Star Trek II, Super Game 300)
fn same_name(on_disc: &str, asked: &str) -> bool {
    on_disc.eq_ignore_ascii_case(asked) || on_disc.split_once(';').is_some_and(|(n, _)| n.eq_ignore_ascii_case(asked))
}

// A path without `.` and `..` names (OS-9 Technical Manual, path lists); the top directory is its own parent
pub fn plain(path: &str) -> String {
    let dots = |p: &str| !p.is_empty() && p.bytes().all(|b| b == b'.');
    if !path.split('/').any(dots) {
        return path.to_string();
    }
    let mut out: Vec<&str> = Vec::new();
    for part in path.split('/').filter(|p| !p.is_empty()) {
        match dots(part) {
            // one dot more is one directory higher
            true => out.truncate(out.len().saturating_sub(part.len() - 1)),
            false => out.push(part),
        }
    }
    out.join("/")
}

impl Volume {
    // Resolves a path of names against the root (no leading slash); case-insensitive.
    pub fn lookup(&self, d: &mut dyn Disc, dir: Option<(u32, u32)>, path: &str) -> Option<DirEntry> {
        let (mut lbn, mut size) = dir.unwrap_or((self.root_lbn, self.root_size));
        let parts: Vec<&str> = path.split('/').filter(|p| !p.is_empty()).collect();
        for (i, part) in parts.iter().enumerate() {
            let e = list(d, lbn, size).into_iter().find(|e| same_name(&e.name, part))?;
            if i + 1 == parts.len() {
                return Some(e);
            }
            if !e.dir {
                return None;
            }
            (lbn, size) = (e.lbn, e.size);
        }
        None
    }

    // The sector of its directory a path's record lies in, or the last one when there is no such record.
    pub fn record_sector(&self, d: &mut dyn Disc, path: &str) -> u32 {
        let (dir, name) = path.trim_matches('/').rsplit_once('/').unwrap_or(("", path.trim_matches('/')));
        let (lbn, size) = match dir {
            "" => (self.root_lbn, self.root_size),
            _ => match self.lookup(d, None, dir) {
                Some(e) if e.dir => (e.lbn, e.size),
                _ => return 0,
            },
        };
        let n = size.div_ceil(SECTOR_DATA as u32).max(1);
        (0..n).find(|&k| list(d, lbn + k, SECTOR_DATA as u32).iter().any(|e| same_name(&e.name, name))).unwrap_or(n - 1)
    }

    // Entries a search of the directory passes before it finds the file, `.` and `..` included.
    pub fn entries_before(&self, d: &mut dyn Disc, path: &str) -> u32 {
        let (dir, name) = path.trim_matches('/').rsplit_once('/').unwrap_or(("", path.trim_matches('/')));
        let (lbn, size) = match dir {
            "" => (self.root_lbn, self.root_size),
            _ => match self.lookup(d, None, dir) {
                Some(e) if e.dir => (e.lbn, e.size),
                _ => return 0,
            },
        };
        2 + list(d, lbn, size).iter().take_while(|e| !same_name(&e.name, name)).count() as u32
    }

    // Reads `len` bytes of a Form 1 file from byte `pos`.
    pub fn read(&self, d: &mut dyn Disc, e: &DirEntry, pos: u32, len: u32) -> Vec<u8> {
        let end = pos.saturating_add(len).min(e.size);
        let mut out = Vec::new();
        let mut at = pos;
        let mut s = [0u8; SECTOR_DATA];
        while at < end {
            let sec = at / SECTOR_DATA as u32;
            if !read_data(d, e.lbn + sec, &mut s) {
                break;
            }
            let from = (at % SECTOR_DATA as u32) as usize;
            let n = (SECTOR_DATA - from).min((end - at) as usize);
            out.extend_from_slice(&s[from..from + n]);
            at += n as u32;
        }
        out
    }
}

#[cfg(test)]
pub mod tests {
    use super::*;

    pub struct Img(pub Vec<[u8; SECTOR_RAW]>);

    impl Disc for Img {
        fn present(&self) -> bool { true }
        fn total_sectors(&self) -> u32 { self.0.len() as u32 }
        fn read_sector(&mut self, lba: u32, out: &mut [u8; SECTOR_RAW]) -> bool {
            self.0.get(lba as usize).map(|s| *out = *s).is_some()
        }
    }

    fn put(img: &mut Img, lbn: usize, data: &[u8]) {
        for (i, c) in data.chunks(SECTOR_DATA).enumerate() {
            let s = &mut img.0[lbn + i];
            s[DATA_AT..DATA_AT + c.len()].copy_from_slice(c);
        }
    }

    fn rec(name: &str, lbn: u32, size: u32, dir: bool) -> Vec<u8> {
        let nl = name.len();
        let pad = if nl % 2 == 0 { 1 } else { 0 };
        let len = 34 + nl + pad + 8;
        let mut r = vec![0u8; len];
        r[0] = len as u8;
        r[6..10].copy_from_slice(&lbn.to_be_bytes());
        r[14..18].copy_from_slice(&size.to_be_bytes());
        r[32] = nl as u8;
        r[33..33 + nl].copy_from_slice(name.as_bytes());
        let at = 33 + nl + pad + 4;
        r[at..at + 2].copy_from_slice(&(if dir { 0x8000u16 } else { 0 }).to_be_bytes());
        r
    }

    // Synthetic volume: root with a file, a program and a sub-directory holding one file.
    pub fn synthetic(app: &str, files: &[(&str, &[u8])]) -> Img {
        let mut img = Img(vec![[0u8; SECTOR_RAW]; 64]);
        let mut label = vec![0u8; SECTOR_DATA];
        label[0] = 1;
        label[1..6].copy_from_slice(b"CD-I ");
        label[148..152].copy_from_slice(&20u32.to_be_bytes());
        label[574..574 + app.len()].copy_from_slice(app.as_bytes());
        for b in label[574 + app.len()..574 + 128].iter_mut() {
            *b = b' ';
        }
        put(&mut img, 16, &label);
        let mut pt = vec![0u8; SECTOR_DATA];
        pt[0] = 1;
        pt[2..6].copy_from_slice(&21u32.to_be_bytes());
        put(&mut img, 20, &pt);
        let mut root = Vec::new();
        root.extend(rec("\0", 21, 2048, true));
        root.extend(rec("\u{1}", 21, 2048, true));
        let mut next = 30u32;
        for (n, data) in files {
            let (dir_part, file) = n.rsplit_once('/').map_or(("", *n), |(a, b)| (a, b));
            let _ = dir_part;
            root.extend(rec(file, next, data.len() as u32, false));
            put(&mut img, next as usize, data);
            next += (data.len() as u32).div_ceil(2048).max(1);
        }
        put(&mut img, 21, &root);
        img
    }

    #[test]
    fn mounts_and_reads_a_file_across_sectors() {
        let big: Vec<u8> = (0..5000u32).map(|i| (i % 251) as u8).collect();
        let mut img = synthetic("cdi_app", &[("cdi_app", &big), ("SMALL", b"hi")]);
        let v = mount(&mut img).unwrap();
        assert_eq!(v.application, "cdi_app");
        let e = v.lookup(&mut img, None, "CDI_APP").unwrap();
        assert_eq!(e.size, 5000);
        assert_eq!(v.read(&mut img, &e, 0, 5000), big);
        assert_eq!(v.read(&mut img, &e, 2040, 20), &big[2040..2060]);
        assert_eq!(v.read(&mut img, &e, 4990, 100), &big[4990..]);
        assert!(v.lookup(&mut img, None, "nope").is_none());
    }

    #[test]
    fn finds_the_directory_sector_of_a_record() {
        let mut img = synthetic("a", &[("a", b"1")]);
        let mut root = rec("\0", 21, 4096, true);
        root.resize(SECTOR_DATA, 0);
        root.extend(rec("late", 30, 1, false));
        root.resize(2 * SECTOR_DATA, 0);
        put(&mut img, 21, &root);
        let v = mount(&mut img).unwrap();
        assert_eq!(["late", "/LATE", "none"].map(|n| v.record_sector(&mut img, n)), [1, 1, 1]);
    }

    #[test]
    fn counts_the_entries_a_search_passes() {
        let mut img = synthetic("a", &[("a", b"1"), ("b", b"2"), ("c", b"3")]);
        let v = mount(&mut img).unwrap();
        assert_eq!(["a", "/C", "none", "nodir/a"].map(|n| v.entries_before(&mut img, n)), [2, 4, 5, 0]);
    }

    #[test]
    fn a_bridge_disc_is_mounted_and_a_plain_iso_disc_is_not() {
        let mut img = synthetic("CDI_VCD.APP;1", &[("CDI_VCD.APP;1", b"program")]);
        img.0[16][DATA_AT + 1..DATA_AT + 6].copy_from_slice(b"CD001");
        assert!(mount(&mut img).is_none());
        img.0[16][DATA_AT + 8..DATA_AT + 25].copy_from_slice(b"CD-RTOS CD-BRIDGE");
        let v = mount(&mut img).unwrap();
        let e = v.lookup(&mut img, None, &v.application.clone()).unwrap();
        assert_eq!(v.read(&mut img, &e, 0, 7), b"program");
        assert!(v.lookup(&mut img, None, "cdi_vcd.app").is_some() && v.lookup(&mut img, None, "cdi_vcd").is_none());
    }

    #[test]
    fn dots_in_a_path_go_up() {
        let all = ["../DATA/x", "A/B/../c", "/A/./b", "A/B/.../c", "a.b/..c", ".."].map(plain);
        assert_eq!(all, ["DATA/x", "A/c", "A/b", "c", "a.b/..c", ""]);
    }

    #[test]
    fn disc_without_label_is_refused() {
        let mut img = Img(vec![[0u8; SECTOR_RAW]; 32]);
        assert!(mount(&mut img).is_none());
    }
}
