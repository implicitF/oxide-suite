#!/bin/bash
# Makes records for another, slower computer: runs compare-package.sh inside a copy of
# that computer's system, which stays read-only. Runs as a normal user.
#
#     record.sh ROOT OUT CATEGORY/PACKAGE-VERSION...
#
# ROOT is what tests/target/copy.sh made: an exact copy of the other computer's /bin /etc /lib* /sbin /usr /var/db/pkg and
# its package repositories, taken after its last update, and has the directories /dev /proc
# /tmp /var/tmp /var/cache/distfiles, which can be empty. The records go into
# OUT/CATEGORY/PACKAGE-VERSION.txt. They belong into /etc/portage/hemod.verified there.
#
# -march=native means another processor there than here. So the other computer has to
# name its processor, for example -march=skylake, or nothing it checks will match. To try
# it before that, set MARCH=skylake here, and there for "compare-package.sh --use".
HERE=$(cd "$(dirname "$0")/../.." && pwd)
R=$(readlink -f "$1") OUT=$2; shift 2
[[ $EUID != 0 && -d $R/etc/portage && $OUT && $# -gt 0 ]] || { echo "usage (as a normal user): record.sh ROOT OUT CATEGORY/PACKAGE-VERSION..."; exit 1; }
for d in dev proc tmp var/tmp var/cache/distfiles; do [[ -d $R/$d ]] || { echo "record.sh: $R/$d is missing. An empty directory is enough"; exit 1; }; done
dist=${DISTDIR:-/var/cache/distfiles}; mkdir -p "$OUT" || exit 1
tmp=$(mktemp -d "${TMPDIR:-/var/tmp}/hemod-record.XXXXXX") || exit 1; trap 'chmod -R u+w "$tmp" 2>/dev/null; rm -rf "$tmp"' EXIT # on disk, because a large package needs much space
in_copy() { bwrap --unshare-all --die-with-parent --uid 250 --gid 250 --clearenv --setenv HOME /tmp --setenv LC_ALL C.UTF-8 --ro-bind "$R" / --dev /dev --proc /proc \
	--bind "$tmp" /tmp --tmpfs /var/tmp --tmpfs /dev/shm --ro-bind "$HERE" /tmp/hemod --ro-bind "$dist" /var/cache/distfiles --bind "$OUT" /tmp/records "$@"; }
if [[ ! $MARCH ]] && in_copy bash -c '. /etc/profile; portageq envvar CFLAGS CXXFLAGS' | grep -E -- '-m(arch|tune)=native'; then echo "record.sh: this system uses -march=native, so it would be another processor here"; exit 1; fi
commit=$(git -C "$HERE" describe --always --abbrev=12)$(git -C "$HERE" diff --quiet HEAD -- . ':!verified' || echo -dirty) failed=0
for p; do
	in_copy ${MARCH:+--setenv MARCH "$MARCH"} --setenv VERIFIED /tmp/records --setenv HEMOD_COMMIT "$commit" bash -c '. /etc/profile; p=$1; c=${p%/*} pf=${p#*/}; n=$(qatom -F "%{PN}" "$p")
		/tmp/hemod/tests/compare-package.sh --record "$(portageq get_repo_path / gentoo)/$c/$n/$pf.ebuild"' - "$p" || failed=1
done
exit $failed
