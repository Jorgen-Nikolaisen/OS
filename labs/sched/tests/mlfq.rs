//! Lab 1, tier 2: the multi-level feedback queue.   cargo test --test mlfq

mod common;
use common::*;
use sched::mlfq::{Mlfq, MlfqConfig};
use sched::sim::{Step, Task};
use sched::{Enqueue, Scheduler, Stop, TaskInfo};

fn info(reason: Enqueue) -> TaskInfo {
    TaskInfo { reason, nice: 0, cpu: 0 }
}

#[test]
fn rule3_new_tasks_start_at_the_top() {
    let mut m = Mlfq::new(MlfqConfig::default());
    m.enqueue(4, info(Enqueue::New), 0);
    assert_eq!(m.level_of(4), Some(0));
}

#[test]
fn rule4_demotion_after_the_allotment() {
    // default: level 0 = 1 tick quantum, 20 ms allotment; level 1 = 2 ticks, 40 ms
    let mut m = Mlfq::new(MlfqConfig::default());
    m.enqueue(0, info(Enqueue::New), 0);
    assert_eq!(m.pick_next(0, 0), Some(0));
    assert!(m.tick(0, 0, 10 * MS), "quantum of level 0 is one tick");
    m.stopped(0, 0, Stop::Preempted, 10 * MS);
    m.enqueue(0, info(Enqueue::Preempted), 10 * MS);
    assert_eq!(m.level_of(0), Some(0), "10 ms used, allotment is 20 ms");
    assert_eq!(m.pick_next(0, 10 * MS), Some(0));
    assert!(m.tick(0, 0, 20 * MS), "used up the allotment: demote and preempt");
    assert_eq!(m.level_of(0), Some(1));
    m.stopped(0, 0, Stop::Preempted, 20 * MS);
    m.enqueue(0, info(Enqueue::Preempted), 20 * MS);
    assert_eq!(m.pick_next(0, 20 * MS), Some(0));
    assert!(!m.tick(0, 0, 30 * MS), "level 1 has a 2-tick quantum");
    assert!(m.tick(0, 0, 40 * MS));
    assert_eq!(m.level_of(0), Some(1));
}

#[test]
fn rule4_counts_time_across_blocking() {
    // 3 bursts of 8 ms with sleeps in between: 24 ms >= 20 ms -> demoted,
    // even though the task never used a whole quantum.
    let mut m = Mlfq::new(MlfqConfig::default());
    m.enqueue(0, info(Enqueue::New), 0);
    let mut now = 0;
    for _ in 0..3 {
        assert_eq!(m.pick_next(0, now), Some(0));
        now += 8 * MS;
        m.stopped(0, 0, Stop::Blocked, now);
        now += MS;
        m.enqueue(0, info(Enqueue::Woken), now);
    }
    assert_eq!(m.level_of(0), Some(1));
}

#[test]
fn cpu_hog_sinks_to_the_bottom() {
    let tasks = vec![Task::hog("hog", 0)];
    let mut m = Mlfq::new(MlfqConfig::default());
    let _ = run(&mut m, 1, 100 * MS, &tasks);
    assert_eq!(m.level_of(0), Some(2));
}

#[test]
fn rule1_higher_level_wins_and_preempts() {
    // the hog is at the bottom when the interactive task starts
    let tasks = vec![Task::hog("hog", 0), Task::interactive("io", 100 * MS, 2 * MS, 18 * MS, 15)];
    let r = run(&mut Mlfq::new(MlfqConfig::default()), 1, 400 * MS, &tasks);
    assert!(r.tasks[1].max_latency <= 10 * MS, "interactive latency {} us", r.tasks[1].max_latency);
}

#[test]
fn rule4_resists_gaming() {
    // The gamer runs 9 ms then sleeps 1 ms: it never sees a tick. With
    // proper accounting it is demoted like any other CPU-bound task.
    let gamer = Task::new("gamer", 0, (0..100).flat_map(|_| [Step::Run(9 * MS), Step::Sleep(MS)]).collect());
    let tasks = vec![gamer, Task::hog("hog", 0)];
    let r = run(&mut Mlfq::new(MlfqConfig::default()), 1, 480 * MS, &tasks);
    assert!(r.share(0) < 0.70, "the gamer got {:.0}% of the CPU", r.share(0) * 100.0);
}

#[test]
fn rule5_boost_prevents_starvation() {
    // A stream of short jobs keeps level 0 busy; only the boost lets the
    // hog run again.
    let mut tasks = vec![Task::hog("hog", 0)];
    for i in 0..60 {
        tasks.push(Task::cpu(&format!("j{}", i), 100 * MS + i * 10 * MS, 10 * MS));
    }
    let r = run(&mut Mlfq::new(MlfqConfig::default()), 1, 690 * MS, &tasks);
    assert_eq!(r.cpu_time_between(0, 160 * MS, 500 * MS), 0, "the hog should starve until the boost");
    assert!(r.cpu_time_between(0, 500 * MS, 690 * MS) >= 20 * MS, "after the boost at 500 ms the hog must run");
}

#[test]
fn boost_moves_everyone_to_the_top() {
    let mut m = Mlfq::new(MlfqConfig::default());
    let tasks = vec![Task::hog("a", 0), Task::hog("b", 0)];
    let _ = run(&mut m, 1, 495 * MS, &tasks);
    assert_eq!(m.level_of(0), Some(2));
    m.enqueue(9, info(Enqueue::New), 500 * MS); // first call after the boost time
    assert_eq!(m.level_of(0), Some(0));
    assert_eq!(m.level_of(1), Some(0));
}

#[test]
fn contract_fuzz() {
    fuzz(&|_| Box::new(Mlfq::new(MlfqConfig::default())));
}
