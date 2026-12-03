//! spin [SECONDS]: burn CPU (handy for watching the scheduler with ps).
#![no_std]
#![no_main]
use user_lib::prelude::*;
use user_lib::process;

#[no_mangle]
pub fn main(args: &[&str]) -> i32 {
    let secs: u64 = args.get(1).and_then(|a| a.parse().ok()).unwrap_or(5);
    let t0 = process::time_us();
    let mut n: u64 = 0;
    while process::time_us() - t0 < secs * 1_000_000 {
        for _ in 0..10_000 {
            n = core::hint::black_box(n.wrapping_add(1));
        }
    }
    println!("spin: {} M iterations in {} s", n / 1_000_000, secs);
    0
}
