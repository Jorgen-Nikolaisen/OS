//! Driver for the 16550a UART that QEMU's `virt` machine puts at 0x1000_0000.
//! Output is polled (simple and safe to use from anywhere, even a panic);
//! input arrives by interrupt and is handed to the console line discipline.

use core::fmt;

const UART0_BASE: usize = 0x1000_0000;
pub const UART0_IRQ: u32 = 10;

/* register offsets */
const UART_RHR: usize = 0x00; // Receive Holding Register (read)
const UART_THR: usize = 0x00; // Transmit Holding Register (write)
const UART_IER: usize = 0x01; // Interrupt Enable Register
const UART_FCR: usize = 0x02; // FIFO Control Register (write)
const UART_LCR: usize = 0x03; // Line Control Register
const UART_LSR: usize = 0x05; // Line Status Register (read)

const IER_RX_ENABLE: u8 = 0x01;
const FCR_FIFO_ENABLE: u8 = 0x01;
const FCR_FIFO_CLEAR: u8 = 0x06;
const LCR_EIGHT_BITS: u8 = 0x03;
const LCR_BAUD_LATCH: u8 = 0x80;
const UART_LSR_DR: u8 = 0x01; // data ready
const UART_LSR_THRE: u8 = 0x20; // Transmitter holding register empty

pub struct Uart;

#[inline(always)]
fn reg(off: usize) -> *mut u8 {
    (UART0_BASE + off) as *mut u8
}

impl Uart {
    pub const fn new() -> Self {
        Uart
    }

    /// Configure 8N1, enable FIFOs and the receive interrupt.
    pub fn init(&self) {
        unsafe {
            core::ptr::write_volatile(reg(UART_IER), 0x00);
            core::ptr::write_volatile(reg(UART_LCR), LCR_BAUD_LATCH);
            core::ptr::write_volatile(reg(0), 0x03); // 38.4K baud (ignored by QEMU)
            core::ptr::write_volatile(reg(1), 0x00);
            core::ptr::write_volatile(reg(UART_LCR), LCR_EIGHT_BITS);
            core::ptr::write_volatile(reg(UART_FCR), FCR_FIFO_ENABLE | FCR_FIFO_CLEAR);
            core::ptr::write_volatile(reg(UART_IER), IER_RX_ENABLE);
        }
    }

    /// Wait for the TX FIFO to have space, then send one byte.
    pub fn putc(&self, c: u8) {
        unsafe {
            // Spin until the UART is ready to accept a new character.
            while (core::ptr::read_volatile(reg(UART_LSR)) & UART_LSR_THRE) == 0 {}
            core::ptr::write_volatile(reg(UART_THR), c);
        }
    }

    pub fn write_bytes(&self, data: &[u8]) {
        for &b in data {
            self.putc(b);
        }
    }

    /// Read one received byte, if any.
    pub fn getc(&self) -> Option<u8> {
        unsafe {
            if core::ptr::read_volatile(reg(UART_LSR)) & UART_LSR_DR != 0 {
                Some(core::ptr::read_volatile(reg(UART_RHR)))
            } else {
                None
            }
        }
    }
}

impl fmt::Write for Uart {
    fn write_str(&mut self, s: &str) -> fmt::Result {
        self.write_bytes(s.as_bytes());
        Ok(())
    }
}

/// UART interrupt: drain the receive FIFO into the console.
pub fn intr() {
    let u = Uart::new();
    while let Some(c) = u.getc() {
        crate::console::console_intr(c);
    }
}
