//! A tiny test harness for user-space test programs.
//!
//! Every test runs in its own forked child process, so a test that crashes
//! (segfault, panic) or hangs only fails itself. Output matches the kernel
//! tests and `cargo test`, which is what tools/grade.py parses:
//!
//! ```text
//! running 3 tests
//! test usertests::fork_wait ... ok
//! test usertests::pipe_data ... FAILED: expected 4096 bytes, got 4095
//! test result: 2 passed; 1 failed
//! ```
//!
//! ```ignore
//! fn my_test() -> TestResult { ensure!(1 + 1 == 2, "math is broken"); Ok(()) }
//! test::run("mysuite", tests![my_test], args)
//! ```

use crate::fs::pipe;
use crate::process::{describe_status, exit, fork, kill, sleep_ms, time_us, waitpid};
use crate::println;
use alloc::string::String;

pub type TestResult = Result<(), String>;
pub type TestFn = fn() -> TestResult;

pub struct Test {
    pub name: &'static str,
    pub f: TestFn,
}

/// `tests![a, b, c]` builds a `&[Test]` from test function names.
#[macro_export]
macro_rules! tests {
    ($($f:ident),* $(,)?) => {
        &[$($crate::test::Test { name: stringify!($f), f: $f }),*]
    };
}

/// `ensure!(cond, "fmt", args..)`: fail the test unless `cond`.
#[macro_export]
macro_rules! ensure {
    ($cond:expr, $($arg:tt)+) => {
        if !$cond {
            return Err($crate::__format!($($arg)+));
        }
    };
}

/// `ensure_eq!(a, b, "context")`
#[macro_export]
macro_rules! ensure_eq {
    ($a:expr, $b:expr, $($arg:tt)+) => {{
        let (a, b) = (&$a, &$b);
        if a != b {
            return Err($crate::__format!("{}: {:?} != {:?}", $crate::__format!($($arg)+), a, b));
        }
    }};
}

/// `try_or!(expr, "context")`: unwrap a Result, failing the test on Err.
#[macro_export]
macro_rules! try_or {
    ($e:expr, $($arg:tt)+) => {
        match $e {
            Ok(v) => v,
            Err(err) => return Err($crate::__format!("{}: {:?}", $crate::__format!($($arg)+), err)),
        }
    };
}

/// Per-test time limit.
pub const DEFAULT_TIMEOUT_MS: u64 = 60_000;

/// Run `tests` (those whose name contains one of `filters`, or all if
/// `filters` is empty). Returns the number of failures (use it as the exit
/// status).
pub fn run(suite: &str, tests: &[Test], filters: &[&str]) -> i32 {
    run_with_timeout(suite, tests, filters, DEFAULT_TIMEOUT_MS)
}

pub fn run_with_timeout(suite: &str, tests: &[Test], filters: &[&str], timeout_ms: u64) -> i32 {
    let selected: alloc::vec::Vec<&Test> = tests
        .iter()
        .filter(|t| filters.is_empty() || filters.iter().any(|f| t.name.contains(f)))
        .collect();
    println!("running {} tests", selected.len());
    let mut passed = 0;
    let mut failed = 0;
    for t in selected {
        // Print the whole line at the end, so kernel messages produced
        // while the test runs (e.g. "segmentation fault") do not split it.
        match run_one(t, timeout_ms) {
            Ok(()) => {
                println!("test {}::{} ... ok", suite, t.name);
                passed += 1;
            }
            Err(msg) => {
                println!("test {}::{} ... FAILED: {}", suite, t.name, msg);
                failed += 1;
            }
        }
    }
    println!("test result: {} passed; {} failed", passed, failed);
    failed
}

fn run_one(t: &Test, timeout_ms: u64) -> TestResult {
    let (r, w) = pipe().map_err(|e| alloc::format!("pipe: {}", e))?;
    let pid = fork().map_err(|e| alloc::format!("fork: {}", e))?;
    if pid == 0 {
        drop(r);
        match (t.f)() {
            Ok(()) => exit(0),
            Err(msg) => {
                let _ = w.write_all(msg.as_bytes());
                exit(1)
            }
        }
    }
    drop(w);
    let start = time_us();
    let status = loop {
        match waitpid(Some(pid), true) {
            Ok(Some((_, st))) => break st,
            Ok(None) => {}
            Err(e) => return Err(alloc::format!("wait: {}", e)),
        }
        if time_us() - start > timeout_ms * 1000 {
            let _ = kill(pid);
            let _ = waitpid(Some(pid), false);
            return Err(alloc::format!("timed out after {} s", timeout_ms / 1000));
        }
        let _ = sleep_ms(2);
    };
    let msg = r.read_to_string().unwrap_or_default();
    match status {
        0 => Ok(()),
        1 => Err(msg),
        s => Err(match describe_status(s) {
            Some(d) => alloc::format!("test crashed ({}){}{}", d, if msg.is_empty() { "" } else { ": " }, msg),
            None => alloc::format!("test exited with status {}", s),
        }),
    }
}
