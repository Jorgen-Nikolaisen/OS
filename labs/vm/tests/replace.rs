//! Lab 2, tier 4: page replacement policies.   cargo test --test replace

use vm::replace::clock::Clock;
use vm::replace::fifo::Fifo;
use vm::replace::lru::Lru;
use vm::replace::sim::{opt_misses, simulate};
use vm::replace::{Page, Replacer};

/// OSTEP chapter 22's running example.
const OSTEP: &[Page] = &[0, 1, 2, 0, 1, 3, 0, 3, 1, 2, 1];
/// Belady's anomaly for FIFO.
const BELADY: &[Page] = &[1, 2, 3, 4, 1, 2, 5, 1, 2, 3, 4, 5];

fn looping(pages: u64, rounds: usize) -> Vec<Page> {
    (0..rounds).flat_map(|_| 0..pages).collect()
}

/// Two hot pages used all the time, plus a stream of cold pages:
/// 0 1 100 0 1 101 0 1 102 ...
fn hot_and_cold(n: usize) -> Vec<Page> {
    (0..n as u64).flat_map(|i| [0, 1, 100 + i]).collect()
}

/// OSTEP's "80-20" workload: 80% of the references go to 20 hot pages,
/// the rest to 80 cold ones (pseudo-random, but always the same).
fn eighty_twenty(n: usize) -> Vec<Page> {
    let mut r = 42u64;
    let mut next = move || {
        r ^= r << 13;
        r ^= r >> 7;
        r ^= r << 17;
        r
    };
    (0..n).map(|_| if next() % 100 < 80 { next() % 20 } else { 20 + next() % 80 }).collect()
}

#[test]
fn fifo_matches_the_book() {
    assert_eq!(simulate(&mut Fifo::new(), 3, OSTEP).misses, 7);
}

#[test]
fn fifo_shows_beladys_anomaly() {
    assert_eq!(simulate(&mut Fifo::new(), 3, BELADY).misses, 9);
    assert_eq!(simulate(&mut Fifo::new(), 4, BELADY).misses, 10);
}

#[test]
fn opt_matches_the_book() {
    assert_eq!(opt_misses(3, OSTEP), 5);
    assert_eq!(opt_misses(3, BELADY), 7);
    assert_eq!(opt_misses(4, BELADY), 6);
}

#[test]
fn opt_is_never_beaten() {
    for refs in [OSTEP.to_vec(), BELADY.to_vec(), looping(5, 20), hot_and_cold(200), eighty_twenty(2000)] {
        for frames in 1..6 {
            let opt = opt_misses(frames, &refs);
            for p in [&mut Fifo::new() as &mut dyn Replacer, &mut Lru::new(), &mut Clock::new()] {
                let m = simulate(p, frames, &refs).misses;
                assert!(opt <= m, "OPT ({}) worse than {} ({}) with {} frames", opt, p.name(), m, frames);
            }
        }
    }
}

#[test]
fn lru_matches_the_book() {
    assert_eq!(simulate(&mut Lru::new(), 3, OSTEP).misses, 5);
}

#[test]
fn lru_worst_case_is_a_loop_one_page_too_big() {
    assert_eq!(simulate(&mut Lru::new(), 3, &looping(4, 10)).misses, 40);
    assert_eq!(simulate(&mut Lru::new(), 4, &looping(4, 10)).misses, 4);
}

#[test]
fn lru_keeps_hot_pages() {
    let refs = hot_and_cold(500);
    let m = simulate(&mut Lru::new(), 3, &refs).misses;
    assert_eq!(m, 502, "only compulsory misses for the cold stream + 2 for the hot pages");
}

#[test]
fn clock_gives_a_second_chance() {
    let mut c = Clock::new();
    for p in [1, 2, 3] {
        c.insert(p);
    }
    // 1 is the oldest but was used recently: skip it, evict 2
    let mut bits = std::collections::HashMap::from([(1u64, true), (2, false), (3, false)]);
    let v = c.victim(&mut |p| std::mem::replace(bits.get_mut(&p).unwrap(), false));
    assert_eq!(v, Some(2));
    assert!(!bits[&1], "the accessed bit of the page that got a second chance must be cleared");
    // next: 3 is the oldest unreferenced page... but the hand is past 1 now
    let v = c.victim(&mut |p| std::mem::replace(bits.get_mut(&p).unwrap(), false));
    assert_eq!(v, Some(3));
}

#[test]
fn clock_evicts_under_the_hand_when_all_are_referenced() {
    let mut c = Clock::new();
    for p in [1, 2, 3] {
        c.insert(p);
    }
    let mut calls = 0;
    let v = c.victim(&mut |_| {
        calls += 1;
        calls <= 3 // the first full round sees every bit set
    });
    assert_eq!(v, Some(1), "after a full round the oldest page goes");
}

#[test]
fn clock_on_the_book_example() {
    assert_eq!(simulate(&mut Clock::new(), 3, OSTEP).misses, 7);
}

#[test]
fn clock_approximates_lru() {
    for (refs, frames) in [(hot_and_cold(500), 4), (eighty_twenty(10_000), 50)] {
        let fifo = simulate(&mut Fifo::new(), frames, &refs).misses;
        let clock = simulate(&mut Clock::new(), frames, &refs).misses;
        let lru = simulate(&mut Lru::new(), frames, &refs).misses;
        assert!(clock < fifo, "clock ({}) should beat FIFO ({}) when some pages are hot", clock, fifo);
        assert!(clock <= lru + lru / 10, "clock ({}) should be close to LRU ({})", clock, lru);
    }
}

#[test]
fn removal_keeps_policies_consistent() {
    for p in [&mut Fifo::new() as &mut dyn Replacer, &mut Lru::new(), &mut Clock::new()] {
        for i in 0..10 {
            p.insert(i);
        }
        for i in [3, 0, 9, 5] {
            p.remove(i);
        }
        let mut out = Vec::new();
        while let Some(v) = p.victim(&mut |_| false) {
            out.push(v);
        }
        out.sort();
        assert_eq!(out, vec![1, 2, 4, 6, 7, 8], "{} lost track of its pages", p.name());
    }
}
