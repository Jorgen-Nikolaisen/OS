//! First-in, first-out scheduling (given - read it as an example).
//!
//! Threads run in the order they became runnable, and a running thread is
//! never preempted: it keeps its CPU until it blocks, yields or exits. Simple
//! and fair in a way, but one CPU-bound thread can starve everybody else on
//! its CPU (the "convoy effect", OSTEP chapter 7).

use crate::{CpuId, Scheduler, TaskId, TaskInfo, Time};
use alloc::collections::VecDeque;

pub struct Fifo {
    queue: VecDeque<TaskId>,
}

impl Fifo {
    pub fn new() -> Self {
        Fifo { queue: VecDeque::new() }
    }
}

impl Default for Fifo {
    fn default() -> Self {
        Self::new()
    }
}

impl Scheduler for Fifo {
    fn name(&self) -> &'static str {
        "fifo"
    }

    fn enqueue(&mut self, task: TaskId, _info: TaskInfo, _now: Time) {
        self.queue.push_back(task);
    }

    fn pick_next(&mut self, _cpu: CpuId, _now: Time) -> Option<TaskId> {
        self.queue.pop_front()
    }

    // tick(): the default returns false - FIFO never preempts.
}
