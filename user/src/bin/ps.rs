//! ps: list threads (pid, tid, state, cpu, nice, ticks, memory, name).
#![no_std]
#![no_main]
use user_lib::abi::pstate;
use user_lib::prelude::*;
use user_lib::process;

#[no_mangle]
pub fn main(_args: &[&str]) -> i32 {
    println!("  PID   TID  PPID STATE     CPU NICE  TICKS  PAGES NAME   (scheduler: {})", process::sched_policy());
    let mut rows = process::getprocs();
    rows.sort_by_key(|r| (r.pid, r.tid));
    for r in rows {
        let cpu = if r.cpu >= 0 { format!("{}", r.cpu) } else { String::from("-") };
        println!(
            "{:>5} {:>5} {:>5} {:<9} {:>3} {:>4} {:>6} {:>6} {}",
            r.pid, r.tid, r.ppid, pstate::name(r.state), cpu, r.nice, r.ticks, r.mem_pages, r.name()
        );
    }
    0
}
