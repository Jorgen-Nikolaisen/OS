/* Niko OS kernel linker script. QEMU loads the kernel at the start of RAM. */
OUTPUT_ARCH(riscv)
ENTRY(_start)

BASE_ADDRESS = 0x80000000;
BOOT_STACK_SIZE = 64K;   /* per hart, must match boot.rs */
MAX_HARTS = 8;

SECTIONS
{
	. = BASE_ADDRESS;

	.text : ALIGN(4096) {
		KEEP(*(.text.boot))
		*(.text .text.*)
	}

	.rodata : ALIGN(4096) {
		*(.rodata .rodata.*)
		*(.srodata .srodata.*)
	}

	/* Initialized data */
	.data : ALIGN(4096) {
		*(.data .data.*)
		*(.sdata .sdata.*)
	}

	/* Uninitialized data / zero init (cleared by hart 0 in boot.rs) */
	.bss : ALIGN(4096) {
		_bss_start = .;
		*(.bss .bss.*)
		*(.sbss .sbss.*)
		*(COMMON)
		. = ALIGN(8);
		_bss_end = .;
	}

	/* One boot stack per hart; the S-mode scheduler loop runs on it. */
	.stack (NOLOAD) : ALIGN(4096) {
		_boot_stack_bottom = .;
		. = . + BOOT_STACK_SIZE * MAX_HARTS;
		_boot_stack_top = .;
	}

	. = ALIGN(4096);
	_kernel_end = .;

	/DISCARD/ : {
		*(.eh_frame)
		*(.eh_frame_hdr)
		*(.comment)
	}
}
