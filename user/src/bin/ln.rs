//! ln [-s] TARGET LINK: make a hard link (or, with -s, a symbolic link).
#![no_std]
#![no_main]
use user_lib::fs;
use user_lib::prelude::*;

#[no_mangle]
pub fn main(args: &[&str]) -> i32 {
    let (sym, rest) = if args.get(1) == Some(&"-s") { (true, &args[2..]) } else { (false, &args[1..]) };
    if rest.len() != 2 {
        eprintln!("usage: ln [-s] TARGET LINK");
        return 1;
    }
    let r = if sym { fs::symlink(rest[0], rest[1]) } else { fs::link(rest[0], rest[1]) };
    match r {
        Ok(()) => 0,
        Err(e) => {
            eprintln!("ln: {}: {}", rest[1], e);
            1
        }
    }
}
