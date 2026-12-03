//! A page replacement simulator (OSTEP's `paging-policy.py`, in Rust).

use super::{Page, Replacer};
use std::collections::{BTreeMap, BTreeSet};
use std::vec::Vec;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Stats {
    pub hits: u64,
    pub misses: u64,
    pub evictions: u64,
}

impl Stats {
    pub fn hit_rate(&self) -> f64 {
        let n = self.hits + self.misses;
        if n == 0 {
            0.0
        } else {
            self.hits as f64 / n as f64
        }
    }
}

/// Run the reference string `refs` with `frames` page frames.
/// Each reference sets the page's accessed bit and is reported via `touch`.
pub fn simulate(policy: &mut dyn Replacer, frames: usize, refs: &[Page]) -> Stats {
    assert!(frames > 0);
    let mut st = Stats::default();
    let mut resident: BTreeSet<Page> = BTreeSet::new();
    let mut accessed: BTreeMap<Page, bool> = BTreeMap::new();
    for &p in refs {
        if resident.contains(&p) {
            st.hits += 1;
            accessed.insert(p, true);
            policy.touch(p);
            continue;
        }
        st.misses += 1;
        if resident.len() == frames {
            let mut referenced = |q: Page| -> bool {
                let a = accessed.get(&q).copied().unwrap_or(false);
                accessed.insert(q, false);
                a
            };
            let v = policy.victim(&mut referenced).expect("victim() returned None with a full memory");
            assert!(resident.remove(&v), "victim() returned page {} which is not resident", v);
            accessed.remove(&v);
            st.evictions += 1;
        }
        resident.insert(p);
        accessed.insert(p, true);
        policy.insert(p);
    }
    st
}

/// Misses of the optimal (Belady's MIN) policy: evict the page whose next
/// use is farthest in the future. No real system can do this, but it tells
/// you how good a policy could possibly be.
pub fn opt_misses(frames: usize, refs: &[Page]) -> u64 {
    // BEGIN SOLUTION
    let mut misses = 0;
    let mut resident: Vec<Page> = Vec::new();
    for (i, &p) in refs.iter().enumerate() {
        if resident.contains(&p) {
            continue;
        }
        misses += 1;
        if resident.len() == frames {
            // the resident page used farthest in the future (or never again)
            let (idx, _) = resident
                .iter()
                .enumerate()
                .map(|(k, &q)| (k, refs[i + 1..].iter().position(|&r| r == q).unwrap_or(usize::MAX)))
                .max_by_key(|&(k, next)| (next, core::cmp::Reverse(k)))
                .unwrap();
            resident.remove(idx);
        }
        resident.push(p);
    }
    misses
    // END SOLUTION
    // STUDENT: let _ = (frames, refs, Vec::<Page>::new());
    // STUDENT: todo!("OPT")
}
