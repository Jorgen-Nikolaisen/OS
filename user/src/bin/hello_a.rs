#![no_std]
#![no_main]

use user_lib::prelude::*;
use user_lib::process::yield_now;

/// The original two-process demo: run `hello_a & hello_b` in the shell and
/// watch the scheduler interleave them.
#[no_mangle]
pub fn main(_args: &[&str]) -> i32 {
    for _ in 0..3 {
        println!("hello A");
        yield_now();
    }
    0
}
