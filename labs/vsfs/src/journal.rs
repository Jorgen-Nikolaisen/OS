//! Lab 4, tier 4: journaling (a write-ahead redo log).
//!
//! A file system operation such as "create a file" changes several blocks:
//! the inode, the bitmap, a directory block. If the machine loses power
//! half-way, some of those writes reach the disk and others do not, and the
//! file system is corrupt (try it: tier 1's fsck finds the damage after the
//! crash tests). Journaling makes every operation *atomic*:
//!
//! 1. While an operation runs, its block writes are only remembered here
//!    (`log_write`), not written to their home locations.
//! 2. When the outermost operation ends, `commit`:
//!    1. writes every remembered block into the log area on disk
//!       (block `logstart + 1 + i`),
//!    2. writes the log header (block `logstart`) with the number of blocks
//!       and their home block numbers - **this single block write is the
//!       commit point**,
//!    3. *installs* the blocks: copies each one to its home location,
//!    4. writes the header again with `n = 0` (the log is empty).
//! 3. At mount time, `recover` looks at the header. If it says `n > 0` the
//!    crash happened after a commit point but maybe before installing was
//!    finished: install the logged blocks (again - writing them twice is
//!    harmless), then clear the header.
//!
//! A crash before the commit point leaves the old state (the log header
//! still says n = 0); a crash after it leaves the new state (recovery
//! finishes the job). The disk is assumed to write whole blocks atomically
//! and in the order they are issued.
//!
//! The FS keeps every operation below `LOG_DATA` distinct blocks (it splits
//! big writes), so a transaction always fits in the log.

use crate::layout::{LogHeader, LOG_DATA};
use crate::Block;
use alloc::boxed::Box;
use alloc::vec::Vec;

/// What the journal needs from the layer below: plain block I/O.
pub trait RawDisk {
    fn read(&mut self, bno: u32, buf: &mut Block);
    fn write(&mut self, bno: u32, buf: &Block);
}

pub struct Journal {
    enabled: bool,
    /// First block of the log (the header); data blocks follow it.
    logstart: u32,
    /// Nesting depth of begin_op/end_op.
    depth: usize,
    /// Blocks written by the current transaction, in first-write order.
    /// Writing the same block twice keeps one entry with the latest data
    /// ("absorption").
    pending: Vec<(u32, Box<Block>)>,
    /// Number of transactions committed (for tests and statistics).
    pub commits: u64,
}

impl Journal {
    pub fn new(logstart: u32, enabled: bool) -> Journal {
        Journal { enabled, logstart, depth: 0, pending: Vec::new(), commits: 0 }
    }

    pub fn enabled(&self) -> bool {
        self.enabled
    }

    pub fn begin_op(&mut self) {
        self.depth += 1;
    }

    pub fn in_op(&self) -> bool {
        self.depth > 0
    }

    /// Remember that `bno` should contain `data` once the transaction
    /// commits.
    pub fn log_write(&mut self, bno: u32, data: &Block) {
        assert!(self.in_op(), "log_write outside of a transaction");
        if let Some((_, d)) = self.pending.iter_mut().find(|(b, _)| *b == bno) {
            d.copy_from_slice(data);
            return;
        }
        if self.pending.len() >= LOG_DATA {
            panic!("journal: transaction too big (more than {} blocks)", LOG_DATA);
        }
        self.pending.push((bno, Box::new(*data)));
    }

    /// The not-yet-committed new contents of `bno`, if this transaction
    /// wrote it (the FS must see its own writes).
    pub fn pending(&self, bno: u32) -> Option<&Block> {
        self.pending.iter().find(|(b, _)| *b == bno).map(|(_, d)| &**d)
    }

    /// Number of blocks in the current transaction.
    pub fn pending_len(&self) -> usize {
        self.pending.len()
    }

    /// End an operation; the outermost end commits.
    pub fn end_op(&mut self, disk: &mut dyn RawDisk) {
        assert!(self.depth > 0, "end_op without begin_op");
        self.depth -= 1;
        if self.depth == 0 && !self.pending.is_empty() {
            self.commit(disk);
        }
    }

    /// Write the current transaction to disk atomically (see module docs).
    fn commit(&mut self, disk: &mut dyn RawDisk) {
        // BEGIN SOLUTION
        // 1. the data, into the log
        for (i, (_, data)) in self.pending.iter().enumerate() {
            disk.write(self.logstart + 1 + i as u32, data);
        }
        // 2. the header: the commit point
        let mut h = LogHeader::empty();
        h.n = self.pending.len() as u32;
        for (i, (bno, _)) in self.pending.iter().enumerate() {
            h.blocks[i] = *bno;
        }
        let mut hb = [0u8; crate::BSIZE];
        h.encode(&mut hb);
        disk.write(self.logstart, &hb);
        // 3. install at the home locations
        for (bno, data) in self.pending.iter() {
            disk.write(*bno, data);
        }
        // 4. the log is empty again
        LogHeader::empty().encode(&mut hb);
        disk.write(self.logstart, &hb);
        self.pending.clear();
        self.commits += 1;
        // END SOLUTION
        // STUDENT: // TODO (tier 4): write the log, the header, install, clear the header.
        // STUDENT: // Until then, write the blocks straight home (not crash safe!).
        // STUDENT: for (bno, data) in self.pending.iter() {
        // STUDENT:     disk.write(*bno, data);
        // STUDENT: }
        // STUDENT: self.pending.clear();
        // STUDENT: self.commits += 1;
        // STUDENT: let _ = LogHeader::empty();
    }

    /// Called at mount time: finish a transaction that was committed but
    /// maybe not completely installed before a crash.
    pub fn recover(&mut self, disk: &mut dyn RawDisk) {
        // BEGIN SOLUTION
        let mut hb = [0u8; crate::BSIZE];
        disk.read(self.logstart, &mut hb);
        let h = LogHeader::decode(&hb);
        if h.n == 0 {
            return;
        }
        let n = (h.n as usize).min(LOG_DATA);
        let mut buf = [0u8; crate::BSIZE];
        for i in 0..n {
            disk.read(self.logstart + 1 + i as u32, &mut buf);
            disk.write(h.blocks[i], &buf);
        }
        LogHeader::empty().encode(&mut hb);
        disk.write(self.logstart, &hb);
        // END SOLUTION
        // STUDENT: let _ = disk; // TODO (tier 4)
    }
}
