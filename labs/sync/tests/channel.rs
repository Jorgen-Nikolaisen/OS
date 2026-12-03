//! Lab 3, tier 3: bounded channels.   cargo test --test channel
mod common;
use common::*;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use sync::channel;

#[test]
fn items_arrive_in_order() {
    with_timeout(30, || {
        let (tx, rx) = channel(4);
        let t = std::thread::spawn(move || {
            for i in 0..5000 {
                tx.send(i).unwrap();
            }
        });
        for i in 0..5000 {
            assert_eq!(rx.recv(), Some(i));
        }
        t.join().unwrap();
        assert_eq!(rx.recv(), None, "all senders are gone: recv must return None");
    });
}

#[test]
fn send_waits_while_full() {
    with_timeout(10, || {
        let (tx, rx) = channel(2);
        tx.send(1).unwrap();
        tx.send(2).unwrap();
        assert_eq!(rx.len(), 2);
        let sent = Arc::new(AtomicBool::new(false));
        let s2 = sent.clone();
        let tx2 = tx.clone();
        let t = std::thread::spawn(move || {
            tx2.send(3).unwrap();
            s2.store(true, Ordering::SeqCst);
        });
        sleep_ms(150);
        assert!(!sent.load(Ordering::SeqCst), "send() did not wait although the channel was full");
        assert_eq!(rx.len(), 2, "more items than the capacity");
        assert_eq!(rx.recv(), Some(1));
        t.join().unwrap();
        assert_eq!(rx.recv(), Some(2));
        assert_eq!(rx.recv(), Some(3));
    });
}

#[test]
fn recv_waits_while_empty() {
    with_timeout(10, || {
        let (tx, rx) = channel::<u32>(3);
        let t = std::thread::spawn(move || {
            sleep_ms(150);
            tx.send(7).unwrap();
            sleep_ms(50);
        });
        assert_eq!(rx.try_recv(), None);
        assert_eq!(rx.recv(), Some(7), "recv() must wait for the item");
        t.join().unwrap();
    });
}

#[test]
fn closes_when_all_senders_are_gone() {
    with_timeout(10, || {
        let (tx, rx) = channel(10);
        let tx2 = tx.clone();
        tx.send(1).unwrap();
        tx2.send(2).unwrap();
        drop(tx);
        tx2.send(3).unwrap();
        let t = std::thread::spawn(move || {
            sleep_ms(100);
            drop(tx2); // a receiver blocked in recv() must wake up and see the end
        });
        let got: Vec<i32> = (&rx).collect();
        assert_eq!(got, vec![1, 2, 3]);
        assert_eq!(rx.recv(), None);
        t.join().unwrap();
    });
}

#[test]
fn many_producers() {
    with_timeout(60, || {
        let (tx, rx) = channel(8);
        let mut ts = Vec::new();
        for p in 0..4u64 {
            let tx = tx.clone();
            ts.push(std::thread::spawn(move || {
                for i in 0..5000u64 {
                    tx.send(p * 1_000_000 + i).unwrap();
                }
            }));
        }
        drop(tx);
        let mut last = [None::<u64>; 4];
        let mut n = 0;
        for v in &rx {
            let p = (v / 1_000_000) as usize;
            if let Some(prev) = last[p] {
                assert!(v > prev, "items of one sender arrived out of order");
            }
            last[p] = Some(v);
            n += 1;
        }
        assert_eq!(n, 20_000);
        for t in ts {
            t.join().unwrap();
        }
    });
}

#[test]
fn send_fails_without_a_receiver() {
    with_timeout(10, || {
        let (tx, rx) = channel(1);
        drop(rx);
        assert_eq!(tx.send(5), Err(5), "send to a channel without receiver must give the value back");
    });
}

#[test]
fn blocked_sender_gives_up_when_the_receiver_goes() {
    with_timeout(10, || {
        let (tx, rx) = channel(1);
        tx.send(1).unwrap();
        let t = std::thread::spawn(move || tx.send(2));
        sleep_ms(100);
        drop(rx);
        assert_eq!(t.join().unwrap(), Err(2), "the waiting sender must fail once the receiver is gone");
    });
}
