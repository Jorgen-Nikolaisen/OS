//! Lab 4, tier 2: large files with a double-indirect block.
//!     cargo test --test bigfile

mod common;
use common::*;
use vsfs::layout::*;
use vsfs::{Errno, FileType, Options, BSIZE};

#[test]
fn file_bigger_than_single_indirect() {
    let mut fs = fresh();
    let len = (MAXFILE_SINGLE + 300) * BSIZE; // ~567 KiB
    let data = pattern(len, 7);
    fs.put_file("/big", &data).unwrap();
    assert_eq!(fs.get_file("/big").unwrap(), data);
    let inum = fs.lookup(root(), "/big", true).unwrap();
    let d = fs.dinode(inum).unwrap();
    assert_eq!(d.size as usize, len);
    assert_ne!(d.addrs[DINDIRECT], 0, "the double-indirect block should be in use");
}

#[test]
fn one_megabyte_survives_remount() {
    let mut fs = fresh();
    let data = pattern(1 << 20, 3);
    fs.put_file("/mb", &data).unwrap();
    let mut fs = remount(fs, Options::default());
    assert_eq!(fs.get_file("/mb").unwrap(), data);
}

#[test]
fn sparse_far_beyond_single_indirect() {
    let mut fs = fresh();
    let f = fs.create(root(), "/sparse", FileType::File, 0).unwrap();
    let before = fs.free_counts().0;
    let off = ((MAXFILE_SINGLE + 5000) * BSIZE) as u64;
    assert_eq!(fs.write_at(f, off, b"far away").unwrap(), 8);
    // one data block + double-indirect block + one level-1 block
    assert_eq!(before - fs.free_counts().0, 3);
    let mut buf = [1u8; 16];
    assert_eq!(fs.read_at(f, off, &mut buf).unwrap(), 8);
    assert_eq!(&buf[..8], b"far away");
    assert_eq!(fs.read_at(f, off - 16, &mut buf).unwrap(), 16);
    assert_eq!(buf, [0u8; 16]);
}

#[test]
fn truncate_frees_double_indirect_tree() {
    let mut fs = fresh();
    let before = fs.free_counts();
    fs.put_file("/big", &pattern((MAXFILE_SINGLE + 600) * BSIZE, 1)).unwrap();
    fs.unlink(root(), "/big").unwrap();
    assert_eq!(fs.free_counts(), before, "blocks leaked when deleting a big file");
    let f = fs.put_file("/big2", &pattern((MAXFILE_SINGLE + 600) * BSIZE, 2)).unwrap();
    fs.truncate(f).unwrap();
    let d = fs.dinode(f).unwrap();
    assert_eq!(d.addrs, [0; NADDRS]);
    let mut fs2 = fs;
    let (b, _) = fs2.free_counts();
    assert_eq!(b, before.0, "truncate leaked blocks");
}

#[test]
fn maximum_file_size() {
    let mut fs = fresh();
    let f = fs.create(root(), "/max", FileType::File, 0).unwrap();
    let last = (MAXFILE * BSIZE - 1) as u64;
    assert_eq!(fs.write_at(f, last, b"x").unwrap(), 1, "the last byte of the largest file");
    assert_eq!(fs.write_at(f, last + 1, b"y"), Err(Errno::EFBIG));
    assert_eq!(fs.stat(f).unwrap().size, last + 1);
}
