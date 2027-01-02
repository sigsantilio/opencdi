// Savestate of the kernel: a versioned, deterministic byte image of everything the system software keeps on the host side.
use crate::cart::Cart;
use crate::gio::{GDev, GPath, Irq};
use crate::ext::Ext;
use crate::host::Regs;
use crate::io::{Dev, Io, PathEnt};
use crate::kernel::{Alarm, Event, Kernel, Proc, State};
use crate::mem::{Bank, Memory};
use crate::module::{Directory, Entry, Header};
use crate::play::{Cdda, Play, Sector};
use crate::sysstate::{Nest, SvcTables, Then, TrapBind};
use crate::ucm::{Fct, Gc, Lct, MapOut, SoundMap, Ucm};
use crate::volume::{DirEntry, Volume};
use std::collections::{HashMap, VecDeque};

pub const VERSION: u32 = 35;
const MAGIC: &[u8; 4] = b"SYSK";

pub struct Reader<'a> {
    buf: &'a [u8],
    pos: usize,
}

impl<'a> Reader<'a> {
    fn take(&mut self, n: usize) -> Result<&'a [u8], String> {
        let end = self.pos.checked_add(n).filter(|&e| e <= self.buf.len()).ok_or("kernel state truncated")?;
        let s = &self.buf[self.pos..end];
        self.pos = end;
        Ok(s)
    }
    fn len(&mut self) -> Result<usize, String> {
        let n = u32::get(self)? as usize;
        // Every element takes at least one byte, so a longer count is corrupt.
        if n > self.buf.len() - self.pos {
            return Err("kernel state: bad length".into());
        }
        Ok(n)
    }
}

pub trait St: Sized {
    fn put(&self, w: &mut Vec<u8>);
    fn get(r: &mut Reader) -> Result<Self, String>;
}

macro_rules! st_int {
    ($($t:ty),*) => {$(
        impl St for $t {
            fn put(&self, w: &mut Vec<u8>) { w.extend_from_slice(&self.to_le_bytes()) }
            fn get(r: &mut Reader) -> Result<Self, String> {
                Ok(<$t>::from_le_bytes(r.take(std::mem::size_of::<$t>())?.try_into().unwrap()))
            }
        }
    )*};
}
st_int!(u8, u16, u32, u64, i16, i32, i64);

impl St for usize {
    fn put(&self, w: &mut Vec<u8>) { (*self as u64).put(w) }
    fn get(r: &mut Reader) -> Result<Self, String> { usize::try_from(u64::get(r)?).map_err(|_| "kernel state: bad index".into()) }
}

impl St for bool {
    fn put(&self, w: &mut Vec<u8>) { w.push(*self as u8) }
    fn get(r: &mut Reader) -> Result<Self, String> {
        match u8::get(r)? {
            0 => Ok(false),
            1 => Ok(true),
            _ => Err("kernel state: bad bool".into()),
        }
    }
}

impl St for String {
    fn put(&self, w: &mut Vec<u8>) {
        (self.len() as u32).put(w);
        w.extend_from_slice(self.as_bytes());
    }
    fn get(r: &mut Reader) -> Result<Self, String> {
        let n = r.len()?;
        String::from_utf8(r.take(n)?.to_vec()).map_err(|_| "kernel state: bad text".into())
    }
}

impl<T: St> St for Option<T> {
    fn put(&self, w: &mut Vec<u8>) {
        match self {
            None => w.push(0),
            Some(v) => {
                w.push(1);
                v.put(w)
            }
        }
    }
    fn get(r: &mut Reader) -> Result<Self, String> {
        Ok(if bool::get(r)? { Some(T::get(r)?) } else { None })
    }
}

impl<T: St> St for Vec<T> {
    fn put(&self, w: &mut Vec<u8>) {
        (self.len() as u32).put(w);
        self.iter().for_each(|v| v.put(w));
    }
    fn get(r: &mut Reader) -> Result<Self, String> {
        let n = r.len()?;
        (0..n).map(|_| T::get(r)).collect()
    }
}

impl<T: St> St for VecDeque<T> {
    fn put(&self, w: &mut Vec<u8>) {
        (self.len() as u32).put(w);
        self.iter().for_each(|v| v.put(w));
    }
    fn get(r: &mut Reader) -> Result<Self, String> {
        Ok(Vec::<T>::get(r)?.into())
    }
}

// Sorted by key so the same map always gives the same bytes.
impl St for HashMap<u32, u32> {
    fn put(&self, w: &mut Vec<u8>) {
        let mut v: Vec<(u32, u32)> = self.iter().map(|(k, v)| (*k, *v)).collect();
        v.sort_unstable();
        v.put(w);
    }
    fn get(r: &mut Reader) -> Result<Self, String> {
        Ok(Vec::<(u32, u32)>::get(r)?.into_iter().collect())
    }
}

impl<T: St, const N: usize> St for [T; N] {
    fn put(&self, w: &mut Vec<u8>) { self.iter().for_each(|v| v.put(w)) }
    fn get(r: &mut Reader) -> Result<Self, String> {
        let v = (0..N).map(|_| T::get(r)).collect::<Result<Vec<T>, String>>()?;
        v.try_into().map_err(|_| "kernel state: array".into())
    }
}

macro_rules! st_tuple {
    ($($n:tt $t:ident),*) => {
        impl<$($t: St),*> St for ($($t,)*) {
            fn put(&self, w: &mut Vec<u8>) { $(self.$n.put(w);)* }
            fn get(r: &mut Reader) -> Result<Self, String> { Ok(($($t::get(r)?,)*)) }
        }
    };
}
st_tuple!(0 A, 1 B);
st_tuple!(0 A, 1 B, 2 C);

// A struct literal names every field, so a field added later fails to build until it is listed here.
macro_rules! st_struct {
    ($ty:ident { $($f:ident),* $(,)? }) => {
        impl St for $ty {
            fn put(&self, w: &mut Vec<u8>) {
                let $ty { $($f),* } = self;
                $($f.put(w);)*
            }
            fn get(r: &mut Reader) -> Result<Self, String> {
                Ok($ty { $($f: St::get(r)?),* })
            }
        }
    };
}

st_struct!(Regs { d, a, pc, ccr, sup });
st_struct!(Proc { pid, parent, state, regs, name, block, module, paths, icpt, mask, pending, frames, prio, nest, late, sig_room, traps, sysnum, lib, dirs, drive });
st_struct!(Event { id, name, value, links, wait_inc, sig_inc });
st_struct!(Alarm { id, pid, sig, due, period, routine });
st_struct!(Bank { color, free, sys });
st_struct!(Memory { banks, span });
st_struct!(Header { size, name, type_lang, attr_rev, exec, mem, stack, idata, irefs });
st_struct!(Entry { addr, hdr, links, block });
st_struct!(Directory { entries });
st_struct!(PathEnt { dev, refs, mem });
st_struct!(Io { paths, vol, last_dir, dir_sector, dev_table, dev_names, remount, ptr_mem, key_mem });
st_struct!(DirEntry { name, lbn, size, dir });
st_struct!(Volume { root_lbn, root_size, application, path_table });
st_struct!(Fct { id, plane, addr, len, lct, vsr, bytes, run });
st_struct!(Lct { id, plane, addr, rows, high });
st_struct!(SoundMap { desc });
st_struct!(MapOut { idx, group, due, left, asy, pid, signalled, queued });
st_struct!(Gc { hit, pos, position, color, on, pattern });
st_struct!(Ucm { gc, fcts, lcts, own_fct, ssig, ssig_at, sig_due, pt_sig, pt_last, pt_490, pt_call, pt_org, maps, map_out, map_pending, drawmaps, volume_set, intl });
st_struct!(Play { pid, pcb, path, lbn, start, at, sound, sound_end, next_due, filled, counted, kind });
st_struct!(Cdda { block, lba, left, next_due });
st_struct!(TrapBind { entry, a6, block, answered });
st_struct!(Nest { saved, then, prev, stack });
st_struct!(SvcTables { sys, usr, hook_stack, a3, owner });
st_struct!(Ext { owner, path, table, block, stat });
st_struct!(Cart { config, pid, deadline, gdevs, gpaths, irqs, irq_stack, area });
st_struct!(GDev { desc, fm, drv, stat, entry });
st_struct!(GPath { dev, block, image, io });
st_struct!(Irq { vector, prio, entry, stat, port });

impl St for Sector {
    fn put(&self, w: &mut Vec<u8>) {
        (*self as u8).put(w);
    }
    fn get(r: &mut Reader) -> Result<Self, String> {
        match u8::get(r)? {
            0 => Ok(Sector::Skipped),
            1 => Ok(Sector::Heard),
            2 => Ok(Sector::Copied),
            _ => Err("kernel state: bad sector kind".into()),
        }
    }
}

impl St for State {
    fn put(&self, w: &mut Vec<u8>) {
        match self {
            State::Ready => w.push(0),
            State::Sleep(t) => (1u8, *t).put(w),
            State::SleepForever => w.push(2),
            State::Delay(t) => (3u8, *t).put(w),
            State::Child => w.push(4),
            State::Event { id, min, max } => (5u8, (*id, *min, *max)).put(w),
            State::Video(t) => (6u8, *t).put(w),
            State::Until(t) => (7u8, *t).put(w),
            State::Dead(c) => (8u8, *c).put(w),
            State::Disc(t) => (9u8, *t).put(w),
        }
    }
    fn get(r: &mut Reader) -> Result<Self, String> {
        Ok(match u8::get(r)? {
            0 => State::Ready,
            1 => State::Sleep(St::get(r)?),
            2 => State::SleepForever,
            3 => State::Delay(St::get(r)?),
            4 => State::Child,
            5 => {
                let (id, min, max) = St::get(r)?;
                State::Event { id, min, max }
            }
            6 => State::Video(St::get(r)?),
            7 => State::Until(St::get(r)?),
            8 => State::Dead(St::get(r)?),
            9 => State::Disc(St::get(r)?),
            _ => return Err("kernel state: bad process state".into()),
        })
    }
}

impl St for Dev {
    fn put(&self, w: &mut Vec<u8>) {
        match self {
            Dev::Term => w.push(0),
            Dev::Ptr => w.push(1),
            Dev::Nvr { pos } => (2u8, *pos).put(w),
            Dev::NvrFile { addr, pos } => (3u8, *addr, *pos).put(w),
            Dev::Cd { e, pos } => {
                w.push(4);
                e.put(w);
                pos.put(w)
            }
            Dev::CdRaw { pos } => (5u8, *pos).put(w),
            Dev::Ap => w.push(6),
            Dev::Vid => w.push(7),
            Dev::Kb => w.push(8),
            Dev::Guest(g) => (9u8, *g).put(w),
            Dev::Serial { opts } => {
                w.push(12);
                opts.put(w)
            }
            Dev::Pipe { name, data, room, sig } => {
                w.push(11);
                name.put(w);
                data.put(w);
                (*room, *sig).put(w)
            }
        }
    }
    fn get(r: &mut Reader) -> Result<Self, String> {
        Ok(match u8::get(r)? {
            0 => Dev::Term,
            1 => Dev::Ptr,
            2 => Dev::Nvr { pos: St::get(r)? },
            3 => Dev::NvrFile { addr: St::get(r)?, pos: St::get(r)? },
            4 => Dev::Cd { e: St::get(r)?, pos: St::get(r)? },
            5 => Dev::CdRaw { pos: St::get(r)? },
            6 => Dev::Ap,
            7 => Dev::Vid,
            8 => Dev::Kb,
            9 => Dev::Guest(St::get(r)?),
            12 => Dev::Serial { opts: St::get(r)? },
            11 => Dev::Pipe { name: St::get(r)?, data: St::get(r)?, room: St::get(r)?, sig: St::get(r)? },
            _ => return Err("kernel state: bad device".into()),
        })
    }
}

impl St for Then {
    fn put(&self, w: &mut Vec<u8>) {
        w.push(match self {
            Then::Init => 0,
            Then::Trap => 1,
            Then::Svc => 2,
            Then::Hook => 3,
            Then::Ext => 4,
            Then::ExtInit => 5,
            Then::Gio(..) => 6,
        });
        if let Then::Gio(op, gp) = self {
            (*op, *gp).put(w);
        }
    }
    fn get(r: &mut Reader) -> Result<Self, String> {
        Ok(match u8::get(r)? {
            0 => Then::Init,
            1 => Then::Trap,
            2 => Then::Svc,
            3 => Then::Hook,
            4 => Then::Ext,
            5 => Then::ExtInit,
            6 => Then::Gio(St::get(r)?, St::get(r)?),
            _ => return Err("kernel state: bad nest kind".into()),
        })
    }
}

impl Kernel {
    // Host configuration (the debug log switch) is not part of the state and stays as it is on load.
    pub fn save_state(&self) -> Vec<u8> {
        let Kernel {
            mem, dir, procs, cur, events, events_made, idle_pc, fault_logged, video_pending, video_due, late_wait, video_at, video_hold, video_held, held_by, alarm_until, disc_alarm, started, dirblock, globals, boot_tick, clock, io, ucm, plays, cdda, cost,
            start_after_cycles, debug: _, close_shared: _, dir_wait: _, drive_from: _, extra_lines, pooled: _, srq_blocks, sysvars, returned, forking, pools, stubs, svc, alarms, slice_end, ran, busy, ext, descs, alarm_runs, last_tick, stolen, alarm_held, cart,
        } = self;
        let mut w = Vec::new();
        w.extend_from_slice(MAGIC);
        VERSION.put(&mut w);
        mem.put(&mut w);
        dir.put(&mut w);
        procs.put(&mut w);
        cur.put(&mut w);
        events.put(&mut w);
        events_made.put(&mut w);
        idle_pc.put(&mut w);
        fault_logged.put(&mut w);
        video_pending.put(&mut w);
        video_due.put(&mut w);
        late_wait.put(&mut w);
        video_at.put(&mut w);
        video_hold.put(&mut w);
        video_held.put(&mut w);
        held_by.put(&mut w);
        alarm_until.put(&mut w);
        disc_alarm.put(&mut w);
        started.put(&mut w);
        dirblock.put(&mut w);
        globals.put(&mut w);
        boot_tick.put(&mut w);
        clock.put(&mut w);
        io.put(&mut w);
        ucm.put(&mut w);
        plays.put(&mut w);
        cdda.put(&mut w);
        cost.put(&mut w);
        start_after_cycles.put(&mut w);
        extra_lines.put(&mut w);
        srq_blocks.put(&mut w);
        sysvars.put(&mut w);
        returned.put(&mut w);
        forking.put(&mut w);
        pools.put(&mut w);
        stubs.put(&mut w);
        svc.put(&mut w);
        alarms.put(&mut w);
        slice_end.put(&mut w);
        ran.put(&mut w);
        busy.put(&mut w);
        ext.put(&mut w);
        descs.put(&mut w);
        alarm_runs.put(&mut w);
        last_tick.put(&mut w);
        stolen.put(&mut w);
        alarm_held.put(&mut w);
        cart.put(&mut w);
        w
    }

    // Replaces the whole kernel state; on any error the kernel is left as it was.
    pub fn load_state(&mut self, data: &[u8]) -> Result<(), String> {
        let r = &mut Reader { buf: data, pos: 0 };
        if r.take(4).ok() != Some(&MAGIC[..]) {
            return Err("not a kernel state".into());
        }
        let v = u32::get(r)?;
        if v != VERSION {
            return Err(format!("kernel state version {} not supported (this build reads {})", v, VERSION));
        }
        let k = Kernel { close_shared: false, pooled: false, dir_wait: false, drive_from: 0,
            mem: St::get(r)?,
            dir: St::get(r)?,
            procs: St::get(r)?,
            cur: St::get(r)?,
            events: St::get(r)?,
            events_made: St::get(r)?,
            idle_pc: St::get(r)?,
            fault_logged: St::get(r)?,
            video_pending: St::get(r)?,
            video_due: St::get(r)?,
            late_wait: St::get(r)?,
            video_at: St::get(r)?,
            video_hold: St::get(r)?,
            video_held: St::get(r)?,
            held_by: St::get(r)?,
            alarm_until: St::get(r)?,
            disc_alarm: St::get(r)?,
            started: St::get(r)?,
            dirblock: St::get(r)?,
            globals: St::get(r)?,
            boot_tick: St::get(r)?,
            clock: St::get(r)?,
            io: St::get(r)?,
            ucm: St::get(r)?,
            plays: St::get(r)?,
            cdda: St::get(r)?,
            cost: St::get(r)?,
            start_after_cycles: St::get(r)?,
            debug: self.debug,
            extra_lines: St::get(r)?,
            srq_blocks: St::get(r)?,
            sysvars: St::get(r)?,
            returned: St::get(r)?,
            forking: St::get(r)?,
            pools: St::get(r)?,
            stubs: St::get(r)?,
            svc: St::get(r)?,
            alarms: St::get(r)?,
            slice_end: St::get(r)?,
            ran: St::get(r)?,
            busy: St::get(r)?,
            ext: St::get(r)?,
            descs: St::get(r)?,
            alarm_runs: St::get(r)?,
            last_tick: St::get(r)?,
            stolen: St::get(r)?,
            alarm_held: St::get(r)?,
            cart: St::get(r)?,
        };
        if r.pos != data.len() {
            return Err(format!("kernel state: {} trailing bytes", data.len() - r.pos));
        }
        *self = k;
        Ok(())
    }
}
