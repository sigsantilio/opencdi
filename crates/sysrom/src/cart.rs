// Digital video cartridge: modules in its ROM window, its two RAM banks and the configuration program it runs at start-up.
use crate::host::*;
use crate::kernel::*;
use crate::mem::Bank;
use crate::module::{self, Entry};
use std::collections::VecDeque;

// The cartridge's modules sit from 0xE40000, where src/bus.rs maps its ROM (0xE40000..0xE7FFFF).
pub const ROM: u32 = 0xE4_0000;
pub const ROM_END: u32 = 0xE8_0000;
// Plain memory requests are served from 0xD00000 up to 0xDFFFFF, where src/bus.rs maps cartridge RAM.
pub const RAM: u32 = 0xD0_0000;
pub const RAM_END: u32 = 0xE0_0000;
// The colour of the general cartridge RAM is assumed; no request depends on it.
pub const RAM_COLOR: u8 = 0x01;
// The cartridge's own sysgo forks this program and waits for it before the shell starts.
pub const CONFIG: &str = "fmvconf";
// The program runs 16 fields; one that has not exited after this many cycles (100 PAL fields) is ended so the application still starts.
pub const CONFIG_CYCLES: u64 = 100 * 312 * 1600;

// Where the start-up stands: the configuration program to run, its process while it runs.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Cart {
    pub config: bool,
    pub pid: Option<usize>,
    pub deadline: u64,
    pub gdevs: Vec<crate::gio::GDev>,
    pub gpaths: Vec<Option<crate::gio::GPath>>,
    pub irqs: Vec<crate::gio::Irq>,
    pub irq_stack: Option<(u32, u32)>,
    // The memory-area list the configuration program edits: its block and the anchor.
    pub area: Option<(u32, u32)>,
    // The built-in drivers, when the cartridge has no ROM image.
    pub film: Option<crate::film::Film>,
}

impl Kernel {
    // Enters every module with a good header and CRC from the cartridge ROM into the directory (OS-9 Technical Manual: the kernel searches ROM for modules at start-up).
    pub fn scan_cartridge(&mut self, h: &mut dyn Host) -> usize {
        if h.read_u16(ROM) != module::SYNC {
            return 0;
        }
        let mut n = 0;
        let mut a = ROM;
        while a + 0x30 <= ROM_END {
            if h.read_u16(a) != module::SYNC {
                a += 2;
                continue;
            }
            let head: Vec<u8> = (0..0x30).map(|i| h.read_u8(a + i)).collect();
            let size = module::be32(&head, 4);
            if !module::parity_ok(&head) || size < 0x34 || a + size > ROM_END {
                a += 2;
                continue;
            }
            let full: Vec<u8> = (0..size).map(|i| h.read_u8(a + i)).collect();
            let Ok(hdr) = module::parse(&full, true) else {
                a += 2;
                continue;
            };
            // F$VModul: the higher revision of two modules with one name stays (OS-9 Technical Manual, F$VModul)
            match self.dir.find(&hdr.name) {
                Some(i) if self.dir.entries[i].hdr.attr_rev & 0xFF >= hdr.attr_rev & 0xFF => {}
                Some(i) => self.dir.entries[i] = Entry { addr: a, hdr, links: 0, block: None },
                None => {
                    self.dir.add(Entry { addr: a, hdr, links: 0, block: None });
                }
            }
            n += 1;
            a += (size + 1) & !1;
        }
        if n > 0 {
            // The extension RAM is the first area of the list, so plain requests are served there first.
            self.mem.add_bank_first(Bank::new(RAM_COLOR, RAM, RAM_END));
            self.cart = Some(Cart { config: self.dir.find(CONFIG).is_some(), ..Default::default() });
            self.build_area_list(h);
            self.sync_dir(h);
            if self.dir.find(CONFIG).is_none() {
                self.add_picture_area(h);
            }
        }
        n
    }

    // A cartridge whose RAM answers but whose ROM holds no module: its drivers come from film.rs and its two banks are entered here.
    pub fn fit_film(&mut self, h: &mut dyn Host) -> bool {
        let seen = [0x5AA5, 0xA55A].iter().all(|&v| {
            h.write_u16(RAM, v);
            h.read_u16(RAM) == v
        });
        if !seen || h.read_u16(ROM) == module::SYNC {
            return false;
        }
        h.write_u16(RAM, 0);
        self.mem.add_bank_first(Bank::new(RAM_COLOR, RAM, RAM_END));
        self.cart = Some(Cart { film: Some(crate::film::Film::new()), ..Default::default() });
        self.build_area_list(h);
        self.add_picture_area(h);
        true
    }

    // For a cartridge without a configuration program that would enter its picture RAM.
    fn add_picture_area(&mut self, h: &mut dyn Host) {
        // the picture RAM is the second area; OpenCDI src/dvc.rs opens it after 64 register writes
        crate::film::wake_chip(h);
        let (lo, hi) = crate::film::PICTURE_AREA;
        self.mem.add_bank(Bank::new(0x90, lo, hi));
    }

    // Runs the cartridge's configuration program before the application; true while it has not finished.
    pub fn cart_busy(&mut self, h: &mut dyn Host) -> bool {
        let Some(c) = self.cart.clone() else { return false };
        if let Some(pid) = c.pid {
            match self.procs.get(pid).and_then(|p| p.as_ref()).map(|p| p.state.clone()) {
                Some(State::Dead(_)) => {
                    self.procs[pid] = None;
                    self.cart.as_mut().unwrap().pid = None;
                    self.read_area_list(h);
                    return false;
                }
                Some(_) if h.cycles() < c.deadline => return true,
                Some(_) => {
                    self.log("cartridge configuration program did not exit; ended");
                    self.exit_proc(h, pid, 0);
                    self.procs[pid] = None;
                    self.cart.as_mut().unwrap().pid = None;
                    if self.cur == Some(pid) {
                        self.cur = None;
                        self.schedule(h);
                    }
                    return false;
                }
                None => {
                    self.cart.as_mut().unwrap().pid = None;
                    self.read_area_list(h);
                    return false;
                }
            }
        }
        if !c.config {
            return false;
        }
        self.cart.as_mut().unwrap().config = false;
        let Some(ent) = self.dir.find(CONFIG) else { return false };
        let pid = self.new_pid();
        let mut params = [0u8; 4];
        params[0] = 0x0D;
        let Ok((regs, block)) = self.make_regs(h, pid as u16, ent, &params, 0, 3, 128) else { return false };
        self.dir.entries[ent].links += 1;
        let term = self.io.open_path(crate::io::Dev::Term);
        self.io.dup(term);
        self.io.dup(term);
        let p = Proc {
            pid: pid as u16,
            parent: 1,
            state: State::Ready,
            regs,
            name: CONFIG.into(),
            block,
            module: Some(self.dir.entries[ent].addr),
            paths: vec![Some(term), Some(term), Some(term)],
            icpt: None,
            mask: 0,
            pending: VecDeque::new(),
            frames: Vec::new(),
            prio: 128,
            nest: Vec::new(),
            late: 0,
            sig_room: 1,
            traps: [None; 16],
            sysnum: false,
            lib: None,
        };
        if self.procs.len() <= pid {
            self.procs.resize_with(pid + 1, || None);
        }
        self.procs[pid] = Some(p);
        let c = self.cart.as_mut().unwrap();
        c.pid = Some(pid);
        c.deadline = h.cycles() + CONFIG_CYCLES;
        if self.cur.is_none() {
            self.schedule(h);
        }
        true
    }
}

// The anchor is at (long at address 0) + 0x3FC, next at +8, previous at +0xC; area nodes as below.
const LIST_OFFSET: u32 = 0x3FC;
const NODE: u32 = 0x30;
const FREE_BLOCK: u32 = 0x100;
// reserved from the first free byte of the first bank so that the anchor lands at the global base plus 0x3FC (the base is in the first vector long, boot.rs)
const LIST_BLOCK: u32 = 0x600;

impl Kernel {
    // Builds the circular list of memory areas at the global base plus 0x3FC, one node per bank; the colour 0x80 area gets a free block for the program's new node.
    pub fn build_area_list(&mut self, h: &mut dyn Host) {
        let anchor = crate::layout::GLOBALS + LIST_OFFSET;
        let Some((blk, size)) = self.mem.alloc_low(0x80, LIST_BLOCK) else { return };
        if !(blk <= anchor && anchor + 0x10 + 3 * NODE + FREE_BLOCK <= blk + size) {
            self.log(&format!("memory-area list does not fit at the global base: block {blk:06X} size {size:X}"));
            self.mem.free(blk, size);
            return;
        }
        for o in 0..size {
            h.write_u8(blk + o, 0);
        }
        let banks = self.mem.areas();
        let free = blk + size - FREE_BLOCK;
        let nodes: Vec<u32> = (0..banks.len() as u32).map(|i| anchor + 0x10 + i * NODE).collect();
        let ring: Vec<u32> = std::iter::once(anchor).chain(nodes.iter().copied()).collect();
        for (k, &(lo, hi, color)) in banks.iter().enumerate() {
            let n = nodes[k];
            h.write_u32(n, lo);
            h.write_u32(n + 4, hi);
            h.write_u32(n + 8, ring[(k + 2) % ring.len()]);
            h.write_u32(n + 0xC, ring[k]);
            h.write_u32(n + 0x1C, lo);
            h.write_u32(n + 0x20, hi - lo);
            h.write_u16(n + 0x24, 1);
            h.write_u16(n + 0x26, color as u16);
            if color == 0x80 {
                h.write_u32(n + 0x10, free);
                h.write_u32(n + 0x14, FREE_BLOCK);
                // The free list is circular with its head at the node's first-free field, which moves when the block is split.
                h.write_u32(free, n + 0x10);
                h.write_u32(free + 4, n + 0x10);
            }
        }
        // A free block: next and previous links, then its size.
        h.write_u32(free + 8, FREE_BLOCK);
        h.write_u32(anchor + 8, ring[1 % ring.len()]);
        h.write_u32(anchor + 0xC, *ring.last().unwrap());
        self.cart.as_mut().unwrap().area = Some((anchor, size));
    }

    // Areas the configuration program added to the list become banks (the picture RAM, colour 0x90).
    pub fn read_area_list(&mut self, h: &mut dyn Host) {
        let Some((anchor, _)) = self.cart.as_ref().and_then(|c| c.area) else { return };
        let known: Vec<u8> = self.mem.areas().iter().map(|a| a.2).collect();
        let mut n = h.read_u32(anchor + 8);
        for _ in 0..16 {
            if n == anchor || n == 0 {
                break;
            }
            let (lo, hi, color) = (h.read_u32(n), h.read_u32(n + 4), h.read_u16(n + 0x26) as u8);
            if !known.contains(&color) && lo < hi {
                self.log(&format!("memory area {lo:06X}-{hi:06X} colour {color:02X} added by the cartridge"));
                self.mem.add_bank(Bank::new(color, lo, hi));
            }
            n = h.read_u32(n + 8);
        }
    }
}
