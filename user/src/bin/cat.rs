//! cat [FILE...]: concatenate files (or standard input) to standard output.
#![no_std]
#![no_main]
use user_lib::io::write_all;
use user_lib::prelude::*;
use user_lib::syscall::read;

fn copy(fd: usize) -> Result<(), user_lib::abi::Errno> {
    let mut buf = vec![0u8; 4096];
    loop {
        let n = read(fd, &mut buf)?;
        if n == 0 {
            return Ok(());
        }
        write_all(1, &buf[..n])?;
    }
}

#[no_mangle]
pub fn main(args: &[&str]) -> i32 {
    if args.len() < 2 {
        return if copy(0).is_ok() { 0 } else { 1 };
    }
    let mut status = 0;
    for path in &args[1..] {
        match File::open_read(path) {
            Ok(f) => {
                if let Err(e) = copy(f.fd()) {
                    eprintln!("cat: {}: {}", path, e);
                    status = 1;
                }
            }
            Err(e) => {
                eprintln!("cat: {}: {}", path, e);
                status = 1;
            }
        }
    }
    status
}
