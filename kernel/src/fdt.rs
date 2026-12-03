//! A minimal flattened-device-tree (DTB) reader.
//!
//! QEMU passes the address of a device tree to `_start` in `a1`. We read just
//! enough of it to learn how much RAM there is, how many harts exist, the
//! timer frequency, and the kernel command line (`-append "..."`).

const FDT_MAGIC: u32 = 0xd00d_feed;
const FDT_BEGIN_NODE: u32 = 1;
const FDT_END_NODE: u32 = 2;
const FDT_PROP: u32 = 3;
const FDT_NOP: u32 = 4;
const FDT_END: u32 = 9;

pub const BOOTARGS_MAX: usize = 512;

/// What we learned from the device tree.
pub struct BootInfo {
    pub mem_base: usize,
    pub mem_size: usize,
    pub ncpus: usize,
    pub timebase_hz: u64,
    pub bootargs: [u8; BOOTARGS_MAX],
    pub bootargs_len: usize,
}

impl BootInfo {
    pub fn bootargs(&self) -> &str {
        core::str::from_utf8(&self.bootargs[..self.bootargs_len]).unwrap_or("")
    }
}

unsafe fn be32(p: usize) -> u32 {
    u32::from_be(core::ptr::read_unaligned(p as *const u32))
}

unsafe fn be64(p: usize) -> u64 {
    ((be32(p) as u64) << 32) | be32(p + 4) as u64
}

unsafe fn cstr_len(p: usize) -> usize {
    let mut n = 0;
    while *((p + n) as *const u8) != 0 {
        n += 1;
    }
    n
}

unsafe fn bytes<'a>(p: usize, len: usize) -> &'a [u8] {
    core::slice::from_raw_parts(p as *const u8, len)
}

const fn align4(x: usize) -> usize {
    (x + 3) & !3
}

/// Parse the device tree at physical address `dtb`. Missing information gets
/// sensible defaults for QEMU's `virt` machine.
pub fn parse(dtb: usize) -> BootInfo {
    let mut info = BootInfo {
        mem_base: 0x8000_0000,
        mem_size: 128 * 1024 * 1024,
        ncpus: 1,
        timebase_hz: 10_000_000,
        bootargs: [0; BOOTARGS_MAX],
        bootargs_len: 0,
    };
    if dtb == 0 || unsafe { be32(dtb) } != FDT_MAGIC {
        return info;
    }
    unsafe {
        let off_struct = be32(dtb + 8) as usize;
        let off_strings = be32(dtb + 12) as usize;
        let mut p = dtb + off_struct;
        let strings = dtb + off_strings;

        // Track the path of the current node (just the first component of
        // interest at each depth).
        let mut depth = 0usize;
        let mut in_memory = false;
        let mut in_chosen = false;
        let mut in_cpus = false;
        let mut cpus = 0usize;

        loop {
            let tok = be32(p);
            p += 4;
            match tok {
                FDT_BEGIN_NODE => {
                    let len = cstr_len(p);
                    let name = bytes(p, len);
                    p = align4(p + len + 1);
                    depth += 1;
                    if depth == 2 {
                        in_memory = name.starts_with(b"memory");
                        in_chosen = name == b"chosen";
                        in_cpus = name == b"cpus";
                    } else if depth == 3 && in_cpus && name.starts_with(b"cpu@") {
                        cpus += 1;
                    }
                }
                FDT_END_NODE => {
                    if depth == 2 {
                        in_memory = false;
                        in_chosen = false;
                        in_cpus = false;
                    }
                    depth -= 1;
                }
                FDT_PROP => {
                    let len = be32(p) as usize;
                    let nameoff = be32(p + 4) as usize;
                    let val = p + 8;
                    p = align4(val + len);
                    let pname = bytes(strings + nameoff, cstr_len(strings + nameoff));
                    if depth == 2 && in_memory && pname == b"reg" && len >= 16 {
                        info.mem_base = be64(val) as usize;
                        info.mem_size = be64(val + 8) as usize;
                    } else if depth == 2 && in_chosen && pname == b"bootargs" {
                        let n = len.saturating_sub(1).min(BOOTARGS_MAX);
                        info.bootargs[..n].copy_from_slice(bytes(val, n));
                        info.bootargs_len = n;
                    } else if depth == 2 && in_cpus && pname == b"timebase-frequency" && len >= 4 {
                        info.timebase_hz = be32(val) as u64;
                    }
                }
                FDT_NOP => {}
                FDT_END => break,
                _ => break, // malformed: stop
            }
        }
        if cpus > 0 {
            info.ncpus = cpus;
        }
    }
    info
}
