//! init: the first user process (pid 1).
//!
//! * Normally it starts the shell, restarts it if it exits, and reaps
//!   orphaned processes forever.
//! * If the kernel was booted with a command after `--` (e.g.
//!   `make run CMD="usertests pipe"`), init runs that command through the
//!   shell instead and then powers the machine off with its exit status.
//!   This is how every automated test runs: one boot per command.
#![no_std]
#![no_main]

use user_lib::prelude::*;
use user_lib::process::{shutdown, spawn, wait};

fn run_shell() -> usize {
    match spawn("/bin/sh", &["sh"]) {
        Ok(pid) => pid,
        Err(e) => {
            eprintln!("init: cannot start /bin/sh: {}", e);
            shutdown(1);
        }
    }
}

#[no_mangle]
pub fn main(args: &[&str]) -> i32 {
    if args.len() > 1 {
        let cmd = args[1..].join(" ");
        let pid = match spawn("/bin/sh", &["sh", "-c", &cmd]) {
            Ok(p) => p,
            Err(e) => {
                eprintln!("init: cannot start /bin/sh: {}", e);
                shutdown(1);
            }
        };
        loop {
            match wait() {
                Ok((p, status)) if p == pid => {
                    println!("init: '{}' exited with status {}", cmd, status);
                    shutdown(status);
                }
                Ok(_) => {} // an orphan
                Err(_) => shutdown(1),
            }
        }
    }

    println!();
    println!("Welcome to Niko OS. Type 'help' for a list of commands, Ctrl-A X to quit QEMU.");
    loop {
        let pid = run_shell();
        loop {
            match wait() {
                Ok((p, _)) if p == pid => break,
                Ok(_) => {}
                Err(_) => break,
            }
        }
        println!("init: shell exited, restarting");
    }
}
