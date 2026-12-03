#!/bin/sh
# Used by `cargo run` (see .cargo/config.toml): boot the kernel given as $1.
# Prefer `make run`, which also builds the file system image.
KERNEL="$1"; shift
cd "$(dirname "$0")/.." || exit 1
DISK=""
if [ -f target/fs.img ]; then
  DISK="-global virtio-mmio.force-legacy=false -drive file=target/fs.img,if=none,format=raw,id=x0 -device virtio-blk-device,drive=x0,bus=virtio-mmio-bus.0"
fi
exec qemu-system-riscv64 -machine virt -bios none -m 128M -smp "${CPUS:-3}" -nographic \
  -kernel "$KERNEL" $DISK -append "${KARGS:-} $*"
