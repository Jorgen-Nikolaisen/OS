//! # VSFS - the Very Simple File System (Lab 4)
//!
//! The file system of Niko OS, in the spirit of OSTEP chapter 40 and xv6.
//! It is plain Rust on top of a [`BlockDevice`], so the very same code runs
//! in the kernel (on the virtio disk), in the `mkfs` tool (on an image
//! file) and in the host tests (on a disk in memory that can "crash").
//!
//! ## On-disk layout (1 KiB blocks)
//!
//! ```text
//! | 0: boot | 1: super | log (header + LOG_DATA) | inodes | bitmap | data ... |
//! ```
//!
//! * the **superblock** says where everything is ([`layout::SuperBlock`]);
//! * the **log** is used for journaling (Lab 4, tier 4);
//! * **inodes** are 64 bytes each: type, link count, size and 13 block
//!   addresses (11 direct, 1 single-indirect, 1 double-indirect);
//! * the **bitmap** has one bit per block (1 = in use);
//! * **directories** are files of 32-byte entries (inode number + name).
//!
//! ## Layers
//!
//! ```text
//!   Vsfs (fs.rs)         paths, directories, inodes, allocation
//!     |
//!   Io (io.rs)           block reads/writes, transactions
//!     |-- Journal (journal.rs)   write-ahead log        [tier 4]
//!     |-- BlockCache (cache.rs)  LRU cache of blocks    [tier 2]
//!     |
//!   BlockDevice          virtio disk / image file / memory
//! ```
//!
//! ## Lab 4 tasks
//!
//! | tier | task | where | points |
//! |------|------|-------|--------|
//! | 1 | `lseek` system call | `kernel/src/syscall/file.rs` | 5 |
//! | 1 | fsck, part 1: blocks and bitmap | `fsck.rs` | 10 |
//! | 2 | fsck, part 2: inodes and directories | `fsck.rs` | 10 |
//! | 2 | Large files: double-indirect blocks | `fs.rs` (`bmap`, `truncate`) | 10 |
//! | 2 | LRU block cache | `cache.rs` | 15 |
//! | 3 | Symbolic links | `fs.rs` (`symlink`, `readlink`, path lookup) | 20 |
//! | 4 | Journaling and crash recovery | `journal.rs` | 30 |
#![allow(dead_code)] // the stubs of the student version leave helpers unused until they are implemented
#![cfg_attr(not(feature = "std"), no_std)]

extern crate alloc;

pub mod cache;
pub mod fs;
pub mod fsck;
pub mod io;
pub mod journal;
pub mod layout;
#[cfg(feature = "std")]
pub mod testdisk;

pub use abi::{Errno, FileType};
pub use fs::Vsfs;

/// Size of a file system block in bytes.
pub const BSIZE: usize = 1024;

/// One block's worth of bytes.
pub type Block = [u8; BSIZE];

pub type Result<T> = core::result::Result<T, Errno>;

/// A disk: an array of `BSIZE`-byte blocks.
pub trait BlockDevice {
    fn read_block(&mut self, bno: u32, buf: &mut Block);
    fn write_block(&mut self, bno: u32, buf: &Block);
    fn num_blocks(&self) -> u32;
}

/// Mount options.
#[derive(Clone, Copy, Debug)]
pub struct Options {
    /// Blocks kept in the block cache; 0 disables the cache (tier 2).
    pub cache_blocks: usize,
    /// Use the write-ahead log (tier 4).
    pub journal: bool,
}

impl Default for Options {
    fn default() -> Self {
        Options { cache_blocks: 0, journal: false }
    }
}

/// Counters for the `fsstat` system call and the tests.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct IoStats {
    /// Blocks read from / written to the device.
    pub reads: u64,
    pub writes: u64,
    /// Block reads served by the cache / that missed it.
    pub cache_hits: u64,
    pub cache_misses: u64,
}

/// A zeroed block on the heap (blocks are too big to pass around on small
/// kernel stacks).
pub fn new_block() -> alloc::boxed::Box<Block> {
    alloc::boxed::Box::new([0u8; BSIZE])
}
