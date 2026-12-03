//! Lab 1, tier 1: round robin.   cargo test --test rr

mod common;
use common::*;
use sched::rr::RoundRobin;
use sched::sim::{Step, Task};

#[test]
fn takes_turns_with_quantum_2() {
    let tasks = vec![Task::hog("A", 0), Task::hog("B", 0), Task::hog("C", 0)];
    let r = run_conserving(&mut RoundRobin::new(2), 1, 130 * MS, &tasks);
    assert_eq!(
        slices_ms(&r, 0),
        vec![(0, 0, 20), (1, 20, 40), (2, 40, 60), (0, 60, 80), (1, 80, 100), (2, 100, 120), (0, 120, 130)]
    );
}

#[test]
fn quantum_of_one_tick() {
    let tasks = vec![Task::hog("A", 0), Task::hog("B", 0)];
    let r = run(&mut RoundRobin::new(1), 1, 50 * MS, &tasks);
    assert_eq!(slices_ms(&r, 0), vec![(0, 0, 10), (1, 10, 20), (0, 20, 30), (1, 30, 40), (0, 40, 50)]);
}

#[test]
fn newcomers_join_the_back_of_the_queue() {
    let tasks = vec![Task::hog("A", 0), Task::hog("B", 0), Task::hog("C", 25 * MS)];
    let r = run(&mut RoundRobin::new(2), 1, 100 * MS, &tasks);
    // at 25 ms B runs and A waits; C queues behind A
    assert_eq!(r.sequence(0)[..5], [0, 1, 0, 2, 1]);
}

#[test]
fn a_task_that_blocks_gives_up_the_rest_of_its_slice() {
    let tasks = vec![
        Task::new("io", 0, vec![Step::Run(3 * MS), Step::Sleep(100 * MS), Step::Run(3 * MS)]),
        Task::hog("B", 0),
    ];
    let r = run(&mut RoundRobin::new(2), 1, 200 * MS, &tasks);
    assert_eq!(slices_ms(&r, 0)[..2], [(0, 0, 3), (1, 3, 20)]);
}

#[test]
fn response_time_beats_fifo() {
    let tasks = vec![Task::cpu("long", 0, 500 * MS), Task::cpu("s1", 1, 5 * MS), Task::cpu("s2", 2, 5 * MS)];
    let r = run(&mut RoundRobin::new(2), 1, SEC, &tasks);
    assert!(r.tasks[1].response().unwrap() <= 20 * MS);
    assert!(r.tasks[2].response().unwrap() <= 30 * MS);
}

#[test]
fn interactive_task_waits_at_most_a_quantum() {
    let tasks = vec![Task::hog("hog", 0), Task::interactive("io", 0, MS, 25 * MS, 20)];
    let r = run(&mut RoundRobin::new(2), 1, SEC, &tasks);
    assert!(r.tasks[1].max_latency <= 20 * MS, "latency {} us", r.tasks[1].max_latency);
}

#[test]
fn three_hogs_on_two_cpus_share_fairly() {
    let tasks = vec![Task::hog("A", 0), Task::hog("B", 0), Task::hog("C", 0)];
    let r = run_conserving(&mut RoundRobin::new(2), 2, 3 * SEC, &tasks);
    for t in 0..3 {
        assert_close(r.share(t), 1.0 / 3.0, 0.04, &format!("share of task {}", t));
    }
}

#[test]
fn contract_fuzz() {
    fuzz(&|_| Box::new(RoundRobin::new(2)));
}
