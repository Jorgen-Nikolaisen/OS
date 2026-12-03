//! Disks for testing on the host.

use crate::{Block, BlockDevice, BSIZE};
use std::vec::Vec;

/// A disk in memory.
#[derive(Clone)]
pub struct MemDisk {
    pub blocks: Vec<Block>,
}

impl MemDisk {
    pub fn new(nblocks: u32) -> MemDisk {
        MemDisk { blocks: vec![[0u8; BSIZE]; nblocks as usize] }
    }
}

impl BlockDevice for MemDisk {
    fn read_block(&mut self, bno: u32, buf: &mut Block) {
        buf.copy_from_slice(&self.blocks[bno as usize]);
    }
    fn write_block(&mut self, bno: u32, buf: &Block) {
        self.blocks[bno as usize].copy_from_slice(buf);
    }
    fn num_blocks(&self) -> u32 {
        self.blocks.len() as u32
    }
}

/// A disk that "loses power" after a given number of writes: every later
/// write is silently dropped, as if the machine had died at that moment.
/// After the "crash", `into_disk()` gives the surviving disk, which can be
/// mounted again to see what recovery makes of it.
#[derive(Clone)]
pub struct CrashDisk {
    pub disk: MemDisk,
    /// Writes that reached the disk so far.
    pub writes: u64,
    /// Crash after this many writes (None = never).
    pub crash_after: Option<u64>,
}

impl CrashDisk {
    pub fn new(disk: MemDisk, crash_after: Option<u64>) -> CrashDisk {
        CrashDisk { disk, writes: 0, crash_after }
    }

    pub fn crashed(&self) -> bool {
        matches!(self.crash_after, Some(n) if self.writes >= n)
    }

    pub fn into_disk(self) -> MemDisk {
        self.disk
    }
}

impl BlockDevice for CrashDisk {
    fn read_block(&mut self, bno: u32, buf: &mut Block) {
        self.disk.read_block(bno, buf)
    }
    fn write_block(&mut self, bno: u32, buf: &Block) {
        if self.crashed() {
            return;
        }
        self.disk.write_block(bno, buf);
        self.writes += 1;
    }
    fn num_blocks(&self) -> u32 {
        self.disk.num_blocks()
    }
}
