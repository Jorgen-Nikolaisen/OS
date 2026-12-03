//! cp SRC DST: copy a file.
#![no_std]
#![no_main]
use user_lib::fs;
use user_lib::prelude::*;

#[no_mangle]
pub fn main(args: &[&str]) -> i32 {
    if args.len() != 3 {
        eprintln!("usage: cp SRC DST");
        return 1;
    }
    let data = match fs::read(args[1]) {
        Ok(d) => d,
        Err(e) => {
            eprintln!("cp: {}: {}", args[1], e);
            return 1;
        }
    };
    match fs::write_file(args[2], &data) {
        Ok(()) => 0,
        Err(e) => {
            eprintln!("cp: {}: {}", args[2], e);
            1
        }
    }
}
