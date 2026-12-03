//! Lab 1, tier 4: the completely fair scheduler.   cargo test --test cfs

mod common;
use common::*;
use sched::cfs::{Cfs, CfsConfig};
use sched::sim::Task;
use sched::weights::weight;

fn cfs() -> Cfs {
    Cfs::new(CfsConfig::default())
}

#[test]
fn equal_weights_equal_shares() {
    let tasks = vec![Task::hog("A", 0), Task::hog("B", 0), Task::hog("C", 0)];
    let r = run_conserving(&mut cfs(), 1, 3 * SEC, &tasks);
    for t in 0..3 {
        assert_close(r.share(t), 1.0 / 3.0, 0.02, &format!("share of task {}", t));
    }
}

#[test]
fn shares_follow_weights() {
    let tasks = vec![Task::hog("n0", 0).nice(0), Task::hog("n5", 0).nice(5)];
    let r = run(&mut cfs(), 1, 4 * SEC, &tasks);
    let expect = weight(0) as f64 / (weight(0) + weight(5)) as f64;
    assert_close(r.share(0), expect, 0.03, "nice 0 vs nice 5");
}

#[test]
fn three_weights() {
    let tasks = vec![Task::hog("a", 0).nice(-5), Task::hog("b", 0).nice(0), Task::hog("c", 0).nice(5)];
    let r = run(&mut cfs(), 1, 6 * SEC, &tasks);
    let total = (weight(-5) + weight(0) + weight(5)) as f64;
    for (i, n) in [-5, 0, 5].iter().enumerate() {
        assert_close(r.share(i), weight(*n) as f64 / total, 0.03, &format!("nice {}", n));
    }
}

#[test]
fn vruntimes_stay_close() {
    let tasks = vec![Task::hog("a", 0).nice(-3), Task::hog("b", 0).nice(4)];
    let mut c = cfs();
    let _ = run(&mut c, 1, 2 * SEC, &tasks);
    let (a, b) = (c.vruntime_of(0), c.vruntime_of(1));
    let diff = a.max(b) - a.min(b);
    assert!(diff <= 60 * MS, "vruntimes {} and {} drifted apart", a, b);
    assert!(c.min_vruntime() <= a.min(b) + 1, "min_vruntime must not run ahead of the tasks");
}

#[test]
fn newcomer_starts_at_min_vruntime() {
    let tasks = vec![Task::hog("old", 0), Task::hog("new", 2 * SEC)];
    let r = run(&mut cfs(), 1, 2 * SEC + 500 * MS, &tasks);
    let old = r.cpu_time_between(0, 2 * SEC, 2 * SEC + 500 * MS);
    assert!(old >= 200 * MS, "the old task got only {} ms after the new one arrived", old / MS);
}

#[test]
fn sleeper_wakes_fast_but_cannot_starve_others() {
    let tasks = vec![Task::hog("hog", 0), Task::interactive("io", 0, 5 * MS, 40 * MS, 60)];
    let r = run(&mut cfs(), 1, 3 * SEC, &tasks);
    assert!(r.tasks[1].max_latency <= 20 * MS, "interactive latency {} us", r.tasks[1].max_latency);
    assert!(r.share(0) >= 0.80, "hog share {:.2}", r.share(0));
}

#[test]
fn long_sleeper_gets_only_bounded_credit() {
    let tasks = vec![
        Task::hog("hog", 0),
        Task::new("sleepy", 0, vec![sched::sim::Step::Run(10 * MS), sched::sim::Step::Sleep(2 * SEC), sched::sim::Step::Run(5 * SEC)]),
    ];
    let r = run(&mut cfs(), 1, 2 * SEC + 400 * MS, &tasks);
    let hog = r.cpu_time_between(0, 2 * SEC + 50 * MS, 2 * SEC + 400 * MS);
    assert!(hog >= 120 * MS, "after the sleeper woke the hog got only {} ms", hog / MS);
}

#[test]
fn contract_fuzz() {
    fuzz(&|_| Box::new(cfs()));
}
