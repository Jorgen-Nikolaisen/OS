//! Open files and file descriptor tables.
//!
//! A `File` is an *open file description*: what an `open()` returns. File
//! descriptors are indices into a per-process `FdTable` of `Arc<File>`s;
//! `dup()` and `fork()` make several descriptors share one `File` (and thus
//! one offset), exactly like Unix.

use super::pipe::Pipe;
use crate::sync::SleepLock;
use abi::{limits::NOFILE, Errno, Stat};
use alloc::sync::Arc;
use alloc::vec::Vec;

/// Device numbers for device inodes (`mknod`).
pub const DEV_CONSOLE: u16 = 1;
pub const DEV_NULL: u16 = 2;

pub enum FileKind {
    /// The terminal (also reachable as device DEV_CONSOLE).
    Console,
    /// One end of a pipe.
    Pipe { pipe: Arc<Pipe>, write_end: bool },
    /// A file, directory or symlink in the file system.
    Inode { inum: u32 },
    /// A device inode other than the console.
    Device { major: u16, inum: u32 },
}

pub struct File {
    pub kind: FileKind,
    pub readable: bool,
    pub writable: bool,
    pub append: bool,
    /// Current offset (inode files). A sleep lock, so concurrent reads on a
    /// shared descriptor are serialised like on Unix.
    pub offset: SleepLock<u64>,
}

impl File {
    pub fn new(kind: FileKind, readable: bool, writable: bool) -> Arc<File> {
        Arc::new(File { kind, readable, writable, append: false, offset: SleepLock::new("file-off", 0) })
    }

    pub fn new_with(kind: FileKind, readable: bool, writable: bool, append: bool) -> Arc<File> {
        Arc::new(File { kind, readable, writable, append, offset: SleepLock::new("file-off", 0) })
    }

    pub fn read(&self, buf: &mut [u8]) -> Result<usize, Errno> {
        if !self.readable {
            return Err(Errno::EBADF);
        }
        match &self.kind {
            FileKind::Console => crate::console::read(buf),
            FileKind::Pipe { pipe, .. } => pipe.read(buf),
            FileKind::Inode { inum } => {
                let mut off = self.offset.lock();
                let n = super::read_inode(*inum, *off, buf)?;
                *off += n as u64;
                Ok(n)
            }
            FileKind::Device { major, .. } => match *major {
                DEV_CONSOLE => crate::console::read(buf),
                DEV_NULL => Ok(0),
                _ => Err(Errno::ENODEV),
            },
        }
    }

    pub fn write(&self, buf: &[u8]) -> Result<usize, Errno> {
        if !self.writable {
            return Err(Errno::EBADF);
        }
        match &self.kind {
            FileKind::Console => {
                crate::console::write_bytes(buf);
                Ok(buf.len())
            }
            FileKind::Pipe { pipe, .. } => pipe.write(buf),
            FileKind::Inode { inum } => {
                let mut off = self.offset.lock();
                if self.append {
                    *off = super::stat_inode(*inum)?.size;
                }
                let n = super::write_inode(*inum, *off, buf)?;
                *off += n as u64;
                Ok(n)
            }
            FileKind::Device { major, .. } => match *major {
                DEV_CONSOLE => {
                    crate::console::write_bytes(buf);
                    Ok(buf.len())
                }
                DEV_NULL => Ok(buf.len()),
                _ => Err(Errno::ENODEV),
            },
        }
    }

    pub fn stat(&self) -> Result<Stat, Errno> {
        match &self.kind {
            FileKind::Inode { inum } | FileKind::Device { inum, .. } => super::stat_inode(*inum),
            _ => {
                let mut st = Stat::zeroed();
                st.kind = abi::FileType::Device as u16;
                st.nlink = 1;
                Ok(st)
            }
        }
    }

    /// The inode behind this file, if any.
    pub fn inum(&self) -> Option<u32> {
        match &self.kind {
            FileKind::Inode { inum } | FileKind::Device { inum, .. } => Some(*inum),
            _ => None,
        }
    }
}

impl Drop for File {
    fn drop(&mut self) {
        match &self.kind {
            FileKind::Pipe { pipe, write_end } => pipe.close(*write_end),
            FileKind::Inode { inum } | FileKind::Device { inum, .. } => super::release_inode(*inum),
            FileKind::Console => {}
        }
    }
}

/// A process's open files.
#[derive(Clone)]
pub struct FdTable {
    fds: Vec<Option<Arc<File>>>,
}

impl FdTable {
    pub fn new() -> FdTable {
        FdTable { fds: alloc::vec![None; NOFILE] }
    }

    pub fn get(&self, fd: usize) -> Result<Arc<File>, Errno> {
        self.fds.get(fd).and_then(|f| f.clone()).ok_or(Errno::EBADF)
    }

    /// Install `f` at the lowest free descriptor.
    pub fn alloc(&mut self, f: Arc<File>) -> Result<usize, Errno> {
        match self.fds.iter().position(|x| x.is_none()) {
            Some(fd) => {
                self.fds[fd] = Some(f);
                Ok(fd)
            }
            None => Err(Errno::EMFILE),
        }
    }

    /// Install `f` at `fd`, returning what was there (drop it outside locks!).
    pub fn set(&mut self, fd: usize, f: Arc<File>) -> Result<Option<Arc<File>>, Errno> {
        let slot = self.fds.get_mut(fd).ok_or(Errno::EBADF)?;
        Ok(slot.replace(f))
    }

    /// Remove descriptor `fd`; the caller drops the returned file (outside
    /// any spinlock, because closing may sleep).
    pub fn take(&mut self, fd: usize) -> Result<Arc<File>, Errno> {
        self.fds.get_mut(fd).and_then(|f| f.take()).ok_or(Errno::EBADF)
    }

    /// Remove everything (process exit); the caller drops the result.
    pub fn take_all(&mut self) -> Vec<Arc<File>> {
        self.fds.iter_mut().filter_map(|f| f.take()).collect()
    }
}
