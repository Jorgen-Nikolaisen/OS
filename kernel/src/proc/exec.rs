//! exec: replace the calling process's program with a new one.

use super::elf::{self, PF_R, PF_W, PF_X};
use crate::mm::addr::{page_round_up, PAGE_SIZE};
use crate::mm::layout::*;
use crate::mm::pagetable::{PTE_R, PTE_W, PTE_X};
use crate::mm::uvm::AddressSpace;
use crate::task;
use abi::Errno;
use alloc::string::String;
use alloc::vec::Vec;

/// Copy `data` to `va` in `mm` ignoring page permissions (we are building
/// this address space, so even read-only code pages may be written).
fn load_bytes(mm: &mut AddressSpace, va: usize, data: &[u8]) -> Result<(), Errno> {
    let mut done = 0;
    while done < data.len() {
        let a = va + done;
        let (pa, _) = mm.pt.translate(a).ok_or(Errno::EFAULT)?;
        let n = (PAGE_SIZE - a % PAGE_SIZE).min(data.len() - done);
        unsafe { core::ptr::copy_nonoverlapping(data[done..].as_ptr(), pa as *mut u8, n) };
        done += n;
    }
    Ok(())
}

/// Build an address space for the ELF image `data`, with `argv` on the
/// stack. Returns (address space, entry point, sp, argv pointer).
pub fn build(data: &[u8], argv: &[String]) -> Result<(AddressSpace, usize, usize, usize), Errno> {
    let image = elf::parse(data)?;
    let mut mm = AddressSpace::new()?;
    let mut top = USER_BASE;
    for seg in &image.segments {
        let mut flags = 0;
        if seg.flags & PF_R != 0 {
            flags |= PTE_R;
        }
        if seg.flags & PF_W != 0 {
            flags |= PTE_W | PTE_R;
        }
        if seg.flags & PF_X != 0 {
            flags |= PTE_X;
        }
        mm.map_zeroed(seg.vaddr, seg.memsz, flags)?;
        load_bytes(&mut mm, seg.vaddr, &data[seg.offset..seg.offset + seg.filesz])?;
        top = top.max(seg.vaddr + seg.memsz);
    }
    mm.heap_base = page_round_up(top);
    mm.brk = mm.heap_base;

    // The main thread's stack, with an unmapped guard page below it.
    let stack_low = USER_STACK_TOP - USER_STACK_PAGES * PAGE_SIZE;
    mm.map_zeroed(stack_low, USER_STACK_PAGES * PAGE_SIZE, PTE_R | PTE_W)?;
    mm.stack_low = stack_low;

    // Arguments: the strings first, then the argv[] array of pointers.
    //   sp -> [argv[0], argv[1], ..., NULL] [strings...]
    if argv.len() > abi::limits::MAXARG {
        return Err(Errno::E2BIG);
    }
    let mut sp = USER_STACK_TOP;
    let mut ptrs: Vec<usize> = Vec::new();
    for a in argv {
        sp -= a.len() + 1;
        if sp < stack_low + PAGE_SIZE {
            return Err(Errno::E2BIG);
        }
        mm.copy_out(sp, a.as_bytes())?;
        mm.copy_out(sp + a.len(), &[0])?;
        ptrs.push(sp);
    }
    ptrs.push(0);
    sp -= ptrs.len() * 8;
    sp &= !0xf; // the RISC-V ABI wants a 16-byte aligned stack
    let bytes = unsafe { core::slice::from_raw_parts(ptrs.as_ptr() as *const u8, ptrs.len() * 8) };
    mm.copy_out(sp, bytes)?;
    Ok((mm, image.entry, sp, sp))
}

/// exec(path, argv). On success the calling thread will return to user mode
/// at the new program's entry point; the return value (argc) lands in a0.
pub fn exec(path: &str, argv: &[String]) -> Result<usize, Errno> {
    let p = task::current_process();
    {
        let g = super::WAIT_LOCK.lock();
        if p.rel(&g).live_threads > 1 {
            return Err(Errno::EBUSY); // keep it simple: single-threaded only
        }
    }
    let cwd = *p.cwd.lock();
    let data = crate::fs::read_file(cwd, path)?;
    let (mut mm, entry, sp, argv_ptr) = build(&data, argv)?;
    // The resident set limit (Lab 2, tier 4) survives exec, like rlimits.
    let limit = p.mm.lock().rss_limit;
    if limit > 0 {
        crate::mm::swap::set_rss_limit(&mut mm, limit)?;
    }

    let me = task::current();
    let name = path.rsplit('/').next().unwrap_or(path);
    me.set_name(name);

    // Stop using the old page table on this hart, then drop it.
    crate::mm::kvm::switch_to_kernel();
    let old = p.replace_mm(mm);
    drop(old);

    let tf = me.trapframe();
    *tf = crate::trap::TrapFrame::zero();
    tf.sepc = entry;
    tf.regs[2] = sp;
    tf.regs[11] = argv_ptr; // a1 = argv
    Ok(argv.len()) // a0 = argc
}
