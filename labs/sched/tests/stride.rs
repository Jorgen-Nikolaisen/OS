//! Lab 1, tier 3: stride scheduling.   cargo test --test stride

mod common;
use common::*;
use sched::sim::{Step, Task};
use sched::stride::{Stride, STRIDE1};
use sched::weights::tickets;

#[test]
fn equal_tickets_alternate() {
    let tasks = vec![Task::hog("A", 0), Task::hog("B", 0)];
    let r = run(&mut Stride::new(), 1, 60 * MS, &tasks);
    assert_eq!(r.sequence(0), vec![0, 1, 0, 1, 0, 1]);
}

#[test]
fn exact_proportional_share() {
    let tasks = vec![Task::hog("A", 0).nice(0), Task::hog("B", 0).nice(-5)];
    let r = run_conserving(&mut Stride::new(), 1, 4 * SEC, &tasks);
    let ticks_total = 400.0;
    let expect_b = ticks_total * tickets(-5) as f64 / (tickets(0) + tickets(-5)) as f64;
    let got_b = (r.tasks[1].cpu_time / (10 * MS)) as f64;
    assert!((got_b - expect_b).abs() <= 2.0, "B got {} ticks, expected {:.1} (+-2)", got_b, expect_b);
}

#[test]
fn pass_advances_by_stride() {
    let tasks = vec![Task::hog("A", 0).nice(0)];
    let mut s = Stride::new();
    let _ = run(&mut s, 1, 100 * MS, &tasks);
    // 10 ticks at stride STRIDE1 / 1024
    assert_eq!(s.pass_of(0), 10 * (STRIDE1 / tickets(0)));
}

#[test]
fn newcomer_does_not_monopolise() {
    // A runs alone for a second; B arrives with pass = A's pass, so they
    // alternate instead of B running for a whole second.
    let tasks = vec![Task::hog("A", 0), Task::hog("B", SEC)];
    let r = run(&mut Stride::new(), 1, SEC + 200 * MS, &tasks);
    let a = r.cpu_time_between(0, SEC, SEC + 200 * MS);
    let b = r.cpu_time_between(1, SEC, SEC + 200 * MS);
    assert!(a >= 90 * MS && b >= 90 * MS, "after B arrived: A {} ms, B {} ms", a / MS, b / MS);
}

#[test]
fn sleeping_does_not_build_up_credit() {
    let tasks = vec![
        Task::hog("A", 0),
        Task::new("B", 0, vec![Step::Run(20 * MS), Step::Sleep(SEC), Step::Run(10 * SEC)]),
    ];
    let r = run(&mut Stride::new(), 1, SEC + 300 * MS, &tasks);
    let window = (SEC + 100 * MS, SEC + 300 * MS);
    let b = r.cpu_time_between(1, window.0, window.1);
    assert!(b <= 120 * MS, "B ran {} ms of 200 after waking: it saved up credit while asleep", b / MS);
    assert!(b >= 80 * MS, "B ran only {} ms of 200 after waking", b / MS);
}

#[test]
fn contract_fuzz() {
    fuzz(&|_| Box::new(Stride::new()));
}
