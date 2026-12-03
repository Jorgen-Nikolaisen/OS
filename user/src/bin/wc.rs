//! wc [FILE...]: count lines, words and bytes.
#![no_std]
#![no_main]
use user_lib::prelude::*;
use user_lib::syscall::read;

fn count(fd: usize) -> (usize, usize, usize) {
    let (mut l, mut w, mut c) = (0, 0, 0);
    let mut in_word = false;
    let mut buf = vec![0u8; 4096];
    while let Ok(n) = read(fd, &mut buf) {
        if n == 0 {
            break;
        }
        for &b in &buf[..n] {
            c += 1;
            if b == b'\n' {
                l += 1;
            }
            if b == b' ' || b == b'\n' || b == b'\t' || b == b'\r' {
                in_word = false;
            } else if !in_word {
                in_word = true;
                w += 1;
            }
        }
    }
    (l, w, c)
}

#[no_mangle]
pub fn main(args: &[&str]) -> i32 {
    if args.len() < 2 {
        let (l, w, c) = count(0);
        println!("{} {} {}", l, w, c);
        return 0;
    }
    for p in &args[1..] {
        match File::open_read(p) {
            Ok(f) => {
                let (l, w, c) = count(f.fd());
                println!("{} {} {} {}", l, w, c, p);
            }
            Err(e) => {
                eprintln!("wc: {}: {}", p, e);
                return 1;
            }
        }
    }
    0
}
