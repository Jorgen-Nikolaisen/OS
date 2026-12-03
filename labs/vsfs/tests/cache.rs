//! Lab 4, tier 2: the LRU block cache.
//!     cargo test --test cache

mod common;
use common::*;
use vsfs::cache::BlockCache;
use vsfs::{Options, BSIZE};

fn blk(v: u8) -> [u8; BSIZE] {
    [v; BSIZE]
}

#[test]
fn miss_then_hit() {
    let mut c = BlockCache::new(4);
    let mut buf = [0u8; BSIZE];
    assert!(!c.get(7, &mut buf), "empty cache cannot hit");
    c.put(7, &blk(7));
    assert!(c.get(7, &mut buf));
    assert_eq!(buf, blk(7));
    assert_eq!(c.len(), 1);
    assert!(c.contains(7));
    assert!(!c.contains(8));
}

#[test]
fn put_replaces_old_contents() {
    let mut c = BlockCache::new(4);
    let mut buf = [0u8; BSIZE];
    c.put(3, &blk(1));
    c.put(3, &blk(2));
    assert_eq!(c.len(), 1, "the same block must not be cached twice");
    assert!(c.get(3, &mut buf));
    assert_eq!(buf, blk(2));
}

#[test]
fn never_exceeds_capacity() {
    let mut c = BlockCache::new(5);
    for b in 0..100 {
        c.put(b, &blk(b as u8));
        assert!(c.len() <= 5);
    }
    assert_eq!(c.len(), 5);
}

#[test]
fn evicts_least_recently_put() {
    let mut c = BlockCache::new(3);
    c.put(1, &blk(1));
    c.put(2, &blk(2));
    c.put(3, &blk(3));
    c.put(4, &blk(4)); // 1 is the oldest
    assert!(!c.contains(1));
    assert!(c.contains(2) && c.contains(3) && c.contains(4));
}

#[test]
fn get_counts_as_a_use() {
    let mut c = BlockCache::new(3);
    let mut buf = [0u8; BSIZE];
    c.put(1, &blk(1));
    c.put(2, &blk(2));
    c.put(3, &blk(3));
    assert!(c.get(1, &mut buf)); // now 2 is the least recently used
    c.put(4, &blk(4));
    assert!(c.contains(1), "1 was used recently and must stay");
    assert!(!c.contains(2), "2 is the LRU block and must go");
    c.put(3, &blk(33)); // a put also counts as a use
    c.put(5, &blk(5));
    assert!(c.contains(3) && !c.contains(1));
}

#[test]
fn lru_reference_string() {
    // Compare against a straightforward model of LRU on a longer trace.
    let trace = [1u32, 2, 3, 1, 4, 5, 2, 1, 6, 7, 3, 1, 2, 8, 1, 9, 2, 3];
    let mut c = BlockCache::new(4);
    let mut model: Vec<u32> = Vec::new(); // most recent last
    let mut buf = [0u8; BSIZE];
    for &b in &trace {
        let hit = c.get(b, &mut buf);
        assert_eq!(hit, model.contains(&b), "hit/miss for block {}", b);
        if hit {
            assert_eq!(buf, blk(b as u8));
            model.retain(|&x| x != b);
            model.push(b);
        } else {
            c.put(b, &blk(b as u8));
            if model.len() == 4 {
                model.remove(0);
            }
            model.push(b);
        }
        for &m in &model {
            assert!(c.contains(m), "block {} should be cached after accessing {}", m, b);
        }
    }
}

#[test]
fn file_system_reads_hit_the_cache() {
    let mut fs = fresh_with(NBLOCKS, NINODES, Options { cache_blocks: 64, journal: false });
    fs.put_file("/dir/file", &pattern(8 * BSIZE, 1)).unwrap();
    let before = fs.io_stats();
    for _ in 0..10 {
        assert_eq!(fs.get_file("/dir/file").unwrap(), pattern(8 * BSIZE, 1));
    }
    let after = fs.io_stats();
    assert!(after.cache_hits - before.cache_hits > 100, "expected many cache hits, got {:?}", after);
    assert_eq!(after.reads, before.reads, "every block was already cached: no disk reads expected");
}

#[test]
fn cache_stays_coherent_with_writes() {
    let mut fs = fresh_with(NBLOCKS, NINODES, Options { cache_blocks: 16, journal: false });
    for i in 0..20u8 {
        fs.put_file("/f", &pattern(3 * BSIZE, i)).unwrap();
        assert_eq!(fs.get_file("/f").unwrap(), pattern(3 * BSIZE, i));
    }
    // and the disk has the latest data too
    let mut fs = remount(fs, Options::default());
    assert_eq!(fs.get_file("/f").unwrap(), pattern(3 * BSIZE, 19));
}

#[test]
fn small_cache_still_correct() {
    let mut fs = fresh_with(NBLOCKS, NINODES, Options { cache_blocks: 1, journal: false });
    fs.put_file("/a/b/c", &pattern(40 * BSIZE, 3)).unwrap();
    assert_eq!(fs.get_file("/a/b/c").unwrap(), pattern(40 * BSIZE, 3));
}
