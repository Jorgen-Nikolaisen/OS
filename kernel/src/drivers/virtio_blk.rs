//! Driver for virtio block devices (the "virtio-mmio" transport, version 2).
//!
//! QEMU's `virt` machine has eight virtio-mmio slots at 0x1000_1000 +
//! i * 0x1000 (interrupt 1 + i). Device 0 holds the file system; device 1
//! (if present) is the swap disk for Lab 2.
//!
//! The driver talks to the device through a *virtqueue*: a ring of
//! descriptors in memory that both sides can see. A request is a chain of
//! three descriptors - a header (read or write, which sector), the data
//! buffer, and a status byte the device fills in. We put the chain in the
//! "available" ring, poke the device, and sleep; the device later puts it
//! in the "used" ring and raises an interrupt, and `intr` wakes us.
//!
//! See the virtio 1.1 specification, sections 2.6 and 4.2.

use crate::mm::pmm;
use crate::sync::SpinLock;
use crate::task::{sleep, wakeup};
use crate::{log_info, log_warn};
use core::sync::atomic::{fence, Ordering};

const VIRTIO_BASE: usize = 0x1000_1000;
const MAX_DEVICES: usize = 2;
pub const SECTOR_SIZE: usize = 512;

// MMIO register offsets
const MAGIC_VALUE: usize = 0x000;
const VERSION: usize = 0x004;
const DEVICE_ID: usize = 0x008;
const DEVICE_FEATURES: usize = 0x010;
const DRIVER_FEATURES: usize = 0x020;
const QUEUE_SEL: usize = 0x030;
const QUEUE_NUM_MAX: usize = 0x034;
const QUEUE_NUM: usize = 0x038;
const QUEUE_READY: usize = 0x044;
const QUEUE_NOTIFY: usize = 0x050;
const INTERRUPT_STATUS: usize = 0x060;
const INTERRUPT_ACK: usize = 0x064;
const STATUS: usize = 0x070;
const QUEUE_DESC_LOW: usize = 0x080;
const QUEUE_DESC_HIGH: usize = 0x084;
const DRIVER_DESC_LOW: usize = 0x090;
const DRIVER_DESC_HIGH: usize = 0x094;
const DEVICE_DESC_LOW: usize = 0x0a0;
const DEVICE_DESC_HIGH: usize = 0x0a4;
const CONFIG_CAPACITY: usize = 0x100;

// status bits
const STATUS_ACKNOWLEDGE: u32 = 1;
const STATUS_DRIVER: u32 = 2;
const STATUS_DRIVER_OK: u32 = 4;
const STATUS_FEATURES_OK: u32 = 8;

// features we do not want
const VIRTIO_BLK_F_RO: u32 = 5;
const VIRTIO_BLK_F_SCSI: u32 = 7;
const VIRTIO_BLK_F_CONFIG_WCE: u32 = 11;
const VIRTIO_BLK_F_MQ: u32 = 12;
const VIRTIO_F_ANY_LAYOUT: u32 = 27;
const VIRTIO_RING_F_INDIRECT_DESC: u32 = 28;
const VIRTIO_RING_F_EVENT_IDX: u32 = 29;

/// Descriptors per queue (each request uses 3).
const NUM: usize = 8;

const VRING_DESC_F_NEXT: u16 = 1;
const VRING_DESC_F_WRITE: u16 = 2; // device writes (vs. reads) the buffer

const VIRTIO_BLK_T_IN: u32 = 0; // read the disk
const VIRTIO_BLK_T_OUT: u32 = 1; // write the disk

#[repr(C)]
#[derive(Clone, Copy)]
struct Desc {
    addr: u64,
    len: u32,
    flags: u16,
    next: u16,
}

#[repr(C)]
struct Avail {
    flags: u16,
    idx: u16,
    ring: [u16; NUM],
    unused: u16,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct UsedElem {
    id: u32,
    len: u32,
}

#[repr(C)]
struct Used {
    flags: u16,
    idx: u16,
    ring: [UsedElem; NUM],
}

#[repr(C)]
#[derive(Clone, Copy)]
struct BlkReq {
    kind: u32,
    reserved: u32,
    sector: u64,
}

#[derive(Clone, Copy)]
struct Info {
    /// Set by the interrupt handler when the request finished.
    done: bool,
    /// Written by the device: 0 = success.
    status: u8,
}

struct Device {
    base: usize,
    capacity: u64, // in sectors
    desc: *mut Desc,
    avail: *mut Avail,
    used: *mut Used,
    free: [bool; NUM],
    used_idx: u16,
    info: [Info; NUM],
    ops: [BlkReq; NUM],
    reads: u64,
    writes: u64,
}

unsafe impl Send for Device {}

static DEVICES: [SpinLock<Option<Device>>; MAX_DEVICES] =
    [const { SpinLock::new("virtio-blk", None) }; MAX_DEVICES];

fn reg(base: usize, off: usize) -> *mut u32 {
    (base + off) as *mut u32
}
fn rd(base: usize, off: usize) -> u32 {
    unsafe { core::ptr::read_volatile(reg(base, off)) }
}
fn wr(base: usize, off: usize, v: u32) {
    unsafe { core::ptr::write_volatile(reg(base, off), v) }
}

/// Set up device `n` if a block device sits in virtio slot `slot`.
fn probe(slot: usize) -> Option<Device> {
    let base = VIRTIO_BASE + slot * 0x1000;
    if rd(base, MAGIC_VALUE) != 0x7472_6976 || rd(base, DEVICE_ID) != 2 {
        return None;
    }
    if rd(base, VERSION) != 2 {
        log_warn!("virtio", "slot {}: legacy virtio device; run QEMU with -global virtio-mmio.force-legacy=false", slot);
        return None;
    }
    let mut status = 0;
    wr(base, STATUS, status); // reset
    status |= STATUS_ACKNOWLEDGE;
    wr(base, STATUS, status);
    status |= STATUS_DRIVER;
    wr(base, STATUS, status);

    let mut features = rd(base, DEVICE_FEATURES);
    for f in [
        VIRTIO_BLK_F_RO,
        VIRTIO_BLK_F_SCSI,
        VIRTIO_BLK_F_CONFIG_WCE,
        VIRTIO_BLK_F_MQ,
        VIRTIO_F_ANY_LAYOUT,
        VIRTIO_RING_F_EVENT_IDX,
        VIRTIO_RING_F_INDIRECT_DESC,
    ] {
        features &= !(1 << f);
    }
    wr(base, DRIVER_FEATURES, features);
    status |= STATUS_FEATURES_OK;
    wr(base, STATUS, status);
    if rd(base, STATUS) & STATUS_FEATURES_OK == 0 {
        log_warn!("virtio", "slot {}: FEATURES_OK not accepted", slot);
        return None;
    }

    wr(base, QUEUE_SEL, 0);
    if rd(base, QUEUE_READY) != 0 {
        return None;
    }
    let max = rd(base, QUEUE_NUM_MAX) as usize;
    if max < NUM {
        log_warn!("virtio", "slot {}: queue too short ({})", slot, max);
        return None;
    }
    let desc = pmm::alloc_zeroed()?;
    let avail = pmm::alloc_zeroed()?;
    let used = pmm::alloc_zeroed()?;
    wr(base, QUEUE_NUM, NUM as u32);
    wr(base, QUEUE_DESC_LOW, desc as u32);
    wr(base, QUEUE_DESC_HIGH, (desc >> 32) as u32);
    wr(base, DRIVER_DESC_LOW, avail as u32);
    wr(base, DRIVER_DESC_HIGH, (avail >> 32) as u32);
    wr(base, DEVICE_DESC_LOW, used as u32);
    wr(base, DEVICE_DESC_HIGH, (used >> 32) as u32);
    wr(base, QUEUE_READY, 1);

    status |= STATUS_DRIVER_OK;
    wr(base, STATUS, status);

    let capacity = (rd(base, CONFIG_CAPACITY) as u64) | ((rd(base, CONFIG_CAPACITY + 4) as u64) << 32);
    Some(Device {
        base,
        capacity,
        desc: desc as *mut Desc,
        avail: avail as *mut Avail,
        used: used as *mut Used,
        free: [true; NUM],
        used_idx: 0,
        info: [Info { done: false, status: 0 }; NUM],
        ops: [BlkReq { kind: 0, reserved: 0, sector: 0 }; NUM],
        reads: 0,
        writes: 0,
    })
}

/// Find the block devices (called once at boot).
pub fn init() {
    let mut n = 0;
    for slot in 0..8 {
        if n == MAX_DEVICES {
            break;
        }
        if let Some(d) = probe(slot) {
            log_info!("virtio", "disk {}: {} KiB (virtio slot {}, irq {})", n, d.capacity / 2, slot, 1 + slot);
            if slot != n {
                log_warn!("virtio", "disk {} is in slot {} (expected {}); interrupts may not arrive", n, slot, n);
            }
            *DEVICES[n].lock() = Some(d);
            n += 1;
        }
    }
    if n == 0 {
        log_warn!("virtio", "no disk found (is fs.img attached?)");
    }
}

/// Is disk `dev` present?
pub fn present(dev: usize) -> bool {
    dev < MAX_DEVICES && DEVICES[dev].lock().is_some()
}

/// Size of disk `dev` in bytes.
pub fn capacity_bytes(dev: usize) -> u64 {
    DEVICES[dev].lock().as_ref().map(|d| d.capacity * SECTOR_SIZE as u64).unwrap_or(0)
}

/// (reads, writes) issued to disk `dev`.
#[allow(dead_code)]
pub fn io_counts(dev: usize) -> (u64, u64) {
    DEVICES[dev].lock().as_ref().map(|d| (d.reads, d.writes)).unwrap_or((0, 0))
}

fn alloc_desc(d: &mut Device) -> Option<usize> {
    let i = d.free.iter().position(|&f| f)?;
    d.free[i] = false;
    Some(i)
}

fn alloc3(d: &mut Device) -> Option<[usize; 3]> {
    let mut idx = [0; 3];
    for k in 0..3 {
        match alloc_desc(d) {
            Some(i) => idx[k] = i,
            None => {
                for &j in &idx[..k] {
                    d.free[j] = true;
                }
                return None;
            }
        }
    }
    Some(idx)
}

/// Read or write `buf.len()` bytes (a multiple of 512) at byte offset
/// `sector * 512` of disk `dev`. Sleeps until the device is done.
pub fn rw(dev: usize, sector: u64, buf: &mut [u8], write: bool) {
    // The device reads and writes *physical* memory (DMA). RAM is identity
    // mapped, so for most buffers the virtual address is the physical one -
    // but kernel stacks live in their own region (mm/layout.rs), and a
    // buffer on the stack would be a wrong address for the device. Such
    // buffers go through a "bounce buffer" on the heap.
    let a = buf.as_ptr() as usize;
    let ram = crate::mm::layout::KERNBASE..crate::mm::layout::KERNBASE + (1 << 30);
    if !(ram.contains(&a) && ram.contains(&(a + buf.len() - 1))) {
        let mut bounce = alloc::vec![0u8; buf.len()];
        if write {
            bounce.copy_from_slice(buf);
        }
        rw_dma(dev, sector, &mut bounce, write);
        if !write {
            buf.copy_from_slice(&bounce);
        }
        return;
    }
    rw_dma(dev, sector, buf, write);
}

/// `rw` for a buffer whose virtual address is its physical address.
fn rw_dma(dev: usize, sector: u64, buf: &mut [u8], write: bool) {
    assert!(buf.len() % SECTOR_SIZE == 0 && !buf.is_empty());
    let lock = &DEVICES[dev];
    let free_chan = lock as *const _ as usize;
    let mut g = lock.lock();
    let d = g.as_mut().expect("virtio: no such disk");
    assert!(
        sector + (buf.len() / SECTOR_SIZE) as u64 <= d.capacity,
        "virtio: access beyond the end of disk {} (sector {})",
        dev,
        sector
    );
    let idx = loop {
        let d = g.as_mut().unwrap();
        if let Some(idx) = alloc3(d) {
            break idx;
        }
        g = sleep(free_chan, g);
    };
    let d = g.as_mut().unwrap();
    if write {
        d.writes += 1;
    } else {
        d.reads += 1;
    }
    d.ops[idx[0]] = BlkReq { kind: if write { VIRTIO_BLK_T_OUT } else { VIRTIO_BLK_T_IN }, reserved: 0, sector };
    d.info[idx[0]] = Info { done: false, status: 0xff };
    unsafe {
        let desc = d.desc;
        *desc.add(idx[0]) = Desc {
            addr: &d.ops[idx[0]] as *const BlkReq as u64,
            len: core::mem::size_of::<BlkReq>() as u32,
            flags: VRING_DESC_F_NEXT,
            next: idx[1] as u16,
        };
        *desc.add(idx[1]) = Desc {
            addr: buf.as_mut_ptr() as u64,
            len: buf.len() as u32,
            flags: VRING_DESC_F_NEXT | if write { 0 } else { VRING_DESC_F_WRITE },
            next: idx[2] as u16,
        };
        *desc.add(idx[2]) = Desc {
            addr: &d.info[idx[0]].status as *const u8 as u64,
            len: 1,
            flags: VRING_DESC_F_WRITE,
            next: 0,
        };
        // Publish the chain in the available ring, then tell the device.
        let avail = &mut *d.avail;
        avail.ring[avail.idx as usize % NUM] = idx[0] as u16;
        fence(Ordering::SeqCst);
        avail.idx = avail.idx.wrapping_add(1);
        fence(Ordering::SeqCst);
    }
    wr(d.base, QUEUE_NOTIFY, 0);

    // Wait for intr() to say the request is done.
    let info_chan = &d.info[idx[0]] as *const Info as usize;
    while !g.as_ref().unwrap().info[idx[0]].done {
        g = sleep(info_chan, g);
    }
    let d = g.as_mut().unwrap();
    if d.info[idx[0]].status != 0 {
        panic!("virtio: disk {} I/O error (status {})", dev, d.info[idx[0]].status);
    }
    for i in idx {
        d.free[i] = true;
    }
    drop(g);
    wakeup(free_chan);
}

/// Interrupt handler for all disks.
pub fn intr() {
    for lock in DEVICES.iter() {
        let mut g = lock.lock();
        let d = match g.as_mut() {
            Some(d) => d,
            None => continue,
        };
        // Acknowledge first, so a completion that races with us raises a
        // new interrupt instead of being lost.
        let st = rd(d.base, INTERRUPT_STATUS);
        wr(d.base, INTERRUPT_ACK, st & 0x3);
        fence(Ordering::SeqCst);
        loop {
            let used_idx = unsafe { core::ptr::read_volatile(&(*d.used).idx) };
            if d.used_idx == used_idx {
                break;
            }
            fence(Ordering::SeqCst);
            let id = unsafe { (*d.used).ring[d.used_idx as usize % NUM].id } as usize;
            d.info[id].done = true;
            wakeup(&d.info[id] as *const Info as usize);
            d.used_idx = d.used_idx.wrapping_add(1);
        }
    }
}
