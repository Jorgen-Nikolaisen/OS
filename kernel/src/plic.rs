//! The RISC-V Platform-Level Interrupt Controller (PLIC): routes device
//! interrupts (UART, virtio disk) to the harts' supervisor mode.

const PLIC: usize = 0x0c00_0000;
/// virtio slots 0 and 1 (file system disk, swap disk).
pub const VIRTIO0: u32 = 1;
pub const VIRTIO1: u32 = 2;

fn priority(irq: u32) -> *mut u32 {
    (PLIC + irq as usize * 4) as *mut u32
}
/// Interrupt-enable bits for hart `h`'s S-mode context (context 2h+1).
fn senable(h: usize) -> *mut u32 {
    (PLIC + 0x2080 + h * 0x100) as *mut u32
}
fn spriority(h: usize) -> *mut u32 {
    (PLIC + 0x20_1000 + h * 0x2000) as *mut u32
}
fn sclaim(h: usize) -> *mut u32 {
    (PLIC + 0x20_1004 + h * 0x2000) as *mut u32
}

/// Global setup: give our devices a non-zero priority.
pub fn init() {
    unsafe {
        core::ptr::write_volatile(priority(crate::uart::UART0_IRQ), 1);
        core::ptr::write_volatile(priority(VIRTIO0), 1);
        core::ptr::write_volatile(priority(VIRTIO1), 1);
    }
}

/// Per-hart setup: let this hart's S-mode receive our device interrupts.
pub fn init_hart() {
    let h = crate::cpu::cpuid();
    unsafe {
        core::ptr::write_volatile(
            senable(h),
            (1 << crate::uart::UART0_IRQ) | (1 << VIRTIO0) | (1 << VIRTIO1),
        );
        core::ptr::write_volatile(spriority(h), 0);
    }
}

/// Ask the PLIC which interrupt we should serve (0 = none).
pub fn claim() -> u32 {
    unsafe { core::ptr::read_volatile(sclaim(crate::cpu::cpuid())) }
}

/// Tell the PLIC we are done with `irq`.
pub fn complete(irq: u32) {
    unsafe { core::ptr::write_volatile(sclaim(crate::cpu::cpuid()), irq) }
}
