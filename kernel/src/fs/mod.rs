//! The kernel's file system layer: mounts VSFS (the `vsfs` crate) on the
//! virtio disk and offers the operations the system calls need.
//!
//! The whole file system is protected by one sleep lock. That is simple and
//! safe - a thread may sleep on disk I/O while holding it - but it means
//! only one file system operation runs at a time. (Pipes and the console do
//! not go through here, so they are unaffected.)

pub mod file;
pub mod pipe;

use crate::drivers::virtio_blk;
use crate::sync::SleepLock;
use abi::open::*;
use abi::{Errno, FileType, Stat};
use alloc::string::String;
use alloc::sync::Arc;
use alloc::vec::Vec;
use core::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use file::{File, FileKind};
use vsfs::{Block, BlockDevice, Options, Vsfs, BSIZE};

pub const ROOT_INUM: u32 = vsfs::layout::ROOT_INUM;

/// Crash testing (Lab 4, tier 4): with the boot option `fs.crash_after=N`
/// the machine "loses power" right before the (N+1)-th block write to the
/// file system disk: that write and all later ones never happen, and QEMU
/// exits with status [`CRASH_EXIT`]. Booting again with the same disk image
/// shows what a real power failure at that moment would have left behind.
static CRASH_AFTER: AtomicUsize = AtomicUsize::new(usize::MAX);
static DISK_WRITES: AtomicUsize = AtomicUsize::new(0);
static CRASHED: AtomicBool = AtomicBool::new(false);
pub const CRASH_EXIT: u16 = 99;

/// Disk 0 as a VSFS block device (one 1 KiB block = two 512-byte sectors).
pub struct KernelDisk;

impl BlockDevice for KernelDisk {
    fn read_block(&mut self, bno: u32, buf: &mut Block) {
        virtio_blk::rw(0, bno as u64 * (BSIZE / virtio_blk::SECTOR_SIZE) as u64, buf, false);
    }
    fn write_block(&mut self, bno: u32, buf: &Block) {
        if CRASHED.load(Ordering::SeqCst) {
            return;
        }
        let n = DISK_WRITES.fetch_add(1, Ordering::SeqCst);
        if n >= CRASH_AFTER.load(Ordering::Relaxed) {
            CRASHED.store(true, Ordering::SeqCst);
            crate::println!("fs: simulated power failure before block write {} (block {})", n + 1, bno);
            crate::qemu_exit::exit_failure(CRASH_EXIT);
        }
        // the device only reads from the buffer for a write
        let mut tmp = vsfs::new_block();
        tmp.copy_from_slice(buf);
        virtio_blk::rw(0, bno as u64 * (BSIZE / virtio_blk::SECTOR_SIZE) as u64, &mut tmp[..], true);
    }
    fn num_blocks(&self) -> u32 {
        (virtio_blk::capacity_bytes(0) / BSIZE as u64) as u32
    }
}

static FS: SleepLock<Option<Vsfs<KernelDisk>>> = SleepLock::new("fs", None);

/// Mount the root file system (must run in a thread: it sleeps on I/O).
pub fn init() {
    let mut g = FS.lock();
    if g.is_some() {
        return;
    }
    if !virtio_blk::present(0) {
        crate::log_warn!("fs", "no disk: running without a file system");
        return;
    }
    let opts = Options {
        cache_blocks: if crate::config::flag("fs.cache") { 64 } else { 0 },
        journal: crate::config::flag("fs.journal"),
    };
    if let Some(n) = crate::config::get_usize("fs.crash_after") {
        crate::log_warn!("fs", "crash test: the power fails after {} more block writes", n);
        CRASH_AFTER.store(n, Ordering::Relaxed);
    }
    match Vsfs::mount(KernelDisk, opts) {
        Ok(fs) => {
            let sb = *fs.superblock();
            crate::log_info!(
                "fs",
                "mounted VSFS: {} blocks, {} inodes{}{}",
                sb.size,
                sb.ninodes,
                if opts.cache_blocks > 0 { ", block cache" } else { "" },
                if opts.journal { ", journaling" } else { "" }
            );
            *g = Some(fs);
        }
        Err(e) => crate::log_warn!("fs", "cannot mount the disk: {}", e),
    }
}

/// Run `f` with exclusive access to the file system.
fn with<R>(f: impl FnOnce(&mut Vsfs<KernelDisk>) -> Result<R, Errno>) -> Result<R, Errno> {
    let mut g = FS.lock();
    match g.as_mut() {
        Some(fs) => f(fs),
        None => Err(Errno::ENODEV),
    }
}

#[allow(dead_code)]
pub fn is_mounted() -> bool {
    FS.lock().is_some()
}

/// open(path, flags)
pub fn open(cwd: u32, path: &str, flags: usize) -> Result<Arc<File>, Errno> {
    let acc = flags & O_ACCMODE;
    let readable = acc == O_RDONLY || acc == O_RDWR;
    let writable = acc == O_WRONLY || acc == O_RDWR;
    let (inum, kind, major) = with(|fs| {
        let follow = flags & O_NOFOLLOW == 0;
        let inum = match fs.lookup(cwd, path, follow) {
            Ok(i) => {
                if flags & O_CREAT != 0 && flags & O_EXCL != 0 {
                    return Err(Errno::EEXIST);
                }
                i
            }
            Err(Errno::ENOENT) if flags & O_CREAT != 0 => fs.create(cwd, path, FileType::File, 0)?,
            Err(e) => return Err(e),
        };
        let d = fs.dinode(inum)?;
        let kind = d.file_type();
        if kind == FileType::Dir && writable {
            return Err(Errno::EISDIR);
        }
        if flags & O_DIRECTORY != 0 && kind != FileType::Dir {
            return Err(Errno::ENOTDIR);
        }
        if flags & O_TRUNC != 0 && writable && kind == FileType::File {
            fs.truncate(inum)?;
        }
        fs.iget(inum);
        Ok((inum, kind, d.major))
    })?;
    let fk = if kind == FileType::Device { FileKind::Device { major, inum } } else { FileKind::Inode { inum } };
    Ok(File::new_with(fk, readable, writable, flags & O_APPEND != 0))
}

/// The whole contents of the regular file at `path` (for exec).
pub fn read_file(cwd: u32, path: &str) -> Result<Vec<u8>, Errno> {
    with(|fs| {
        let inum = fs.lookup(cwd, path, true)?;
        let d = fs.dinode(inum)?;
        if d.file_type() != FileType::File {
            return Err(Errno::EACCES);
        }
        let mut buf = alloc::vec![0u8; d.size as usize];
        let n = fs.read_at(inum, 0, &mut buf)?;
        buf.truncate(n);
        Ok(buf)
    })
}

pub fn read_inode(inum: u32, off: u64, buf: &mut [u8]) -> Result<usize, Errno> {
    with(|fs| fs.read_at(inum, off, buf))
}

pub fn write_inode(inum: u32, off: u64, buf: &[u8]) -> Result<usize, Errno> {
    with(|fs| fs.write_at(inum, off, buf))
}

pub fn stat_inode(inum: u32) -> Result<Stat, Errno> {
    with(|fs| fs.stat(inum))
}

/// Take an extra in-memory reference to `inum` (fork duplicating cwd).
pub fn retain_inode(inum: u32) {
    let _ = with(|fs| {
        fs.iget(inum);
        Ok(())
    });
}

/// Drop an in-memory reference (close, exit); may free an unlinked inode.
pub fn release_inode(inum: u32) {
    let _ = with(|fs| fs.iput(inum));
}

pub fn getdents(inum: u32, off: &mut u64, max: usize) -> Result<Vec<abi::DirEntry>, Errno> {
    with(|fs| fs.getdents(inum, off, max))
}

pub fn mkdir(cwd: u32, path: &str) -> Result<(), Errno> {
    with(|fs| fs.mkdir(cwd, path).map(|_| ()))
}

pub fn mknod(cwd: u32, path: &str, major: u16) -> Result<(), Errno> {
    with(|fs| fs.create(cwd, path, FileType::Device, major).map(|_| ()))
}

pub fn unlink(cwd: u32, path: &str) -> Result<(), Errno> {
    with(|fs| fs.unlink(cwd, path))
}

pub fn link(cwd: u32, old: &str, new: &str) -> Result<(), Errno> {
    with(|fs| fs.link(cwd, old, new))
}

pub fn symlink(cwd: u32, target: &str, path: &str) -> Result<(), Errno> {
    with(|fs| fs.symlink(cwd, target, path).map(|_| ()))
}

pub fn readlink(cwd: u32, path: &str) -> Result<String, Errno> {
    with(|fs| fs.readlink(cwd, path))
}

/// Resolve `path` as the new current directory; returns its inode with a
/// reference taken.
pub fn chdir(cwd: u32, path: &str) -> Result<u32, Errno> {
    with(|fs| {
        let inum = fs.lookup(cwd, path, true)?;
        if !fs.dinode(inum)?.is_dir() {
            return Err(Errno::ENOTDIR);
        }
        fs.iget(inum);
        Ok(inum)
    })
}

pub fn getcwd(inum: u32) -> Result<String, Errno> {
    with(|fs| fs.getcwd(inum))
}

pub fn stats() -> abi::FsStat {
    with(|fs| {
        let io = fs.io_stats();
        let (free_blocks, free_inodes) = fs.free_counts();
        Ok(abi::FsStat {
            disk_reads: io.reads,
            disk_writes: io.writes,
            cache_hits: io.cache_hits,
            cache_misses: io.cache_misses,
            free_blocks,
            free_inodes,
        })
    })
    .unwrap_or_default()
}

pub fn sync() -> Result<(), Errno> {
    // Writes are synchronous (write-through cache, journal commits at the
    // end of every operation), so there is nothing to flush.
    with(|_| Ok(()))
}

/// Run `f` on the mounted file system (for the kernel tests).
#[allow(dead_code)]
pub fn with_fs<R>(f: impl FnOnce(&mut Vsfs<KernelDisk>) -> Result<R, Errno>) -> Result<R, Errno> {
    with(f)
}
