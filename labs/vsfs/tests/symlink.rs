//! Lab 4, tier 3: symbolic links.
//!     cargo test --test symlink

mod common;
use common::*;
use vsfs::fs::MAX_SYMLINK_DEPTH;
use vsfs::{Errno, FileType, Options};

#[test]
fn create_and_follow() {
    let mut fs = fresh();
    let f = fs.put_file("/target", b"pointed to").unwrap();
    let l = fs.symlink(root(), "/target", "/link").unwrap();
    assert_ne!(l, f);
    assert_eq!(fs.dinode(l).unwrap().file_type(), FileType::Symlink);
    assert_eq!(fs.lookup(root(), "/link", true).unwrap(), f, "lookup follows the link");
    assert_eq!(fs.lookup(root(), "/link", false).unwrap(), l, "unless asked not to");
    assert_eq!(fs.get_file("/link").unwrap(), b"pointed to");
    assert_eq!(fs.readlink(root(), "/link").unwrap(), "/target");
}

#[test]
fn relative_targets_are_relative_to_the_link() {
    let mut fs = fresh();
    fs.put_file("/a/b/file", b"rel").unwrap();
    fs.mkdir(root(), "/x").unwrap();
    fs.symlink(root(), "../a/b/file", "/x/rel").unwrap();
    assert_eq!(fs.get_file("/x/rel").unwrap(), b"rel");
    let x = fs.lookup(root(), "/x", true).unwrap();
    assert_eq!(fs.get_file("/x/rel").unwrap(), b"rel");
    assert_eq!(fs.lookup(x, "rel", true).unwrap(), fs.lookup(root(), "/a/b/file", true).unwrap());
}

#[test]
fn links_in_the_middle_of_a_path() {
    let mut fs = fresh();
    fs.put_file("/real/dir/f", b"mid").unwrap();
    fs.symlink(root(), "/real", "/alias").unwrap();
    fs.symlink(root(), "dir", "/real/d").unwrap();
    assert_eq!(fs.get_file("/alias/dir/f").unwrap(), b"mid");
    assert_eq!(fs.get_file("/alias/d/f").unwrap(), b"mid");
    // middle components are always followed, even with follow_last = false
    let f = fs.lookup(root(), "/real/dir/f", true).unwrap();
    assert_eq!(fs.lookup(root(), "/alias/d/f", false).unwrap(), f);
}

#[test]
fn chains_of_links() {
    let mut fs = fresh();
    let f = fs.put_file("/end", b"e").unwrap();
    fs.symlink(root(), "/end", "/l1").unwrap();
    fs.symlink(root(), "/l1", "/l2").unwrap();
    fs.symlink(root(), "l2", "/l3").unwrap();
    assert_eq!(fs.lookup(root(), "/l3", true).unwrap(), f);
}

#[test]
fn dangling_link() {
    let mut fs = fresh();
    fs.symlink(root(), "/nowhere", "/dangling").unwrap();
    assert_eq!(fs.lookup(root(), "/dangling", true), Err(Errno::ENOENT));
    assert!(fs.lookup(root(), "/dangling", false).is_ok());
    assert_eq!(fs.readlink(root(), "/dangling").unwrap(), "/nowhere");
}

#[test]
fn loops_are_detected() {
    let mut fs = fresh();
    fs.symlink(root(), "/loop2", "/loop1").unwrap();
    fs.symlink(root(), "/loop1", "/loop2").unwrap();
    assert_eq!(fs.lookup(root(), "/loop1", true), Err(Errno::ELOOP));
    fs.symlink(root(), "/self", "/self").unwrap();
    assert_eq!(fs.lookup(root(), "/self/x", true), Err(Errno::ELOOP));
    // a chain of exactly MAX_SYMLINK_DEPTH links is fine
    fs.put_file("/goal", b"g").unwrap();
    let mut prev = String::from("/goal");
    for i in 0..MAX_SYMLINK_DEPTH {
        let name = format!("/c{}", i);
        fs.symlink(root(), &prev, &name).unwrap();
        prev = name;
    }
    assert!(fs.lookup(root(), &prev, true).is_ok(), "{} links must still resolve", MAX_SYMLINK_DEPTH);
    fs.symlink(root(), &prev, "/one_too_many").unwrap();
    assert_eq!(fs.lookup(root(), "/one_too_many", true), Err(Errno::ELOOP));
}

#[test]
fn unlink_removes_the_link_not_the_target() {
    let mut fs = fresh();
    fs.put_file("/t", b"keep").unwrap();
    fs.symlink(root(), "/t", "/l").unwrap();
    let before = fs.free_counts();
    fs.unlink(root(), "/l").unwrap();
    assert_eq!(fs.get_file("/t").unwrap(), b"keep");
    assert_eq!(fs.lookup(root(), "/l", false), Err(Errno::ENOENT));
    let after = fs.free_counts();
    assert_eq!(after.1, before.1 + 1, "the symlink's inode is freed");
}

#[test]
fn errors() {
    let mut fs = fresh();
    fs.put_file("/exists", b"").unwrap();
    assert_eq!(fs.symlink(root(), "/x", "/exists"), Err(Errno::EEXIST));
    assert_eq!(fs.symlink(root(), "/x", "/no/such/dir/l"), Err(Errno::ENOENT));
    assert_eq!(fs.readlink(root(), "/exists"), Err(Errno::EINVAL), "readlink of a regular file");
}

#[test]
fn links_survive_remount() {
    let mut fs = fresh();
    fs.put_file("/data/f", b"persist").unwrap();
    fs.symlink(root(), "data/f", "/l").unwrap();
    let mut fs = remount(fs, Options::default());
    assert_eq!(fs.get_file("/l").unwrap(), b"persist");
    assert_eq!(fs.readlink(root(), "/l").unwrap(), "data/f");
}
