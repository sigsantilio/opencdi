// NVRAM file system in the Green Book VII.3.3.4.1 layout.
use crate::err::*;

pub const SYNC: u32 = 0xDEAD_C0DE;
pub const AREA: u32 = 0x1FF8;
pub const HDR: u32 = 62;
pub const FIRST: u32 = 8;

pub trait Store {
    fn get(&mut self, a: u32) -> u8;
    // Size of the file area: header, files and the free block.
    fn area(&mut self) -> u32 {
        AREA
    }
    fn put(&mut self, a: u32, v: u8);
    fn long(&mut self, a: u32) -> u32 {
        (0..4).fold(0, |x, i| (x << 8) | self.get(a.wrapping_add(i)) as u32)
    }
    fn set_long(&mut self, a: u32, v: u32) {
        for i in 0..4 {
            self.put(a + i, (v >> (24 - 8 * i)) as u8);
        }
    }
}

impl Store for Vec<u8> {
    fn get(&mut self, a: u32) -> u8 { self[a as usize] }
    fn put(&mut self, a: u32, v: u8) { self[a as usize] = v }
}

fn name_at<S: Store + ?Sized>(s: &mut S, a: u32) -> String {
    let mut n = String::new();
    for i in 0..28 {
        let c = s.get(a.wrapping_add(i));
        if c == 0 || c == 0xFF {
            break;
        }
        n.push(c as char);
    }
    n
}

fn write_header<S: Store + ?Sized>(s: &mut S, a: u32, name: &[u8], attr: u8, next: u32, prev: u32, bsize: u32, fsize: u32) {
    for i in 0..28 {
        s.put(a + i, 0);
    }
    for (i, &c) in name.iter().enumerate().take(27) {
        s.put(a + i as u32, c);
    }
    s.set_long(a + 28, a + 45);
    s.set_long(a + 32, next);
    s.set_long(a + 36, prev);
    s.set_long(a + 40, bsize);
    s.put(a + 44, 0xF9);
    s.put(a + 45, attr);
    s.put(a + 46, 0);
    s.put(a + 47, 0);
    for (i, v) in [95u8, 1, 1, 12, 0].iter().enumerate() {
        s.put(a + 48 + i as u32, *v);
    }
    s.put(a + 53, 1);
    s.set_long(a + 54, fsize);
    for (i, v) in [95u8, 1, 1].iter().enumerate() {
        s.put(a + 58 + i as u32, *v);
    }
    s.put(a + 61, 0x10);
}

pub fn init<S: Store + ?Sized>(s: &mut S) {
    if s.long(0) == SYNC {
        return repair(s);
    }
    s.set_long(0, SYNC);
    s.set_long(4, FIRST);
    let area = s.area();
    write_header(s, FIRST, &[0xFF, 0x7E], 0x80, FIRST, FIRST, area - FIRST, 0);
}

// Makes the chain of blocks whole again after damage; the files before the damage and those its links still reach stay, a whole chain is left as it is.
pub fn repair<S: Store + ?Sized>(s: &mut S) {
    let (area, mut a, mut prev) = (s.area(), FIRST, FIRST);
    let set = |s: &mut S, at: u32, v: u32| if s.long(at) != v { s.set_long(at, v) };
    loop {
        let (next, size) = (s.long(a + 32), s.long(a + 40));
        if a == s.long(4) || s.get(a) == 0xFF {
            set(s, 4, a);
            return set(s, a + 40, area - a);
        }
        let fits = |n: u32| (a + HDR..=area - HDR).contains(&n);
        let end = if fits(next) { next } else { a.saturating_add(size) };
        if !fits(end) || s.get(a) == 0 {
            write_header(s, a, &[0xFF, 0x7E], 0x80, FIRST, prev, area - a, 0);
            return s.set_long(4, a);
        }
        set(s, a + 32, end);
        set(s, a + 40, end - a);
        if s.long(a + 54) > end - a - HDR {
            s.set_long(a + 54, end - a - HDR);
        }
        (prev, a) = (a, end);
    }
}

// True for the address of a file in the chain.
fn listed<S: Store + ?Sized>(s: &mut S, file: u32) -> bool {
    let (mut a, free) = (FIRST, free_addr(s));
    while a < file && a < free {
        a = s.long(a.wrapping_add(32));
    }
    a == file && a < free
}

pub fn free_addr<S: Store + ?Sized>(s: &mut S) -> u32 {
    s.long(4)
}

// Space a new file could hold: the free block minus one header.
pub fn free_space<S: Store + ?Sized>(s: &mut S) -> u32 {
    let f = free_addr(s);
    s.long(f + 40).saturating_sub(HDR)
}

pub fn find<S: Store + ?Sized>(s: &mut S, name: &str) -> Option<u32> {
    let free = free_addr(s);
    let mut a = FIRST;
    for _ in 0..256 {
        if a == free {
            return None;
        }
        if name_at(s, a).eq_ignore_ascii_case(name) {
            return Some(a);
        }
        a = s.long(a.wrapping_add(32));
    }
    None
}

// The files that come before this one in the list.
pub fn files_before<S: Store + ?Sized>(s: &mut S, file: u32) -> u32 {
    let (mut a, mut n) = (FIRST, 0);
    while a != file && n < 256 {
        a = s.long(a.wrapping_add(32));
        n += 1;
    }
    n
}

pub fn size<S: Store + ?Sized>(s: &mut S, a: u32) -> u32 {
    let most = s.area().saturating_sub(a.saturating_add(HDR));
    s.long(a + 54).min(most)
}

pub fn create<S: Store + ?Sized>(s: &mut S, name: &str, attr: u8) -> Result<u32, u16> {
    repair(s);
    if find(s, name).is_some() {
        return Err(E_CEF);
    }
    let f = free_addr(s);
    let fsize = s.long(f + 40);
    if fsize < 2 * HDR {
        return Err(E_FULL);
    }
    let prev = if f == FIRST { FIRST } else { s.long(f + 36) };
    let nf = f + HDR;
    write_header(s, f, name.as_bytes(), attr, nf, prev, HDR, 0);
    write_header(s, nf, &[0xFF, 0x7E], 0x80, FIRST, f, fsize - HDR, 0);
    s.set_long(4, nf);
    Ok(f)
}

pub fn read<S: Store + ?Sized>(s: &mut S, a: u32, pos: u32, n: u32) -> Vec<u8> {
    let end = pos.saturating_add(n).min(size(s, a));
    (pos..end).map(|p| s.get(a + HDR + p)).collect()
}

// Writes at a position and grows the file when needed; the file's address, which changes when it moves behind the others.
pub fn write<S: Store + ?Sized>(s: &mut S, a: u32, pos: u32, data: &[u8]) -> Result<u32, u16> {
    let end = pos.checked_add(data.len() as u32).ok_or(E_WRITE)?;
    let a = if end > size(s, a) { set_size(s, a, end)? } else { a };
    for (i, &b) in data.iter().enumerate() {
        s.put(a + HDR + pos + i as u32, b);
    }
    Ok(a)
}

// Sets the file size and returns the file's address; a file that grows moves behind the others first (a header must still fit in the free block, else E$Write).
pub fn set_size<S: Store + ?Sized>(s: &mut S, a: u32, new: u32) -> Result<u32, u16> {
    repair(s);
    if !listed(s, a) {
        return Err(E_WRITE);
    }
    let cur = size(s, a);
    let f = free_addr(s);
    let fsize = s.long(f + 40);
    if new > cur && fsize < (new - cur).saturating_add(HDR) {
        return Err(E_WRITE);
    }
    let a = if new == cur { a } else { move_last(s, a) };
    if new != cur {
        let nf = a + HDR + new;
        write_header(s, nf, &[0xFF, 0x7E], 0x80, FIRST, a, fsize + cur - new, 0);
        s.set_long(4, nf);
        s.set_long(a + 32, nf);
        s.set_long(a + 40, HDR + new);
        s.set_long(a + 54, new);
        // Inferred: new bytes read as zero
        for p in cur..new {
            s.put(a + HDR + p, 0);
        }
    }
    Ok(a)
}

// Removes a file: later blocks move down and the free block takes its space.
pub fn delete<S: Store + ?Sized>(s: &mut S, a: u32) {
    repair(s);
    if !listed(s, a) {
        return;
    }
    let a = move_last(s, a);
    let f = free_addr(s);
    let (room, prev) = (s.long(a + 40) + s.long(f + 40), if a == FIRST { FIRST } else { s.long(a + 36) });
    write_header(s, a, &[0xFF, 0x7E], 0x80, FIRST, prev, room, 0);
    s.set_long(4, a);
}

// The directory's bytes: the first 32 of each block, name and address of the descriptor (Green Book VII.2.4.11: records as RBF's).
pub fn directory<S: Store + ?Sized>(s: &mut S) -> Vec<u8> {
    let (free, mut a, mut out) = (free_addr(s), FIRST, Vec::new());
    for _ in 0..256 {
        if a == free {
            break;
        }
        out.extend((0..32).map(|i| s.get(a.wrapping_add(i))));
        a = s.long(a.wrapping_add(32));
    }
    out
}

// Sets the time of the last change: year, month, day, hour, minute; with `made` also the day of creation.
pub fn stamp<S: Store + ?Sized>(s: &mut S, a: u32, t: [u8; 5], made: bool) {
    for (i, &b) in t.iter().enumerate() {
        s.put(a + 48 + i as u32, b);
        if made && i < 3 {
            s.put(a + 58 + i as u32, b);
        }
    }
}

// Moves a file behind the others, later blocks move down; returns its new address.
pub fn move_last<S: Store + ?Sized>(s: &mut S, a: u32) -> u32 {
    repair(s);
    let f = free_addr(s);
    if !listed(s, a) || s.long(a + 32) == f {
        return a;
    }
    let bsize = s.long(a + 40);
    let saved: Vec<u8> = (0..bsize).map(|i| s.get(a + i)).collect();
    for x in a..f - bsize {
        let v = s.get(x + bsize);
        s.put(x, v);
    }
    let mut prev = if a == FIRST { FIRST } else { s.long(a + 36) };
    let mut x = a;
    let t = f - bsize;
    while x < t {
        let size = s.long(x + 40);
        s.set_long(x + 28, x + 45);
        s.set_long(x + 32, x + size);
        s.set_long(x + 36, prev);
        prev = x;
        x += size;
    }
    for (i, &v) in saved.iter().enumerate() {
        s.put(t + i as u32, v);
    }
    s.set_long(t + 28, t + 45);
    s.set_long(t + 32, f);
    s.set_long(t + 36, prev);
    s.set_long(f + 36, t);
    t
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fresh() -> Vec<u8> {
        let mut v = vec![0u8; AREA as usize];
        init(&mut v);
        v
    }

    #[test]
    fn fresh_area_has_one_free_block() {
        let mut v = fresh();
        assert_eq!(free_addr(&mut v), 8);
        assert_eq!(free_space(&mut v), AREA - 8 - 62);
        assert!(find(&mut v, "csd").is_none());
    }

    #[test]
    fn a_damaged_area_is_made_whole_and_keeps_the_files_it_can() {
        let mut v = fresh();
        for n in ["one", "two", "three"] {
            let a = create(&mut v, n, 0x1B).unwrap();
            write(&mut v, a, 0, n.as_bytes()).unwrap();
        }
        let (two, good, free) = (find(&mut v, "two").unwrap(), v.clone(), free_addr(&mut v));
        let mut left = |at: u32, n: u32| {
            let mut v = good.clone();
            v.set_long(at, n);
            init(&mut v);
            let a = create(&mut v, "new", 0x1B).unwrap();
            write(&mut v, a, 0, &[7; 100]).unwrap();
            ["one", "two", "three"].map(|n| find(&mut v, n).is_some_and(|a| read(&mut v, a, 0, 9) == n.as_bytes()))
        };
        assert_eq!(left(two + 32, 0x1234_5678), [true; 3], "a bad link: the size leads on");
        assert_eq!(left(two + 40, 0), [true; 3], "a bad size: the link leads on");
        assert_eq!(left(4, 0x5000), [true; 3], "a bad address of the free block");
        assert_eq!(left(free + 40, 0), [true; 3], "a free block without a size");
        assert_eq!(left(two, 0), [true, false, false], "a block without a name ends the chain");
        let mut same = good.clone();
        init(&mut same);
        assert!(same == good, "a whole area stays as it is");
        let mut wild: Vec<u8> = (0..AREA).map(|i| (i * i * 31 >> 7) as u8).collect();
        wild.set_long(0, SYNC);
        init(&mut wild);
        assert!(create(&mut wild, "new", 0x1B).is_ok() || free_space(&mut wild) < HDR);
    }

    #[test]
    fn create_write_read_and_free_space() {
        let mut v = fresh();
        let a = create(&mut v, "csd", 0x1B).unwrap();
        assert_eq!(a, 8);
        write(&mut v, a, 0, b"0:sys:\r").unwrap();
        assert_eq!(size(&mut v, a), 7);
        assert_eq!(read(&mut v, a, 0, 100), b"0:sys:\r");
        assert_eq!(free_addr(&mut v), 8 + 62 + 7);
        let b = create(&mut v, "hotel_mario", 3).unwrap();
        write(&mut v, b, 0, &[0u8; 62]).unwrap();
        assert_eq!(v.long(b + 40), 124);
        assert_eq!(find(&mut v, "HOTEL_MARIO"), Some(b));
        assert_eq!(free_addr(&mut v), b + 124);
        assert_eq!(v.get(b + 45), 3);
    }

    #[test]
    fn a_growing_file_moves_behind_the_others_and_a_full_area_refuses() {
        let mut v = fresh();
        let a = create(&mut v, "a", 3).unwrap();
        let b = create(&mut v, "b", 3).unwrap();
        assert_eq!(write(&mut v, b, 0, b"bb"), Ok(b));
        assert_eq!(write(&mut v, a, 0, b"x"), Ok(8 + 64));
        assert_eq!(find(&mut v, "b"), Some(8));
        assert_eq!((read(&mut v, 8, 0, 9), read(&mut v, 72, 0, 9)), (b"bb".to_vec(), b"x".to_vec()));
        assert_eq!(create(&mut v, "b", 3), Err(E_CEF));
        let c = create(&mut v, "c", 3).unwrap();
        let room = free_space(&mut v);
        assert_eq!(write(&mut v, c, 0, &vec![0u8; room as usize + 1]), Err(E_WRITE));
        assert_eq!(write(&mut v, c, 0, &vec![0u8; room as usize]), Ok(c));
        assert_eq!(set_size(&mut v, c, 0), Ok(c));
        assert_eq!(free_space(&mut v), room);
    }

    #[test]
    fn a_deleted_file_leaves_no_gap() {
        // The blocks that a delete moves
        let mut v = fresh();
        let room = free_space(&mut v);
        for (n, l) in [("prefs", 66), ("Znth09", 424), ("csd", 118)] {
            let a = create(&mut v, n, 3).unwrap();
            write(&mut v, a, 0, &vec![n.len() as u8; l]).unwrap();
        }
        delete(&mut v, 0x88);
        assert_eq!((find(&mut v, "Znth09"), find(&mut v, "csd"), free_addr(&mut v)), (None, Some(0x88), 0x13C));
        assert_eq!((v.long(0x13C + 40), v.long(0x13C + 36), v.long(0x13C + 32)), (7868, 0x88, 8));
        assert_eq!(read(&mut v, 0x88, 0, 200), vec![3u8; 118]);
        let d = directory(&mut v);
        assert_eq!((d.len(), &d[..6], &d[32..36], be32(&d[60..])), (64, &b"prefs\0"[..], &b"csd\0"[..], 0x88 + 45));
        delete(&mut v, 0x88);
        delete(&mut v, 8);
        assert_eq!((free_addr(&mut v), free_space(&mut v)), (8, room));
    }

    fn be32(b: &[u8]) -> u32 {
        u32::from_be_bytes([b[0], b[1], b[2], b[3]])
    }

    #[test]
    fn a_moved_file_goes_behind_the_others_with_its_data() {
        let mut v = fresh();
        let a = create(&mut v, "csd", 0x1B).unwrap();
        write(&mut v, a, 0, b"0:sys:\r").unwrap();
        let b = create(&mut v, "prefs", 3).unwrap();
        write(&mut v, b, 0, b"pp").unwrap();
        let t = move_last(&mut v, a);
        assert_eq!(find(&mut v, "prefs"), Some(8));
        assert_eq!(read(&mut v, 8, 0, 9), b"pp");
        assert_eq!(t, 8 + 64);
        assert_eq!(find(&mut v, "csd"), Some(t));
        assert_eq!(read(&mut v, t, 0, 9), b"0:sys:\r");
        let f = free_addr(&mut v);
        assert_eq!((v.long(t + 36), v.long(8 + 32), v.long(f + 36)), (8, t, t));
        write(&mut v, t, 0, b"0:sys:\r1:/cd:\r").unwrap();
        assert_eq!(read(&mut v, t, 7, 9), b"1:/cd:\r");
    }

    #[test]
    fn init_keeps_existing_content() {
        let mut v = fresh();
        let a = create(&mut v, "keep", 3).unwrap();
        write(&mut v, a, 0, b"abc").unwrap();
        init(&mut v);
        let k = find(&mut v, "keep").unwrap();
        assert_eq!(read(&mut v, k, 0, 3), b"abc");
    }
}
