//! Just enough ELF64 to load statically linked RISC-V executables.

use abi::Errno;
use alloc::vec::Vec;

const ELF_MAGIC: [u8; 4] = [0x7f, b'E', b'L', b'F'];
const ELFCLASS64: u8 = 2;
const ELFDATA2LSB: u8 = 1;
const ET_EXEC: u16 = 2;
const EM_RISCV: u16 = 243;
const PT_LOAD: u32 = 1;

pub const PF_X: u32 = 1;
pub const PF_W: u32 = 2;
pub const PF_R: u32 = 4;

/// A loadable segment.
#[derive(Debug, Clone, Copy)]
pub struct Segment {
    pub vaddr: usize,
    pub memsz: usize,
    pub offset: usize,
    pub filesz: usize,
    pub flags: u32,
}

pub struct Elf {
    pub entry: usize,
    pub segments: Vec<Segment>,
}

fn u16_at(b: &[u8], off: usize) -> Result<u16, Errno> {
    b.get(off..off + 2).map(|s| u16::from_le_bytes([s[0], s[1]])).ok_or(Errno::ENOEXEC)
}
fn u32_at(b: &[u8], off: usize) -> Result<u32, Errno> {
    b.get(off..off + 4).map(|s| u32::from_le_bytes(s.try_into().unwrap())).ok_or(Errno::ENOEXEC)
}
fn u64_at(b: &[u8], off: usize) -> Result<u64, Errno> {
    b.get(off..off + 8).map(|s| u64::from_le_bytes(s.try_into().unwrap())).ok_or(Errno::ENOEXEC)
}

/// Parse and sanity-check an ELF image.
pub fn parse(data: &[u8]) -> Result<Elf, Errno> {
    if data.len() < 64 || data[..4] != ELF_MAGIC {
        return Err(Errno::ENOEXEC);
    }
    if data[4] != ELFCLASS64 || data[5] != ELFDATA2LSB {
        return Err(Errno::ENOEXEC);
    }
    if u16_at(data, 16)? != ET_EXEC || u16_at(data, 18)? != EM_RISCV {
        return Err(Errno::ENOEXEC);
    }
    let entry = u64_at(data, 24)? as usize;
    let phoff = u64_at(data, 32)? as usize;
    let phentsize = u16_at(data, 54)? as usize;
    let phnum = u16_at(data, 56)? as usize;
    if phentsize < 56 {
        return Err(Errno::ENOEXEC);
    }
    let mut segments = Vec::new();
    for i in 0..phnum {
        let ph = phoff.checked_add(i * phentsize).ok_or(Errno::ENOEXEC)?;
        if u32_at(data, ph)? != PT_LOAD {
            continue;
        }
        let seg = Segment {
            flags: u32_at(data, ph + 4)?,
            offset: u64_at(data, ph + 8)? as usize,
            vaddr: u64_at(data, ph + 16)? as usize,
            filesz: u64_at(data, ph + 32)? as usize,
            memsz: u64_at(data, ph + 40)? as usize,
        };
        if seg.memsz == 0 {
            continue;
        }
        if seg.filesz > seg.memsz
            || seg.offset.checked_add(seg.filesz).map_or(true, |e| e > data.len())
            || !crate::mm::layout::is_user_range(seg.vaddr, seg.memsz)
        {
            return Err(Errno::ENOEXEC);
        }
        segments.push(seg);
    }
    if segments.is_empty() || !crate::mm::layout::is_user_addr(entry) {
        return Err(Errno::ENOEXEC);
    }
    Ok(Elf { entry, segments })
}
