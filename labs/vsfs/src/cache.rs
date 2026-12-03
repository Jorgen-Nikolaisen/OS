//! Lab 4, tier 2: an LRU block cache.
//!
//! Without a cache every block the file system touches is read from the
//! disk - even the root directory's inode on every single path lookup. The
//! cache keeps up to `capacity` recently used blocks in memory.
//!
//! Writes are *write-through*: `Io` always writes to the disk and then calls
//! `put`, so the cache never holds data the disk does not have; evicting a
//! block is simply forgetting it.
//!
//! Replacement policy: **least recently used**. Both `get` (a hit) and `put`
//! count as a use. When a new block is `put` into a full cache, the block
//! whose last use is oldest is evicted.

use crate::Block;
#[allow(unused_imports)]
use alloc::boxed::Box;
#[allow(unused_imports)]
use alloc::vec::Vec;

// BEGIN SOLUTION
struct Entry {
    bno: u32,
    data: Box<Block>,
    last_use: u64,
}
// END SOLUTION

pub struct BlockCache {
    capacity: usize,
    // BEGIN SOLUTION
    entries: Vec<Entry>,
    clock: u64,
    // END SOLUTION
    // STUDENT: // TODO (tier 2): your data structures
}

impl BlockCache {
    /// An empty cache that holds at most `capacity` blocks (capacity > 0).
    pub fn new(capacity: usize) -> BlockCache {
        assert!(capacity > 0);
        // BEGIN SOLUTION
        BlockCache { capacity, entries: Vec::with_capacity(capacity), clock: 0 }
        // END SOLUTION
        // STUDENT: BlockCache { capacity }
    }

    pub fn capacity(&self) -> usize {
        self.capacity
    }

    /// If block `bno` is cached, copy it into `buf`, mark it as the most
    /// recently used block, and return true. Otherwise return false.
    pub fn get(&mut self, bno: u32, buf: &mut Block) -> bool {
        // BEGIN SOLUTION
        self.clock += 1;
        let now = self.clock;
        match self.entries.iter_mut().find(|e| e.bno == bno) {
            Some(e) => {
                e.last_use = now;
                buf.copy_from_slice(&e.data[..]);
                true
            }
            None => false,
        }
        // END SOLUTION
        // STUDENT: let _ = (bno, buf);
        // STUDENT: false // TODO (tier 2)
    }

    /// Store `data` as the contents of block `bno` (replacing an older copy)
    /// and mark it most recently used. If the cache is full and `bno` is not
    /// in it, evict the least recently used block first.
    pub fn put(&mut self, bno: u32, data: &Block) {
        // BEGIN SOLUTION
        self.clock += 1;
        let now = self.clock;
        if let Some(e) = self.entries.iter_mut().find(|e| e.bno == bno) {
            e.data.copy_from_slice(data);
            e.last_use = now;
            return;
        }
        if self.entries.len() == self.capacity {
            let lru = self
                .entries
                .iter()
                .enumerate()
                .min_by_key(|(_, e)| e.last_use)
                .map(|(i, _)| i)
                .unwrap();
            self.entries.swap_remove(lru);
        }
        self.entries.push(Entry { bno, data: Box::new(*data), last_use: now });
        // END SOLUTION
        // STUDENT: let _ = (bno, data); // TODO (tier 2)
    }

    /// Is `bno` cached? (Does not count as a use.)
    pub fn contains(&self, bno: u32) -> bool {
        // BEGIN SOLUTION
        self.entries.iter().any(|e| e.bno == bno)
        // END SOLUTION
        // STUDENT: let _ = bno;
        // STUDENT: false // TODO (tier 2)
    }

    /// Number of cached blocks.
    pub fn len(&self) -> usize {
        // BEGIN SOLUTION
        self.entries.len()
        // END SOLUTION
        // STUDENT: 0 // TODO (tier 2)
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
}
