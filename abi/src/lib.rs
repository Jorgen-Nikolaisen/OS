//! The contract between the Niko OS kernel and user programs.
//!
//! Everything both sides must agree on lives here: syscall numbers, error
//! codes, flag bits and the layout of structs that cross the boundary.
//! Syscall numbers follow the Linux riscv64 table where an equivalent exists
//! (so `strace`-style intuition carries over); Niko-specific calls start at 500.
//!
//! Calling convention: `a7` = syscall number, `a0..a5` = arguments,
//! `a0` = return value. Negative return values are `-errno`.
#![no_std]

/// Syscall numbers.
pub mod nr {
    pub const GETCWD: usize = 17;
    pub const DUP: usize = 23;
    pub const DUP2: usize = 24;
    pub const MKNOD: usize = 33;
    pub const MKDIR: usize = 34;
    pub const UNLINK: usize = 35;
    pub const SYMLINK: usize = 36; // Lab 4 (file systems), tier 3
    pub const LINK: usize = 37;
    pub const CHDIR: usize = 49;
    pub const OPEN: usize = 56;
    pub const CLOSE: usize = 57;
    pub const PIPE: usize = 59;
    pub const GETDENTS: usize = 61;
    pub const LSEEK: usize = 62; // Lab 4 (file systems), tier 1
    pub const READ: usize = 63;
    pub const WRITE: usize = 64;
    pub const READLINK: usize = 78; // Lab 4 (file systems), tier 3
    pub const FSTAT: usize = 80;
    /// Terminate the whole process (all threads).
    pub const EXIT: usize = 93;
    pub const FUTEX: usize = 98;
    /// Sleep for `a0` milliseconds.
    pub const SLEEP: usize = 101;
    /// Microseconds since boot.
    pub const CLOCK: usize = 113;
    pub const YIELD: usize = 124;
    pub const KILL: usize = 129;
    /// setpriority(pid, nice)
    pub const SETPRIORITY: usize = 140;
    pub const GETPRIORITY: usize = 141;
    /// Power off the machine with exit code `a0` (used by test runs).
    pub const SHUTDOWN: usize = 142;
    pub const GETPID: usize = 172;
    pub const GETPPID: usize = 173;
    pub const GETTID: usize = 178;
    /// sbrk(increment) -> old break
    pub const SBRK: usize = 214;
    pub const FORK: usize = 220;
    pub const EXEC: usize = 221;
    /// wait(pid, *status, options) -> pid
    pub const WAIT: usize = 260;

    // ---- Niko-specific ----
    /// thread_create(entry, arg, stack_top) -> tid
    pub const THREAD_CREATE: usize = 500;
    /// thread_exit(code) -> !
    pub const THREAD_EXIT: usize = 501;
    /// thread_join(tid) -> code
    pub const THREAD_JOIN: usize = 502;
    /// getprocs(*ProcInfo, max) -> count
    pub const GETPROCS: usize = 510;
    /// sched_stats(tid, *TaskStats) -> 0   (Lab 1, tier 2)
    pub const SCHED_STATS: usize = 511;
    /// Name of the active scheduling policy: sched_policy(*buf, len) -> len
    pub const SCHED_POLICY: usize = 512;
    /// vmprint(*buf, len) -> length of the dump: write the caller's page
    /// table dump into buf (truncated to len), or print it on the console if
    /// buf is null (Lab 2, tier 1)
    pub const VMPRINT: usize = 520;
    /// va2pa(va) -> physical address or -EFAULT (Lab 2, tier 1)
    pub const VA2PA: usize = 521;
    /// memstat(*MemStat) -> 0
    pub const MEMSTAT: usize = 522;
    /// set_rss_limit(pages): cap resident pages, 0 = no limit (Lab 2, tier 4)
    pub const SET_RSS_LIMIT: usize = 523;
    /// fsstat(*FsStat) -> 0  (block I/O counters, Lab 4)
    pub const FSSTAT: usize = 530;
    /// sync(): flush file system state to disk
    pub const SYNC: usize = 531;
}

/// Error numbers (Linux values).
#[derive(Clone, Copy, PartialEq, Eq)]
#[repr(transparent)]
pub struct Errno(pub i32);

macro_rules! errnos {
    ($($name:ident = $val:expr, $msg:expr;)*) => {
        impl Errno {
            $(pub const $name: Errno = Errno($val);)*
            /// Short symbolic name, e.g. `"ENOENT"`.
            pub fn name(self) -> &'static str {
                match self.0 { $($val => stringify!($name),)* _ => "E???" }
            }
            /// Human readable description.
            pub fn message(self) -> &'static str {
                match self.0 { $($val => $msg,)* _ => "unknown error" }
            }
        }
    };
}

errnos! {
    EPERM = 1, "operation not permitted";
    ENOENT = 2, "no such file or directory";
    ESRCH = 3, "no such process";
    EINTR = 4, "interrupted";
    EIO = 5, "I/O error";
    E2BIG = 7, "argument list too long";
    ENOEXEC = 8, "exec format error";
    EBADF = 9, "bad file descriptor";
    ECHILD = 10, "no child processes";
    EAGAIN = 11, "try again";
    ENOMEM = 12, "out of memory";
    EACCES = 13, "permission denied";
    EFAULT = 14, "bad address";
    EBUSY = 16, "resource busy";
    EEXIST = 17, "file exists";
    EXDEV = 18, "cross-device link";
    ENODEV = 19, "no such device";
    ENOTDIR = 20, "not a directory";
    EISDIR = 21, "is a directory";
    EINVAL = 22, "invalid argument";
    ENFILE = 23, "file table overflow";
    EMFILE = 24, "too many open files";
    ENOTTY = 25, "not a terminal";
    EFBIG = 27, "file too large";
    ENOSPC = 28, "no space left on device";
    ESPIPE = 29, "illegal seek";
    EROFS = 30, "read-only file system";
    EMLINK = 31, "too many links";
    EPIPE = 32, "broken pipe";
    ERANGE = 34, "result out of range";
    EDEADLK = 35, "deadlock would occur";
    ENAMETOOLONG = 36, "file name too long";
    ENOSYS = 38, "function not implemented";
    ENOTEMPTY = 39, "directory not empty";
    ELOOP = 40, "too many symbolic links";
}

impl Errno {
    /// Encode as a syscall return value (`-errno`).
    pub const fn as_ret(self) -> isize {
        -(self.0 as isize)
    }
    /// Decode a raw syscall return value.
    pub fn from_ret(ret: isize) -> Result<usize, Errno> {
        if ret < 0 && ret >= -4095 {
            Err(Errno((-ret) as i32))
        } else {
            Ok(ret as usize)
        }
    }
}

impl core::fmt::Debug for Errno {
    fn fmt(&self, f: &mut core::fmt::Formatter) -> core::fmt::Result {
        write!(f, "{}", self.name())
    }
}

impl core::fmt::Display for Errno {
    fn fmt(&self, f: &mut core::fmt::Formatter) -> core::fmt::Result {
        write!(f, "{} ({})", self.message(), self.name())
    }
}

/// Flags for `open`.
pub mod open {
    pub const O_RDONLY: usize = 0x0;
    pub const O_WRONLY: usize = 0x1;
    pub const O_RDWR: usize = 0x2;
    pub const O_ACCMODE: usize = 0x3;
    pub const O_CREAT: usize = 0x40;
    pub const O_EXCL: usize = 0x80;
    pub const O_TRUNC: usize = 0x200;
    pub const O_APPEND: usize = 0x400;
    pub const O_DIRECTORY: usize = 0x10000;
    /// Do not follow a symbolic link in the last path component (Lab 4).
    pub const O_NOFOLLOW: usize = 0x20000;
}

/// `whence` values for `lseek`.
pub mod seek {
    pub const SEEK_SET: usize = 0;
    pub const SEEK_CUR: usize = 1;
    pub const SEEK_END: usize = 2;
}

/// Options for `wait`.
pub mod wait {
    /// Return 0 immediately if no child has exited.
    pub const WNOHANG: usize = 1;
}

/// Operations for `futex(addr, op, val)`.
pub mod futex {
    /// Sleep if `*addr == val` (atomically with respect to WAKE).
    pub const WAIT: usize = 0;
    /// Wake up to `val` threads sleeping on `addr`; returns how many woke.
    pub const WAKE: usize = 1;
}

/// Limits shared by kernel and user space.
pub mod limits {
    /// Maximum length of a path, including the terminating NUL.
    pub const MAXPATH: usize = 256;
    /// Maximum number of exec arguments.
    pub const MAXARG: usize = 32;
    /// Maximum length of a single file name.
    pub const NAME_MAX: usize = 28;
    /// Open files per process.
    pub const NOFILE: usize = 32;
    /// Default nice value; valid range is -20 (most favoured) ..= 19.
    pub const NICE_DEFAULT: i32 = 0;
    pub const NICE_MIN: i32 = -20;
    pub const NICE_MAX: i32 = 19;
}

/// Exit statuses the kernel uses for abnormal termination
/// (the shell prints a message for these).
pub mod exit {
    /// A Rust panic in a user program (`user_lib` panic handler).
    pub const PANIC: i32 = 101;
    /// Killed by `kill()` or after an illegal instruction: 128 + SIGKILL.
    pub const KILLED: i32 = 137;
    /// Invalid memory access ("segmentation fault"): 128 + SIGSEGV.
    pub const SEGFAULT: i32 = 139;
}

/// Kind of a file system object.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
#[repr(u16)]
pub enum FileType {
    None = 0,
    Dir = 1,
    File = 2,
    Device = 3,
    Symlink = 4,
}

impl FileType {
    pub fn from_u16(v: u16) -> FileType {
        match v {
            1 => FileType::Dir,
            2 => FileType::File,
            3 => FileType::Device,
            4 => FileType::Symlink,
            _ => FileType::None,
        }
    }
}

/// Result of `fstat`.
#[derive(Clone, Copy, Debug)]
#[repr(C)]
pub struct Stat {
    /// Device number (always 1 for the root disk).
    pub dev: u32,
    /// Inode number.
    pub ino: u32,
    /// `FileType` as u16.
    pub kind: u16,
    pub nlink: u16,
    pub _pad: u32,
    pub size: u64,
}

impl Stat {
    pub const fn zeroed() -> Stat {
        Stat { dev: 0, ino: 0, kind: 0, nlink: 0, _pad: 0, size: 0 }
    }
    pub fn file_type(&self) -> FileType {
        FileType::from_u16(self.kind)
    }
}

/// One directory entry as returned by `getdents`.
#[derive(Clone, Copy)]
#[repr(C)]
pub struct DirEntry {
    pub ino: u32,
    pub kind: u16,
    pub name_len: u16,
    pub name: [u8; limits::NAME_MAX],
}

impl DirEntry {
    pub const fn zeroed() -> DirEntry {
        DirEntry { ino: 0, kind: 0, name_len: 0, name: [0; limits::NAME_MAX] }
    }
    pub fn name(&self) -> &str {
        let n = (self.name_len as usize).min(limits::NAME_MAX);
        core::str::from_utf8(&self.name[..n]).unwrap_or("?")
    }
}

/// Process states as reported by `getprocs`.
pub mod pstate {
    pub const RUNNABLE: u8 = 1;
    pub const RUNNING: u8 = 2;
    pub const SLEEPING: u8 = 3;
    pub const ZOMBIE: u8 = 4;
    pub fn name(s: u8) -> &'static str {
        match s {
            RUNNABLE => "runnable",
            RUNNING => "running",
            SLEEPING => "sleeping",
            ZOMBIE => "zombie",
            _ => "?",
        }
    }
}

/// One row of `getprocs` (one per thread).
#[derive(Clone, Copy)]
#[repr(C)]
pub struct ProcInfo {
    pub pid: i32,
    pub tid: i32,
    pub ppid: i32,
    pub nice: i32,
    /// See [`pstate`].
    pub state: u8,
    /// CPU currently running the thread, or -1.
    pub cpu: i8,
    pub _pad: [u8; 2],
    /// Resident user pages.
    pub mem_pages: u32,
    /// Timer ticks charged to this thread.
    pub ticks: u64,
    pub name: [u8; 16],
}

impl ProcInfo {
    pub const fn zeroed() -> ProcInfo {
        ProcInfo {
            pid: 0, tid: 0, ppid: 0, nice: 0, state: 0, cpu: -1, _pad: [0; 2],
            mem_pages: 0, ticks: 0, name: [0; 16],
        }
    }
    pub fn name(&self) -> &str {
        let n = self.name.iter().position(|&b| b == 0).unwrap_or(16);
        core::str::from_utf8(&self.name[..n]).unwrap_or("?")
    }
}

/// Per-thread scheduling statistics (Lab 1, tier 2: `sched_stats`).
#[derive(Clone, Copy, Debug, Default)]
#[repr(C)]
pub struct TaskStats {
    /// Microseconds spent running on a CPU.
    pub run_us: u64,
    /// Microseconds spent runnable but waiting for a CPU.
    pub wait_us: u64,
    /// Number of times the thread was dispatched onto a CPU.
    pub dispatches: u64,
    /// Number of times it was preempted by the timer.
    pub preemptions: u64,
    /// Microseconds from creation until it first ran.
    pub first_run_us: u64,
}

/// Memory statistics (`memstat`).
#[derive(Clone, Copy, Debug, Default)]
#[repr(C)]
pub struct MemStat {
    pub total_frames: u64,
    pub free_frames: u64,
    /// Resident user pages of the calling process.
    pub proc_resident: u64,
    /// Page faults handled for the calling process.
    pub proc_faults: u64,
    /// Pages the calling process has swapped out / in (Lab 2, tier 4).
    pub proc_swap_outs: u64,
    pub proc_swap_ins: u64,
    /// The calling process's resident set limit in pages (0 = none).
    pub proc_rss_limit: u64,
    /// Swap slots (pages) in use / available in total.
    pub swap_used: u64,
    pub swap_total: u64,
}

/// File system statistics (`fsstat`).
#[derive(Clone, Copy, Debug, Default)]
#[repr(C)]
pub struct FsStat {
    pub disk_reads: u64,
    pub disk_writes: u64,
    pub cache_hits: u64,
    pub cache_misses: u64,
    pub free_blocks: u64,
    pub free_inodes: u64,
}
