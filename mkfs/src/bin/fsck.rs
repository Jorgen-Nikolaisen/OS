//! fsck: check a VSFS disk image (uses `vsfs::fsck`, Lab 4 tiers 1-2).
//!
//! ```text
//! fsck IMAGE [--journal]
//! ```
//! With `--journal`, a committed transaction left in the log is recovered
//! first (as the kernel does at mount time with `fs.journal`). Exit status:
//! 0 = clean, 1 = problems found, 2 = cannot read the image.

use std::process::exit;
use vsfs::testdisk::MemDisk;
use vsfs::{Options, Vsfs, BSIZE};

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let image = match args.first() {
        Some(i) => i,
        None => {
            eprintln!("usage: fsck IMAGE [--journal]");
            exit(2);
        }
    };
    let journal = args.iter().any(|a| a == "--journal");
    let raw = std::fs::read(image).unwrap_or_else(|e| {
        eprintln!("fsck: {}: {}", image, e);
        exit(2);
    });
    let mut disk = MemDisk::new((raw.len() / BSIZE) as u32);
    for (i, b) in disk.blocks.iter_mut().enumerate() {
        b.copy_from_slice(&raw[i * BSIZE..(i + 1) * BSIZE]);
    }
    let mut fs = Vsfs::mount(disk, Options { cache_blocks: 0, journal }).unwrap_or_else(|e| {
        eprintln!("fsck: {}: not a VSFS image ({})", image, e);
        exit(2);
    });
    let problems = vsfs::fsck::check(&mut fs);
    if problems.is_empty() {
        println!("fsck: {}: clean", image);
        return;
    }
    for p in &problems {
        println!("fsck: {:?}", p);
    }
    println!("fsck: {}: {} problem(s)", image, problems.len());
    exit(1);
}
