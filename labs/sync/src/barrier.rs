//! Tier 3: a barrier.
//!
//! `Barrier::new(n)`: threads calling `wait()` block until `n` of them have
//! arrived; then all `n` continue. Exactly one of them (the last to arrive,
//! say) gets `true` from `wait()` - the "leader", which can do some work
//! for the whole group.
//!
//! A barrier must be **reusable**: the same threads call `wait()` again for
//! the next round. Careful: a fast thread may already arrive for round 2
//! while slow ones are still waking up from round 1. Counting arrivals is
//! not enough; count *rounds* ("generations") too, and let a waiter leave
//! when the generation it arrived in is over.

use crate::{Condvar, Mutex};

struct State {
    /// Threads that arrived in the current generation.
    arrived: usize,
    /// Incremented every time the barrier opens.
    generation: u64,
}

pub struct Barrier {
    n: usize,
    state: Mutex<State>,
    cv: Condvar,
}

impl Barrier {
    pub const fn new(n: usize) -> Barrier {
        Barrier { n, state: Mutex::new(State { arrived: 0, generation: 0 }), cv: Condvar::new() }
    }

    /// Wait for the whole group. Returns true for exactly one thread per
    /// round.
    pub fn wait(&self) -> bool {
        // BEGIN SOLUTION
        let mut g = self.state.lock();
        let generation = g.generation;
        g.arrived += 1;
        if g.arrived >= self.n {
            g.arrived = 0;
            g.generation += 1;
            self.cv.notify_all();
            return true;
        }
        let _g = self.cv.wait_while(g, |s| s.generation == generation);
        false
        // END SOLUTION
        // STUDENT: let _ = (self.n, &self.state, &self.cv);
        // STUDENT: todo!("Lab 3 tier 3: Barrier::wait")
    }
}
