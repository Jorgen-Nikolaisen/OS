//! Tier 4: least recently used.
//!
//! Evict the page whose last reference (`touch`, or `insert`) is the
//! oldest. This needs to know about *every* reference, which only the
//! simulator provides; in the kernel, `touch` is never called, so LRU there
//! degenerates to "least recently inserted" (FIFO). That is exactly why
//! real systems approximate LRU with the accessed bit (clock).

use super::{Page, Replacer};
#[allow(unused_imports)]
use alloc::collections::BTreeMap;

pub struct Lru {
    // BEGIN SOLUTION
    /// page -> time of last use
    last: BTreeMap<Page, u64>,
    /// time of last use -> page
    order: BTreeMap<u64, Page>,
    clock: u64,
    // END SOLUTION
    // STUDENT: // TODO: your fields
}

impl Lru {
    pub fn new() -> Self {
        // BEGIN SOLUTION
        Lru { last: BTreeMap::new(), order: BTreeMap::new(), clock: 0 }
        // END SOLUTION
        // STUDENT: Lru {}
    }

    // BEGIN SOLUTION
    fn use_page(&mut self, page: Page) {
        self.clock += 1;
        if let Some(old) = self.last.insert(page, self.clock) {
            self.order.remove(&old);
        }
        self.order.insert(self.clock, page);
    }
    // END SOLUTION
}

impl Default for Lru {
    fn default() -> Self {
        Self::new()
    }
}

impl Replacer for Lru {
    fn name(&self) -> &'static str {
        "lru"
    }

    fn insert(&mut self, page: Page) {
        // BEGIN SOLUTION
        self.use_page(page);
        // END SOLUTION
        // STUDENT: let _ = page;
        // STUDENT: todo!("lru: insert")
    }

    fn remove(&mut self, page: Page) {
        // BEGIN SOLUTION
        if let Some(t) = self.last.remove(&page) {
            self.order.remove(&t);
        }
        // END SOLUTION
        // STUDENT: let _ = page;
        // STUDENT: todo!("lru: remove")
    }

    fn touch(&mut self, page: Page) {
        // BEGIN SOLUTION
        if self.last.contains_key(&page) {
            self.use_page(page);
        }
        // END SOLUTION
        // STUDENT: let _ = page;
        // STUDENT: todo!("lru: touch")
    }

    fn victim(&mut self, _referenced: &mut dyn FnMut(Page) -> bool) -> Option<Page> {
        // BEGIN SOLUTION
        let (&t, &p) = self.order.iter().next()?;
        self.order.remove(&t);
        self.last.remove(&p);
        Some(p)
        // END SOLUTION
        // STUDENT: todo!("lru: victim")
    }
}
