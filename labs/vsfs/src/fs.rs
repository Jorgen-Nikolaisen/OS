//! The file system proper: allocation, inodes, directories, paths.
//!
//! Every operation that changes the disk runs inside a transaction
//! (`io.begin_op()` ... `io.end_op()`), so with journaling (tier 4) it is
//! atomic. Operations are not internally synchronised: the kernel wraps the
//! whole `Vsfs` in one sleep lock.

use crate::io::Io;
use crate::layout::*;
use crate::{new_block, Block, BlockDevice, Errno, FileType, IoStats, Options, Result, BSIZE};
use alloc::collections::BTreeMap;
use alloc::string::String;
use alloc::vec::Vec;

/// Follow at most this many symbolic links in one lookup (tier 3).
pub const MAX_SYMLINK_DEPTH: usize = 8;

/// Bytes written per transaction by `write_at` (keeps transactions small
/// enough for the log: 8 data blocks + indirect blocks + inode + bitmap).
const MAX_OP_BYTES: usize = 8 * BSIZE;

pub struct Vsfs<D: BlockDevice> {
    pub(crate) io: Io<D>,
    sb: SuperBlock,
    /// In-memory references (open files, current directories) per inode.
    /// An unlinked inode is only freed when its last reference goes away.
    refs: BTreeMap<u32, u32>,
}

fn get32(b: &[u8], off: usize) -> u32 {
    u32::from_le_bytes([b[off], b[off + 1], b[off + 2], b[off + 3]])
}
fn put32(b: &mut [u8], off: usize, v: u32) {
    b[off..off + 4].copy_from_slice(&v.to_le_bytes());
}

fn valid_name(name: &str) -> Result<()> {
    if name.is_empty() || name.contains('/') {
        return Err(Errno::EINVAL);
    }
    if name.len() > DIRSIZ {
        return Err(Errno::ENAMETOOLONG);
    }
    Ok(())
}

impl<D: BlockDevice> Vsfs<D> {
    // -----------------------------------------------------------------------
    // Creating and mounting
    // -----------------------------------------------------------------------

    /// Create a new, empty file system on `dev` (what `mkfs` does).
    pub fn format(dev: D, ninodes: u32, opts: Options) -> Result<Vsfs<D>> {
        let size = dev.num_blocks();
        let sb = SuperBlock::new(size, ninodes);
        if sb.datastart + 16 > size {
            return Err(Errno::ENOSPC);
        }
        let mut fs = Vsfs { io: Io::new(dev, sb.logstart, opts), sb, refs: BTreeMap::new() };
        // Zero all metadata blocks.
        let zero = new_block();
        for b in 0..sb.datastart {
            fs.io.write(b, &zero);
        }
        let mut blk = new_block();
        sb.encode(&mut blk);
        fs.io.write(1, &blk);
        // Metadata blocks are in use.
        for b in 0..sb.datastart {
            fs.mark_block(b, true)?;
        }
        // The root directory: "." and ".." both point to itself.
        fs.io.begin_op();
        let r = (|| {
            let root = fs.ialloc(FileType::Dir)?;
            assert_eq!(root, ROOT_INUM);
            fs.dir_add(root, ".", root)?;
            fs.dir_add(root, "..", root)?;
            let mut d = fs.dinode(root)?;
            d.nlink = 2;
            fs.write_dinode(root, &d)
        })();
        fs.io.end_op();
        r?;
        Ok(fs)
    }

    /// Mount an existing file system.
    pub fn mount(dev: D, opts: Options) -> Result<Vsfs<D>> {
        let mut dev = dev;
        let mut blk = new_block();
        if dev.num_blocks() < 2 {
            return Err(Errno::EINVAL);
        }
        dev.read_block(1, &mut blk);
        let sb = SuperBlock::decode(&blk);
        if !sb.is_sane() || sb.size > dev.num_blocks() {
            return Err(Errno::EINVAL);
        }
        let mut fs = Vsfs { io: Io::new(dev, sb.logstart, opts), sb, refs: BTreeMap::new() };
        if opts.journal {
            fs.io.recover();
        }
        Ok(fs)
    }

    /// Give back the device (e.g. to "reboot" in a test).
    pub fn into_device(self) -> D {
        self.io.dev
    }

    pub fn device(&mut self) -> &mut D {
        &mut self.io.dev
    }

    pub fn superblock(&self) -> &SuperBlock {
        &self.sb
    }

    pub fn io_stats(&self) -> IoStats {
        self.io.stats
    }

    pub fn journal_commits(&self) -> u64 {
        self.io.journal.commits
    }

    /// Read a block (through cache and journal).
    pub fn read_block(&mut self, bno: u32, buf: &mut Block) {
        self.io.read(bno, buf)
    }

    /// Write a block directly (no transaction). For tests and tools that
    /// want to damage a file system on purpose.
    pub fn write_block_raw(&mut self, bno: u32, buf: &Block) {
        self.io.write(bno, buf)
    }

    // -----------------------------------------------------------------------
    // Block allocation (the bitmap)
    // -----------------------------------------------------------------------

    /// Is block `bno` marked in use in the bitmap?
    pub fn block_in_use(&mut self, bno: u32) -> bool {
        let mut b = new_block();
        self.io.read(self.sb.bitmap_block(bno), &mut b);
        let bit = (bno % BPB) as usize;
        b[bit / 8] & (1 << (bit % 8)) != 0
    }

    fn mark_block(&mut self, bno: u32, used: bool) -> Result<()> {
        let bb = self.sb.bitmap_block(bno);
        let mut b = new_block();
        self.io.read(bb, &mut b);
        let bit = (bno % BPB) as usize;
        let mask = 1u8 << (bit % 8);
        if used {
            b[bit / 8] |= mask;
        } else {
            if b[bit / 8] & mask == 0 {
                return Err(Errno::EIO); // freeing a free block: corruption
            }
            b[bit / 8] &= !mask;
        }
        self.io.write(bb, &b);
        Ok(())
    }

    /// Allocate a zeroed data block.
    fn balloc(&mut self) -> Result<u32> {
        let mut b = new_block();
        for bmb in 0..self.sb.nbitmap() {
            self.io.read(self.sb.bmapstart + bmb, &mut b);
            for byte in 0..BSIZE {
                if b[byte] == 0xff {
                    continue;
                }
                for bit in 0..8 {
                    let bno = bmb * BPB + (byte * 8 + bit) as u32;
                    if bno >= self.sb.size {
                        return Err(Errno::ENOSPC);
                    }
                    if b[byte] & (1 << bit) == 0 && bno >= self.sb.datastart {
                        b[byte] |= 1 << bit;
                        self.io.write(self.sb.bmapstart + bmb, &b);
                        let zero = new_block();
                        self.io.write(bno, &zero);
                        return Ok(bno);
                    }
                }
            }
        }
        Err(Errno::ENOSPC)
    }

    fn bfree(&mut self, bno: u32) -> Result<()> {
        if bno < self.sb.datastart || bno >= self.sb.size {
            return Err(Errno::EIO);
        }
        self.mark_block(bno, false)
    }

    // -----------------------------------------------------------------------
    // Inodes
    // -----------------------------------------------------------------------

    fn check_inum(&self, inum: u32) -> Result<()> {
        if inum == 0 || inum >= self.sb.ninodes {
            Err(Errno::EINVAL)
        } else {
            Ok(())
        }
    }

    /// Read on-disk inode `inum`.
    pub fn dinode(&mut self, inum: u32) -> Result<Dinode> {
        self.check_inum(inum)?;
        let mut b = new_block();
        self.io.read(self.sb.inode_block(inum), &mut b);
        let off = (inum % IPB) as usize * INODE_SIZE;
        Ok(Dinode::decode(&b[off..off + INODE_SIZE]))
    }

    pub fn write_dinode(&mut self, inum: u32, d: &Dinode) -> Result<()> {
        self.check_inum(inum)?;
        let bno = self.sb.inode_block(inum);
        let mut b = new_block();
        self.io.read(bno, &mut b);
        let off = (inum % IPB) as usize * INODE_SIZE;
        d.encode(&mut b[off..off + INODE_SIZE]);
        self.io.write(bno, &b);
        Ok(())
    }

    /// Allocate a free inode of type `kind` (link count 0).
    pub fn ialloc(&mut self, kind: FileType) -> Result<u32> {
        let mut b = new_block();
        let nblocks = self.sb.ninodes.div_ceil(IPB);
        for ib in 0..nblocks {
            self.io.read(self.sb.inodestart + ib, &mut b);
            for slot in 0..IPB {
                let inum = ib * IPB + slot;
                if inum == 0 || inum >= self.sb.ninodes {
                    continue;
                }
                let off = slot as usize * INODE_SIZE;
                let d = Dinode::decode(&b[off..off + INODE_SIZE]);
                if d.kind == FileType::None as u16 {
                    let nd = Dinode { kind: kind as u16, ..Dinode::default() };
                    nd.encode(&mut b[off..off + INODE_SIZE]);
                    self.io.write(self.sb.inodestart + ib, &b);
                    return Ok(inum);
                }
            }
        }
        Err(Errno::ENOSPC)
    }

    /// Free inode `inum` and all its blocks.
    fn ifree(&mut self, inum: u32) -> Result<()> {
        let mut d = self.dinode(inum)?;
        self.truncate_dinode(&mut d)?;
        d = Dinode::default();
        self.write_dinode(inum, &d)
    }

    /// Entry `idx` of indirect block `ind`; allocate it if 0 and `alloc`.
    fn indirect_entry(&mut self, ind: u32, idx: usize, alloc: bool) -> Result<u32> {
        let mut b = new_block();
        self.io.read(ind, &mut b);
        let mut e = get32(&b[..], idx * 4);
        if e == 0 && alloc {
            e = self.balloc()?;
            // balloc may have written other blocks; re-read before modifying
            self.io.read(ind, &mut b);
            put32(&mut b[..], idx * 4, e);
            self.io.write(ind, &b);
        }
        Ok(e)
    }

    /// `*slot` or, if it is 0 and `alloc`, a newly allocated block stored there.
    fn slot_or_alloc(&mut self, slot: &mut u32, alloc: bool) -> Result<u32> {
        if *slot == 0 && alloc {
            *slot = self.balloc()?;
        }
        Ok(*slot)
    }

    /// The disk block holding block number `fbn` of the file. With `alloc`,
    /// missing blocks are allocated (and recorded in `d`, which the caller
    /// writes back). Without, 0 means "not allocated" (a hole).
    pub fn bmap(&mut self, d: &mut Dinode, fbn: usize, alloc: bool) -> Result<u32> {
        if fbn < NDIRECT {
            return self.slot_or_alloc(&mut d.addrs[fbn], alloc);
        }
        let fbn = fbn - NDIRECT;
        if fbn < NINDIRECT {
            let ind = self.slot_or_alloc(&mut d.addrs[INDIRECT], alloc)?;
            if ind == 0 {
                return Ok(0);
            }
            return self.indirect_entry(ind, fbn, alloc);
        }
        let fbn = fbn - NINDIRECT;
        // ---- Lab 4, tier 2: the double-indirect block ----
        // addrs[DINDIRECT] points to a block of NINDIRECT block numbers, each
        // of which points to a block of NINDIRECT data block numbers.
        // BEGIN SOLUTION
        if fbn < NINDIRECT * NINDIRECT {
            let dind = self.slot_or_alloc(&mut d.addrs[DINDIRECT], alloc)?;
            if dind == 0 {
                return Ok(0);
            }
            let l1 = self.indirect_entry(dind, fbn / NINDIRECT, alloc)?;
            if l1 == 0 {
                return Ok(0);
            }
            return self.indirect_entry(l1, fbn % NINDIRECT, alloc);
        }
        // END SOLUTION
        // STUDENT: let _ = fbn; // TODO (tier 2): use d.addrs[DINDIRECT]
        Err(Errno::EFBIG)
    }

    /// Free every block in indirect block `ind`, `levels` deep, and `ind`.
    fn free_indirect(&mut self, ind: u32, levels: u32) -> Result<()> {
        let mut b = new_block();
        self.io.read(ind, &mut b);
        for i in 0..NINDIRECT {
            let e = get32(&b[..], i * 4);
            if e != 0 {
                if levels > 1 {
                    self.free_indirect(e, levels - 1)?;
                } else {
                    self.bfree(e)?;
                }
            }
        }
        self.bfree(ind)
    }

    /// Free all of the file's blocks; size becomes 0. Caller writes `d`.
    fn truncate_dinode(&mut self, d: &mut Dinode) -> Result<()> {
        for i in 0..NDIRECT {
            if d.addrs[i] != 0 {
                self.bfree(d.addrs[i])?;
                d.addrs[i] = 0;
            }
        }
        if d.addrs[INDIRECT] != 0 {
            self.free_indirect(d.addrs[INDIRECT], 1)?;
            d.addrs[INDIRECT] = 0;
        }
        // BEGIN SOLUTION
        if d.addrs[DINDIRECT] != 0 {
            self.free_indirect(d.addrs[DINDIRECT], 2)?;
            d.addrs[DINDIRECT] = 0;
        }
        // END SOLUTION
        // STUDENT: // TODO (tier 2): free the double-indirect tree too
        d.size = 0;
        Ok(())
    }

    /// Truncate file `inum` to length 0.
    pub fn truncate(&mut self, inum: u32) -> Result<()> {
        self.io.begin_op();
        let r = (|| {
            let mut d = self.dinode(inum)?;
            self.truncate_dinode(&mut d)?;
            self.write_dinode(inum, &d)
        })();
        self.io.end_op();
        r
    }

    /// Read up to `buf.len()` bytes at offset `off`. Returns bytes read
    /// (0 at end of file). Holes read as zeros.
    pub fn read_at(&mut self, inum: u32, off: u64, buf: &mut [u8]) -> Result<usize> {
        let mut d = self.dinode(inum)?;
        if d.kind == FileType::None as u16 {
            return Err(Errno::EINVAL);
        }
        let size = d.size as u64;
        if off >= size {
            return Ok(0);
        }
        let n = buf.len().min((size - off) as usize);
        let mut done = 0;
        let mut blk = new_block();
        while done < n {
            let pos = off as usize + done;
            let fbn = pos / BSIZE;
            let boff = pos % BSIZE;
            let m = (BSIZE - boff).min(n - done);
            let bno = self.bmap(&mut d, fbn, false)?;
            if bno == 0 {
                buf[done..done + m].fill(0);
            } else {
                self.io.read(bno, &mut blk);
                buf[done..done + m].copy_from_slice(&blk[boff..boff + m]);
            }
            done += m;
        }
        Ok(n)
    }

    /// Write `data` at offset `off`, extending the file if needed.
    pub fn write_at(&mut self, inum: u32, off: u64, data: &[u8]) -> Result<usize> {
        let end = off.checked_add(data.len() as u64).ok_or(Errno::EFBIG)?;
        if end > (MAXFILE * BSIZE) as u64 || end > u32::MAX as u64 {
            return Err(Errno::EFBIG);
        }
        let mut done = 0;
        while done < data.len() {
            let pos = off as usize + done;
            let chunk = (data.len() - done).min(MAX_OP_BYTES - pos % BSIZE);
            self.io.begin_op();
            let r = self.write_chunk(inum, pos, &data[done..done + chunk]);
            self.io.end_op();
            match r {
                Ok(k) => done += k,
                Err(e) if done == 0 => return Err(e),
                Err(_) => break,
            }
        }
        Ok(done)
    }

    fn write_chunk(&mut self, inum: u32, off: usize, data: &[u8]) -> Result<usize> {
        let mut d = self.dinode(inum)?;
        if d.kind == FileType::None as u16 {
            return Err(Errno::EINVAL);
        }
        let mut done = 0;
        let mut blk = new_block();
        let mut err = None;
        while done < data.len() {
            let pos = off + done;
            let fbn = pos / BSIZE;
            let boff = pos % BSIZE;
            let m = (BSIZE - boff).min(data.len() - done);
            let bno = match self.bmap(&mut d, fbn, true) {
                Ok(b) => b,
                Err(e) => {
                    err = Some(e);
                    break;
                }
            };
            if m < BSIZE {
                self.io.read(bno, &mut blk);
            }
            blk[boff..boff + m].copy_from_slice(&data[done..done + m]);
            self.io.write(bno, &blk);
            done += m;
        }
        if off + done > d.size as usize {
            d.size = (off + done) as u32;
        }
        // bmap may have filled in new block addresses: always write back
        self.write_dinode(inum, &d)?;
        match err {
            Some(e) if done == 0 => Err(e),
            _ => Ok(done),
        }
    }

    pub fn stat(&mut self, inum: u32) -> Result<abi::Stat> {
        let d = self.dinode(inum)?;
        let mut st = abi::Stat::zeroed();
        st.dev = 1;
        st.ino = inum;
        st.kind = d.kind;
        st.nlink = d.nlink;
        st.size = d.size as u64;
        Ok(st)
    }

    // -----------------------------------------------------------------------
    // Directories
    // -----------------------------------------------------------------------

    /// All entries of directory `dir` with their byte offsets, free slots
    /// included (inum == 0).
    pub fn dir_slots(&mut self, dir: u32) -> Result<Vec<(u64, Dirent)>> {
        let mut d = self.dinode(dir)?;
        if !d.is_dir() {
            return Err(Errno::ENOTDIR);
        }
        let mut out = Vec::new();
        let mut blk = new_block();
        let nblocks = (d.size as usize).div_ceil(BSIZE);
        for fbn in 0..nblocks {
            let bno = self.bmap(&mut d, fbn, false)?;
            if bno == 0 {
                blk.fill(0);
            } else {
                self.io.read(bno, &mut blk);
            }
            for i in 0..BSIZE / DIRENT_SIZE {
                let off = (fbn * BSIZE + i * DIRENT_SIZE) as u64;
                if off >= d.size as u64 {
                    break;
                }
                out.push((off, Dirent::decode(&blk[i * DIRENT_SIZE..(i + 1) * DIRENT_SIZE])));
            }
        }
        Ok(out)
    }

    /// The used entries of directory `dir`.
    pub fn dir_entries(&mut self, dir: u32) -> Result<Vec<Dirent>> {
        Ok(self.dir_slots(dir)?.into_iter().map(|(_, e)| e).filter(|e| e.inum != 0).collect())
    }

    /// Look `name` up in directory `dir`: its inode number, if present.
    pub fn dir_lookup(&mut self, dir: u32, name: &str) -> Result<Option<u32>> {
        Ok(self.dir_slots(dir)?.into_iter().find(|(_, e)| e.inum != 0 && e.name_is(name)).map(|(_, e)| e.inum))
    }

    /// Add entry `name -> inum` to directory `dir` (does not touch link
    /// counts).
    pub fn dir_add(&mut self, dir: u32, name: &str, inum: u32) -> Result<()> {
        valid_name(name)?;
        let slots = self.dir_slots(dir)?;
        if slots.iter().any(|(_, e)| e.inum != 0 && e.name_is(name)) {
            return Err(Errno::EEXIST);
        }
        let off = match slots.iter().find(|(_, e)| e.inum == 0) {
            Some((off, _)) => *off,
            None => self.dinode(dir)?.size as u64,
        };
        let mut raw = [0u8; DIRENT_SIZE];
        Dirent::new(inum, name).encode(&mut raw);
        self.write_chunk(dir, off as usize, &raw)?;
        Ok(())
    }

    /// Remove entry `name` from `dir`; returns the inode it referred to.
    fn dir_remove(&mut self, dir: u32, name: &str) -> Result<u32> {
        let slots = self.dir_slots(dir)?;
        let (off, e) = slots.into_iter().find(|(_, e)| e.inum != 0 && e.name_is(name)).ok_or(Errno::ENOENT)?;
        let raw = [0u8; DIRENT_SIZE];
        self.write_chunk(dir, off as usize, &raw)?;
        Ok(e.inum)
    }

    fn dir_is_empty(&mut self, dir: u32) -> Result<bool> {
        Ok(self.dir_entries(dir)?.iter().all(|e| e.name_is(".") || e.name_is("..")))
    }

    /// Up to `max` entries of `dir` starting at byte offset `*off`
    /// (getdents). `*off` is advanced past the returned entries.
    pub fn getdents(&mut self, dir: u32, off: &mut u64, max: usize) -> Result<Vec<abi::DirEntry>> {
        let mut out = Vec::new();
        for (o, e) in self.dir_slots(dir)? {
            if o < *off {
                continue;
            }
            if out.len() == max {
                break;
            }
            *off = o + DIRENT_SIZE as u64;
            if e.inum == 0 {
                continue;
            }
            let mut de = abi::DirEntry::zeroed();
            de.ino = e.inum;
            de.kind = self.dinode(e.inum).map(|d| d.kind).unwrap_or(0);
            de.name_len = e.name_len() as u16;
            de.name = e.name;
            out.push(de);
        }
        Ok(out)
    }

    // -----------------------------------------------------------------------
    // Paths
    // -----------------------------------------------------------------------

    /// Resolve `path` (absolute, or relative to directory `cwd`) to an inode
    /// number. Symbolic links are followed, except in the last component
    /// when `follow_last` is false.
    pub fn lookup(&mut self, cwd: u32, path: &str, follow_last: bool) -> Result<u32> {
        self.resolve(cwd, path, follow_last, 0)
    }

    fn resolve(&mut self, cwd: u32, path: &str, follow_last: bool, depth: usize) -> Result<u32> {
        if path.is_empty() {
            return Err(Errno::ENOENT);
        }
        let mut cur = if path.starts_with('/') { ROOT_INUM } else { cwd };
        let comps: Vec<&str> = path.split('/').filter(|c| !c.is_empty()).collect();
        for (i, comp) in comps.iter().enumerate() {
            if comp.len() > DIRSIZ {
                return Err(Errno::ENAMETOOLONG);
            }
            if !self.dinode(cur)?.is_dir() {
                return Err(Errno::ENOTDIR);
            }
            let next = self.dir_lookup(cur, comp)?.ok_or(Errno::ENOENT)?;
            let is_last = i + 1 == comps.len();
            if self.dinode(next)?.file_type() == FileType::Symlink && (!is_last || follow_last) {
                // ---- Lab 4, tier 3: follow the symbolic link ----
                // Replace this component by the link's target (relative
                // targets are relative to the directory containing the
                // link, `cur`), keep the remaining components, and resolve
                // again. More than MAX_SYMLINK_DEPTH links: ELOOP.
                // BEGIN SOLUTION
                if depth >= MAX_SYMLINK_DEPTH {
                    return Err(Errno::ELOOP);
                }
                let target = self.read_link_target(next)?;
                let rest = comps[i + 1..].join("/");
                let newpath = if rest.is_empty() { target } else { alloc::format!("{}/{}", target, rest) };
                return self.resolve(cur, &newpath, follow_last, depth + 1);
                // END SOLUTION
                // STUDENT: let _ = depth;
                // STUDENT: return Err(Errno::ENOSYS); // TODO (tier 3)
            }
            cur = next;
        }
        Ok(cur)
    }

    /// Split `path` into (inode of the parent directory, last component).
    pub fn lookup_parent(&mut self, cwd: u32, path: &str) -> Result<(u32, String)> {
        let trimmed = path.trim_end_matches('/');
        if trimmed.is_empty() {
            return Err(Errno::EINVAL); // "/" has no parent entry
        }
        let (dir, name) = match trimmed.rfind('/') {
            Some(0) => ("/", &trimmed[1..]),
            Some(i) => (&trimmed[..i], &trimmed[i + 1..]),
            None => (".", trimmed),
        };
        valid_name(name)?;
        let parent = self.lookup(cwd, dir, true)?;
        if !self.dinode(parent)?.is_dir() {
            return Err(Errno::ENOTDIR);
        }
        Ok((parent, String::from(name)))
    }

    // -----------------------------------------------------------------------
    // Operations on names (each one is a transaction)
    // -----------------------------------------------------------------------

    fn op<T>(&mut self, f: impl FnOnce(&mut Self) -> Result<T>) -> Result<T> {
        self.io.begin_op();
        let r = f(self);
        self.io.end_op();
        r
    }

    /// Create a new file, device or empty directory at `path`.
    pub fn create(&mut self, cwd: u32, path: &str, kind: FileType, major: u16) -> Result<u32> {
        self.op(|fs| {
            let (parent, name) = fs.lookup_parent(cwd, path)?;
            if fs.dir_lookup(parent, &name)?.is_some() {
                return Err(Errno::EEXIST);
            }
            let inum = fs.ialloc(kind)?;
            let mut d = fs.dinode(inum)?;
            d.major = major;
            d.nlink = 1;
            fs.write_dinode(inum, &d)?;
            if kind == FileType::Dir {
                fs.dir_add(inum, ".", inum)?;
                fs.dir_add(inum, "..", parent)?;
                let mut d = fs.dinode(inum)?;
                d.nlink = 2; // the entry in the parent + "."
                fs.write_dinode(inum, &d)?;
            }
            if let Err(e) = fs.dir_add(parent, &name, inum) {
                fs.ifree(inum)?;
                return Err(e);
            }
            if kind == FileType::Dir {
                let mut p = fs.dinode(parent)?;
                p.nlink += 1; // ".." in the new directory
                fs.write_dinode(parent, &p)?;
            }
            Ok(inum)
        })
    }

    pub fn mkdir(&mut self, cwd: u32, path: &str) -> Result<u32> {
        self.create(cwd, path, FileType::Dir, 0)
    }

    /// Remove the name `path`. Directories must be empty. The inode is freed
    /// when no names and no in-memory references remain.
    pub fn unlink(&mut self, cwd: u32, path: &str) -> Result<()> {
        self.op(|fs| {
            let (parent, name) = fs.lookup_parent(cwd, path)?;
            if name == "." || name == ".." {
                return Err(Errno::EINVAL);
            }
            let inum = fs.dir_lookup(parent, &name)?.ok_or(Errno::ENOENT)?;
            let mut d = fs.dinode(inum)?;
            if d.is_dir() {
                if !fs.dir_is_empty(inum)? {
                    return Err(Errno::ENOTEMPTY);
                }
                if inum == ROOT_INUM {
                    return Err(Errno::EBUSY);
                }
            }
            fs.dir_remove(parent, &name)?;
            if d.is_dir() {
                let mut p = fs.dinode(parent)?;
                p.nlink = p.nlink.saturating_sub(1); // its ".." is gone
                fs.write_dinode(parent, &p)?;
                d.nlink = d.nlink.saturating_sub(2); // the name and "."
            } else {
                d.nlink = d.nlink.saturating_sub(1);
            }
            fs.write_dinode(inum, &d)?;
            if d.nlink == 0 && fs.refs.get(&inum).copied().unwrap_or(0) == 0 {
                fs.ifree(inum)?;
            }
            Ok(())
        })
    }

    /// Make `new` another name for the file `old` (not for directories).
    pub fn link(&mut self, cwd: u32, old: &str, new: &str) -> Result<()> {
        self.op(|fs| {
            let inum = fs.lookup(cwd, old, false)?;
            let mut d = fs.dinode(inum)?;
            if d.is_dir() {
                return Err(Errno::EPERM);
            }
            let (parent, name) = fs.lookup_parent(cwd, new)?;
            fs.dir_add(parent, &name, inum)?;
            d.nlink += 1;
            fs.write_dinode(inum, &d)
        })
    }

    /// Create a symbolic link at `path` whose content is `target`
    /// (Lab 4, tier 3). The target does not need to exist.
    pub fn symlink(&mut self, cwd: u32, target: &str, path: &str) -> Result<u32> {
        // BEGIN SOLUTION
        if target.is_empty() || target.len() >= abi::limits::MAXPATH {
            return Err(Errno::EINVAL);
        }
        self.op(|fs| {
            let (parent, name) = fs.lookup_parent(cwd, path)?;
            if fs.dir_lookup(parent, &name)?.is_some() {
                return Err(Errno::EEXIST);
            }
            let inum = fs.ialloc(FileType::Symlink)?;
            fs.write_chunk(inum, 0, target.as_bytes())?;
            let mut d = fs.dinode(inum)?;
            d.nlink = 1;
            fs.write_dinode(inum, &d)?;
            if let Err(e) = fs.dir_add(parent, &name, inum) {
                fs.ifree(inum)?;
                return Err(e);
            }
            Ok(inum)
        })
        // END SOLUTION
        // STUDENT: let _ = (cwd, target, path);
        // STUDENT: Err(Errno::ENOSYS) // TODO (tier 3)
    }

    /// The target stored in symlink inode `inum`.
    pub fn read_link_target(&mut self, inum: u32) -> Result<String> {
        let d = self.dinode(inum)?;
        if d.file_type() != FileType::Symlink {
            return Err(Errno::EINVAL);
        }
        let mut buf = alloc::vec![0u8; d.size as usize];
        let n = self.read_at(inum, 0, &mut buf)?;
        buf.truncate(n);
        String::from_utf8(buf).map_err(|_| Errno::EIO)
    }

    /// readlink(path): the target of the symbolic link `path` (tier 3).
    pub fn readlink(&mut self, cwd: u32, path: &str) -> Result<String> {
        // BEGIN SOLUTION
        let inum = self.lookup(cwd, path, false)?;
        self.read_link_target(inum)
        // END SOLUTION
        // STUDENT: let _ = (cwd, path);
        // STUDENT: Err(Errno::ENOSYS) // TODO (tier 3)
    }

    /// The absolute path of directory `dir`.
    pub fn getcwd(&mut self, dir: u32) -> Result<String> {
        let mut parts: Vec<String> = Vec::new();
        let mut cur = dir;
        for _ in 0..64 {
            if cur == ROOT_INUM {
                break;
            }
            let parent = self.dir_lookup(cur, "..")?.ok_or(Errno::ENOENT)?;
            let name = self
                .dir_entries(parent)?
                .into_iter()
                .find(|e| e.inum == cur && !e.name_is(".") && !e.name_is(".."))
                .ok_or(Errno::ENOENT)?;
            parts.push(String::from(name.name_str()));
            cur = parent;
        }
        let mut s = String::new();
        for p in parts.iter().rev() {
            s.push('/');
            s.push_str(p);
        }
        if s.is_empty() {
            s.push('/');
        }
        Ok(s)
    }

    // -----------------------------------------------------------------------
    // In-memory references
    // -----------------------------------------------------------------------

    /// Take a reference to `inum` (an open file or a current directory).
    pub fn iget(&mut self, inum: u32) {
        *self.refs.entry(inum).or_insert(0) += 1;
    }

    /// Drop a reference; frees the inode if it was the last one and the
    /// file has no names left.
    pub fn iput(&mut self, inum: u32) -> Result<()> {
        let n = match self.refs.get_mut(&inum) {
            Some(n) => {
                *n -= 1;
                *n
            }
            None => return Ok(()),
        };
        if n == 0 {
            self.refs.remove(&inum);
            let d = self.dinode(inum)?;
            if d.nlink == 0 && d.kind != FileType::None as u16 {
                return self.op(|fs| fs.ifree(inum));
            }
        }
        Ok(())
    }

    pub fn refcount(&self, inum: u32) -> u32 {
        self.refs.get(&inum).copied().unwrap_or(0)
    }

    // -----------------------------------------------------------------------
    // Statistics
    // -----------------------------------------------------------------------

    /// (free data blocks, free inodes)
    /// (free data blocks, free inodes). Reads the bitmap and the inode
    /// table with `Io::peek`, so that asking (fsstat, df) neither fills the
    /// block cache with metadata nor shows up in the I/O statistics.
    pub fn free_counts(&mut self) -> (u64, u64) {
        let mut b = new_block();
        let mut loaded = u32::MAX;
        let mut free_b = 0;
        for bno in self.sb.datastart..self.sb.size {
            let bb = self.sb.bitmap_block(bno);
            if bb != loaded {
                self.io.peek(bb, &mut b);
                loaded = bb;
            }
            let bit = (bno % BPB) as usize;
            if b[bit / 8] & (1 << (bit % 8)) == 0 {
                free_b += 1;
            }
        }
        let mut free_i = 0;
        loaded = u32::MAX;
        for inum in 1..self.sb.ninodes {
            let ib = self.sb.inode_block(inum);
            if ib != loaded {
                self.io.peek(ib, &mut b);
                loaded = ib;
            }
            let off = (inum % IPB) as usize * INODE_SIZE;
            if Dinode::decode(&b[off..off + INODE_SIZE]).kind == 0 {
                free_i += 1;
            }
        }
        (free_b, free_i)
    }
}

/// Convenience helpers used by mkfs and the tests.
impl<D: BlockDevice> Vsfs<D> {
    /// Create (or truncate) the file at absolute `path` with `data`,
    /// creating missing parent directories.
    pub fn put_file(&mut self, path: &str, data: &[u8]) -> Result<u32> {
        self.mkdir_p(path.rsplit_once('/').map(|(d, _)| d).unwrap_or("/"))?;
        let inum = match self.lookup(ROOT_INUM, path, true) {
            Ok(i) => {
                self.truncate(i)?;
                i
            }
            Err(Errno::ENOENT) => self.create(ROOT_INUM, path, FileType::File, 0)?,
            Err(e) => return Err(e),
        };
        let n = self.write_at(inum, 0, data)?;
        if n != data.len() {
            return Err(Errno::ENOSPC);
        }
        Ok(inum)
    }

    /// Read a whole file at `path`.
    pub fn get_file(&mut self, path: &str) -> Result<Vec<u8>> {
        let inum = self.lookup(ROOT_INUM, path, true)?;
        let size = self.dinode(inum)?.size as usize;
        let mut buf = alloc::vec![0u8; size];
        let n = self.read_at(inum, 0, &mut buf)?;
        buf.truncate(n);
        Ok(buf)
    }

    /// mkdir -p
    pub fn mkdir_p(&mut self, path: &str) -> Result<()> {
        let mut cur = String::new();
        for comp in path.split('/').filter(|c| !c.is_empty()) {
            cur.push('/');
            cur.push_str(comp);
            match self.lookup(ROOT_INUM, &cur, true) {
                Ok(_) => {}
                Err(Errno::ENOENT) => {
                    self.mkdir(ROOT_INUM, &cur)?;
                }
                Err(e) => return Err(e),
            }
        }
        Ok(())
    }
}
