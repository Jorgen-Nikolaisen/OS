//! Console I/O: `print!`, `println!`, `eprintln!` and line input.
//!
//! Each `print!` call is formatted into a small buffer and written with as
//! few `write` system calls as possible, so output from different threads
//! or processes interleaves at line granularity rather than per character.

use crate::syscall;
use alloc::string::String;
use alloc::vec::Vec;
use core::fmt::{self, Write};

pub const STDIN: usize = 0;
pub const STDOUT: usize = 1;
pub const STDERR: usize = 2;

struct BufWriter {
    fd: usize,
    buf: [u8; 512],
    len: usize,
}

impl BufWriter {
    fn flush(&mut self) {
        let mut off = 0;
        while off < self.len {
            match syscall::write(self.fd, &self.buf[off..self.len]) {
                Ok(0) | Err(_) => break,
                Ok(n) => off += n,
            }
        }
        self.len = 0;
    }
}

impl Write for BufWriter {
    fn write_str(&mut self, s: &str) -> fmt::Result {
        for &b in s.as_bytes() {
            if self.len == self.buf.len() {
                self.flush();
            }
            self.buf[self.len] = b;
            self.len += 1;
        }
        Ok(())
    }
}

#[doc(hidden)]
pub fn _print(fd: usize, args: fmt::Arguments) {
    let mut w = BufWriter { fd, buf: [0; 512], len: 0 };
    let _ = w.write_fmt(args);
    w.flush();
}

#[macro_export]
macro_rules! print {
    ($($arg:tt)*) => { $crate::io::_print($crate::io::STDOUT, format_args!($($arg)*)) };
}

#[macro_export]
macro_rules! println {
    () => { $crate::print!("\n") };
    ($($arg:tt)*) => { $crate::io::_print($crate::io::STDOUT, format_args!("{}\n", format_args!($($arg)*))) };
}

#[macro_export]
macro_rules! eprint {
    ($($arg:tt)*) => { $crate::io::_print($crate::io::STDERR, format_args!($($arg)*)) };
}

#[macro_export]
macro_rules! eprintln {
    () => { $crate::eprint!("\n") };
    ($($arg:tt)*) => { $crate::io::_print($crate::io::STDERR, format_args!("{}\n", format_args!($($arg)*))) };
}

/// Write raw bytes to a file descriptor (retrying short writes).
pub fn write_all(fd: usize, mut data: &[u8]) -> Result<(), abi::Errno> {
    while !data.is_empty() {
        let n = syscall::write(fd, data)?;
        if n == 0 {
            return Err(abi::Errno::EIO);
        }
        data = &data[n..];
    }
    Ok(())
}

/// Read one line (without the newline) from `fd`. Returns None at end of
/// file. Reads byte by byte so it never consumes input past the newline.
pub fn read_line_fd(fd: usize) -> Option<String> {
    let mut line: Vec<u8> = Vec::new();
    let mut c = [0u8; 1];
    loop {
        match syscall::read(fd, &mut c) {
            Ok(1) => {
                if c[0] == b'\n' {
                    break;
                }
                line.push(c[0]);
            }
            _ => {
                if line.is_empty() {
                    return None;
                }
                break;
            }
        }
    }
    Some(String::from_utf8_lossy(&line).into_owned())
}

/// Read one line from standard input.
pub fn read_line() -> Option<String> {
    read_line_fd(STDIN)
}
