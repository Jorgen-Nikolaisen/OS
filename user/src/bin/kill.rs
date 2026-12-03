//! kill PID...: kill processes.
#![no_std]
#![no_main]
use user_lib::prelude::*;
use user_lib::process;

#[no_mangle]
pub fn main(args: &[&str]) -> i32 {
    if args.len() < 2 {
        eprintln!("usage: kill PID...");
        return 1;
    }
    let mut status = 0;
    for a in &args[1..] {
        match a.parse::<usize>() {
            Ok(pid) => {
                if let Err(e) = process::kill(pid) {
                    eprintln!("kill: {}: {}", pid, e);
                    status = 1;
                }
            }
            Err(_) => {
                eprintln!("kill: bad pid '{}'", a);
                status = 1;
            }
        }
    }
    status
}
