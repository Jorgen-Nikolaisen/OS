//! Tier 4: a Completely Fair Scheduler (OSTEP chapter 9.7, Linux's CFS).
//!
//! CFS gives every thread a *virtual runtime*: CPU time, scaled by its
//! weight. A nice-0 thread's vruntime advances in real time; a heavier
//! (lower nice) thread's advances more slowly, so it may run longer before
//! it is "ahead". The scheduler always runs the thread with the smallest
//! vruntime, keeping all vruntimes close - which divides the CPU in
//! proportion to the weights.
//!
//! Rules (the tests check these):
//! * weights from `weights::weight(nice)`; for a thread that ran `d` µs,
//!   `vruntime += d * NICE_0_WEIGHT / weight` (charge at every `tick` and in
//!   `stopped`, using `now`);
//! * `pick_next` takes the queued thread with the smallest vruntime (ties:
//!   enqueued first);
//! * `min_vruntime` is a per-scheduler value that never decreases: after
//!   every change it becomes `max(min_vruntime, smallest vruntime among
//!   queued and running threads)`;
//! * a new thread starts at `min_vruntime`; a woken thread gets
//!   `max(its vruntime, min_vruntime - sched_latency_us / 2)` (a little
//!   credit for having slept, but not unlimited);
//! * `tick` preempts the running thread when it has run (since it was
//!   picked) at least its *ideal slice*
//!   `max(sched_latency_us * weight / total_weight, min_granularity_us)`,
//!   where `total_weight` sums the weights of all queued and running
//!   threads; or when it has run at least `min_granularity_us` and the
//!   smallest queued vruntime is more than `min_granularity_us` behind its
//!   own (so a thread that just woke up gets the CPU quickly).
//! * `vruntime_of(t)` / `min_vruntime()` report state (for the tests).

use crate::weights::{weight, NICE_0_WEIGHT};
use crate::{CpuId, Enqueue, Scheduler, Stop, TaskId, TaskInfo, Time, MAX_CPUS, MAX_TASKS, TICK_US};
#[allow(unused_imports)]
use alloc::collections::BTreeMap;
#[allow(unused_imports)]
use alloc::vec::Vec;

#[derive(Clone, Copy, Debug)]
pub struct CfsConfig {
    /// Every runnable thread should run once within this period.
    pub sched_latency_us: Time,
    /// ...but never be preempted after less than this.
    pub min_granularity_us: Time,
}

impl Default for CfsConfig {
    fn default() -> Self {
        CfsConfig { sched_latency_us: 6 * TICK_US, min_granularity_us: TICK_US }
    }
}

// BEGIN SOLUTION
#[derive(Clone, Copy, Default)]
struct Entity {
    vruntime: u64,
    weight: u64,
}

#[derive(Clone, Copy, Default)]
struct Running {
    task: Option<TaskId>,
    picked_at: Time,
    last_charge: Time,
}
// END SOLUTION

pub struct Cfs {
    cfg: CfsConfig,
    // BEGIN SOLUTION
    ent: Vec<Entity>,
    /// queued threads ordered by (vruntime, seq)
    tree: BTreeMap<(u64, u64), TaskId>,
    seq: u64,
    min_vruntime: u64,
    running: [Running; MAX_CPUS],
    // END SOLUTION
    // STUDENT: // TODO: your fields (a BTreeMap ordered by vruntime works well)
}

impl Cfs {
    pub fn new(cfg: CfsConfig) -> Self {
        // BEGIN SOLUTION
        Cfs {
            cfg,
            ent: alloc::vec![Entity { vruntime: 0, weight: NICE_0_WEIGHT }; MAX_TASKS],
            tree: BTreeMap::new(),
            seq: 0,
            min_vruntime: 0,
            running: [Running::default(); MAX_CPUS],
        }
        // END SOLUTION
        // STUDENT: Cfs { cfg }
    }

    pub fn vruntime_of(&self, task: TaskId) -> u64 {
        // BEGIN SOLUTION
        self.ent[task].vruntime
        // END SOLUTION
        // STUDENT: let _ = task;
        // STUDENT: todo!("cfs: vruntime_of")
    }

    pub fn min_vruntime(&self) -> u64 {
        // BEGIN SOLUTION
        self.min_vruntime
        // END SOLUTION
        // STUDENT: todo!("cfs: min_vruntime")
    }

    // BEGIN SOLUTION
    fn charge(&mut self, cpu: CpuId, task: TaskId, now: Time) {
        let d = now.saturating_sub(self.running[cpu].last_charge);
        self.running[cpu].last_charge = now;
        let e = &mut self.ent[task];
        e.vruntime += d * NICE_0_WEIGHT / e.weight;
    }

    fn update_min(&mut self) {
        let queued = self.tree.keys().next().map(|(v, _)| *v);
        let running = self.running.iter().filter_map(|r| r.task).map(|t| self.ent[t].vruntime).min();
        let smallest = match (queued, running) {
            (Some(a), Some(b)) => Some(a.min(b)),
            (a, b) => a.or(b),
        };
        if let Some(s) = smallest {
            self.min_vruntime = self.min_vruntime.max(s);
        }
    }

    fn total_weight(&self) -> u64 {
        let q: u64 = self.tree.values().map(|t| self.ent[*t].weight).sum();
        let r: u64 = self.running.iter().filter_map(|r| r.task).map(|t| self.ent[t].weight).sum();
        q + r
    }
    // END SOLUTION
}

impl Scheduler for Cfs {
    fn name(&self) -> &'static str {
        "cfs"
    }

    fn enqueue(&mut self, task: TaskId, info: TaskInfo, _now: Time) {
        // BEGIN SOLUTION
        self.ent[task].weight = weight(info.nice);
        match info.reason {
            Enqueue::New => self.ent[task].vruntime = self.min_vruntime,
            Enqueue::Woken => {
                let floor = self.min_vruntime.saturating_sub(self.cfg.sched_latency_us / 2);
                let e = &mut self.ent[task];
                e.vruntime = e.vruntime.max(floor);
            }
            Enqueue::Preempted | Enqueue::Yielded => {}
        }
        self.seq += 1;
        self.tree.insert((self.ent[task].vruntime, self.seq), task);
        self.update_min();
        // END SOLUTION
        // STUDENT: let _ = (task, info, weight(0), Enqueue::New);
        // STUDENT: todo!("cfs: enqueue")
    }

    fn pick_next(&mut self, cpu: CpuId, now: Time) -> Option<TaskId> {
        // BEGIN SOLUTION
        let (&key, &task) = self.tree.iter().next()?;
        self.tree.remove(&key);
        self.running[cpu] = Running { task: Some(task), picked_at: now, last_charge: now };
        self.update_min();
        Some(task)
        // END SOLUTION
        // STUDENT: let _ = (cpu, now, MAX_CPUS, MAX_TASKS);
        // STUDENT: todo!("cfs: pick_next")
    }

    fn tick(&mut self, cpu: CpuId, task: TaskId, now: Time) -> bool {
        // BEGIN SOLUTION
        self.charge(cpu, task, now);
        self.update_min();
        let w = self.ent[task].weight;
        let total = self.total_weight().max(w);
        let ideal = (self.cfg.sched_latency_us * w / total).max(self.cfg.min_granularity_us);
        let ran = now.saturating_sub(self.running[cpu].picked_at);
        if ran >= ideal {
            return true;
        }
        if ran < self.cfg.min_granularity_us {
            return false;
        }
        match self.tree.keys().next() {
            Some(&(left, _)) => {
                let mine = self.ent[task].vruntime;
                mine > left && mine - left > self.cfg.min_granularity_us
            }
            None => false,
        }
        // END SOLUTION
        // STUDENT: let _ = (cpu, task, now, NICE_0_WEIGHT);
        // STUDENT: todo!("cfs: tick")
    }

    fn stopped(&mut self, cpu: CpuId, task: TaskId, _why: Stop, now: Time) {
        // BEGIN SOLUTION
        self.charge(cpu, task, now);
        self.running[cpu].task = None;
        self.update_min();
        // END SOLUTION
        // STUDENT: let _ = (cpu, task, now);
        // STUDENT: todo!("cfs: stopped")
    }
}
