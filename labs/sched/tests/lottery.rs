//! Lab 1, tier 3: lottery scheduling.   cargo test --test lottery

mod common;
use common::*;
use sched::lottery::Lottery;
use sched::sim::Task;
use sched::weights::tickets;

#[test]
fn shares_follow_tickets() {
    let tasks = vec![Task::hog("A", 0).nice(0), Task::hog("B", 0).nice(-5)];
    let r = run_conserving(&mut Lottery::new(42), 1, 20 * SEC, &tasks);
    let expect = tickets(-5) as f64 / (tickets(0) + tickets(-5)) as f64;
    assert_close(r.share(1), expect, 0.03, "share of the nice -5 task");
}

#[test]
fn three_way_split() {
    let tasks = vec![Task::hog("A", 0).nice(0), Task::hog("B", 0).nice(0), Task::hog("C", 0).nice(-3)];
    let r = run(&mut Lottery::new(7), 1, 20 * SEC, &tasks);
    let total = (2 * tickets(0) + tickets(-3)) as f64;
    assert_close(r.share(0), tickets(0) as f64 / total, 0.03, "A");
    assert_close(r.share(2), tickets(-3) as f64 / total, 0.03, "C");
}

#[test]
fn same_seed_same_schedule() {
    let tasks = vec![Task::hog("A", 0), Task::hog("B", 0).nice(2), Task::hog("C", 0).nice(-2)];
    let a = run(&mut Lottery::new(99), 1, SEC, &tasks);
    let b = run(&mut Lottery::new(99), 1, SEC, &tasks);
    assert_eq!(a.trace, b.trace);
}

#[test]
fn quantum_is_one_tick() {
    let tasks = vec![Task::hog("A", 0), Task::hog("B", 0)];
    let r = run(&mut Lottery::new(1), 1, SEC, &tasks);
    assert!(r.trace.iter().all(|s| s.end - s.start <= 10 * MS || s.task == r.trace[0].task));
    assert!(r.tasks[0].dispatches + r.tasks[1].dispatches > 20, "a new lottery every tick");
}

#[test]
fn even_a_poor_task_eventually_wins() {
    let tasks = vec![Task::hog("rich", 0).nice(-20), Task::hog("poor", 0).nice(19)];
    let r = run(&mut Lottery::new(3), 1, 60 * SEC, &tasks);
    assert!(r.tasks[1].cpu_time > 0, "the poor task never won");
}

#[test]
fn contract_fuzz() {
    fuzz(&|_| Box::new(Lottery::new(5)));
}
