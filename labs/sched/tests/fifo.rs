//! The given FIFO policy (sanity checks for the simulator and the tests).

mod common;
use common::*;
use sched::fifo::Fifo;
use sched::sim::Task;

#[test]
fn runs_to_completion_in_arrival_order() {
    let tasks = vec![Task::cpu("A", 0, 30 * MS), Task::cpu("B", 0, 20 * MS), Task::cpu("C", 5 * MS, 10 * MS)];
    let r = run_conserving(&mut Fifo::new(), 1, SEC, &tasks);
    assert_eq!(slices_ms(&r, 0), vec![(0, 0, 30), (1, 30, 50), (2, 50, 60)]);
    assert_eq!(r.tasks[2].turnaround(), Some(55 * MS));
}

#[test]
fn convoy_effect() {
    // short jobs stuck behind a long one: their response times are awful
    let tasks = vec![Task::cpu("long", 0, 500 * MS), Task::cpu("s1", 1, 5 * MS), Task::cpu("s2", 2, 5 * MS)];
    let r = run(&mut Fifo::new(), 1, SEC, &tasks);
    assert!(r.tasks[1].response().unwrap() >= 499 * MS);
}

#[test]
fn contract_fuzz() {
    fuzz(&|_| Box::new(Fifo::new()));
}
