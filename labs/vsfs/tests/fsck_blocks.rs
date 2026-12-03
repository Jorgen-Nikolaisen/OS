//! Lab 4, tier 1: fsck part 1 (blocks and the bitmap).
//!     cargo test --test fsck_blocks

mod common;
use common::*;
use vsfs::fsck::{check_blocks, Problem};
use vsfs::layout::*;
use vsfs::{FileType, Vsfs};
use vsfs::testdisk::MemDisk;

/// A small file system with a bit of everything.
fn populated() -> Vsfs<MemDisk> {
    let mut fs = fresh();
    fs.put_file("/small", b"tiny").unwrap();
    fs.put_file("/medium", &pattern(30 * 1024, 1)).unwrap(); // uses the indirect block
    fs.put_file("/dir/sub/file", &pattern(5000, 2)).unwrap();
    fs.link(root(), "/small", "/dir/alias").unwrap();
    fs.put_file("/gone", &pattern(9000, 3)).unwrap();
    fs.unlink(root(), "/gone").unwrap();
    fs
}

fn inode_of(fs: &mut Vsfs<MemDisk>, path: &str) -> u32 {
    fs.lookup(root(), path, true).unwrap()
}

#[test]
fn clean_fs_has_no_block_problems() {
    let mut fs = fresh();
    assert_eq!(check_blocks(&mut fs), vec![]);
    let mut fs = populated();
    assert_eq!(check_blocks(&mut fs), vec![]);
}

#[test]
fn used_block_marked_free() {
    let mut fs = populated();
    let i = inode_of(&mut fs, "/small");
    let b = fs.dinode(i).unwrap().addrs[0];
    set_bitmap(&mut fs, b, false);
    assert_eq!(check_blocks(&mut fs), vec![Problem::UsedButFree { bno: b }]);
}

#[test]
fn leaked_block() {
    let mut fs = populated();
    let b = free_block(&mut fs);
    set_bitmap(&mut fs, b, true);
    assert_eq!(check_blocks(&mut fs), vec![Problem::MarkedButUnused { bno: b }]);
}

#[test]
fn block_shared_by_two_files() {
    let mut fs = populated();
    let a = inode_of(&mut fs, "/small");
    let f = inode_of(&mut fs, "/dir/sub/file");
    let shared = fs.dinode(a).unwrap().addrs[0];
    let mut d = fs.dinode(f).unwrap();
    let lost = d.addrs[1];
    d.addrs[1] = shared;
    set_dinode(&mut fs, f, &d);
    let p = check_blocks(&mut fs);
    assert!(p.contains(&Problem::DuplicateBlock { bno: shared }), "{:?}", p);
    // the block it used to point to is now unused but still marked
    assert!(p.contains(&Problem::MarkedButUnused { bno: lost }), "{:?}", p);
    assert_eq!(p.len(), 2, "{:?}", p);
}

#[test]
fn pointer_into_metadata_or_past_the_end() {
    let mut fs = populated();
    let i = inode_of(&mut fs, "/small");
    let sb = *fs.superblock();
    let mut d = fs.dinode(i).unwrap();
    let old = d.addrs[0];
    d.addrs[0] = sb.inodestart; // an inode block!
    d.addrs[1] = sb.size + 10; // beyond the disk
    set_dinode(&mut fs, i, &d);
    let p = check_blocks(&mut fs);
    assert!(p.contains(&Problem::BadBlock { inum: i, bno: sb.inodestart }), "{:?}", p);
    assert!(p.contains(&Problem::BadBlock { inum: i, bno: sb.size + 10 }), "{:?}", p);
    assert!(p.contains(&Problem::MarkedButUnused { bno: old }), "{:?}", p);
}

#[test]
fn blocks_behind_the_indirect_block_count() {
    let mut fs = populated();
    let i = inode_of(&mut fs, "/medium");
    let ind = fs.dinode(i).unwrap().addrs[INDIRECT];
    assert_ne!(ind, 0);
    let blk = raw_read(&mut fs, ind);
    let first = u32::from_le_bytes([blk[0], blk[1], blk[2], blk[3]]);
    set_bitmap(&mut fs, first, false);
    set_bitmap(&mut fs, ind, false);
    let p = check_blocks(&mut fs);
    assert!(p.contains(&Problem::UsedButFree { bno: ind }), "the indirect block itself: {:?}", p);
    assert!(p.contains(&Problem::UsedButFree { bno: first }), "a block it points to: {:?}", p);
}

#[test]
fn bad_indirect_pointer_is_not_followed() {
    let mut fs = populated();
    let i = inode_of(&mut fs, "/medium");
    let mut d = fs.dinode(i).unwrap();
    let ind = d.addrs[INDIRECT];
    d.addrs[INDIRECT] = 3; // the log
    set_dinode(&mut fs, i, &d);
    let p = check_blocks(&mut fs);
    assert!(p.contains(&Problem::BadBlock { inum: i, bno: 3 }), "{:?}", p);
    // the old indirect block and its 19 data blocks are now leaked
    assert!(p.contains(&Problem::MarkedButUnused { bno: ind }), "{:?}", p);
    assert!(p.iter().all(|x| !matches!(x, Problem::UsedButFree { .. })), "{:?}", p);
}

#[test]
fn double_indirect_blocks_count() {
    // Build a double-indirect tree by hand (this works without tier 2).
    let mut fs = populated();
    let f = fs.create(root(), "/dbl", FileType::File, 0).unwrap();
    let dind = free_block(&mut fs);
    set_bitmap(&mut fs, dind, true);
    let l1 = free_block(&mut fs);
    set_bitmap(&mut fs, l1, true);
    let data = free_block(&mut fs);
    set_bitmap(&mut fs, data, true);
    let mut b = [0u8; vsfs::BSIZE];
    b[0..4].copy_from_slice(&l1.to_le_bytes());
    raw_write(&mut fs, dind, &b);
    let mut b = [0u8; vsfs::BSIZE];
    b[8..12].copy_from_slice(&data.to_le_bytes());
    raw_write(&mut fs, l1, &b);
    let mut d = fs.dinode(f).unwrap();
    d.addrs[DINDIRECT] = dind;
    d.size = ((NDIRECT + NINDIRECT + 3) * vsfs::BSIZE) as u32;
    set_dinode(&mut fs, f, &d);
    assert_eq!(check_blocks(&mut fs), vec![], "a correct double-indirect file is fine");
    set_bitmap(&mut fs, data, false);
    assert_eq!(check_blocks(&mut fs), vec![Problem::UsedButFree { bno: data }]);
}
