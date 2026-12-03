//! echo [-n] ARGS...: print the arguments.
#![no_std]
#![no_main]
use user_lib::prelude::*;

#[no_mangle]
pub fn main(args: &[&str]) -> i32 {
    let (newline, words) = match args.get(1) {
        Some(&"-n") => (false, &args[2..]),
        _ => (true, &args[1..]),
    };
    let s = words.join(" ");
    if newline {
        println!("{}", s);
    } else {
        print!("{}", s);
    }
    0
}
