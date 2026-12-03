//! File system tests: the kernel's file layer on the real (virtio) disk.
//! They only use base features (no Lab 4 tiers), and clean up after
//! themselves in /tmp.

use super::TestCase;
use crate::check;
use crate::fs::{self, ROOT_INUM};
use crate::task;
use abi::open::*;
use abi::{Errno, FileType};
use alloc::format;
use alloc::vec::Vec;
use core::sync::atomic::{AtomicUsize, Ordering};

fn pattern(len: usize, salt: u8) -> Vec<u8> {
    (0..len).map(|i| (i as u8).wrapping_mul(7).wrapping_add(salt) ^ (i >> 9) as u8).collect()
}

fn write_file(path: &str, data: &[u8]) -> Result<(), &'static str> {
    let f = fs::open(ROOT_INUM, path, O_RDWR | O_CREAT | O_TRUNC).map_err(|_| "open(O_CREAT) failed")?;
    let mut done = 0;
    while done < data.len() {
        let n = f.write(&data[done..]).map_err(|_| "write failed")?;
        check!(n > 0, "write wrote nothing");
        done += n;
    }
    Ok(())
}

fn test_root_is_a_directory() -> Result<(), &'static str> {
    let st = fs::stat_inode(ROOT_INUM).map_err(|_| "stat of the root failed")?;
    check!(st.kind == FileType::Dir as u16, "the root inode is not a directory");
    check!(st.nlink >= 2, "the root directory has fewer than 2 links");
    let mut off = 0;
    let ents = fs::getdents(ROOT_INUM, &mut off, 64).map_err(|_| "getdents failed")?;
    let has = |n: &str| ents.iter().any(|e| e.name() == n);
    check!(has(".") && has(".."), "the root has no . or .. entries");
    check!(has("bin") && has("tmp"), "the root has no bin or tmp directory");
    Ok(())
}

fn test_create_write_read_unlink() -> Result<(), &'static str> {
    let _ = fs::unlink(ROOT_INUM, "/tmp/kt_file");
    let free0 = fs::stats().free_blocks;
    let data = pattern(5000, 3);
    write_file("/tmp/kt_file", &data)?;
    let back = fs::read_file(ROOT_INUM, "/tmp/kt_file").map_err(|_| "read_file failed")?;
    check!(back == data, "read back different data");
    let f = fs::open(ROOT_INUM, "/tmp/kt_file", O_RDONLY).map_err(|_| "open failed")?;
    let st = f.stat().map_err(|_| "fstat failed")?;
    check!(st.size == 5000 && st.kind == FileType::File as u16 && st.nlink == 1, "wrong stat for the new file");
    drop(f);
    check!(fs::stats().free_blocks < free0, "writing 5000 bytes allocated no blocks");
    fs::unlink(ROOT_INUM, "/tmp/kt_file").map_err(|_| "unlink failed")?;
    check!(
        matches!(fs::open(ROOT_INUM, "/tmp/kt_file", O_RDONLY), Err(Errno::ENOENT)),
        "the file can still be opened after unlink"
    );
    check!(fs::stats().free_blocks == free0, "unlink did not free the file's blocks");
    Ok(())
}

fn test_directories() -> Result<(), &'static str> {
    let _ = fs::unlink(ROOT_INUM, "/tmp/kt_dir/x");
    let _ = fs::unlink(ROOT_INUM, "/tmp/kt_dir");
    fs::mkdir(ROOT_INUM, "/tmp/kt_dir").map_err(|_| "mkdir failed")?;
    check!(matches!(fs::mkdir(ROOT_INUM, "/tmp/kt_dir"), Err(Errno::EEXIST)), "mkdir of an existing name must fail with EEXIST");
    write_file("/tmp/kt_dir/x", b"hello")?;
    let d = fs::open(ROOT_INUM, "/tmp/kt_dir", O_RDONLY | O_DIRECTORY).map_err(|_| "open of the directory failed")?;
    let inum = d.inum().ok_or("directory has no inode")?;
    let mut off = 0;
    let ents = fs::getdents(inum, &mut off, 16).map_err(|_| "getdents failed")?;
    let names: Vec<&str> = ents.iter().map(|e| e.name()).collect();
    check!(names.len() == 3 && names.contains(&".") && names.contains(&"..") && names.contains(&"x"), "wrong directory entries");
    check!(matches!(fs::unlink(ROOT_INUM, "/tmp/kt_dir"), Err(Errno::ENOTEMPTY)), "removing a non-empty directory must fail");
    drop(d);
    fs::unlink(ROOT_INUM, "/tmp/kt_dir/x").map_err(|_| "unlink of the file failed")?;
    fs::unlink(ROOT_INUM, "/tmp/kt_dir").map_err(|_| "unlink of the empty directory failed")?;
    Ok(())
}

fn test_hard_links() -> Result<(), &'static str> {
    let _ = fs::unlink(ROOT_INUM, "/tmp/kt_a");
    let _ = fs::unlink(ROOT_INUM, "/tmp/kt_b");
    write_file("/tmp/kt_a", b"linked")?;
    fs::link(ROOT_INUM, "/tmp/kt_a", "/tmp/kt_b").map_err(|_| "link failed")?;
    let st = fs::open(ROOT_INUM, "/tmp/kt_b", O_RDONLY).and_then(|f| f.stat()).map_err(|_| "stat failed")?;
    check!(st.nlink == 2, "a file with two names should have nlink 2");
    fs::unlink(ROOT_INUM, "/tmp/kt_a").map_err(|_| "unlink failed")?;
    let back = fs::read_file(ROOT_INUM, "/tmp/kt_b").map_err(|_| "the second name stopped working")?;
    check!(back == b"linked", "wrong data through the second name");
    fs::unlink(ROOT_INUM, "/tmp/kt_b").map_err(|_| "unlink failed")?;
    Ok(())
}

fn test_path_errors() -> Result<(), &'static str> {
    check!(matches!(fs::open(ROOT_INUM, "/no/such/file", O_RDONLY), Err(Errno::ENOENT)), "missing path: expected ENOENT");
    check!(matches!(fs::open(ROOT_INUM, "/README/x", O_RDONLY), Err(Errno::ENOTDIR)), "a file used as a directory: expected ENOTDIR");
    check!(matches!(fs::open(ROOT_INUM, "/README", O_RDONLY | O_CREAT | O_EXCL), Err(Errno::EEXIST)), "O_EXCL on an existing file: expected EEXIST");
    check!(matches!(fs::open(ROOT_INUM, "/tmp", O_WRONLY), Err(Errno::EISDIR)), "writing a directory: expected EISDIR");
    Ok(())
}

fn test_getcwd_of_nested_directory() -> Result<(), &'static str> {
    let _ = fs::unlink(ROOT_INUM, "/tmp/kt_g/sub");
    let _ = fs::unlink(ROOT_INUM, "/tmp/kt_g");
    fs::mkdir(ROOT_INUM, "/tmp/kt_g").map_err(|_| "mkdir failed")?;
    fs::mkdir(ROOT_INUM, "/tmp/kt_g/sub").map_err(|_| "mkdir failed")?;
    let inum = fs::chdir(ROOT_INUM, "/tmp/kt_g/sub").map_err(|_| "chdir failed")?;
    let cwd = fs::getcwd(inum).map_err(|_| "getcwd failed")?;
    check!(cwd == "/tmp/kt_g/sub", "getcwd returned the wrong path");
    // relative paths start at the given directory
    write_file("/tmp/kt_g/sub/f", b"rel")?;
    let back = fs::read_file(inum, "f").map_err(|_| "relative lookup failed")?;
    check!(back == b"rel", "relative lookup found the wrong file");
    let back = fs::read_file(inum, "../sub/./f").map_err(|_| "lookup through .. and . failed")?;
    check!(back == b"rel", "lookup through .. and . found the wrong file");
    fs::release_inode(inum);
    fs::unlink(ROOT_INUM, "/tmp/kt_g/sub/f").map_err(|_| "unlink failed")?;
    fs::unlink(ROOT_INUM, "/tmp/kt_g/sub").map_err(|_| "unlink failed")?;
    fs::unlink(ROOT_INUM, "/tmp/kt_g").map_err(|_| "unlink failed")?;
    Ok(())
}

static WRITER_ERRORS: AtomicUsize = AtomicUsize::new(0);

fn writer(i: usize) {
    let path = format!("/tmp/kt_w{}", i);
    let data = pattern(20_000, i as u8);
    for _ in 0..3 {
        if write_file(&path, &data).is_err() {
            WRITER_ERRORS.fetch_add(1, Ordering::SeqCst);
            return;
        }
        match fs::read_file(ROOT_INUM, &path) {
            Ok(back) if back == data => {}
            _ => {
                WRITER_ERRORS.fetch_add(1, Ordering::SeqCst);
                return;
            }
        }
    }
    let _ = fs::unlink(ROOT_INUM, &path);
}

fn test_concurrent_writers() -> Result<(), &'static str> {
    WRITER_ERRORS.store(0, Ordering::SeqCst);
    let free0 = fs::stats().free_blocks;
    let tids: Vec<usize> = (0..4).map(|i| task::spawn_kernel_thread("fswriter", writer, i).unwrap()).collect();
    for t in tids {
        task::join_kernel_thread(t);
    }
    check!(WRITER_ERRORS.load(Ordering::SeqCst) == 0, "a writer saw an error or wrong data");
    check!(fs::stats().free_blocks == free0, "blocks leaked");
    Ok(())
}

fn test_disk_io_with_stack_buffers() -> Result<(), &'static str> {
    // DMA needs physical addresses; kernel stacks are not identity mapped.
    // (Block 1 is the superblock: read it twice, into the heap and the stack.)
    let mut heap = alloc::vec![0u8; 1024];
    crate::drivers::virtio_blk::rw(0, 2, &mut heap, false);
    let mut stack = [0u8; 1024];
    crate::drivers::virtio_blk::rw(0, 2, &mut stack, false);
    check!(heap.iter().any(|&b| b != 0), "the superblock reads as zeros");
    check!(stack[..] == heap[..], "a read into a buffer on the kernel stack returned different data");
    Ok(())
}

pub static TESTS: &[TestCase] = &[
    TestCase { name: "fs::disk_io_with_stack_buffers", func: test_disk_io_with_stack_buffers },
    TestCase { name: "fs::root_is_a_directory", func: test_root_is_a_directory },
    TestCase { name: "fs::create_write_read_unlink", func: test_create_write_read_unlink },
    TestCase { name: "fs::directories", func: test_directories },
    TestCase { name: "fs::hard_links", func: test_hard_links },
    TestCase { name: "fs::path_errors", func: test_path_errors },
    TestCase { name: "fs::getcwd_of_nested_directory", func: test_getcwd_of_nested_directory },
    TestCase { name: "fs::concurrent_writers", func: test_concurrent_writers },
];
