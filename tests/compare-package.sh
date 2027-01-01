#!/bin/bash
# Finds the groups of a package, builds it with and without them, and compares what would be
# installed. Runs as a normal user in a scratch directory. Nothing is installed.
#
#     tests/compare-package.sh [--record] FILE.ebuild
#
# Ninja then says whether a compile read a file from another step that it doesn't wait for. Such
# a build only works by chance. Only if the same compile does so without groups, it's the package.
#
# --record keeps the record as verified/alloy/CATEGORY/PACKAGE-VERSION.txt if all is well.
# JOBS=N builds with N jobs, and makes groups that suit them.
# KEEP=yes leaves the scratch directory, for a look at what went wrong.
. "$(dirname "$0")/lib.sh"
[[ $1 == --record ]] && record=1 && shift
[[ -f $1 && $EUID != 0 ]] || { echo "usage (as a normal user): compare-package.sh [--record] FILE.ebuild"; exit 1; }
make -s -C "$ROOT" || exit 1
W=$(mktemp -d /var/tmp/oxide-compare.XXXXXX) || exit 1
[[ $KEEP ]] && echo "in $W" || trap 'rm -rf --one-file-system "$W"' EXIT
package_config "$(readlink -f "$1")"
quit() { echo "$CAT/$PF: $1"; [[ ! $2 ]] || tail -n 25 "$2" | cut -c1-300; exit 1; }
span() { echo "$(((${2/./} - ${1/./}) / 1000000)).$(((${2/./} - ${1/./}) / 100000 % 10)) s"; }
missing() { # WHICH: a line for each such file, or if Ninja can't tell
	local d out l leaders
	for d in "${dirs[@]}"; do
		# Ninja would only look at what it builds by default.
		mapfile -t leaders < <(awk -F"'" -v dir="WORK/${d#"$B/work/"}" '/^group / { d = $0; sub(/^group [^ ]+ [^ ]+ [^ ]+ [^ ]+ /, "", d) } /^lead / && d == dir { print $2 }' "$R")
		out=$(ninja -C "$d" -t missingdeps "${leaders[@]}" 2>&1)
		[[ $out == *"No missing dependencies on generated files found."* || $out == *"missing dependency paths."* ]] || echo "$d, $1: Ninja can't tell. ${out:0:300}"
		while read -r l; do [[ $l != "Missing dep: "* ]] || echo "${d#"$B/work/"}: ${l#*: }"; done <<< "$out"
	done | sort -u
}
with wrapper clean configure > "$W/plain.log" 2>&1 || quit "doesn't configure" "$W/plain.log"
while read -r d; do cp "$d/build.ninja" "$d/build.ninja.configured"; done < <(find "$B/work" -name build.ninja -type f -printf '%h\n')
s=$EPOCHREALTIME; with wrapper compile >> "$W/plain.log" 2>&1 || quit "doesn't compile without groups" "$W/plain.log"; plain=$(span $s $EPOCHREALTIME)
mapfile -t dirs < <(find "$B/work" -name build.ninja -type f -printf '%h\n' | sort)
((${#dirs[@]})) || quit "isn't built with Ninja"
R=$C/verified/$CAT/$PF.txt
# Some ebuilds, such as Mesa's, put another version of Clang first.
path=$(sed -n 's/^declare -x PATH="\(.*\)"$/\1/p' "$B/temp/environment")
cxx=$(PATH=${path:-$PATH} type -P clang++) || quit "there is no clang++"
ALLOY_CXX=$cxx TMPDIR=$W "$BIN/alloy" learn --work "$B/work" --record "$R" --package "$CAT/$PF" --for "${JOBS:-$(nproc)}" "${dirs[@]}" > "$W/learn.log" 2>&1 || quit "no groups" "$W/learn.log"
tail -n +1 "$W/learn.log" | cut -c1-200
missing "without groups" > "$W/missing.plain"
with wrapper install >> "$W/plain.log" 2>&1 || quit "doesn't install without groups" "$W/plain.log"
mv "$B/image" "$W/image"
with alloy clean configure > "$W/alloy.log" 2>&1 || quit "doesn't configure again" "$W/alloy.log"
s=$EPOCHREALTIME; with alloy compile >> "$W/alloy.log" 2>&1 || quit "doesn't compile with groups" "$W/alloy.log"; groups=$(span $s $EPOCHREALTIME)
grep -h 'alloy: ' "$W/alloy.log" | sed 's/^[^a]*alloy:/alloy:/' | sort -u
missing "with groups" > "$W/missing.alloy"
with alloy install >> "$W/alloy.log" 2>&1 || quit "doesn't install with groups" "$W/alloy.log"
echo "compile phase: $plain without groups, $groups with them"
result=$(python3 "$ROOT/tests/image.py" "$W/image" "$B/image"); rc=$?
echo "$result"
early=$(comm -13 "$W/missing.plain" "$W/missing.alloy")
[[ ! $early ]] || { echo "a group may read files before they are made:"; head -n 10 <<< "$early"; rc=1; }
if [[ $rc == 0 && $record ]] && grep -q 'files in .* groups$' "$W/alloy.log" && ! grep -q 'file by file' "$W/alloy.log"; then
	mkdir -p "$ROOT/verified/alloy/$CAT"; sed "/^about compared/a about installed ${result%%$'\n'*}" "$R" > "$ROOT/verified/alloy/$CAT/$PF.txt"
	echo "recorded"
fi
exit $rc
