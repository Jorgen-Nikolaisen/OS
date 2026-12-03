//! Block I/O for the file system: device + optional cache + journal.

use crate::cache::BlockCache;
use crate::journal::{Journal, RawDisk};
use crate::{Block, BlockDevice, IoStats, Options};

pub struct Io<D: BlockDevice> {
    pub dev: D,
    pub cache: Option<BlockCache>,
    pub journal: Journal,
    pub stats: IoStats,
}

/// The device as seen through the cache (what the journal writes to).
struct Raw<'a, D: BlockDevice> {
    dev: &'a mut D,
    cache: &'a mut Option<BlockCache>,
    stats: &'a mut IoStats,
}

impl<D: BlockDevice> RawDisk for Raw<'_, D> {
    fn read(&mut self, bno: u32, buf: &mut Block) {
        if let Some(c) = self.cache.as_mut() {
            if c.get(bno, buf) {
                self.stats.cache_hits += 1;
                return;
            }
            self.stats.cache_misses += 1;
        }
        assert!(bno < self.dev.num_blocks(), "vsfs: read of block {} beyond the end of the disk", bno);
        self.dev.read_block(bno, buf);
        self.stats.reads += 1;
        if let Some(c) = self.cache.as_mut() {
            c.put(bno, buf);
        }
    }

    fn write(&mut self, bno: u32, buf: &Block) {
        assert!(bno < self.dev.num_blocks(), "vsfs: write of block {} beyond the end of the disk", bno);
        self.dev.write_block(bno, buf);
        self.stats.writes += 1;
        if let Some(c) = self.cache.as_mut() {
            c.put(bno, buf);
        }
    }
}

impl<D: BlockDevice> Io<D> {
    pub fn new(dev: D, logstart: u32, opts: Options) -> Io<D> {
        let cache = if opts.cache_blocks > 0 { Some(BlockCache::new(opts.cache_blocks)) } else { None };
        Io { dev, cache, journal: Journal::new(logstart, opts.journal), stats: IoStats::default() }
    }

    fn raw(&mut self) -> Raw<'_, D> {
        Raw { dev: &mut self.dev, cache: &mut self.cache, stats: &mut self.stats }
    }

    /// Read block `bno` (seeing this transaction's own writes).
    pub fn read(&mut self, bno: u32, buf: &mut Block) {
        if let Some(d) = self.journal.pending(bno) {
            buf.copy_from_slice(d);
            return;
        }
        self.raw().read(bno, buf);
    }

    /// Write block `bno`: into the journal if journaling, else to the disk.
    pub fn write(&mut self, bno: u32, buf: &Block) {
        if self.journal.enabled() && self.journal.in_op() {
            self.journal.log_write(bno, buf);
        } else {
            self.raw().write(bno, buf);
        }
    }

    /// The current contents of `bno` *without* using the cache or counting
    /// the read - for statistics (fsstat, df), which must not disturb what
    /// they measure. Correct because the cache is write-through: the disk
    /// always has what the cache has.
    pub fn peek(&mut self, bno: u32, buf: &mut Block) {
        if let Some(d) = self.journal.pending(bno) {
            buf.copy_from_slice(d);
            return;
        }
        self.dev.read_block(bno, buf);
    }

    pub fn begin_op(&mut self) {
        self.journal.begin_op();
    }

    pub fn end_op(&mut self) {
        let Io { dev, cache, journal, stats } = self;
        let mut raw = Raw { dev, cache, stats };
        journal.end_op(&mut raw);
    }

    pub fn recover(&mut self) {
        let Io { dev, cache, journal, stats } = self;
        let mut raw = Raw { dev, cache, stats };
        journal.recover(&mut raw);
    }
}
