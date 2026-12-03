# Lab 1: CPU scheduling

> OSTEP chapters 7-10: *Scheduling: Introduction*, *Multi-level Feedback*,
> *Lottery/Proportional Share*, *Multiprocessor Scheduling*.

Niko OS can run many threads on a few CPUs. *When* to make a scheduling
decision is the kernel's job (a thread blocks, yields, exits, or a timer
tick arrives). *Which* thread runs next is decided by a **policy**: an
object implementing the `Scheduler` trait in `labs/sched/src/lib.rs`. The
kernel picks the policy at boot (`make run SCHED=rr`). The given policy,
FIFO, never preempts: one CPU-hungry program freezes everything behind it.
You will fix that, and then write the policies that real systems use.

Because policies are plain Rust with no hardware access, you develop them
on your own machine with a **simulator** (`labs/sched/src/sim.rs`) and fast
tests, then run them in the real kernel.

## Before you start

Read `labs/sched/src/lib.rs` - especially *the contract between kernel and
policy* (when `enqueue`, `pick_next`, `tick` and `stopped` are called) -
and the given `fifo.rs`. Then play with the simulator:

```sh
cd labs/sched
cargo run --bin sched-sim -- fifo convoy          # a long job in front of short ones
cargo run --bin sched-sim -- fifo mixed --cpus 2  # Gantt chart, response times, ...
cargo test --test fifo                            # the FIFO tests pass already
```

`sched-sim POLICY WORKLOAD` prints a Gantt chart (one column per 10 ms
tick) and per-task statistics. Built-in workloads: `hogs`, `mixed`,
`nice`, `convoy`, `gaming`, `stream`; or write your own:
`"A:run=50,sleep=10,run=50;B:arrive=5,nice=-5,run=200"` (milliseconds).

## Tasks

| tier | task | files | points |
|------|------|-------|--------|
| 1 | Round robin + kernel preemption | `rr.rs`, `kernel/src/task/mod.rs` | 15 |
| 2 | Priority scheduling with aging | `priority.rs` | 10 |
| 2 | Multi-level feedback queue | `mlfq.rs` | 15 |
| 2 | `sched_stats` system call | `kernel/src/syscall/proc.rs` | 5 |
| 3 | Lottery scheduling | `lottery.rs` | 10 |
| 3 | Stride scheduling | `stride.rs` | 10 |
| 4 | Completely Fair Scheduler | `cfs.rs` | 20 |
| 4 | Per-CPU run queues with load balancing | `percpu.rs` | 15 |

Every policy file starts with a precise specification ("Rules (the tests
check exactly these)"). Read it carefully - the tests are strict, because
"fair" or "interactive" only mean something when they are measurable.

### Tier 1: round robin and preemption

**Policy** (`rr.rs`): one FIFO queue; a thread runs for at most `quantum`
ticks, then goes to the back. Every CPU needs its own tick counter.

**Kernel** (`kernel/src/task/mod.rs`, `sched_tick`): on every timer tick
the kernel asks the policy `tick(cpu, task, now)`. When the answer is
`true`, the kernel must actually take the CPU away. Find the `TODO
(tier 1)` and preempt the thread with `switch_out(Stop::Preempted,
Enqueue::Preempted)` (read `switch_out` and `yield_now` first). Without
this, no policy can preempt - every later tier depends on it.

Test:

```sh
cd labs/sched && cargo test --test rr
make run SCHED=rr CPUS=1 CMD="schedtest preempt rr"
make run SCHED=rr CPUS=2        # then: spin 10 & spin 10 & ps
```

### Tier 2: priorities, MLFQ, statistics

**Priority with aging** (`priority.rs`): always run the most important
thread (lowest nice); equal priorities take turns; a waiting thread's
effective priority improves the longer it waits, so nothing starves.

**MLFQ** (`mlfq.rs`): OSTEP's five rules, with per-level quanta and
allotments and a periodic boost. The point: an interactive thread (short
bursts, then sleep) keeps a high priority and responds quickly even while
CPU hogs run. `cargo run --bin sched-sim -- mlfq gaming` shows why rule 4
counts CPU time across *all* bursts at a level (the "gaming the scheduler"
problem from the book).

**`sched_stats`** (`kernel/src/syscall/proc.rs`): the kernel already keeps
per-thread statistics (run time, wait time, dispatches, preemptions, time
to first run - see `task::stats_of`); write the system call that hands
them to user programs. `sched_stats(0)` means the caller; an unknown tid
gives `ESRCH`. Use the `put` helper to copy a struct to user memory.

```sh
cargo test --test priority --test mlfq
make run SCHED=prio CPUS=1 CMD="schedtest prio"
make run SCHED=mlfq CPUS=1 CMD="schedtest mlfq"
make run CPUS=1 CMD="schedtest stats"
```

### Tier 3: proportional share

**Lottery** (`lottery.rs`): tickets from `weights::tickets(nice)`; each
decision draws a random winner (use the given `Rng`, so tests are
reproducible). **Stride** (`stride.rs`): the deterministic version - pass
values and strides. Pay attention to what happens when a thread arrives
or wakes up: it must not be able to "save up" CPU time by sleeping.

```sh
cargo test --test lottery --test stride
make run SCHED=lottery CPUS=1 CMD="schedtest lottery"
make run SCHED=stride CPUS=1 CMD="schedtest stride"
```

### Tier 4: CFS and multiprocessor scheduling

**CFS** (`cfs.rs`): Linux's scheduler in miniature - weighted virtual
runtime, `min_vruntime`, an ideal slice that depends on the load, and a
wake-up rule that gives interactive threads low latency.

**Per-CPU queues** (`percpu.rs`): one queue per CPU, threads stay on the
CPU whose cache is warm for them, and idle CPUs steal work. The tests
check placement, affinity and stealing exactly, and that no CPU idles
while work is waiting.

```sh
cargo test --test cfs --test percpu
make run SCHED=cfs CPUS=1 CMD="schedtest cfs"
make run SCHED=percpu CPUS=4 CMD="schedtest percpu"
```

## Testing and grading

* `cd labs/sched && cargo test` - all policy tests (seconds). Failing
  tests print what the simulator saw, often with a Gantt chart. Every
  test also runs the policy through a *contract checker*: returning a
  thread that is not queued, or forgetting one, is reported precisely.
* `schedtest` in QEMU measures what CPU-hungry processes really get on the
  real kernel. These tests use time, so run them on an otherwise idle
  machine.
* `make grade LAB=sched` - your points.

## Questions to think about

1. Round robin with a 1-tick quantum vs. a 10-tick quantum: what happens to
   response time and to throughput (`sched-sim rr mixed`)? Why is the
   quantum a trade-off on real hardware (context-switch cost, caches)?
2. Why does MLFQ need the priority boost (rule 5)? Construct a workload in
   `sched-sim` that starves a thread without it.
3. Lottery scheduling is only fair *on average*. Over how long a time does
   a 2:1 ticket ratio give roughly a 2:1 CPU split? Stride scheduling does
   not have this problem - what does it give up instead?
4. In CFS, why does a woken thread get `min_vruntime - latency/2` instead
   of its old vruntime, or `min_vruntime`?
5. With `percpu`, run 3 CPU hogs on 2 CPUs. Is the result fair? What would
   a load balancer have to do to fix that, and what does it cost?
