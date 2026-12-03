//! Lab 1, tier 4: per-CPU run queues.   cargo test --test percpu

mod common;
use common::*;
use sched::percpu::PerCpu;
use sched::sim::Task;
use sched::{Enqueue, Scheduler, TaskInfo};

#[test]
fn one_hog_per_cpu_never_migrates() {
    let tasks: Vec<Task> = (0..4).map(|i| Task::hog(&format!("h{}", i), 0)).collect();
    let mut p = PerCpu::new(4);
    let r = run_conserving(&mut p, 4, 2 * SEC, &tasks);
    for t in 0..4 {
        assert_close(r.share(t), 0.25, 0.01, &format!("share of {}", t));
        assert_eq!(r.tasks[t].migrations, 0, "task {} migrated", t);
    }
    assert_eq!(p.migrations(), 0);
}

#[test]
fn new_tasks_spread_over_cpus() {
    let mut p = PerCpu::new(4);
    for t in 0..8 {
        p.enqueue(t, TaskInfo { reason: Enqueue::New, nice: 0, cpu: 0 }, 0);
    }
    for c in 0..4 {
        assert_eq!(p.queue_len(c), 2, "cpu {} queue", c);
    }
}

#[test]
fn more_tasks_than_cpus_share_fairly() {
    let tasks: Vec<Task> = (0..8).map(|i| Task::hog(&format!("h{}", i), 0)).collect();
    let r = run_conserving(&mut PerCpu::new(4), 4, 3 * SEC, &tasks);
    for t in 0..8 {
        assert_close(r.share(t), 0.125, 0.02, &format!("share of {}", t));
    }
}

#[test]
fn idle_cpus_steal_work() {
    // Tasks arrive one after another; when early ones finish, their CPUs
    // must steal from the others.
    let mut tasks = Vec::new();
    for i in 0..4 {
        tasks.push(Task::cpu(&format!("short{}", i), 0, 50 * MS));
    }
    for i in 0..8 {
        tasks.push(Task::cpu(&format!("long{}", i), MS, 400 * MS));
    }
    let r = run_conserving(&mut PerCpu::new(4), 4, 5 * SEC, &tasks);
    let last = r.tasks.iter().map(|t| t.finish.unwrap()).max().unwrap();
    // 4 * 50 + 8 * 400 = 3400 ms of work on 4 CPUs: ~850 ms if balanced
    assert!(last <= 1000 * MS, "everything finished only at {} ms - poor balancing", last / MS);
}

#[test]
fn woken_tasks_return_to_their_cpu() {
    // Different periods, so a task often wakes while lower-numbered CPUs
    // are idle: it should still go back to its own CPU (cache affinity).
    let tasks = vec![
        Task::interactive("io0", 0, 3 * MS, 7 * MS, 80),
        Task::interactive("io1", 0, 2 * MS, 11 * MS, 80),
        Task::interactive("io2", 0, 4 * MS, 13 * MS, 80),
    ];
    let r = run(&mut PerCpu::new(4), 4, 2 * SEC, &tasks);
    let disp: u64 = r.tasks.iter().map(|t| t.dispatches).sum();
    let migr: u64 = r.tasks.iter().map(|t| t.migrations).sum();
    assert!(migr * 20 <= disp, "{} migrations in {} dispatches: no affinity", migr, disp);
}

#[test]
fn overloaded_cpu_hands_work_to_idle_ones() {
    let mut p = PerCpu::new(2);
    let i = |r| TaskInfo { reason: r, nice: 0, cpu: 0 };
    // three tasks that last ran on cpu 0, waking up
    p.enqueue(0, i(Enqueue::New), 0);
    assert_eq!(p.pick_next(0, 0), Some(0));
    p.enqueue(1, i(Enqueue::New), 0);
    assert_eq!(p.pick_next(1, 0), Some(1));
    // both CPUs busy; new tasks still balance
    p.enqueue(2, i(Enqueue::New), 0);
    p.enqueue(3, i(Enqueue::New), 0);
    assert_eq!((p.queue_len(0), p.queue_len(1)), (1, 1));
}

#[test]
fn contract_fuzz() {
    fuzz(&|cpus| Box::new(PerCpu::new(cpus)));
}
