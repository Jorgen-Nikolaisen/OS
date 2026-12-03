//! Tests for physical memory, the kernel heap and page tables.

use super::TestCase;
use crate::check;
use crate::mm::pagetable::*;
use crate::mm::{heap, pmm};
use alloc::boxed::Box;
use alloc::vec::Vec;

fn test_alloc_is_page_aligned() -> Result<(), &'static str> {
    let addr = pmm::alloc().ok_or("out of memory")?;
    let ok = addr % pmm::PAGE_SIZE == 0;
    pmm::free(addr);
    check!(ok, "frame not page-aligned");
    Ok(())
}

fn test_free_then_alloc_reuses_frame() -> Result<(), &'static str> {
    let a = pmm::alloc().ok_or("out of memory")?;
    pmm::free(a);
    let b = pmm::alloc().ok_or("out of memory")?;
    pmm::free(b);
    check!(a == b, "expected freed frame to be reused (free list is LIFO)");
    Ok(())
}

fn test_alloc_zeroed() -> Result<(), &'static str> {
    let a = pmm::alloc_zeroed().ok_or("out of memory")?;
    let page = unsafe { core::slice::from_raw_parts(a as *const u8, pmm::PAGE_SIZE) };
    let ok = page.iter().all(|&b| b == 0);
    pmm::free(a);
    check!(ok, "alloc_zeroed returned a dirty frame");
    Ok(())
}

fn test_refcount() -> Result<(), &'static str> {
    let before = pmm::free_frames();
    let a = pmm::alloc().ok_or("out of memory")?;
    check!(pmm::refcount(a) == 1, "new frame should have refcount 1");
    pmm::incref(a);
    check!(pmm::refcount(a) == 2, "incref should give refcount 2");
    pmm::free(a);
    check!(pmm::refcount(a) == 1, "free of a shared frame should only drop a reference");
    check!(pmm::free_frames() == before - 1, "shared frame must not be on the free list");
    pmm::free(a);
    check!(pmm::free_frames() == before, "frame not returned after the last free");
    Ok(())
}

fn test_many_frames() -> Result<(), &'static str> {
    let before = pmm::free_frames();
    let mut v = Vec::new();
    for _ in 0..1000 {
        v.push(pmm::alloc().ok_or("out of memory")?);
    }
    let mut sorted = v.clone();
    sorted.sort();
    sorted.dedup();
    let unique = sorted.len() == v.len();
    for f in v {
        pmm::free(f);
    }
    check!(unique, "the same frame was handed out twice");
    check!(pmm::free_frames() == before, "frames leaked");
    Ok(())
}

fn test_heap_box_and_vec() -> Result<(), &'static str> {
    let (before, _) = heap::stats();
    {
        let b = Box::new([7u64; 100]);
        check!(b.iter().all(|&x| x == 7), "Box contents wrong");
        let mut v: Vec<usize> = Vec::new();
        for i in 0..10_000 {
            v.push(i);
        }
        check!(v.iter().enumerate().all(|(i, &x)| i == x), "Vec contents wrong");
    }
    let (after, _) = heap::stats();
    check!(after == before, "heap memory leaked after dropping Box and Vec");
    Ok(())
}

fn test_heap_alignment() -> Result<(), &'static str> {
    #[repr(align(4096))]
    struct Page([u8; 4096]);
    let p = Box::new(Page([0; 4096]));
    core::hint::black_box(&p.0);
    check!((&*p as *const Page as usize) % 4096 == 0, "4 KiB aligned allocation is misaligned");
    let small: Vec<Box<u8>> = (0..64).map(Box::new).collect();
    check!(small.iter().enumerate().all(|(i, b)| **b == i as u8), "small boxes corrupted");
    Ok(())
}

fn test_heap_merge() -> Result<(), &'static str> {
    // Allocate and free in a pattern that requires buddies to merge again,
    // then make sure a big block is still available.
    let mut v: Vec<Vec<u8>> = (0..256).map(|i| alloc::vec![i as u8; 3000]).collect();
    for i in (0..256).step_by(2) {
        v[i] = Vec::new();
    }
    drop(v);
    let big: Vec<u8> = alloc::vec![1; 4 << 20];
    check!(big.len() == 4 << 20, "could not allocate 4 MiB after fragmenting the heap");
    Ok(())
}

fn test_pagetable_map_translate() -> Result<(), &'static str> {
    let mut pt = PageTable::new().map_err(|_| "no memory")?;
    let frame = pmm::alloc_zeroed().ok_or("no memory")?;
    let va = 0x1_2345_6000;
    pt.map_page(va, frame, PTE_R | PTE_W | PTE_U).map_err(|_| "map_page failed")?;
    let t = pt.translate(va + 0x123);
    check!(t.map(|(pa, _)| pa) == Some(frame + 0x123), "translate returned the wrong address");
    check!(pt.map_page(va, frame, PTE_R).is_err(), "double mapping should fail");
    check!(pt.translate(va + 0x1000).is_none(), "unmapped page should not translate");
    let old = pt.unmap_page(va).ok_or("unmap failed")?;
    check!(old.pa() == frame, "unmap returned the wrong PTE");
    check!(pt.translate(va).is_none(), "page still mapped after unmap");
    pmm::free(frame);
    pt.free_tables(0, 512);
    pt.free_root();
    Ok(())
}

fn test_kernel_gigapages() -> Result<(), &'static str> {
    let k = crate::mm::kvm::kernel_pagetable();
    let (pa, flags) = k.translate(0x8000_1234).ok_or("RAM not mapped")?;
    check!(pa == 0x8000_1234, "RAM is not identity mapped");
    check!(flags & PTE_U == 0, "kernel memory must not be user accessible");
    let (pa, _) = k.translate(0x1000_0000).ok_or("UART not mapped")?;
    check!(pa == 0x1000_0000, "MMIO is not identity mapped");
    Ok(())
}

fn test_kernel_stack_guard() -> Result<(), &'static str> {
    let k = crate::mm::kvm::kernel_pagetable();
    let bottom = crate::mm::layout::kstack_bottom(3);
    check!(k.translate(bottom).is_some(), "kernel stack bottom not mapped");
    check!(k.translate(bottom - 1).is_none(), "guard page below a kernel stack is mapped");
    Ok(())
}

pub static TESTS: &[TestCase] = &[
    TestCase { name: "pmm::alloc_is_page_aligned", func: test_alloc_is_page_aligned },
    TestCase { name: "pmm::free_then_alloc_reuses_frame", func: test_free_then_alloc_reuses_frame },
    TestCase { name: "pmm::alloc_zeroed", func: test_alloc_zeroed },
    TestCase { name: "pmm::refcount", func: test_refcount },
    TestCase { name: "pmm::many_frames", func: test_many_frames },
    TestCase { name: "heap::box_and_vec", func: test_heap_box_and_vec },
    TestCase { name: "heap::alignment", func: test_heap_alignment },
    TestCase { name: "heap::merge", func: test_heap_merge },
    TestCase { name: "vm::map_translate_unmap", func: test_pagetable_map_translate },
    TestCase { name: "vm::kernel_gigapages", func: test_kernel_gigapages },
    TestCase { name: "vm::kernel_stack_guard", func: test_kernel_stack_guard },
];
