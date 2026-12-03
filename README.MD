# Niko OS

A small, complete teaching operating system for RISC-V, written in Rust,
with four lab assignments that cover the three pillars of OSTEP:
**virtualization** (CPU scheduling, memory), **concurrency** and
**persistence**. It runs on QEMU's `virt` machine with up to 8 cores.

Each lab is split into **tiers**: tier 1 is what every student should
manage, tier 4 is for the ambitious. A student who just wants to pass
implements round-robin scheduling; a strong one goes on to CFS and per-CPU
run queues with load balancing. Everything is tested automatically - most
of it on your own machine in seconds, the rest in QEMU - and
`make grade` turns the results into points.

| Lab | Topic | Tier 1 | ... | Tier 4 |
|-----|-------|--------|-----|--------|
| 1 | [CPU scheduling](docs/labs/lab1-scheduling.md) | round robin + preemption | priority, MLFQ, lottery, stride | CFS, per-CPU queues |
| 2 | [Memory management](docs/labs/lab2-memory.md) | page-table dump, malloc | lazy allocation, copy-on-write | swapping, clock/LRU/OPT |
| 3 | [Concurrency](docs/labs/lab3-concurrency.md) | spinlock, ticket lock | futex mutex, condvars, semaphores, rwlock, barrier, channel | deadlock detector |
| 4 | [File systems](docs/labs/lab4-filesystems.md) | lseek, fsck | big files, block cache, symlinks | journaling + crash recovery |

## What is in it

* **Kernel** (`kernel/`): boots without firmware (`-bios none`), Sv39
  paging, SMP with per-CPU scheduler loops and IPIs, preemptive
  multitasking with a pluggable scheduler, processes and threads,
  `fork`/`exec`/`wait`, futexes, pipes, a virtio block driver, the VSFS
  file system, an in-kernel test suite.
* **User space** (`user/`): a library (`user_lib`: files, processes,
  threads, heap) and programs: a shell with pipes and redirection, `ls`,
  `cat`, `grep`, `ps`, `kill`, ... and the test programs.
* **Labs** (`labs/`): the parts students write, as plain Rust crates that
  the kernel (or user space) links in *and* that build and test on the
  host: `sched` (policies + a simulator), `vm` (allocators + page
  replacement), `sync` (locks, condvars, ...), `vsfs` (the file system).
* **Tools**: `mkfs`/`fsck` for disk images, `tools/grade.py`.

## Getting started

You need Rust (stable, 1.84 or newer) with the RISC-V target, QEMU
(tested with 8.2), Python 3 and make. With rustup, `rust-toolchain.toml`
installs the target automatically on the first build; otherwise:

```sh
rustup target add riscv64gc-unknown-none-elf
sudo apt install qemu-system-misc python3 make        # Debian/Ubuntu
brew install qemu python make                         # macOS
```

Then:

```sh
make run                    # build everything and boot to the shell (Ctrl-A X quits)
make run CPUS=4 SCHED=rr    # 4 cores, round-robin scheduler (once you wrote it)
make run CMD="usertests"    # run one command instead of the shell, then power off
make test                   # the base tests: must always pass
make grade                  # points for every lab and tier
make grade LAB=sched TIER=1 # just one lab / tier
make help                   # everything else
```

In the shell, try `ls /bin`, `cat README | grep Niko`, `spin 5 &`
followed by `ps`, or `help`. Ctrl-P prints the process list from the
kernel (useful when something hangs).

## Working on a lab

1. Read the lab handout in `docs/labs/`.
2. Write code in the files it names. Places to fill in say
   `todo!("Lab N tier T: ...")` or `TODO`.
3. Test on your machine first, e.g. `cd labs/sched && cargo test --test rr`.
   These tests are fast and give precise messages.
4. Then test in the real kernel: `make run SCHED=rr CPUS=1 CMD="schedtest rr"`.
5. `make grade LAB=sched` shows your points; `make test` checks that you
   did not break the base system.

Boot options switch lab features on (`make run KARGS="vm.cow fs.journal"`):

| option | meaning |
|--------|---------|
| `sched=NAME` | scheduler: fifo (default), rr, prio, mlfq, lottery, stride, cfs, percpu |
| `cpus=N` | use at most N cores |
| `loglevel=L` | error, warn, info (default), debug, trace |
| `ktest[=pattern]` | run the kernel test suite instead of init (`make ktest`) |
| `malloc=freelist` | user programs use your free-list allocator (Lab 2) |
| `vm.lazy`, `vm.cow`, `vm.swap` | lazy allocation, copy-on-write fork, swapping (Lab 2) |
| `vm.policy=P` | page replacement for swapping: fifo (default), clock, lru (Lab 2) |
| `fs.cache`, `fs.journal` | block cache, journaling (Lab 4) |
| `fs.crash_after=N` | simulate a power failure after N disk writes (Lab 4) |

## Repository layout

```text
abi/            system call numbers and shared types (kernel <-> user)
kernel/src/
  boot.rs       M-mode start-up and the resident mini-firmware (timer, IPIs)
  main.rs       kernel_main: initialisation order
  trap.rs       trap vectors, system call / page fault / interrupt dispatch
  task/         threads, the scheduler loop, sleep/wakeup        (Lab 1 glue)
  proc/         processes, fork/exec/wait, ELF loading, futexes
  mm/           frames, kernel heap, page tables, user memory    (Lab 2 kernel parts)
  fs/           file descriptors, pipes, the VSFS glue           (Lab 4 kernel parts)
  syscall/      the system calls
  drivers/      virtio block driver; uart, plic, timer in kernel/src/
  test/         the in-kernel test suite
labs/           the student crates: sched, vm, sync, vsfs (with tests/)
user/src/       user_lib and programs (bin/): sh, ls, ..., *test programs
mkfs/           mkfs and fsck for VSFS images
tools/          grade.py, qemu-runner.sh
docs/           ARCHITECTURE.md, SYSCALLS.md, labs/
```

Read [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md) for how the kernel works
and [docs/SYSCALLS.md](docs/SYSCALLS.md) for the system call reference.

## Debugging

* A kernel panic prints a backtrace; `make addr2line ADDRS="0x80001234 ..."`
  turns the addresses into source lines.
* `make qemu-gdb` in one terminal, `make gdb` in another: debug the kernel
  with gdb (`gdb-multiarch`).
* `KARGS=loglevel=debug` shows more of what the kernel does.
* Ctrl-P on the console lists all threads with their state.

## Troubleshooting

* `error[E0463]: can't find crate for core`: the RISC-V target is
  missing - `rustup target add riscv64gc-unknown-none-elf`.
* QEMU hangs right after starting: check that the kernel is linked at the
  start of RAM -
  `riscv64-unknown-elf-nm target/riscv64gc-unknown-none-elf/debug/niko-os | grep _start`
  should show `0000000080000000`.
* Timing tests (`schedtest`) are sensitive to a busy host. Run them alone,
  not next to a big build.
