//! `user_lib`: the standard library of Niko OS user programs.
//!
//! A program is a binary in `user/src/bin/` that looks like this:
//!
//! ```ignore
//! #![no_std]
//! #![no_main]
//! use user_lib::prelude::*;
//!
//! #[no_mangle]
//! pub fn main(args: &[&str]) -> i32 {
//!     println!("hello from {}", args[0]);
//!     0
//! }
//! ```
//!
//! `_start` (below) sets up the heap, collects `argv`, calls `main`, and
//! exits with its return value.
#![no_std]

extern crate alloc;

pub mod fs;
mod heap;
pub mod io;
pub mod process;
pub mod sync;
pub mod syscall;
pub mod test;
pub mod thread;

pub use abi;
#[doc(hidden)]
pub use alloc::format as __format;
pub use heap::{allocator_name, stats as heap_stats};

/// Everything most programs need.
pub mod prelude {
    pub use crate::fs::File;
    pub use crate::{ensure, ensure_eq, eprint, eprintln, print, println, tests, try_or};
    pub use alloc::boxed::Box;
    pub use alloc::format;
    pub use alloc::string::{String, ToString};
    pub use alloc::vec;
    pub use alloc::vec::Vec;
}

use alloc::vec::Vec;

core::arch::global_asm!(
    r#"
    .section .text.entry
    .global _start
_start:
    mv    s0, zero          # end of the frame-pointer chain
    call  __user_start      # a0 = argc, a1 = argv (set up by exec)
1:  j     1b
    "#
);

#[no_mangle]
extern "C" fn __user_start(argc: usize, argv: *const *const u8) -> ! {
    heap::init();
    let mut args: Vec<&'static str> = Vec::with_capacity(argc);
    for i in 0..argc {
        unsafe {
            let p = *argv.add(i);
            let mut n = 0;
            while *p.add(n) != 0 {
                n += 1;
            }
            let bytes = core::slice::from_raw_parts(p, n);
            args.push(core::str::from_utf8(bytes).unwrap_or("?"));
        }
    }
    extern "Rust" {
        fn main(args: &[&str]) -> i32;
    }
    let code = unsafe { main(&args) };
    syscall::exit(code)
}

#[panic_handler]
fn panic(info: &core::panic::PanicInfo) -> ! {
    eprintln!("panic in pid {}: {}", process::getpid(), info);
    syscall::exit(abi::exit::PANIC)
}
