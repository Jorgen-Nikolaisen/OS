//! Tier 3: a bounded channel - the producer/consumer problem (OSTEP 30.2).
//!
//! `channel(capacity)` returns a `Sender` and a `Receiver` sharing a queue
//! of at most `capacity` items:
//!
//! * `send(v)` waits while the queue is full; `recv()` waits while it is
//!   empty. Items arrive in the order they were sent.
//! * `Sender` can be cloned (many producers). When **all** senders are
//!   gone, `recv()` returns the remaining items and then `None`.
//! * When the `Receiver` is gone, `send(v)` fails with `Err(v)` (also if it
//!   was waiting for space).
//!
//! Use one `Mutex` around the shared state and two condition variables,
//! "not empty" and "not full" (OSTEP figure 30.12). Think about who must be
//! woken when the last sender or the receiver disappears.
//!
//! Given: the types, `Clone`/`Drop` scaffolding and the shared state.

use crate::{Condvar, Mutex};
use alloc::collections::VecDeque;
use alloc::sync::Arc;

struct State<T> {
    queue: VecDeque<T>,
    capacity: usize,
    /// Live `Sender`s.
    senders: usize,
    /// Is the `Receiver` still alive?
    receiver: bool,
}

struct Shared<T> {
    state: Mutex<State<T>>,
    not_empty: Condvar,
    not_full: Condvar,
}

pub struct Sender<T> {
    shared: Arc<Shared<T>>,
}

pub struct Receiver<T> {
    shared: Arc<Shared<T>>,
}

/// A channel holding at most `capacity` (>= 1) items.
pub fn channel<T>(capacity: usize) -> (Sender<T>, Receiver<T>) {
    assert!(capacity >= 1, "channel capacity must be at least 1");
    let shared = Arc::new(Shared {
        state: Mutex::new(State { queue: VecDeque::with_capacity(capacity), capacity, senders: 1, receiver: true }),
        not_empty: Condvar::new(),
        not_full: Condvar::new(),
    });
    (Sender { shared: shared.clone() }, Receiver { shared })
}

impl<T> Sender<T> {
    /// Put `v` into the channel, waiting while it is full. Fails (giving
    /// `v` back) if the receiver is gone.
    pub fn send(&self, v: T) -> Result<(), T> {
        // BEGIN SOLUTION
        let s = &self.shared;
        let g = s.state.lock();
        let mut g = s.not_full.wait_while(g, |st| st.receiver && st.queue.len() >= st.capacity);
        if !g.receiver {
            return Err(v);
        }
        g.queue.push_back(v);
        drop(g);
        s.not_empty.notify_one();
        Ok(())
        // END SOLUTION
        // STUDENT: let _ = (&self.shared, v);
        // STUDENT: todo!("Lab 3 tier 3: Sender::send")
    }
}

impl<T> Receiver<T> {
    /// The next item, waiting while the channel is empty. `None` once the
    /// channel is empty and every sender is gone.
    pub fn recv(&self) -> Option<T> {
        // BEGIN SOLUTION
        let s = &self.shared;
        let g = s.state.lock();
        let mut g = s.not_empty.wait_while(g, |st| st.queue.is_empty() && st.senders > 0);
        let v = g.queue.pop_front();
        drop(g);
        if v.is_some() {
            s.not_full.notify_one();
        }
        v
        // END SOLUTION
        // STUDENT: let _ = &self.shared;
        // STUDENT: todo!("Lab 3 tier 3: Receiver::recv")
    }

    /// The next item if there is one right now.
    pub fn try_recv(&self) -> Option<T> {
        // BEGIN SOLUTION
        let v = self.shared.state.lock().queue.pop_front();
        if v.is_some() {
            self.shared.not_full.notify_one();
        }
        v
        // END SOLUTION
        // STUDENT: todo!("Lab 3 tier 3: Receiver::try_recv")
    }

    /// Items waiting in the channel right now.
    pub fn len(&self) -> usize {
        self.shared.state.lock().queue.len()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

impl<T> Clone for Sender<T> {
    fn clone(&self) -> Sender<T> {
        self.shared.state.lock().senders += 1;
        Sender { shared: self.shared.clone() }
    }
}

impl<T> Drop for Sender<T> {
    fn drop(&mut self) {
        // BEGIN SOLUTION
        let last = {
            let mut g = self.shared.state.lock();
            g.senders -= 1;
            g.senders == 0
        };
        if last {
            // a receiver waiting for items must learn that none will come
            self.shared.not_empty.notify_all();
        }
        // END SOLUTION
        // STUDENT: self.shared.state.lock().senders -= 1; // TODO (tier 3): and then?
    }
}

impl<T> Drop for Receiver<T> {
    fn drop(&mut self) {
        // BEGIN SOLUTION
        self.shared.state.lock().receiver = false;
        // senders waiting for space must give up
        self.shared.not_full.notify_all();
        // END SOLUTION
        // STUDENT: self.shared.state.lock().receiver = false; // TODO (tier 3): and then?
    }
}

/// Iterating a receiver yields items until the channel is closed.
impl<T> Iterator for &Receiver<T> {
    type Item = T;
    fn next(&mut self) -> Option<T> {
        self.recv()
    }
}
