//! Niko OS - a small teaching operating system for RISC-V (QEMU `virt`).
//!
//! Boot flow: `boot.rs` (M-mode) -> [`kernel_main`] on hart 0, [`ap_main`]
//! on the others -> every hart ends in `task::scheduler_loop`.
//! See docs/ARCHITECTURE.md for the big picture.
#![no_std]
#![no_main]

extern crate alloc;

mod boot;
mod config;
mod console;
mod cpu;
mod drivers;
mod fdt;
mod fs;
mod log;
mod mm;
mod panic;
mod plic;
mod proc;
mod qemu_exit;
mod riscv;
mod sbi;
mod sync;
mod syscall;
mod task;
mod test;
mod timer;
mod trap;
mod uart;

use core::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use mm::addr::align_up;

extern "C" {
    static _kernel_end: u8;
}

/// Set by hart 0 once the kernel is initialised; the other harts wait for it.
static STARTED: AtomicBool = AtomicBool::new(false);
/// Number of harts that will run the scheduler.
static NCPUS: AtomicUsize = AtomicUsize::new(1);

pub fn ncpus() -> usize {
    NCPUS.load(Ordering::Relaxed)
}

#[no_mangle]
pub extern "C" fn kernel_main(hartid: usize) -> ! {
    trap::init_hart();
    uart::Uart::new().init();

    let info = fdt::parse(boot::dtb_addr());
    timer::init(info.timebase_hz);

    // ---- memory ----
    let kernel_end = unsafe { &_kernel_end as *const u8 as usize };
    let heap_base = align_up(kernel_end, mm::heap::HEAP_SIZE);
    unsafe { mm::heap::init(heap_base) };
    config::init(info.bootargs());
    if let Some(l) = config::get("loglevel").and_then(log::Level::from_str) {
        log::set_max_level(l);
    }
    let mem_end = info.mem_base + info.mem_size;
    mm::pmm::init(
        info.mem_base,
        mem_end,
        &[(info.mem_base, kernel_end), (heap_base, heap_base + mm::heap::HEAP_SIZE)],
    );
    mm::kvm::init();
    mm::kvm::init_hart();
    mm::uvm::FEATURES.set(mm::uvm::VmFeatures {
        lazy: config::flag("vm.lazy"),
        cow: config::flag("vm.cow"),
        swap: config::flag("vm.swap"),
        policy: config::get_or("vm.policy", "fifo"),
    });
    if vm::replace::by_name(mm::uvm::features().policy).is_none() {
        panic!("unknown vm.policy '{}' (use one of: {})", mm::uvm::features().policy, vm::replace::POLICIES.join(" "));
    }

    let ncpus = info
        .ncpus
        .min(config::get_usize("cpus").unwrap_or(cpu::MAX_CPUS))
        .clamp(1, cpu::MAX_CPUS);
    NCPUS.store(ncpus, Ordering::Relaxed);
    let policy = config::get_or("sched", "fifo");
    task::init(policy, ncpus);

    let (free, total) = mm::pmm::stats();
    log_info!("boot", "niko-os starting on hart {} ({} of {} harts used)", hartid, ncpus, info.ncpus);
    log_info!(
        "boot",
        "RAM {:#x}..{:#x} ({} MiB), {} free frames of {}, heap {} MiB at {:#x}",
        info.mem_base,
        mem_end,
        info.mem_size >> 20,
        free,
        total,
        mm::heap::HEAP_SIZE >> 20,
        heap_base
    );
    log_info!("vmm", "MMU enabled (Sv39)");
    log_info!("sched", "scheduling policy: {}", task::policy_name());

    // ---- devices ----
    plic::init();
    plic::init_hart();
    drivers::virtio_blk::init();
    mm::swap::init();

    // ---- first thread ----
    if config::get("ktest").is_some() {
        task::spawn_kernel_thread("ktest", test::ktest_main, 0).expect("cannot start ktest");
    } else {
        proc::spawn_init(proc_init_main);
    }

    STARTED.store(true, Ordering::Release);
    timer::set_next();
    task::scheduler_loop()
}

#[no_mangle]
pub extern "C" fn ap_main(hartid: usize) -> ! {
    while !STARTED.load(Ordering::Acquire) {
        core::hint::spin_loop();
    }
    if hartid >= ncpus() {
        // not used (cpus=N): park with interrupts off and no timer armed
        loop {
            riscv::wfi();
        }
    }
    trap::init_hart();
    mm::kvm::init_hart();
    plic::init_hart();
    timer::set_next();
    log_debug!("boot", "hart {} online", hartid);
    task::scheduler_loop()
}

/// The first process starts here, in the kernel: mount the root file
/// system, set up the console as fds 0/1/2, then exec /init.
fn proc_init_main(_: usize) {
    fs::init();
    let p = task::current_process();
    {
        let console = fs::file::File::new(fs::file::FileKind::Console, true, true);
        let mut files = p.files.lock();
        for _ in 0..3 {
            files.alloc(console.clone()).unwrap();
        }
    }
    // The whole command line after `--` is passed as one argument; init
    // hands it to `sh -c`, which does the parsing (quotes, pipes, ...).
    let mut argv = alloc::vec![alloc::string::String::from("/init")];
    if !config::init_cmd().is_empty() {
        argv.push(alloc::string::String::from(config::init_cmd()));
    }
    match proc::exec::exec("/init", &argv) {
        Ok(argc) => {
            task::current().trapframe().regs[10] = argc;
            trap::user_trap_return();
        }
        Err(e) => panic!("cannot exec /init: {}", e),
    }
}
