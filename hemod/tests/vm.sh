#!/bin/bash
# Tests hemod in a virtual Gentoo system: installed with "make install", turned on as
# the README says, and used through emerge as root. Runs as a normal user. Nothing is
# installed on the real system and its /etc/portage isn't changed.
#
#     vm.sh DIR           DIR has the image from "tests/vm/build.sh DIR"
#
# JOBS, MEMORY and CPU (as for "qemu-system-x86_64 -cpu") set what kind of computer it is.
# Needs QEMU, KVM, and a kernel image with virtio_blk, ext4 and the serial console built
# in (KERNEL, by default the newest one in /usr/src). The results are left in DIR/results.
ROOT=$(cd "$(dirname "$0")/.." && pwd)
D=$(readlink -f "$1") JOBS=${JOBS:-12} MEMORY=${MEMORY:-16G}
KERNEL=${KERNEL:-$(ls -t /usr/src/linux-*/arch/x86/boot/bzImage 2>/dev/null | head -1)}
[[ -f $D/base.img && -f $KERNEL && $EUID != 0 ]] || { echo "usage (as a normal user): vm.sh DIR, after tests/vm/build.sh DIR"; exit 1; }
rm -f "$D/run.qcow2" "$D/results.tar"; rm -rf "$D/results"; mkdir "$D/results"
qemu-img create -q -f qcow2 -b "$D/base.img" -F raw "$D/run.qcow2" && truncate -s 1G "$D/results.tar" || exit 1
timeout "${LIMIT:-3600}" qemu-system-x86_64 -enable-kvm -cpu "${CPU:-host}" -smp "$JOBS" -m "$MEMORY" -nographic -no-reboot -nic none \
	-kernel "$KERNEL" -append "root=/dev/vda rw console=ttyS0 systemd.show_status=0 quiet loglevel=3 ${HEMOD_VM_ARGS}" \
	-drive file="$D/run.qcow2",if=virtio,format=qcow2,cache=unsafe -drive file="$D/results.tar",if=virtio,format=raw \
	-monitor none -serial "file:$D/results/console.log" < /dev/null
tar -C "$D/results" -xf "$D/results.tar" 2>/dev/null; rm -f "$D/run.qcow2" "$D/results.tar"
[[ -f $D/results/tests ]] || { tail -30 "$D/results/console.log"; echo "vm.sh: the test didn't finish"; exit 1; }
cat "$D/results/tests"; ! grep -q '^  FAIL' "$D/results/tests" && grep -qx 'all checks were made' "$D/results/tests" || { echo "vm.sh: failed, or stopped early"; exit 1; }
