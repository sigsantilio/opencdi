// Colored memory lists: free blocks per bank, top-down first fit, 16-byte granules.
pub const GRANULE: u32 = 16;

#[derive(Clone, Debug)]
pub struct Bank {
    pub color: u8,
    pub(crate) free: Vec<(u32, u32)>,
    // a system extent: serves the system's own blocks, never a title's request
    pub sys: bool,
}

impl Bank {
    pub fn new(color: u8, start: u32, end: u32) -> Self {
        Self { color, free: vec![(start, end - start)], sys: false }
    }

    // Takes [lo, hi) out of the free list; false when part of it is in use.
    fn carve(&mut self, lo: u32, hi: u32) -> bool {
        let Some(i) = self.free.iter().position(|&(s, l)| s <= lo && hi <= s + l) else { return false };
        let (s, l) = self.free.remove(i);
        if hi < s + l {
            self.free.insert(i, (hi, s + l - hi));
        }
        if s < lo {
            self.free.insert(i, (s, lo - s));
        }
        true
    }

    pub fn alloc(&mut self, size: u32) -> Option<u32> {
        let size = round(size);
        let i = self.free.iter().rposition(|&(_, l)| l >= size)?;
        let (s, l) = self.free[i];
        let addr = s + l - size;
        if l == size {
            self.free.remove(i);
        } else {
            self.free[i].1 = l - size;
        }
        Some(addr)
    }

    pub fn alloc_low(&mut self, size: u32) -> Option<u32> {
        let size = round(size);
        let i = self.free.iter().position(|&(_, l)| l >= size)?;
        let (s, l) = self.free[i];
        if l == size {
            self.free.remove(i);
        } else {
            self.free[i] = (s + size, l - size);
        }
        Some(s)
    }

    pub fn contains(&self, addr: u32, end: u32) -> bool {
        addr >= self.lo() && end <= self.hi()
    }

    fn lo(&self) -> u32 {
        self.free.first().map_or(0, |f| f.0)
    }

    fn hi(&self) -> u32 {
        self.free.last().map_or(0, |f| f.0 + f.1)
    }

    pub fn release(&mut self, addr: u32, size: u32) {
        let size = round(size);
        let i = self.free.iter().position(|&(s, _)| s > addr).unwrap_or(self.free.len());
        self.free.insert(i, (addr, size));
        if i + 1 < self.free.len() && self.free[i].0 + self.free[i].1 == self.free[i + 1].0 {
            self.free[i].1 += self.free[i + 1].1;
            self.free.remove(i + 1);
        }
        if i > 0 && self.free[i - 1].0 + self.free[i - 1].1 == self.free[i].0 {
            self.free[i - 1].1 += self.free[i].1;
            self.free.remove(i);
        }
    }

    pub fn free_list(&self) -> Vec<(u32, u32)> {
        self.free.clone()
    }

    pub fn free_bytes(&self) -> u32 {
        self.free.iter().map(|f| f.1).sum()
    }
}

// CDI_SYSROM_MEMLOG lists every request and return of general memory.
fn memlog() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var_os("CDI_SYSROM_MEMLOG").is_some())
}

// More than any player has: a larger request cannot succeed, and the host does not build it.
pub const MOST: u32 = 0x40_0000;

pub fn round(n: u32) -> u32 {
    n.div_ceil(GRANULE).saturating_mul(GRANULE)
}

#[derive(Clone, Debug)]
pub struct Memory {
    pub banks: Vec<Bank>,
    // Every live block: (address, size) so a return can find its bank.
    pub(crate) span: Vec<(u32, u32, u8)>,
}

impl Memory {
    pub fn new(banks: Vec<Bank>) -> Self {
        let span = banks.iter().map(|b| (b.lo(), b.hi() - b.lo(), b.color)).collect();
        Self { banks, span }
    }

    // Start, end and colour of every bank, in list order (system extents lie inside them).
    pub fn areas(&self) -> Vec<(u32, u32, u8)> {
        self.banks.iter().zip(&self.span).filter(|(b, _)| !b.sys).map(|(b, sp)| (sp.0, sp.0 + sp.1, b.color)).collect()
    }

    // Makes [lo, hi) a system extent: the system's own blocks come from it first, a title's never.
    pub fn reserve(&mut self, lo: u32, hi: u32) -> bool {
        let Some(i) = self.bank_at(lo, false) else { return false };
        if !self.banks[i].carve(lo, hi) {
            return false;
        }
        let color = self.banks[i].color;
        // system extents lead the list in address order, so a bottom-up request starts at the lowest
        let at = self.banks.iter().zip(&self.span).position(|(b, sp)| !b.sys || sp.0 > lo).unwrap_or(self.banks.len());
        self.banks.insert(at, Bank { color, free: vec![(lo, hi - lo)], sys: true });
        self.span.insert(at, (lo, hi - lo, color));
        true
    }

    // Gives a system extent's free part back to its bank; blocks still in use return there when freed.
    pub fn unreserve(&mut self, lo: u32) {
        let Some(i) = self.banks.iter().zip(&self.span).position(|(b, sp)| b.sys && sp.0 == lo) else { return };
        let b = self.banks.remove(i);
        self.span.remove(i);
        for (a, l) in b.free {
            self.free(a, l);
        }
    }

    // Takes a whole system extent as one block.
    pub fn claim(&mut self, lo: u32) -> bool {
        let Some(i) = self.banks.iter().zip(&self.span).position(|(b, sp)| b.sys && sp.0 == lo) else { return false };
        self.banks[i].free.clear();
        true
    }

    // Index of the bank (system extents first) whose span holds addr.
    fn bank_at(&self, addr: u32, sys: bool) -> Option<usize> {
        let hit = |want: bool| self.banks.iter().zip(&self.span).position(|(b, &(s, l, _))| b.sys == want && addr >= s && addr < s + l);
        if sys { hit(true).or_else(|| hit(false)) } else { hit(false) }
    }

    // A bank that plain requests try before all others.
    pub fn add_bank_first(&mut self, b: Bank) {
        self.span.insert(0, (b.lo(), b.hi() - b.lo(), b.color));
        self.banks.insert(0, b);
    }

    pub fn add_bank(&mut self, b: Bank) {
        self.span.push((b.lo(), b.hi() - b.lo(), b.color));
        self.banks.push(b);
    }

    // The system's own block: system extents first, then any bank. Colour 0 asks for any bank in list order.
    pub fn alloc(&mut self, color: u8, size: u32) -> Option<(u32, u32)> {
        self.alloc_in(color, size, true).or_else(|| self.alloc_in(color, size, false))
    }

    // The system's own block: a system extent of the colour, then any system extent, then the colour anywhere.
    pub fn alloc_sys(&mut self, color: u8, size: u32) -> Option<(u32, u32)> {
        self.alloc_in(color, size, true).or_else(|| self.alloc_in(0, size, true)).or_else(|| self.alloc_in(color, size, false))
    }

    // A title's block (F$SRqMem, F$SRqCMem, F$Load): never from a system extent.
    pub fn alloc_user(&mut self, color: u8, size: u32) -> Option<(u32, u32)> {
        let got = self.alloc_in(color, size, false);
        if memlog() {
            eprintln!("MEM req {size:X} colour {color:X} -> {:06X}", got.map_or(0, |g| g.0));
        }
        got
    }

    fn alloc_in(&mut self, color: u8, size: u32, sys: bool) -> Option<(u32, u32)> {
        let r = round(size.max(1));
        for i in self.order(sys) {
            let b = &mut self.banks[i];
            if color == 0 || color == b.color {
                if let Some(a) = b.alloc(r) {
                    return Some((a, r));
                }
            }
        }
        None
    }

    // Banks in the order a plain request tries them: of the two display planes, equal in priority, the one with more free memory leads.
    fn order(&self, sys: bool) -> Vec<usize> {
        let mut v: Vec<usize> = (0..self.banks.len()).filter(|&i| self.banks[i].sys == sys).collect();
        let plane = |c: u8| c == 0x80 || c == 0x81;
        if let (false, Some(a), Some(b)) = (sys, v.iter().position(|&i| plane(self.banks[i].color)), v.iter().rposition(|&i| plane(self.banks[i].color))) {
            if self.banks[v[a]].free_bytes() < self.banks[v[b]].free_bytes() {
                v.swap(a, b);
            }
        }
        v
    }

    // The largest free block of the colour, whole (OS-9 Technical Manual F$SRqMem: a size of -1 asks for the largest block).
    pub fn largest(&self, color: u8) -> u32 {
        self.banks.iter().filter(|b| !b.sys && (color == 0 || color == b.color)).flat_map(|b| b.free.iter().map(|f| f.1)).max().unwrap_or(0)
    }

    pub fn alloc_largest(&mut self, color: u8) -> Option<(u32, u32)> {
        let mut best: Option<(usize, usize, u32)> = None;
        for (bi, b) in self.banks.iter().enumerate().filter(|(_, b)| !b.sys) {
            if color == 0 || color == b.color {
                for (fi, f) in b.free.iter().enumerate() {
                    // Of two equal blocks the one at the higher address goes first.
                    if best.is_none_or(|x| f.1 >= x.2) {
                        best = Some((bi, fi, f.1));
                    }
                }
            }
        }
        let (bi, fi, _) = best?;
        let (a, l) = self.banks[bi].free.remove(fi);
        Some((a, l))
    }

    // The system's own block from the bottom: system extents first.
    pub fn alloc_low(&mut self, color: u8, size: u32) -> Option<(u32, u32)> {
        self.alloc_low_in(color, size, true).or_else(|| self.alloc_low_in(color, size, false))
    }

    // A title's data area from the bottom of a bank (process static storage, trap handler storage).
    pub fn alloc_low_user(&mut self, color: u8, size: u32) -> Option<(u32, u32)> {
        self.alloc_low_in(color, size, false)
    }

    fn alloc_low_in(&mut self, color: u8, size: u32, sys: bool) -> Option<(u32, u32)> {
        let r = round(size.max(1));
        for i in self.order(sys) {
            let b = &mut self.banks[i];
            if color == 0 || color == b.color {
                if let Some(a) = b.alloc_low(r) {
                    return Some((a, r));
                }
            }
        }
        None
    }

    pub fn free(&mut self, addr: u32, size: u32) {
        if memlog() {
            eprintln!("MEM free {addr:06X}+{size:X}");
        }
        if let Some(i) = self.bank_at(addr, true) {
            self.banks[i].release(addr, size);
        }
    }

    pub fn color_at(&self, addr: u32) -> u8 {
        self.bank_at(addr, true).map_or(0, |i| self.banks[i].color)
    }

    // True when the range lies inside one bank and overlaps no free block (a legal return for F$SRtMem).
    pub fn allocated(&self, addr: u32, size: u32) -> bool {
        let size = round(size.max(1));
        let Some(i) = self.bank_at(addr, true) else { return false };
        let ((s, l, _), b) = (self.span[i], &self.banks[i]);
        addr as u64 + size as u64 <= (s + l) as u64 && b.free.iter().all(|&(fs, fl)| addr + size <= fs || fs + fl <= addr)
    }

    pub fn total_free(&self) -> u32 {
        self.banks.iter().filter(|b| !b.sys).map(|b| b.free_bytes()).sum()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mem() -> Memory {
        Memory::new(vec![Bank::new(0x80, 0x500, 0x80000), Bank::new(0x81, 0x200500, 0x280000)])
    }

    #[test]
    fn a_largest_request_takes_the_biggest_free_block_of_the_colour_whole() {
        let mut m = mem();
        let (a, _) = m.alloc(0x81, 0x40000).unwrap();
        m.alloc(0x81, 0x40).unwrap();
        m.free(a, 0x40000);
        assert_eq!(m.alloc_largest(0x81), Some((0x240000, 0x40000)));
        assert_eq!(m.alloc_largest(0x81), Some((0x200500, 0x3FAC0)));
        assert_eq!(m.alloc_largest(0x81), None);
    }

    #[test]
    fn rounds_to_sixteen_and_goes_top_down() {
        let mut m = mem();
        assert_eq!(m.alloc(0x80, 0x3E), Some((0x7FFC0, 0x40)));
        assert_eq!(m.alloc(0x80, 0x22), Some((0x7FF90, 0x30)));
        assert_eq!(m.alloc(0x81, 0x1049), Some((0x27EFB0, 0x1050)));
    }

    #[test]
    fn plain_request_uses_first_bank_and_freed_block_is_reused() {
        let mut m = mem();
        let (a, _) = m.alloc(0, 0x100).unwrap();
        assert_eq!(a, 0x7FF00);
        m.free(a, 0x100);
        assert_eq!(m.alloc(0, 0x80).unwrap().0, 0x7FF80);
        assert_eq!(m.banks[0].free_bytes(), 0x80000 - 0x500 - 0x80);
    }

    #[test]
    fn coalesces_and_exhausts() {
        let mut m = mem();
        let (a, _) = m.alloc(0x80, 0x1000).unwrap();
        let (b, _) = m.alloc(0x80, 0x1000).unwrap();
        m.free(a, 0x1000);
        m.free(b, 0x1000);
        assert_eq!(m.banks[0].free_bytes(), 0x80000 - 0x500);
        assert!(m.alloc(0x80, 0x80000).is_none());
        assert!(m.alloc(0x77, 16).is_none());
    }

    #[test]
    fn a_data_area_goes_to_the_plane_with_more_free_memory() {
        let mut m = mem();
        assert_eq!(m.alloc_low_user(0, 0x100).unwrap().0, 0x500);
        m.alloc(0x80, 0x20000).unwrap();
        assert_eq!(m.alloc_low_user(0, 0x100).unwrap().0, 0x200500);
    }

    #[test]
    fn low_allocation_starts_at_bank_floor() {
        let mut m = mem();
        assert_eq!(m.alloc_low(0x80, 0x3220), Some((0x500, 0x3220)));
    }
}
