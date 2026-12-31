#!/bin/bash
# Times a package's compile and install phases together, one build at a time, in turns.
# Runs as a normal user in a scratch directory.
#
#     bench.sh [-v "VARIANT..."] [-r ROUNDS] [-o RESULTS.tsv] [-p RUNS] FILE.ebuild
#
# Variants, by default "clang hemod":
#   gcc    GCC without precompiled headers, as Gentoo builds packages
#   clang  Clang without precompiled headers
#   hemod  Clang with hemod
#   hemod-pN  the same, but with up to N PCHs, however many jobs there are
#   own    Clang with the package's own precompiled headers, which Gentoo turns off (CMake)
# JOBS sets the number of jobs, 32 by default. DIR is where the builds happen, /tmp by
# default. With bench/m5/limited.sh in front, it all runs on fewer cores with less memory.
# Then the defaults are one job per thread, and /var/tmp, because /tmp is often in RAM, and
# would count as memory that the build needs.
#
# -p also runs the planner that often on its own, and shows how long each of its steps
# takes, and what it needs itself compared with Clang. With -o, into RESULTS.planner.tsv.
# With -v "" it only does that, right after the configure phase and without a record.
#
# The time starts before hemod's hook for pre_src_compile and stops after src_install,
# so everything hemod adds to a build counts. The first round doesn't count, because it
# fills the disk cache. With -r 0 it is the only one, and does.
. "$(dirname "$0")/../../tests/lib.sh"
variants="clang hemod" ROUNDS=5 out= runs=0
while getopts v:r:o:p: o; do case $o in v) variants=$OPTARG ;; r) ROUNDS=$OPTARG ;; o) out=$OPTARG ;; p) runs=$OPTARG ;; *) exit 1 ;; esac; done
shift $((OPTIND - 1))
E=$1 JOBS=${JOBS:-$([[ $LIMITED ]] && nproc || echo 32)} DIR=${DIR:-$([[ $LIMITED ]] && echo /var/tmp || echo /tmp)}
[[ " $variants " != *" hemod "* || " ${variants%%hemod*}" == *" clang "* ]] || { echo "hemod needs clang before it, for its record"; exit 1; }
[[ -f $E && $EUID != 0 ]] || { echo "usage (as a normal user): bench.sh [-v VARIANTS] [-r ROUNDS] [-o RESULTS.tsv] [-p RUNS] FILE.ebuild"; exit 1; }
build_hemod || exit 1
W=$(mktemp -d "$DIR/hemod-bench.XXXXXX") || exit 1
trap '[[ ! $watcher ]] || kill "$watcher" 2>/dev/null; chmod -R u+w "$W" 2>/dev/null; rm -rf "$(readlink "$W/shm")" "$W"' EXIT
package_config; mkdir "$W/tmp"
printf 'CC="gcc"\nCXX="g++"\nHEMOD_ENABLE=""\n' > "$C/etc/portage/env/gcc-test.conf"
printf 'CC="clang"\nCXX="clang++"\nHEMOD_ENABLE=""\nMYCMAKEARGS="-DCMAKE_DISABLE_PRECOMPILE_HEADERS=OFF -DENABLE_PCH=ON"\n' > "$C/etc/portage/env/own-test.conf"
for v in $variants; do [[ $v == hemod-p* ]] || continue
	printf '#!/bin/bash\nexec "%s" "$@" --pchs %s\n' "$PLAN" "${v#hemod-p}" > "$W/$v-plan"; chmod 755 "$W/$v-plan"
	sed "s#^HEMOD_PLAN=.*#HEMOD_PLAN=\"$W/$v-plan\"#" "$C/etc/portage/env/hemod-test.conf" > "$C/etc/portage/env/$v-test.conf"
done
# How much memory a build needs, with its files in /dev/shm. Only under limited.sh, whose
# control group has nothing else in it.
memory_start() { [[ ! $LIMITED ]] || { "$ROOT/bench/m5/memory.py" > "$W/mem" & watcher=$!; }; }
memory_end() { mem=-; [[ ! $LIMITED ]] || { kill "$watcher"; wait "$watcher"; watcher=; mem=$(< "$W/mem"); }; }
# hemod's hooks wrap these two: ours run first before the compile, and last after it.
sed -i "\$i pre_src_compile() { date +%s%N > '$W/start'; }; post_src_install() { date +%s%N > '$W/end'; }" "$C/etc/portage/bashrc"
B=$W/tmp/portage/$CAT/$PF
fail() { tail -20 "$W/log"; echo "$CAT/$PF: $1"; exit 1; }
for v in ${variants:-hemod}; do # configure each once, then go back to that state for every round
	with "$v" clean configure > "$W/log" 2>&1 || fail "$v: configure failed"
	mv "$B" "$W/$v"
done
declare -A failed; for ((i = 0; i <= ROUNDS; i++)); do
	for v in $variants; do
		rm -rf "$B"; cp -a "$W/$v" "$B"; rm -f "$W/end" "$W/plan"
		if [[ $i$v == 0hemod* && ! -e $C/verified/$CAT/$PF.txt ]]; then # needs a record, made from the first build with Clang alone
			write_record "$C/verified/$CAT/$PF.txt" "$W/built" || { cat "$W/draft/log"; echo "$CAT/$PF: no record"; exit 1; }
			[[ -e $C/verified/$CAT/$PF.txt ]] || { echo "$CAT/$PF: no compile can use a PCH, so hemod would do nothing"; exit 1; }
		fi
		load=$(cut -d' ' -f1 /proc/loadavg)
		sync; memory_start
		with "$v" compile install > "$W/log" 2>&1; rc=$?; memory_end; [[ $rc == 0 && -s $W/end ]] || fail "$v: build failed"
		[[ $i$v != 0clang ]] || { save_deps "$B"; mkdir "$W/built"; cp -a "$B/work" "$W/built/"; }
		if [[ $v == hemod* ]]; then # is this the time of what it says?
			cp "$B/temp/hemod-plan.log" "$W/plan" || fail "hemod: its planner didn't run"
			cp "$W/plan" "$W/$v.plan"; ! grep '^  stale: ' "$W/plan" || fail "hemod: its record is stale"
			[[ $(< "$W/plan") == [1-9]* ]] || fail "hemod: no compile got a PCH"
			[[ ! -e $B/temp/hemod-changed.log ]] || fail "hemod: a compile read something else than in its record"
			failed[$v]=$((failed[$v] + $(cat "$B/temp/hemod-failed.log" 2>/dev/null | wc -l))) # in all rounds
		else
			! hemod_ran "$W/log" || fail "$v: hemod was on"
		fi
		[[ $v != own ]] || grep -qlE 'cmake_pch' -r "$B/work" --include=build.ninja || fail "own: the package has no precompiled headers of its own"
		((i == 0 && ROUNDS > 0)) || echo $(( ($(< "$W/end") - $(< "$W/start")) / 1000000 )) >> "$W/$v.ms"
		((i == 0 && ROUNDS > 0)) || echo "$mem" >> "$W/$v.mem"
	done
done
median() { sort -n "$1" | awk '{ a[NR] = $1 } END { print (NR % 2 ? a[(NR + 1) / 2] : (a[NR / 2] + a[NR / 2 + 1]) / 2) }'; }
if [[ $variants ]]; then
	echo "$CAT/$PF at -j$JOBS, $ROUNDS rounds, load before the last build: $load"
	base=$(median "$W/${variants%% *}.ms")
else echo "$CAT/$PF at -j$JOBS, only the planner"; fi
for v in $variants; do
	m=$(median "$W/$v.ms"); x=$(awk "BEGIN { printf \"%.2f\", $base / $m }")
	[[ ! $LIMITED ]] || mem=$(awk '{ if ($1 > m) m = $1; if ($2 > w) w = $2 } END { print m + 0, w + 0 }' "$W/$v.mem")
	printf '  %-6s %7s ms  %sx  (%s)%s\n' "$v" "$m" "$x" "$(sort -n "$W/$v.ms" | paste -sd' ')" "$([[ $mem == - ]] || echo "  at most ${mem% *} MB, waited ${mem#* } ms for memory")"
	used=-; [[ $v != hemod* ]] || { used="$(cut -d' ' -f1-3 "$W/$v.plan" | head -1), ${failed[$v]} repeated"; echo "         $(head -1 "$W/$v.plan")$([[ ${failed[$v]} == 0 ]] || echo ", repeated without: ${failed[$v]}")"; }
	[[ -z $out ]] || printf '%s\t%s\t%s\t%s\t%s\t%s%s\n' "$CAT/$PF" "$JOBS" "$v" "$m" "$used" "$(paste -sd' ' "$W/$v.ms")" "$([[ $mem == - ]] || printf '\t%s' "$mem")" >> "$out"
done
((runs == 0)) || . "$ROOT/bench/m5/planner.sh"
