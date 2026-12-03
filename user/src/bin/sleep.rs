//! sleep MS: sleep for MS milliseconds.
#![no_std]
#![no_main]
use user_lib::prelude::*;
use user_lib::process;

#[no_mangle]
pub fn main(args: &[&str]) -> i32 {
    let ms: u64 = args.get(1).and_then(|a| a.parse().ok()).unwrap_or(1000);
    match process::sleep_ms(ms) {
        Ok(()) => 0,
        Err(e) => {
            eprintln!("sleep: {}", e);
            1
        }
    }
}
