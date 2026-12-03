//! In-kernel test suite: `make ktest` (boot option `ktest`, or
//! `ktest=pattern` to run only tests whose name contains `pattern`).
//!
//! Tests run in a kernel thread, so they may sleep, spawn threads and use
//! the disk. Output format (parsed by tools/grade.py):
//!
//! ```text
//! test pmm::alloc_is_page_aligned ... ok
//! test sync::spinlock_counter ... FAILED: lost updates: 3999 != 4000
//! test result: 41 passed; 1 failed
//! ```

mod fs;
mod mm;
mod sched;
mod sync;

use crate::println;

pub type TestFn = fn() -> Result<(), &'static str>;

pub struct TestCase {
    pub name: &'static str,
    pub func: TestFn,
}

/// Run `tests`, print a summary, and power off (exit code = #failures).
pub fn run_tests(tests: &[&[TestCase]], filter: &str) -> ! {
    let selected: alloc::vec::Vec<&TestCase> =
        tests.iter().flat_map(|s| s.iter()).filter(|t| filter.is_empty() || t.name.contains(filter)).collect();
    println!("running {} tests", selected.len());

    let mut passed = 0usize;
    let mut failed = 0usize;
    for t in selected {
        crate::print!("test {} ... ", t.name);
        let heap_before = crate::mm::heap::stats().0;
        match (t.func)() {
            Ok(()) => {
                println!("ok");
                passed += 1;
            }
            Err(msg) => {
                println!("FAILED: {msg}");
                failed += 1;
            }
        }
        let heap_after = crate::mm::heap::stats().0;
        if heap_after > heap_before + 64 * 1024 {
            println!("  (note: heap grew by {} bytes during this test)", heap_after - heap_before);
        }
    }

    println!("test result: {passed} passed; {failed} failed");

    if failed == 0 {
        crate::qemu_exit::exit_success(0);
    } else {
        crate::qemu_exit::exit_failure(failed as u16);
    }
}

/// Entry point of the `ktest` kernel thread.
pub fn ktest_main(_: usize) {
    let filter = match crate::config::get("ktest") {
        Some("1") | None => "",
        Some(f) => f,
    };
    // The file system tests need the disk mounted.
    crate::fs::init();
    run_tests(&[mm::TESTS, sync::TESTS, sched::TESTS, fs::TESTS], filter);
}

/// `check!(cond, "message")`: fail the test with `message` unless `cond`.
#[macro_export]
macro_rules! check {
    ($cond:expr, $msg:expr) => {
        if !$cond {
            return Err($msg);
        }
    };
}
