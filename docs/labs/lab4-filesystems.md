# Lab 4: File systems

> OSTEP chapters 39-42: files and directories (39), file system
> implementation (40), locality (41), crash consistency: fsck and
> journaling (42).

Niko OS stores its files in **VSFS**, the Very Simple File System
(`labs/vsfs`), in the spirit of OSTEP chapter 40 and xv6. It is plain Rust
on top of a block device, so the same code runs in the kernel (on the
virtio disk), in the `mkfs` and `fsck` tools (on an image file), and in
the tests on your machine - including on a disk that can "lose power" at
any block write. Read `labs/vsfs/src/lib.rs` (disk layout, layers) first.

```text
 | boot | super | log header | log blocks (30) | inodes | bitmap | data ... |   1 KiB blocks
```

## Tasks

| tier | task | where | points |
|------|------|-------|--------|
| 1 | The `lseek` system call | `kernel/src/syscall/file.rs` | 5 |
| 1 | fsck, part 1: blocks and the bitmap | `labs/vsfs/src/fsck.rs` | 10 |
| 2 | fsck, part 2: inodes and directories | `labs/vsfs/src/fsck.rs` | 10 |
| 2 | Large files: the double-indirect block | `labs/vsfs/src/fs.rs` (`bmap`, `truncate`) | 10 |
| 2 | An LRU block cache | `labs/vsfs/src/cache.rs` | 15 |
| 3 | Symbolic links | `labs/vsfs/src/fs.rs` (`symlink`, `readlink`, path lookup) | 20 |
| 4 | Journaling and crash recovery | `labs/vsfs/src/journal.rs` | 30 |

### Tier 1: lseek

Every open file has an offset (shared by `dup`ed descriptors and after
`fork`). Implement `sys_lseek(fd, offset, whence)` with `SEEK_SET`,
`SEEK_CUR` and `SEEK_END`; the comment above it lists the error cases.
Seeking past the end is allowed - a later write leaves a *hole* that
reads as zeros (the file system already supports holes).

```sh
make run CMD="fstest lseek"
```

### Tiers 1-2: fsck

`fsck` reads the whole disk and reports every inconsistency it finds
(it does not repair). Part 1 checks blocks: every block an inode uses must
be in the data area, used once, and marked in the bitmap; every marked
block must be used. Part 2 checks inodes and directories: `.` and `..`,
entries pointing to free inodes, link counts, orphans. `fsck.rs` lists the
exact `Problem`s to report. The tests damage a disk in a dozen precise ways
and expect exactly the right reports - and none on a clean disk.

```sh
cd labs/vsfs && cargo test --test fsck_blocks --test fsck_inodes
cargo run -p mkfs --bin fsck -- target/fs.img         # check a real disk image
```

### Tier 2: large files

An inode has 11 direct block addresses and one single-indirect block (256
more) - files are limited to 267 KiB. Add the double-indirect block
(256 x 256 more blocks, about 64 MiB): in `bmap` (find, and when writing
allocate, the block for a file offset) and in `truncate` (free everything,
indirect blocks included).

```sh
cd labs/vsfs && cargo test --test bigfile
make run CMD="fstest bigfile"
```

### Tier 2: a block cache

Without a cache, every path lookup reads the root directory from disk
again. Write an LRU cache of `capacity` blocks (`cache.rs`). It is
write-through, so evicting is just forgetting. Then compare disk reads with
and without it: `fsstat` (and the `df` program) report reads, writes, hits
and misses.

```sh
cd labs/vsfs && cargo test --test cache
make run KARGS=fs.cache CMD="fstest cache"
```

### Tier 3: symbolic links

A symlink is a small file whose content is a path. Create them
(`symlink`), read them (`readlink`), and - the interesting part - follow
them during path lookup: in the middle of a path (`/a/link/b`), relative
to the link's directory, chains of links, and loops (`ELOOP` after
`MAX_SYMLINK_DEPTH`). `O_NOFOLLOW` (used by `lstat`) opens the link itself.
The `ln -s` program uses your system call.

```sh
cd labs/vsfs && cargo test --test symlink
make run CMD="fstest symlink"
```

### Tier 4: journaling

Creating a file changes several blocks (inode, bitmap, directory). If the
power fails half-way, the disk is inconsistent - `fsck` shows it. With a
write-ahead log, every operation becomes **atomic**: its blocks are first
written to the log, then a single header write commits them, then they are
copied home; after a crash, mount replays a committed log. `journal.rs`
spells out the protocol. The file system already groups its writes into
transactions (`begin_op`/`end_op`) that fit the log.

The tests crash a disk in memory **at every single block write** of a
workload and check after recovery that each operation happened completely
or not at all. In QEMU, the boot option `fs.crash_after=N` cuts the power
after N disk writes; booting again shows what a real crash would leave:

```sh
cd labs/vsfs && cargo test --test journal
make run KARGS=fs.journal CMD="fstest journal"
make crashtest N=300 KARGS=fs.journal     # boot, crash after 300 writes, reboot, check, fsck
make grade LAB=fs TIER=4                  # the same at several crash points
```

`fstest crash_check` verifies that every file of the workload is either
missing or complete (only whole 4 KiB writes, in order), that new files do
not overwrite old ones, and that after deleting everything no block or
inode has leaked. Try `make crashtest N=40` *without* `fs.journal`: the
damage it reports - and what your fsck finds on `target/crash.img` - is
what journaling prevents.

## Testing and grading

* `cd labs/vsfs && cargo test` - fast, precise, and includes the
  exhaustive crash tests.
* `fstest` in QEMU; `make grade LAB=fs`.
* Your fsck is also a debugging tool for the other tiers: run it on the
  disk image after your tests.

## Questions to think about

1. What is the largest file VSFS supports with the double-indirect block?
   How many disk reads does reading the last byte of such a file take,
   with and without the cache?
2. Why is the cache write-through? What would a write-back cache gain, and
   what would it need for crash safety?
3. How do hard links and symbolic links differ when the target is deleted
   or renamed? Why may hard links not point to directories?
4. The journal writes every block twice. What does ext4's "ordered" mode
   do to avoid writing file *data* twice, and what does it give up?
5. Your journal assumes the disk writes blocks atomically and in order.
   What breaks if the disk reorders writes - and what do real systems do
   about it (barriers, checksums)?
