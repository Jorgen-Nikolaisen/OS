//! Files and directories.

use crate::syscall::*;
use abi::{nr, open::*, DirEntry, Errno, FileType, Stat};
use alloc::string::String;
use alloc::vec::Vec;

fn cstr(s: &str) -> Vec<u8> {
    let mut v = Vec::with_capacity(s.len() + 1);
    v.extend_from_slice(s.as_bytes());
    v.push(0);
    v
}

/// An open file descriptor, closed when dropped.
pub struct File {
    fd: usize,
}

impl File {
    /// `open(path, flags)` with flags from `abi::open` (O_RDONLY, O_CREAT, ...).
    pub fn open(path: &str, flags: usize) -> Result<File, Errno> {
        let p = cstr(path);
        let fd = ret(syscall2(nr::OPEN, p.as_ptr() as usize, flags))?;
        Ok(File { fd })
    }

    /// Open for reading.
    pub fn open_read(path: &str) -> Result<File, Errno> {
        File::open(path, O_RDONLY)
    }

    /// Create (or truncate) for writing.
    pub fn create(path: &str) -> Result<File, Errno> {
        File::open(path, O_WRONLY | O_CREAT | O_TRUNC)
    }

    /// Wrap an existing descriptor (it will be closed on drop).
    pub fn from_fd(fd: usize) -> File {
        File { fd }
    }

    /// Give up ownership of the descriptor without closing it.
    pub fn into_fd(self) -> usize {
        let fd = self.fd;
        core::mem::forget(self);
        fd
    }

    pub fn fd(&self) -> usize {
        self.fd
    }

    pub fn read(&self, buf: &mut [u8]) -> Result<usize, Errno> {
        crate::syscall::read(self.fd, buf)
    }

    pub fn write(&self, buf: &[u8]) -> Result<usize, Errno> {
        crate::syscall::write(self.fd, buf)
    }

    pub fn write_all(&self, buf: &[u8]) -> Result<(), Errno> {
        crate::io::write_all(self.fd, buf)
    }

    pub fn read_to_end(&self) -> Result<Vec<u8>, Errno> {
        let mut out = Vec::new();
        let mut buf = alloc::vec![0u8; 4096];
        loop {
            let n = self.read(&mut buf)?;
            if n == 0 {
                return Ok(out);
            }
            out.extend_from_slice(&buf[..n]);
        }
    }

    pub fn read_to_string(&self) -> Result<String, Errno> {
        let v = self.read_to_end()?;
        Ok(String::from_utf8_lossy(&v).into_owned())
    }

    pub fn stat(&self) -> Result<Stat, Errno> {
        fstat(self.fd)
    }

    /// lseek (Lab 4, tier 1). `whence` from `abi::seek`.
    pub fn seek(&self, offset: i64, whence: usize) -> Result<u64, Errno> {
        ret(syscall3(nr::LSEEK, self.fd, offset as usize, whence)).map(|v| v as u64)
    }
}

impl Drop for File {
    fn drop(&mut self) {
        let _ = close(self.fd);
    }
}

pub fn fstat(fd: usize) -> Result<Stat, Errno> {
    let mut st = Stat::zeroed();
    ret(syscall2(nr::FSTAT, fd, &mut st as *mut Stat as usize))?;
    Ok(st)
}

/// stat(path) (follows symbolic links).
pub fn stat(path: &str) -> Result<Stat, Errno> {
    File::open(path, O_RDONLY)?.stat()
}

/// lstat(path): like stat, but does not follow a symlink in the last
/// component (Lab 4, tier 3).
pub fn lstat(path: &str) -> Result<Stat, Errno> {
    File::open(path, O_RDONLY | O_NOFOLLOW)?.stat()
}

pub fn exists(path: &str) -> bool {
    stat(path).is_ok()
}

/// Read a whole file.
pub fn read(path: &str) -> Result<Vec<u8>, Errno> {
    File::open_read(path)?.read_to_end()
}

pub fn read_to_string(path: &str) -> Result<String, Errno> {
    File::open_read(path)?.read_to_string()
}

/// Create/truncate `path` and write `data` to it.
pub fn write_file(path: &str, data: &[u8]) -> Result<(), Errno> {
    File::create(path)?.write_all(data)
}

/// All entries of directory `path` (including "." and "..").
pub fn read_dir(path: &str) -> Result<Vec<DirEntry>, Errno> {
    let f = File::open(path, O_RDONLY | O_DIRECTORY)?;
    let mut out = Vec::new();
    let mut buf = alloc::vec![DirEntry::zeroed(); 16];
    loop {
        let bytes = ret(syscall3(
            nr::GETDENTS,
            f.fd,
            buf.as_mut_ptr() as usize,
            buf.len() * core::mem::size_of::<DirEntry>(),
        ))?;
        if bytes == 0 {
            return Ok(out);
        }
        let n = bytes / core::mem::size_of::<DirEntry>();
        out.extend_from_slice(&buf[..n]);
    }
}

pub fn mkdir(path: &str) -> Result<(), Errno> {
    let p = cstr(path);
    ret(syscall1(nr::MKDIR, p.as_ptr() as usize)).map(|_| ())
}

pub fn mknod(path: &str, major: u16) -> Result<(), Errno> {
    let p = cstr(path);
    ret(syscall2(nr::MKNOD, p.as_ptr() as usize, major as usize)).map(|_| ())
}

/// Remove a file, symlink or empty directory.
pub fn unlink(path: &str) -> Result<(), Errno> {
    let p = cstr(path);
    ret(syscall1(nr::UNLINK, p.as_ptr() as usize)).map(|_| ())
}

/// Create a hard link `new` to `old`.
pub fn link(old: &str, new: &str) -> Result<(), Errno> {
    let a = cstr(old);
    let b = cstr(new);
    ret(syscall2(nr::LINK, a.as_ptr() as usize, b.as_ptr() as usize)).map(|_| ())
}

/// Create a symbolic link at `path` pointing to `target` (Lab 4, tier 3).
pub fn symlink(target: &str, path: &str) -> Result<(), Errno> {
    let a = cstr(target);
    let b = cstr(path);
    ret(syscall2(nr::SYMLINK, a.as_ptr() as usize, b.as_ptr() as usize)).map(|_| ())
}

/// The target of symbolic link `path` (Lab 4, tier 3).
pub fn readlink(path: &str) -> Result<String, Errno> {
    let p = cstr(path);
    let mut buf = alloc::vec![0u8; abi::limits::MAXPATH];
    let n = ret(syscall3(nr::READLINK, p.as_ptr() as usize, buf.as_mut_ptr() as usize, buf.len()))?;
    Ok(String::from_utf8_lossy(&buf[..n]).into_owned())
}

pub fn chdir(path: &str) -> Result<(), Errno> {
    let p = cstr(path);
    ret(syscall1(nr::CHDIR, p.as_ptr() as usize)).map(|_| ())
}

pub fn getcwd() -> Result<String, Errno> {
    let mut buf = alloc::vec![0u8; abi::limits::MAXPATH];
    let n = ret(syscall2(nr::GETCWD, buf.as_mut_ptr() as usize, buf.len()))?;
    Ok(String::from_utf8_lossy(&buf[..n]).into_owned())
}

/// A pipe: (read end, write end).
pub fn pipe() -> Result<(File, File), Errno> {
    let mut fds = [0i32; 2];
    ret(syscall1(nr::PIPE, fds.as_mut_ptr() as usize))?;
    Ok((File::from_fd(fds[0] as usize), File::from_fd(fds[1] as usize)))
}

pub fn dup(fd: usize) -> Result<usize, Errno> {
    ret(syscall1(nr::DUP, fd))
}

pub fn dup2(old: usize, new: usize) -> Result<usize, Errno> {
    ret(syscall2(nr::DUP2, old, new))
}

pub fn fsstat() -> abi::FsStat {
    let mut st = abi::FsStat::default();
    let _ = syscall1(nr::FSSTAT, &mut st as *mut _ as usize);
    st
}

pub fn sync() -> Result<(), Errno> {
    ret(syscall0(nr::SYNC)).map(|_| ())
}

pub fn file_type_char(t: FileType) -> char {
    match t {
        FileType::Dir => 'd',
        FileType::File => '-',
        FileType::Device => 'c',
        FileType::Symlink => 'l',
        FileType::None => '?',
    }
}
