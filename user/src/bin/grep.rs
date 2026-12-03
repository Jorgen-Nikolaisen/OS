//! grep PATTERN [FILE...]: print lines containing PATTERN (a plain string).
#![no_std]
#![no_main]
use user_lib::io::read_line_fd;
use user_lib::prelude::*;

fn scan(fd: usize, pat: &str, name: Option<&str>) -> bool {
    let mut found = false;
    while let Some(line) = read_line_fd(fd) {
        if line.contains(pat) {
            found = true;
            match name {
                Some(n) => println!("{}:{}", n, line),
                None => println!("{}", line),
            }
        }
    }
    found
}

#[no_mangle]
pub fn main(args: &[&str]) -> i32 {
    if args.len() < 2 {
        eprintln!("usage: grep PATTERN [FILE...]");
        return 2;
    }
    let pat = args[1];
    let mut found = false;
    if args.len() == 2 {
        found = scan(0, pat, None);
    } else {
        let many = args.len() > 3;
        for p in &args[2..] {
            match File::open_read(p) {
                Ok(f) => found |= scan(f.fd(), pat, if many { Some(p) } else { None }),
                Err(e) => eprintln!("grep: {}: {}", p, e),
            }
        }
    }
    if found { 0 } else { 1 }
}
