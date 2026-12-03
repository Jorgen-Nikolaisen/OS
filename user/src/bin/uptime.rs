//! uptime: time since boot.
#![no_std]
#![no_main]
use user_lib::prelude::*;
use user_lib::process;

#[no_mangle]
pub fn main(_args: &[&str]) -> i32 {
    let t = process::time_us();
    println!("up {}.{:03} s", t / 1_000_000, (t / 1000) % 1000);
    0
}
