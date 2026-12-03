//! Tier 2: the multi-level feedback queue (OSTEP chapter 8).
//!
//! MLFQ learns what kind of thread it is dealing with. Interactive threads
//! (short CPU bursts, then blocking) should stay at high priority and get
//! the CPU quickly; CPU-bound threads sink to low priority, where they get
//! longer time slices. The rules:
//!
//! 1. If Priority(A) > Priority(B), A runs (B doesn't).
//! 2. If Priority(A) = Priority(B), A and B run round-robin using the
//!    quantum (time slice) of their level.
//! 3. When a thread enters the system, it is placed at the highest priority
//!    (level 0).
//! 4. Once a thread uses up its time *allotment* at a given level
//!    (regardless of how many times it has given up the CPU), its priority
//!    is reduced (level + 1). The bottom level has no allotment.
//! 5. Every `boost_us`, move all threads to level 0 (priority boost).
//!
//! Precise rules (the tests check these):
//! * CPU time is measured in microseconds with `now`: from `pick_next` to
//!   each `tick`, and to `stopped`. When a thread's time at its level
//!   reaches `allotment_us[level]`, it moves one level down immediately and
//!   its time at the new level starts at 0. A thread that is demoted while
//!   running (in `tick`) is preempted.
//! * `tick` also preempts when the quantum of the thread's level
//!   (`quantum_ticks[level]` ticks since it was picked) is used up, or when
//!   a queued thread is at a better level than the running thread.
//! * Within a level, threads are served in FIFO order of enqueueing.
//! * The boost happens on the first `enqueue`, `pick_next` or `tick` call
//!   with `now >= next_boost` (first boost at `boost_us`, then every
//!   `boost_us`): every known thread goes to level 0 with zero time used;
//!   queued threads keep their relative order (better level first, then
//!   FIFO).
//! * `level_of(t)` reports a thread's current level (for the tests).

use crate::{CpuId, Scheduler, Stop, TaskId, TaskInfo, Time, MAX_CPUS, MAX_TASKS, TICK_US};
#[allow(unused_imports)]
use alloc::collections::VecDeque;
#[allow(unused_imports)]
use alloc::vec::Vec;

pub const MAX_LEVELS: usize = 8;

#[derive(Clone, Copy, Debug)]
pub struct MlfqConfig {
    pub levels: usize,
    /// Time slice per level, in ticks.
    pub quantum_ticks: [u32; MAX_LEVELS],
    /// CPU time a thread may use at each level before it is demoted.
    pub allotment_us: [Time; MAX_LEVELS],
    /// Priority boost period.
    pub boost_us: Time,
}

impl Default for MlfqConfig {
    fn default() -> Self {
        MlfqConfig {
            levels: 3,
            quantum_ticks: [1, 2, 4, 4, 4, 4, 4, 4],
            allotment_us: [2 * TICK_US, 4 * TICK_US, Time::MAX, Time::MAX, Time::MAX, Time::MAX, Time::MAX, Time::MAX],
            boost_us: 50 * TICK_US,
        }
    }
}

// BEGIN SOLUTION
#[derive(Clone, Copy, Default)]
struct PerTask {
    known: bool,
    level: usize,
    used_us: Time,
}

#[derive(Clone, Copy, Default)]
struct PerCpu {
    task: Option<TaskId>,
    last_charge: Time,
    slice_ticks: u32,
}
// END SOLUTION

pub struct Mlfq {
    cfg: MlfqConfig,
    // BEGIN SOLUTION
    queues: Vec<VecDeque<TaskId>>,
    tasks: Vec<PerTask>,
    cpus: [PerCpu; MAX_CPUS],
    next_boost: Time,
    // END SOLUTION
    // STUDENT: // TODO: your fields
}

impl Mlfq {
    pub fn new(cfg: MlfqConfig) -> Self {
        assert!(cfg.levels >= 1 && cfg.levels <= MAX_LEVELS);
        // BEGIN SOLUTION
        Mlfq {
            cfg,
            queues: (0..cfg.levels).map(|_| VecDeque::new()).collect(),
            tasks: alloc::vec![PerTask::default(); MAX_TASKS],
            cpus: [PerCpu::default(); MAX_CPUS],
            next_boost: cfg.boost_us,
        }
        // END SOLUTION
        // STUDENT: Mlfq { cfg }
    }

    /// The level (0 = highest) of a thread the scheduler knows about.
    pub fn level_of(&self, task: TaskId) -> Option<usize> {
        // BEGIN SOLUTION
        let t = self.tasks.get(task)?;
        if t.known {
            Some(t.level)
        } else {
            None
        }
        // END SOLUTION
        // STUDENT: let _ = task;
        // STUDENT: todo!("mlfq: level_of")
    }

    // BEGIN SOLUTION
    fn maybe_boost(&mut self, now: Time) {
        if now < self.next_boost {
            return;
        }
        while self.next_boost <= now {
            self.next_boost += self.cfg.boost_us;
        }
        let mut all: Vec<TaskId> = Vec::new();
        for q in self.queues.iter_mut() {
            all.extend(q.drain(..));
        }
        self.queues[0].extend(all);
        for t in self.tasks.iter_mut().filter(|t| t.known) {
            t.level = 0;
            t.used_us = 0;
        }
    }

    /// Charge the thread on `cpu` for the time since the last charge;
    /// returns true if it was demoted.
    fn charge(&mut self, cpu: CpuId, task: TaskId, now: Time) -> bool {
        let dt = now.saturating_sub(self.cpus[cpu].last_charge);
        self.cpus[cpu].last_charge = now;
        let levels = self.cfg.levels;
        let t = &mut self.tasks[task];
        t.used_us += dt;
        if t.level + 1 < levels && t.used_us >= self.cfg.allotment_us[t.level] {
            t.level += 1;
            t.used_us = 0;
            return true;
        }
        false
    }

    fn best_waiting_level(&self) -> Option<usize> {
        self.queues.iter().position(|q| !q.is_empty())
    }
    // END SOLUTION
}

impl Scheduler for Mlfq {
    fn name(&self) -> &'static str {
        "mlfq"
    }

    fn enqueue(&mut self, task: TaskId, info: TaskInfo, now: Time) {
        // BEGIN SOLUTION
        self.maybe_boost(now);
        if info.reason == crate::Enqueue::New || !self.tasks[task].known {
            self.tasks[task] = PerTask { known: true, level: 0, used_us: 0 };
        }
        let level = self.tasks[task].level;
        self.queues[level].push_back(task);
        // END SOLUTION
        // STUDENT: let _ = (task, info, now, MAX_TASKS);
        // STUDENT: todo!("mlfq: enqueue")
    }

    fn pick_next(&mut self, cpu: CpuId, now: Time) -> Option<TaskId> {
        // BEGIN SOLUTION
        self.maybe_boost(now);
        let level = self.best_waiting_level()?;
        let task = self.queues[level].pop_front()?;
        self.cpus[cpu] = PerCpu { task: Some(task), last_charge: now, slice_ticks: 0 };
        Some(task)
        // END SOLUTION
        // STUDENT: let _ = (cpu, now, MAX_CPUS);
        // STUDENT: todo!("mlfq: pick_next")
    }

    fn tick(&mut self, cpu: CpuId, task: TaskId, now: Time) -> bool {
        // BEGIN SOLUTION
        self.maybe_boost(now);
        if self.charge(cpu, task, now) {
            return true; // demoted: give up the CPU
        }
        self.cpus[cpu].slice_ticks += 1;
        let level = self.tasks[task].level;
        if self.cpus[cpu].slice_ticks >= self.cfg.quantum_ticks[level] {
            return true;
        }
        matches!(self.best_waiting_level(), Some(l) if l < level)
        // END SOLUTION
        // STUDENT: let _ = (cpu, task, now);
        // STUDENT: todo!("mlfq: tick")
    }

    fn stopped(&mut self, cpu: CpuId, task: TaskId, why: Stop, now: Time) {
        // BEGIN SOLUTION
        self.charge(cpu, task, now);
        self.cpus[cpu].task = None;
        if why == Stop::Exited {
            self.tasks[task] = PerTask::default();
        }
        // END SOLUTION
        // STUDENT: let _ = (cpu, task, why, now);
        // STUDENT: todo!("mlfq: stopped")
    }
}
