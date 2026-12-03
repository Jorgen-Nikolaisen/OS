//! Pipes: a bounded buffer between a writer and a reader - the classic
//! producer/consumer problem, solved with a spinlock and sleep/wakeup.

use crate::sync::SpinLock;
use crate::task::{current_killed, sleep, wakeup};
use abi::Errno;
use alloc::boxed::Box;
use alloc::sync::Arc;

pub const PIPE_SIZE: usize = 4096;

struct Inner {
    buf: Box<[u8; PIPE_SIZE]>,
    /// Total bytes read / written so far (indices wrap modulo PIPE_SIZE).
    nread: usize,
    nwrite: usize,
    read_open: bool,
    write_open: bool,
}

pub struct Pipe {
    inner: SpinLock<Inner>,
}

impl Pipe {
    pub fn new() -> Arc<Pipe> {
        Arc::new(Pipe {
            inner: SpinLock::new(
                "pipe",
                Inner { buf: Box::new([0; PIPE_SIZE]), nread: 0, nwrite: 0, read_open: true, write_open: true },
            ),
        })
    }

    fn read_chan(&self) -> usize {
        self as *const Pipe as usize
    }

    fn write_chan(&self) -> usize {
        self as *const Pipe as usize + 1
    }

    /// Read at least one byte (blocking while the pipe is empty and a writer
    /// exists). Returns 0 at end of file (no writers left).
    pub fn read(&self, dst: &mut [u8]) -> Result<usize, Errno> {
        let mut p = self.inner.lock();
        while p.nread == p.nwrite && p.write_open {
            if current_killed() {
                return Err(Errno::EINTR);
            }
            p = sleep(self.read_chan(), p);
        }
        let mut n = 0;
        while n < dst.len() && p.nread != p.nwrite {
            dst[n] = p.buf[p.nread % PIPE_SIZE];
            p.nread += 1;
            n += 1;
        }
        wakeup(self.write_chan());
        Ok(n)
    }

    /// Write all of `src`, blocking while the pipe is full.
    pub fn write(&self, src: &[u8]) -> Result<usize, Errno> {
        let mut p = self.inner.lock();
        let mut i = 0;
        while i < src.len() {
            if !p.read_open {
                return if i > 0 { Ok(i) } else { Err(Errno::EPIPE) };
            }
            if current_killed() {
                return Err(Errno::EINTR);
            }
            if p.nwrite == p.nread + PIPE_SIZE {
                // full: let the reader drain it
                wakeup(self.read_chan());
                p = sleep(self.write_chan(), p);
            } else {
                let w = p.nwrite;
                p.buf[w % PIPE_SIZE] = src[i];
                p.nwrite += 1;
                i += 1;
            }
        }
        wakeup(self.read_chan());
        Ok(i)
    }

    /// One end was closed (its last file descriptor went away).
    pub fn close(&self, write_end: bool) {
        let mut p = self.inner.lock();
        if write_end {
            p.write_open = false;
            wakeup(self.read_chan());
        } else {
            p.read_open = false;
            wakeup(self.write_chan());
        }
    }

    /// Bytes waiting to be read.
    #[allow(dead_code)]
    pub fn available(&self) -> usize {
        let p = self.inner.lock();
        p.nwrite - p.nread
    }
}
