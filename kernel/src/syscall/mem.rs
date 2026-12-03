//! Memory system calls.

use super::{copy_out, put, SysResult};
use crate::task;
use abi::Errno;
use alloc::string::String;

/// sbrk(n): grow (or shrink) the heap by n bytes; returns the old break.
pub fn sys_sbrk(incr: isize) -> SysResult {
    let p = task::current_process();
    let mut mm = p.mm.lock();
    mm.sbrk(incr)
}

/// vmprint(buf, len): the caller's page table dump (Lab 2, tier 1), into
/// `buf` (at most `len` bytes), or on the console if `buf` is null.
/// Returns the full length of the dump.
pub fn sys_vmprint(buf: usize, len: usize) -> SysResult {
    let p = task::current_process();
    let mut text = String::new();
    {
        let mm = p.mm.lock();
        crate::mm::vmprint::vmprint(&mm.pt, &mut text);
    }
    if buf == 0 {
        crate::print!("{}", text);
    } else {
        let n = text.len().min(len);
        copy_out(buf, &text.as_bytes()[..n])?;
    }
    Ok(text.len())
}

/// va2pa(va): physical address for a user virtual address (Lab 2, tier 1).
pub fn sys_va2pa(va: usize) -> SysResult {
    let p = task::current_process();
    let mm = p.mm.lock();
    crate::mm::vmprint::va2pa(&mm.pt, va).ok_or(Errno::EFAULT)
}

pub fn sys_memstat(out: usize) -> SysResult {
    let (free, total) = crate::mm::pmm::stats();
    let (swap_used, swap_total) = crate::mm::swap::slot_stats();
    let p = task::current_process();
    let st = {
        let mm = p.mm.lock();
        abi::MemStat {
            total_frames: total as u64,
            free_frames: free as u64,
            proc_resident: mm.resident as u64,
            proc_faults: mm.faults,
            proc_swap_outs: mm.swap_outs,
            proc_swap_ins: mm.swap_ins,
            proc_rss_limit: mm.rss_limit as u64,
            swap_used: swap_used as u64,
            swap_total: swap_total as u64,
        }
    };
    put(out, &st)?;
    Ok(0)
}

/// set_rss_limit(pages): Lab 2, tier 4. Needs the boot option `vm.swap`.
pub fn sys_set_rss_limit(pages: usize) -> SysResult {
    if !crate::mm::uvm::features().swap {
        return Err(Errno::ENOSYS);
    }
    let p = task::current_process();
    let mut mm = p.mm.lock();
    crate::mm::swap::set_rss_limit(&mut mm, pages)?;
    Ok(0)
}
