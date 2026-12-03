//! Tier 3: lottery scheduling (OSTEP chapter 9).
//!
//! Every thread holds tickets (`weights::tickets(nice)`: 1024 for nice 0).
//! At each decision the scheduler draws a random winning ticket; the thread
//! holding it runs for one quantum. Over time each thread gets a share of
//! the CPU proportional to its tickets - probabilistically.
//!
//! Rules:
//! * queued threads are kept in a list in enqueue order;
//! * `pick_next`: `r = rng.below(total tickets of queued threads)`; walk the
//!   list summing tickets; the winner is the first thread whose running sum
//!   exceeds `r`; remove it from the list;
//! * `tick`: preempt after `QUANTUM_TICKS` ticks;
//! * tickets are read from `info.nice` at every enqueue.

use crate::rand::Rng;
use crate::weights::tickets;
use crate::{CpuId, Scheduler, TaskId, TaskInfo, Time, MAX_CPUS};
#[allow(unused_imports)]
use alloc::vec::Vec;

pub const QUANTUM_TICKS: u32 = 1;

pub struct Lottery {
    rng: Rng,
    // BEGIN SOLUTION
    queue: Vec<(TaskId, u64)>,
    used: [u32; MAX_CPUS],
    // END SOLUTION
    // STUDENT: // TODO: your fields
}

impl Lottery {
    pub fn new(seed: u64) -> Self {
        // BEGIN SOLUTION
        Lottery { rng: Rng::new(seed), queue: Vec::new(), used: [0; MAX_CPUS] }
        // END SOLUTION
        // STUDENT: Lottery { rng: Rng::new(seed) }
    }
}

impl Scheduler for Lottery {
    fn name(&self) -> &'static str {
        "lottery"
    }

    fn enqueue(&mut self, task: TaskId, info: TaskInfo, _now: Time) {
        // BEGIN SOLUTION
        self.queue.push((task, tickets(info.nice)));
        // END SOLUTION
        // STUDENT: let _ = (task, info, tickets(0));
        // STUDENT: todo!("lottery: enqueue")
    }

    fn pick_next(&mut self, cpu: CpuId, _now: Time) -> Option<TaskId> {
        // BEGIN SOLUTION
        let total: u64 = self.queue.iter().map(|(_, t)| t).sum();
        if total == 0 {
            return None;
        }
        let winner = self.rng.below(total);
        let mut sum = 0;
        let idx = self
            .queue
            .iter()
            .position(|(_, t)| {
                sum += t;
                sum > winner
            })
            .unwrap();
        self.used[cpu] = 0;
        Some(self.queue.remove(idx).0)
        // END SOLUTION
        // STUDENT: let _ = (cpu, MAX_CPUS, self.rng.next_u64());
        // STUDENT: todo!("lottery: pick_next")
    }

    fn tick(&mut self, cpu: CpuId, _task: TaskId, _now: Time) -> bool {
        // BEGIN SOLUTION
        self.used[cpu] += 1;
        self.used[cpu] >= QUANTUM_TICKS
        // END SOLUTION
        // STUDENT: let _ = (cpu, QUANTUM_TICKS);
        // STUDENT: todo!("lottery: tick")
    }
}
