//! stat PATH...: show inode information.
#![no_std]
#![no_main]
use user_lib::fs;
use user_lib::prelude::*;

#[no_mangle]
pub fn main(args: &[&str]) -> i32 {
    let mut status = 0;
    for p in &args[1..] {
        match fs::lstat(p).or_else(|_| fs::stat(p)) {
            Ok(s) => println!("{}: inode {} type {:?} links {} size {}", p, s.ino, s.file_type(), s.nlink, s.size),
            Err(e) => {
                eprintln!("stat: {}: {}", p, e);
                status = 1;
            }
        }
    }
    status
}
