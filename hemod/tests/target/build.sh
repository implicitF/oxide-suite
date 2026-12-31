#!/bin/bash
# Makes a small Gentoo system that shares nothing with this one: Gentoo's stage 3, its own
# package tree, and Gentoo's binary packages for x86-64-v3. It stands in for a slower
# computer, for which a fast one makes records. See tests/target.sh. Runs as a normal
# user: it is root only inside a private user namespace.
#
#     build.sh DIR STAGE3.tar.xz SNAPSHOT.tar.xz
#
# Download both files from a Gentoo mirror first, and check their signatures. DIR/root
# will have the system, about 4 GB. BINHOST is where the binary packages come from, and
# MARCH the processor that it builds for (skylake). It can build PACKAGES.
set -e
BINHOST=${BINHOST:-https://distfiles.gentoo.org/releases/amd64/binpackages/23.0/x86-64-v3}
if [[ $1 != --inside ]]; then
	[[ $EUID != 0 && -f $2 && -f $3 ]] || { echo "usage (as a normal user): build.sh DIR STAGE3.tar.xz SNAPSHOT.tar.xz"; exit 1; }
	mkdir -p "$1"; D=$(readlink -f "$1")
	[[ -e $D/.hemod-target || -z $(ls -A "$D") ]] || { echo "$D has other files. Use a new directory, because this one deletes and replaces some."; exit 1; }
	touch "$D/.hemod-target"
	exec unshare --map-root-user --map-auto -m -p -f --kill-child "$(readlink -f "$0")" --inside "$D" "$(readlink -f "$2")" "$(readlink -f "$3")"
fi
D=$2 R=$2/root
rm -rf --one-file-system "$R"; mkdir -p "$R"
tar -C "$R" -xpf "$3" --xattrs-include='*.*' --numeric-owner --exclude='./dev/*'
mkdir -p "$R/var/db/repos/gentoo"; tar -C "$R/var/db/repos/gentoo" -xf "$4" --strip-components=1 --no-same-owner
cat > "$R/etc/portage/make.conf" <<C
COMMON_FLAGS="-march=${MARCH:-skylake} -O2 -pipe"
CFLAGS="\${COMMON_FLAGS}"
CXXFLAGS="\${COMMON_FLAGS}"
FCFLAGS="\${COMMON_FLAGS}"
FFLAGS="\${COMMON_FLAGS}"
MAKEOPTS="-j4"
ACCEPT_KEYWORDS="~amd64"
LC_MESSAGES=C.utf8
C
rm -f "$R"/etc/portage/binrepos.conf/*; mkdir -p "$R/etc/portage/binrepos.conf"
printf '[gentoo]\npriority = 1\nsync-uri = %s\nverify-signature = true\nlocation = /var/cache/binhost/gentoo\n' "$BINHOST" > "$R/etc/portage/binrepos.conf/gentoo.conf"
rm -f "$R/etc/portage/make.profile"; ln -s ../../var/db/repos/gentoo/profiles/default/linux/amd64/23.0/desktop/plasma/systemd "$R/etc/portage/make.profile"
mount -t proc proc "$R/proc"; mount --rbind /sys "$R/sys"; mount -t tmpfs -o mode=755 tmpfs "$R/dev"
for n in null zero full random urandom tty; do touch "$R/dev/$n"; mount --bind "/dev/$n" "$R/dev/$n"; done
mkdir "$R/dev/shm"; mount -t tmpfs -o mode=1777 tmpfs "$R/dev/shm"; ln -s /proc/self/fd "$R/dev/fd"
mount -t tmpfs -o mode=1777 tmpfs "$R/var/tmp"; cp -L /etc/resolv.conf "$R/etc/resolv.conf"
{ echo "PACKAGES='${PACKAGES:-kde-frameworks/kwidgetsaddons games-engines/box2d}'"; cat <<'I'; } > "$R/run/setup.sh"
set -e; . /etc/profile
export FEATURES="-news -merge-wait parallel-install -pid-sandbox -network-sandbox -ipc-sandbox -buildpkg"
getuto
w() { emerge --getbinpkgonly --jobs=16 --load-average=24 --color=n --quiet=y "$@" < /dev/null; }
w --noreplace llvm-core/{clang,llvm-toolchain-symlinks,clang-toolchain-symlinks}:23 dev-build/ninja dev-build/cmake dev-lang/rust app-portage/portage-utils
w --onlydeps --with-bdeps=y $PACKAGES
I
chroot "$R" /bin/bash /run/setup.sh > "$D/setup.log" 2>&1 || { tail -40 "$D/setup.log"; exit 1; }
rm -f "$R/run/setup.sh" "$R/etc/resolv.conf"; rm -rf "$R/var/cache/binhost"
echo "target system: $(ls -d "$R"/var/db/pkg/*/*/ | wc -l) packages, $(du -xsh "$R" 2>/dev/null | cut -f1)"
