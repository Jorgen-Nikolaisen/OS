//! vmtest: Lab 2 tests that run on the real kernel.
//!
//! ```text
//! make run CMD="vmtest vmprint va2pa"                      tier 1: page tables
//! make run KARGS=malloc=freelist CMD="vmtest malloc"       tier 1: allocator
//! make run KARGS=vm.lazy CMD="vmtest lazy"                 tier 2
//! make run KARGS=vm.cow CMD="vmtest cow"                   tier 3
//! make run KARGS=vm.swap CMD="vmtest swap"                 tier 4: swapping
//! make run KARGS="vm.swap vm.policy=clock" CMD="vmtest clock"   tier 4: policy
//! ```
//!
//! Test names start with the feature they test, so `vmtest cow` runs all
//! copy-on-write tests. Tests that need a boot option say so when it is
//! missing.
#![no_std]
#![no_main]

use core::hint::black_box;
use core::ptr::{read_volatile, write_volatile};
use user_lib::abi::{self, nr, Errno};
use user_lib::fs::pipe;
use user_lib::prelude::*;
use user_lib::process::*;
use user_lib::syscall::{ret, sbrk, syscall2};
use user_lib::test::{self, TestResult};

const PAGE: usize = 4096;
const USER_BASE: usize = 0x1_0000_0000;
const USER_TOP: usize = 0x40_0000_0000;
const STACK_TOP: usize = USER_TOP - PAGE;
const STACK_PAGES: usize = 16;
const RAM_BASE: usize = 0x8000_0000;

fn need(option: &str) -> TestResult {
    ensure!(
        kconfig(option).is_some(),
        "this test needs the boot option {}: make run KARGS=\"{}\" CMD=\"vmtest ...\"",
        option,
        option
    );
    Ok(())
}

fn page_down(a: usize) -> usize {
    a & !(PAGE - 1)
}

fn page_up(a: usize) -> usize {
    (a + PAGE - 1) & !(PAGE - 1)
}

/// Run `f` in a child process; its error (or crash) becomes ours.
fn in_child(f: impl FnOnce() -> TestResult) -> TestResult {
    let (r, w) = try_or!(pipe(), "pipe");
    let pid = try_or!(fork(), "fork");
    if pid == 0 {
        drop(r);
        match f() {
            Ok(()) => exit(0),
            Err(m) => {
                let _ = w.write_all(m.as_bytes());
                exit(1)
            }
        }
    }
    drop(w);
    let msg = r.read_to_string().unwrap_or_default();
    let st = match waitpid(Some(pid), false) {
        Ok(Some((_, st))) => st,
        other => return Err(format!("waitpid: {:?}", other)),
    };
    match st {
        0 => Ok(()),
        1 => Err(format!("in the child: {}", msg)),
        s => Err(format!("the child died with status {} ({})", s, describe_status(s).unwrap_or("?"))),
    }
}

/// Run `f` in a child, which must die of a segmentation fault.
fn expect_segfault(what: &str, f: fn()) -> TestResult {
    let pid = try_or!(fork(), "fork");
    if pid == 0 {
        f();
        exit(0);
    }
    let st = match waitpid(Some(pid), false) {
        Ok(Some((_, st))) => st,
        other => return Err(format!("waitpid: {:?}", other)),
    };
    ensure!(st == abi::exit::SEGFAULT, "{} should be a segmentation fault (status 139), but the child exited with {}", what, st);
    Ok(())
}

/// Volatile accesses: plain stores into memory that is never read again
/// (e.g. just before exit) may be removed by the compiler.
fn poke(p: &mut u8, v: u8) {
    unsafe { write_volatile(p, v) }
}

fn peek(p: &u8) -> u8 {
    unsafe { read_volatile(p) }
}

fn poke64(p: &mut u64, v: u64) {
    unsafe { write_volatile(p, v) }
}

fn peek64(p: &u64) -> u64 {
    unsafe { read_volatile(p) }
}

fn free_frames() -> u64 {
    memstat().free_frames
}

/// A pattern word for page `p`, word `k`.
fn pattern(p: usize, k: usize, salt: u64) -> u64 {
    ((p as u64) << 32) ^ (k as u64) ^ salt.wrapping_mul(0x9e37_79b9_7f4a_7c15)
}

// ---------------------------------------------------------------------------
// Parsing vmprint output

#[derive(Clone, Copy, Debug)]
struct Leaf {
    va: usize,
    pa: usize,
    flags: [u8; 6],
}

impl Leaf {
    fn has(&self, c: u8) -> bool {
        self.flags.contains(&c)
    }
    fn flag_str(&self) -> &str {
        core::str::from_utf8(&self.flags).unwrap_or("??????")
    }
}

struct Dump {
    leaves: Vec<Leaf>,
}

impl Dump {
    fn find(&self, va: usize) -> Option<&Leaf> {
        let page = page_down(va);
        self.leaves.iter().find(|l| l.va == page)
    }
}

fn hex(s: &str) -> Option<usize> {
    usize::from_str_radix(s.strip_prefix("0x")?, 16).ok()
}

fn parse_dump(text: &str) -> Result<Dump, String> {
    let mut lines = text.lines();
    let first = match lines.next() {
        Some(l) => l,
        None => return Err(String::from("vmprint printed nothing (is it implemented?)")),
    };
    ensure!(
        first.strip_prefix("page table ").and_then(hex).is_some(),
        "the first line should be 'page table 0x...', got '{}'",
        first
    );
    let mut idx: [Option<usize>; 2] = [None, None]; // current level-2 and level-1 index
    let mut last_va: [Option<usize>; 3] = [None, None, None];
    let mut leaves = Vec::new();
    for line in lines {
        let mut rest = line;
        let mut depth = 0;
        while let Some(r) = rest.strip_prefix(" ..") {
            rest = r;
            depth += 1;
        }
        let bad = || format!("cannot parse vmprint line '{}'", line);
        ensure!((1..=3).contains(&depth) && rest.starts_with('['), "{}", bad());
        let close = rest.find(']').ok_or_else(bad)?;
        let i: usize = rest[1..close].parse().map_err(|_| bad())?;
        let words: Vec<&str> = rest[close + 1..].split_whitespace().collect();
        ensure!(words.len() >= 5 && words[0] == "va" && words[2] == "->", "{}", bad());
        let va = hex(words[1]).ok_or_else(bad)?;
        let target = hex(words[4]).ok_or_else(bad)?;
        ensure!(i < 512, "index {} out of range in '{}'", i, line);
        if let Some(prev) = last_va[depth - 1] {
            ensure!(va > prev, "entries are not in increasing order at '{}'", line);
        }
        last_va[depth - 1] = Some(va);
        match depth {
            1 => {
                ensure!((4..256).contains(&i), "root index {} is not a user-space entry ('{}')", i, line);
                ensure!(va == i << 30, "root entry [{}] should cover va {:#x} ('{}')", i, i << 30, line);
                ensure!(words[3] == "table", "a root entry should point to a table: '{}'", line);
                idx = [Some(i), None];
                last_va[1] = None;
                last_va[2] = None;
            }
            2 => {
                let top = idx[0].ok_or_else(|| format!("level-1 entry outside a root entry: '{}'", line))?;
                let want = (top << 30) | (i << 21);
                ensure!(va == want, "entry [{}] should cover va {:#x} ('{}')", i, want, line);
                ensure!(words[3] == "table", "a level-1 entry should point to a table: '{}'", line);
                idx[1] = Some(i);
                last_va[2] = None;
            }
            _ => {
                let (Some(top), Some(mid)) = (idx[0], idx[1]) else {
                    return Err(format!("leaf outside a level-1 table: '{}'", line));
                };
                let want = (top << 30) | (mid << 21) | (i << 12);
                ensure!(va == want, "entry [{}] should cover va {:#x} ('{}')", i, want, line);
                ensure!(words[3] == "pa" && words.len() == 6, "a leaf should look like '... -> pa 0x... rwxuad': '{}'", line);
                ensure!(target % PAGE == 0, "unaligned frame in '{}'", line);
                let f = words[5].as_bytes();
                let ok = f.len() == 6 && f.iter().zip(b"rwxuad").all(|(&c, &want)| c == want || c == b'-');
                ensure!(ok, "flags should be 6 letters 'rwxuad' or '-': '{}'", line);
                let mut flags = [0u8; 6];
                flags.copy_from_slice(f);
                leaves.push(Leaf { va, pa: target, flags });
            }
        }
    }
    Ok(Dump { leaves })
}

fn dump() -> Result<Dump, String> {
    let text = try_or!(vmprint_string(), "vmprint");
    parse_dump(&text)
}

/// vmprint into `buf` without allocating; returns the length.
fn dump_into(buf: &mut [u8]) -> Result<usize, Errno> {
    ret(syscall2(nr::VMPRINT, buf.as_mut_ptr() as usize, buf.len()))
}

static mut DATA: [u64; 4] = [1, 2, 3, 4];

#[inline(never)]
fn code_marker() -> usize {
    black_box(42)
}

// ---------------------------------------------------------------------------
// Tier 1: vmprint

fn vmprint_format() -> TestResult {
    let d = dump()?;
    ensure!(!d.leaves.is_empty(), "no leaf entries in the dump");
    for l in &d.leaves {
        ensure!(l.has(b'u'), "user page {:#x} without the u flag: {}", l.va, l.flag_str());
        ensure!(l.va >= USER_BASE && l.va < USER_TOP, "leaf outside user space: {:#x}", l.va);
    }
    Ok(())
}

fn vmprint_flags() -> TestResult {
    let local = 7u64;
    let stack_va = black_box(&local as *const u64 as usize);
    let code_va = code_marker as *const () as usize;
    let data_va = core::ptr::addr_of!(DATA) as usize;
    // (with vm.cow, a page is read-only until its first write after fork)
    unsafe { write_volatile(core::ptr::addr_of_mut!(DATA[1]), 2) };
    let text = try_or!(vmprint_string(), "vmprint");
    let resident = memstat().proc_resident;
    let d = parse_dump(&text)?;

    let code = d.find(code_va).ok_or_else(|| format!("no leaf for the code page {:#x}", code_va))?;
    ensure!(&code.flags[..4] == b"r-xu", "code page {:#x} has flags {}, expected r-xu..", code.va, code.flag_str());
    let data = d.find(data_va).ok_or_else(|| format!("no leaf for the data page {:#x}", data_va))?;
    ensure!(&data.flags[..4] == b"rw-u", "data page {:#x} has flags {}, expected rw-u..", data.va, data.flag_str());
    let stack = d.find(stack_va).ok_or_else(|| format!("no leaf for the stack page {:#x}", stack_va))?;
    ensure!(&stack.flags[..4] == b"rw-u", "stack page {:#x} has flags {}, expected rw-u..", stack.va, stack.flag_str());

    ensure!(d.find(STACK_TOP).is_none(), "the page above the stack ({:#x}) should not be mapped", STACK_TOP);
    let guard = STACK_TOP - (STACK_PAGES + 1) * PAGE;
    ensure!(d.find(guard).is_none(), "the guard page below the stack ({:#x}) should not be mapped", guard);
    ensure!(
        d.leaves.len() as u64 == resident,
        "the dump has {} leaves, but the process has {} resident pages",
        d.leaves.len(),
        resident
    );
    Ok(())
}

fn vmprint_sees_sbrk() -> TestResult {
    let mut buf = vec![0u8; 64 * 1024];
    let base = page_up(try_or!(sbrk(0), "sbrk(0)"));
    // grow to a page boundary + 3 pages; no allocations until we shrink again
    let old = try_or!(sbrk((base + 3 * PAGE - sbrk(0).unwrap()) as isize), "sbrk");
    for k in 0..3 {
        unsafe { write_volatile((base + k * PAGE) as *mut u8, 1) };
    }
    let n = dump_into(&mut buf);
    let _ = sbrk(old as isize - sbrk(0).unwrap() as isize);
    let n = try_or!(n, "vmprint");
    let after = try_or!(vmprint_string(), "vmprint");
    let d = parse_dump(core::str::from_utf8(&buf[..n.min(buf.len())]).unwrap_or(""))?;
    for k in 0..3 {
        let l = d.find(base + k * PAGE).ok_or_else(|| format!("new heap page {:#x} missing from the dump", base + k * PAGE))?;
        ensure!(&l.flags[..4] == b"rw-u", "heap page {:#x} has flags {}", l.va, l.flag_str());
    }
    let d2 = parse_dump(&after)?;
    ensure!(d2.find(base).is_none(), "heap page {:#x} still in the dump after sbrk shrank the heap", base);
    Ok(())
}

// ---------------------------------------------------------------------------
// Tier 1: va2pa

fn va2pa_basic() -> TestResult {
    let local = [0u8; 64];
    let stack_va = black_box(local.as_ptr() as usize);
    let code_va = code_marker as *const () as usize;
    let data_va = core::ptr::addr_of!(DATA) as usize;
    let heap = vec![0u8; 3 * PAGE];
    let heap_va = page_up(heap.as_ptr() as usize);
    let mut frames = Vec::new();
    for (what, va) in [("code", code_va), ("data", data_va), ("stack", stack_va), ("heap", heap_va), ("heap+1", heap_va + PAGE)] {
        let pa = va2pa(va).map_err(|e| format!("va2pa({:#x}) ({}) failed: {}", va, what, e))?;
        ensure!(pa % PAGE == va % PAGE, "va2pa({:#x}) = {:#x}: the page offset must not change", va, pa);
        ensure!(pa >= RAM_BASE && pa < RAM_BASE + (1 << 30), "va2pa({:#x}) = {:#x} is not in RAM", va, pa);
        let pa8 = try_or!(va2pa(page_down(va) + 8), "va2pa");
        ensure!(pa8 == page_down(pa) + 8, "va2pa within one page is not linear");
        frames.push(page_down(pa));
    }
    frames.sort();
    frames.dedup();
    ensure!(frames.len() == 5, "different pages translated to the same frame");
    for va in [0usize, 0x1000, RAM_BASE, 0x1000_0000, STACK_TOP, USER_TOP, USER_TOP + PAGE, usize::MAX & !0xfff] {
        ensure!(va2pa(va).is_err(), "va2pa({:#x}) should fail (not a mapped user address)", va);
    }
    Ok(())
}

/// A page of its own that nothing else writes to.
#[repr(C, align(4096))]
struct OwnPage([u8; PAGE]);
static mut OWN_PAGE: OwnPage = OwnPage([1; PAGE]);

fn va2pa_after_fork() -> TestResult {
    let cow = kconfig("vm.cow").is_some();
    let va = core::ptr::addr_of!(OWN_PAGE) as usize;
    let parent_pa = try_or!(va2pa(va), "va2pa");
    in_child(|| {
        let pa = try_or!(va2pa(va), "va2pa in the child");
        if cow {
            ensure!(pa == parent_pa, "with vm.cow the child should share the parent's frame until it writes");
            unsafe { write_volatile(core::ptr::addr_of_mut!(OWN_PAGE.0[0]), 5) };
            let pa2 = try_or!(va2pa(va), "va2pa");
            ensure!(pa2 != parent_pa, "after writing, the child should have its own copy of the page");
        } else {
            ensure!(pa != parent_pa, "the child should have its own copy of the page (frame {:#x} in both)", pa);
        }
        Ok(())
    })
}

fn va2pa_matches_vmprint() -> TestResult {
    // With vm.cow, a page gets a new frame on its first write after fork
    // (this test runs in a forked child). Write to every writable page
    // first, so that frames stay put while we compare.
    let first = dump()?;
    for l in first.leaves.iter().filter(|l| l.has(b'w')) {
        let p = l.va as *mut u8;
        unsafe { write_volatile(p, read_volatile(p)) };
    }
    let mut buf = vec![0u8; 64 * 1024];
    let n = try_or!(dump_into(&mut buf), "vmprint");
    let d = parse_dump(core::str::from_utf8(&buf[..n.min(buf.len())]).unwrap_or(""))?;
    for l in d.leaves.iter().take(300) {
        let off = (l.va >> 12) % PAGE & !7;
        let pa = va2pa(l.va + off).map_err(|e| format!("va2pa({:#x}) failed ({}) but vmprint shows it mapped", l.va + off, e))?;
        ensure!(pa == l.pa + off, "va2pa({:#x}) = {:#x}, but vmprint says the frame is {:#x}", l.va + off, pa, l.pa);
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// Tier 1: the free-list allocator (malloc=freelist)

fn need_freelist() -> TestResult {
    ensure!(
        user_lib::allocator_name() == "freelist",
        "user programs use the '{}' allocator: boot with KARGS=malloc=freelist",
        user_lib::allocator_name()
    );
    Ok(())
}

fn heap_growth(f: impl FnOnce()) -> usize {
    let a = sbrk(0).unwrap_or(0);
    f();
    sbrk(0).unwrap_or(0) - a
}

fn malloc_reuses_memory() -> TestResult {
    need_freelist()?;
    let grew = heap_growth(|| {
        for i in 0..300 {
            let v = vec![i as u8; 30_000];
            black_box(&v);
        }
    });
    ensure!(grew <= 256 * 1024, "300 x (allocate 30 KB, free it) grew the heap by {} KB", grew / 1024);
    Ok(())
}

fn malloc_fills_holes() -> TestResult {
    need_freelist()?;
    let mut blocks: Vec<Option<Box<[u8; 1000]>>> = (0..1000).map(|_| Some(Box::new([1u8; 1000]))).collect();
    for b in blocks.iter_mut().step_by(2) {
        *b = None; // free every other block: 500 holes
    }
    let mut again = Vec::with_capacity(500);
    let grew = heap_growth(|| {
        for _ in 0..500 {
            again.push(Box::new([2u8; 1000]));
        }
    });
    ensure!(grew <= 64 * 1024, "500 new blocks did not reuse the 500 holes: the heap grew by {} KB", grew / 1024);
    for b in blocks.iter().flatten() {
        ensure!(b.iter().all(|&x| x == 1), "a live block was overwritten");
    }
    ensure!(again.iter().all(|b| b.iter().all(|&x| x == 2)), "a new block was overwritten");
    Ok(())
}

fn malloc_coalesces() -> TestResult {
    need_freelist()?;
    let blocks: Vec<Vec<u8>> = (0..64).map(|i| vec![i as u8; 4000]).collect();
    drop(blocks);
    let grew = heap_growth(|| {
        let big = vec![9u8; 200 * 1024];
        black_box(&big);
    });
    ensure!(grew == 0, "freed neighbours were not merged: a 200 KB allocation grew the heap by {} KB", grew / 1024);
    Ok(())
}

fn malloc_stress() -> TestResult {
    need_freelist()?;
    let start = user_lib::heap_stats();
    let mut rng = 12345u64;
    let mut live: Vec<(Vec<u64>, u64)> = Vec::new();
    for i in 0..4000u64 {
        rng ^= rng << 13;
        rng ^= rng >> 7;
        rng ^= rng << 17;
        if live.len() < 40 || (live.len() < 120 && rng % 2 == 0) {
            let n = (rng % 700) as usize + 1;
            live.push((vec![i; n], i));
        } else {
            let k = (rng as usize / 3) % live.len();
            let (v, tag) = live.swap_remove(k);
            ensure!(v.iter().all(|&x| x == tag), "block {} was corrupted", tag);
        }
    }
    drop(live);
    let end = user_lib::heap_stats();
    ensure!(end.bytes_in_use == start.bytes_in_use, "bytes_in_use {} -> {} after freeing everything", start.bytes_in_use, end.bytes_in_use);
    ensure!(end.bytes_from_heap - start.bytes_from_heap < 2 << 20, "the heap grew by {} KB", (end.bytes_from_heap - start.bytes_from_heap) / 1024);
    Ok(())
}

// ---------------------------------------------------------------------------
// Tier 2: lazy allocation (vm.lazy)

fn lazy_sbrk_is_cheap() -> TestResult {
    need("vm.lazy")?;
    const BIG: usize = 64 << 20;
    let m0 = memstat();
    let old = try_or!(sbrk(BIG as isize), "sbrk(64 MiB)");
    let m1 = memstat();
    // touch 16 pages, 4 MiB apart
    let base = page_up(old);
    for k in 0..16 {
        unsafe { write_volatile((base + k * (4 << 20)) as *mut u64, k as u64 + 1) };
    }
    let m2 = memstat();
    let mut ok = true;
    for k in 0..16 {
        ok &= unsafe { read_volatile((base + k * (4 << 20)) as *const u64) } == k as u64 + 1;
    }
    let zero = unsafe { read_volatile((base + 3 * PAGE) as *const u64) };
    let m3 = memstat();
    let _ = sbrk(-(BIG as isize));
    let m4 = memstat();
    ensure!(m0.free_frames - m1.free_frames < 16, "sbrk(64 MiB) used {} frames: it should not allocate any", m0.free_frames - m1.free_frames);
    ensure!(m1.proc_resident == m0.proc_resident, "resident pages grew by {} on sbrk", m1.proc_resident - m0.proc_resident);
    ensure!(m2.proc_resident - m1.proc_resident == 16, "touching 16 pages made {} pages resident", m2.proc_resident - m1.proc_resident);
    ensure!(m2.proc_faults >= m1.proc_faults + 16, "expected at least 16 page faults");
    ensure!(ok, "lazily allocated pages lost their contents");
    ensure!(zero == 0, "a fresh heap page is not zero-filled");
    ensure!(m3.proc_resident == m2.proc_resident + 1, "reading an untouched page should map exactly one (zero) page");
    ensure!(m4.proc_resident == m0.proc_resident, "shrinking the heap left {} pages resident", m4.proc_resident - m0.proc_resident);
    ensure!(m0.free_frames - m4.free_frames < 40, "{} frames were not freed when the heap shrank", m0.free_frames - m4.free_frames);
    Ok(())
}

fn lazy_kernel_access() -> TestResult {
    need("vm.lazy")?;
    let src: Vec<u8> = (0..3000).map(|i| (i * 7 % 251) as u8).collect();
    let mut back = vec![0xffu8; 3000];
    let (r, w) = try_or!(pipe(), "pipe");
    let old = try_or!(sbrk(8 * PAGE as isize), "sbrk");
    let base = page_up(old);
    let before = memstat().proc_resident;
    // the kernel writes into untouched heap pages (read() -> copy_out)
    let dst = base + PAGE + 2500; // straddles two pages
    let wr = w.write(&src);
    let rd = ret(user_lib::syscall::syscall3(nr::READ, r.fd(), dst, 3000));
    let mid = memstat().proc_resident;
    let ok = (0..3000).all(|i| unsafe { read_volatile((dst + i) as *const u8) } == src[i]);
    // the kernel reads untouched heap pages (write() -> copy_in): zeros
    let wr2 = ret(user_lib::syscall::syscall3(nr::WRITE, w.fd(), base + 5 * PAGE, 3000));
    let rd2 = r.read(&mut back);
    let _ = sbrk(-(8 * PAGE as isize));
    ensure!(wr == Ok(3000) && rd == Ok(3000), "pipe transfer into lazy memory failed: write {:?}, read {:?}", wr, rd);
    ensure!(ok, "data read() into lazily allocated pages is wrong");
    ensure!(mid - before == 2, "read() into two untouched pages made {} pages resident", mid - before);
    ensure!(wr2 == Ok(3000) && rd2 == Ok(3000), "write() from untouched lazy memory failed: {:?} {:?}", wr2, rd2);
    ensure!(back.iter().all(|&b| b == 0), "untouched lazy memory should read as zeros");
    Ok(())
}

fn lazy_beyond_brk_faults() -> TestResult {
    need("vm.lazy")?;
    expect_segfault("reading above the break", || {
        let brk = sbrk(0).unwrap();
        unsafe { read_volatile((page_up(brk) + 2 * PAGE) as *const u64) };
    })?;
    expect_segfault("writing between the heap and the stack", || unsafe {
        write_volatile((STACK_TOP - 64 * PAGE) as *mut u64, 1);
    })?;
    expect_segfault("writing to the code", || unsafe {
        write_volatile(code_marker as *const () as usize as *mut u8, 0);
    })
}

fn lazy_fork() -> TestResult {
    need("vm.lazy")?;
    let old = try_or!(sbrk(64 * PAGE as isize), "sbrk");
    let base = page_up(old);
    for k in (0..64).step_by(8) {
        unsafe { write_volatile((base + k * PAGE) as *mut u64, 1000 + k as u64) };
    }
    let r = in_child(|| {
        for k in 0..64 {
            let v = unsafe { read_volatile((base + k * PAGE) as *const u64) };
            let want = if k % 8 == 0 { 1000 + k as u64 } else { 0 };
            ensure!(v == want, "child sees {} at heap page {}, expected {}", v, k, want);
            unsafe { write_volatile((base + k * PAGE) as *mut u64, 7) };
        }
        Ok(())
    });
    let parent_ok = (0..64).all(|k| {
        let v = unsafe { read_volatile((base + k * PAGE) as *const u64) };
        v == if k % 8 == 0 { 1000 + k as u64 } else { 0 }
    });
    let _ = sbrk(-(64 * PAGE as isize));
    r?;
    ensure!(parent_ok, "the child's writes changed the parent's memory");
    Ok(())
}

// ---------------------------------------------------------------------------
// Tier 3: copy-on-write fork (vm.cow)

fn touched(pages: usize, salt: u8) -> Vec<u8> {
    let mut v = vec![0u8; pages * PAGE];
    for p in 0..pages {
        v[p * PAGE] = salt.wrapping_add(p as u8);
    }
    v
}

fn cow_fork_shares_memory() -> TestResult {
    need("vm.cow")?;
    let mut buf = touched(512, 1); // 2 MiB
    let before = free_frames();
    in_child(move || {
        let after = free_frames();
        ensure!(
            before - after < 128,
            "fork of a 2 MiB process used {} frames: memory is still being copied",
            before - after
        );
        for p in 0..512 {
            ensure!(buf[p * PAGE] == 1u8.wrapping_add(p as u8), "child sees wrong data in page {}", p);
        }
        let a = free_frames();
        unsafe { write_volatile(&mut buf[100 * PAGE], 0xee) };
        let b = free_frames();
        ensure!(a > b && a - b <= 4, "writing one shared page used {} frames (expected about 1)", a as i64 - b as i64);
        Ok(())
    })
}

static mut SHARED: u64 = 5;

fn cow_isolation() -> TestResult {
    need("vm.cow")?;
    let mut boxed = Box::new(10u64);
    let (r1, w1) = try_or!(pipe(), "pipe");
    let (r2, w2) = try_or!(pipe(), "pipe");
    let pid = try_or!(fork(), "fork");
    if pid == 0 {
        unsafe { write_volatile(core::ptr::addr_of_mut!(SHARED), 6) };
        *boxed = 11;
        let _ = w1.write(b"x");
        let mut b = [0u8; 1];
        let _ = r2.read(&mut b);
        let ok = unsafe { read_volatile(core::ptr::addr_of!(SHARED)) } == 6 && *boxed == 11;
        exit(if ok { 0 } else { 3 });
    }
    let mut b = [0u8; 1];
    let _ = r1.read(&mut b);
    let mine = unsafe { read_volatile(core::ptr::addr_of!(SHARED)) };
    let mine_boxed = *boxed;
    unsafe { write_volatile(core::ptr::addr_of_mut!(SHARED), 7) };
    *boxed = 12;
    let _ = w2.write(b"y");
    let st = waitpid(Some(pid), false).ok().flatten().map(|x| x.1);
    ensure!(mine == 5 && mine_boxed == 10, "the child's writes leaked into the parent ({}, {})", mine, mine_boxed);
    ensure!(st == Some(0), "the parent's writes leaked into the child (child status {:?})", st);
    Ok(())
}

fn cow_kernel_writes() -> TestResult {
    need("vm.cow")?;
    let mut buf = touched(4, 1);
    let snapshot = buf.clone();
    let (r, w) = try_or!(pipe(), "pipe");
    let pid = try_or!(fork(), "fork");
    if pid == 0 {
        drop(w);
        // read() into memory shared with the parent: the kernel must copy
        let mut got = 0;
        while got < 2000 {
            match r.read(&mut buf[PAGE + 3000 + got..PAGE + 5000]) {
                Ok(0) | Err(_) => break,
                Ok(n) => got += n,
            }
        }
        let ok = got == 2000 && (0..2000).all(|i| buf[PAGE + 3000 + i] == (i % 200) as u8);
        exit(if ok { 0 } else { 3 });
    }
    drop(r);
    let data: Vec<u8> = (0..2000).map(|i| (i % 200) as u8).collect();
    let _ = w.write_all(&data);
    let st = waitpid(Some(pid), false).ok().flatten().map(|x| x.1);
    ensure!(st == Some(0), "the child did not get the right data from read() (status {:?})", st);
    ensure!(buf == snapshot, "the child's read() changed the parent's memory");
    Ok(())
}

fn cow_refcounts() -> TestResult {
    need("vm.cow")?;
    // A -> B -> C share a page three ways; each writes in turn.
    let mut page = touched(1, 50);
    let r = in_child(|| {
        // B
        let r = in_child(|| {
            // C
            poke(&mut page[8], 3);
            ensure!(peek(&page[0]) == 50 && peek(&page[8]) == 3, "C sees wrong data");
            Ok(())
        });
        ensure!(peek(&page[8]) == 0, "C's write leaked into B");
        poke(&mut page[8], 2);
        ensure!(peek(&page[0]) == 50 && peek(&page[8]) == 2, "B sees wrong data");
        r
    });
    ensure!(peek(&page[8]) == 0, "a child's write leaked into the parent");
    poke(&mut page[8], 1);
    ensure!(peek(&page[0]) == 50 && peek(&page[8]) == 1, "parent sees wrong data");
    r
}

fn cow_frees_frames() -> TestResult {
    need("vm.cow")?;
    let mut buf = touched(256, 3);
    // No allocations from here on: they could grow our own heap, which
    // would look like a leak.
    let base = free_frames();
    let mut statuses = [0i32; 4];
    for round in 0..4u8 {
        let pid = try_or!(fork(), "fork");
        if pid == 0 {
            for p in 0..256 {
                poke(&mut buf[p * PAGE + 1], round); // copies every page
            }
            exit(0);
        }
        statuses[round as usize] = match waitpid(Some(pid), false) {
            Ok(Some((_, st))) => st,
            _ => -1,
        };
    }
    let before_write = free_frames();
    for p in 0..256 {
        poke(&mut buf[p * PAGE + 1], 9); // nobody shares these pages any more
    }
    let after_write = free_frames();
    ensure!(statuses == [0; 4], "children exited with {:?}", statuses);
    ensure!(
        before_write - after_write <= 4,
        "the parent's writes after its children exited used {} frames (no copy is needed once a page is no longer shared)",
        before_write as i64 - after_write as i64
    );
    ensure!(after_write + 8 >= base, "{} frames leaked over 4 forks", base - after_write);
    Ok(())
}

fn cow_text_stays_readonly() -> TestResult {
    need("vm.cow")?;
    expect_segfault("writing to the code after fork", || unsafe {
        write_volatile(code_marker as *const () as usize as *mut u8, 0);
    })
}

fn cow_exec() -> TestResult {
    need("vm.cow")?;
    let _big = touched(64, 1);
    let pid = try_or!(spawn("/bin/true", &["true"]), "spawn /bin/true");
    let st = waitpid(Some(pid), false).ok().flatten().map(|x| x.1);
    ensure!(st == Some(0), "fork + exec /bin/true exited with {:?}", st);
    Ok(())
}

// ---------------------------------------------------------------------------
// Tier 4: swapping (vm.swap)

fn limit(pages: usize) -> TestResult {
    match set_rss_limit(pages) {
        Ok(()) => Ok(()),
        Err(Errno::ENOSYS) => Err(String::from("set_rss_limit: ENOSYS (boot with KARGS=vm.swap)")),
        Err(e) => Err(format!("set_rss_limit({}): {}", pages, e)),
    }
}

fn fill(v: &mut [u64], salt: u64) {
    for p in 0..v.len() / 512 {
        for k in (0..512).step_by(64) {
            v[p * 512 + k] = pattern(p, k, salt);
        }
    }
}

fn check(v: &[u64], salt: u64) -> TestResult {
    for p in 0..v.len() / 512 {
        for k in (0..512).step_by(64) {
            let got = v[p * 512 + k];
            ensure!(got == pattern(p, k, salt), "page {} word {}: got {:#x}, expected {:#x}", p, k, got, pattern(p, k, salt));
        }
    }
    Ok(())
}

fn swap_roundtrip() -> TestResult {
    need("vm.swap")?;
    let mut v = vec![0u64; 256 * 512]; // 1 MiB
    limit(32)?;
    let m0 = memstat();
    ensure!(m0.proc_resident <= 32, "{} pages resident after set_rss_limit(32)", m0.proc_resident);
    ensure!(m0.proc_rss_limit == 32, "memstat says the limit is {}", m0.proc_rss_limit);
    fill(&mut v, 1);
    let m1 = memstat();
    ensure!(m1.proc_resident <= 32, "{} pages resident with a limit of 32", m1.proc_resident);
    ensure!(m1.proc_swap_outs >= 200, "only {} pages were swapped out", m1.proc_swap_outs);
    check(&v, 1)?;
    let m2 = memstat();
    ensure!(m2.proc_swap_ins - m1.proc_swap_ins >= 200, "only {} pages were swapped in", m2.proc_swap_ins - m1.proc_swap_ins);
    ensure!(m2.proc_resident <= 32, "{} pages resident with a limit of 32", m2.proc_resident);
    Ok(())
}

fn swap_kernel_access() -> TestResult {
    need("vm.swap")?;
    let mut v = vec![0u8; 64 * PAGE];
    for (i, b) in v.iter_mut().enumerate() {
        *b = (i % 253) as u8;
    }
    let (r, w) = try_or!(pipe(), "pipe");
    limit(16)?;
    // write() from swapped-out memory, read() into swapped-out memory
    let src = 10 * PAGE + 3000;
    let dst = 40 * PAGE + 1000;
    let wr = w.write(&v[src..src + 3000]);
    let mut got = 0;
    while got < 3000 {
        match r.read(&mut v[dst + got..dst + 3000]) {
            Ok(0) | Err(_) => break,
            Ok(n) => got += n,
        }
    }
    ensure!(wr == Ok(3000) && got == 3000, "pipe transfer failed: write {:?}, read {}", wr, got);
    for i in 0..3000 {
        ensure!(v[dst + i] == ((src + i) % 253) as u8, "byte {} of the read() buffer is wrong", i);
    }
    for i in (0..64 * PAGE).step_by(997) {
        if !(dst..dst + 3000).contains(&i) {
            ensure!(v[i] == (i % 253) as u8, "byte {} changed", i);
        }
    }
    ensure!(memstat().proc_swap_ins > 0, "nothing was swapped in");
    Ok(())
}

fn swap_fork() -> TestResult {
    need("vm.swap")?;
    let mut v = vec![0u64; 128 * 512];
    fill(&mut v, 2);
    limit(24)?;
    in_child(|| {
        ensure!(memstat().proc_rss_limit == 24, "the child should inherit the limit");
        check(&v, 2)?;
        fill(&mut v, 3);
        check(&v, 3)?;
        ensure!(memstat().proc_resident <= 24, "the child exceeds the limit");
        Ok(())
    })?;
    check(&v, 2).map_err(|e| format!("parent after the child ran: {}", e))
}

fn swap_no_leaks() -> TestResult {
    need("vm.swap")?;
    let m0 = memstat();
    in_child(|| {
        let mut v = vec![0u64; 200 * 512];
        limit(16)?;
        fill(&mut v, 4);
        in_child(|| check(&v, 4))?;
        check(&v, 4)
    })?;
    let m1 = memstat();
    ensure!(m1.swap_used == m0.swap_used, "{} swap slots leaked", m1.swap_used as i64 - m0.swap_used as i64);
    ensure!(m1.free_frames + 8 >= m0.free_frames, "{} frames leaked", m0.free_frames - m1.free_frames);
    Ok(())
}

fn swap_limit_rules() -> TestResult {
    need("vm.swap")?;
    ensure!(set_rss_limit(2) == Err(Errno::EINVAL), "a limit of 2 pages should be rejected with EINVAL");
    let mut v = vec![0u64; 100 * 512];
    limit(32)?;
    fill(&mut v, 5);
    ensure!(memstat().proc_resident <= 32, "the limit is not enforced");
    limit(0)?;
    check(&v, 5)?;
    let m = memstat();
    ensure!(m.proc_rss_limit == 0, "limit 0 should remove the limit");
    ensure!(m.proc_resident > 100, "without a limit, all pages should come back ({} resident)", m.proc_resident);
    Ok(())
}

fn swap_exec_keeps_limit() -> TestResult {
    need("vm.swap")?;
    let pid = try_or!(fork(), "fork");
    if pid == 0 {
        if set_rss_limit(20).is_err() {
            exit(3);
        }
        exec("/bin/vmtest", &["vmtest", "--check-rss", "20"]);
        exit(4);
    }
    let st = waitpid(Some(pid), false).ok().flatten().map(|x| x.1);
    ensure!(st == Some(0), "after exec, the limit was lost or not enforced (status {:?})", st);
    Ok(())
}

/// `vmtest --check-rss N` (run by swap_exec_keeps_limit).
fn check_rss(n: usize) -> i32 {
    let mut v = vec![0u64; 64 * 512];
    fill(&mut v, 6);
    let m = memstat();
    if m.proc_rss_limit as usize != n || m.proc_resident as usize > n || check(&v, 6).is_err() {
        return 1;
    }
    0
}

fn swap_threads() -> TestResult {
    need("vm.swap")?;
    let v = vec![0u64; 128 * 512];
    limit(24)?;
    let base = v.as_ptr() as usize;
    let mut handles = Vec::new();
    for t in 0..2usize {
        handles.push(try_or!(user_lib::thread::spawn(move || {
            // each thread works on its half
            let half = unsafe { core::slice::from_raw_parts_mut((base as *mut u64).add(t * 64 * 512), 64 * 512) };
            for round in 0..3u64 {
                fill(half, 10 + t as u64 + round);
                if check(half, 10 + t as u64 + round).is_err() {
                    return false;
                }
            }
            true
        }), "thread spawn"));
    }
    for (t, h) in handles.into_iter().enumerate() {
        let ok = try_or!(h.join(), "join");
        ensure!(ok, "thread {} found wrong data", t);
    }
    ensure!(memstat().proc_resident <= 24, "the limit was exceeded");
    drop(v);
    Ok(())
}

/// Tier 4, policy: with the clock algorithm, pages in constant use stay
/// resident while a stream of pages used once flows past.
fn clock_keeps_hot_pages() -> TestResult {
    need("vm.swap")?;
    let policy = kconfig("vm.policy").unwrap_or_else(|| String::from("fifo"));
    ensure!(policy == "clock", "the kernel uses vm.policy={}: boot with KARGS=\"vm.swap vm.policy=clock\"", policy);
    const HOT: usize = 4;
    const COLD: usize = 400;
    let mut hot = vec![0u64; HOT * 512];
    let mut cold = vec![0u64; COLD * 512];
    limit(32)?;
    for _ in 0..10 {
        for h in 0..HOT {
            let v = peek64(&hot[h * 512]);
            poke64(&mut hot[h * 512], v + 1);
        }
    }
    let s0 = memstat().proc_swap_ins;
    for i in 0..COLD {
        let v = peek64(&cold[i * 512]);
        poke64(&mut cold[i * 512], v + 1);
        for _ in 0..3 {
            for h in 0..HOT {
                let v = peek64(&hot[h * 512]);
            poke64(&mut hot[h * 512], v + 1);
            }
        }
    }
    let n = memstat().proc_swap_ins - s0;
    ensure!(
        n as usize <= COLD + COLD / 10,
        "{} swap-ins while streaming through {} pages: the hot pages keep being evicted",
        n,
        COLD
    );
    Ok(())
}

#[no_mangle]
pub fn main(args: &[&str]) -> i32 {
    if args.len() == 3 && args[1] == "--check-rss" {
        return check_rss(args[2].parse().unwrap_or(0));
    }
    test::run(
        "vmtest",
        tests![
            vmprint_format,
            vmprint_flags,
            vmprint_sees_sbrk,
            va2pa_basic,
            va2pa_after_fork,
            va2pa_matches_vmprint,
            malloc_reuses_memory,
            malloc_fills_holes,
            malloc_coalesces,
            malloc_stress,
            lazy_sbrk_is_cheap,
            lazy_kernel_access,
            lazy_beyond_brk_faults,
            lazy_fork,
            cow_fork_shares_memory,
            cow_isolation,
            cow_kernel_writes,
            cow_refcounts,
            cow_frees_frames,
            cow_text_stays_readonly,
            cow_exec,
            swap_roundtrip,
            swap_kernel_access,
            swap_fork,
            swap_no_leaks,
            swap_limit_rules,
            swap_exec_keeps_limit,
            swap_threads,
            clock_keeps_hot_pages,
        ],
        &args[1..],
    )
}
