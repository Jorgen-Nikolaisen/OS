//! Tier 2: priority scheduling with aging.
//!
//! Every thread has a priority: its nice value (-20 is the most important,
//! 19 the least). The scheduler always runs the most important runnable
//! thread; threads of equal priority take turns (round robin).
//!
//! Pure priority scheduling *starves* unimportant threads while important
//! ones are busy. **Aging** fixes that: while a thread waits in the queue,
//! its *effective* priority improves by one level for every `AGING_US` it
//! has waited (but never beyond -20). Once it is picked, it starts over at
//! its own nice value.
//!
//! Rules (the tests check exactly these):
//! * effective priority of a queued thread =
//!   `max(-20, nice - (now - time it was enqueued) / AGING_US)`;
//! * `pick_next` picks the queued thread with the lowest effective
//!   priority; ties go to the thread that was enqueued first;
//! * `tick` returns true when the running thread has had `QUANTUM_TICKS`
//!   ticks, or when a queued thread has a strictly better effective
//!   priority than the running thread's nice value.

use crate::{CpuId, Scheduler, TaskId, TaskInfo, Time, MAX_CPUS};
#[allow(unused_imports)]
use alloc::vec::Vec;

/// Waiting this long improves a thread's effective priority by one level.
pub const AGING_US: Time = 100_000;
/// Time slice among threads of equal priority.
pub const QUANTUM_TICKS: u32 = 2;

// BEGIN SOLUTION
#[derive(Clone, Copy)]
struct Waiting {
    task: TaskId,
    nice: i32,
    since: Time,
    seq: u64,
}
// END SOLUTION

pub struct Priority {
    // BEGIN SOLUTION
    queue: Vec<Waiting>,
    seq: u64,
    running_nice: [i32; MAX_CPUS],
    used: [u32; MAX_CPUS],
    // END SOLUTION
    // STUDENT: // TODO: your fields
}

impl Priority {
    pub fn new() -> Self {
        // BEGIN SOLUTION
        Priority { queue: Vec::new(), seq: 0, running_nice: [0; MAX_CPUS], used: [0; MAX_CPUS] }
        // END SOLUTION
        // STUDENT: Priority {}
    }

    // BEGIN SOLUTION
    fn effective(w: &Waiting, now: Time) -> i32 {
        let boost = (now.saturating_sub(w.since) / AGING_US) as i32;
        (w.nice - boost).max(-20)
    }

    fn best(&self, now: Time) -> Option<usize> {
        self.queue
            .iter()
            .enumerate()
            .min_by_key(|(_, w)| (Self::effective(w, now), w.seq))
            .map(|(i, _)| i)
    }
    // END SOLUTION
}

impl Default for Priority {
    fn default() -> Self {
        Self::new()
    }
}

impl Scheduler for Priority {
    fn name(&self) -> &'static str {
        "prio"
    }

    fn enqueue(&mut self, task: TaskId, info: TaskInfo, now: Time) {
        // BEGIN SOLUTION
        self.seq += 1;
        self.queue.push(Waiting { task, nice: info.nice, since: now, seq: self.seq });
        // END SOLUTION
        // STUDENT: let _ = (task, info, now);
        // STUDENT: todo!("prio: enqueue")
    }

    fn pick_next(&mut self, cpu: CpuId, now: Time) -> Option<TaskId> {
        // BEGIN SOLUTION
        let i = self.best(now)?;
        let w = self.queue.remove(i);
        self.running_nice[cpu] = w.nice;
        self.used[cpu] = 0;
        Some(w.task)
        // END SOLUTION
        // STUDENT: let _ = (cpu, now, MAX_CPUS);
        // STUDENT: todo!("prio: pick_next")
    }

    fn tick(&mut self, cpu: CpuId, _task: TaskId, now: Time) -> bool {
        // BEGIN SOLUTION
        self.used[cpu] += 1;
        if self.used[cpu] >= QUANTUM_TICKS {
            return true;
        }
        let mine = self.running_nice[cpu];
        self.queue.iter().any(|w| Self::effective(w, now) < mine)
        // END SOLUTION
        // STUDENT: let _ = (cpu, now, AGING_US, QUANTUM_TICKS);
        // STUDENT: todo!("prio: tick")
    }
}
