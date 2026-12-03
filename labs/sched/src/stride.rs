//! Tier 3: stride scheduling (OSTEP chapter 9).
//!
//! The deterministic cousin of lottery scheduling. Each thread has a
//! *stride* inversely proportional to its tickets (`STRIDE1 / tickets`) and
//! a *pass* value. The scheduler always runs the thread with the lowest
//! pass; each tick it runs, its pass grows by its stride. Threads with many
//! tickets have small strides, so they get picked more often - exactly in
//! proportion to their tickets, without any randomness.
//!
//! Rules:
//! * `stride = STRIDE1 / weights::tickets(nice)` (integer division);
//! * `pick_next` picks the queued thread with the smallest pass; ties go to
//!   the thread enqueued first;
//! * every `tick` adds the running thread's stride to its pass and
//!   preempts (the quantum is one tick);
//! * a new thread starts with pass = the smallest pass among all threads
//!   currently queued or running (0 if there are none);
//! * a thread that wakes up gets pass = max(its old pass, that same
//!   minimum), so sleeping does not let it build up credit;
//! * preempted and yielding threads keep their pass.
//! * `pass_of(t)` reports a thread's pass (for the tests).

use crate::weights::tickets;
use crate::{CpuId, Enqueue, Scheduler, Stop, TaskId, TaskInfo, Time, MAX_CPUS, MAX_TASKS};
#[allow(unused_imports)]
use alloc::vec::Vec;

pub const STRIDE1: u64 = 1 << 20;

pub struct Stride {
    // BEGIN SOLUTION
    pass: Vec<u64>,
    stride: Vec<u64>,
    /// (task, sequence number) of queued threads
    queue: Vec<(TaskId, u64)>,
    seq: u64,
    running: [Option<TaskId>; MAX_CPUS],
    // END SOLUTION
    // STUDENT: // TODO: your fields
}

impl Stride {
    pub fn new() -> Self {
        // BEGIN SOLUTION
        Stride {
            pass: alloc::vec![0; MAX_TASKS],
            stride: alloc::vec![STRIDE1 / 1024; MAX_TASKS],
            queue: Vec::new(),
            seq: 0,
            running: [None; MAX_CPUS],
        }
        // END SOLUTION
        // STUDENT: Stride {}
    }

    /// Current pass value of `task`.
    pub fn pass_of(&self, task: TaskId) -> u64 {
        // BEGIN SOLUTION
        self.pass[task]
        // END SOLUTION
        // STUDENT: let _ = task;
        // STUDENT: todo!("stride: pass_of")
    }

    // BEGIN SOLUTION
    fn min_pass(&self) -> Option<u64> {
        let q = self.queue.iter().map(|(t, _)| self.pass[*t]);
        let r = self.running.iter().flatten().map(|t| self.pass[*t]);
        q.chain(r).min()
    }
    // END SOLUTION
}

impl Default for Stride {
    fn default() -> Self {
        Self::new()
    }
}

impl Scheduler for Stride {
    fn name(&self) -> &'static str {
        "stride"
    }

    fn enqueue(&mut self, task: TaskId, info: TaskInfo, _now: Time) {
        // BEGIN SOLUTION
        self.stride[task] = STRIDE1 / tickets(info.nice);
        match info.reason {
            Enqueue::New => self.pass[task] = self.min_pass().unwrap_or(0),
            Enqueue::Woken => {
                if let Some(m) = self.min_pass() {
                    self.pass[task] = self.pass[task].max(m);
                }
            }
            Enqueue::Preempted | Enqueue::Yielded => {}
        }
        self.seq += 1;
        self.queue.push((task, self.seq));
        // END SOLUTION
        // STUDENT: let _ = (task, info, tickets(0), Enqueue::New);
        // STUDENT: todo!("stride: enqueue")
    }

    fn pick_next(&mut self, cpu: CpuId, _now: Time) -> Option<TaskId> {
        // BEGIN SOLUTION
        let i = self
            .queue
            .iter()
            .enumerate()
            .min_by_key(|(_, (t, seq))| (self.pass[*t], *seq))
            .map(|(i, _)| i)?;
        let (t, _) = self.queue.remove(i);
        self.running[cpu] = Some(t);
        Some(t)
        // END SOLUTION
        // STUDENT: let _ = (cpu, MAX_CPUS, MAX_TASKS);
        // STUDENT: todo!("stride: pick_next")
    }

    fn tick(&mut self, _cpu: CpuId, task: TaskId, _now: Time) -> bool {
        // BEGIN SOLUTION
        self.pass[task] += self.stride[task];
        true
        // END SOLUTION
        // STUDENT: let _ = task;
        // STUDENT: todo!("stride: tick")
    }

    fn stopped(&mut self, cpu: CpuId, _task: TaskId, _why: Stop, _now: Time) {
        // BEGIN SOLUTION
        self.running[cpu] = None;
        // END SOLUTION
        // STUDENT: let _ = cpu;
    }
}
