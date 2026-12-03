//! Tier 4: per-CPU run queues with load balancing.
//!
//! One shared queue is simple, but on a real multi-core machine it is a
//! scalability problem (every CPU fights over one lock and one cache line)
//! and it ignores *cache affinity*: a thread that ran on CPU 2 has its data
//! in CPU 2's cache, so it should preferably run there again (OSTEP ch. 10).
//!
//! This policy keeps one round-robin queue per CPU:
//!
//! * **placement** - a new thread goes to the least loaded CPU (load =
//!   queued threads + 1 if the CPU is running a thread; ties: lowest CPU
//!   id). A woken, preempted or yielding thread goes back to the CPU it
//!   last ran on (its cache is warm there);
//! * **pick** - `pick_next(cpu)` takes the front of that CPU's own queue;
//! * **work stealing** - if its queue is empty, the CPU steals the *back*
//!   of the longest queue of a CPU that is busy running a thread (ties:
//!   lowest CPU id), so no CPU idles while threads wait. (An idle CPU with
//!   a non-empty queue is about to run that work itself - stealing from it
//!   would only break affinity.)
//! * **time slices** - round robin, `QUANTUM_TICKS` ticks per slice.
//!
//! `migrations()` counts how often a thread was picked on a different CPU
//! than the one it ran on before; `queue_len(cpu)` is for the tests.

use crate::{CpuId, Enqueue, Scheduler, Stop, TaskId, TaskInfo, Time, MAX_CPUS, MAX_TASKS};
#[allow(unused_imports)]
use alloc::collections::VecDeque;
#[allow(unused_imports)]
use alloc::vec::Vec;

pub const QUANTUM_TICKS: u32 = 2;

pub struct PerCpu {
    ncpus: usize,
    // BEGIN SOLUTION
    queues: Vec<VecDeque<TaskId>>,
    running: [Option<TaskId>; MAX_CPUS],
    used: [u32; MAX_CPUS],
    last_cpu: Vec<Option<CpuId>>,
    migrations: u64,
    // END SOLUTION
    // STUDENT: // TODO: your fields
}

impl PerCpu {
    pub fn new(ncpus: usize) -> Self {
        let ncpus = ncpus.clamp(1, MAX_CPUS);
        // BEGIN SOLUTION
        PerCpu {
            ncpus,
            queues: (0..ncpus).map(|_| VecDeque::new()).collect(),
            running: [None; MAX_CPUS],
            used: [0; MAX_CPUS],
            last_cpu: alloc::vec![None; MAX_TASKS],
            migrations: 0,
        }
        // END SOLUTION
        // STUDENT: PerCpu { ncpus }
    }

    pub fn migrations(&self) -> u64 {
        // BEGIN SOLUTION
        self.migrations
        // END SOLUTION
        // STUDENT: todo!("percpu: migrations")
    }

    pub fn queue_len(&self, cpu: CpuId) -> usize {
        // BEGIN SOLUTION
        self.queues[cpu].len()
        // END SOLUTION
        // STUDENT: let _ = cpu;
        // STUDENT: todo!("percpu: queue_len")
    }

    // BEGIN SOLUTION
    fn load(&self, cpu: CpuId) -> usize {
        self.queues[cpu].len() + self.running[cpu].is_some() as usize
    }

    fn least_loaded(&self) -> CpuId {
        (0..self.ncpus).min_by_key(|&c| (self.load(c), c)).unwrap()
    }
    // END SOLUTION
}

impl Scheduler for PerCpu {
    fn name(&self) -> &'static str {
        "percpu"
    }

    fn enqueue(&mut self, task: TaskId, info: TaskInfo, _now: Time) {
        // BEGIN SOLUTION
        let target = match (info.reason, self.last_cpu[task]) {
            (Enqueue::New, _) | (_, None) => self.least_loaded(),
            (_, Some(last)) => last,
        };
        if info.reason == Enqueue::New {
            self.last_cpu[task] = None;
        }
        self.queues[target].push_back(task);
        // END SOLUTION
        // STUDENT: let _ = (task, info, Enqueue::New, MAX_TASKS);
        // STUDENT: todo!("percpu: enqueue")
    }

    fn pick_next(&mut self, cpu: CpuId, _now: Time) -> Option<TaskId> {
        // BEGIN SOLUTION
        let task = match self.queues[cpu].pop_front() {
            Some(t) => t,
            None => {
                let victim = (0..self.ncpus)
                    .filter(|&c| c != cpu && self.running[c].is_some() && !self.queues[c].is_empty())
                    .max_by_key(|&c| (self.queues[c].len(), core::cmp::Reverse(c)))?;
                self.queues[victim].pop_back()?
            }
        };
        if let Some(last) = self.last_cpu[task] {
            if last != cpu {
                self.migrations += 1;
            }
        }
        self.last_cpu[task] = Some(cpu);
        self.running[cpu] = Some(task);
        self.used[cpu] = 0;
        Some(task)
        // END SOLUTION
        // STUDENT: let _ = (cpu, MAX_CPUS);
        // STUDENT: todo!("percpu: pick_next")
    }

    fn tick(&mut self, cpu: CpuId, _task: TaskId, _now: Time) -> bool {
        // BEGIN SOLUTION
        self.used[cpu] += 1;
        self.used[cpu] >= QUANTUM_TICKS
        // END SOLUTION
        // STUDENT: let _ = (cpu, QUANTUM_TICKS);
        // STUDENT: todo!("percpu: tick")
    }

    fn stopped(&mut self, cpu: CpuId, task: TaskId, why: Stop, _now: Time) {
        // BEGIN SOLUTION
        self.running[cpu] = None;
        if why == Stop::Exited {
            self.last_cpu[task] = None;
        }
        // END SOLUTION
        // STUDENT: let _ = (cpu, task, why, Stop::Exited);
        // STUDENT: todo!("percpu: stopped")
    }
}
