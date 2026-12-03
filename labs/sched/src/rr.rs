//! Tier 1: round-robin scheduling.
//!
//! Like FIFO, runnable threads wait in one queue in arrival order. But a
//! running thread may only keep the CPU for one *quantum* (`quantum` timer
//! ticks); then it is preempted and goes to the back of the queue.
//!
//! Rules (the tests check exactly these):
//! * `enqueue` appends to the back of the queue, whatever the reason;
//! * `pick_next` takes the front of the queue;
//! * `tick` counts the ticks the thread on that CPU has received since it
//!   was picked, and returns true once it has had `quantum` ticks.
//!
//! Each CPU needs its own tick counter: several threads can run at once on
//! a multi-core machine.
//!
//! Remember the kernel half of tier 1: preemption in `sched_tick`
//! (kernel/src/task/mod.rs).

use crate::{CpuId, Scheduler, TaskId, TaskInfo, Time, MAX_CPUS};
#[allow(unused_imports)]
use alloc::collections::VecDeque;

/// Default quantum: 2 ticks = 20 ms.
pub const DEFAULT_QUANTUM_TICKS: u32 = 2;

pub struct RoundRobin {
    quantum: u32,
    // BEGIN SOLUTION
    queue: VecDeque<TaskId>,
    used: [u32; MAX_CPUS],
    // END SOLUTION
    // STUDENT: // TODO: your fields
}

impl RoundRobin {
    pub fn new(quantum: u32) -> Self {
        assert!(quantum > 0);
        // BEGIN SOLUTION
        RoundRobin { quantum, queue: VecDeque::new(), used: [0; MAX_CPUS] }
        // END SOLUTION
        // STUDENT: RoundRobin { quantum }
    }
}

impl Scheduler for RoundRobin {
    fn name(&self) -> &'static str {
        "rr"
    }

    fn enqueue(&mut self, task: TaskId, _info: TaskInfo, _now: Time) {
        // BEGIN SOLUTION
        self.queue.push_back(task);
        // END SOLUTION
        // STUDENT: let _ = task;
        // STUDENT: todo!("rr: enqueue")
    }

    fn pick_next(&mut self, cpu: CpuId, _now: Time) -> Option<TaskId> {
        // BEGIN SOLUTION
        let t = self.queue.pop_front()?;
        self.used[cpu] = 0;
        Some(t)
        // END SOLUTION
        // STUDENT: let _ = (cpu, MAX_CPUS, self.quantum);
        // STUDENT: todo!("rr: pick_next")
    }

    fn tick(&mut self, cpu: CpuId, _task: TaskId, _now: Time) -> bool {
        // BEGIN SOLUTION
        self.used[cpu] += 1;
        self.used[cpu] >= self.quantum
        // END SOLUTION
        // STUDENT: let _ = cpu;
        // STUDENT: todo!("rr: tick")
    }
}
