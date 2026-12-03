//! The on-disk format: superblock, inodes, directory entries, log header.
//! All integers are little-endian.

use crate::{Block, BSIZE};

pub const MAGIC: u32 = 0x5653_4653; // "VSFS"

/// The root directory's inode number. Inode 0 is never used.
pub const ROOT_INUM: u32 = 1;

/// Block addresses in an inode.
pub const NDIRECT: usize = 11;
/// Index of the single-indirect block address in `Dinode::addrs`.
pub const INDIRECT: usize = 11;
/// Index of the double-indirect block address (Lab 4, tier 2).
pub const DINDIRECT: usize = 12;
pub const NADDRS: usize = 13;
/// Block numbers per indirect block.
pub const NINDIRECT: usize = BSIZE / 4;
/// Largest file without the double-indirect block: 267 KiB.
pub const MAXFILE_SINGLE: usize = NDIRECT + NINDIRECT;
/// Largest file with it: ~64 MiB.
pub const MAXFILE: usize = NDIRECT + NINDIRECT + NINDIRECT * NINDIRECT;

pub const INODE_SIZE: usize = 64;
/// Inodes per block.
pub const IPB: u32 = (BSIZE / INODE_SIZE) as u32;
/// Bitmap bits per block.
pub const BPB: u32 = (BSIZE * 8) as u32;

/// Maximum length of a file name.
pub const DIRSIZ: usize = abi::limits::NAME_MAX;
pub const DIRENT_SIZE: usize = 32;

/// Blocks in the log that can hold data (the header takes one more).
pub const LOG_DATA: usize = 30;

fn get32(b: &[u8], off: usize) -> u32 {
    u32::from_le_bytes([b[off], b[off + 1], b[off + 2], b[off + 3]])
}
fn put32(b: &mut [u8], off: usize, v: u32) {
    b[off..off + 4].copy_from_slice(&v.to_le_bytes());
}
fn get16(b: &[u8], off: usize) -> u16 {
    u16::from_le_bytes([b[off], b[off + 1]])
}
fn put16(b: &mut [u8], off: usize, v: u16) {
    b[off..off + 2].copy_from_slice(&v.to_le_bytes());
}

/// Block 1: where everything is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SuperBlock {
    pub magic: u32,
    /// Total number of blocks.
    pub size: u32,
    /// Number of data blocks.
    pub nblocks: u32,
    pub ninodes: u32,
    /// Number of log blocks (header + data).
    pub nlog: u32,
    pub logstart: u32,
    pub inodestart: u32,
    pub bmapstart: u32,
    pub datastart: u32,
}

impl SuperBlock {
    /// Compute a layout for a disk of `size` blocks with `ninodes` inodes.
    pub fn new(size: u32, ninodes: u32) -> SuperBlock {
        let nlog = LOG_DATA as u32 + 1;
        let ninodeblocks = ninodes.div_ceil(IPB);
        let nbitmap = size.div_ceil(BPB);
        let logstart = 2;
        let inodestart = logstart + nlog;
        let bmapstart = inodestart + ninodeblocks;
        let datastart = bmapstart + nbitmap;
        SuperBlock {
            magic: MAGIC,
            size,
            nblocks: size - datastart,
            ninodes,
            nlog,
            logstart,
            inodestart,
            bmapstart,
            datastart,
        }
    }

    pub fn decode(b: &Block) -> SuperBlock {
        SuperBlock {
            magic: get32(b, 0),
            size: get32(b, 4),
            nblocks: get32(b, 8),
            ninodes: get32(b, 12),
            nlog: get32(b, 16),
            logstart: get32(b, 20),
            inodestart: get32(b, 24),
            bmapstart: get32(b, 28),
            datastart: get32(b, 32),
        }
    }

    pub fn encode(&self, b: &mut Block) {
        b.fill(0);
        put32(b, 0, self.magic);
        put32(b, 4, self.size);
        put32(b, 8, self.nblocks);
        put32(b, 12, self.ninodes);
        put32(b, 16, self.nlog);
        put32(b, 20, self.logstart);
        put32(b, 24, self.inodestart);
        put32(b, 28, self.bmapstart);
        put32(b, 32, self.datastart);
    }

    /// Block holding inode `inum`.
    pub fn inode_block(&self, inum: u32) -> u32 {
        self.inodestart + inum / IPB
    }

    /// Bitmap block holding the bit for block `bno`.
    pub fn bitmap_block(&self, bno: u32) -> u32 {
        self.bmapstart + bno / BPB
    }

    /// Number of bitmap blocks.
    pub fn nbitmap(&self) -> u32 {
        self.datastart - self.bmapstart
    }

    /// Is the layout self-consistent?
    pub fn is_sane(&self) -> bool {
        self.magic == MAGIC
            && self.logstart >= 2
            && self.inodestart == self.logstart + self.nlog
            && self.bmapstart == self.inodestart + self.ninodes.div_ceil(IPB)
            && self.datastart == self.bmapstart + self.size.div_ceil(BPB)
            && self.datastart < self.size
            && self.nblocks == self.size - self.datastart
            && self.nlog as usize == LOG_DATA + 1
    }
}

/// An inode as stored on disk (64 bytes).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub struct Dinode {
    /// `FileType` as u16 (0 = free).
    pub kind: u16,
    /// Device number for device inodes.
    pub major: u16,
    pub minor: u16,
    /// Number of directory entries referring to this inode.
    pub nlink: u16,
    /// File size in bytes.
    pub size: u32,
    pub addrs: [u32; NADDRS],
}

impl Dinode {
    pub fn decode(b: &[u8]) -> Dinode {
        let mut addrs = [0u32; NADDRS];
        for (i, a) in addrs.iter_mut().enumerate() {
            *a = get32(b, 12 + 4 * i);
        }
        Dinode { kind: get16(b, 0), major: get16(b, 2), minor: get16(b, 4), nlink: get16(b, 6), size: get32(b, 8), addrs }
    }

    pub fn encode(&self, b: &mut [u8]) {
        put16(b, 0, self.kind);
        put16(b, 2, self.major);
        put16(b, 4, self.minor);
        put16(b, 6, self.nlink);
        put32(b, 8, self.size);
        for (i, a) in self.addrs.iter().enumerate() {
            put32(b, 12 + 4 * i, *a);
        }
    }

    pub fn file_type(&self) -> abi::FileType {
        abi::FileType::from_u16(self.kind)
    }

    pub fn is_dir(&self) -> bool {
        self.file_type() == abi::FileType::Dir
    }
}

/// A directory entry (32 bytes): inode number (0 = free slot) and name.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Dirent {
    pub inum: u32,
    pub name: [u8; DIRSIZ],
}

impl Dirent {
    pub fn new(inum: u32, name: &str) -> Dirent {
        let mut n = [0u8; DIRSIZ];
        let b = name.as_bytes();
        n[..b.len().min(DIRSIZ)].copy_from_slice(&b[..b.len().min(DIRSIZ)]);
        Dirent { inum, name: n }
    }

    pub fn decode(b: &[u8]) -> Dirent {
        let mut name = [0u8; DIRSIZ];
        name.copy_from_slice(&b[4..4 + DIRSIZ]);
        Dirent { inum: get32(b, 0), name }
    }

    pub fn encode(&self, b: &mut [u8]) {
        put32(b, 0, self.inum);
        b[4..4 + DIRSIZ].copy_from_slice(&self.name);
    }

    pub fn name_len(&self) -> usize {
        self.name.iter().position(|&c| c == 0).unwrap_or(DIRSIZ)
    }

    pub fn name_str(&self) -> &str {
        core::str::from_utf8(&self.name[..self.name_len()]).unwrap_or("?")
    }

    pub fn name_is(&self, s: &str) -> bool {
        &self.name[..self.name_len()] == s.as_bytes()
    }
}

/// The log header (first log block): how many blocks are committed in the
/// log and where each one belongs. `n == 0` means "no committed
/// transaction".
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LogHeader {
    pub n: u32,
    pub blocks: [u32; LOG_DATA],
}

impl LogHeader {
    pub fn empty() -> LogHeader {
        LogHeader { n: 0, blocks: [0; LOG_DATA] }
    }

    pub fn decode(b: &Block) -> LogHeader {
        let mut blocks = [0u32; LOG_DATA];
        for (i, x) in blocks.iter_mut().enumerate() {
            *x = get32(b, 4 + 4 * i);
        }
        LogHeader { n: get32(b, 0), blocks }
    }

    pub fn encode(&self, b: &mut Block) {
        b.fill(0);
        put32(b, 0, self.n);
        for (i, x) in self.blocks.iter().enumerate() {
            put32(b, 4 + 4 * i, *x);
        }
    }
}
