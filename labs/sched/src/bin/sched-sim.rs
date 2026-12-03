//! sched-sim: try a scheduling policy on a workload, on your own machine.
//!
//! ```text
//! cargo run --bin sched-sim -- POLICY [WORKLOAD] [--cpus N] [--ms MS]
//!
//! POLICY    fifo rr prio mlfq lottery stride cfs percpu
//! WORKLOAD  hogs | mixed | nice | convoy | gaming | stream   (default: mixed)
//!           or your own: "A:run=50,sleep=10,run=50;B:arrive=5,nice=-5,run=200"
//!           (times in milliseconds; a task exits after its last step)
//! ```
//!
//! Prints a Gantt chart (one character per 10 ms tick), per-task metrics,
//! and averages. Compare policies, e.g. `rr convoy` against `fifo convoy`,
//! or `mlfq gaming` before and after you implement rule 4.

use sched::sim::{letter, simulate, Config, Step, Task};
use sched::Time;
use std::process::exit;

const MS: Time = 1000;

fn builtin(name: &str) -> Option<Vec<Task>> {
    Some(match name {
        "hogs" => vec![Task::hog("A", 0), Task::hog("B", 0), Task::hog("C", 0)],
        "mixed" => vec![
            Task::hog("hog1", 0),
            Task::hog("hog2", 0),
            Task::interactive("ed", 0, 2 * MS, 30 * MS, 100),
            Task::interactive("sh", 15 * MS, 5 * MS, 60 * MS, 100),
        ],
        "nice" => vec![Task::hog("n-5", 0).nice(-5), Task::hog("n0", 0).nice(0), Task::hog("n5", 0).nice(5)],
        "convoy" => vec![
            Task::cpu("long", 0, 300 * MS),
            Task::cpu("s1", MS, 10 * MS),
            Task::cpu("s2", 2 * MS, 10 * MS),
            Task::cpu("s3", 3 * MS, 10 * MS),
        ],
        "gaming" => vec![
            Task::new("gamer", 0, (0..200).flat_map(|_| [Step::Run(9 * MS), Step::Sleep(MS)]).collect()),
            Task::hog("hog", 0),
        ],
        "stream" => {
            let mut v = vec![Task::hog("hog", 0)];
            for i in 0..40 {
                v.push(Task::cpu(&format!("j{}", i), 50 * MS + i * 10 * MS, 10 * MS));
            }
            v
        }
        _ => return None,
    })
}

fn parse_custom(spec: &str) -> Result<Vec<Task>, String> {
    let mut tasks = Vec::new();
    for part in spec.split(';').filter(|p| !p.trim().is_empty()) {
        let (name, rest) = part.split_once(':').ok_or(format!("'{}': expected NAME:steps", part))?;
        let mut t = Task::new(name.trim(), 0, Vec::new());
        for item in rest.split(',') {
            let (k, v) = item.split_once('=').ok_or(format!("'{}': expected key=value", item))?;
            let num: i64 = v.trim().parse().map_err(|_| format!("'{}': not a number", v))?;
            match k.trim() {
                "arrive" => t.arrival = num as Time * MS,
                "nice" => t.nice = num as i32,
                "run" => t.script.push(Step::Run(num as Time * MS)),
                "sleep" => t.script.push(Step::Sleep(num as Time * MS)),
                "yield" => t.script.push(Step::Yield),
                other => return Err(format!("unknown key '{}'", other)),
            }
        }
        tasks.push(t);
    }
    Ok(tasks)
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.is_empty() || args[0] == "-h" || args[0] == "--help" {
        eprintln!("usage: sched-sim POLICY [WORKLOAD] [--cpus N] [--ms MS]");
        eprintln!("  policies:  {}", sched::POLICIES.join(" "));
        eprintln!("  workloads: hogs mixed nice convoy gaming stream, or \"A:run=50,sleep=10;B:arrive=5,run=20\"");
        exit(2);
    }
    let policy_name = &args[0];
    let mut workload = String::from("mixed");
    let mut cpus = 1usize;
    let mut ms: Time = 1000;
    let mut i = 1;
    while i < args.len() {
        match args[i].as_str() {
            "--cpus" => {
                i += 1;
                cpus = args.get(i).and_then(|v| v.parse().ok()).unwrap_or(1);
            }
            "--ms" => {
                i += 1;
                ms = args.get(i).and_then(|v| v.parse().ok()).unwrap_or(1000);
            }
            w => workload = w.to_string(),
        }
        i += 1;
    }
    let tasks = match builtin(&workload) {
        Some(t) => t,
        None => parse_custom(&workload).unwrap_or_else(|e| {
            eprintln!("sched-sim: {}", e);
            exit(2)
        }),
    };
    let mut policy = sched::by_name(policy_name, cpus).unwrap_or_else(|| {
        eprintln!("sched-sim: unknown policy '{}'", policy_name);
        exit(2)
    });
    let r = simulate(&mut *policy, &Config::new(cpus, ms * MS), &tasks);

    println!("policy {} on {} cpu(s), {} ms, workload '{}'", policy.name(), cpus, ms, workload);
    print!("{}", r.gantt());
    print!("       ");
    for (i, t) in tasks.iter().enumerate() {
        print!("{}={} ", letter(i), t.name);
    }
    println!("\n");
    print!("{}", r.report());
    let done: Vec<_> = r.tasks.iter().filter_map(|t| t.turnaround()).collect();
    let resp: Vec<_> = r.tasks.iter().filter_map(|t| t.response()).collect();
    if !done.is_empty() {
        println!("average turnaround {:.1} ms ({} tasks finished)", done.iter().sum::<Time>() as f64 / done.len() as f64 / 1000.0, done.len());
    }
    if !resp.is_empty() {
        println!("average response   {:.1} ms", resp.iter().sum::<Time>() as f64 / resp.len() as f64 / 1000.0);
    }
    if r.idle_while_runnable > 0 {
        println!("warning: CPUs were idle for {} ms while tasks were waiting", r.idle_while_runnable / 1000);
    }
    for v in &r.violations {
        println!("CONTRACT VIOLATION: {}", v);
    }
}
