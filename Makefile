# Niko OS - build, run, test and grade.
#
#   make run                  boot to the shell (Ctrl-A X quits QEMU)
#   make run SCHED=rr CPUS=1  pick the scheduler and number of harts
#   make run CMD="usertests"  run one command instead of the shell, then power off
#   make test                 all tests (host + kernel + user)
#   make grade                points per lab and tier (see tools/grade.py)
#   make help                 everything else

TARGET   := riscv64gc-unknown-none-elf
HOST     := $(shell rustc -vV | sed -n 's/^host: //p')
KERNEL   := target/$(TARGET)/debug/niko-os
USERBIN  := target/$(TARGET)/release
MKFS     := target/$(HOST)/release/mkfs
FSCK     := target/$(HOST)/release/fsck
FSIMG    := target/fs.img
SWAPIMG  := target/swap.img

CPUS     ?= 3
MEM      ?= 128M
SCHED    ?= fifo
# extra kernel options, e.g. KARGS="vm.lazy fs.journal loglevel=debug"
KARGS    ?=
# command for init to run instead of the shell
CMD      ?=
QEMU     ?= qemu-system-riscv64

USER_PROGS := $(sort $(notdir $(basename $(wildcard user/src/bin/*.rs))))
USER_ELFS  := $(addprefix $(USERBIN)/,$(USER_PROGS))
FS_FILES   := $(USERBIN)/init:/init $(foreach p,$(USER_PROGS),$(USERBIN)/$(p):/bin/$(p)) README.MD:/README

QEMUBASE = -machine virt -bios none -kernel $(KERNEL) -m $(MEM) -smp $(CPUS) -nographic \
	-global virtio-mmio.force-legacy=false \
	-drive file=$(FSIMG),if=none,format=raw,id=x0 \
	-device virtio-blk-device,drive=x0,bus=virtio-mmio-bus.0 \
	-drive file=$(SWAPIMG),if=none,format=raw,id=x1 \
	-device virtio-blk-device,drive=x1,bus=virtio-mmio-bus.1
QEMUOPTS = $(QEMUBASE) -append "sched=$(SCHED) $(KARGS) -- $(CMD)"

.PHONY: all kernel user tools fs run qemu qemu-gdb gdb test test-host ktest utest grade crashtest \
	student student-check clean help addr2line FORCE

all: kernel fs

kernel:
	cargo build -p niko-os

user:
	cargo build -p user_lib --release

tools:
	cargo build -p mkfs --release --target $(HOST)

$(FSIMG): user tools FORCE
	@$(MKFS) $(FSIMG) $(FS_FILES)

$(SWAPIMG):
	@mkdir -p target
	dd if=/dev/zero of=$(SWAPIMG) bs=1M count=16 status=none

fs: $(FSIMG) $(SWAPIMG)

run qemu: all
	$(QEMU) $(QEMUOPTS)

# Boot and wait for gdb (in another terminal: make gdb)
qemu-gdb: all
	@echo "*** now run 'make gdb' in another terminal"
	$(QEMU) $(QEMUOPTS) -S -gdb tcp::1234

gdb:
	gdb-multiarch -q -ex 'set architecture riscv:rv64' -ex 'target remote :1234' \
		-ex 'symbol-file $(KERNEL)' $(KERNEL)

# Turn backtrace addresses from a kernel panic into source lines:
#   make addr2line ADDRS="0x80001234 0x80005678"
addr2line:
	@addr2line -f -C -e $(KERNEL) $(ADDRS) 2>/dev/null || \
		llvm-addr2line -f -C -e $(KERNEL) $(ADDRS)

# ---- tests --------------------------------------------------------------

# Fast tests of the pure-Rust lab crates on your own machine (no QEMU).
test-host:
	cargo test --target $(HOST) -p sched -p vm -p sync -p vsfs -p mkfs

# The in-kernel test suite (T=pattern runs only the tests matching it).
ktest: all
	$(QEMU) $(QEMUBASE) -append "sched=$(SCHED) $(KARGS) ktest$(if $(T),=$(T))"

# Lab 4: cut the power after N disk writes of a workload, boot again on the
# same disk, check the result (in Niko OS, then with fsck).
#   make crashtest N=300 KARGS=fs.journal
N ?= 300
CRASHIMG := target/crash.img
QEMUCRASH = $(subst file=$(FSIMG),file=$(CRASHIMG),$(QEMUBASE))
crashtest: all
	@cp $(FSIMG) $(CRASHIMG)
	@base=$$($(QEMU) $(QEMUCRASH) -append "-- fstest crash_baseline" | tr -d '\r' | sed -n 's/^crash_baseline: //p'); \
	cp $(FSIMG) $(CRASHIMG); \
	echo "*** boot 1: the power fails after $(N) block writes"; \
	$(QEMU) $(QEMUCRASH) -append "$(KARGS) fs.crash_after=$(N) -- fstest crash_workload"; \
	echo "*** boot 2: mount (and recover), then check"; \
	$(QEMU) $(QEMUCRASH) -append "$(KARGS) -- fstest crash_check $$base"; \
	echo "*** fsck $(CRASHIMG)"; \
	$(FSCK) $(CRASHIMG) || true

# The user-space system tests.
utest: all
	$(MAKE) --no-print-directory run CMD="usertests"

test: test-host
	python3 tools/grade.py --base

# Points per lab/tier: make grade [LAB=sched|vm|sync|fs] [TIER=1..4]
grade: all
	python3 tools/grade.py $(if $(LAB),--lab $(LAB)) $(if $(TIER),--tier $(TIER))

# ---- instructor ---------------------------------------------------------

# Generate the student version (solutions removed) into ../niko-os-student
student:
	python3 tools/mkstudent.py --out ../niko-os-student

# Generate it and check that it builds and the base tests pass.
student-check:
	python3 tools/mkstudent.py --out target/student-check --force --check

clean:
	cargo clean

help:
	@sed -n '1,12p' Makefile
	@echo "Other targets: kernel user fs qemu-gdb gdb addr2line test-host ktest utest grade crashtest student"
	@echo "Variables: CPUS=$(CPUS) MEM=$(MEM) SCHED=$(SCHED) KARGS='$(KARGS)' CMD='$(CMD)'"

FORCE:
