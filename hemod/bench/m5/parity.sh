#!/bin/bash
# Compares hemod-plan in Rust with the one in Blood on real packages: each package is only
# configured, not built, and both make a plan and a record for it. Then each has to accept
# the other's record. Runs as a normal user in scratch directories. Nothing is installed.
#
#     parity.sh OUT FILE.ebuild...      ATONCE packages at a time, 6 by default
#
# Adds one line for each package to OUT/parity.tsv, and keeps what differs in OUT/PACKAGE.
# Times are only rough, because several packages run at once.
if [[ $1 != --one ]]; then
	out=$1; shift; mkdir -p "$out"
	. "$(dirname "$0")/../../tests/lib.sh"
	build_hemod && HEMOD_PLANNER=blood bash -c '. "$1"; build_hemod' - "$ROOT/tests/lib.sh" || exit 1
	[[ -e $out/parity.tsv ]] || printf 'package\tresult\tcompiles\tplanned\tPCHs\tBlood ms\tRust ms\tBlood ms with a record\tRust ms with a record\n' > "$out/parity.tsv"
	printf '%s\0' "$@" | xargs -0 -n1 -P"${ATONCE:-6}" "$0" --one "$out"
	exit
fi
. "$(dirname "$0")/../../tests/lib.sh"
out=$2 E=$3 JOBS=${JOBS:-8}
W=$(mktemp -d /tmp/hemod-parity.XXXXXX) || exit 1
trap 'chmod -R u+w "$W" 2>/dev/null; rm -rf "$(readlink "$W/shm")" "$W"' EXIT
package_config; mkdir "$W/tmp"
B=$W/tmp/portage/$CAT/$PF
! grep -qP "^\Q$CAT/$PF\E\t" "$out/parity.tsv" || exit 0
line() { (IFS=$'\t'; echo "$CAT/$PF	$*") >> "$out/parity.tsv"; }
with hemod clean configure > "$W/log" 2>&1 || { cp "$W/log" "$out/${CAT}_$PF.log"; line "configure failed"; exit 0; }
args=(--work "$B/work" -j "$JOBS"); while IFS= read -r d; do
	args+=(--build-dir "$d")
	# What the compiles would have read, as if they had no headers.
	echo "build-dir $d"; (cd "$d" && ninja -t compdb 2>/dev/null) | python3 -c '
import json, sys
for e in json.load(sys.stdin):
    print(e["output"] + ": #deps 2, deps mtime 1 (VALID)\n    " + e["file"] + "\n    /usr/include/stdc-predef.h\n")' 2>/dev/null
done < <(find "$B/work" -name build.ninja -type f -printf '%h\n' | sort) > "$W/deps"
# The loop's output goes to the file, but it runs in this shell, so args has all directories.
[[ ${#args[@]} -gt 4 ]] || { line "no Ninja"; exit 0; }
export HEMOD_REAL_CXX=clang++
declare -A tool=([blood]=$ROOT/planner-blood/build/hemod-plan [rust]=$ROOT/rust/build/hemod-plan) ms
shm=$(readlink "$SHM")
# run NAME PLANNER OPTIONS: leaves what it printed and the index in $W/NAME
run() {
	mkdir -p "$W/$1" "$W/headers" "$shm/pch"
	"${tool[$2]}" --dir "$shm/pch" --headers "$W/headers" "${args[@]}" "${@:3}" > "$W/$1/out" 2>&1; echo "status $?" >> "$W/$1/out"
	ms[$1]=$(sed -n '1s/.*[ (]\([0-9]*\) ms)$/\1/p' "$W/$1/out"); sed -i '1s/[0-9]* ms)$/N ms)/' "$W/$1/out"
	cp "$shm/pch/index" "$W/$1/" 2>/dev/null; (cd "$W/headers" && head -n99 -- *.h > "$W/$1/headers" 2>/dev/null); ls "$shm/pch" > "$W/$1/files"
	(cd "$shm/pch" && cat -- *.d > "$W/$1/lists" 2>/dev/null); rm -rf "$shm/pch" "$W/headers"
}
for p in blood rust; do run $p $p --write-record "$W/$p.txt" --deps "$W/deps" --built "$B/work"; [[ ! -e $W/$p.txt ]] || mv "$W/$p.txt" "$W/$p/record"; done
result=same; diff -r "$W/blood" "$W/rust" > "$W/diff" || result=DIFFERENT
if [[ -e $W/blood/record && -e $W/rust/record ]]; then
	run blood-checks blood --pchs 32 --record "$W/rust/record"; run rust-checks rust --pchs 32 --record "$W/blood/record" # as many as for writing one
	diff -r "$W/blood-checks" "$W/rust-checks" >> "$W/diff" || result=DIFFERENT
	cmp -s "$W/blood/index" "$W/rust-checks/index" || [[ ! -e $W/blood/index && ! -e $W/rust-checks/index ]] || { echo "another index with a record" >> "$W/diff"; result=DIFFERENT; }
fi
[[ $result == same ]] || { mkdir -p "$out/${CAT}_$PF"; cp -r "$W/diff" "$W/blood" "$W/rust" "$W"/*-checks "$out/${CAT}_$PF/" 2>/dev/null; }
# "85 of 92 C++ compiles can use a PCH (PCHs: 1, 60 MB, 1700 ms)"
read -r planned _ compiles _ _ _ _ _ _ _ pchs _ < <(head -1 "$W/rust/out" | tr -d ',')
line "$result" "$compiles" "$planned" "$pchs" "${ms[blood]}" "${ms[rust]}" "${ms[blood-checks]}" "${ms[rust-checks]}"
