#!/bin/bash
# Times the compile phase of packages, with and without the tools. Runs as a normal user in a
# scratch directory. Nothing is installed, and /etc/portage is only read.
#
#     tests/benchmark.sh each FILE.ebuild...       one package after the other
#     tests/benchmark.sh together FILE.ebuild...   all of them at once
#
# WAYS     how to build: "plain hemod alloy lockjaw", or "plain lockjaw suite" for together.
#          plain is Clang alone, and suite is lockjaw and alloy
# RECORDS  a directory with records for this computer, as alloy/CATEGORY/PACKAGE-VERSION.txt
#          and hemod/CATEGORY/PACKAGE-VERSION.txt. Without one, that way is left out
# RUNS     how often, 1 if not set. Every second run goes through the ways backwards
# JOBS     for MAKEOPTS: a number, which can have more behind it, as in JOBS="8 -l10"
# LIMIT    so many MB of memory for everything, and no swap
# PAUSE    seconds to wait before each build, so that a laptop can cool down
. "$(dirname "$0")/lib.sh"
what=$1; shift
[[ $what == each || $what == together ]] && [[ -f $1 && $EUID != 0 ]] || { echo "usage (as a normal user): benchmark.sh each|together FILE.ebuild..."; exit 1; }
if [[ $LIMIT && ! $LIMITED ]]; then
	LIMITED=1 exec systemd-run --user --quiet --scope -p MemoryMax=${LIMIT}M -p MemorySwapMax=0 -p OOMPolicy=continue "$0" $what "$@"
fi
make -s -C "$ROOT" || exit 1
TOP=$(mktemp -d /var/tmp/oxide-benchmark.XXXXXX) || exit 1; export HEMOD_SHM_ROOT LOCKJAW_SHM_ROOT; HEMOD_SHM_ROOT=$(mktemp -d /dev/shm/oxide-benchmark.XXXXXX) || exit 1
LOCKJAW_SHM_ROOT=$HEMOD_SHM_ROOT; trap 'rm -rf --one-file-system "$TOP" "$HEMOD_SHM_ROOT"' EXIT
setup() { # EBUILD: a directory for the package, with each way of building
	W=$TOP/$(basename "$1" .ebuild); mkdir "$W"; package_config "$(readlink -f "$1")"; local env=$C/etc/portage/env h=$ROOT/hemod lock
	echo "source '$h/portage/bashrc'" >> "$C/etc/portage/bashrc"
	sed "s#=\"hemocc#=\"$h/rust/build/hemocc#; s#=\"hemod-plan#=\"$h/rust/build/hemod-plan#; s#^\(HEMOD_ALLOWLIST\)=.*#\1=\"$C/allow\"#; s#^\(HEMOD_VERIFIED\)=.*#\1=\"$C/hemod\"#" "$h/portage/env/hemod.conf" > "$env/hemod-test.conf"
	printf -v lock 'LOCKJAW_ENABLE="yes"\nLOCKJAW="%s"\nLOCKJAW_HISTORY="%s"\n' "$BIN/lockjaw" "$W/history"
	{ cat "$env/plain-test.conf"; echo "$lock"; } > "$env/lockjaw-test.conf"; { cat "$env/alloy-test.conf"; echo "$lock"; } > "$env/suite-test.conf"
	echo 'LOCKJAW_ENABLE=""' | tee -a "$env/plain-test.conf" "$env/alloy-test.conf" >> "$env/hemod-test.conf"
	mkdir -p "$C/hemod/$CAT"; cp "$RECORDS/hemod/$CAT/$PF.txt" "$C/hemod/$CAT/" 2>/dev/null; cp "$RECORDS/alloy/$CAT/$PF.txt" "$C/verified/$CAT/" 2>/dev/null
	declare -p W E PF CAT C PE B | sed 's/^declare --/declare -g/' > "$W/vars"
}
can() { # WAY: is there what it needs?
	case $1 in hemod) [[ -f $C/hemod/$CAT/$PF.txt ]];; alloy | suite) [[ -f $C/verified/$CAT/$PF.txt ]];; esac
}
said() { # LOG: what the tools did, without colours
	sed 's/\x1b\[[0-9;]*m//g' "$1" | grep -E '^ \* (alloy|hemod|lockjaw): ' | cut -c4-160 | sort -u | paste -sd';'
}
tenths() { echo $(((${2/./} - ${1/./}) / 100000)); }
show() { printf '%d.%d s' $(($1 / 10)) $(($1 % 10)); }
free() { awk '/^MemAvailable/ { print int($2 / 1024) }' /proc/meminfo; }
for e; do (setup "$e") || exit 1; done
packages=("${@##*/}"); packages=("${packages[@]%.ebuild}")

each() { # PACKAGE WAY RUN
	. "$TOP/$1/vars"; can $2 || return 0
	local s t log=$W/$2.log
	with $2 clean configure > "$log" 2>&1 || { echo "$1 $2: doesn't configure"; tail -n 5 "$log"; return 1; }
	sleep ${PAUSE:-0}; s=$EPOCHREALTIME; with $2 compile >> "$log" 2>&1 || { echo "$1 $2: doesn't compile"; tail -n 5 "$log"; return 1; }
	t=$(tenths $s $EPOCHREALTIME)
	with $2 install >> "$log" 2>&1 # hemod keeps its headers until then
	echo "$1, $2, run $3: $(show $t)   $(said "$log")"
}
together() { # WAY RUN
	local p s t pids=() failed=0 killed least peak start
	for p in "${packages[@]}"; do (. "$TOP/$p/vars"; can $1 || { echo "$p: no record"; exit 1; }; with $1 clean configure > "$W/$1.log" 2>&1) || return 1; done
	sleep ${PAUSE:-0}; start=$(free); (while sleep 0.5; do free; done > "$TOP/free") & local watch=$!
	s=$EPOCHREALTIME
	for p in "${packages[@]}"; do (. "$TOP/$p/vars"; with $1 compile >> "$W/$1.log" 2>&1) & pids+=($!); done
	for p in "${pids[@]}"; do wait $p || failed=$((failed + 1)); done
	t=$(tenths $s $EPOCHREALTIME); kill $watch; least=$(sort -n "$TOP/free" | head -n 1); killed=$(cat "$TOP"/*/$1.log | grep -ciE 'command: killed|signal 9|^killed')
	echo "${#packages[@]} at once, $1, run $2: $(show $t), $failed failed, $killed compiles killed, $((start - least)) MB of memory used at most"
	for p in "${packages[@]}"; do echo "    $p: $(said "$TOP/$p/$1.log")"; done
}
ways=(${WAYS:-$([[ $what == each ]] && echo plain hemod alloy lockjaw || echo plain lockjaw suite)})
echo "$(sed -n 's/^model name[^:]*: //p' /proc/cpuinfo | head -n 1), $(nproc) threads, -j${JOBS:-$(nproc)}${LIMIT:+, $LIMIT MB of memory}, $(clang++ --version | head -n 1)"
for ((run = 1; run <= ${RUNS:-1}; run++)); do
	order=(${ways[@]}); ((run % 2)) || order=($(printf '%s\n' "${ways[@]}" | tac))
	if [[ $what == together ]]; then for w in "${order[@]}"; do together $w $run; done; continue; fi
	for p in "${packages[@]}"; do for w in "${order[@]}"; do each $p $w $run; done; done
done
