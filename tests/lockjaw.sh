#!/bin/bash
# Tests lockjaw's helper and its hooks: who shares a pool, what is left at the end, and what
# build tools see. Memory is another matter: see tests/lockjaw-memory.sh.
cd "$(dirname "$0")/.." || exit 1
BIN=$PWD/build/lockjaw; W=$(mktemp -d /var/tmp/lockjaw-test.XXXXXX) || exit 1; D=$(mktemp -d /dev/shm/lockjawtest-XXXXXX)
trap 'rm -rf --one-file-system "$W" "$D"' EXIT
passed=0 failed=0
is() { if [[ $2 == "$3" ]]; then passed=$((passed + 1)); echo "  ok    $1"; else failed=$((failed + 1)); echo "  FAIL  $1: expected $3 | got $2"; fi; }
join() { "$BIN" join --dir "$D/pool" --jobs "$1" --watch "$2"; }
slots() { python3 -I -c 'import fcntl,os,struct,sys,termios; f=os.open(sys.argv[1],os.O_RDWR|os.O_NONBLOCK); print(struct.unpack("i",fcntl.ioctl(f,termios.FIONREAD,b"\0"*4))[0])' "$D/pool/slots"; }
gone() { for _ in {1..40}; do [[ ! -e $D/pool ]] && break; sleep 0.1; done; [[ -e $D/pool ]] && echo no || echo yes; }

# Two builds, one pool.
sleep 60 & a=$!; sleep 60 & b=$!; disown $a $b
x=$(join 8 $a); y=$(join 4 $b)
is "both get the same pool" "${x#* }" "${y#* }"
is "with the slots of the first one, without the one that make has anyway" "$(slots)" 7
kill $a; sleep 0.5
is "one build ends: the pool stays" "$(slots)" 7
"$BIN" leave ${y%% *}; kill $b
is "the last one leaves: nothing stays" "$(gone)" yes

# Killed without a chance to clean up.
sleep 60 & a=$!; disown $a; x=$(join 8 $a); kill -KILL ${x%% *} $a; sleep 0.2
is "a killed helper leaves its directory" "$([[ -e $D/pool/slots ]] && echo yes)" yes
sleep 60 & a=$!; disown $a; x=$(join 5 $a)
is "the next one starts over with its own number" "$(slots)" 4
"$BIN" leave ${x%% *}; kill $a; is "... and cleans up" "$(gone)" yes

# The leader is killed while another build goes on.
sleep 60 & a=$!; sleep 60 & b=$!; disown $a $b; x=$(join 8 $a); y=$(join 8 $b); kill -KILL ${x%% *}; sleep 1
is "the leader is killed: the pool stays for the other" "$(slots)" 7
# Someone takes three slots and never gives them back.
head -c 3 "$D/pool/slots" > /dev/null; is "three slots are lost" "$(slots)" 4
for _ in {1..80}; do [[ $(slots) == 7 ]] && break; sleep 0.1; done
is "... and come back after a while" "$(slots)" 7
kill $a $b; is "both builds end: nothing stays" "$(gone)" yes

# A directory of someone else, or a link.
mkdir -m 777 "$D/pool"; chmod 777 "$D/pool"; sleep 60 & a=$!; disown $a
is "refuses a directory that everyone can write to" "$(join 4 $a 2>&1 | grep -c 'belongs to someone else')" 1
rm -rf "$D/pool"; mkdir "$D/real"; ln -s "$D/real" "$D/pool"
is "refuses a link" "$(join 4 $a 2>&1 | grep -c 'belongs to someone else')" 1; rm "$D/pool"; kill $a

# With real build tools and the hooks.
{ printf 'all:'; printf ' t%d' {1..40}; echo; for i in {1..40}; do printf 't%d:\n\t@echo + >> log; sleep 0.05; echo - >> log\n' $i; done; } > "$W/Makefile"
{ printf 'rule r\n  command = echo + >> log; sleep 0.05; echo - >> log\n'; for i in {1..40}; do echo "build t$i: r"; done; } > "$W/build.ninja"
most() { awk '/\+/ { n++; if (n > m) m = n } /-/ { n-- } END { print m }' "$1"; }
hooks() { # COMMANDS: runs them between the hooks, as a phase of Portage does
	env -u MAKEFLAGS ${FLAGS:+MAKEFLAGS="$FLAGS"} T="$W" CATEGORY=a PN=b LOCKJAW="${HELPER:-$BIN}" LOCKJAW_HISTORY="$W/history" LOCKJAW_SHM_ROOT="$D" LOCKJAW_ENABLE=${ENABLE-yes} MAKEOPTS="${OPTS--j6 -l99}" bash -c '
		einfo() { echo "info: $*"; }; ewarn() { echo "warn: $*"; }; cd "$T"; rm -f log; . "$1"/portage/lockjaw.bashrc
		lockjaw_start; '"$1"'; lockjaw_stop; echo "after: [$MAKEOPTS] [${MAKEFLAGS-unset}]"; [[ $LOCKJAW_ENABLE ]] && lockjaw_remember' _ "$PWD" 2>&1
}
out=$(hooks 'make $MAKEOPTS > /dev/null'); is "make: runs 6 at once" "$(most "$W/log")" 6
is "... and its options are back afterwards" "$(grep after <<< "$out")" "after: [-j6 -l99] [unset]"
printf 'all: a b c\na b c:\n\t@sleep 1\n' > "$W/slow.mk"
is "... with a line about it" "$(hooks 'make $MAKEOPTS -f slow.mk' | grep -c 'info: lockjaw: 3 jobs seen, up to 3 at once')" 1
hooks 'ninja > /dev/null' > /dev/null; is "ninja: runs 6 at once" "$(most "$W/log")" 6
mkdir "$W/2"; cp "$W/Makefile" "$W/build.ninja" "$W/2"
hooks 'make $MAKEOPTS > /dev/null & ninja -C 2 > /dev/null; wait %1; cat 2/log >> log' > /dev/null
is "both at once: all is done" "$(grep -c + "$W/log")" 80
is "a wait in a package's own script doesn't wait for lockjaw" "$(timeout 10 bash -c "$(declare -f hooks); W=$W BIN=$BIN D=$D; hooks 'wait; echo waited'" | grep -c waited)" 1
is "tools that don't know the pool find the number" "$(hooks 'echo "flags: $MAKEFLAGS"' | grep -c 'flags:  -j6 --jobserver-auth=fifo:')" 1
is "not turned on: changes nothing" "$(ENABLE= hooks 'echo "[$MAKEOPTS] [${MAKEFLAGS-unset}]"' | head -1)" "[-j6 -l99] [unset]"
is "one job: nothing to share" "$(OPTS=-j1 hooks 'echo "[$MAKEOPTS] [${MAKEFLAGS-unset}]"' | head -1)" "[-j1] [unset]"
is "the user's own MAKEFLAGS are back afterwards" "$(FLAGS=-s hooks 'make $MAKEOPTS -f slow.mk' | grep after)" "after: [-j6 -l99] [-s]"
printf '#!/bin/bash\necho "$*" >> "%s/calls"\nexec "%s" "$@"\n' "$W" "$BIN" > "$W/helper"; chmod +x "$W/helper"
rm -rf "$W/history" "$W/calls"; HELPER="$W/helper" hooks 'make $MAKEOPTS -f slow.mk' > /dev/null; need=$(cat "$W/history/a/b")
is "what a job needed is kept" "$([[ $need =~ ^[0-9]+$ && $need -gt 0 ]] && echo yes)" yes
HELPER="$W/helper" hooks 'make $MAKEOPTS -f slow.mk' > /dev/null
is "... and used for the next build, not for the first" "$(grep '^join' "$W/calls" | grep -o 'expect [0-9]*' | paste -sd,)" "expect $need"
echo 'rm -rf' > "$W/lockjaw.report"; rm -rf "$W/history"; T="$W" CATEGORY=a PN=b LOCKJAW_ENABLE=yes LOCKJAW_HISTORY="$W/history" bash -c '. portage/lockjaw.bashrc; lockjaw_remember'
is "... but only if it is a number" "$(ls "$W/history" 2>/dev/null)" ""
is "nothing left at the end" "$(ls "$D" | grep -vc real)" 0
echo "lockjaw.sh: $passed passed, $failed failed"; [[ $failed == 0 ]]
