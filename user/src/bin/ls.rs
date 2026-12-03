//! ls [-l] [PATH...]: list directory contents.
#![no_std]
#![no_main]
use user_lib::abi::FileType;
use user_lib::fs;
use user_lib::prelude::*;

fn list(path: &str, long: bool) -> i32 {
    let st = match fs::lstat(path).or_else(|_| fs::stat(path)) {
        Ok(s) => s,
        Err(e) => {
            eprintln!("ls: {}: {}", path, e);
            return 1;
        }
    };
    if st.file_type() != FileType::Dir {
        println!("{}", path);
        return 0;
    }
    let mut entries = match fs::read_dir(path) {
        Ok(e) => e,
        Err(e) => {
            eprintln!("ls: {}: {}", path, e);
            return 1;
        }
    };
    entries.sort_by(|a, b| a.name().cmp(b.name()));
    for e in entries {
        if long {
            let full = format!("{}/{}", path.trim_end_matches('/'), e.name());
            let s = fs::lstat(&full).or_else(|_| fs::stat(&full));
            let kind = FileType::from_u16(e.kind);
            let (nlink, size) = s.map(|s| (s.nlink, s.size)).unwrap_or((0, 0));
            let mut line = format!("{} {:>5} {:>2} {:>8}  {}", fs::file_type_char(kind), e.ino, nlink, size, e.name());
            if kind == FileType::Symlink {
                if let Ok(t) = fs::readlink(&full) {
                    line.push_str(&format!(" -> {}", t));
                }
            }
            println!("{}", line);
        } else {
            println!("{}", e.name());
        }
    }
    0
}

#[no_mangle]
pub fn main(args: &[&str]) -> i32 {
    let long = args.iter().any(|a| *a == "-l");
    let paths: Vec<&str> = args[1..].iter().copied().filter(|a| *a != "-l").collect();
    if paths.is_empty() {
        return list(".", long);
    }
    let mut status = 0;
    for p in paths {
        status |= list(p, long);
    }
    status
}
