//! Lab 4, tier 2: fsck part 2 (inodes and directories).
//!     cargo test --test fsck_inodes

mod common;
use common::*;
use vsfs::fsck::{check_inodes, Problem};
use vsfs::layout::*;
use vsfs::testdisk::MemDisk;
use vsfs::{FileType, Vsfs};

fn populated() -> Vsfs<MemDisk> {
    let mut fs = fresh();
    fs.put_file("/a", b"1").unwrap();
    fs.put_file("/d1/d2/b", b"2").unwrap();
    fs.link(root(), "/a", "/d1/a2").unwrap();
    fs.mkdir(root(), "/empty").unwrap();
    fs
}

fn ino(fs: &mut Vsfs<MemDisk>, p: &str) -> u32 {
    fs.lookup(root(), p, true).unwrap()
}

/// Overwrite the directory entry called `name` in `dir`.
fn rewrite_entry(fs: &mut Vsfs<MemDisk>, dir: u32, name: &str, new: Dirent) {
    let (off, _) = fs.dir_slots(dir).unwrap().into_iter().find(|(_, e)| e.inum != 0 && e.name_is(name)).unwrap();
    let mut raw = [0u8; DIRENT_SIZE];
    new.encode(&mut raw);
    fs.write_at(dir, off, &raw).unwrap();
}

#[test]
fn clean_fs_has_no_inode_problems() {
    let mut fs = fresh();
    assert_eq!(check_inodes(&mut fs), vec![]);
    let mut fs = populated();
    assert_eq!(check_inodes(&mut fs), vec![]);
}

#[test]
fn wrong_link_count() {
    let mut fs = populated();
    let a = ino(&mut fs, "/a");
    let mut d = fs.dinode(a).unwrap();
    d.nlink = 5;
    set_dinode(&mut fs, a, &d);
    assert_eq!(check_inodes(&mut fs), vec![Problem::WrongLinkCount { inum: a, stored: 5, actual: 2 }]);
}

#[test]
fn directory_link_counts_include_dot_and_dotdot() {
    let mut fs = populated();
    let d1 = ino(&mut fs, "/d1");
    let mut d = fs.dinode(d1).unwrap();
    assert_eq!(d.nlink, 3);
    d.nlink = 2;
    set_dinode(&mut fs, d1, &d);
    assert_eq!(check_inodes(&mut fs), vec![Problem::WrongLinkCount { inum: d1, stored: 2, actual: 3 }]);
}

#[test]
fn entry_pointing_to_a_free_inode() {
    let mut fs = populated();
    let b = ino(&mut fs, "/d1/d2/b");
    let d2 = ino(&mut fs, "/d1/d2");
    set_dinode(&mut fs, b, &Dinode::default());
    assert_eq!(check_inodes(&mut fs), vec![Problem::EntryToFreeInode { dir: d2, inum: b }]);
}

#[test]
fn orphan_inode() {
    let mut fs = populated();
    let lost = fs.ialloc(FileType::File).unwrap();
    let mut d = fs.dinode(lost).unwrap();
    d.nlink = 1;
    set_dinode(&mut fs, lost, &d);
    assert_eq!(check_inodes(&mut fs), vec![Problem::Orphan { inum: lost }]);
}

#[test]
fn bad_dot_and_dotdot() {
    let mut fs = populated();
    let d2 = ino(&mut fs, "/d1/d2");
    let e = ino(&mut fs, "/empty");
    rewrite_entry(&mut fs, d2, ".", Dirent::new(e, "."));
    let p = check_inodes(&mut fs);
    assert!(p.contains(&Problem::BadDot { dir: d2 }), "{:?}", p);
    let mut fs = populated();
    let d2 = ino(&mut fs, "/d1/d2");
    rewrite_entry(&mut fs, d2, "..", Dirent::new(root(), ".."));
    let p = check_inodes(&mut fs);
    assert!(p.contains(&Problem::BadDotDot { dir: d2 }), "{:?}", p);
}

#[test]
fn missing_dotdot() {
    let mut fs = populated();
    let e = ino(&mut fs, "/empty");
    rewrite_entry(&mut fs, e, "..", Dirent::new(0, ""));
    let p = check_inodes(&mut fs);
    assert!(p.contains(&Problem::BadDotDot { dir: e }), "{:?}", p);
    // and root lost one reference
    assert!(p.iter().any(|x| matches!(x, Problem::WrongLinkCount { inum: 1, .. })), "{:?}", p);
}

#[test]
fn root_must_be_a_directory() {
    let mut fs = populated();
    let mut d = fs.dinode(root()).unwrap();
    d.kind = FileType::File as u16;
    set_dinode(&mut fs, root(), &d);
    assert_eq!(check_inodes(&mut fs), vec![Problem::RootNotDir]);
}

#[test]
fn unreachable_directory_tree() {
    let mut fs = populated();
    let a = ino(&mut fs, "/a");
    // cut /d1 out of the root: /d1, /d1/d2 and /d1/d2/b become unreachable
    rewrite_entry(&mut fs, root(), "d1", Dirent::new(0, ""));
    let p = check_inodes(&mut fs);
    let orphans = p.iter().filter(|x| matches!(x, Problem::Orphan { .. })).count();
    assert_eq!(orphans, 3, "{:?}", p);
    // /a lost the link from /d1/a2, the root lost /d1's ".."
    assert!(p.contains(&Problem::WrongLinkCount { inum: a, stored: 2, actual: 1 }), "{:?}", p);
    assert!(p.contains(&Problem::WrongLinkCount { inum: 1, stored: 4, actual: 3 }), "{:?}", p);
    assert_eq!(p.len(), 5, "{:?}", p);
}
