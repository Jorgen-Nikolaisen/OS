//! pwd: print the current directory.
#![no_std]
#![no_main]
use user_lib::fs;
use user_lib::prelude::*;

#[no_mangle]
pub fn main(_args: &[&str]) -> i32 {
    match fs::getcwd() {
        Ok(p) => {
            println!("{}", p);
            0
        }
        Err(e) => {
            eprintln!("pwd: {}", e);
            1
        }
    }
}
