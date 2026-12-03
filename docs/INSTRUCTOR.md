# Instructor guide

This repository is the **instructor version**: the complete OS with
reference solutions for every lab. Students get a generated copy without
the solutions. This file is not copied into the student version.

## Solutions and the student version

Every piece of student work is marked in the Rust sources:

```rust
fn acquire(&self) {
    // BEGIN SOLUTION
    ... reference implementation ...
    // END SOLUTION
    // STUDENT: todo!("Lab 3 tier 1: SpinLock::acquire")
}
```

`tools/mkstudent.py` removes every block from `BEGIN SOLUTION` to
`END SOLUTION` and turns `// STUDENT: code` lines into `code`:

```sh
make student                 # -> ../niko-os-student (a plain directory: git init it yourself)
make student-check           # generate into target/student-check, build it, run the base tests
```

`.git`, `target/`, this file and `mkstudent.py` are not copied. The
student version must always build and pass `make test` (the base tests):
stubs are either harmless (return `ENOSYS`, do nothing) or only reached
when the student switches the feature on (`SCHED=rr`, `KARGS=vm.cow`,
...). Run `make student-check` after every change; it also fails if a
solution marker is left over.

When you change a lab, keep the stub compiling without warnings: imports
that only the solution uses get `#[allow(unused_imports)]`, and the
`STUDENT:` lines often "use" variables (`let _ = (a, b);`) for the same
reason.

## Grading

`tools/grade.py` (`make grade`) runs everything and prints points per lab
and tier; every lab is worth 100 points. The table `LABS` at the top of the
script defines the items; edit it to change points or tiers.

* An item's points are split over its **checks** (host test files and QEMU
  boots) in proportion to the tests that pass, with optional weights.
* **Gate** checks earn nothing themselves but multiply the item's score by
  their pass rate. They are regression guards that a do-nothing stub
  would pass too: the full `usertests` suite with the feature switched on,
  "no false alarms on a clean disk" for fsck, cache coherence.
* The journaling **crash test** is all-or-nothing: some crash points are
  harmless even without a journal. It first runs the workload without a
  crash to count its disk writes, then crashes at 7 points spread over
  them (so it adapts to how many writes a student's journal makes).
* Every QEMU boot gets fresh copies of `fs.img` and a new swap disk.
* `--json FILE` writes machine-readable results (for an LMS or a
  spreadsheet); `-v` shows every test and every failure message.

The reference solution scores 400/400, the unmodified student version 0
on every lab item. A complete run takes about two minutes. Timing-based
tests (`schedtest`, the mutex sleep check) always run alone; `--jobs N`
parallelises the other QEMU boots. On a loaded machine the timing tests
can fail - grade on an idle machine (a CI runner with 2+ cores is fine).

### Suggested grading policy

Tiers are cumulative in difficulty but not in points: a student can do
tier 1 and tier 3 of a lab and skip tier 2 (except where a later tier
builds on an earlier one: every scheduling policy needs tier 1's kernel
preemption; Lab 3 tiers 3-4 use the tier 1-2 locks). A possible mapping:
tier 1 of every lab = pass; tiers 1-2 = good; tier 3 or 4 in some labs =
excellent. The questions at the end of each handout work well for an oral
check ("explain why your MLFQ test 'gaming' passes").

### Hidden tests

All tests are visible to students, which is intentional (they are the
specification). If you want hidden tests, add them to the instructor repo
and to `LABS` in `grade.py`, and exclude them from the student version by
adding their paths to `SKIP_FILES` in `mkstudent.py`.

## How the labs are tested

| lab | host tests (`cargo test`) | in the kernel |
|-----|---------------------------|---------------|
| 1 | `labs/sched/tests/*.rs`: a deterministic simulator runs the policy, checks the exact rules of each policy and a contract checker (no lost or duplicated threads, no idle CPU while work waits) | `schedtest`: CPU shares of competing processes, wake-up latency, `sched_stats` |
| 2 | `labs/vm/tests/malloc.rs`, `replace.rs` (OSTEP's examples, Belady's anomaly, 80-20 workload, OPT bound) | `vmtest`: page-table dumps, lazy/COW/swap behaviour measured with `memstat`, `usertests` with the feature on |
| 3 | `labs/sync/tests/*.rs`: std threads + a futex emulation that behaves like the kernel's; futex calls are counted per thread | `synctest`: the same primitives with 4 harts and real futexes |
| 4 | `labs/vsfs/tests/*.rs`: in-memory disks, fsck on deliberately damaged disks, exhaustive crash-point tests | `fstest`; crash tests across two boots with `fs.crash_after=N` |

The host tests were checked with mutation testing: dozens of plausible
student mistakes (non-atomic test-and-set, missing wake-ups, `if` instead
of `while` around a wait, no writer preference, LIFO channel, no
coalescing, wrong clock hand, ...) are each caught by at least one test.

## Things to know

* **Memory ordering** mistakes (e.g. `Relaxed` instead of `Acquire` in a
  lock) cannot be caught: x86 hosts and QEMU's emulation are too strong.
  Check orderings when you read submissions.
* **Kernel LRU**: the kernel only sees accessed bits, not every access, so
  `vm.policy=lru` behaves like FIFO in the kernel. That is a deliberate
  discussion point (Lab 2 handout); only clock is tested in the kernel.
* **percpu** with more hogs than CPUs is not fair (3 hogs on 2 CPUs) -
  question 5 of Lab 1.
* The default scheduler is FIFO (non-preemptive) so that the base system
  works before Lab 1. Base tests therefore never rely on preemption.
* The file system has one big lock; crash tests assume the disk writes
  1 KiB blocks atomically and in order.
* `fs.crash_after=N` counts block writes to disk 0 from boot.
* Default resources: 128 MiB RAM, 3 harts (`make run CPUS=8` works), a
  16 MiB file system and a 16 MiB swap disk, 64 threads system-wide.

## Course outline (suggestion)

| weeks | lab | OSTEP |
|-------|-----|-------|
| 1-3 | Lab 1: scheduling | 4-10 |
| 4-6 | Lab 2: memory | 13-23 |
| 7-9 | Lab 3: concurrency | 26-32 |
| 10-12 | Lab 4: file systems | 36-42 |

The first week of each lab can be done entirely on the host (simulator,
`cargo test`); QEMU comes in once the host tests pass.
