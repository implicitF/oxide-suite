#!/bin/bash
# Tests the hooks with `emerge` as root, with userpriv and Portage's sandboxes on. Run it as a
# normal user. It is root only inside a private user namespace, with no rights on the real
# system. /dev/shm, /tmp, /var/tmp, and Portage's cache and log are private and empty there,
# and packages are installed into a scratch root.
. "$(dirname "$0")/lib.sh"
passed=0 failed=0
is() { if [[ $2 == "$3" ]]; then passed=$((passed + 1)); echo "  ok    $1"; else failed=$((failed + 1)); echo "  FAIL  $1: expected $3 | got ${2:0:500}"; fi; }
has() { if [[ $2 == *"$3"* ]]; then is "$1" 1 1; else is "$1" "${2: -500}" "to find: $3"; fi; }
if [[ $1 != --inside ]]; then
	[[ $EUID != 0 ]] || { echo "run this as a normal user"; exit 1; }
	grep -q "^$(id -un):" /etc/subuid || { echo "portage-root.sh: skipped, because /etc/subuid has no range for $(id -un)"; exit 0; }
	make -s -C "$ROOT" || exit 1
	exec timeout 110 unshare --map-root-user --map-auto -m -p -f --kill-child --mount-proc "$(readlink -f "$0")" --inside
fi
set -e
for d in /var/tmp /dev/shm /var/cache/edb /var/log; do mount -t tmpfs -o mode=1777 tmpfs "$d"; done
W=/var/tmp/w; mkdir -p "$W/oxide"; cp -r "$ROOT/portage" "$BIN" "$W/oxide/"; HOOKER=$ROOT/tests/hooker.sh ROOT=$W/oxide BIN=$W/oxide/build # the build user can't read a home directory
mount -t tmpfs -o mode=1777 tmpfs /tmp
mount -t devpts -o newinstance,ptmxmode=0666,mode=620 devpts /dev/pts; mount --bind /dev/pts/ptmx /dev/ptmx
cd /

C=$W/config O=$W/overlay
mkdir -p "$C"/etc/portage/{env,package.env,repos.conf} "$O"/{metadata,profiles,test-oxide/{mak,nin}} "$C/verified/test-oxide"
ln -s "$(readlink -f /etc/portage/make.profile)" "$C/etc/portage/make.profile"
printf 'masters = gentoo\nthin-manifests = true\n' > "$O/metadata/layout.conf"; echo oxidetest > "$O/profiles/repo_name"; echo test-oxide > "$O/profiles/categories"
printf '[DEFAULT]\nmain-repo = gentoo\n[gentoo]\nlocation = %s\nauto-sync = no\n[oxidetest]\nlocation = %s\nauto-sync = no\n' "$(portageq get_repo_path / gentoo)" "$O" > "$C/etc/portage/repos.conf/r.conf"
cp "$HOOKER" "$W/hooker"
cat > "$C/etc/portage/bashrc" <<B
[[ \${OXIDETEST} == nouser ]] || post_src_compile() { echo "user post compile, MAKEFLAGS=[\${MAKEFLAGS-unset}]"; }
[[ \${OXIDETEST} != after ]] || source "$W/hooker"
source "$ROOT/portage/bashrc"
[[ \${OXIDETEST} == after ]] || source "$W/hooker"
B
printf 'LOCKJAW_ENABLE="yes"\nLOCKJAW="%s/lockjaw"\nLOCKJAW_HISTORY="%s/history"\nMAKEOPTS="-j6"\n' "$BIN" "$W" > "$C/etc/portage/env/lockjaw.conf"
printf 'CC="clang"\nCXX="%s/alloycc++"\nALLOY_ENABLE="yes"\nALLOY="%s/alloy"\nALLOY_ALLOWLIST="%s/allow"\nALLOY_VERIFIED="%s/verified"\n' "$BIN" "$BIN" "$C" "$C" > "$C/etc/portage/env/alloy.conf"
printf 'test-oxide/mak lockjaw.conf\ntest-oxide/nin lockjaw.conf alloy.conf\n' > "$C/etc/portage/package.env/oxide"; echo test-oxide/nin-1 > "$C/allow"
head='EAPI=8
DESCRIPTION="oxide test"
HOMEPAGE="https://example.org"
LICENSE="MIT"
SLOT="0"
KEYWORDS="amd64"
S=${WORKDIR}
inherit ninja-utils toolchain-funcs
'
cat > "$O/test-oxide/mak/mak-1.ebuild" <<B
$head
src_compile() {
	{ printf 'all:'; printf ' t%d' {1..60}; echo; for i in {1..60}; do printf 't%d:\n\t@echo + >> \$(LOG); sleep 0.1; echo - >> \$(LOG)\n' \$i; done; } > Makefile
	echo "uid=\${EUID} makeopts=[\${MAKEOPTS}] jobs=[\$(get_makeopts_jobs)]"; touch "\${T}/started"
	[[ \${OXIDETEST} != die ]] || die "on purpose"
	[[ \${OXIDETEST} != wait ]] || sleep 30
	emake LOG="\${OXIDELOG}"
}
src_install() { insinto /usr/share/oxidetest; doins Makefile; }
B
cat > "$O/test-oxide/nin/nin-1.ebuild" <<B
$head
src_configure() {
	local f; mkdir b || die
	printf 'rule cxx\n  command = %s -O2 -fPIC -MD -MF \$out.d -c \$in -o \$out\n  depfile = \$out.d\n  deps = gcc\nrule link\n  command = clang++ -shared -o \$out \$in\n' "\$(tc-getCXX)" > b/build.ninja || die
	for f in a b c d e f; do
		printf '#include <vector>\n#include <iostream>\nint %s(std::vector<int> &v) { return v[2]; }\n' \${f} > \${f}.cpp || die
		echo "build \${f}.o: cxx ../\${f}.cpp" >> b/build.ninja || die
	done
	echo "build lib.so: link a.o b.o c.o d.o e.o f.o" >> b/build.ninja || die
	[[ \${OXIDETEST} != patched ]] || echo "int more;" >> a.cpp || die # as if by a user's patch
}
src_compile() {
	eninja -C b
	echo "functions in a.o: \$(nm b/a.o | grep -c ' T '), in lib.so: \$(nm -D b/lib.so | grep -c ' T ')"
}
src_install() { touch a.cpp b.cpp || die; eninja -C b; insinto /usr/share/oxidetest; doins b/lib.so; }
B
B=$W/record/portage/test-oxide/nin-1; mkdir -p "$W/record"
PORTAGE_CONFIGROOT=$C PORTAGE_TMPDIR=$W/record FEATURES="-ccache -userpriv -usersandbox -network-sandbox -ipc-sandbox -pid-sandbox" ebuild "$O/test-oxide/nin/nin-1.ebuild" clean configure > "$W/record/log" 2>&1 &&
	CCACHE_DISABLE=1 "$BIN/alloy" learn --limit 1000 --work "$B/work" --record "$C/verified/test-oxide/nin-1.txt" --package test-oxide/nin-1 "$B/work/b" >> "$W/record/log" 2>&1 || { echo "no record for the tests:"; tail -20 "$W/record/log"; exit 1; }
chmod -R a+rX "$W"; set +e

m() { # NAME PACKAGE: emerge it with its own work directory and root. Builds with the same OXIDELOG count their jobs together.
	mkdir -p "$W/$1/root"; touch "/dev/shm/log-${count:-$1}"; chmod 666 "/dev/shm/log-${count:-$1}"
	PORTAGE_CONFIGROOT=$C PORTAGE_TMPDIR=$W/$1 LOCKJAW_SHM_ROOT=/dev/shm/${share:-$1} OXIDELOG=/dev/shm/log-${count:-$1} FEATURES="-ccache -buildpkg -news ${features}" \
		timeout 60 emerge --root="$W/$1/root" --nodeps --oneshot --color=n --quiet-build=n "=test-oxide/$2-1" > "$W/$1/log" 2>&1 < /dev/null
	echo $? > "$W/$1/rc"
}
pool() { mkdir -p "/dev/shm/$1"; chmod 1777 "/dev/shm/$1"; }
log() { cat "$W/$1/log"; }; rc() { cat "$W/$1/rc"; }
most() { awk '/\+/ { n++; if (n > m) m = n } /-/ { n-- } END { print m + 0 }' "/dev/shm/log-$1"; }
within() { [[ $1 -ge $2 && $1 -le $3 ]] && echo "$2 to $3" || echo "$1"; }
left() { for _ in {1..50}; do [[ -z $(ls "/dev/shm/$1") ]] && break; sleep 0.1; done; ls "/dev/shm/$1" | wc -l; }
started() { for _ in {1..300}; do [[ -e $W/$1/portage/test-oxide/mak-1/temp/started ]] && return; sleep 0.1; done; return 1; }
procs() { grep -lzE "=$W/$1(/|\$)" /proc/[0-9]*/environ 2>/dev/null | cut -d/ -f3; }
for p in one two mixed die nin patched crash after nouser; do pool $p; done
export -f m; export W C O
m one mak &
(share=two count=two m two1 mak & share=two count=two m two2 mak & wait) &
(share=mixed count=mixed m mixed1 mak & share=mixed count=mixed features="-userpriv" m mixed2 mak & wait) &
OXIDETEST=die m die mak &
OXIDETEST=after m after mak &
OXIDETEST=nouser m nouser mak &
m nin nin &
OXIDETEST=patched m patched nin &
( OXIDETEST=wait m crash mak & started crash; sleep 0.3; while p=$(procs crash); [[ $p ]]; do kill -KILL $p; sleep 0.05; done; wait; ls /dev/shm/crash | wc -l > "$W/crash.left"; share=crash m crash-next mak ) 2>/dev/null &
wait
is "emerge: succeeds" "$(rc one)" 0
has "... compiles as Portage's own user, and make gets no -j" "$(log one)" "uid=$(id -u portage) makeopts=[] jobs=[6]"
is "... with 6 jobs" "$(most one)" 6
has "... says how it went" "$(log one)" "lockjaw: 60 jobs seen, up to 6 at once"
has "... runs the user's own hook, too, after MAKEFLAGS is as before" "$(log one)" "user post compile, MAKEFLAGS=[unset]"
is "... without a sandbox violation" "$(grep -ciE 'access violation' "$W/one/log")" 0
is "... and leaves nothing in /dev/shm" "$(left one)" 0
is "... root keeps what a job needed" "$([[ $(cat "$W/history/test-oxide/mak") =~ ^[0-9]+$ ]] && stat -c %u "$W/history/test-oxide/mak")" 0
for n in one after nouser; do has "another tool with hooks ($n): both run" "$(rc $n) $(grep -c 'other tool: before' "$W/$n/log" | sed 's/^[1-9]$/yes/') $(log $n)" "0 yes"; done
has "... and lockjaw, too" "$(log after)$(log nouser)" "lockjaw: 60 jobs seen"
is "two at once: both succeed" "$(rc two1) $(rc two2)" "0 0"
is "... and share the jobs" "$(within "$(most two)" 6 7)" "6 to 7" # each has one job that needs no slot
is "... and leave nothing" "$(left two)" 0
is "one compiles as root, one doesn't: both succeed" "$(rc mixed1) $(rc mixed2)" "0 0"
is "... and share the jobs" "$(within "$(most mixed)" 6 7)" "6 to 7"
is "... and leave nothing" "$(left mixed)" 0
is "a build that dies: fails, and leaves nothing" "$(rc die) $(left die)" "1 0"
is "a build that is killed: the next one works, and leaves nothing" "$(rc crash-next) $(most crash-next) $(left crash)" "0 6 0"
is "alloy: succeeds" "$(rc nin)" 0
has "... compiles the files as a group" "$(log nin)" "alloy: 6 files in 1 groups"
has "... the first object has all functions, and the library each once" "$(log nin)" "functions in a.o: 6, in lib.so: 6"
is "... also when files are compiled again in src_install" "$(nm -D "$W/nin/root/usr/share/oxidetest/lib.so" | grep -c ' T ')" 6
is "... without a sandbox violation or a group that failed" "$(grep -ciE 'access violation|file by file' "$W/nin/log")" 0
is "a user's patch: succeeds without groups" "$(rc patched) $(grep -c 'functions in a.o: 1, in lib.so: 6' "$W/patched/log")" "0 1"
is "... with a warning at the end of emerge, too" "$(sed '1,/Installing/d' "$W/patched/log" | grep -c 'without groups. the record is stale: WORK/a.cpp changed')" 1
[[ $failed == 0 ]] || { ls -lAR /dev/shm | head -40; for l in one two1 mixed2 die crash-next nin patched; do echo "--- $l"; tail -25 "$W/$l/log" | cut -c1-200; done; }
echo "portage-root.sh: $passed passed, $failed failed"; [[ $failed == 0 ]]
