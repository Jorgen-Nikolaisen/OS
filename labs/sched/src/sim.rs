//! A scheduling simulator: run a [`Scheduler`] against a made-up workload
//! on the host, deterministically, and look at what happened.
//!
//! ```
//! use sched::sim::*;
//! use sched::rr::RoundRobin;
//! let tasks = vec![Task::cpu("A", 0, 30_000), Task::cpu("B", 0, 30_000)];
//! let r = simulate(&mut RoundRobin::new(1), &Config::new(1, 100_000), &tasks);
//! println!("{}", r.gantt());
//! assert!(r.violations.is_empty());
//! ```
//!
//! ## Model
//!
//! Time is in microseconds. Every CPU gets a timer tick at each multiple of
//! [`TICK_US`](crate::TICK_US). A task follows a script of steps: run on a
//! CPU for some time, sleep (block, as if waiting for I/O), or yield. It
//! exits after its last step.
//!
//! At every instant the simulator handles events in this order, calling
//! the policy exactly like the kernel does:
//!
//! 1. running tasks that reached the end of a `Run` step continue with
//!    their next step: `Sleep` -> `stopped(Blocked)`, `Yield` ->
//!    `stopped(Yielded)` + `enqueue(Yielded)`, end -> `stopped(Exited)`;
//! 2. tasks arriving now -> `enqueue(New)`, in task order;
//! 3. tasks whose sleep ends now -> `enqueue(Woken)`, in task order;
//! 4. on a tick: `tick(cpu, task)` for every busy CPU in CPU order; `true`
//!    -> `stopped(Preempted)` + `enqueue(Preempted)`;
//! 5. every idle CPU, in CPU order, calls `pick_next(cpu)`.

use crate::{CpuId, Enqueue, Scheduler, Stop, TaskId, TaskInfo, Time, MAX_CPUS, MAX_TASKS, TICK_US};
use std::fmt::Write;
use std::string::String;
use std::vec::Vec;

/// One step of a task's script.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Step {
    /// Use this many µs of CPU time.
    Run(Time),
    /// Block for this many µs (like waiting for a disk).
    Sleep(Time),
    /// Give up the CPU voluntarily.
    Yield,
}

/// A simulated task.
#[derive(Clone, Debug)]
pub struct Task {
    pub name: String,
    pub arrival: Time,
    pub nice: i32,
    pub script: Vec<Step>,
}

impl Task {
    pub fn new(name: &str, arrival: Time, script: Vec<Step>) -> Task {
        Task { name: name.into(), arrival, nice: 0, script }
    }

    /// A CPU-bound task that needs `cpu_us` of CPU time.
    pub fn cpu(name: &str, arrival: Time, cpu_us: Time) -> Task {
        Task::new(name, arrival, vec![Step::Run(cpu_us)])
    }

    /// A task that never finishes on its own.
    pub fn hog(name: &str, arrival: Time) -> Task {
        Task::cpu(name, arrival, Time::MAX / 4)
    }

    /// An interactive task: `bursts` times run `run_us`, then sleep `sleep_us`.
    pub fn interactive(name: &str, arrival: Time, run_us: Time, sleep_us: Time, bursts: usize) -> Task {
        let mut s = Vec::new();
        for _ in 0..bursts {
            s.push(Step::Run(run_us));
            s.push(Step::Sleep(sleep_us));
        }
        Task::new(name, arrival, s)
    }

    pub fn nice(mut self, nice: i32) -> Task {
        self.nice = nice;
        self
    }
}

#[derive(Clone, Copy, Debug)]
pub struct Config {
    pub cpus: usize,
    pub tick_us: Time,
    /// Stop the simulation at this time (tasks may still be running).
    pub until: Time,
}

impl Config {
    pub fn new(cpus: usize, until: Time) -> Config {
        Config { cpus, tick_us: TICK_US, until }
    }
}

/// A stretch of time during which `task` ran on `cpu`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Slice {
    pub cpu: CpuId,
    pub task: TaskId,
    pub start: Time,
    pub end: Time,
}

/// What happened to one task.
#[derive(Clone, Debug, Default)]
pub struct TaskResult {
    pub name: String,
    pub arrival: Time,
    /// First time it ran.
    pub first_run: Option<Time>,
    /// When it exited.
    pub finish: Option<Time>,
    /// CPU time received.
    pub cpu_time: Time,
    /// Time spent runnable but not running.
    pub wait_time: Time,
    pub dispatches: u64,
    pub preemptions: u64,
    /// Dispatches on a different CPU than last time.
    pub migrations: u64,
    /// Longest time from becoming runnable to running.
    pub max_latency: Time,
}

impl TaskResult {
    /// Arrival to exit.
    pub fn turnaround(&self) -> Option<Time> {
        self.finish.map(|f| f - self.arrival)
    }
    /// Arrival to first run.
    pub fn response(&self) -> Option<Time> {
        self.first_run.map(|f| f - self.arrival)
    }
}

pub struct SimResult {
    pub cpus: usize,
    pub tick_us: Time,
    pub end: Time,
    pub tasks: Vec<TaskResult>,
    pub trace: Vec<Slice>,
    /// Contract violations by the policy (should be empty).
    pub violations: Vec<String>,
    /// Total µs during which a CPU was idle while some task was runnable.
    pub idle_while_runnable: Time,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum St {
    NotArrived,
    Queued(Time),
    Running(CpuId),
    Blocked(Time),
    Done,
}

struct T {
    st: St,
    step: usize,
    left: Time, // remaining µs of the current Run step
    last_cpu: Option<CpuId>,
}

impl SimResult {
    /// Fraction of all CPU time used by task `t`.
    pub fn share(&self, t: TaskId) -> f64 {
        let total: Time = self.tasks.iter().map(|x| x.cpu_time).sum();
        if total == 0 {
            0.0
        } else {
            self.tasks[t].cpu_time as f64 / total as f64
        }
    }

    /// The order in which tasks were dispatched on `cpu`.
    pub fn sequence(&self, cpu: CpuId) -> Vec<TaskId> {
        self.trace.iter().filter(|s| s.cpu == cpu).map(|s| s.task).collect()
    }

    /// Which task ran on `cpu` at time `t` (if any).
    pub fn running_at(&self, cpu: CpuId, t: Time) -> Option<TaskId> {
        self.trace.iter().find(|s| s.cpu == cpu && s.start <= t && t < s.end).map(|s| s.task)
    }

    /// CPU time task `t` received in `[from, to)`.
    pub fn cpu_time_between(&self, t: TaskId, from: Time, to: Time) -> Time {
        self.trace
            .iter()
            .filter(|s| s.task == t)
            .map(|s| s.end.min(to).saturating_sub(s.start.max(from)))
            .sum()
    }

    /// An ASCII Gantt chart, one character per tick (task letter, '.' idle).
    pub fn gantt(&self) -> String {
        let mut out = String::new();
        let ticks = self.end.div_ceil(self.tick_us) as usize;
        for cpu in 0..self.cpus {
            let _ = write!(out, "cpu{} |", cpu);
            for i in 0..ticks.min(200) {
                let mid = i as Time * self.tick_us + self.tick_us / 2;
                let c = match self.running_at(cpu, mid) {
                    Some(t) => letter(t),
                    None => '.',
                };
                out.push(c);
            }
            out.push_str("|\n");
        }
        out
    }

    /// A table of per-task metrics.
    pub fn report(&self) -> String {
        let mut out = String::new();
        let _ = writeln!(out, "task  nice  arrive  1st-run  finish   cpu(ms)  wait(ms)  share  disp  preempt  migr");
        for (i, t) in self.tasks.iter().enumerate() {
            let ms = |x: Option<Time>| x.map(|v| format!("{:.1}", v as f64 / 1000.0)).unwrap_or_else(|| "-".into());
            let _ = writeln!(
                out,
                "{} {:<3} {:>4} {:>7} {:>8} {:>7} {:>9.1} {:>9.1} {:>5.1}% {:>5} {:>8} {:>5}",
                letter(i),
                &t.name[..t.name.len().min(3)],
                0,
                ms(Some(t.arrival)),
                ms(t.first_run),
                ms(t.finish),
                t.cpu_time as f64 / 1000.0,
                t.wait_time as f64 / 1000.0,
                self.share(i) * 100.0,
                t.dispatches,
                t.preemptions,
                t.migrations
            );
        }
        out
    }
}

/// Task letters for charts: A..Z, then a..z, then digits.
pub fn letter(t: TaskId) -> char {
    const L: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789";
    L.get(t).map(|&c| c as char).unwrap_or('?')
}

/// Run `tasks` under `policy`.
pub fn simulate(policy: &mut dyn Scheduler, cfg: &Config, tasks: &[Task]) -> SimResult {
    assert!(cfg.cpus >= 1 && cfg.cpus <= MAX_CPUS, "1..={} CPUs", MAX_CPUS);
    assert!(tasks.len() <= MAX_TASKS, "at most {} tasks", MAX_TASKS);
    let n = tasks.len();
    // `step` is the step in progress; before the first step it is usize::MAX
    // (so the first `advance` moves to step 0).
    let mut ts: Vec<T> = tasks
        .iter()
        .map(|t| match t.script.first() {
            Some(Step::Run(d)) if *d > 0 => T { st: St::NotArrived, step: 0, left: *d, last_cpu: None },
            _ => T { st: St::NotArrived, step: usize::MAX, left: 0, last_cpu: None },
        })
        .collect();
    let mut last_tick: Time = 0;
    let mut res: Vec<TaskResult> = tasks
        .iter()
        .map(|t| TaskResult { name: t.name.clone(), arrival: t.arrival, ..Default::default() })
        .collect();
    let mut cpu_task: Vec<Option<TaskId>> = vec![None; cfg.cpus];
    let mut cpu_since: Vec<Time> = vec![0; cfg.cpus];
    let mut trace = Vec::new();
    let mut violations = Vec::new();
    let mut idle_while_runnable = 0;
    let mut now: Time = 0;
    let mut iterations: u64 = 0;

    let stop = |policy: &mut dyn Scheduler,
                    ts: &mut Vec<T>,
                    cpu_task: &mut Vec<Option<TaskId>>,
                    cpu_since: &Vec<Time>,
                    trace: &mut Vec<Slice>,
                    cpu: CpuId,
                    why: Stop,
                    now: Time| {
        let t = cpu_task[cpu].take().unwrap();
        if now > cpu_since[cpu] {
            trace.push(Slice { cpu, task: t, start: cpu_since[cpu], end: now });
        }
        ts[t].last_cpu = Some(cpu);
        policy.stopped(cpu, t, why, now);
    };

    loop {
        iterations += 1;
        if iterations > 50_000_000 {
            violations.push("simulation did not make progress".into());
            break;
        }

        // 1. running tasks that finished their current step move on
        for cpu in 0..cfg.cpus {
            let t = match cpu_task[cpu] {
                Some(t) if ts[t].left == 0 => t,
                _ => continue,
            };
            match advance(&tasks[t].script, &mut ts[t]) {
                Next::Run => {} // keeps running
                Next::Sleep(d) => {
                    stop(policy, &mut ts, &mut cpu_task, &cpu_since, &mut trace, cpu, Stop::Blocked, now);
                    ts[t].st = St::Blocked(now + d);
                }
                Next::Yield => {
                    stop(policy, &mut ts, &mut cpu_task, &cpu_since, &mut trace, cpu, Stop::Yielded, now);
                    ts[t].st = St::Queued(now);
                    policy.enqueue(t, TaskInfo { reason: Enqueue::Yielded, nice: tasks[t].nice, cpu }, now);
                }
                Next::Exit => {
                    stop(policy, &mut ts, &mut cpu_task, &cpu_since, &mut trace, cpu, Stop::Exited, now);
                    ts[t].st = St::Done;
                    res[t].finish = Some(now);
                }
            }
        }

        // 2. arrivals, 3. wakeups
        for t in 0..n {
            if ts[t].st == St::NotArrived && tasks[t].arrival <= now {
                ts[t].st = St::Queued(now);
                policy.enqueue(t, TaskInfo { reason: Enqueue::New, nice: tasks[t].nice, cpu: 0 }, now);
            }
        }
        for t in 0..n {
            if let St::Blocked(until) = ts[t].st {
                if until <= now {
                    ts[t].st = St::Queued(now);
                    let cpu = ts[t].last_cpu.unwrap_or(0);
                    policy.enqueue(t, TaskInfo { reason: Enqueue::Woken, nice: tasks[t].nice, cpu }, now);
                }
            }
        }

        // 4. timer ticks
        if now > 0 && now % cfg.tick_us == 0 && now > last_tick {
            last_tick = now;
            for cpu in 0..cfg.cpus {
                if let Some(t) = cpu_task[cpu] {
                    if policy.tick(cpu, t, now) {
                        stop(policy, &mut ts, &mut cpu_task, &cpu_since, &mut trace, cpu, Stop::Preempted, now);
                        res[t].preemptions += 1;
                        ts[t].st = St::Queued(now);
                        policy.enqueue(t, TaskInfo { reason: Enqueue::Preempted, nice: tasks[t].nice, cpu }, now);
                    }
                }
            }
        }

        if now >= cfg.until || ts.iter().all(|t| t.st == St::Done) {
            break;
        }

        // 5. idle CPUs pick
        for cpu in 0..cfg.cpus {
            if cpu_task[cpu].is_some() {
                continue;
            }
            if let Some(t) = policy.pick_next(cpu, now) {
                if t >= n {
                    violations.push(format!("t={}us: pick_next({}) returned unknown task {}", now, cpu, t));
                    continue;
                }
                match ts[t].st {
                    St::Queued(since) => {
                        res[t].wait_time += now - since;
                        res[t].max_latency = res[t].max_latency.max(now - since);
                    }
                    other => {
                        violations.push(format!(
                            "t={}us: pick_next({}) returned task {} ({}) which is not queued but {:?}",
                            now, cpu, t, tasks[t].name, other
                        ));
                        continue;
                    }
                }
                ts[t].st = St::Running(cpu);
                cpu_task[cpu] = Some(t);
                cpu_since[cpu] = now;
                res[t].dispatches += 1;
                if res[t].first_run.is_none() {
                    res[t].first_run = Some(now);
                }
                if let Some(last) = ts[t].last_cpu {
                    if last != cpu {
                        res[t].migrations += 1;
                    }
                }
            }
        }

        // the next event
        let mut next = cfg.until;
        next = next.min((now / cfg.tick_us + 1) * cfg.tick_us);
        for cpu in 0..cfg.cpus {
            if let Some(t) = cpu_task[cpu] {
                next = next.min(now + ts[t].left);
            }
        }
        for t in 0..n {
            match ts[t].st {
                St::NotArrived => next = next.min(tasks[t].arrival.max(now)),
                St::Blocked(until) => next = next.min(until.max(now)),
                _ => {}
            }
        }
        let dt = next - now;
        // work conservation: idle CPUs while tasks wait
        let idle = cpu_task.iter().filter(|c| c.is_none()).count();
        let queued = ts.iter().filter(|t| matches!(t.st, St::Queued(_))).count();
        if idle > 0 && queued > 0 {
            idle_while_runnable += dt * idle.min(queued) as Time;
        }
        for cpu in 0..cfg.cpus {
            if let Some(t) = cpu_task[cpu] {
                ts[t].left -= dt;
                res[t].cpu_time += dt;
            }
        }
        now = next;
    }
    // close open slices
    for cpu in 0..cfg.cpus {
        if let Some(t) = cpu_task[cpu] {
            if now > cpu_since[cpu] {
                trace.push(Slice { cpu, task: t, start: cpu_since[cpu], end: now });
            }
        }
    }
    trace.sort_by_key(|s| (s.start, s.cpu));
    // finish wait time accounting for tasks still queued
    for t in 0..n {
        if let St::Queued(since) = ts[t].st {
            res[t].wait_time += now - since;
        }
    }
    SimResult { cpus: cfg.cpus, tick_us: cfg.tick_us, end: now, tasks: res, trace, violations, idle_while_runnable }
}

enum Next {
    Run,
    Sleep(Time),
    Yield,
    Exit,
}

/// Move a task past its finished step to the next one.
fn advance(script: &[Step], t: &mut T) -> Next {
    loop {
        t.step = t.step.wrapping_add(1);
        match script.get(t.step) {
            None => return Next::Exit,
            Some(Step::Run(0)) => continue,
            Some(Step::Run(d)) => {
                t.left = *d;
                return Next::Run;
            }
            Some(Step::Sleep(d)) => {
                t.left = 0;
                return Next::Sleep(*d);
            }
            Some(Step::Yield) => {
                t.left = 0;
                return Next::Yield;
            }
        }
    }
}
