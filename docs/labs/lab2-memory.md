# Lab 2: Memory management

> OSTEP chapters 13-23: address spaces, free-space management (17), paging
> (18-20), swapping mechanisms and policies (21-22), complete VM systems
> (23).

Every Niko OS process has its own Sv39 page table (`kernel/src/mm/uvm.rs`).
The kernel never touches user memory through user pointers: `copy_in` /
`copy_out` walk the page table in software - and that is exactly where
the more advanced features of this lab hook in, next to the page-fault
handler. Read `docs/ARCHITECTURE.md` (section 2) and the top of
`kernel/src/mm/uvm.rs` first.

The features are switched on with boot options, so the base system keeps
working while you develop:

```sh
make run KARGS="vm.lazy"                 # tier 2
make run KARGS="vm.cow"                  # tier 3
make run KARGS="vm.swap vm.policy=clock" # tier 4
make run KARGS="malloc=freelist"         # tier 1: every program uses your allocator
```

## Tasks

| tier | task | files | points |
|------|------|-------|--------|
| 1 | Print page tables, translate addresses | `kernel/src/mm/vmprint.rs` | 10 |
| 1 | A free-list memory allocator | `labs/vm/src/malloc/freelist.rs` | 15 |
| 2 | Lazy heap allocation | `kernel/src/mm/lazy.rs` | 15 |
| 3 | Copy-on-write fork | `kernel/src/mm/cow.rs` | 25 |
| 4 | Page replacement: clock, LRU, OPT | `labs/vm/src/replace/{clock,lru,sim}.rs` | 15 |
| 4 | Swapping to disk | `kernel/src/mm/swap.rs` | 20 |

### Tier 1a: looking at page tables

Write `vmprint` (dump the user half of a page table, three levels, in the
exact format at the top of the file) and `va2pa` (translate an address by
walking the levels yourself). User programs get the dump with
`user_lib::process::vmprint_string()` and print it with `vmprint()`.

```sh
make run CMD="vmtest vmprint va2pa"
```

Look at your own dump: where are the code, data, heap and stack pages?
Why is the page below the stack not mapped? What are the `a` and `d` bits?

### Tier 1b: a free-list allocator

User programs get their `Vec`s and `String`s from a user-space allocator
that asks the kernel for memory with `sbrk`. The given bump allocator never
reuses freed memory. Write `FreeList`: first fit, splitting, an
address-ordered free list, coalescing with both neighbours, alignment
(OSTEP chapter 17). The file explains the block format.

```sh
cd labs/vm && cargo test --test malloc
make run KARGS=malloc=freelist CMD="vmtest malloc"
make run KARGS=malloc=freelist CMD="usertests"   # everything still works?
```

### Tier 2: lazy allocation

With `vm.lazy`, `sbrk` only moves the program break; a heap page gets a
frame when it is first touched - by the program (a page fault) or by the
kernel (`copy_out` into a buffer the program never touched). Write
`lazy::alloc_page`, and read how `uvm.rs` calls it from `handle_fault`
and `page_for_read`. Accesses outside the heap must still be
segmentation faults.

```sh
make run KARGS=vm.lazy CMD="vmtest lazy"
make run KARGS=vm.lazy CMD="usertests"
```

### Tier 3: copy-on-write fork

With `vm.cow`, `fork` does not copy memory. Parent and child share every
frame; writable pages become read-only in *both* page tables and get the
software bit `PTE_COW`. The first write faults and copies the page - or, if
no one else shares the frame any more (reference counts in `pmm.rs`),
simply makes it writable again. Write `share_for_fork` and `break_cow`.

Think about: TLB entries of the parent that still say "writable", the
kernel writing into a shared page (`read()` into a buffer), read-only
pages that must stay read-only (code!), and frames that must be freed
exactly when the last sharer is gone.

```sh
make run KARGS=vm.cow CMD="vmtest cow"
make run KARGS="vm.cow vm.lazy" CPUS=4 CMD="usertests"
```

### Tier 4a: page replacement policies

When memory is full, which page should go? Implement the `Replacer` trait
(`labs/vm/src/replace/mod.rs`) for **clock** (second chance, using the
accessed bit) and **LRU**, and compute what **OPT** (Belady's optimal,
which needs to know the future) would do in the simulator (`sim.rs`).
FIFO is given. The tests reproduce the numbers from OSTEP chapter 22,
Belady's anomaly, and the "80-20" workload.

```sh
cd labs/vm && cargo test --test replace
```

### Tier 4b: swapping

With `vm.swap`, a process can be limited to N resident pages
(`set_rss_limit(N)`, like a memory cgroup). When it needs one more page,
`evict` writes a victim page (chosen by the policy from `vm.policy=`) to
the swap disk and marks its PTE "swapped"; touching it again faults, and
`swap_in` reads it back. The top of `swap.rs` describes the PTE encoding
and lists the steps; slots, disk I/O and the bookkeeping are given.

The order of the steps in `evict` matters on a multi-core machine: once the
frame's contents are on their way to disk, no other thread of the process
may still be writing to it.

```sh
make run KARGS=vm.swap CPUS=2 CMD="vmtest swap"
make run KARGS="vm.swap vm.policy=clock" CMD="vmtest clock"
```

`vmtest clock` checks that pages in constant use stay resident while a
stream of pages flows past - which clock achieves with the accessed bit.
Try `vm.policy=lru` too and explain the result: the kernel cannot see
individual memory accesses (only the hardware's accessed bits), so "LRU"
in a kernel can only be an approximation.

## Testing and grading

* `cd labs/vm && cargo test` - the allocator and the replacement policies.
* `vmtest` in QEMU - test names start with the feature (`vmtest cow` runs
  all COW tests); a test that needs a boot option tells you so.
* `free` in the shell shows memory statistics; `make grade LAB=vm`.

## Questions to think about

1. With your free-list allocator, write a program that fragments the heap
   badly. Would best fit or a size-class allocator do better?
2. Lazy allocation makes `sbrk` cheap. What can go wrong when memory runs
   out *later*, at a page fault? How does Linux handle this
   (overcommit, the OOM killer)?
3. COW makes `fork` + `exec` cheap. Measure how many frames a fork of a
   large process uses with and without `vm.cow` (`free`).
4. Why must the TLB be flushed after making a page read-only, but not
   after making a page valid?
5. Show Belady's anomaly with FIFO in the simulator. Why can't LRU or OPT
   show it (the stack property)?
