#!/bin/bash
# Times src_compile of one package with Clang alone and with hemod, one build at a
# time, in turns. Runs as a normal user in a scratch directory.
#
#     bench.sh /var/db/repos/gentoo/CATEGORY/PACKAGE/PACKAGE-VERSION.ebuild [ROUNDS]
#
# The time starts before hemod's hook for pre_src_compile and stops after the one
# for post_src_compile, so everything hemod adds to a build counts.
. "$(dirname "$0")/../../tests/lib.sh"
E=$1 ROUNDS=${2:-5} JOBS=${JOBS:-32}
[[ -f $E && $EUID != 0 ]] || { echo "usage (as a normal user): bench.sh FILE.ebuild [ROUNDS]"; exit 1; }
build_hemod || exit 1
W=$(mktemp -d /tmp/hemod-bench.XXXXXX) || exit 1
trap 'rm -rf "$(readlink "$W/shm")" "$W"' EXIT
package_config; mkdir "$W/tmp"
# hemod's hooks wrap these two: ours run first before the compile, and last after it.
sed -i "\$i pre_src_compile() { date +%s%N > '$W/start'; }; post_src_compile() { date +%s%N > '$W/end'; }" "$C/etc/portage/bashrc"
B=$W/tmp/portage/$CAT/$PF
for v in clang hemod; do # configure each once, then go back to that state for every round
	with $v clean configure > "$W/log" 2>&1 || { tail -20 "$W/log"; exit 1; }
	mv "$B" "$W/$v"
done
for ((i = 0; i <= ROUNDS; i++)); do
	for v in clang hemod; do
		rm -rf "$B"; cp -a "$W/$v" "$B"; rm -f "$W/end"
		# The hook checks a record in every round, so make one from the first build with Clang alone.
		[[ $i$v != 0hemod ]] || write_record "$C/verified/$CAT/$PF.txt" "$W/built" || { cat "$W/draft/log"; exit 1; }
		with $v compile > "$W/log" 2>&1 && [[ -s $W/end ]] || { tail -20 "$W/log"; exit 1; }
		[[ $i$v != 0clang ]] || { save_deps "$B"; mkdir "$W/built"; cp -a "$B/work" "$W/built/"; }
		((i == 0)) || echo $(( ($(< "$W/end") - $(< "$W/start")) / 1000000 )) >> "$W/$v.ms" # the first round only warms up the disk cache
	done
done
median() { sort -n "$1" | awk '{ a[NR] = $1 } END { print (NR % 2 ? a[(NR + 1) / 2] : (a[NR / 2] + a[NR / 2 + 1]) / 2) }'; }
c=$(median "$W/clang.ms") h=$(median "$W/hemod.ms")
echo "$CAT/$PF at -j$JOBS, $ROUNDS rounds, load before the last build: $(cut -d' ' -f1 /proc/loadavg)"
echo "  clang: $c ms ($(sort -n "$W/clang.ms" | tr '\n' ' '))"
echo "  hemod: $h ms ($(sort -n "$W/hemod.ms" | tr '\n' ' '))"
echo "  speedup: $(awk "BEGIN { printf \"%.2f\", $c / $h }")x"
head -1 "$B/temp/hemod-plan.log" | sed 's/^/  /'
[[ ! -e $B/temp/hemod-failed.log ]] || echo "  repeated without the PCH: $(wc -l < "$B/temp/hemod-failed.log")"
