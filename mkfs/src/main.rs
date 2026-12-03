//! mkfs: build a VSFS disk image for Niko OS.
//!
//! ```text
//! mkfs IMAGE [--blocks N] [--inodes N] [SRC:DEST]...
//! ```
//!
//! Creates a fresh file system with `/bin`, `/tmp`, `/dev/console` and
//! `/dev/null`, then copies each host file `SRC` to `DEST` in the image
//! (`DEST` ending in `/` keeps the file's name). ELF executables are
//! stripped to their loadable segments, so debug info stays on the host.

use std::process::exit;
use vsfs::testdisk::MemDisk;
use vsfs::{FileType, Options, Vsfs, BSIZE};

fn usage() -> ! {
    eprintln!("usage: mkfs IMAGE [--blocks N] [--inodes N] [SRC:DEST]...");
    exit(2);
}

/// Keep the ELF header, the program headers and the file ranges of PT_LOAD
/// segments; drop section headers and everything else (debug info).
fn strip_elf(data: &[u8]) -> Vec<u8> {
    let u16_at = |o: usize| u16::from_le_bytes([data[o], data[o + 1]]) as usize;
    let u32_at = |o: usize| u32::from_le_bytes(data[o..o + 4].try_into().unwrap());
    let u64_at = |o: usize| u64::from_le_bytes(data[o..o + 8].try_into().unwrap()) as usize;
    if data.len() < 64 || &data[..4] != b"\x7fELF" || data[4] != 2 {
        return data.to_vec();
    }
    let phoff = u64_at(32);
    let phentsize = u16_at(54);
    let phnum = u16_at(56);
    let mut end = phoff + phentsize * phnum;
    for i in 0..phnum {
        let ph = phoff + i * phentsize;
        if u32_at(ph) == 1 {
            end = end.max(u64_at(ph + 8) + u64_at(ph + 32));
        }
    }
    let mut out = data[..end.min(data.len())].to_vec();
    // no section headers any more
    out[40..48].fill(0); // e_shoff
    out[60..64].fill(0); // e_shnum, e_shstrndx
    out
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.is_empty() {
        usage();
    }
    let image = &args[0];
    let mut blocks: u32 = 16384; // 16 MiB
    let mut inodes: u32 = 512;
    let mut files: Vec<(String, String)> = Vec::new();
    let mut i = 1;
    while i < args.len() {
        match args[i].as_str() {
            "--blocks" => {
                i += 1;
                blocks = args.get(i).and_then(|s| s.parse().ok()).unwrap_or_else(|| usage());
            }
            "--inodes" => {
                i += 1;
                inodes = args.get(i).and_then(|s| s.parse().ok()).unwrap_or_else(|| usage());
            }
            spec => match spec.split_once(':') {
                Some((src, dst)) => files.push((src.to_string(), dst.to_string())),
                None => usage(),
            },
        }
        i += 1;
    }

    let mut fs = Vsfs::format(MemDisk::new(blocks), inodes, Options::default()).unwrap_or_else(|e| {
        eprintln!("mkfs: cannot format: {}", e);
        exit(1);
    });
    let root = vsfs::layout::ROOT_INUM;
    for d in ["/bin", "/tmp", "/dev", "/etc"] {
        fs.mkdir(root, d).unwrap();
    }
    fs.create(root, "/dev/console", FileType::Device, 1).unwrap();
    fs.create(root, "/dev/null", FileType::Device, 2).unwrap();

    let mut total = 0usize;
    for (src, dst) in &files {
        let data = std::fs::read(src).unwrap_or_else(|e| {
            eprintln!("mkfs: {}: {}", src, e);
            exit(1);
        });
        let data = strip_elf(&data);
        let dst = if dst.ends_with('/') {
            format!("{}{}", dst, std::path::Path::new(src).file_name().unwrap().to_string_lossy())
        } else {
            dst.clone()
        };
        if let Err(e) = fs.put_file(&dst, &data) {
            eprintln!("mkfs: cannot add {} ({} bytes): {}", dst, data.len(), e);
            exit(1);
        }
        total += data.len();
    }

    let (free_b, free_i) = fs.free_counts();
    let disk = fs.into_device();
    let mut raw = Vec::with_capacity(blocks as usize * BSIZE);
    for b in &disk.blocks {
        raw.extend_from_slice(b);
    }
    std::fs::write(image, raw).unwrap_or_else(|e| {
        eprintln!("mkfs: {}: {}", image, e);
        exit(1);
    });
    println!(
        "mkfs: {} ({} KiB): {} files, {} KiB of data, {} free blocks, {} free inodes",
        image,
        blocks as usize * BSIZE / 1024,
        files.len(),
        total / 1024,
        free_b,
        free_i
    );
}
