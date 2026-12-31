#!/bin/bash
# Tests the hooks with `emerge` as root, with userpriv and Portage's sandboxes on.
# Run it as a normal user. It is root only inside a private user namespace, with
# no rights on the real system. /dev/shm, /tmp, /var/tmp, Portage's cache and log
# are private and empty there, and packages are installed into a scratch root.
. "$(dirname "$0")/lib.sh"
if [[ $1 != --inside ]]; then
	[[ $EUID != 0 ]] || { echo "run this as a normal user"; exit 1; }
	grep -q "^$(id -un):" /etc/subuid || { echo "portage-root.sh: skipped, because /etc/subuid has no range for $(id -un)"; exit 0; }
	build_hemod || exit 1
	exec timeout 110 unshare --map-root-user --map-auto -m -p -f --kill-child --mount-proc "$(readlink -f "$0")" --inside
fi
set -e
for d in /var/tmp /dev/shm /var/cache/edb /var/log; do mount -t tmpfs -o mode=1777 tmpfs "$d"; done
W=/var/tmp/w; mkdir -p "$W/hemod"; cp -r "$ROOT/portage" "$W/hemod/"; cp -r "$BIN" "$W/hemod/bin"; cp "$PLAN" "$W/hemod/" # the build user can't read a home directory
ROOT=$W/hemod BIN=$W/hemod/bin PLAN=$W/hemod/hemod-plan
mount -t tmpfs -o mode=1777 tmpfs /tmp
mount -t devpts -o newinstance,ptmxmode=0666,mode=620 devpts /dev/pts; mount --bind /dev/pts/ptmx /dev/ptmx
cd /; scratch_portage; chmod -R a+rX "$W"
set +e
# m NAME PACKAGE: emerge it with its own work directory and root
m() {
	local n=$1 p=$2; mkdir -p "$W/$n/root" "/dev/shm/${share:-$n}"; chmod 1777 "/dev/shm/${share:-$n}"
	PORTAGE_CONFIGROOT=$C PORTAGE_TMPDIR=$W/$n HEMOD_SHM_ROOT=/dev/shm/${share:-$n} FEATURES="-ccache -buildpkg -news ${features}" \
		timeout 60 emerge --root="$W/$n/root" --nodeps --oneshot --color=n --quiet-build=n "=test-hemod/$p-1" > "$W/$n/log" 2>&1 < /dev/null
	echo $? > "$W/$n/rc"
}
t() { echo "$W/$1/portage/test-hemod/${2:-on}-1/temp"; }
started() { for _ in {1..300}; do [[ -e $(t "$1")/started ]] && return; sleep 0.1; done; return 1; }
left() { ls "/dev/shm/$1" | wc -l; }
gone() { for _ in {1..50}; do [[ $(left "$1") == 0 ]] && break; sleep 0.1; done; left "$1"; }
log() { cat "$W/$1/log"; }; rc() { cat "$W/$1/rc"; }
export -f m; export W C O
m warm off
m ok on & m own own & m nin nin & HEMODTEST=slowplan-early m early nin & HEMODTEST=patched m patched nin &
for n in die subshell emake selfkill; do HEMODTEST=$n m $n on & done
for s in INT TERM; do ( # stop emerge the way Ctrl-C or a shutdown does
	HEMODTEST=wait setsid bash -c "trap : INT TERM; echo \$\$ > $W/$s.sid; m $s on" & started $s; pkill -$s -s "$(cat "$W/$s.sid")"; gone $s > "$W/$s.left"; wait ) 2>/dev/null &
done
# Every process of one build. emerge runs its phases in other sessions, so killing
# only emerge's own would leave the phase to clean up after itself.
procs() { grep -lzE "=$W/$1(/|\$)" /proc/[0-9]*/environ | cut -d/ -f3; }
crash() { # NAME FEATURES_OF_CRASHED_BUILD FEATURES_OF_NEXT_BUILD
	local p; features=$2 HEMODTEST=wait m "$1" on & started "$1"
	while p=$(procs "$1"); [[ $p ]]; do kill -KILL $p; sleep 0.05; done; wait; left "$1" > "$W/$1.left"; share=$1 features=$3 m "$1-next" on
}
crash same "" "" 2>/dev/null & crash toroot "" -userpriv 2>/dev/null & crash touser -userpriv "" 2>/dev/null &
wait
is "emerge: succeeds" "$(rc ok)" 0
has "emerge: compiles as Portage's own user, with a directory" "$(log ok)" "uid=$(id -u portage) dir=[$(t ok)/hemod] target=[/dev/shm/ok/hemod-"
has "emerge: gone in src_install, headers still there" "$(log ok)" "install dir=[] headers=yes"
yes "emerge: installs the package" test -f "$W/ok/root/usr/share/hemodtest/a.o"
is "emerge: nothing left in /dev/shm" "$(left ok)" 0
is "a package file that replaces our cleanup: nothing left in /dev/shm" "$(rc own) $(left own)" "0 0"
has "with the planner, userpriv and the sandboxes: uses a PCH" "$(rc nin) $(log nin)" "after: KEY.pch KEY.pch.d index planning"
has "... says how it went" "$(log nin)" "hemod: 6 of 6 C++ compiles can use a PCH"
no "... without a sandbox violation" grep -qi "access violation" "$W/nin/log"
is "... and leaves nothing in /dev/shm" "$(left nin) $(gone early)" "0 0"
has "a user's patch, so the record is stale: installs without a PCH" "$(rc patched) $(log patched)" "hemod:   WORK/a.cpp changed"
is "... with a warning at the end of emerge, too" "$(sed '1,/Installing/d' "$W/patched/log" | grep -c "the record of test-hemod/nin-1 is stale")" 1
is "... and nothing left in /dev/shm" "$(rc patched) $(grep -c "after:.*pch" "$W/patched/log") $(left patched)" "0 0 0"
for n in die subshell emake selfkill; do
	yes "build ended by $n: fails" test "$(rc $n)" != 0
	is "build ended by $n: nothing left in /dev/shm" "$(test -s "$(t $n)/target" && echo had one) $(left $n)" "had one 0"
done
for s in INT TERM; do is "emerge stopped by SIG$s: nothing left in /dev/shm" "$(test -s "$(t $s)/target" && echo had one) $(cat "$W/$s.left")" "had one 0"; done
is "emerge killed: the next one removes what it left" "$(cat "$W/same.left") $(rc same-next) $(left same)" "1 0 0"
is "emerge killed, next build compiles as root: removed" "$(cat "$W/toroot.left") $(rc toroot-next) $(left toroot)" "1 0 0"
is "build as root killed, next build compiles as Portage's user: removed" "$(cat "$W/touser.left") $(rc touser-next) $(left touser)" "1 0 0"
# The build user can point the link at any directory, and root runs the cleanup.
mkdir -p "$W/u" /dev/shm/hemod-ofROOT00 /dev/shm/hemod-ofBUILD0; chown portage "$W/u" /dev/shm/hemod-ofBUILD0
for d in hemod-ofROOT00 hemod-ofBUILD0; do
	ln -sfT "/dev/shm/$d" "$W/u/hemod"; chown -h portage "$W/u/hemod"
	T=$W/u HEMOD_ENABLE=yes bash -c 'register_die_hook() { :; }; ewarn() { :; }; . "$1"; hemod_cleanup' _ "$ROOT/portage/bashrc"
done
is "root's cleanup follows the build user's link only to that user's directory" "$(cd /dev/shm; echo hemod-of*)" "hemod-ofROOT00"
# Root must not show the build user what only root can read, or remove other users' directories.
echo "for root only" > "$W/secret"; chmod 600 "$W/secret"; mkdir -p "$W/v" /dev/shm/hemod-ofBUILD1/planning /dev/shm/hemod-ofOTHER0; ln -s "$W/secret" "$W/v/hemod-plan.log"; ln -s "$W/secret" /dev/shm/hemod-ofBUILD1/failed
ln -sT /dev/shm/hemod-ofBUILD1 "$W/v/hemod"; chown -hR portage "$W/v" /dev/shm/hemod-ofBUILD1; chown nobody /dev/shm/hemod-ofOTHER0
out=$(T=$W/v HEMOD_ENABLE=yes bash -c 'register_die_hook() { :; }; ewarn() { echo "$*"; }; einfo() { echo "$*"; }; . "$1"; hemod_cleanup; hemod_sweep' _ "$ROOT/portage/bashrc" 2>&1)
is "root's cleanup doesn't read what the build user links to" "$out $(ls "$W/v")" " hemod-plan.log"
is "root's sweep leaves other users' directories alone" "$(cd /dev/shm; echo hemod-of*)" "hemod-ofOTHER0"
[[ $failed == 0 ]] || { ls -lAR /dev/shm; for l in "$W"/*/log; do echo "--- $l"; tail -60 "$l"; done; }
finish
