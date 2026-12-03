//! free: physical memory and swap usage.
#![no_std]
#![no_main]
use user_lib::prelude::*;
use user_lib::process;

#[no_mangle]
pub fn main(_args: &[&str]) -> i32 {
    let m = process::memstat();
    let used = m.total_frames - m.free_frames;
    println!("frames: {} total, {} used, {} free ({} KiB free)", m.total_frames, used, m.free_frames, m.free_frames * 4);
    if m.swap_total > 0 {
        println!("swap:   {} slots, {} used ({} KiB)", m.swap_total, m.swap_used, m.swap_used * 4);
    }
    0
}
