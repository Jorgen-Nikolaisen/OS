//! Helpers shared by the VSFS tests.
#![allow(dead_code)]

use std::collections::BTreeMap;
use vsfs::layout::*;
use vsfs::testdisk::MemDisk;
use vsfs::{BlockDevice, FileType, Options, Vsfs, BSIZE};

pub const NBLOCKS: u32 = 4096;
pub const NINODES: u32 = 200;

pub fn fresh() -> Vsfs<MemDisk> {
    fresh_with(NBLOCKS, NINODES, Options::default())
}

pub fn fresh_with(nblocks: u32, ninodes: u32, opts: Options) -> Vsfs<MemDisk> {
    Vsfs::format(MemDisk::new(nblocks), ninodes, opts).expect("format")
}

/// Unmount and mount again (like a reboot).
pub fn remount<D: BlockDevice>(fs: Vsfs<D>, opts: Options) -> Vsfs<D> {
    Vsfs::mount(fs.into_device(), opts).expect("mount")
}

pub fn root() -> u32 {
    ROOT_INUM
}

/// Pattern data that is different for every offset and seed.
pub fn pattern(len: usize, seed: u8) -> Vec<u8> {
    (0..len).map(|i| ((i * 31 + seed as usize * 7) % 251) as u8).collect()
}

// ---- raw access for corrupting a file system on purpose ----

pub fn raw_read<D: BlockDevice>(fs: &mut Vsfs<D>, bno: u32) -> [u8; BSIZE] {
    let mut b = [0u8; BSIZE];
    fs.read_block(bno, &mut b);
    b
}

pub fn raw_write<D: BlockDevice>(fs: &mut Vsfs<D>, bno: u32, b: &[u8; BSIZE]) {
    fs.write_block_raw(bno, b);
}

pub fn set_bitmap<D: BlockDevice>(fs: &mut Vsfs<D>, bno: u32, used: bool) {
    let sb = *fs.superblock();
    let bb = sb.bitmap_block(bno);
    let mut b = raw_read(fs, bb);
    let bit = (bno % BPB) as usize;
    if used {
        b[bit / 8] |= 1 << (bit % 8);
    } else {
        b[bit / 8] &= !(1 << (bit % 8));
    }
    raw_write(fs, bb, &b);
}

pub fn set_dinode<D: BlockDevice>(fs: &mut Vsfs<D>, inum: u32, d: &Dinode) {
    fs.write_dinode(inum, d).unwrap();
}

/// A data block that is free right now.
pub fn free_block<D: BlockDevice>(fs: &mut Vsfs<D>) -> u32 {
    let sb = *fs.superblock();
    (sb.datastart..sb.size).find(|&b| !fs.block_in_use(b)).expect("disk full")
}

// ---- whole-file-system snapshots (for the crash tests) ----

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Snapshot {
    /// path -> (type, link count, contents)
    pub files: BTreeMap<String, (u16, u16, Vec<u8>)>,
    pub free_blocks: u64,
    pub free_inodes: u64,
}

pub fn snapshot<D: BlockDevice>(fs: &mut Vsfs<D>) -> Snapshot {
    let mut files = BTreeMap::new();
    walk(fs, ROOT_INUM, "", &mut files, 0);
    let (free_blocks, free_inodes) = fs.free_counts();
    Snapshot { files, free_blocks, free_inodes }
}

fn walk<D: BlockDevice>(fs: &mut Vsfs<D>, dir: u32, prefix: &str, out: &mut BTreeMap<String, (u16, u16, Vec<u8>)>, depth: usize) {
    if depth > 20 {
        return;
    }
    let entries = match fs.dir_entries(dir) {
        Ok(e) => e,
        Err(_) => return,
    };
    for e in entries {
        if e.name_is(".") || e.name_is("..") {
            continue;
        }
        let path = format!("{}/{}", prefix, e.name_str());
        let d = match fs.dinode(e.inum) {
            Ok(d) => d,
            Err(_) => continue,
        };
        if d.file_type() == FileType::Dir {
            out.insert(path.clone(), (d.kind, d.nlink, Vec::new()));
            walk(fs, e.inum, &path, out, depth + 1);
        } else {
            let mut buf = vec![0u8; d.size as usize];
            let n = fs.read_at(e.inum, 0, &mut buf).unwrap_or(0);
            buf.truncate(n);
            out.insert(path, (d.kind, d.nlink, buf));
        }
    }
}
