//! time COMMAND [ARGS...]: run a command and report how long it took.
#![no_std]
#![no_main]
use user_lib::prelude::*;
use user_lib::process;

#[no_mangle]
pub fn main(args: &[&str]) -> i32 {
    if args.len() < 2 {
        eprintln!("usage: time COMMAND [ARGS...]");
        return 1;
    }
    let path = if args[1].contains('/') { String::from(args[1]) } else { format!("/bin/{}", args[1]) };
    let t0 = process::time_us();
    let pid = match process::spawn(&path, &args[1..]) {
        Ok(p) => p,
        Err(e) => {
            eprintln!("time: {}", e);
            return 1;
        }
    };
    let st = match process::waitpid(Some(pid), false) {
        Ok(Some((_, st))) => st,
        _ => 1,
    };
    let dt = process::time_us() - t0;
    eprintln!("real {}.{:03} s", dt / 1_000_000, (dt / 1000) % 1000);
    st
}
