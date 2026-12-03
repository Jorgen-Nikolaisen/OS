//! FIFO replacement (given): evict the page that became resident first.
//! Simple, but blind to how pages are used - and it suffers from Belady's
//! anomaly (more memory can mean more misses).

use super::{Page, Replacer};
use alloc::collections::VecDeque;

pub struct Fifo {
    queue: VecDeque<Page>,
}

impl Fifo {
    pub fn new() -> Self {
        Fifo { queue: VecDeque::new() }
    }
}

impl Default for Fifo {
    fn default() -> Self {
        Self::new()
    }
}

impl Replacer for Fifo {
    fn name(&self) -> &'static str {
        "fifo"
    }
    fn insert(&mut self, page: Page) {
        self.queue.push_back(page);
    }
    fn remove(&mut self, page: Page) {
        self.queue.retain(|&p| p != page);
    }
    fn victim(&mut self, _referenced: &mut dyn FnMut(Page) -> bool) -> Option<Page> {
        self.queue.pop_front()
    }
}
