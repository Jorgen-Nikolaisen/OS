//! # Lab 3: concurrency
//!
//! Synchronization primitives built from atomic instructions and one
//! operating-system service, the **futex** ("put me to sleep if this word
//! still has this value" / "wake up threads sleeping on this word"). See
//! OSTEP chapters 28-32 and docs/labs/lab3-concurrency.md.
//!
//! The same code runs in two places:
//!
//! * in **Niko OS** user programs (`user_lib::sync`), where [`os`] makes
//!   real `futex` system calls and threads run on several harts;
//! * on **your machine** (`cargo test` in `labs/sync`), where [`os`] uses
//!   std threads and an emulated futex, so you can test and debug quickly.
//!
//! | tier | what | file |
//! |------|------|------|
//! | 1 | spinlock (test-and-set), ticket lock | `spin.rs`, `ticket.rs` |
//! | 2 | sleeping mutex (futex), condition variable | `mutex.rs`, `condvar.rs` |
//! | 3 | semaphore, readers-writer lock, barrier, bounded channel | `semaphore.rs`, `rwlock.rs`, `barrier.rs`, `channel.rs` |
//! | 4 | lock-order checker that finds potential deadlocks | `lockdep.rs` |
//!
//! Tier 3 builds on tier 2 (use your `Mutex` and `Condvar`), tier 4 on
//! tier 1 (it protects its graph with your `SpinLock`).
#![allow(dead_code)] // the stubs of the student version leave helpers unused until they are implemented
#![cfg_attr(not(feature = "std"), no_std)]

extern crate alloc;

pub mod os;

pub mod spin;
pub mod ticket;

pub mod condvar;
pub mod mutex;

pub mod barrier;
pub mod channel;
pub mod rwlock;
pub mod semaphore;

pub mod lockdep;

pub use barrier::Barrier;
pub use channel::{channel, Receiver, Sender};
pub use condvar::Condvar;
pub use mutex::{Mutex, MutexGuard};
pub use rwlock::{ReadGuard, RwLock, WriteGuard};
pub use semaphore::Semaphore;
pub use spin::{SpinGuard, SpinLock};
pub use ticket::{TicketGuard, TicketLock};
