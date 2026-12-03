//! Power off QEMU through the SiFive "test finisher" device. QEMU then exits
//! with status 0 for success, or `code` for failure - which is how the test
//! scripts learn whether a run passed.

const VIRT_TEST: usize = 0x10_0000;

const FINISHER_FAIL: u32 = 0x3333;
const FINISHER_PASS: u32 = 0x5555;

fn write_finisher(status: u32, code: u16) -> ! {
    let val = ((code as u32) << 16) | status;
    unsafe { core::ptr::write_volatile(VIRT_TEST as *mut u32, val) };
    loop {} // the shutdown request isn't instantaneous
}

pub fn exit_success(code: u16) -> ! {
    write_finisher(FINISHER_PASS, code)
}

pub fn exit_failure(code: u16) -> ! {
    write_finisher(FINISHER_FAIL, code)
}

/// Power off: status 0 -> QEMU exits with 0, otherwise QEMU exits with
/// `status` (the low 16 bits). Used by the `shutdown` syscall.
pub fn shutdown(status: i32) -> ! {
    if status == 0 {
        exit_success(0)
    } else {
        // the host only sees 8 bits of exit status; never let a failure
        // collapse to 0 (= success)
        let code = (status as u32 & 0xff) as u16;
        exit_failure(if code == 0 { 1 } else { code })
    }
}
