//! Tier 4: the clock algorithm (second chance).
//!
//! Resident pages sit on a circle with a "hand" pointing at one of them.
//! To find a victim, look at the page under the hand:
//! * if its accessed bit is set (`referenced(page)` returns true - which also
//!   clears the bit), give it a second chance: move the hand on;
//! * otherwise evict it (remove it from the circle; the hand then points at
//!   the next page).
//!
//! New pages are inserted just *before* the hand (they are the last to be
//! looked at). If every page is referenced, the hand goes all the way round
//! (clearing every bit) and evicts the page it started at.
//!
//! The tests check exact miss counts on reference strings, so follow these
//! rules precisely.

use super::{Page, Replacer};
#[allow(unused_imports)]
use alloc::vec::Vec;

pub struct Clock {
    // BEGIN SOLUTION
    ring: Vec<Page>,
    hand: usize,
    // END SOLUTION
    // STUDENT: // TODO: your fields
}

impl Clock {
    pub fn new() -> Self {
        // BEGIN SOLUTION
        Clock { ring: Vec::new(), hand: 0 }
        // END SOLUTION
        // STUDENT: Clock {}
    }
}

impl Default for Clock {
    fn default() -> Self {
        Self::new()
    }
}

impl Replacer for Clock {
    fn name(&self) -> &'static str {
        "clock"
    }

    fn insert(&mut self, page: Page) {
        // BEGIN SOLUTION
        // just before the hand = at the hand's index; the hand moves on by one
        if self.ring.is_empty() {
            self.ring.push(page);
            self.hand = 0;
        } else {
            self.ring.insert(self.hand, page);
            self.hand += 1;
        }
        // END SOLUTION
        // STUDENT: let _ = page;
        // STUDENT: todo!("clock: insert")
    }

    fn remove(&mut self, page: Page) {
        // BEGIN SOLUTION
        if let Some(i) = self.ring.iter().position(|&p| p == page) {
            self.ring.remove(i);
            if i < self.hand {
                self.hand -= 1;
            }
            if self.hand >= self.ring.len() {
                self.hand = 0;
            }
        }
        // END SOLUTION
        // STUDENT: let _ = page;
        // STUDENT: todo!("clock: remove")
    }

    fn victim(&mut self, referenced: &mut dyn FnMut(Page) -> bool) -> Option<Page> {
        // BEGIN SOLUTION
        if self.ring.is_empty() {
            return None;
        }
        for _ in 0..=self.ring.len() {
            let p = self.ring[self.hand];
            if referenced(p) {
                self.hand = (self.hand + 1) % self.ring.len();
            } else {
                self.ring.remove(self.hand);
                if self.hand >= self.ring.len() {
                    self.hand = 0;
                }
                return Some(p);
            }
        }
        // every page was referenced: all bits are clear now, evict the one
        // under the hand
        let p = self.ring.remove(self.hand);
        if self.hand >= self.ring.len() {
            self.hand = 0;
        }
        Some(p)
        // END SOLUTION
        // STUDENT: let _ = referenced;
        // STUDENT: todo!("clock: victim")
    }
}
