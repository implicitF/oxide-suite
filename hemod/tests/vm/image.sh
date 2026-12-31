#!/bin/bash
# Makes DIR/base.img for tests/vm.sh from the system in DIR/root: with hemod installed,
# the sources in DIR/sources, and SCRIPT, which runs as root as soon as the system has
# started, and then turns it off. If there are DIR/records, they are in /root/records.
#
#     image.sh DIR SCRIPT
# HEMOD is where hemod was built for that system, if not here.
#
# Runs as a normal user, who is root only inside a private user namespace.
set -e
[[ $EUID == 0 ]] || exec unshare --map-root-user --map-auto "$(readlink -f "$0")" "$(readlink -f "$1")" "$(readlink -f "$2")"
ROOT=${HEMOD:-$(cd "$(dirname "$0")/../.." && pwd)}
D=$1 R=$1/root
mkdir -p "$R/var/cache/distfiles"; cp -f "$D"/sources/* "$R/var/cache/distfiles/"
rm -rf "$R/usr/local/share/hemod"; make -s -C "$ROOT" install DESTDIR="$R" PREFIX=/usr/local # already built, or this fails: Rust isn't in here
rm -rf "$R/root/records"; [[ ! -d $D/records ]] || cp -r --no-preserve=ownership "$D/records" "$R/root/records"
install -Dm755 "$2" "$R/usr/local/libexec/hemod-vm-test"
rm -rf "$R/home/tester"; mkdir -p "$R/home/tester/hemod" # for compare-package.sh, already built
(cd "$ROOT" && cp -a --no-preserve=ownership Makefile portage tests "$R/home/tester/hemod/" && mkdir "$R/home/tester/hemod/rust" && cd rust && cp -a --no-preserve=ownership Cargo.* Makefile src build "$R/home/tester/hemod/rust/")
cat > "$R/etc/systemd/system/hemod-vm-test.service" <<'U'
[Unit]
Description=Tests of hemod
After=systemd-user-sessions.service
[Service]
Type=oneshot
ExecStart=/usr/local/libexec/hemod-vm-test
ExecStopPost=/usr/bin/systemctl --no-block poweroff
StandardOutput=journal+console
StandardError=journal+console
TimeoutStartSec=infinity
U
echo "/dev/vda / ext4 defaults,noatime 0 1" > "$R/etc/fstab"; echo hemod-vm > "$R/etc/hostname"; : > "$R/etc/machine-id"
mkdir -p "$R"/{proc,sys,dev,run,tmp,root,var/tmp}; chmod 1777 "$R/tmp" "$R/var/tmp"
# What a normal installation has from its first setup.
chroot "$R" /bin/bash -c 'ldconfig; env-update; systemctl preset-all; systemd-sysusers; id tester || useradd -M tester; chown -R tester: /home/tester; mkdir -p /etc/portage/package.use' > "$D/setup.log" 2>&1 || { tail "$D/setup.log"; exit 1; }
# Only now, because preset-all turns everything else off.
ln -sf /usr/lib/systemd/system/multi-user.target "$R/etc/systemd/system/default.target"
mkdir -p "$R/etc/systemd/system/multi-user.target.wants"; ln -sf ../hemod-vm-test.service "$R/etc/systemd/system/multi-user.target.wants/"
rm -f "$D/base.img"; mkfs.ext4 -q -d "$R" -E lazy_itable_init=1 "$D/base.img" "${SIZE:-40}G"
echo "image: $(du -h "$D/base.img" | cut -f1)"
