//! Tests for the base file system (given code - these must always pass).

mod common;
use common::*;
use vsfs::layout::*;
use vsfs::{Errno, FileType, Options, BSIZE};

#[test]
fn format_creates_root() {
    let mut fs = fresh();
    let d = fs.dinode(root()).unwrap();
    assert_eq!(d.file_type(), FileType::Dir);
    assert_eq!(d.nlink, 2);
    assert_eq!(fs.dir_lookup(root(), ".").unwrap(), Some(root()));
    assert_eq!(fs.dir_lookup(root(), "..").unwrap(), Some(root()));
    let sb = *fs.superblock();
    assert!(sb.is_sane());
    let mut fs = remount(fs, Options::default());
    assert_eq!(fs.dinode(root()).unwrap().file_type(), FileType::Dir);
}

#[test]
fn mount_rejects_garbage() {
    let disk = vsfs::testdisk::MemDisk::new(100);
    assert!(vsfs::Vsfs::mount(disk, Options::default()).is_err());
}

#[test]
fn write_then_read() {
    let mut fs = fresh();
    let data = pattern(5000, 1);
    let f = fs.create(root(), "/hello.txt", FileType::File, 0).unwrap();
    assert_eq!(fs.write_at(f, 0, &data).unwrap(), 5000);
    let mut buf = vec![0u8; 6000];
    assert_eq!(fs.read_at(f, 0, &mut buf).unwrap(), 5000);
    assert_eq!(&buf[..5000], &data[..]);
    assert_eq!(fs.stat(f).unwrap().size, 5000);
    // reads at and past the end
    assert_eq!(fs.read_at(f, 5000, &mut buf).unwrap(), 0);
    assert_eq!(fs.read_at(f, 4990, &mut buf).unwrap(), 10);
}

#[test]
fn overwrite_middle() {
    let mut fs = fresh();
    let f = fs.create(root(), "/f", FileType::File, 0).unwrap();
    fs.write_at(f, 0, &[b'a'; 3000]).unwrap();
    fs.write_at(f, 1000, &[b'b'; 10]).unwrap();
    let mut buf = vec![0u8; 3000];
    fs.read_at(f, 0, &mut buf).unwrap();
    assert!(buf[..1000].iter().all(|&c| c == b'a'));
    assert!(buf[1000..1010].iter().all(|&c| c == b'b'));
    assert!(buf[1010..].iter().all(|&c| c == b'a'));
    assert_eq!(fs.stat(f).unwrap().size, 3000);
}

#[test]
fn data_survives_remount() {
    let mut fs = fresh();
    fs.put_file("/a/b/c.txt", b"deep").unwrap();
    fs.put_file("/top", &pattern(20_000, 3)).unwrap();
    let mut fs = remount(fs, Options::default());
    assert_eq!(fs.get_file("/a/b/c.txt").unwrap(), b"deep");
    assert_eq!(fs.get_file("/top").unwrap(), pattern(20_000, 3));
}

#[test]
fn directories_and_dotdot() {
    let mut fs = fresh();
    let a = fs.mkdir(root(), "/a").unwrap();
    let b = fs.mkdir(root(), "/a/b").unwrap();
    assert_eq!(fs.lookup(root(), "/a/b", true).unwrap(), b);
    assert_eq!(fs.lookup(a, "b", true).unwrap(), b);
    assert_eq!(fs.lookup(b, "..", true).unwrap(), a);
    assert_eq!(fs.lookup(b, "../..", true).unwrap(), root());
    assert_eq!(fs.lookup(b, "/a/./b/../b", true).unwrap(), b);
    // link counts: a has its entry, ".", and b's ".."
    assert_eq!(fs.dinode(a).unwrap().nlink, 3);
    assert_eq!(fs.dinode(b).unwrap().nlink, 2);
    assert_eq!(fs.dinode(root()).unwrap().nlink, 3);
    assert_eq!(fs.getcwd(b).unwrap(), "/a/b");
    assert_eq!(fs.getcwd(root()).unwrap(), "/");
}

#[test]
fn lookup_errors() {
    let mut fs = fresh();
    fs.put_file("/file", b"x").unwrap();
    assert_eq!(fs.lookup(root(), "/nope", true), Err(Errno::ENOENT));
    assert_eq!(fs.lookup(root(), "/file/x", true), Err(Errno::ENOTDIR));
    assert_eq!(fs.lookup(root(), "/aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa", true), Err(Errno::ENAMETOOLONG));
    assert_eq!(fs.create(root(), "/file", FileType::File, 0), Err(Errno::EEXIST));
    assert_eq!(fs.mkdir(root(), "/"), Err(Errno::EINVAL));
}

#[test]
fn unlink_frees_everything() {
    let mut fs = fresh();
    let before = fs.free_counts();
    fs.put_file("/big", &pattern(100_000, 9)).unwrap();
    fs.mkdir(root(), "/d").unwrap();
    fs.put_file("/d/x", b"hi").unwrap();
    assert_ne!(fs.free_counts(), before);
    fs.unlink(root(), "/big").unwrap();
    fs.unlink(root(), "/d/x").unwrap();
    fs.unlink(root(), "/d").unwrap();
    assert_eq!(fs.free_counts(), before, "blocks or inodes leaked");
    assert_eq!(fs.lookup(root(), "/big", true), Err(Errno::ENOENT));
    assert_eq!(fs.dinode(root()).unwrap().nlink, 2);
}

#[test]
fn rmdir_needs_empty_dir() {
    let mut fs = fresh();
    fs.put_file("/d/f", b"1").unwrap();
    assert_eq!(fs.unlink(root(), "/d"), Err(Errno::ENOTEMPTY));
    assert_eq!(fs.unlink(root(), "/d/."), Err(Errno::EINVAL));
    fs.unlink(root(), "/d/f").unwrap();
    fs.unlink(root(), "/d").unwrap();
}

#[test]
fn hard_links() {
    let mut fs = fresh();
    let f = fs.put_file("/one", b"data").unwrap();
    fs.link(root(), "/one", "/two").unwrap();
    assert_eq!(fs.dinode(f).unwrap().nlink, 2);
    assert_eq!(fs.lookup(root(), "/two", true).unwrap(), f);
    fs.unlink(root(), "/one").unwrap();
    assert_eq!(fs.get_file("/two").unwrap(), b"data");
    assert_eq!(fs.dinode(f).unwrap().nlink, 1);
    fs.mkdir(root(), "/dir").unwrap();
    assert_eq!(fs.link(root(), "/dir", "/dir2"), Err(Errno::EPERM));
}

#[test]
fn holes_read_as_zeros() {
    let mut fs = fresh();
    let f = fs.create(root(), "/sparse", FileType::File, 0).unwrap();
    let before = fs.free_counts().0;
    fs.write_at(f, 9 * BSIZE as u64 + 5, b"end").unwrap();
    // only one data block was allocated
    assert_eq!(before - fs.free_counts().0, 1);
    let mut buf = vec![1u8; 9 * BSIZE + 8];
    assert_eq!(fs.read_at(f, 0, &mut buf).unwrap(), 9 * BSIZE + 8);
    assert!(buf[..9 * BSIZE + 5].iter().all(|&b| b == 0));
    assert_eq!(&buf[9 * BSIZE + 5..], b"end");
}

#[test]
fn single_indirect_files() {
    let mut fs = fresh();
    let len = MAXFILE_SINGLE * BSIZE;
    let data = pattern(len, 5);
    fs.put_file("/max", &data).unwrap();
    assert_eq!(fs.get_file("/max").unwrap(), data);
    let inum = fs.lookup(root(), "/max", true).unwrap();
    let d = fs.dinode(inum).unwrap();
    assert_ne!(d.addrs[INDIRECT], 0, "file should use the indirect block");
}

#[test]
fn disk_full_gives_enospc() {
    // 300 blocks leave 261 free data blocks: the disk is full before the
    // file needs the double-indirect block (tier 2), so this is a base test.
    let mut fs = fresh_with(300, 50, Options::default());
    let f = fs.create(root(), "/fill", FileType::File, 0).unwrap();
    let chunk = vec![7u8; 8 * BSIZE];
    let mut off = 0u64;
    loop {
        match fs.write_at(f, off, &chunk) {
            Ok(n) if n == chunk.len() => off += n as u64,
            Ok(n) => {
                off += n as u64;
                break;
            }
            Err(Errno::ENOSPC) => break,
            Err(Errno::EFBIG) => break,
            Err(e) => panic!("unexpected {:?}", e),
        }
    }
    assert!(off > 100 * BSIZE as u64);
    assert_eq!(fs.create(root(), "/more", FileType::File, 0).map(|_| ()).and_then(|_| {
        let g = fs.lookup(root(), "/more", true)?;
        fs.write_at(g, 0, &chunk).map(|_| ())
    }), Err(Errno::ENOSPC));
    fs.unlink(root(), "/fill").unwrap();
    let g = fs.lookup(root(), "/more", true).unwrap();
    assert_eq!(fs.write_at(g, 0, &chunk).unwrap(), chunk.len(), "space should be back after unlink");
}

#[test]
fn many_files_in_one_directory() {
    let mut fs = fresh();
    for i in 0..150 {
        fs.put_file(&format!("/many/file{}", i), format!("{}", i).as_bytes()).unwrap();
    }
    for i in (0..150).step_by(7) {
        assert_eq!(fs.get_file(&format!("/many/file{}", i)).unwrap(), format!("{}", i).as_bytes());
    }
    let dir = fs.lookup(root(), "/many", true).unwrap();
    assert_eq!(fs.dir_entries(dir).unwrap().len(), 152);
    // free slots are reused
    fs.unlink(root(), "/many/file3").unwrap();
    let size_before = fs.dinode(dir).unwrap().size;
    fs.put_file("/many/new", b"n").unwrap();
    assert_eq!(fs.dinode(dir).unwrap().size, size_before);
}

#[test]
fn unlinked_open_file_lives_until_iput() {
    let mut fs = fresh();
    let before = fs.free_counts();
    let f = fs.put_file("/tmpfile", &pattern(3000, 2)).unwrap();
    fs.iget(f);
    fs.unlink(root(), "/tmpfile").unwrap();
    let mut buf = vec![0u8; 3000];
    assert_eq!(fs.read_at(f, 0, &mut buf).unwrap(), 3000, "data must stay readable while referenced");
    assert_eq!(buf, pattern(3000, 2));
    fs.iput(f).unwrap();
    assert_eq!(fs.free_counts(), before);
}

#[test]
fn getdents_walks_the_directory() {
    let mut fs = fresh();
    for n in ["x", "y", "z"] {
        fs.put_file(&format!("/d/{}", n), b"").unwrap();
    }
    let d = fs.lookup(root(), "/d", true).unwrap();
    let mut off = 0;
    let mut names = Vec::new();
    loop {
        let v = fs.getdents(d, &mut off, 2).unwrap();
        if v.is_empty() {
            break;
        }
        assert!(v.len() <= 2);
        names.extend(v.iter().map(|e| e.name().to_string()));
    }
    assert_eq!(names, vec![".", "..", "x", "y", "z"]);
}

#[test]
fn truncate_to_zero() {
    let mut fs = fresh();
    let before = fs.free_counts().0;
    let f = fs.put_file("/t", &pattern(50_000, 4)).unwrap();
    fs.truncate(f).unwrap();
    assert_eq!(fs.stat(f).unwrap().size, 0);
    assert_eq!(fs.free_counts().0, before);
}

#[test]
fn devices() {
    let mut fs = fresh();
    let c = fs.create(root(), "/console", FileType::Device, 1).unwrap();
    let d = fs.dinode(c).unwrap();
    assert_eq!(d.file_type(), FileType::Device);
    assert_eq!(d.major, 1);
}
