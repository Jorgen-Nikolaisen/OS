//! Lab 4, tier 4: journaling and crash recovery.
//!     cargo test --test journal
//!
//! The main test "pulls the plug" after every possible number of disk
//! writes while a workload runs, reboots (mounts again, which runs
//! recovery), and checks that the file system looks exactly like it did
//! after some prefix of the workload's operations: every operation happened
//! completely or not at all.

mod common;
use common::*;
use std::panic::{catch_unwind, AssertUnwindSafe};
use vsfs::layout::LogHeader;
use vsfs::testdisk::{CrashDisk, MemDisk};
use vsfs::{FileType, Options, Vsfs, BSIZE};

type Op = fn(&mut Vsfs<CrashDisk>) -> vsfs::Result<()>;

fn r() -> u32 {
    root()
}

const WORKLOAD: &[(&str, Op)] = &[
    ("create /a", |fs| fs.create(r(), "/a", FileType::File, 0).map(|_| ())),
    ("write /a", |fs| {
        let a = fs.lookup(r(), "/a", true)?;
        fs.write_at(a, 0, &pattern(3000, 1)).map(|_| ())
    }),
    ("mkdir /d", |fs| fs.mkdir(r(), "/d").map(|_| ())),
    ("create /d/b", |fs| fs.create(r(), "/d/b", FileType::File, 0).map(|_| ())),
    ("write /d/b", |fs| {
        let b = fs.lookup(r(), "/d/b", true)?;
        fs.write_at(b, 0, &pattern(6000, 2)).map(|_| ())
    }),
    ("link /a /d/a2", |fs| fs.link(r(), "/a", "/d/a2")),
    ("unlink /a", |fs| fs.unlink(r(), "/a")),
    ("append /d/a2", |fs| {
        let a = fs.lookup(r(), "/d/a2", true)?;
        fs.write_at(a, 3000, &pattern(2500, 3)).map(|_| ())
    }),
    ("mkdir /d/e", |fs| fs.mkdir(r(), "/d/e").map(|_| ())),
    ("unlink /d/b", |fs| fs.unlink(r(), "/d/b")),
    ("rmdir /d/e", |fs| fs.unlink(r(), "/d/e")),
];

const SMALL: u32 = 600;

fn base_disk() -> MemDisk {
    Vsfs::format(MemDisk::new(SMALL), 64, Options::default()).unwrap().into_device()
}

fn opts(journal: bool) -> Options {
    Options { cache_blocks: 0, journal }
}

/// Run the workload without crashing: the snapshot after every prefix,
/// and the number of disk writes the workload does.
fn reference(journal: bool) -> (Vec<Snapshot>, u64) {
    let mut fs = Vsfs::mount(CrashDisk::new(base_disk(), None), opts(journal)).unwrap();
    let mut snaps = vec![snapshot(&mut fs)];
    let w0 = fs.device().writes;
    for (name, op) in WORKLOAD {
        op(&mut fs).unwrap_or_else(|e| panic!("operation '{}' failed: {:?}", name, e));
        snaps.push(snapshot(&mut fs));
    }
    let w = fs.device().writes - w0;
    (snaps, w)
}

/// Run the workload with a crash after `k` writes. Returns the disk as it
/// was left, and how many operations had returned before the crash.
fn crash_run(journal: bool, k: u64) -> (MemDisk, usize) {
    let fs = Vsfs::mount(CrashDisk::new(base_disk(), Some(k)), opts(journal)).unwrap();
    let mut fs = fs;
    let mut done = 0;
    let _ = catch_unwind(AssertUnwindSafe(|| {
        for (_, op) in WORKLOAD {
            if fs.device().crashed() {
                break;
            }
            let _ = op(&mut fs);
            if fs.device().crashed() {
                break;
            }
            done += 1;
        }
    }));
    (fs.into_device().into_disk(), done)
}

#[test]
fn every_operation_commits_and_empties_the_log() {
    let mut fs = Vsfs::mount(CrashDisk::new(base_disk(), None), opts(true)).unwrap();
    let logstart = fs.superblock().logstart;
    for (name, op) in WORKLOAD {
        let before = fs.journal_commits();
        op(&mut fs).unwrap();
        assert!(fs.journal_commits() > before, "'{}' did not commit a transaction", name);
        let mut b = [0u8; BSIZE];
        fs.read_block(logstart, &mut b);
        assert_eq!(LogHeader::decode(&b).n, 0, "log header not cleared after '{}'", name);
    }
}

/// Counts writes that land in the log area.
struct LogSpy {
    disk: MemDisk,
    log: std::ops::Range<u32>,
    log_writes: u64,
}

impl vsfs::BlockDevice for LogSpy {
    fn read_block(&mut self, bno: u32, buf: &mut vsfs::Block) {
        self.disk.read_block(bno, buf)
    }
    fn write_block(&mut self, bno: u32, buf: &vsfs::Block) {
        if self.log.contains(&bno) {
            self.log_writes += 1;
        }
        self.disk.write_block(bno, buf)
    }
    fn num_blocks(&self) -> u32 {
        self.disk.num_blocks()
    }
}

#[test]
fn journaled_writes_use_the_log() {
    let disk = base_disk();
    let probe = Vsfs::mount(disk.clone(), opts(false)).unwrap();
    let sb = *probe.superblock();
    let spy = LogSpy { disk, log: sb.logstart..sb.logstart + sb.nlog, log_writes: 0 };
    let mut fs = Vsfs::mount(spy, opts(true)).unwrap();
    fs.put_file("/f", &pattern(5000, 9)).unwrap();
    let w = fs.device().log_writes;
    // data blocks into the log + the header written twice per transaction
    assert!(w >= 8, "expected the transaction to go through the log, saw {} log writes", w);
}

#[test]
fn recovery_replays_a_committed_transaction() {
    // Find a crash point right after a commit point: the header says n > 0.
    let (snaps, total) = reference(true);
    let mut found = false;
    for k in 1..=total {
        let (disk, done) = crash_run(true, k);
        let mut raw = disk.clone();
        let sb = {
            let mut b = [0u8; BSIZE];
            vsfs::BlockDevice::read_block(&mut raw, 1, &mut b);
            vsfs::layout::SuperBlock::decode(&b)
        };
        let mut hb = [0u8; BSIZE];
        vsfs::BlockDevice::read_block(&mut raw, sb.logstart, &mut hb);
        if LogHeader::decode(&hb).n > 0 {
            found = true;
            let mut fs = Vsfs::mount(disk, opts(true)).unwrap();
            let s = snapshot(&mut fs);
            assert_eq!(s, snaps[done + 1], "crash after write {}: recovery must finish operation #{}", k, done);
            let mut fs2 = fs;
            let mut b = [0u8; BSIZE];
            fs2.read_block(sb.logstart, &mut b);
            assert_eq!(LogHeader::decode(&b).n, 0, "recovery must clear the log");
        }
    }
    assert!(found, "no crash point left a committed transaction in the log - is commit() writing the log?");
}

#[test]
fn crash_at_every_point_is_atomic() {
    let (snaps, total) = reference(true);
    assert!(total > 20);
    for k in 0..=total {
        let (disk, done) = crash_run(true, k);
        let mut fs = Vsfs::mount(disk, opts(true)).unwrap();
        let s = snapshot(&mut fs);
        let ok = s == snaps[done] || (done + 1 < snaps.len() && s == snaps[done + 1]);
        assert!(
            ok,
            "crash after {} of {} writes ({} operations done, during '{}'): the file system is in a state \
             that no prefix of the workload produces.\n got: {:?}\n expected: {:?}",
            k,
            total,
            done,
            WORKLOAD.get(done).map(|w| w.0).unwrap_or("-"),
            s,
            snaps[done]
        );
    }
}

#[test]
fn journal_with_cache() {
    let mut fs = Vsfs::mount(CrashDisk::new(base_disk(), None), Options { cache_blocks: 32, journal: true }).unwrap();
    for (_, op) in WORKLOAD {
        op(&mut fs).unwrap();
    }
    let s1 = snapshot(&mut fs);
    let disk = fs.into_device().into_disk();
    let mut fs = Vsfs::mount(disk, opts(true)).unwrap();
    assert_eq!(snapshot(&mut fs), s1);
}

/// Not a lab task: shows why tier 4 exists. Without the journal, some crash
/// points leave the disk in a state no prefix of operations explains.
#[test]
fn without_journal_crashes_can_corrupt() {
    let (snaps, total) = reference(false);
    let mut broken = 0;
    for k in 0..=total {
        let (disk, done) = crash_run(false, k);
        let mut fs = Vsfs::mount(disk, opts(false)).unwrap();
        let s = snapshot(&mut fs);
        let ok = s == snaps[done] || (done + 1 < snaps.len() && s == snaps[done + 1]);
        if !ok {
            broken += 1;
        }
    }
    assert!(broken > 0, "expected at least one inconsistent crash point without journaling");
}
