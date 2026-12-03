//! Page replacement policies (OSTEP chapter 22).
//!
//! When a process may only keep `N` pages in memory (its *resident set*)
//! and needs another one, a resident page must be evicted - written to the
//! swap disk - to make room. Which one? A [`Replacer`] decides. The kernel
//! (Lab 2, tier 4, `vm.swap`) and the host simulator ([`sim`]) both use
//! this interface:
//!
//! * `insert(page)` - `page` became resident;
//! * `remove(page)` - `page` is no longer resident (evicted, unmapped);
//! * `touch(page)` - `page` was referenced. **Only the simulator calls
//!   this**, for every reference. Real hardware does not tell the kernel
//!   about each memory access;
//! * `victim(referenced)` - choose a resident page to evict (and forget it).
//!   `referenced(page)` reads and *clears* the page's hardware **accessed
//!   bit**: true if the page was used since the bit was last cleared. This is
//!   what the kernel really knows.
//!
//! | policy | file | |
//! |--------|------|---|
//! | FIFO   | `fifo.rs`  | given |
//! | Clock (second chance) | `clock.rs` | tier 4 |
//! | LRU    | `lru.rs`   | tier 4 (simulator: uses `touch`) |
//! | OPT    | [`sim::opt_misses`] | tier 4 (needs the future: simulator only) |

use alloc::boxed::Box;

pub mod clock;
pub mod fifo;
pub mod lru;
#[cfg(feature = "std")]
pub mod sim;

/// A virtual page number (or any page identifier).
pub type Page = u64;

pub trait Replacer: Send {
    fn name(&self) -> &'static str;
    fn insert(&mut self, page: Page);
    fn remove(&mut self, page: Page);
    fn touch(&mut self, _page: Page) {}
    fn victim(&mut self, referenced: &mut dyn FnMut(Page) -> bool) -> Option<Page>;
}

/// Policies the kernel accepts for `vm.policy=`.
pub const POLICIES: &[&str] = &["fifo", "clock", "lru"];

pub fn by_name(name: &str) -> Option<Box<dyn Replacer>> {
    Some(match name {
        "fifo" => Box::new(fifo::Fifo::new()),
        "clock" => Box::new(clock::Clock::new()),
        "lru" => Box::new(lru::Lru::new()),
        _ => return None,
    })
}
