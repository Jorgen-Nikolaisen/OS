//! Kernel configuration from the boot command line (QEMU `-append "..."`).
//!
//! Format: `key=value key2 ... -- init command line`
//!
//! Everything before `--` configures the kernel; everything after it is the
//! command that `/init` should run instead of the interactive shell (this is
//! how the test scripts run one test per boot). Known keys:
//!
//! | key           | meaning                                              |
//! |---------------|------------------------------------------------------|
//! | `sched=NAME`  | scheduling policy (fifo, rr, prio, mlfq, lottery, stride, cfs, percpu) |
//! | `cpus=N`      | use at most N harts                                  |
//! | `loglevel=L`  | error, warn, info, debug, trace                      |
//! | `ktest[=pat]` | run the in-kernel test suite (optionally filtered)   |
//! | `vm.lazy`     | lazy heap allocation (Lab 2)                         |
//! | `vm.cow`      | copy-on-write fork (Lab 2)                           |
//! | `vm.swap`     | swapping to disk (Lab 2)                             |
//! | `vm.policy=P` | page replacement policy (Lab 2)                      |
//! | `fs.cache`    | block cache (Lab 4)                                  |
//! | `fs.journal`  | journaling (Lab 4)                                   |
//! | `fs.crash_after=N` | simulate a power failure after N disk writes (Lab 4) |
//! | `malloc=NAME` | user-space allocator: bump (default) or freelist (Lab 2) |
//!
//! User programs can read any key with the `kconfig` syscall.
#![allow(dead_code)] // a toolbox: not every helper is used (yet)

use crate::sync::Once;
use alloc::string::String;
use alloc::vec::Vec;

pub struct Config {
    /// The complete command line.
    pub raw: String,
    /// `(key, value)` pairs before `--`; flags without `=` get value "1".
    pub opts: Vec<(String, String)>,
    /// What comes after `--`.
    pub init_cmd: String,
}

static CONFIG: Once<Config> = Once::new();

pub fn init(bootargs: &str) {
    let (kern, init_cmd) = match bootargs.find("--") {
        Some(i) => (&bootargs[..i], bootargs[i + 2..].trim()),
        None => (bootargs, ""),
    };
    let mut opts = Vec::new();
    for tok in kern.split_whitespace() {
        match tok.split_once('=') {
            Some((k, v)) => opts.push((String::from(k), String::from(v))),
            None => opts.push((String::from(tok), String::from("1"))),
        }
    }
    CONFIG.set(Config { raw: String::from(bootargs), opts, init_cmd: String::from(init_cmd) });
}

/// Value of `key`, if given.
pub fn get(key: &str) -> Option<&'static str> {
    let c = CONFIG.get()?;
    c.opts.iter().rev().find(|(k, _)| k == key).map(|(_, v)| v.as_str())
}

/// Is boolean option `key` switched on? (`key`, `key=1`, `key=on`, ...)
pub fn flag(key: &str) -> bool {
    matches!(get(key), Some("1") | Some("on") | Some("yes") | Some("true"))
}

pub fn get_or(key: &str, default: &'static str) -> &'static str {
    get(key).unwrap_or(default)
}

pub fn get_usize(key: &str) -> Option<usize> {
    get(key).and_then(|v| v.parse().ok())
}

/// The command line `/init` should run (empty = interactive shell).
pub fn init_cmd() -> &'static str {
    CONFIG.get().map(|c| c.init_cmd.as_str()).unwrap_or("")
}

pub fn raw() -> &'static str {
    CONFIG.get().map(|c| c.raw.as_str()).unwrap_or("")
}
