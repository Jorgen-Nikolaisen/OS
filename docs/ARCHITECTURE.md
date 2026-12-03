# Niko OS architecture

This is a map of the kernel: what happens at boot, how memory, traps,
threads, processes and files are organised, and the rules that keep it
correct on several cores. The source files are the detailed documentation;
every one starts with a comment explaining what it does.

```text
 user programs (user/src/bin)      sh, ls, cat, ..., usertests, vmtest, ...
 user_lib (user/src)               syscall wrappers, File, threads, heap  <- labs/vm (malloc), labs/sync
 ------------------------------------------------ ecall / trap ---------------------------
 syscall/        system calls
 proc/           processes: fork, exec, wait, futex
 task/           threads, scheduler loop, sleep/wakeup          <- labs/sched (policies)
 mm/             frames, heap, page tables, user memory         <- labs/vm (page replacement)
 fs/             fds, pipes, console, VSFS glue                 <- labs/vsfs (file system)
 trap.rs, timer.rs, plic.rs, uart.rs, drivers/virtio_blk.rs
 boot.rs         M-mode: start-up + resident mini-firmware (timer, IPIs)
 ------------------------------------------------------------------------------------------
 QEMU virt: RV64GC harts, CLINT, PLIC, UART 16550, virtio-mmio disks (fs.img, swap.img)
```

## 1. Boot

QEMU starts every hart at `_start` (`boot.rs`) in machine mode, with
`a0 = hart id` and `a1 = device tree`. There is no OpenSBI (`-bios none`);
`boot.rs` does the firmware's job:

1. give each hart a 64 KiB boot stack; hart 0 clears `.bss` and saves the
   device-tree pointer;
2. delegate exceptions and S-mode interrupts to supervisor mode, open PMP
   so S-mode can access all memory, enable the counters;
3. leave a tiny trap handler in M-mode (`mtrap_vector`) that offers two
   "SBI" calls to the kernel - `set_timer` and `send_ipi` - and turns
   machine timer/software interrupts into supervisor ones;
4. `mret` into S-mode: hart 0 runs `kernel_main`, the others `ap_main`.

`kernel_main` (`main.rs`) then sets up, in this order: the trap vector, the
UART, the device tree (RAM size, number of harts, boot arguments), the
timer, the kernel heap, the boot options (`config.rs`), the frame
allocator, the kernel page table, the scheduler, the PLIC and the disks.
Finally it creates the first process (or the `ktest` kernel thread) and
lets the other harts go. Every hart ends in `task::scheduler_loop`.

The first process starts in the kernel (`proc_init_main`): it mounts the
file system, opens the console as fds 0, 1, 2 and `exec`s `/init`. Init
runs the shell - or, if the boot command line has `-- some command`, runs
that command and powers the machine off with its exit status. This is how
every automated test runs: one boot per command.

## 2. Memory

### Physical memory

RAM starts at `0x8000_0000` (128 MiB by default). The kernel image comes
first, then the kernel heap (16 MiB, `mm/heap.rs`: a buddy allocator behind
Rust's `GlobalAlloc`, so the kernel uses `Box`, `Vec`, `Arc`, `BTreeMap`).
Everything else is managed in 4 KiB frames by `mm/pmm.rs`: a free list plus
a reference count per frame (shared frames are needed for copy-on-write).

### Virtual memory (Sv39)

Every page table has the same kernel half, so traps never switch page
tables:

```text
 0x00_0000_0000  [root 0]  devices (UART, virtio, PLIC, CLINT), identity, 1 GiB page
 0x00_4000_0000  [root 1]  kernel stacks: 64 KiB per thread slot + unmapped guard page
 0x00_8000_0000  [root 2]  RAM, identity mapped (VA == PA), 1 GiB page
 0x01_0000_0000  [4..256)  user space: code, data, heap -> ... <- stack (64 KiB)
 0x3f_ffff_f000            (unmapped)  USER_TOP = 0x40_0000_0000
```

Kernel mappings lack the `U` bit, so user code cannot touch them. Because
RAM is identity-mapped, the kernel can use any frame's physical address as
a pointer (page tables are walked this way). Kernel **stacks** are the
exception: they live in their own region with guard pages, so a stack
overflow faults instead of silently corrupting memory. (That is also why
the virtio driver bounces buffers on the stack through the heap: devices
need physical addresses.)

### User address spaces

`mm/uvm.rs` keeps a process's `AddressSpace`: the page table, the heap
bounds (`sbrk`), counters, and the Lab 2 state. **The kernel never
dereferences a user pointer.** System calls use `copy_in` / `copy_out`,
which walk the page table in software, check permissions, and fault pages
in when a Lab 2 feature allows it (lazy allocation, copy-on-write,
swapping). A bad pointer gives `EFAULT` instead of a kernel crash.

Page faults from user mode go to `uvm::handle_page_fault`. Without Lab 2
features every fault kills the process ("segmentation fault", exit status
139); the features add cases: a heap page that was never allocated (lazy),
a write to a shared read-only page (COW), a swapped-out page (swap).

## 3. Traps and interrupts

`trap.rs` has two trap vectors, selected through `stvec`:

* `user_vec` - traps from user mode. `sscratch` points at the running
  thread's `TrapFrame` (at the top of its kernel stack); all registers are
  saved there (FP registers too, only if the program used them). Then
  `user_trap` handles the system call, page fault or interrupt, and
  `user_trap_return` restores the registers and `sret`s.
* `kernel_vec` - traps while in the kernel: interrupts are handled on the
  current stack; exceptions are bugs and end in a panic with a backtrace
  (handled on a per-hart emergency stack, in case the stack overflowed).

Interrupts:

* **timer** - every hart, every 10 ms (`TICK_US`). Hart 0 advances the
  global clock (`sleep`), and every hart calls `task::sched_tick`, which
  asks the policy whether to preempt the running thread.
* **software (IPI)** - "please reschedule" (an idle hart has new work) and
  TLB shootdowns (`mm/tlb.rs`).
* **external (PLIC)** - UART input and virtio disk completions.

## 4. Threads and scheduling

Every thread is a slot in the fixed table `task::TASKS` (64 slots); the
slot number is the `TaskId` that the scheduling policy sees. A thread's
states are `Embryo -> Runnable <-> Running -> Zombie`, plus `Sleeping`.

Each hart runs `scheduler_loop`: ask the policy for a thread
(`pick_next`), switch to it (`context_switch` saves and restores callee-
saved registers), and when it gives the CPU back, loop. Threads leave the
CPU by yielding, sleeping, exiting, or being preempted at a timer tick.
The **policy** is a `Box<dyn Scheduler>` from `labs/sched`; the kernel
calls it exactly as described in `labs/sched/src/lib.rs` (enqueue, pick,
tick, stopped).

`sleep(chan, guard)` / `wakeup(chan)` work like xv6: a thread sleeps on a
"channel" (any address), atomically releasing the lock that protects the
condition it waits for. Kernel sleep locks, pipes, the console, disk I/O,
`wait` and futexes are all built on it.

### The scheduler lock

One spinlock, `SCHED`, protects all thread states *and* the policy. A
thread that stops running takes `SCHED`, changes its state and switches to
the scheduler loop **while holding it**; the loop releases it. That makes
"mark me sleeping + switch away" atomic - no other hart can run this
thread before its registers are saved. Policies are therefore never called
concurrently, even on 8 cores.

## 5. Processes

A process (`proc/mod.rs`) is what threads share: an address space, a file
descriptor table and a current directory. Its pid is the tid of its first
thread. `fork` copies the address space (or shares it copy-on-write) and
the fd table; `exec` builds a new address space from an ELF file
(`proc/elf.rs`, `proc/exec.rs`); `exit` closes files, gives the children to
init and wakes the parent; the parent's `wait` reaps it, and with the last
reference the address space is freed. Threads (`thread_create`,
`thread_join`) share everything; `futex` (`proc/futex.rs`) lets user-space
locks sleep in the kernel - Lab 3 builds on it.

`kill(pid)` marks every thread of the process; each one exits the next
time it enters or leaves the kernel (a sleeping thread is woken).

## 6. System calls

User code puts the number in `a7` and arguments in `a0..a5`, then `ecall`.
`syscall/mod.rs` dispatches; the result comes back in `a0`, negative values
are `-errno` (Linux numbers). See [SYSCALLS.md](SYSCALLS.md).

## 7. Files

```text
 fd table (per process)  ->  File (shared after fork/dup: offset, flags)
                               |- Console   line discipline, /dev/console
                               |- Pipe      4 KiB ring buffer, sleep/wakeup
                               |- Device    /dev/null, /dev/console
                               '- Inode     a VSFS file or directory
```

The file system is **VSFS** (`labs/vsfs`), plain Rust on top of a
`BlockDevice`: the kernel gives it the virtio disk (`fs/mod.rs`), `mkfs`
and `fsck` an image file, the tests a disk in memory that can "crash".
Layers: path lookup and directories (`fs.rs`) -> transactions and block I/O
(`io.rs`) -> the optional journal (`journal.rs`) and block cache
(`cache.rs`) -> the device. 1 KiB blocks; inodes with 11 direct, one
single-indirect and one double-indirect block; see `labs/vsfs/src/lib.rs`
for the disk layout.

The whole file system is protected by one sleep lock (simple and safe: a
thread may sleep on disk I/O while holding it). Every operation is one or
more transactions (`begin_op`/`end_op`); with `fs.journal` each one is
atomic.

## 8. Devices

* **UART** (`uart.rs`) - console output, and input via interrupts.
* **virtio block** (`drivers/virtio_blk.rs`) - virtio-mmio version 2, one
  request queue per disk. `rw(dev, sector, buf, write)` submits a request
  and sleeps until the completion interrupt. Disk 0 holds the file system
  (`target/fs.img`), disk 1 is swap space (`target/swap.img`).
* **PLIC** (`plic.rs`) routes device interrupts to harts; **CLINT** timers
  and IPIs are reached through the M-mode firmware.

## 9. Locking rules

* **Spinlocks** (`sync/spinlock.rs`) disable interrupts on the hart that
  holds one. Hold them briefly and never across anything that sleeps.
  A built-in detector panics if a lock is held for 10 seconds.
* **Sleep locks** (`sync/sleeplock.rs`) may be held across sleeping (disk
  I/O, page-ins): the process address space (`p.mm`), the file system,
  file offsets.
* **Order**: sleep locks before spinlocks; `SCHED` is always the innermost
  lock (`sleep` and `wakeup` take it); leaf locks (frame allocator, heap,
  console, swap slots) never take another lock. Never take a process's `mm`
  lock while holding the file system lock or vice versa (system calls copy
  data in and out *between* file system operations).
* TLB shootdowns wait for other harts, so they need interrupts enabled
  and no spinlock held.

## 10. Testing

| what | where | how |
|------|-------|-----|
| lab crates on the host | `labs/*/tests/` | `cargo test` in the crate (`make test-host`) |
| kernel internals | `kernel/src/test/` | `make ktest` (boot option `ktest`) |
| system calls, programs | `user/src/bin/usertests.rs` | `make run CMD=usertests` |
| labs in the real kernel | `schedtest`, `vmtest`, `synctest`, `fstest` | see each lab |
| everything, with points | `tools/grade.py` | `make test`, `make grade` |

Kernel tests and user test programs print `test NAME ... ok` / `FAILED:
reason` lines like `cargo test`; user tests run each test in its own child
process, so a crash only fails that test. `tools/grade.py` boots QEMU with
fresh copies of the disk images for every run.

## 11. Debugging

* Panics print the hart, the message and a backtrace (frame pointers are
  enabled); `make addr2line ADDRS="..."` resolves the addresses.
* `make qemu-gdb` + `make gdb`: break on `kernel_main`, `user_trap`,
  `sched_tick`, ...
* Ctrl-P on the console prints all threads, their state and CPU.
* `KARGS=loglevel=debug` (or `trace`) shows more kernel messages.
