//! File system calls. The real work happens in `fs` (kernel glue) and the
//! `vsfs` crate (the file system itself); these functions move arguments
//! and data between user memory and the kernel.

use super::{copy_in, copy_out, put, user_str, SysResult};
use crate::fs::{self, file::File, file::FileKind, pipe::Pipe};
use crate::task;
use abi::Errno;
use alloc::sync::Arc;
use alloc::vec;

/// Data moves between user memory and files in chunks of this size.
/// (It also bounds the size of one file-system transaction, see Lab 4.)
const CHUNK: usize = 4096;

fn cwd() -> u32 {
    *task::current_process().cwd.lock()
}

pub fn sys_read(fd: usize, buf: usize, n: usize) -> SysResult {
    let f = task::current_process().file(fd)?;
    if n == 0 {
        return Ok(0);
    }
    // Reject impossible buffers before blocking on the file (e.g. a read
    // from the console would otherwise wait for input first).
    if !crate::mm::layout::is_user_range(buf, n) {
        return Err(Errno::EFAULT);
    }
    let is_inode = matches!(f.kind, FileKind::Inode { .. });
    let mut kbuf = vec![0u8; n.min(CHUNK)];
    let mut total = 0;
    loop {
        let want = (n - total).min(CHUNK);
        let k = match f.read(&mut kbuf[..want]) {
            Ok(k) => k,
            Err(e) if total == 0 => return Err(e),
            Err(_) => break,
        };
        copy_out(buf + total, &kbuf[..k])?;
        total += k;
        // Regular files: keep going until done or EOF. Pipes and the
        // console return what is available now.
        if k < want || !is_inode || total == n {
            break;
        }
    }
    Ok(total)
}

pub fn sys_write(fd: usize, buf: usize, n: usize) -> SysResult {
    let f = task::current_process().file(fd)?;
    if n > 0 && !crate::mm::layout::is_user_range(buf, n) {
        return Err(Errno::EFAULT);
    }
    let mut kbuf = vec![0u8; n.min(CHUNK)];
    let mut total = 0;
    while total < n {
        let want = (n - total).min(CHUNK);
        copy_in(&mut kbuf[..want], buf + total)?;
        let k = match f.write(&kbuf[..want]) {
            Ok(k) => k,
            Err(e) if total == 0 => return Err(e),
            Err(_) => break,
        };
        total += k;
        if k < want {
            break;
        }
    }
    Ok(total)
}

pub fn sys_open(path: usize, flags: usize) -> SysResult {
    let path = user_str(path)?;
    let f = fs::open(cwd(), &path, flags)?;
    let p = task::current_process();
    let fd = p.files.lock().alloc(f);
    fd // on failure the File is dropped here, outside the lock
}

pub fn sys_close(fd: usize) -> SysResult {
    let p = task::current_process();
    let f = p.files.lock().take(fd)?;
    drop(f); // may sleep (last reference to an inode): no locks held here
    Ok(0)
}

pub fn sys_dup(fd: usize) -> SysResult {
    let p = task::current_process();
    let f = p.file(fd)?;
    let r = p.files.lock().alloc(f);
    r
}

pub fn sys_dup2(old: usize, new: usize) -> SysResult {
    let p = task::current_process();
    let f = p.file(old)?;
    if old == new {
        return Ok(new);
    }
    let prev = p.files.lock().set(new, f)?;
    drop(prev);
    Ok(new)
}

/// pipe(int fds[2])
pub fn sys_pipe(fds: usize) -> SysResult {
    let pipe = Pipe::new();
    let r = File::new(FileKind::Pipe { pipe: pipe.clone(), write_end: false }, true, false);
    let w = File::new(FileKind::Pipe { pipe, write_end: true }, false, true);
    let p = task::current_process();
    let (rfd, wfd) = {
        let mut t = p.files.lock();
        let rfd = t.alloc(r)?;
        match t.alloc(w) {
            Ok(wfd) => (rfd, wfd),
            Err(e) => {
                let rf = t.take(rfd);
                drop(t);
                drop(rf);
                return Err(e);
            }
        }
    };
    let pair = [rfd as i32, wfd as i32];
    if let Err(e) = put(fds, &pair) {
        let mut t = p.files.lock();
        let a = t.take(rfd);
        let b = t.take(wfd);
        drop(t);
        drop((a, b));
        return Err(e);
    }
    Ok(0)
}

pub fn sys_fstat(fd: usize, out: usize) -> SysResult {
    let f = task::current_process().file(fd)?;
    let st = f.stat()?;
    put(out, &st)?;
    Ok(0)
}

/// getdents(fd, buf, len): read directory entries (abi::DirEntry records).
/// Returns the number of bytes written, 0 at the end of the directory.
pub fn sys_getdents(fd: usize, buf: usize, len: usize) -> SysResult {
    let f = task::current_process().file(fd)?;
    let inum = f.inum().ok_or(Errno::ENOTDIR)?;
    let max = len / core::mem::size_of::<abi::DirEntry>();
    if max == 0 {
        return Err(Errno::EINVAL);
    }
    let entries = {
        let mut off = f.offset.lock();
        fs::getdents(inum, &mut off, max)?
    };
    let sz = core::mem::size_of::<abi::DirEntry>();
    for (i, e) in entries.iter().enumerate() {
        put(buf + i * sz, e)?;
    }
    Ok(entries.len() * sz)
}

/// lseek(fd, offset, whence) -> new offset.
///
/// Lab 4, tier 1. Only inode-backed files can seek (pipes and the console
/// give ESPIPE). `whence` is one of abi::seek::{SEEK_SET, SEEK_CUR,
/// SEEK_END}; the resulting offset must not be negative (EINVAL). Seeking
/// past the end is allowed: a later write leaves a hole that reads as zeros.
pub fn sys_lseek(fd: usize, offset: isize, whence: usize) -> SysResult {
    // BEGIN SOLUTION
    let f = task::current_process().file(fd)?;
    let inum = match f.kind {
        FileKind::Inode { inum } => inum,
        _ => return Err(Errno::ESPIPE),
    };
    let mut pos = f.offset.lock();
    let base: i64 = match whence {
        abi::seek::SEEK_SET => 0,
        abi::seek::SEEK_CUR => *pos as i64,
        abi::seek::SEEK_END => fs::stat_inode(inum)?.size as i64,
        _ => return Err(Errno::EINVAL),
    };
    let new = base.checked_add(offset as i64).ok_or(Errno::EINVAL)?;
    if new < 0 {
        return Err(Errno::EINVAL);
    }
    *pos = new as u64;
    Ok(new as usize)
    // END SOLUTION
    // STUDENT: let _ = (fd, offset, whence);
    // STUDENT: Err(Errno::ENOSYS) // TODO (Lab 4, tier 1)
}

pub fn sys_mkdir(path: usize) -> SysResult {
    let path = user_str(path)?;
    fs::mkdir(cwd(), &path)?;
    Ok(0)
}

pub fn sys_mknod(path: usize, major: usize) -> SysResult {
    let path = user_str(path)?;
    fs::mknod(cwd(), &path, major as u16)?;
    Ok(0)
}

pub fn sys_unlink(path: usize) -> SysResult {
    let path = user_str(path)?;
    fs::unlink(cwd(), &path)?;
    Ok(0)
}

pub fn sys_link(old: usize, new: usize) -> SysResult {
    let old = user_str(old)?;
    let new = user_str(new)?;
    fs::link(cwd(), &old, &new)?;
    Ok(0)
}

/// symlink(target, linkpath) - Lab 4, tier 3 (the work is in vsfs).
pub fn sys_symlink(target: usize, path: usize) -> SysResult {
    let target = user_str(target)?;
    let path = user_str(path)?;
    fs::symlink(cwd(), &target, &path)?;
    Ok(0)
}

/// readlink(path, buf, len) -> length of the target - Lab 4, tier 3.
pub fn sys_readlink(path: usize, buf: usize, len: usize) -> SysResult {
    let path = user_str(path)?;
    let target = fs::readlink(cwd(), &path)?;
    let n = target.len().min(len);
    copy_out(buf, &target.as_bytes()[..n])?;
    Ok(n)
}

pub fn sys_chdir(path: usize) -> SysResult {
    let path = user_str(path)?;
    let p = task::current_process();
    let old = *p.cwd.lock();
    let new = fs::chdir(old, &path)?; // takes a reference on `new`
    *p.cwd.lock() = new;
    fs::release_inode(old);
    Ok(0)
}

pub fn sys_getcwd(buf: usize, len: usize) -> SysResult {
    let path = fs::getcwd(cwd())?;
    if path.len() + 1 > len {
        return Err(Errno::ERANGE);
    }
    copy_out(buf, path.as_bytes())?;
    copy_out(buf + path.len(), &[0])?;
    Ok(path.len())
}

pub fn sys_fsstat(out: usize) -> SysResult {
    let st = fs::stats();
    put(out, &st)?;
    Ok(0)
}

pub fn sys_sync() -> SysResult {
    fs::sync()?;
    Ok(0)
}

#[allow(dead_code)]
fn _assert_types(_: Arc<File>) {}
