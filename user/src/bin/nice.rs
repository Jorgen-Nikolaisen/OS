//! nice N COMMAND [ARGS...]: run COMMAND with nice value N (-20..19).
#![no_std]
#![no_main]
use user_lib::prelude::*;
use user_lib::process;

#[no_mangle]
pub fn main(args: &[&str]) -> i32 {
    if args.len() < 3 {
        eprintln!("usage: nice N COMMAND [ARGS...]");
        return 1;
    }
    let n: i32 = match args[1].parse() {
        Ok(n) => n,
        Err(_) => {
            eprintln!("nice: bad value '{}'", args[1]);
            return 1;
        }
    };
    if let Err(e) = process::set_nice(0, n) {
        eprintln!("nice: {}", e);
        return 1;
    }
    let path = if args[2].contains('/') { String::from(args[2]) } else { format!("/bin/{}", args[2]) };
    let e = process::exec(&path, &args[2..]);
    eprintln!("nice: {}: {}", args[2], e);
    127
}
