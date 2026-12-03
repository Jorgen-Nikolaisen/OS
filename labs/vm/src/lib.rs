//! # Lab 2: memory management
//!
//! Two kinds of policy live here, both plain Rust that runs (and is tested)
//! on the host as well as in Niko OS:
//!
//! * [`malloc`] - user-space heap allocators (OSTEP ch. 17, "Free-Space
//!   Management"). Every user program's `Vec`, `String` and `Box` use the
//!   allocator selected with the boot option `malloc=` (`bump` or `freelist`).
//! * [`replace`] - page replacement policies (OSTEP ch. 22, "Beyond Physical
//!   Memory: Policies"), used by the kernel when it swaps pages to disk.
//!
//! The rest of Lab 2 (vmprint, lazy allocation, copy-on-write, swapping) is
//! kernel code in `kernel/src/mm/`. See docs/labs/lab2-memory.md.
#![allow(dead_code)] // the stubs of the student version leave helpers unused until they are implemented
#![cfg_attr(not(feature = "std"), no_std)]

extern crate alloc;

pub mod malloc;
pub mod replace;
