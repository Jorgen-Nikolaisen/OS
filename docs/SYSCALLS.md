# System calls

Call number in `a7`, arguments in `a0..a5`, `ecall`; the result is in `a0`.
A negative result is `-errno` (Linux error numbers, `abi::Errno`). Numbers
follow Linux/RISC-V where a Linux equivalent exists; Niko-specific calls
are 500 and up. User programs use the wrappers in `user_lib`
(`user/src/syscall.rs`, `process.rs`, `fs.rs`, `thread.rs`) rather than
raw numbers. Pointers are user virtual addresses; a bad one gives
`EFAULT`.

## Processes and threads

| nr | call | result / notes |
|----|------|----------------|
| 220 | `fork()` | child pid in the parent, 0 in the child |
| 221 | `exec(path, argv)` | only returns on error. `argv` is a NULL-terminated array of C strings (at most 32). `EBUSY` if the process has several threads |
| 93 | `exit(status)` | ends the whole process (all threads) |
| 260 | `wait(pid, *status, options)` | pid of a reaped child; `pid = -1`: any child; `options = WNOHANG` (1): return 0 if none has exited. `ECHILD` without children |
| 129 | `kill(pid)` | the process exits with status 137 at its next kernel entry |
| 172 | `getpid()` | |
| 173 | `getppid()` | |
| 178 | `gettid()` | thread id (the pid is the tid of the first thread) |
| 124 | `yield()` | give up the CPU |
| 101 | `sleep(ms)` | |
| 113 | `clock()` | microseconds since boot |
| 140 | `setpriority(pid, nice)` | nice -20 (most favoured) .. 19; `pid = 0`: the caller |
| 141 | `getpriority(pid)` | `nice + 20` (so the result is never negative) |
| 142 | `shutdown(status)` | power off; QEMU exits with `status` (used by test runs) |
| 500 | `thread_create(entry, arg, stack_top)` | tid; the thread starts at `entry(arg)` on the given stack |
| 501 | `thread_exit(code)` | ends the calling thread (the process if it is the last) |
| 502 | `thread_join(tid)` | the thread's exit code, after it exited |
| 98 | `futex(addr, op, val)` | `op = WAIT` (0): sleep while `*addr == val` (`EAGAIN` if not equal); `op = WAKE` (1): wake up to `val` sleepers, returns how many |
| 510 | `getprocs(*ProcInfo, max)` | one row per thread (`ps`) |
| 511 | `sched_stats(tid, *TaskStats)` | Lab 1, tier 2: run/wait time, dispatches, preemptions; `tid = 0`: the caller |
| 512 | `sched_policy(*buf, len)` | name of the active scheduler, e.g. `rr` |
| 513 | `kconfig(key, keylen, *buf, buflen)` | value of a boot option (`ENOENT` if not set; flags have value `1`) |

Exit statuses: 0..=255 from `exit`, 101 = the program panicked, 137 =
killed, 139 = segmentation fault (`abi::exit`).

## Memory

| nr | call | result / notes |
|----|------|----------------|
| 214 | `sbrk(increment)` | the old program break; grows or shrinks the heap |
| 520 | `vmprint(*buf, len)` | Lab 2, tier 1: the caller's page-table dump into `buf` (truncated to `len`), or on the console if `buf` is NULL; returns the full length |
| 521 | `va2pa(va)` | Lab 2, tier 1: physical address behind `va`, or `EFAULT` |
| 522 | `memstat(*MemStat)` | free/total frames; the caller's resident pages, page faults, swap-ins/-outs, RSS limit; swap slots used/total |
| 523 | `set_rss_limit(pages)` | Lab 2, tier 4: at most `pages` resident pages (0 = no limit, else >= 8). Needs `vm.swap` (`ENOSYS`) and a swap disk (`ENODEV`) |

## Files

| nr | call | result / notes |
|----|------|----------------|
| 56 | `open(path, flags)` | fd. Flags (`abi::open`): `O_RDONLY`, `O_WRONLY`, `O_RDWR`, `O_CREAT`, `O_EXCL`, `O_TRUNC`, `O_APPEND`, `O_DIRECTORY`, `O_NOFOLLOW` (Lab 4: open a symlink itself) |
| 57 | `close(fd)` | |
| 63 | `read(fd, *buf, n)` | bytes read, 0 at end of file |
| 64 | `write(fd, *buf, n)` | bytes written |
| 62 | `lseek(fd, offset, whence)` | Lab 4, tier 1: the new offset. `SEEK_SET`/`CUR`/`END` = 0/1/2; `ESPIPE` for pipes and the console |
| 59 | `pipe(*fds)` | two `i32`s: read end, write end |
| 23 | `dup(fd)` | a new fd for the same open file (shared offset) |
| 24 | `dup2(old, new)` | `new` now refers to `old`'s file |
| 80 | `fstat(fd, *Stat)` | inode number, type, link count, size |
| 61 | `getdents(fd, *DirEntry, bytes)` | bytes of `DirEntry`s written, 0 at the end |
| 34 | `mkdir(path)` | |
| 33 | `mknod(path, major)` | device file: 1 = console, 2 = null |
| 35 | `unlink(path)` | removes a name; directories must be empty |
| 37 | `link(old, new)` | another name for a file (not directories) |
| 36 | `symlink(target, path)` | Lab 4, tier 3 |
| 78 | `readlink(path, *buf, len)` | Lab 4, tier 3: length of the target |
| 49 | `chdir(path)` | |
| 17 | `getcwd(*buf, len)` | length of the path |
| 530 | `fsstat(*FsStat)` | disk reads/writes, cache hits/misses, free blocks and inodes |
| 531 | `sync()` | writes are synchronous; kept for compatibility |

Limits (`abi::limits`): paths 256 bytes, names 28 bytes, 32 open files per
process, 32 `exec` arguments.
