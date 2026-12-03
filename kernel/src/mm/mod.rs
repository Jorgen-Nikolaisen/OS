//! Memory management.
//!
//! * [`pmm`]  - physical frames (free list + reference counts)
//! * [`heap`] - the kernel heap (`Box`, `Vec`, ...)
//! * [`pagetable`] - Sv39 page tables
//! * [`kvm`]  - the kernel address space
//! * [`uvm`]  - user address spaces, `copy_in`/`copy_out`, page faults
//! * [`layout`] - the virtual memory map

pub mod addr;
pub mod heap;
pub mod kvm;
pub mod layout;
pub mod pagetable;
pub mod pmm;
pub mod cow;
pub mod lazy;
pub mod swap;
pub mod tlb;
pub mod uvm;
pub mod vmprint;
