//! mkdir DIR...: create directories.
#![no_std]
#![no_main]
use user_lib::fs;
use user_lib::prelude::*;

#[no_mangle]
pub fn main(args: &[&str]) -> i32 {
    if args.len() < 2 {
        eprintln!("usage: mkdir DIR...");
        return 1;
    }
    let mut status = 0;
    for d in &args[1..] {
        if let Err(e) = fs::mkdir(d) {
            eprintln!("mkdir: {}: {}", d, e);
            status = 1;
        }
    }
    status
}
