#!/bin/bash
# Configures packages and runs hemod-plan on them, without building anything. Shows
# how many of their compiles could use a PCH, and why the others can't. Runs as a
# normal user in scratch directories. Nothing is installed, /etc/portage stays as it is.
#
#     survey.sh OUT FILE.ebuild...      ATONCE packages at a time, 6 by default
#
# Adds one line for each package to OUT/survey.tsv, and keeps the planner's log in
# OUT/plans. The planner's times are only rough, because several packages run at once.
if [[ $1 != --one ]]; then
	out=$1; shift; mkdir -p "$out/plans" "$out/logs"
	(. "$(dirname "$0")/../../tests/lib.sh"; build_hemod) || exit 1
	[[ -e $out/survey.tsv ]] || printf 'package\tresult\tcompiles\tgroups\tgroups of 4+\tcompiles in them\tno key\tplanned\tPCHs\tMB\tms\n' > "$out/survey.tsv"
	printf '%s\0' "$@" | xargs -0 -n1 -P"${ATONCE:-6}" "$0" --one "$out"
	exit
fi
. "$(dirname "$0")/../../tests/lib.sh"
out=$2 E=$3 JOBS=32
W=$(mktemp -d /tmp/hemod-survey.XXXXXX) || exit 1
trap 'chmod -R u+w "$W" 2>/dev/null; rm -rf "$(readlink "$W/shm")" "$W"' EXIT
package_config; mkdir "$W/tmp" "$W/headers"
B=$W/tmp/portage/$CAT/$PF name=${CAT}_$PF
line() { (IFS=$'\t'; echo "$CAT/$PF	$*") >> "$out/survey.tsv"; }
if ! with hemod clean configure > "$W/log" 2>&1; then
	cp "$W/log" "$out/logs/$name.log"; line "configure failed"; exit 0
fi
dirs=(); while IFS= read -r d; do dirs+=("$d"); done < <(find "$B/work" -name build.ninja -type f -printf '%h\n' | sort)
[[ ${#dirs[@]} != 0 ]] || { line "no Ninja"; exit 0; }
args=(); for d in "${dirs[@]}"; do args+=(--build-dir "$d"); done
groups=$("$ROOT/bench/m4/groups.py" "$BIN/hemod-key" "${dirs[@]}" 2> "$W/groups.err") || { cp "$W/groups.err" "$out/logs/$name.log"; groups="? ? ? ? ?"; }
read -ra groups <<<"$groups"
export HEMOD_REAL_CXX=clang++
if ! "$PLAN" --dir "$(readlink "$SHM")" --headers "$W/headers" --work "$B/work" "${args[@]}" -j "$JOBS" --no-record > "$out/plans/$name" 2> "$W/err"; then
	cp "$W/err" "$out/logs/$name.log"; line "planner failed" "${groups[@]}"; exit 0
fi
# "85 of 92 C++ compiles can use a PCH (PCHs: 1, 60 MB, 1700 ms)"
read -r planned _ compiles _ _ _ _ _ _ _ pchs mb _ ms _ < <(head -1 "$out/plans/$name" | tr -d ',')
[[ $compiles == "${groups[0]}" ]] || echo "$CAT/$PF: groups.py counts ${groups[0]} compiles, the planner $compiles" >> "$out/logs/counts"
line ok "$compiles" "${groups[@]:1}" "$planned" "$pchs" "$mb" "$ms"
