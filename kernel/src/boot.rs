//! Machine-mode boot code and the tiny "firmware" that stays resident in M-mode.
//!
//! QEMU starts every hart at `_start` in M-mode with `a0 = hartid` and
//! `a1 = device tree address`. We run without OpenSBI (`-bios none`), so this
//! file plays the role of the firmware:
//!
//! * set up a stack per hart, clear `.bss` (hart 0 only),
//! * delegate traps to S-mode, configure PMP and the counters,
//! * drop into S-mode at `kernel_main` (hart 0) or `ap_main` (other harts).
//!
//! What stays behind in M-mode is `mtrap_vector`, which offers an SBI-like
//! interface to the kernel (`ecall` from S-mode, function number in `a7`):
//!
//! | a7 | function            | effect                                         |
//! |----|---------------------|------------------------------------------------|
//! | 0  | `set_timer(a0)`     | `mtimecmp[hart] = a0`, clear pending S-timer   |
//! | 4  | `send_ipi(a0=mask)` | raise a software interrupt on every hart in mask|
//!
//! and forwards the machine timer / machine software interrupts to S-mode by
//! setting `mip.STIP` / `mip.SSIP`. (Only M-mode may set STIP, which is why the
//! timer has to bounce through here.)

use core::arch::global_asm;

/// Harts beyond this number are parked forever.
pub const MAX_HARTS: usize = 8;
/// Boot stack per hart; the S-mode scheduler loop keeps running on it.
pub const BOOT_STACK_SIZE: usize = 64 * 1024;
const BOOT_STACK_SHIFT: usize = 16;

global_asm!(
    r#"
    .section .text.boot
    .global _start
    .option push
    .option norvc
_start:
    csrr  t0, mhartid
    li    t1, {max_harts}
    bgeu  t0, t1, park

    # per-hart stack: sp = _boot_stack_top - hartid * BOOT_STACK_SIZE
    # (a shift, since module-level asm may not assume the M extension)
    la    sp, _boot_stack_top
    slli  t1, t0, {stack_shift}
    sub   sp, sp, t1

    bnez  t0, wait_bss

    # ---- hart 0: remember the device tree, clear .bss ----
    la    t1, BOOT_DTB
    sd    a1, 0(t1)
    la    t1, _bss_start
    la    t2, _bss_end
1:  bgeu  t1, t2, 2f
    sd    zero, 0(t1)
    addi  t1, t1, 8
    j     1b
2:  fence rw, rw
    la    t1, BSS_READY
    li    t2, 1
    sd    t2, 0(t1)
    j     m_setup

    # ---- other harts: wait until .bss is clean before touching it ----
wait_bss:
    la    t1, BSS_READY
3:  ld    t2, 0(t1)
    beqz  t2, 3b
    fence rw, rw

m_setup:
    # mscratch = &MSCRATCH[hartid], 8 dwords per hart:
    #   [0..32) save area, [32] hartid, [40] &msip[hart], [48] &mtimecmp[hart]
    la    t1, MSCRATCH
    slli  t2, t0, 6
    add   t1, t1, t2
    sd    t0, 32(t1)
    li    t2, 0x02000000            # CLINT msip[hart] = base + 4*hart
    slli  t3, t0, 2
    add   t3, t3, t2
    sd    t3, 40(t1)
    li    t2, 0x02004000            # CLINT mtimecmp[hart] = base + 0x4000 + 8*hart
    slli  t3, t0, 3
    add   t3, t3, t2
    sd    t3, 48(t1)
    li    t2, -1
    sd    t2, 0(t3)                 # disarm the timer before enabling MTIE
    csrw  mscratch, t1

    la    t1, mtrap_vector
    csrw  mtvec, t1

    # PMP: let S and U mode access all physical memory
    li    t1, 0x3fffffffffffff
    csrw  pmpaddr0, t1
    li    t1, 0x0f                  # TOR | R | W | X
    csrw  pmpcfg0, t1

    # delegate all exceptions except ecall-from-S (9) to S-mode
    li    t1, 0xffff
    li    t2, (1 << 9)
    not   t2, t2
    and   t1, t1, t2
    csrw  medeleg, t1

    # delegate the supervisor software / timer / external interrupts
    li    t1, (1 << 1) | (1 << 5) | (1 << 9)
    csrw  mideleg, t1

    # M-mode keeps the machine timer (7) and machine software (3) interrupts
    li    t1, (1 << 7) | (1 << 3)
    csrw  mie, t1

    # S and U mode may read cycle/time/instret
    li    t1, 7
    csrw  mcounteren, t1

    # mstatus: MPP = S, MIE = 0.
    # (M-mode interrupts are always taken while running in S or U mode, so
    # enabling MIE here is unnecessary - and racy: a timer firing before the
    # mret below would overwrite MPP and start the kernel in U-mode.)
    csrr  t1, mstatus
    li    t2, (3 << 11) | (1 << 3)
    not   t2, t2
    and   t1, t1, t2
    li    t2, (1 << 11)
    or    t1, t1, t2
    csrw  mstatus, t1
    csrw  satp, zero

    la    t1, kernel_main
    beqz  t0, 4f
    la    t1, ap_main
4:  csrw  mepc, t1
    mv    a0, t0                    # a0 = hartid
    mv    tp, t0                    # the kernel keeps the hartid in tp
    mret

park:
    wfi
    j     park
    .option pop

    # =================================================================
    # M-mode trap handler ("firmware")
    # =================================================================
    .balign 4
    .global mtrap_vector
mtrap_vector:
    csrrw sp, mscratch, sp          # sp = &MSCRATCH[hart]
    sd    t0, 0(sp)
    sd    t1, 8(sp)
    sd    t2, 16(sp)
    sd    t3, 24(sp)
    csrr  t0, mcause
    bltz  t0, m_interrupt

    li    t1, 9                     # only ecall-from-S is expected here
    bne   t0, t1, m_fatal
    csrr  t0, mepc
    addi  t0, t0, 4
    csrw  mepc, t0
    beqz  a7, sbi_set_timer
    li    t1, 4
    beq   a7, t1, sbi_send_ipi
    li    a0, -1                    # unknown function
    j     m_return

sbi_set_timer:
    ld    t0, 48(sp)
    sd    a0, 0(t0)                 # mtimecmp[hart] = a0
    li    t0, (1 << 5)
    csrc  mip, t0                   # the old tick has been handled
    li    a0, 0
    j     m_return

sbi_send_ipi:
    li    t0, 0x02000000            # &msip[0]
    li    t3, 1
5:  beqz  a0, 6f
    andi  t1, a0, 1
    beqz  t1, 7f
    sw    t3, 0(t0)
7:  srli  a0, a0, 1
    addi  t0, t0, 4
    j     5b
6:  li    a0, 0
    j     m_return

m_interrupt:
    slli  t0, t0, 1                 # strip the interrupt bit
    srli  t0, t0, 1
    li    t1, 7
    beq   t0, t1, m_timer
    li    t1, 3
    beq   t0, t1, m_soft
    j     m_fatal

m_timer:
    ld    t0, 48(sp)
    li    t1, -1
    sd    t1, 0(t0)                 # disarm until the kernel asks again
    li    t0, (1 << 5)
    csrs  mip, t0                   # -> supervisor timer interrupt
    j     m_return

m_soft:
    ld    t0, 40(sp)
    sw    zero, 0(t0)               # acknowledge the IPI
    li    t0, (1 << 1)
    csrs  mip, t0                   # -> supervisor software interrupt
    j     m_return

m_fatal:
    # Unexpected trap in M-mode: power off with exit code 0x4d ('M') so it
    # shows up in logs instead of hanging silently.
    li    t0, 0x100000
    li    t1, (0x4d << 16) | 0x3333
    sw    t1, 0(t0)
8:  j     8b

m_return:
    ld    t0, 0(sp)
    ld    t1, 8(sp)
    ld    t2, 16(sp)
    ld    t3, 24(sp)
    csrrw sp, mscratch, sp
    mret

    .section .data
    .balign 8
    .global BOOT_DTB
BOOT_DTB:  .dword 0
BSS_READY: .dword 0

    .section .bss
    .balign 64
MSCRATCH:  .space 64 * {max_harts}
    "#,
    max_harts = const MAX_HARTS,
    stack_shift = const BOOT_STACK_SHIFT,
);

const _: () = assert!(1 << BOOT_STACK_SHIFT == BOOT_STACK_SIZE);

extern "C" {
    static BOOT_DTB: usize;
}

/// Physical address of the flattened device tree QEMU handed us.
pub fn dtb_addr() -> usize {
    unsafe { core::ptr::read_volatile(core::ptr::addr_of!(BOOT_DTB)) }
}
