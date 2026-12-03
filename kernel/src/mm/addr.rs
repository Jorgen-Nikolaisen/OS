//! Address helpers and page constants.

pub const PAGE_SIZE: usize = 4096;
pub const PAGE_SHIFT: usize = 12;
pub const PTE_PER_TABLE: usize = 512; // 4 KiB / 8 bytes

pub const fn align_up(addr: usize, align: usize) -> usize {
    (addr + align - 1) & !(align - 1)
}

pub const fn align_down(addr: usize, align: usize) -> usize {
    addr & !(align - 1)
}

pub const fn page_round_up(addr: usize) -> usize {
    align_up(addr, PAGE_SIZE)
}

pub const fn page_round_down(addr: usize) -> usize {
    align_down(addr, PAGE_SIZE)
}

/// The 9-bit page-table index of `va` at `level` (2 = root, 0 = leaf table).
pub const fn vpn(level: usize, va: usize) -> usize {
    (va >> (PAGE_SHIFT + level * 9)) & 0x1FF
}
