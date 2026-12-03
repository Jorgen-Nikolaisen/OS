//! df: file system usage and I/O counters.
#![no_std]
#![no_main]
use user_lib::fs;
use user_lib::prelude::*;

#[no_mangle]
pub fn main(_args: &[&str]) -> i32 {
    let s = fs::fsstat();
    println!("free: {} blocks ({} KiB), {} inodes", s.free_blocks, s.free_blocks, s.free_inodes);
    println!("disk: {} reads, {} writes; cache: {} hits, {} misses", s.disk_reads, s.disk_writes, s.cache_hits, s.cache_misses);
    0
}
