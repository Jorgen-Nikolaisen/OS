# Lab 3: Concurrency

> OSTEP chapters 26-32: threads, locks (28), lock-based data structures
> (29), condition variables (30), semaphores (31), common concurrency
> problems and deadlock (32).

Niko OS threads of one process run in parallel on several cores and share
memory. The kernel offers one synchronization service, the **futex**:
"put me to sleep if this word still has this value" and "wake up n
threads sleeping on this word" (`kernel/src/proc/futex.rs`). Everything
else is built in user space, from atomic instructions and the futex - by
you, in the crate `labs/sync`.

The same code runs in two places: in Niko OS (`user_lib::sync`, with real
futex system calls) and on your machine (`cargo test`, with std threads
and an emulated futex that behaves exactly like the kernel's). Read
`labs/sync/src/lib.rs` and `os.rs` first.

## Tasks

| tier | task | file | points |
|------|------|------|--------|
| 1 | Spinlock (test-and-test-and-set, yield) | `spin.rs` | 8 |
| 1 | Ticket lock (FIFO fairness) | `ticket.rs` | 7 |
| 2 | Mutex on a futex (sleeping, no system call when uncontended) | `mutex.rs` | 15 |
| 2 | Condition variables | `condvar.rs` | 15 |
| 3 | Semaphores | `semaphore.rs` | 5 |
| 3 | Readers-writer lock that prefers writers | `rwlock.rs` | 10 |
| 3 | Reusable barrier | `barrier.rs` | 5 |
| 3 | Bounded channel (producer/consumer) | `channel.rs` | 10 |
| 4 | Lock-order checker: find deadlocks before they happen | `lockdep.rs` | 25 |

Tier 3 builds on your tier 2 `Mutex` and `Condvar`; tier 4 uses your
`SpinLock` and `Mutex`. The guards (`lock()` returns one; dropping it
unlocks) and the struct layouts are given - you write the algorithms.

### Tier 1: spinning

A **spinlock** is one atomic flag. Use `compare_exchange` (or `swap`) to
take it; while it is taken, spin on a plain load (test-and-test-and-set)
and yield the CPU now and then. A **ticket lock** adds fairness: take a
number, wait until it is served (OSTEP 28.11). Get the memory orderings
right (`Acquire` to lock, `Release` to unlock) - x86 and QEMU forgive
mistakes that real RISC-V and ARM hardware does not, so the tests cannot
catch them all.

### Tier 2: sleeping

A thread waiting for a spinlock burns its CPU. The **mutex** sleeps in
the kernel instead - but only when it must: locking and unlocking without
contention must not make a single system call (the tests count them).
The classic three-state design is described in `mutex.rs`.

**Condition variables**: `wait` must release the mutex and go to sleep
*atomically* with respect to `notify` - a notify that slips in between
must not be lost. `condvar.rs` explains the sequence-number trick that
makes this work with a futex.

### Tier 3: the classic primitives

**Semaphore** (counting permits), **readers-writer lock** (many readers or
one writer; a waiting writer blocks new readers so writers cannot starve),
**barrier** (n threads meet; reusable - careful with fast threads that
arrive for the next round before slow ones have left the last), and a
bounded **channel** (OSTEP's producer/consumer, with clean shutdown when
the senders or the receiver go away).

Always wait in a loop that re-checks the condition (`Condvar::wait_while`).
One test makes a woken thread lose the race for a semaphore permit on
purpose: it must go back to sleep.

### Tier 4: lockdep

Deadlocks hide in rare interleavings. But the *possibility* of a deadlock
is visible in every run: if one thread ever takes B while holding A, and
another takes A while holding B, the program can deadlock. `LockDep`
records the order in which lock classes are taken (a graph with an edge
A -> B for "B taken while holding A") and reports a cycle the moment the
edge that closes it appears - long before the bad interleaving happens.
Linux has done this since 2006 ("lockdep"). Also report a thread that
takes a lock of a class it already holds.

## Testing and grading

```sh
cd labs/sync
cargo test                     # all of them
cargo test --test mutex        # one primitive
make run CPUS=4 CMD="synctest" # the same primitives on Niko OS threads and futexes
make grade LAB=sync
```

The host tests run every check in a thread with a time limit: a deadlock
or a lost wake-up shows up as "did not finish within N s". Many tests
hammer a primitive with many threads; a race that loses one update in a
million may need a few runs to show - run the tests several times.

## Questions to think about

1. On one CPU, why is a spinlock that never yields a disaster? Run
   `synctest spin_` with `CPUS=1` and with `SCHED=rr` - what happens?
2. The ticket lock is fair, the test-and-set lock is not. When is
   unfairness actually better for throughput?
3. Why does the mutex need state 2 ("locked, maybe waiters") - what goes
   wrong with only 0 and 1?
4. Your channel uses one mutex. Sketch a design that lets a producer and
   a consumer work at the same time.
5. Can lockdep report a deadlock that can never happen? Can it miss one
   (think about trylock, and about locks that are never taken in a test
   run)?
