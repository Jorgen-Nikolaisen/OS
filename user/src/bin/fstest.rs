//! fstest: Lab 4 tests that run on the real kernel and disk.
//!
//! ```text
//! make run CMD="fstest lseek"                          tier 1
//! make run CMD="fstest bigfile"                        tier 2: double-indirect blocks
//! make run KARGS=fs.cache CMD="fstest cache"           tier 2: block cache
//! make run CMD="fstest symlink"                        tier 3
//! make run KARGS=fs.journal CMD="fstest journal"       tier 4
//! ```
//!
//! Crash testing (tier 4; tools/grade.py does this for you):
//!
//! ```text
//! boot 1:  KARGS="fs.journal fs.crash_after=N"  CMD="fstest crash_workload"
//!          (the power "fails" after N disk writes)
//! boot 2:  KARGS="fs.journal"  CMD="fstest crash_check B I"   (same disk image)
//! ```
//!
//! `B I` are the free block and inode counts of the pristine disk, printed
//! by `fstest crash_baseline`: after deleting everything the workload made,
//! the counts must be back to exactly these (no leaked blocks or inodes).
#![no_std]
#![no_main]

use core::sync::atomic::{AtomicU64, Ordering};
use user_lib::abi::{open::*, seek::*, Errno, FileType};
use user_lib::fs::{self, pipe, File};
use user_lib::prelude::*;
use user_lib::process::kconfig;
use user_lib::test::{self, TestResult};

fn need(option: &str) -> TestResult {
    ensure!(kconfig(option).is_some(), "this test needs the boot option {}: make run KARGS={} CMD=\"fstest ...\"", option, option);
    Ok(())
}

fn pattern(len: usize, salt: u8) -> Vec<u8> {
    (0..len).map(|i| (i as u8).wrapping_mul(13).wrapping_add(salt) ^ (i >> 10) as u8).collect()
}

fn remove(path: &str) {
    let _ = fs::unlink(path);
}

fn seek(f: &File, off: i64, whence: usize) -> Result<u64, String> {
    f.seek(off, whence).map_err(|e| format!("lseek({}, {}) failed: {}", off, whence, e))
}

fn read_exact(f: &File, n: usize) -> Result<Vec<u8>, String> {
    let mut buf = vec![0u8; n];
    let mut got = 0;
    while got < n {
        match f.read(&mut buf[got..]) {
            Ok(0) => break,
            Ok(k) => got += k,
            Err(e) => return Err(format!("read: {}", e)),
        }
    }
    buf.truncate(got);
    Ok(buf)
}

// ---------------------------------------------------------------------------
// Tier 1: lseek

fn lseek_whence() -> TestResult {
    let p = "/tmp/fst_seek";
    try_or!(fs::write_file(p, b"hello, wonderful world"), "create");
    let f = try_or!(File::open(p, O_RDWR), "open");
    ensure_eq!(seek(&f, 7, SEEK_SET)?, 7, "SEEK_SET returns the new offset");
    ensure_eq!(read_exact(&f, 9)?, b"wonderful".to_vec(), "read after SEEK_SET");
    ensure_eq!(seek(&f, 0, SEEK_CUR)?, 16, "SEEK_CUR 0 is the current offset");
    ensure_eq!(seek(&f, -5, SEEK_END)?, 17, "SEEK_END -5");
    ensure_eq!(read_exact(&f, 10)?, b"world".to_vec(), "read after SEEK_END");
    ensure_eq!(seek(&f, -15, SEEK_CUR)?, 7, "SEEK_CUR backwards");
    try_or!(f.write_all(b"W"), "write");
    ensure_eq!(seek(&f, 0, SEEK_SET)?, 0, "rewind");
    ensure_eq!(read_exact(&f, 100)?, b"hello, Wonderful world".to_vec(), "write at a sought offset");
    drop(f);
    remove(p);
    Ok(())
}

fn lseek_past_the_end_makes_a_hole() -> TestResult {
    let p = "/tmp/fst_hole";
    try_or!(fs::write_file(p, b"ab"), "create");
    let f = try_or!(File::open(p, O_RDWR), "open");
    seek(&f, 10_000, SEEK_SET)?;
    try_or!(f.write_all(b"z"), "write after the end");
    let st = try_or!(f.stat(), "fstat");
    ensure_eq!(st.size, 10_001, "size after writing at 10000");
    seek(&f, 0, SEEK_SET)?;
    let data = read_exact(&f, 20_000)?;
    ensure!(data.len() == 10_001, "read {} bytes", data.len());
    ensure!(&data[..2] == b"ab" && data[10_000] == b'z', "data around the hole is wrong");
    ensure!(data[2..10_000].iter().all(|&b| b == 0), "the hole does not read as zeros");
    drop(f);
    remove(p);
    Ok(())
}

fn lseek_errors() -> TestResult {
    let p = "/tmp/fst_seekerr";
    try_or!(fs::write_file(p, b"12345"), "create");
    let f = try_or!(File::open(p, O_RDONLY), "open");
    ensure_eq!(f.seek(-1, SEEK_SET), Err(Errno::EINVAL), "seeking before the start");
    ensure_eq!(f.seek(-6, SEEK_END), Err(Errno::EINVAL), "seeking before the start from the end");
    ensure_eq!(f.seek(0, 7), Err(Errno::EINVAL), "an invalid whence");
    ensure_eq!(seek(&f, 0, SEEK_CUR)?, 0, "a failed lseek must not move the offset");
    let (r, _w) = try_or!(pipe(), "pipe");
    ensure_eq!(r.seek(0, SEEK_SET), Err(Errno::ESPIPE), "lseek on a pipe");
    let stdin = File::from_fd(0);
    let r = stdin.seek(0, SEEK_CUR);
    core::mem::forget(stdin); // (do not close fd 0)
    ensure_eq!(r, Err(Errno::ESPIPE), "lseek on the console");
    drop(f);
    remove(p);
    Ok(())
}

fn lseek_shared_offset() -> TestResult {
    // dup'ed descriptors share one offset
    let p = "/tmp/fst_dup";
    try_or!(fs::write_file(p, b"0123456789"), "create");
    let f = try_or!(File::open(p, O_RDONLY), "open");
    let g = File::from_fd(try_or!(fs::dup(f.fd()), "dup"));
    seek(&f, 4, SEEK_SET)?;
    ensure_eq!(read_exact(&g, 3)?, b"456".to_vec(), "the dup does not share the offset");
    ensure_eq!(seek(&f, 0, SEEK_CUR)?, 7, "offset after reading through the dup");
    drop((f, g));
    remove(p);
    Ok(())
}

fn lseek_append_ignores_offset() -> TestResult {
    let p = "/tmp/fst_append";
    try_or!(fs::write_file(p, b"abc"), "create");
    let f = try_or!(File::open(p, O_WRONLY | O_APPEND), "open");
    seek(&f, 0, SEEK_SET)?;
    try_or!(f.write_all(b"d"), "write");
    drop(f);
    ensure_eq!(try_or!(fs::read(p), "read"), b"abcd".to_vec(), "O_APPEND writes must go to the end");
    remove(p);
    Ok(())
}

// ---------------------------------------------------------------------------
// Tier 2: large files (double-indirect blocks)

const BIG: usize = 1 << 20; // 1 MiB: needs the double-indirect block (> 267 KiB)

fn bigfile_write_and_read() -> TestResult {
    let p = "/tmp/fst_big";
    remove(p);
    let free0 = fs::fsstat().free_blocks;
    let data = pattern(BIG, 5);
    {
        let f = try_or!(File::create(p), "create");
        for (i, chunk) in data.chunks(32 * 1024).enumerate() {
            f.write_all(chunk).map_err(|e| format!("write at offset {} failed: {} (files larger than 267 KiB need the double-indirect block)", i * 32 * 1024, e))?;
        }
    }
    let st = try_or!(fs::stat(p), "stat");
    ensure_eq!(st.size, BIG as u64, "file size");
    let back = try_or!(fs::read(p), "read");
    ensure!(back.len() == BIG, "read {} bytes back", back.len());
    if let Some(i) = (0..BIG).find(|&i| back[i] != data[i]) {
        return Err(format!("wrong data at offset {} (block {})", i, i / 1024));
    }
    let used = free0 - fs::fsstat().free_blocks;
    ensure!(used >= 1024 + 1 + 1 + 3 && used <= 1024 + 8, "a 1 MiB file uses {} blocks (expected 1024 data + indirect blocks)", used);
    remove(p);
    ensure_eq!(fs::fsstat().free_blocks, free0, "deleting the big file must free all its blocks");
    Ok(())
}

fn bigfile_truncate_frees_everything() -> TestResult {
    let p = "/tmp/fst_trunc";
    remove(p);
    let free0 = fs::fsstat().free_blocks;
    try_or!(fs::write_file(p, &pattern(600 * 1024, 1)), "write 600 KiB");
    ensure!(fs::fsstat().free_blocks < free0 - 600, "the file did not allocate blocks");
    // O_TRUNC: the file stays, its blocks go
    drop(try_or!(File::create(p), "open with O_TRUNC"));
    ensure_eq!(try_or!(fs::stat(p), "stat").size, 0, "size after O_TRUNC");
    ensure_eq!(fs::fsstat().free_blocks, free0, "O_TRUNC must free all blocks, including indirect ones");
    try_or!(fs::write_file(p, b"small again"), "rewrite");
    ensure_eq!(try_or!(fs::read(p), "read"), b"small again".to_vec(), "contents after rewriting");
    remove(p);
    Ok(())
}

fn bigfile_random_access() -> TestResult {
    // single bytes far apart, written in random order
    let p = "/tmp/fst_sparse";
    remove(p);
    let f = try_or!(File::open(p, O_RDWR | O_CREAT), "create");
    let offsets = [700_000u64, 5, 300_000, 1_100_000, 20_000, 280_000];
    for (k, &o) in offsets.iter().enumerate() {
        seek(&f, o as i64, SEEK_SET)?;
        try_or!(f.write_all(&[k as u8 + 1]), "write");
    }
    for (k, &o) in offsets.iter().enumerate() {
        seek(&f, o as i64, SEEK_SET)?;
        let b = read_exact(&f, 1)?;
        ensure!(b == [k as u8 + 1], "byte at {} is {:?}", o, b);
    }
    ensure_eq!(try_or!(f.stat(), "stat").size, 1_100_001, "size");
    drop(f);
    remove(p);
    Ok(())
}

// ---------------------------------------------------------------------------
// Tier 2: block cache (fs.cache)

fn cache_hits_on_reread() -> TestResult {
    need("fs.cache")?;
    let p = "/tmp/fst_cache";
    try_or!(fs::write_file(p, &pattern(16 * 1024, 2)), "create");
    let _ = try_or!(fs::read(p), "read");
    let a = fs::fsstat();
    let first = try_or!(fs::read(p), "read");
    let b = fs::fsstat();
    ensure!(first == pattern(16 * 1024, 2), "wrong data");
    ensure!(b.cache_hits >= a.cache_hits + 16, "re-reading a 16 KiB file gave {} cache hits", b.cache_hits - a.cache_hits);
    ensure!(b.disk_reads - a.disk_reads <= 2, "re-reading a cached file read {} blocks from the disk", b.disk_reads - a.disk_reads);
    remove(p);
    Ok(())
}

fn cache_stays_correct_under_pressure() -> TestResult {
    need("fs.cache")?;
    // more data than the cache holds (64 blocks), written and read in turns
    let names: Vec<String> = (0..6).map(|i| format!("/tmp/fst_cp{}", i)).collect();
    for (i, n) in names.iter().enumerate() {
        try_or!(fs::write_file(n, &pattern(30 * 1024, i as u8)), "write");
    }
    for round in 0..2 {
        for (i, n) in names.iter().enumerate() {
            let back = try_or!(fs::read(n), "read");
            ensure!(back == pattern(30 * 1024, i as u8), "file {} has wrong data in round {}", n, round);
        }
    }
    let st = fs::fsstat();
    ensure!(st.cache_misses > 0, "no cache misses reported");
    for n in &names {
        remove(n);
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// Tier 3: symbolic links

fn setup_symlink_dir() -> Result<(), String> {
    for n in ["/tmp/sl/link", "/tmp/sl/rel", "/tmp/sl/dirlink", "/tmp/sl/dangling", "/tmp/sl/loop1", "/tmp/sl/loop2", "/tmp/sl/target", "/tmp/sl/real/inner", "/tmp/sl/real", "/tmp/sl/chain1", "/tmp/sl/chain2"] {
        remove(n);
    }
    let _ = fs::mkdir("/tmp/sl");
    try_or!(fs::write_file("/tmp/sl/target", b"I am the target"), "create target");
    Ok(())
}

fn symlink_basic() -> TestResult {
    setup_symlink_dir()?;
    try_or!(fs::symlink("/tmp/sl/target", "/tmp/sl/link"), "symlink");
    ensure_eq!(try_or!(fs::readlink("/tmp/sl/link"), "readlink"), String::from("/tmp/sl/target"), "readlink");
    ensure_eq!(try_or!(fs::read("/tmp/sl/link"), "open through the link"), b"I am the target".to_vec(), "reading through the link");
    let lst = try_or!(fs::lstat("/tmp/sl/link"), "lstat");
    ensure!(lst.kind == FileType::Symlink as u16, "lstat (O_NOFOLLOW) should see a symlink, kind {}", lst.kind);
    ensure_eq!(lst.size, "/tmp/sl/target".len() as u64, "a symlink's size is the length of its target");
    let st = try_or!(fs::stat("/tmp/sl/link"), "stat");
    ensure!(st.kind == FileType::File as u16, "stat should follow the link to the file");
    ensure_eq!(fs::readlink("/tmp/sl/target"), Err(Errno::EINVAL), "readlink of a regular file");
    Ok(())
}

fn symlink_relative_target() -> TestResult {
    setup_symlink_dir()?;
    // relative targets are resolved from the directory holding the link
    try_or!(fs::symlink("target", "/tmp/sl/rel"), "symlink");
    ensure_eq!(try_or!(fs::read("/tmp/sl/rel"), "open"), b"I am the target".to_vec(), "relative symlink");
    try_or!(fs::chdir("/"), "chdir");
    ensure_eq!(try_or!(fs::read("tmp/sl/rel"), "open"), b"I am the target".to_vec(), "relative symlink from another cwd");
    Ok(())
}

fn symlink_to_directory() -> TestResult {
    setup_symlink_dir()?;
    try_or!(fs::mkdir("/tmp/sl/real"), "mkdir");
    try_or!(fs::write_file("/tmp/sl/real/inner", b"inside"), "create");
    try_or!(fs::symlink("/tmp/sl/real", "/tmp/sl/dirlink"), "symlink");
    ensure_eq!(try_or!(fs::read("/tmp/sl/dirlink/inner"), "a symlink in the middle of a path"), b"inside".to_vec(), "data");
    try_or!(fs::chdir("/tmp/sl/dirlink"), "chdir through a symlink");
    ensure_eq!(try_or!(fs::read("inner"), "relative open"), b"inside".to_vec(), "data");
    try_or!(fs::chdir("/"), "chdir");
    let names: Vec<String> = try_or!(fs::read_dir("/tmp/sl/dirlink"), "read_dir through a symlink").iter().map(|e| String::from(e.name())).collect();
    ensure!(names.iter().any(|n| n == "inner"), "listing through the link: {:?}", names);
    Ok(())
}

fn symlink_dangling_and_loops() -> TestResult {
    setup_symlink_dir()?;
    try_or!(fs::symlink("/tmp/sl/nowhere", "/tmp/sl/dangling"), "symlink to nothing");
    ensure_eq!(fs::read("/tmp/sl/dangling").map(|_| ()), Err(Errno::ENOENT), "opening a dangling symlink");
    ensure_eq!(try_or!(fs::readlink("/tmp/sl/dangling"), "readlink"), String::from("/tmp/sl/nowhere"), "readlink of a dangling link");
    try_or!(fs::symlink("/tmp/sl/loop2", "/tmp/sl/loop1"), "symlink");
    try_or!(fs::symlink("/tmp/sl/loop1", "/tmp/sl/loop2"), "symlink");
    ensure_eq!(fs::read("/tmp/sl/loop1").map(|_| ()), Err(Errno::ELOOP), "a symlink loop must fail with ELOOP");
    // a chain that is long but not a loop works
    try_or!(fs::symlink("/tmp/sl/target", "/tmp/sl/chain1"), "symlink");
    try_or!(fs::symlink("/tmp/sl/chain1", "/tmp/sl/chain2"), "symlink");
    ensure_eq!(try_or!(fs::read("/tmp/sl/chain2"), "open a chain"), b"I am the target".to_vec(), "chain of links");
    Ok(())
}

fn symlink_unlink_removes_the_link() -> TestResult {
    setup_symlink_dir()?;
    try_or!(fs::symlink("/tmp/sl/target", "/tmp/sl/link"), "symlink");
    let free_inodes = fs::fsstat().free_inodes;
    try_or!(fs::unlink("/tmp/sl/link"), "unlink the link");
    ensure_eq!(fs::readlink("/tmp/sl/link"), Err(Errno::ENOENT), "the link is gone");
    ensure_eq!(try_or!(fs::read("/tmp/sl/target"), "the target"), b"I am the target".to_vec(), "the target must survive");
    ensure_eq!(fs::fsstat().free_inodes, free_inodes + 1, "unlinking a symlink must free its inode");
    ensure_eq!(fs::symlink("/x", "/tmp/sl/target"), Err(Errno::EEXIST), "symlink over an existing name");
    Ok(())
}

// ---------------------------------------------------------------------------
// Tier 4: journaling (fs.journal)

fn journal_normal_operation() -> TestResult {
    need("fs.journal")?;
    let a = fs::fsstat();
    try_or!(fs::write_file("/tmp/fst_j", &pattern(9000, 9)), "write");
    let b = fs::fsstat();
    ensure_eq!(try_or!(fs::read("/tmp/fst_j"), "read"), pattern(9000, 9), "data");
    try_or!(fs::unlink("/tmp/fst_j"), "unlink");
    // every block goes to the log first and then home: at least twice the writes
    ensure!(b.disk_writes - a.disk_writes >= 2 * 9 + 4, "only {} disk writes for a 9 KB file: is the journal used?", b.disk_writes - a.disk_writes);
    Ok(())
}

// --- crash testing ------------------------------------------------------------

const CRASH_DIR: &str = "/tmp/crash";
const NFILES: usize = 10;

/// The content of file `f{i}`: different sizes, several 4 KiB write chunks.
fn crash_content(i: usize) -> Vec<u8> {
    pattern(300 + i * 2900, 40 + i as u8)
}

/// Is file `i` deleted by the workload (and after which step)?
fn deleted_at(i: usize) -> Option<usize> {
    // step j (j % 3 == 2) deletes f{j-2}
    if (i + 2) % 3 == 2 && i + 2 < NFILES {
        Some(i + 2)
    } else {
        None
    }
}

/// A fixed sequence of operations; with `fs.crash_after=N` the machine
/// dies somewhere in the middle.
fn crash_workload() -> TestResult {
    let _ = fs::mkdir(CRASH_DIR);
    for i in 0..NFILES {
        let f = try_or!(File::create(&format!("{}/f{}", CRASH_DIR, i)), "create");
        try_or!(f.write_all(&crash_content(i)), "write");
        drop(f);
        if i % 3 == 2 {
            try_or!(fs::unlink(&format!("{}/f{}", CRASH_DIR, i - 2)), "unlink");
        }
        if i % 4 == 0 {
            try_or!(fs::mkdir(&format!("{}/d{}", CRASH_DIR, i)), "mkdir");
        }
    }
    try_or!(fs::write_file(&format!("{}/done", CRASH_DIR), b"done"), "write the marker");
    println!("crash_workload: finished with {} disk writes", fs::fsstat().disk_writes);
    Ok(())
}

/// After a crash and a reboot: every operation must have happened
/// completely or not at all, in order, and the file system must still work.
fn crash_check() -> TestResult {
    let entries = match fs::read_dir(CRASH_DIR) {
        Ok(e) => e,
        Err(Errno::ENOENT) => Vec::new(), // crashed before the first mkdir
        Err(e) => return Err(format!("read_dir({}): {}", CRASH_DIR, e)),
    };
    let names: Vec<String> = entries.iter().map(|e| String::from(e.name())).collect();
    let done = names.iter().any(|n| n == "done");
    // how far did the workload get? the last file that exists tells us
    let mut last_seen: Option<usize> = None;
    for n in &names {
        let numbered = |p: char| n.strip_prefix(p).is_some_and(|r| r.parse::<usize>().is_ok());
        let ok = n == "." || n == ".." || n == "done" || numbered('f') || numbered('d') || n.starts_with("after");
        ensure!(ok, "unexpected entry '{}' in {}", n, CRASH_DIR);
        if let Some(i) = n.strip_prefix('f').and_then(|s| s.parse::<usize>().ok()) {
            ensure!(i < NFILES, "unexpected file {}", n);
            last_seen = Some(last_seen.map_or(i, |l: usize| l.max(i)));
        }
    }
    for i in 0..NFILES {
        let path = format!("{}/f{}", CRASH_DIR, i);
        let want = crash_content(i);
        let exists = names.iter().any(|n| *n == format!("f{}", i));
        match last_seen {
            Some(last) if i < last => {
                // the workload went past file i: it must be complete, unless deleted by now
                let gone_ok = deleted_at(i).is_some_and(|step| step <= last);
                if !exists {
                    ensure!(gone_ok, "f{} is missing although the workload got to f{}", i, last);
                    continue;
                }
                let data = try_or!(fs::read(&path), "read f{}", i);
                ensure!(data == want, "f{} is incomplete or wrong ({} of {} bytes) although later files exist", i, data.len(), want.len());
            }
            Some(last) if i == last => {
                // the file being written when the power failed: a prefix of
                // its content, in whole 4 KiB write chunks
                let data = try_or!(fs::read(&path), "read f{}", i);
                ensure!(data.len() % 4096 == 0 || data.len() == want.len(), "f{} has {} bytes: a torn write (not a multiple of 4096)", i, data.len());
                ensure!(data[..] == want[..data.len()], "f{} contains wrong data", i);
                ensure!(!done || data == want, "the workload finished but f{} is incomplete", i);
            }
            _ => ensure!(!exists, "f{} exists although earlier files do not", i),
        }
        if exists {
            let st = try_or!(fs::stat(&path), "stat");
            ensure!(st.nlink == 1, "f{} has {} links", i, st.nlink);
        }
    }
    for n in names.iter().filter(|n| n.strip_prefix('d').is_some_and(|r| r.parse::<usize>().is_ok())) {
        let p = format!("{}/{}", CRASH_DIR, n);
        let inner = try_or!(fs::read_dir(&p), "read_dir {}", p);
        ensure!(inner.len() == 2, "directory {} should hold just . and ..", p);
    }
    if done {
        ensure_eq!(try_or!(fs::read(&format!("{}/done", CRASH_DIR)), "read done"), b"done".to_vec(), "the marker");
    }
    // The file system must still work - and must not hand out blocks or
    // inodes that are still in use: write new files, then re-read everything.
    let _ = fs::mkdir(CRASH_DIR);
    for k in 0..8 {
        try_or!(fs::write_file(&format!("{}/after{}", CRASH_DIR, k), &pattern(6000, 200 + k as u8)), "write after recovery");
    }
    for k in 0..8 {
        let back = try_or!(fs::read(&format!("{}/after{}", CRASH_DIR, k)), "read after{}", k);
        ensure!(back == pattern(6000, 200 + k as u8), "after{} is wrong", k);
    }
    for i in 0..NFILES {
        if let Ok(data) = fs::read(&format!("{}/f{}", CRASH_DIR, i)) {
            ensure!(data[..] == crash_content(i)[..data.len()], "f{} was overwritten by new files: blocks were allocated twice", i);
        }
    }
    // Leaks: once everything the workload made is deleted again, the disk
    // must be exactly as empty as before the workload (`crash_baseline`).
    if let Some((blocks, inodes)) = baseline() {
        for e in try_or!(fs::read_dir(CRASH_DIR), "read_dir") {
            let n = e.name();
            if n != "." && n != ".." {
                try_or!(fs::unlink(&format!("{}/{}", CRASH_DIR, n)), "unlink {}", n);
            }
        }
        try_or!(fs::unlink(CRASH_DIR), "unlink {}", CRASH_DIR);
        let st = fs::fsstat();
        ensure!(
            st.free_inodes == inodes,
            "{} inode(s) leaked: {} free after deleting everything, {} before the workload",
            inodes as i64 - st.free_inodes as i64,
            st.free_inodes,
            inodes
        );
        ensure!(
            st.free_blocks == blocks,
            "{} block(s) leaked: {} free after deleting everything, {} before the workload",
            blocks as i64 - st.free_blocks as i64,
            st.free_blocks,
            blocks
        );
    }
    Ok(())
}

/// (free blocks, free inodes) on the pristine disk, from the command line
/// (plain atomics: the tests of one lab must not depend on another lab).
static BASE_BLOCKS: AtomicU64 = AtomicU64::new(u64::MAX);
static BASE_INODES: AtomicU64 = AtomicU64::new(u64::MAX);

fn baseline() -> Option<(u64, u64)> {
    match BASE_BLOCKS.load(Ordering::Relaxed) {
        u64::MAX => None,
        b => Some((b, BASE_INODES.load(Ordering::Relaxed))),
    }
}

/// Print the free counts of the pristine disk (run before the workload).
fn crash_baseline() -> TestResult {
    let st = fs::fsstat();
    println!("crash_baseline: {} {}", st.free_blocks, st.free_inodes);
    Ok(())
}

#[no_mangle]
pub fn main(args: &[&str]) -> i32 {
    match args.get(1).copied() {
        Some("crash_workload") => return test::run("fstest", tests![crash_workload], &[]),
        Some("crash_baseline") => return test::run("fstest", tests![crash_baseline], &[]),
        Some("crash_check") => {
            // fstest crash_check [FREE_BLOCKS FREE_INODES]
            if let (Some(b), Some(i)) = (args.get(2).and_then(|v| v.parse().ok()), args.get(3).and_then(|v| v.parse().ok())) {
                BASE_BLOCKS.store(b, Ordering::Relaxed);
                BASE_INODES.store(i, Ordering::Relaxed);
            }
            return test::run("fstest", tests![crash_check], &[]);
        }
        _ => {}
    }
    test::run(
        "fstest",
        tests![
            lseek_whence,
            lseek_past_the_end_makes_a_hole,
            lseek_errors,
            lseek_shared_offset,
            lseek_append_ignores_offset,
            bigfile_write_and_read,
            bigfile_truncate_frees_everything,
            bigfile_random_access,
            cache_hits_on_reread,
            cache_stays_correct_under_pressure,
            symlink_basic,
            symlink_relative_target,
            symlink_to_directory,
            symlink_dangling_and_loops,
            symlink_unlink_removes_the_link,
            journal_normal_operation,
        ],
        &args[1..],
    )
}
