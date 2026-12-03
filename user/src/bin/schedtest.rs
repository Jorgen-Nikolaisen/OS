//! schedtest: Lab 1 tests that run on the real kernel.
//!
//!     make run CPUS=1 SCHED=rr CMD="schedtest rr"
//!
//! Each test checks that the kernel was booted with the policy it is about
//! (`sched=`), then measures what CPU-hungry child processes actually get.
//! Tests: preempt rr prio mlfq lottery stride cfs percpu stats
#![no_std]
#![no_main]

use user_lib::fs::{pipe, File};
use user_lib::prelude::*;
use user_lib::process::*;
use user_lib::test::{self, TestResult};

/// Spin until `deadline` (µs since boot), counting units of work; the
/// count is written to `out`.
fn hog(deadline: u64, out: File) -> ! {
    let mut n: u64 = 0;
    while time_us() < deadline {
        for _ in 0..2000 {
            n = core::hint::black_box(n + 1);
        }
    }
    let _ = out.write_all(&n.to_le_bytes());
    exit(0);
}

/// Fork one hog per nice value, all spinning until now + `ms`. Returns the
/// work each one did.
fn race(nices: &[i32], ms: u64) -> Result<Vec<u64>, String> {
    let deadline = time_us() + ms * 1000;
    let mut reads = Vec::new();
    for &n in nices {
        let (r, w) = pipe().map_err(|e| format!("pipe: {}", e))?;
        match fork().map_err(|e| format!("fork: {}", e))? {
            0 => {
                drop(r);
                let _ = set_nice(0, n);
                hog(deadline, w);
            }
            _ => {
                drop(w);
                reads.push(r);
            }
        }
    }
    let mut out = Vec::new();
    for r in reads {
        let mut b = [0u8; 8];
        let mut got = 0;
        while got < 8 {
            match r.read(&mut b[got..]) {
                Ok(0) | Err(_) => break,
                Ok(k) => got += k,
            }
        }
        out.push(u64::from_le_bytes(b));
    }
    for _ in nices {
        let _ = wait();
    }
    Ok(out)
}

fn shares(v: &[u64]) -> Vec<f64> {
    let total: u64 = v.iter().sum();
    v.iter().map(|&x| if total == 0 { 0.0 } else { x as f64 / total as f64 }).collect()
}

fn need_policy(want: &str) -> TestResult {
    let p = sched_policy();
    ensure!(p == want, "the kernel runs the '{}' scheduler; boot with SCHED={} to run this test", p, want);
    Ok(())
}

fn weight(nice: i32) -> f64 {
    // same table as labs/sched/src/weights.rs
    const W: [u64; 40] = [
        88761, 71755, 56483, 46273, 36291, 29154, 23254, 18705, 14949, 11916, 9548, 7620, 6100, 4904, 3906, 3121,
        2501, 1991, 1586, 1277, 1024, 820, 655, 526, 423, 335, 272, 215, 172, 137, 110, 87, 70, 56, 45, 36, 29, 23,
        18, 15,
    ];
    W[(nice.clamp(-20, 19) + 20) as usize] as f64
}

/// Average delay between asking to sleep 10 ms and running again, while
/// `hogs` CPU-bound processes compete.
fn wakeup_latency(hogs: usize) -> Result<(u64, u64), String> {
    let deadline = time_us() + 2_000_000;
    let mut pids = Vec::new();
    for _ in 0..hogs {
        let (r, w) = pipe().map_err(|e| format!("pipe: {}", e))?;
        match fork().map_err(|e| format!("fork: {}", e))? {
            0 => {
                drop(r);
                hog(deadline, w);
            }
            pid => {
                drop(w);
                pids.push((pid, r));
            }
        }
    }
    let _ = sleep_ms(200); // let the hogs settle (MLFQ demotes them)
    let mut total = 0;
    let mut worst = 0;
    let rounds = 30;
    for _ in 0..rounds {
        let t0 = time_us();
        let _ = sleep_ms(10);
        let late = (time_us() - t0).saturating_sub(10_000);
        total += late;
        worst = worst.max(late);
    }
    for (pid, _r) in pids {
        let _ = kill(pid);
        let _ = waitpid(Some(pid), false);
    }
    Ok((total / rounds, worst))
}

// ---------------------------------------------------------------------------

/// Tier 1 (kernel): without preemption the first hog would run until the
/// deadline and the second would get nothing.
fn preempt() -> TestResult {
    let p = sched_policy();
    ensure!(p != "fifo", "fifo never preempts: boot with SCHED=rr");
    let v = race(&[0, 0], 500)?;
    ensure!(v[0] > 0 && v[1] > 0, "a hog got no CPU at all: {:?} (is the timer preempting threads?)", v);
    let s = shares(&v);
    ensure!(s[0] > 0.2 && s[1] > 0.2, "very unfair split {:?}", s);
    Ok(())
}

fn rr() -> TestResult {
    need_policy("rr")?;
    let v = race(&[0, 0, 0], 900)?;
    for (i, s) in shares(&v).iter().enumerate() {
        ensure!((s - 1.0 / 3.0).abs() < 0.12, "hog {} got {:.0}% instead of ~33%: {:?}", i, s * 100.0, v);
    }
    Ok(())
}

fn prio() -> TestResult {
    need_policy("prio")?;
    let v = race(&[5, -5], 500)?;
    let s = shares(&v);
    ensure!(s[1] > 0.85, "the nice -5 hog got only {:.0}%", s[1] * 100.0);
    Ok(())
}

fn mlfq() -> TestResult {
    need_policy("mlfq")?;
    let (avg, worst) = wakeup_latency(2)?;
    ensure!(avg <= 15_000, "interactive wake-up latency {} us on average (worst {} us)", avg, worst);
    Ok(())
}

fn lottery() -> TestResult {
    need_policy("lottery")?;
    let v = race(&[0, -5], 2000)?;
    let s = shares(&v);
    let expect = weight(-5) / (weight(0) + weight(-5));
    ensure!((s[1] - expect).abs() < 0.12, "nice -5 got {:.0}%, expected ~{:.0}%", s[1] * 100.0, expect * 100.0);
    Ok(())
}

fn stride() -> TestResult {
    need_policy("stride")?;
    let v = race(&[0, -5], 1000)?;
    let s = shares(&v);
    let expect = weight(-5) / (weight(0) + weight(-5));
    ensure!((s[1] - expect).abs() < 0.07, "nice -5 got {:.0}%, expected ~{:.0}%", s[1] * 100.0, expect * 100.0);
    Ok(())
}

fn cfs() -> TestResult {
    need_policy("cfs")?;
    let v = race(&[0, 5], 1000)?;
    let s = shares(&v);
    let expect = weight(0) / (weight(0) + weight(5));
    ensure!((s[0] - expect).abs() < 0.08, "nice 0 got {:.0}%, expected ~{:.0}%", s[0] * 100.0, expect * 100.0);
    let (avg, worst) = wakeup_latency(2)?;
    ensure!(avg <= 20_000, "interactive wake-up latency {} us on average (worst {} us)", avg, worst);
    Ok(())
}

fn percpu() -> TestResult {
    need_policy("percpu")?;
    // 4 hogs on 4 CPUs: each should have a CPU to itself. We look at the
    // timer ticks the kernel charged to each hog (not at how much work it
    // did - QEMU's virtual CPUs may share fewer real cores).
    let deadline = time_us() + 800_000;
    let mut pids = Vec::new();
    for _ in 0..4 {
        let (r, w) = pipe().map_err(|e| format!("pipe: {}", e))?;
        match fork().map_err(|e| format!("fork: {}", e))? {
            0 => {
                drop(r);
                hog(deadline, w);
            }
            pid => {
                drop(w);
                pids.push((pid, r));
            }
        }
    }
    let t0 = time_us();
    let _ = sleep_ms(600);
    let elapsed_ticks = (time_us() - t0) / 10_000;
    let rows = getprocs();
    for (pid, _) in &pids {
        let ticks = rows.iter().find(|r| r.pid as usize == *pid).map(|r| r.ticks).unwrap_or(0);
        ensure!(
            ticks * 10 >= elapsed_ticks * 7,
            "hog {} was charged {} ticks in {} ticks: it shares a CPU (boot with CPUS=4)",
            pid,
            ticks,
            elapsed_ticks
        );
    }
    for (pid, _) in pids {
        let _ = waitpid(Some(pid), false);
    }
    Ok(())
}

/// Tier 2 (kernel): the sched_stats system call.
fn stats() -> TestResult {
    let me = try_or!(sched_stats(0), "sched_stats(0) for the caller");
    ensure!(me.dispatches >= 1 && me.run_us > 0, "nonsense stats for the caller: {:?}", me);
    let (r, w) = try_or!(pipe(), "pipe");
    let pid = try_or!(fork(), "fork");
    if pid == 0 {
        drop(r);
        let _ = sleep_ms(100);
        let t0 = time_us();
        while time_us() - t0 < 100_000 {}
        let _ = w.write_all(b"x");
        let _ = sleep_ms(1000);
        exit(0);
    }
    drop(w);
    let mut b = [0u8; 1];
    let _ = r.read(&mut b);
    let st = try_or!(sched_stats(pid), "sched_stats(child)");
    let _ = kill(pid);
    let _ = wait();
    ensure!(st.run_us >= 80_000 && st.run_us <= 400_000, "child ran ~100 ms but run_us = {}", st.run_us);
    ensure!(st.dispatches >= 2, "child was dispatched at least twice, got {}", st.dispatches);
    ensure!(sched_stats(99_999).is_err(), "sched_stats of a nonexistent thread must fail");
    Ok(())
}

#[no_mangle]
pub fn main(args: &[&str]) -> i32 {
    test::run("schedtest", tests![preempt, rr, prio, mlfq, lottery, stride, cfs, percpu, stats], &args[1..])
}
