//! rm PATH...: remove files, links and empty directories.
#![no_std]
#![no_main]
use user_lib::fs;
use user_lib::prelude::*;

#[no_mangle]
pub fn main(args: &[&str]) -> i32 {
    if args.len() < 2 {
        eprintln!("usage: rm PATH...");
        return 1;
    }
    let mut status = 0;
    for p in &args[1..] {
        if let Err(e) = fs::unlink(p) {
            eprintln!("rm: {}: {}", p, e);
            status = 1;
        }
    }
    status
}
