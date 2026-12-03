//! Helpers for the scheduler tests.
#![allow(dead_code)]

use sched::rand::Rng;
use sched::sim::{simulate, Config, SimResult, Step, Task};
use sched::{Scheduler, Time, TICK_US};

pub const MS: Time = 1000;
pub const SEC: Time = 1_000_000;

/// Simulate and insist that the policy kept its side of the contract.
pub fn run(policy: &mut dyn Scheduler, cpus: usize, until: Time, tasks: &[Task]) -> SimResult {
    let r = simulate(policy, &Config::new(cpus, until), tasks);
    assert!(r.violations.is_empty(), "policy broke the contract:\n{}", r.violations.join("\n"));
    r
}

/// Like `run`, and also require that no CPU idled while work was waiting.
pub fn run_conserving(policy: &mut dyn Scheduler, cpus: usize, until: Time, tasks: &[Task]) -> SimResult {
    let r = run(policy, cpus, until, tasks);
    assert_eq!(r.idle_while_runnable, 0, "a CPU was idle while tasks were waiting:\n{}", r.gantt());
    r
}

/// The (task, start, end) slices on `cpu`, in ms.
pub fn slices_ms(r: &SimResult, cpu: usize) -> Vec<(usize, Time, Time)> {
    r.trace.iter().filter(|s| s.cpu == cpu).map(|s| (s.task, s.start / MS, s.end / MS)).collect()
}

pub fn assert_close(actual: f64, expected: f64, tol: f64, what: &str) {
    assert!(
        (actual - expected).abs() <= tol,
        "{}: got {:.3}, expected {:.3} +- {:.3}",
        what,
        actual,
        expected,
        tol
    );
}

/// A random but reproducible workload.
pub fn random_workload(seed: u64, n: usize) -> Vec<Task> {
    let mut rng = Rng::new(seed);
    (0..n)
        .map(|i| {
            let mut script = Vec::new();
            for _ in 0..(1 + rng.below(6)) {
                script.push(Step::Run(1 + rng.below(40 * MS)));
                match rng.below(4) {
                    0 => script.push(Step::Yield),
                    1 | 2 => script.push(Step::Sleep(1 + rng.below(30 * MS))),
                    _ => {}
                }
            }
            let nice = rng.below(40) as i32 - 20;
            Task::new(&format!("t{}", i), rng.below(100 * MS), script).nice(nice)
        })
        .collect()
}

/// Run many random workloads on 1..=4 CPUs: the policy must never break
/// the contract, never leave a CPU idle while work waits, and every task
/// must finish.
pub fn fuzz(make: &dyn Fn(usize) -> Box<dyn Scheduler>) {
    for seed in 1..40u64 {
        let cpus = 1 + (seed % 4) as usize;
        let tasks = random_workload(seed, 3 + (seed % 9) as usize);
        let mut p = make(cpus);
        let r = run_conserving(&mut *p, cpus, 60 * SEC, &tasks);
        for (i, t) in r.tasks.iter().enumerate() {
            assert!(t.finish.is_some(), "seed {}: task {} never finished\n{}", seed, i, r.gantt());
        }
    }
}

pub fn ticks(n: u64) -> Time {
    n * TICK_US
}
