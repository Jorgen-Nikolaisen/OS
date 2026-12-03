//! The console: kernel `print!`/`println!`, and the terminal line discipline
//! behind `/dev/console` (what user programs read and write as fd 0/1/2).
//!
//! Input handling (like a real tty in "cooked" mode):
//! * characters are echoed and collected until Enter,
//! * Backspace erases a character, Ctrl-U erases the line,
//! * Ctrl-D ends input (read returns 0 on an empty line),
//! * Ctrl-P prints the process list (handy when something hangs).

use crate::sync::SpinLock;
use crate::uart::Uart;
use core::fmt::{self, Write};
use core::sync::atomic::{AtomicBool, Ordering};

/// Serialises output so lines from different harts do not interleave.
static OUT_LOCK: SpinLock<()> = SpinLock::new("console-out", ());

/// Set once the kernel panics: from then on, print without locking.
pub static PANICKED: AtomicBool = AtomicBool::new(false);

#[doc(hidden)]
pub fn _print(args: fmt::Arguments) {
    let mut uart = Uart::new();
    if PANICKED.load(Ordering::Relaxed) {
        let _ = uart.write_fmt(args);
        return;
    }
    let _g = OUT_LOCK.lock();
    let _ = uart.write_fmt(args);
}

/// Write raw bytes (used by `write()` to the console).
pub fn write_bytes(data: &[u8]) {
    let uart = Uart::new();
    if PANICKED.load(Ordering::Relaxed) {
        uart.write_bytes(data);
        return;
    }
    let _g = OUT_LOCK.lock();
    uart.write_bytes(data);
}

#[macro_export]
macro_rules! print {
    ($($arg:tt)*) => { $crate::console::_print(format_args!($($arg)*)) };
}

#[macro_export]
macro_rules! println {
    () => { $crate::print!("\n") };
    ($($arg:tt)*) => { $crate::console::_print(format_args!("{}\n", format_args!($($arg)*))) };
}

// ---------------------------------------------------------------------------
// Input
// ---------------------------------------------------------------------------

const INPUT_BUF: usize = 128;

struct Input {
    buf: [u8; INPUT_BUF],
    r: usize, // read index (consumed by read())
    w: usize, // write index (end of committed lines)
    e: usize, // edit index (end of the line being typed)
}

static INPUT: SpinLock<Input> =
    SpinLock::new("console-in", Input { buf: [0; INPUT_BUF], r: 0, w: 0, e: 0 });

const fn ctrl(c: u8) -> u8 {
    c - b'@'
}
const BACKSPACE: u8 = 0x7f;

fn echo(c: u8) {
    let u = Uart::new();
    match c {
        BACKSPACE | 0x08 => {
            u.putc(0x08);
            u.putc(b' ');
            u.putc(0x08);
        }
        _ => u.putc(c),
    }
}

/// Called by the UART interrupt handler for every received byte.
pub fn console_intr(c: u8) {
    let mut inp = INPUT.lock();
    match c {
        x if x == ctrl(b'P') => {
            drop(inp);
            crate::task::procdump();
            return;
        }
        x if x == ctrl(b'U') => {
            while inp.e != inp.w && inp.buf[(inp.e - 1) % INPUT_BUF] != b'\n' {
                inp.e -= 1;
                echo(BACKSPACE);
            }
        }
        BACKSPACE | 0x08 => {
            if inp.e != inp.w {
                inp.e -= 1;
                echo(BACKSPACE);
            }
        }
        _ => {
            if c != 0 && inp.e - inp.r < INPUT_BUF {
                let c = if c == b'\r' { b'\n' } else { c };
                if c != ctrl(b'D') {
                    echo(c);
                }
                let e = inp.e;
                inp.buf[e % INPUT_BUF] = c;
                inp.e += 1;
                if c == b'\n' || c == ctrl(b'D') || inp.e - inp.r == INPUT_BUF {
                    // a whole line (or EOF) is available: wake up readers
                    inp.w = inp.e;
                    crate::task::wakeup(&INPUT as *const _ as usize);
                }
            }
        }
    }
}

/// Read up to one line into `dst`. Blocks until input is available.
/// Returns the number of bytes read (0 = end of file, i.e. Ctrl-D).
pub fn read(dst: &mut [u8]) -> Result<usize, abi::Errno> {
    let mut inp = INPUT.lock();
    let mut n = 0;
    while n < dst.len() {
        while inp.r == inp.w {
            if crate::task::current_killed() {
                return Err(abi::Errno::EINTR);
            }
            inp = crate::task::sleep(&INPUT as *const _ as usize, inp);
        }
        let c = inp.buf[inp.r % INPUT_BUF];
        inp.r += 1;
        if c == ctrl(b'D') {
            if n > 0 {
                // save ^D for next time, so the caller gets a 0-byte read
                inp.r -= 1;
            }
            break;
        }
        dst[n] = c;
        n += 1;
        if c == b'\n' {
            break;
        }
    }
    Ok(n)
}
