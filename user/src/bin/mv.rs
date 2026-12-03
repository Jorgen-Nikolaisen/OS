//! mv SRC DST: rename a file (link + unlink).
#![no_std]
#![no_main]
use user_lib::fs;
use user_lib::prelude::*;

#[no_mangle]
pub fn main(args: &[&str]) -> i32 {
    if args.len() != 3 {
        eprintln!("usage: mv SRC DST");
        return 1;
    }
    if let Err(e) = fs::link(args[1], args[2]) {
        eprintln!("mv: {}: {}", args[2], e);
        return 1;
    }
    if let Err(e) = fs::unlink(args[1]) {
        eprintln!("mv: {}: {}", args[1], e);
        return 1;
    }
    0
}
