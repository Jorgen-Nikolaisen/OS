//! Tier 4: finding deadlocks before they happen (OSTEP 32.3; Linux's
//! "lockdep").
//!
//! A deadlock needs a cycle: thread 1 holds A and waits for B while thread 2
//! holds B and waits for A. Such bugs hide for months because the bad
//! interleaving is rare. But the *ingredients* are visible in every run:
//! if any thread ever acquires B while holding A, and any thread (maybe
//! much later) acquires A while holding B, the program *can* deadlock.
//!
//! `LockDep` watches lock acquisitions and keeps a **lock-order graph**:
//! an edge `A -> B` means "some thread acquired B while holding A". Locks
//! are grouped into *classes* (all locks of one class are treated alike;
//! each `CheckedMutex` gets its own class unless you share one).
//!
//! * `acquire(c)` is called just *before* the calling thread takes a lock
//!   of class `c`:
//!   - if the thread already holds a lock of class `c`, report
//!     `Report::Recursive` (with non-reentrant locks, that is a deadlock);
//!   - for every class `h` the thread holds, add the edge `h -> c`. When an
//!     edge is **new**, check whether `c` already reaches `h` in the graph;
//!     if so, adding the edge closed a cycle: report `Report::Cycle` with
//!     the classes on it, in order (`[h, c, ..., h's predecessor]`, i.e.
//!     the cycle `h -> c -> ... -> h` without repeating `h`);
//!   - remember that the thread now holds `c`.
//! * `release(c)`: the thread no longer holds (the most recent lock of)
//!   class `c`. Locks may be released in any order.
//!
//! Each problem is reported once (an edge that already exists is not
//! checked again). Threads are told apart by `os::thread_id()`.
//!
//! Given: classes, the `Report` type, `CheckedMutex`, and the graph's
//! storage. You write `acquire`, `release` and `reaches`.

use crate::mutex::{Mutex, MutexGuard};
#[allow(unused_imports)]
use crate::os;
use crate::spin::SpinLock;
use alloc::vec::Vec;
use core::fmt;
use core::ops::{Deref, DerefMut};

pub type Class = usize;

/// A potential deadlock.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Report {
    /// A thread acquired a lock of a class it already held.
    Recursive(&'static str),
    /// The classes on a cycle of the lock-order graph, in order.
    Cycle(Vec<&'static str>),
}

impl fmt::Display for Report {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        match self {
            Report::Recursive(c) => write!(f, "possible deadlock: lock class '{}' acquired twice by one thread", c),
            Report::Cycle(cs) => {
                write!(f, "possible deadlock: lock order cycle ")?;
                for c in cs {
                    write!(f, "{} -> ", c)?;
                }
                write!(f, "{}", cs.first().copied().unwrap_or("?"))
            }
        }
    }
}

struct Graph {
    names: Vec<&'static str>,
    /// `edges[a]` lists the classes `b` with an edge `a -> b`.
    edges: Vec<Vec<Class>>,
    /// The classes each thread holds, in acquisition order.
    held: Vec<(u64, Vec<Class>)>,
    reports: Vec<Report>,
}

pub struct LockDep {
    graph: SpinLock<Graph>,
}

impl LockDep {
    pub const fn new() -> LockDep {
        LockDep { graph: SpinLock::new(Graph { names: Vec::new(), edges: Vec::new(), held: Vec::new(), reports: Vec::new() }) }
    }

    /// A new lock class.
    pub fn register(&self, name: &'static str) -> Class {
        let mut g = self.graph.lock();
        g.names.push(name);
        g.edges.push(Vec::new());
        g.names.len() - 1
    }

    pub fn name(&self, c: Class) -> &'static str {
        self.graph.lock().names[c]
    }

    /// Everything reported so far.
    pub fn reports(&self) -> Vec<Report> {
        self.graph.lock().reports.clone()
    }

    /// The calling thread is about to acquire a lock of class `c`.
    pub fn acquire(&self, c: Class) {
        // BEGIN SOLUTION
        let me = os::thread_id();
        let mut g = self.graph.lock();
        let g = &mut *g;
        let idx = match g.held.iter().position(|(t, _)| *t == me) {
            Some(i) => i,
            None => {
                g.held.push((me, Vec::new()));
                g.held.len() - 1
            }
        };
        let held = g.held[idx].1.clone();
        if held.contains(&c) {
            g.reports.push(Report::Recursive(g.names[c]));
        }
        for &h in held.iter().filter(|&&h| h != c) {
            if g.edges[h].contains(&c) {
                continue;
            }
            // Does c already reach h? Then h -> c closes a cycle.
            let path = reaches(&g.edges, c, h);
            g.edges[h].push(c);
            if let Some(path) = path {
                // path = [c, ..., h]; the cycle is h -> c -> ... -> h
                let mut cycle = Vec::with_capacity(path.len());
                cycle.push(g.names[h]);
                for &p in &path[..path.len() - 1] {
                    cycle.push(g.names[p]);
                }
                g.reports.push(Report::Cycle(cycle));
            }
        }
        g.held[idx].1.push(c);
        // END SOLUTION
        // STUDENT: let _ = (c, &self.graph, reaches as fn(&[Vec<Class>], Class, Class) -> Option<Vec<Class>>);
        // STUDENT: todo!("Lab 3 tier 4: LockDep::acquire")
    }

    /// The calling thread released a lock of class `c`.
    pub fn release(&self, c: Class) {
        // BEGIN SOLUTION
        let me = os::thread_id();
        let mut g = self.graph.lock();
        if let Some(i) = g.held.iter().position(|(t, _)| *t == me) {
            let stack = &mut g.held[i].1;
            if let Some(k) = stack.iter().rposition(|&h| h == c) {
                stack.remove(k);
            }
            if stack.is_empty() {
                g.held.swap_remove(i);
            }
        }
        // END SOLUTION
        // STUDENT: let _ = c;
        // STUDENT: todo!("Lab 3 tier 4: LockDep::release")
    }
}

impl Default for LockDep {
    fn default() -> LockDep {
        LockDep::new()
    }
}

/// A path `from -> ... -> to` in the graph, as the list of classes on it
/// (both ends included), or `None` if `to` cannot be reached from `from`.
pub fn reaches(edges: &[Vec<Class>], from: Class, to: Class) -> Option<Vec<Class>> {
    // BEGIN SOLUTION
    // depth-first search, remembering where we came from
    let mut parent: Vec<Option<Class>> = alloc::vec![None; edges.len()];
    let mut seen = alloc::vec![false; edges.len()];
    let mut stack = alloc::vec![from];
    seen[from] = true;
    while let Some(n) = stack.pop() {
        if n == to {
            let mut path = alloc::vec![to];
            let mut cur = to;
            while let Some(p) = parent[cur] {
                path.push(p);
                cur = p;
            }
            path.reverse();
            return Some(path);
        }
        for &m in &edges[n] {
            if !seen[m] {
                seen[m] = true;
                parent[m] = Some(n);
                stack.push(m);
            }
        }
    }
    None
    // END SOLUTION
    // STUDENT: let _ = (edges, from, to);
    // STUDENT: todo!("Lab 3 tier 4: reaches (graph search)")
}

/// A `Mutex` that reports its lock order to a `LockDep`.
pub struct CheckedMutex<T> {
    dep: &'static LockDep,
    class: Class,
    inner: Mutex<T>,
}

impl<T> CheckedMutex<T> {
    /// A mutex with a new class called `name`.
    pub fn new(dep: &'static LockDep, name: &'static str, value: T) -> CheckedMutex<T> {
        CheckedMutex { dep, class: dep.register(name), inner: Mutex::new(value) }
    }

    /// A mutex in an existing class.
    pub fn with_class(dep: &'static LockDep, class: Class, value: T) -> CheckedMutex<T> {
        CheckedMutex { dep, class, inner: Mutex::new(value) }
    }

    pub fn class(&self) -> Class {
        self.class
    }

    pub fn lock(&self) -> CheckedGuard<'_, T> {
        self.dep.acquire(self.class);
        CheckedGuard { guard: Some(self.inner.lock()), owner: self }
    }
}

pub struct CheckedGuard<'a, T> {
    guard: Option<MutexGuard<'a, T>>,
    owner: &'a CheckedMutex<T>,
}

impl<T> Deref for CheckedGuard<'_, T> {
    type Target = T;
    fn deref(&self) -> &T {
        self.guard.as_ref().unwrap()
    }
}

impl<T> DerefMut for CheckedGuard<'_, T> {
    fn deref_mut(&mut self) -> &mut T {
        self.guard.as_mut().unwrap()
    }
}

impl<T> Drop for CheckedGuard<'_, T> {
    fn drop(&mut self) {
        drop(self.guard.take());
        self.owner.dep.release(self.owner.class);
    }
}
