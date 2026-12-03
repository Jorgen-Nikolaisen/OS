//! Time keeping and the periodic timer tick.
//!
//! Every hart gets a timer interrupt every `TICK_US` microseconds. Hart 0
//! also advances the global tick counter used by `sleep`. The tick is what
//! lets the scheduler preempt a running thread (see `task::sched_tick`).

use crate::sync::SpinLock;
use core::sync::atomic::{AtomicU64, Ordering};

/// Timer period. Must match `sched::TICK_US` so the policies and the
/// simulator agree on what one tick is.
pub const TICK_US: u64 = sched::TICK_US;

static TIMEBASE_HZ: AtomicU64 = AtomicU64::new(10_000_000);

/// Global tick counter, protected by a lock so `sleep` can wait on it.
pub static TICKS: SpinLock<u64> = SpinLock::new("ticks", 0);

pub fn init(timebase_hz: u64) {
    TIMEBASE_HZ.store(timebase_hz.max(1), Ordering::Relaxed);
}

/// Raw `mtime` counter value.
#[inline]
pub fn mtime() -> u64 {
    crate::riscv::r_time() as u64
}

/// Microseconds since boot.
pub fn now_us() -> u64 {
    let t = mtime();
    let hz = TIMEBASE_HZ.load(Ordering::Relaxed);
    (t / hz) * 1_000_000 + (t % hz) * 1_000_000 / hz
}

fn us_to_mtime(us: u64) -> u64 {
    us * TIMEBASE_HZ.load(Ordering::Relaxed) / 1_000_000
}

/// Arm this hart's timer for the next tick.
pub fn set_next() {
    crate::sbi::set_timer(mtime() + us_to_mtime(TICK_US));
}

/// Ticks since boot.
#[allow(dead_code)]
pub fn ticks() -> u64 {
    *TICKS.lock()
}

/// Called on hart 0 for every tick.
pub fn global_tick() {
    let mut t = TICKS.lock();
    *t += 1;
    crate::task::wakeup(&TICKS as *const _ as usize);
}

/// Sleep the calling thread for at least `us` microseconds.
/// Returns Err(EINTR) if the thread is killed meanwhile.
pub fn sleep_us(us: u64) -> Result<(), abi::Errno> {
    let deadline = now_us() + us;
    let mut t = TICKS.lock();
    while now_us() < deadline {
        if crate::task::current_killed() {
            return Err(abi::Errno::EINTR);
        }
        t = crate::task::sleep(&TICKS as *const _ as usize, t);
    }
    drop(t);
    Ok(())
}
