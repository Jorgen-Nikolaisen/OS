//! Lab 1, tier 2: priority scheduling with aging.   cargo test --test priority

mod common;
use common::*;
use sched::priority::{Priority, AGING_US};
use sched::sim::Task;

#[test]
fn the_important_task_runs_first() {
    let tasks = vec![Task::cpu("low", 0, 50 * MS).nice(5), Task::cpu("high", 0, 50 * MS).nice(-5)];
    let r = run(&mut Priority::new(), 1, SEC, &tasks);
    assert_eq!(r.sequence(0)[0], 1);
    assert!(r.tasks[1].finish.unwrap() <= 60 * MS, "high finished at {:?}", r.tasks[1].finish);
}

#[test]
fn equal_priorities_take_turns() {
    let tasks = vec![Task::hog("A", 0).nice(3), Task::hog("B", 0).nice(3)];
    let r = run(&mut Priority::new(), 1, 100 * MS, &tasks);
    assert_eq!(slices_ms(&r, 0)[..4], [(0, 0, 20), (1, 20, 40), (0, 40, 60), (1, 60, 80)]);
}

#[test]
fn waking_important_task_preempts_within_a_tick() {
    let tasks = vec![Task::hog("hog", 0).nice(0), Task::interactive("io", 0, 2 * MS, 47 * MS, 15).nice(-5)];
    let r = run(&mut Priority::new(), 1, SEC, &tasks);
    assert!(r.tasks[1].max_latency <= 10 * MS, "latency {} us", r.tasks[1].max_latency);
}

#[test]
fn high_priority_hog_gets_almost_everything() {
    let tasks = vec![Task::hog("low", 0).nice(0), Task::hog("high", 0).nice(-10)];
    let r = run(&mut Priority::new(), 1, 2 * SEC, &tasks);
    assert!(r.share(1) > 0.90, "high-priority share {:.3}", r.share(1));
}

#[test]
fn aging_prevents_starvation() {
    // 10 levels apart: the low task waits ~10 aging periods, then runs.
    let tasks = vec![Task::hog("low", 0).nice(0), Task::hog("high", 0).nice(-10)];
    let r = run(&mut Priority::new(), 1, 2 * SEC, &tasks);
    let first = r.tasks[0].first_run.expect("the low-priority task starved");
    assert!(first <= 10 * AGING_US + 30 * MS, "low first ran at {} us", first);
    assert!(first >= 9 * AGING_US, "low ran too early ({} us): aging too fast?", first);
}

#[test]
fn aging_bound_for_the_extremes() {
    let tasks = vec![Task::hog("nice19", 0).nice(19), Task::hog("nice-20", 0).nice(-20)];
    let r = run(&mut Priority::new(), 1, 5 * SEC, &tasks);
    let first = r.tasks[0].first_run.expect("the nice 19 task starved");
    assert!(first <= 39 * AGING_US + 30 * MS, "first ran at {} us", first);
}

#[test]
fn contract_fuzz() {
    fuzz(&|_| Box::new(Priority::new()));
}
