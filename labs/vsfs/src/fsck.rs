//! Lab 4, tiers 1 and 2: a file system checker (OSTEP ch. 42).
//!
//! `fsck` reads the whole file system and reports every inconsistency it
//! finds. It does not repair anything. The crash tests use it to judge
//! whether the disk survived a power failure; you can also run it on an
//! image with `cargo run -p mkfs --bin fsck -- target/fs.img`.
//!
//! Useful helpers on `Vsfs`: `superblock()`, `dinode(inum)`,
//! `read_block(bno, buf)`, `block_in_use(bno)`, `dir_entries(dir)`.
//! Block numbers inside indirect blocks are little-endian u32s.

#[allow(unused_imports)]
use crate::layout::*;
#[allow(unused_imports)]
use crate::FileType;
use crate::{BlockDevice, Vsfs};
#[allow(unused_imports)]
use alloc::collections::{BTreeMap, BTreeSet, VecDeque};
use alloc::vec::Vec;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Problem {
    // ---- part 1 (tier 1): blocks ----
    /// Inode `inum` refers to block `bno`, which is outside the data area
    /// (`datastart..size`).
    BadBlock { inum: u32, bno: u32 },
    /// Data block `bno` is referred to more than once (by one inode or by
    /// several).
    DuplicateBlock { bno: u32 },
    /// Block `bno` is used by a file but marked free in the bitmap.
    UsedButFree { bno: u32 },
    /// Data block `bno` is marked used in the bitmap, but no file uses it
    /// (it has leaked).
    MarkedButUnused { bno: u32 },

    // ---- part 2 (tier 2): inodes and directories ----
    /// Inode 1 is not a directory.
    RootNotDir,
    /// Directory `dir` has an entry for inode `inum`, which is free.
    EntryToFreeInode { dir: u32, inum: u32 },
    /// Directory `dir` has no "." entry, or "." is not `dir` itself.
    BadDot { dir: u32 },
    /// Directory `dir` has no ".." entry, or ".." is not its parent
    /// (the root's ".." is the root).
    BadDotDot { dir: u32 },
    /// Inode `inum` says it has `stored` links, but `actual` directory
    /// entries (in directories reachable from the root, counting "." and
    /// "..") refer to it.
    WrongLinkCount { inum: u32, stored: u16, actual: u32 },
    /// Inode `inum` is allocated but no reachable directory refers to it.
    Orphan { inum: u32 },
}

/// Run both parts.
pub fn check<D: BlockDevice>(fs: &mut Vsfs<D>) -> Vec<Problem> {
    let mut v = check_blocks(fs);
    v.extend(check_inodes(fs));
    v
}

/// Part 1 (tier 1). For every allocated inode, look at every block it uses
/// - direct blocks, the indirect blocks themselves and the blocks they point
/// to (single- *and* double-indirect) - and report:
///
/// * `BadBlock` for block numbers outside `datastart..size` (do not follow
///   a bad indirect pointer),
/// * `DuplicateBlock` the second (third, ...) time a block is seen,
/// * `UsedButFree` for used blocks whose bitmap bit is 0.
///
/// Then report `MarkedButUnused` for every data block whose bitmap bit is 1
/// but that no inode uses. Report problems in increasing inode / block order.
pub fn check_blocks<D: BlockDevice>(fs: &mut Vsfs<D>) -> Vec<Problem> {
    // BEGIN SOLUTION
    let sb = *fs.superblock();
    let mut problems = Vec::new();
    let mut seen = BTreeSet::new();
    let in_range = |b: u32| b >= sb.datastart && b < sb.size;

    // Record one use of block `bno` by inode `inum`. Returns whether it is
    // safe to follow (for indirect blocks).
    let mut note = |fs: &mut Vsfs<D>, problems: &mut Vec<Problem>, inum: u32, bno: u32| -> bool {
        if !in_range(bno) {
            problems.push(Problem::BadBlock { inum, bno });
            return false;
        }
        if !seen.insert(bno) {
            problems.push(Problem::DuplicateBlock { bno });
        }
        if !fs.block_in_use(bno) {
            problems.push(Problem::UsedButFree { bno });
        }
        true
    };
    let entries = |fs: &mut Vsfs<D>, bno: u32| -> Vec<u32> {
        let mut b = crate::new_block();
        fs.read_block(bno, &mut b);
        (0..NINDIRECT)
            .map(|i| u32::from_le_bytes([b[4 * i], b[4 * i + 1], b[4 * i + 2], b[4 * i + 3]]))
            .filter(|&e| e != 0)
            .collect()
    };

    for inum in 1..sb.ninodes {
        let d = match fs.dinode(inum) {
            Ok(d) if d.kind != FileType::None as u16 => d,
            _ => continue,
        };
        for &a in d.addrs[..NDIRECT].iter().filter(|&&a| a != 0) {
            note(fs, &mut problems, inum, a);
        }
        let ind = d.addrs[INDIRECT];
        if ind != 0 && note(fs, &mut problems, inum, ind) {
            for e in entries(fs, ind) {
                note(fs, &mut problems, inum, e);
            }
        }
        let dind = d.addrs[DINDIRECT];
        if dind != 0 && note(fs, &mut problems, inum, dind) {
            for l1 in entries(fs, dind) {
                if note(fs, &mut problems, inum, l1) {
                    for e in entries(fs, l1) {
                        note(fs, &mut problems, inum, e);
                    }
                }
            }
        }
    }
    for bno in sb.datastart..sb.size {
        if fs.block_in_use(bno) && !seen.contains(&bno) {
            problems.push(Problem::MarkedButUnused { bno });
        }
    }
    problems
    // END SOLUTION
    // STUDENT: let _ = fs;
    // STUDENT: Vec::new() // TODO (tier 1)
}

/// Part 2 (tier 2). Walk the directory tree from the root (breadth-first,
/// visiting each directory once) and report:
///
/// * `RootNotDir` if inode 1 is not a directory (then stop),
/// * `EntryToFreeInode` for entries naming a free inode,
/// * `BadDot` / `BadDotDot` for wrong or missing "." / ".." entries,
///
/// while counting how many entries refer to each inode. Then, for every
/// allocated inode: `Orphan` if no entry refers to it, otherwise
/// `WrongLinkCount` if its `nlink` differs from the count.
pub fn check_inodes<D: BlockDevice>(fs: &mut Vsfs<D>) -> Vec<Problem> {
    // BEGIN SOLUTION
    let sb = *fs.superblock();
    let mut problems = Vec::new();
    match fs.dinode(ROOT_INUM) {
        Ok(d) if d.is_dir() => {}
        _ => {
            problems.push(Problem::RootNotDir);
            return problems;
        }
    }
    let mut count: BTreeMap<u32, u32> = BTreeMap::new();
    let mut visited = BTreeSet::new();
    let mut queue = VecDeque::new();
    queue.push_back((ROOT_INUM, ROOT_INUM));
    visited.insert(ROOT_INUM);
    while let Some((dir, parent)) = queue.pop_front() {
        let entries = fs.dir_entries(dir).unwrap_or_default();
        let mut dot_ok = false;
        let mut dotdot_ok = false;
        for e in entries {
            let target = match fs.dinode(e.inum) {
                Ok(t) if t.kind != FileType::None as u16 => t,
                _ => {
                    problems.push(Problem::EntryToFreeInode { dir, inum: e.inum });
                    continue;
                }
            };
            *count.entry(e.inum).or_insert(0) += 1;
            if e.name_is(".") {
                dot_ok = e.inum == dir;
            } else if e.name_is("..") {
                dotdot_ok = e.inum == parent;
            } else if target.is_dir() && visited.insert(e.inum) {
                queue.push_back((e.inum, dir));
            }
        }
        if !dot_ok {
            problems.push(Problem::BadDot { dir });
        }
        if !dotdot_ok {
            problems.push(Problem::BadDotDot { dir });
        }
    }
    for inum in 1..sb.ninodes {
        let d = match fs.dinode(inum) {
            Ok(d) if d.kind != FileType::None as u16 => d,
            _ => continue,
        };
        match count.get(&inum) {
            None => problems.push(Problem::Orphan { inum }),
            Some(&n) if n != d.nlink as u32 => {
                problems.push(Problem::WrongLinkCount { inum, stored: d.nlink, actual: n })
            }
            _ => {}
        }
    }
    problems
    // END SOLUTION
    // STUDENT: let _ = fs;
    // STUDENT: Vec::new() // TODO (tier 2)
}
