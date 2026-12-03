//! touch FILE...: create empty files (if they do not exist).
#![no_std]
#![no_main]
use user_lib::abi::open::*;
use user_lib::prelude::*;

#[no_mangle]
pub fn main(args: &[&str]) -> i32 {
    let mut status = 0;
    for p in &args[1..] {
        if let Err(e) = File::open(p, O_WRONLY | O_CREAT) {
            eprintln!("touch: {}: {}", p, e);
            status = 1;
        }
    }
    status
}
