#!/bin/bash
# Tests the Portage hooks with real `ebuild` runs, as a normal user, in a scratch
# configuration. /etc/portage is not used or changed. Takes a few seconds.
#
# portage-root.sh covers emerge as root with userpriv and Portage's sandboxes.
. "$(dirname "$0")/lib.sh"
[[ $EUID != 0 ]] || { echo "run this as a normal user"; exit 1; }
build_hemod || exit 1
W=$(mktemp -d /tmp/hemod-tests.XXXXXX) && SHM=$(mktemp -d /dev/shm/hemodtest-XXXXXX) || exit 1
stop() { # stop builds that are still running before deleting their files
	local pids; mapfile -t pids < <(cat "$W/pids" 2>/dev/null)
	if ((${#pids[@]})); then
		kill "${pids[@]}" 2>/dev/null
		for _ in {1..50}; do kill -0 "${pids[@]}" 2>/dev/null || break; sleep 0.1; done
	fi
	rm -rf "$W" "$SHM"
}
trap stop EXIT; trap 'exit 1' INT TERM HUP

echo "hook functions"
unit() { # unit CODE [USER_HOOKS]: runs code with the hooks loaded and Portage's helpers replaced
	HEMOD_ENABLE=yes HEMOD_SHM_ROOT=$U/shm T=$U/t HEMOD_ALLOWLIST=${ALLOW-$W/allow} HEMOD_VERIFIED=${VERIFIED-$W/verified} CATEGORY=cat PF=pkg-1.0-r1 ${group} ${limit} bash -c '
		register_die_hook() { :; }; ewarn() { echo "warn: $*"; }; einfo() { echo "info: $*"; }; die() { echo "die: $*"; exit 1; }
		eval "$3"; . "$1"; eval "$2"' _ "$ROOT/portage/bashrc" "$1" "${2-}" 2>&1
}
echo cat/pkg-1.0-r1 > "$W/allow"; mkdir -p "$W/verified/cat"; echo x > "$W/verified/cat/pkg-1.0-r1.txt"
fresh() { U=$(mktemp -d "$W/unit.XXXX"); mkdir "$U/shm" "$U/t"; }
fresh; unit 'hemod_setup; kill -9 $$' >/dev/null 2>&1; n=$(ls "$U/shm" | wc -l); unit 'hemod_setup; ls "$HEMOD_SHM_ROOT" | wc -l; hemod_cleanup' > "$U/out"
is "a killed build leaves a directory, and the next one removes it" "$n $(cat "$U/out") $(ls "$U/shm" | wc -l)" "1 1 0"
fresh; mkdir "$U/other" "$U/shm/hemod-m0-someoneelse" "$U/shm/hemod-unlocked"; touch "$U/other/keep"; ln -s "$U/other" "$U/shm/hemod-linkABCD"
unit 'hemod_setup; hemod_cleanup'; is "sweep removes unlocked directories, but no links or other names" "$(ls -m "$U/other") $(ls -m "$U/shm")" "keep hemod-linkABCD, hemod-m0-someoneelse"
fresh; mkfifo "$U/shm/hemod-pipeABCD"; is "a pipe in place of a directory can't hang the sweep" "$(limit="timeout 5" unit '_hemod_ours() { return 0; }; hemod_sweep; echo done')" "done" # as if swapped after the check
fresh; is "setup tries again if a sweep was faster than its lock" "$(unit 'mktemp() { local d=$(command mktemp "$@"); [[ -e $T/once ]] || { touch "$T/once"; rmdir "$d"; }; echo "$d"; }
	hemod_setup; ls "$HEMOD_SHM_ROOT" | wc -l; exec {x}<"$HEMOD_DIR/."; flock -n -x $x || echo locked')" $'1\nlocked'
fresh; is "... also if the sweep came just before the lock" "$(unit 'flock() { [[ -e $T/once || $1 != -n ]] || { touch "$T/once"; rmdir "$dir"; }; command flock "$@"; }
	hemod_setup; ls "$HEMOD_SHM_ROOT" | wc -l; [[ -d $HEMOD_DIR/. ]] && echo there')" $'1\nthere'
fresh; mkdir -p "$U/w/b"; touch "$U/w/b/build.ninja"; printf '#!/bin/bash\nfor i in {1..400}; do : > "$2/f$i" || exit; sleep 0.001; done; echo "1 of 1"\n' > "$U/plan"; chmod +x "$U/plan"
is "cleanup waits for a planner that is writing" "$(WORKDIR=$U/w HEMOD_PLAN=$U/plan unit 'hemod_setup; until [[ -e $HEMOD_DIR/f9 ]]; do :; done; hemod_cleanup; ls "$HEMOD_SHM_ROOT" | wc -l')" $'info: hemod: 1 of 1\n0'
fresh; mkdir "$U/t/hemod"; out=$(unit 'hemod_setup; echo "dir=[$HEMOD_DIR]"'); is "a directory in place of the link: goes on without hemod" "$(tail -1 <<<"$out") $(ls "$U/shm" "$U/t/hemod" | grep -c hemod-........$)" "dir=[] 0"
fresh; mkdir "$U/other"; ln -s "$U/other" "$U/t/hemod-headers"; is "a link in place of hemod-headers: goes on without hemod" "$(unit 'hemod_setup; echo "dir=[$HEMOD_DIR]"' | tail -1) $(ls "$U/shm" | wc -l)" "dir=[] 0"
for d in "$W/hemod-elsewher" shm/precious shm/hemod-toolongname; do # outside the root, and two wrong names
	fresh; [[ $d == /* ]] || d=$U/$d; mkdir "$d"; touch "$d/keep"; ln -s "$d" "$U/t/hemod"; out=$(unit hemod_cleanup)
	is "cleanup won't delete a directory that isn't ours: ${d##*/}" "$(ls "$d") ${out%%:*}" "keep warn"
done
fresh; rmdir "$U/shm"; has "no /dev/shm: warns and goes on" "$(unit 'hemod_setup; echo "dir=[$HEMOD_DIR]"')" "dir=[]"
fresh; is "running setup twice leaves one directory" "$(unit 'hemod_setup; hemod_setup; ls "$HEMOD_SHM_ROOT" | wc -l')" 1
# Portage passes a stop signal on, so a phase often gets it twice within milliseconds.
twice() { # prints how many directories are left
	local p; fresh
	group=setsid unit 'hemod_setup; echo $$ > "$T/pid"; while :; do sleep 0.05; done' >/dev/null &
	until [[ -s $U/t/pid ]]; do sleep 0.01; done; p=$(cat "$U/t/pid")
	kill -TERM -- "-$p"; sleep 0.001; kill -TERM -- "-$p"; wait; ls "$U/shm" | wc -l
}
is "a second stop signal doesn't interrupt the cleanup" "$(for _ in {1..10}; do twice 2>/dev/null & done | sort | uniq -c | tr -s ' ')" " 10 0"
fresh; is "a trap that was already there is kept" "$(unit 'trap "echo theirs" EXIT; hemod_setup')" theirs
fresh; is "a user's hook runs first, so it can set the compiler" "$(HEMOD_REAL_CXX=missing PATH=$BIN:$PATH unit pre_src_configure 'pre_src_configure() { HEMOD_REAL_CXX=clang++; }')" ""
fresh; is "a user's hook that only mentions hemod is still wrapped" "$(unit 'pre_src_compile; ls "$HEMOD_SHM_ROOT" | wc -l' 'pre_src_compile() { echo "before hemod_setup"; }')" $'before hemod_setup\n1'
fresh; is "a user's hook may call hemod itself" "$(unit 'pre_src_compile; ls "$HEMOD_SHM_ROOT" | wc -l; [[ -d $HEMOD_DIR ]] && echo set' 'pre_src_compile() { hemod_setup; }')" $'1\nset'
has "a compiler value with options is caught early" "$(HEMOD_REAL_CXX='clang++ -m32' unit 'type() { [[ $2 != *" "* ]]; }; hemod_check')" 'die: hemod is enabled for this package, but "clang++ -m32"'

echo "allowlist"
allowed() { # allowed NAME YES|NO LIST: does this list give the package a directory?
	fresh; printf "$3" > "$U/allow"; [[ $1 != unreadable* ]] || chmod 000 "$U/allow"
	is "$1: $2" "$(ALLOW=$U/allow unit 'hemod_setup; [[ -d $HEMOD_DIR ]] && echo yes || echo "no dir=[$HEMOD_DIR] $(ls "$HEMOD_SHM_ROOT" | wc -l)"' | tail -1)" "$([[ $2 == yes ]] && echo yes || echo "no dir=[] 0")"
}
allowed "the exact version" yes '# comment\n\ncat/other-1\n  cat/pkg-1.0-r1\t# compared\n'
allowed "the last line without a line break" yes 'cat/other-1\ncat/pkg-1.0-r1'
allowed "Windows line ends" yes 'cat/other-1\r\ncat/pkg-1.0-r1\r\n'
allowed "an empty list" no ''
allowed "unreadable list" no 'cat/pkg-1.0-r1\n'
for l in 'cat/pkg' 'cat/pkg-1.0' 'cat/pkg-1.0-r10' 'cat/pkg-1.0-r1x' 'pkg-1.0-r1' 'cat/*' '*/*' '*' 'cat/pkg-1?0-r1' '>=cat/pkg-1.0-r1' '#cat/pkg-1.0-r1' '# cat/pkg-1.0-r1' 'other/pkg-1.0-r1' 'cat/pkg-1.0-r1:0'; do
	allowed "only \"$l\"" no "$l\n"
done
fresh; is "no list: no precompiled headers, and it says so" "$(ALLOW= unit 'hemod_setup; echo "dir=[$HEMOD_DIR]"')" $'info: hemod: no precompiled headers, because cat/pkg-1.0-r1 isn\'t in an allowlist\ndir=[]'
fresh; echo cat/pkg-1.0-r1 > "$U/allow"; chmod 000 "$U/allow"; has "a list that can't be read: says so" "$(ALLOW=$U/allow unit hemod_setup)" "warn: hemod: no precompiled headers, because user $(id -un) can't read $U/allow"
fresh; mkdir "$U/t/hemod-headers"; touch "$U/t/hemod-headers/k.h"; has "taken off the list after an attempt: warns about its objects" "$(ALLOW= unit hemod_setup)" "warn: hemod: an earlier attempt already compiled files with them."
fresh; mkdir "$U/t/hemod-headers"; touch "$U/t/hemod-headers/k.probe.h"; no "... but not if that attempt had no precompiled header" grep -q "earlier attempt" <<<"$(ALLOW= unit hemod_setup)"
fresh; is "a list that is a directory or missing" "$(for a in "$U" "$U/none"; do ALLOW=$a unit 'hemod_setup; echo "dir=[$HEMOD_DIR]"' | tail -1; done)" $'dir=[]\ndir=[]'
is "hemod.conf names a list that isn't there by default" "$(sed -n 's/^HEMOD_ALLOWLIST=//p' "$ROOT/portage/env/hemod.conf")" '"/etc/portage/hemod.allow"'

is "hemod.conf names a folder for records that isn't there by default" "$(sed -n 's/^HEMOD_VERIFIED=//p' "$ROOT/portage/env/hemod.conf")" '"/etc/portage/hemod.verified"'

echo "records"
planner() { fresh; mkdir -p "$U/w/b" "$U/v/cat"; touch "$U/w/b/build.ninja"; printf '#!/bin/bash\ntouch "$2/started"; echo "0 of 1, stale"; echo "  stale: a  *  b"; echo "  stale: c"; echo "  not: 1, x"\n' > "$U/plan"; chmod +x "$U/plan"; }
p() { WORKDIR=$U/w HEMOD_PLAN=$U/plan unit 'hemod_setup; hemod_cleanup'; }
for v in "" "$W/none" "$W/verified/cat"; do planner; out=$(VERIFIED=$v p); is "no record in \"${v##*/}\": the planner doesn't start, and there is a warning" "$(grep -c "^warn: hemod: no precompiled headers, because there is no record of cat/pkg-1.0-r1" <<<"$out") $(ls "$U/shm" "$U/t" | grep -c log)" "1 0"; done
planner; echo x > "$U/v/cat/pkg-1.0-r1.txt"; chmod 000 "$U/v/cat/pkg-1.0-r1.txt"; has "a record that can't be read" "$(VERIFIED=$U/v p)" "that user $(id -un) can read"
planner; is "a stale record: warns, with each reason as it is" "$(p)" "info: hemod: 0 of 1, stale
warn: hemod: the record of cat/pkg-1.0-r1 is stale, so it was built without precompiled headers:
warn: hemod:   a  *  b
warn: hemod:   c
warn: hemod: compare the package with hemod's tests/compare-package.sh --record, and copy the new record there."
planner; printf '#!/bin/bash\necho "crash: SIGILL"; kill -ILL $$\n' > "$U/plan"; is "a planner that this processor can't run: the build goes on, and warns why" "$(p) $(ls "$U/shm" | wc -l)" "warn: hemod: the planner failed, so there were no precompiled headers: crash: SIGILL 0"
planner; printf '#!/bin/bash\nkill -KILL $$\n' > "$U/plan"; is "a planner that is killed before it says anything: warns too" "$(p) $(ls "$U/shm" | wc -l)" "warn: hemod: the planner failed, so there were no precompiled headers: it left no message 0"
planner; mkdir "$U/t/hemod-headers"; touch "$U/t/hemod-headers/k.h"; is "stale or without a record after an attempt that had one: warns about its objects" "$(p | grep -c "earlier attempt")$(VERIFIED= p | grep -c "earlier attempt")" 11
s=$(printf '%064d' 1) t=$(printf '%064d' 2)
# what a compile read, as hemocc++ writes it, and what the hook says about it
changed() { planner; printf '#!/bin/bash\nprintf "../a.cpp\\n%s" > "$2/changed"; echo "6 of 6"\n' "$1" > "$U/plan"; mkdir -p "$U/v/cat"; printf "x\nlock       2\nfile       $s /usr/in.h\nread       $s /usr/a b.h\nread       $s WORK/a.cpp\nmade       $s WORK/b/x.moc\nend        4\n" > "$U/v/cat/pkg-1.0-r1.txt"; VERIFIED=$U/v p | sed -n 's/^warn: hemod:   //p'; }
is "a compile that read something else: says what" "$(changed "$s WORK/a.cpp\\n$t WORK/b/x.moc\\n- /usr/a b.h\\n- /usr/new.h\\n$t WORK/new.h\\n")" $'WORK/b/x.moc changed\n/usr/new.h wasn\'t read then\nWORK/new.h wasn\'t read then'
is "... also if it only read fewer files" "$(changed "$s WORK/a.cpp\\n")" "other files of those in the record"
changed "" > "$W/none.out"; is "... or if hemod couldn't tell what it read" "$(changed "")" "a file that hemod can't find again, or that is behind a linked directory and \"..\""
is "... and which compile, and that the package has to be compared again" "$(VERIFIED=$U/v p | grep -c "^warn: hemod: \.\./a.cpp read something else than when cat/pkg-1.0-r1 was compared\|^warn: hemod: compare the package with") $(head -1 "$U/t/hemod-changed.log")" "2 ../a.cpp"

echo "other computers"
for f in distcc distcc-pump icecream; do planner; is "FEATURES has $f: no PCH, and it says so" "$(FEATURES="ccache $f sandbox" p) $(find "$U/shm" "$U/t" -name "hemod*" | wc -l)" "warn: hemod: no precompiled headers, because $f can compile on other computers, and those don't have them 0"; done
for f in distcc icecc; do planner; mkdir "$U/bin"; printf '#!/bin/bash\n' > "$U/bin/$f"; chmod +x "$U/bin/$f"; ln -s $f "$U/bin/clang++"; has "$f in front of the compiler in PATH: the same" "$(PATH=$U/bin:$PATH p)" "because $f can compile on other computers"; done
planner; mkdir "$U"/{bin,bin2}; for f in ccache distcc; do printf '#!/bin/bash\n' > "$U/bin/$f"; done; chmod +x "$U"/bin/*; ln -s ../bin/distcc "$U/bin2/clang++"; ln -s ccache "$U/bin/clang++"
has "distcc behind ccache: the same" "$(PATH=$U/bin:$U/bin2:$PATH p)" "because distcc can compile on other computers"
rm "$U/bin/clang++"; mkdir "$U/bin3"; printf '#!/bin/bash\n' > "$U/bin3/clang++"; chmod +x "$U/bin3/clang++"; planner; no "distcc behind the compiler that is used: no such message" grep -q "other computers" <<<"$(PATH=$U/bin3:$U/bin2:$PATH p)"
planner; no "neither of them: no such message" grep -q "other computers" <<<"$(FEATURES="ccache nodistcc" p)"

echo "ebuild runs"
scratch_portage
# e NAME PACKAGE PHASES...: run one build with its own work directory
e() {
	local n=$1 p=$2; shift 2; mkdir -p "$W/$n" "$SHM/${share:-$n}"
	PORTAGE_CONFIGROOT=$C PORTAGE_TMPDIR=$W/$n HEMOD_SHM_ROOT=$SHM/${share:-$n} PORTAGE_USERNAME=$(id -un) PORTAGE_GRPNAME=$(id -gn) \
	FEATURES="-ccache -buildpkg -userpriv -usersandbox -network-sandbox -ipc-sandbox -pid-sandbox -userfetch -xattr" \
		timeout 60 ebuild "$O/test-hemod/$p/$p-${ver:-1}.ebuild" "$@" > "$W/$n/log" 2>&1 &
	echo $! >> "$W/pids"; wait $!; echo $? > "$W/$n/rc"
}
t() { echo "$W/$1/portage/test-hemod/${2:-on}-1/temp"; }
started() { for _ in {1..300}; do [[ -e $(t "$1")/started ]] && return; sleep 0.1; done; return 1; }
left() { ls "$SHM/$1" | wc -l; }
e warm on clean # fill Portage's metadata cache once, so the parallel runs don't race for it
e ok on clean install & e off off clean install & e own own clean install &
e nin nin clean install & ver=2 e unlisted nin clean install & HEMODTEST=slowplan e slowplan nin clean install & HEMODTEST=badplan e badplan nin clean install & HEMODTEST=badpch e badpch nin clean install &
mkdir -p "$W/v/test-hemod"; sed 's/ -O2 / -O3 /' "$C/verified/test-hemod/nin-1.txt" > "$W/v/test-hemod/nin-1.txt"
HEMOD_VERIFIED=$W/v e stale nin clean install & HEMOD_VERIFIED=$W/v/none e norecord nin clean install & HEMODTEST=patched e patched nin clean install &
HEMODTEST=slowplan-early e early nin clean compile &
HEMODTEST=die e die on clean compile & HEMODTEST=subshell e subshell on clean compile & HEMODTEST=emake e emake on clean compile &
HEMOD_REAL_CXX=missing-compiler e missing on clean compile &
( HEMODTEST=wait e term on clean compile & started term; kill -TERM "$(cat "$(t term)/pid")"; wait ) &
( HEMODTEST=wait e kill on clean compile & started kill; kill -KILL "$(cat "$(t kill)/pid")"; wait ) &
( # everything killed at once, as in a crash; then a second build in the same place
	export -f e; export W SHM C O; HEMODTEST=wait setsid bash -c 'echo $$ > "$W/crash.sid"; e crash on clean compile' & started crash
	pkill -KILL -s "$(cat "$W/crash.sid")"; wait; left crash > "$W/crash.left"; share=crash e aftercrash on clean compile ) 2>/dev/null &
( # everything told to stop, as in a normal shutdown
	export -f e; export W SHM C O; HEMODTEST=wait setsid bash -c 'echo $$ > "$W/stop.sid"; e stop on clean compile' & started stop
	pkill -TERM -s "$(cat "$W/stop.sid")"; wait; for _ in {1..30}; do [[ $(left stop) == 0 ]] && break; sleep 0.1; done; left stop > "$W/stop.left" ) 2>/dev/null &
( # two builds at once, sharing /dev/shm
	share=two; HEMODTEST=wait e first on clean compile & started first; a=$(cat "$(t first)/target")
	share=two e second on clean compile; [[ -d $a ]] && echo alive > "$W/two.first"; echo "$a $(cat "$(t second)/target")" > "$W/two.dirs"
	left two > "$W/two.during"; touch "$(t first)/go"; wait ) &
wait
log() { cat "$W/$1/log"; }; rc() { cat "$W/$1/rc"; }
is "normal build: succeeds" "$(rc ok)" 0
has "normal build: ebuilds see Clang" "$(log ok)" "type=clang"
has "normal build: HEMOD_DIR reaches src_compile" "$(log ok)" "dir=[$(t ok)/hemod] target=[$SHM/ok/hemod-"
has "normal build: gone in src_install, headers still there" "$(log ok)" "install dir=[] headers=yes"
is "normal build: nothing left in /dev/shm" "$(left ok)" 0
is "package without hemod: succeeds" "$(rc off)" 0
has "package without hemod: untouched" "$(log off)" "dir=[] target=[]"
has "a user's own hooks still run, with hemod" "$(log ok | grep user | tr '\n' ' ')" "user pre configure user post compile"
has "a user's own hooks still run, without hemod" "$(log off | grep user | tr '\n' ' ')" "user pre configure user post compile"
is "a package file that replaces our cleanup: nothing left in /dev/shm" "$(rc own) $(left own)" "0 0"
has "a package file that replaces our cleanup: no stale HEMOD_DIR later" "$(log own)" "install dir=[]"
is "everything told to stop: nothing left in /dev/shm" "$(cat "$W/stop.left")" 0
has "package without hemod: keeps its compiler" "$(log off)" "type=other"
for n in die subshell emake term kill; do
	yes "build ended by $n: fails" test "$(rc $n)" != 0
	is "build ended by $n: nothing left in /dev/shm" "$(left $n)" 0
	yes "build ended by $n: had a directory" test -s "$(t $n)/target"
done
yes "missing compiler: fails" test "$(rc missing)" != 0
has "missing compiler: says so during configure" "$(log missing)" 'hemod is enabled for this package, but "missing-compiler" can'\''t be found'
no "missing compiler: never reaches src_compile" test -e "$(t missing)/started"
is "crash: a directory is left, and the next build removes it" "$(cat "$W/crash.left") $(rc aftercrash) $(left crash)" "1 0 0"
is "two builds at once: both succeed" "$(rc first) $(rc second)" "0 0"
read -r a b < "$W/two.dirs"; yes "two builds at once: separate directories" test "$a" != "$b"
is "two builds at once: the second leaves the first alone" "$(cat "$W/two.first" 2>/dev/null) $(cat "$W/two.during")" "alive 1"
is "two builds at once: nothing left in /dev/shm" "$(left two)" 0

echo "with the planner"
objects() { (cd "$W/$1/portage/test-hemod/nin-1/image/usr/share/hemodtest" && sha256sum *.o); }
is "Ninja package: succeeds" "$(rc nin)" 0
has "Ninja package: has an index and a PCH" "$(log nin)" "after: KEY.pch KEY.pch.d index planning"
has "Ninja package: says how it went" "$(log nin)" "hemod: 6 of 6 C++ compiles can use a PCH"
has "Ninja package: src_install compiles nothing again" "$(log nin | tail -30)" "ninja: no work to do."
has "Ninja package: the planner is not a child of the build's shell" "$(log nin)" "children=[]"
for n in slowplan badplan badpch; do is "$n: succeeds, with the same objects" "$(rc $n) $(objects $n | diff <(objects nin) - | wc -l)" "0 0"; done
is "a version that isn't in the allowlist: builds with the same objects" "$(rc unlisted) $(cd "$W/unlisted/portage/test-hemod/nin-2/image/usr/share/hemodtest" && sha256sum *.o | diff <(objects nin) - | wc -l)" "0 0"
has "... says that it gets no PCH" "$(log unlisted)" "hemod: no precompiled headers, because test-hemod/nin-2 isn't in "
is "... and never starts the planner" "$(ls "$W/unlisted/portage/test-hemod/nin-2/temp" | grep -c hemod) $(left unlisted)" "0 0"
is "a stale record, or none: builds with the same objects" "$(for n in stale norecord; do rc $n; objects $n | diff <(objects nin) - | wc -l; left $n; done | tr '\n' ' ')" "0 0 0 0 0 0 "
has "a stale record: says why" "$(log stale)" "hemod:   other flags (new: -O2; gone: -O3)"
has "... and that it should be checked again" "$(log stale)" "tests/compare-package.sh --record"
has "no record: says so" "$(log norecord)" "because there is no record of test-hemod/nin-1 in $W/v/none"
has "a user's patch: no PCH, because that source was never compared" "$(rc patched) $(log patched)" "hemod:   WORK/a.cpp changed"
for n in stale norecord patched; do has "$n: nothing but the lock was ever in /dev/shm" "$(log $n)" "after: $([[ $n == norecord ]] || echo planning)"; no "$n: no PCH" grep -q "after:.*pch" "$W/$n/log"; done
is "... and nothing is left there" "$(left patched)" 0
has "a slow planner: the compiles wait for it" "$(log slowplan)" "after: KEY.pch KEY.pch.d index planning"
has "a planner that fails: says so" "$(log badplan)" "hemod: the planner failed, so there were no precompiled headers: hemod-plan: on purpose"
has "PCHs that don't work: says so" "$(log badpch)" "hemod: 6 compiles failed with a PCH, and were repeated without it."
is "PCHs that don't work: each is listed with its error" "$(grep -c "error: " "$(t badpch nin)/hemod-failed.log")" 6
is "a build that ends while the planner runs: fails" "$(rc early)" 1
sleep 0.2; for n in nin slowplan badplan badpch early; do is "$n: nothing left in /dev/shm" "$(left $n)" 0; done
has "no planner: says so" "$(fresh; mkdir -p "$U/w/b"; touch "$U/w/b/build.ninja"; WORKDIR=$U/w HEMOD_PLAN=no-planner unit 'hemod_setup; echo "dir=[${HEMOD_DIR##*/}]"' | tr '\n' ' ')" 'warn: hemod: "no-planner" can'\''t be found, building without it dir=[hemod]'
jobs_of() { fresh; mkdir -p "$U/w/b" "$U/w/c d"; touch "$U/w/b/build.ninja" "$U/w/c d/build.ninja"; printf '#!/bin/bash\necho "${@:7}"\n' > "$U/plan"; chmod +x "$U/plan"
	MAKEOPTS=$1 WORKDIR=$U/w HEMOD_PLAN=$U/plan unit 'einfo() { :; }; ewarn() { :; }; hemod_setup; hemod_cleanup'; sed "s#$U/w#W#g" "$U/t/hemod-plan.log"; }
has "every build directory is planned" "$(jobs_of -j3)" "--build-dir W/c d"
for m in "-j3" "-l9 -j 3" "--jobs=3" "--jobs 3 -k"; do has "MAKEOPTS=\"$m\"" "$(jobs_of "$m")" "--jobs 3"; done
has "MAKEOPTS without a number" "$(jobs_of "-j")" "--jobs $(nproc)"
[[ $failed == 0 ]] || { mkdir -p "${HEMOD_TEST_LOGS:-/tmp/hemod-test-logs}"; for l in "$W"/*/log; do cp "$l" "${HEMOD_TEST_LOGS:-/tmp/hemod-test-logs}/$(basename "$(dirname "$l")").log"; done; echo "logs: ${HEMOD_TEST_LOGS:-/tmp/hemod-test-logs}"; }
finish
