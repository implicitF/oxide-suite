#!/bin/bash
# Checks that every package in portage/hemod.allow has a record in verified/ that
# passed. Takes no time.
. "$(dirname "$0")/lib.sh"
cd "$ROOT" || exit 1
# problems LIST RECORDS: prints what is wrong
problems() {
	local name rest r f
	while read -r name rest || [[ -n $name ]]; do
		[[ -n $name && $name != \#* ]] || continue
		[[ $name =~ ^[a-z0-9+_-]+/[A-Za-z0-9+_-]+-[0-9][A-Za-z0-9._]*(-r[0-9]+)?$ ]] || { echo "$name: not an exact version"; continue; }
		r=$2/$name.txt; [[ -f $r ]] || { echo "$name: no record"; continue; }
		f() { sed -n "s/^$1 \+//p" "$r"; }
		[[ $(f package) == "$name" && $(f result) == pass ]] || echo "$name: the record is for another package, or didn't pass"
		[[ $(f hemod) != *dirty* && -n $(f hemod) ]] || echo "$name: not recorded with a committed version of hemod"
		[[ $(f plan) == [1-9]* && $(f used) == "by $(f plan | cut -d' ' -f1) compiles" ]] || echo "$name: not every planned compile used a PCH"
		for l in objects installed; do [[ $(f $l) == [1-9]*", 0 in anything else" ]] || echo "$name: $l differ"; done
		[[ $(f calls) == [1-9]*", 0 changed" ]] || echo "$name: calls changed"
		[[ $(f exports) == *", 0 changed, "* ]] || echo "$name: dynamic symbols changed"
		awk '/^lock       2$/ { on = 1; next } /^end / { if (on && $2 == n) good = NR; next } on { n++; seen[$1] = 1 } END { exit !(good == NR && seen["compiler"] && seen["program"] && seen["args"] && seen["file"] && seen["read"] && seen["source"]) }' "$r" || echo "$name: no complete lock"
	done < "$1"
}
is "every package in hemod.allow has a record that passed" "$(problems portage/hemod.allow verified)" ""
yes "the list isn't empty" grep -q '^[a-z]' portage/hemod.allow

W=$(mktemp -d) || exit 1; trap 'rm -rf "$W"' EXIT; mkdir -p "$W/v/a"
good() { printf '%s\n' "package    a/b-1" "result     pass" "hemod      abc" "plan       3 of 4" "used       by 3 compiles" "objects    3 compared, 1 differ in the build ID, 0 in anything else" "installed  3 compared, 0 differ in the build ID, 0 in anything else" "calls      3 compiles with a PCH, 9 functions and variables, 0 changed" "exports    1 programs and libraries, 9 dynamic symbols, 0 changed, 2 also in a library they use" "" "lock       2" "compiler   c" "program    1 /c" "pch        3 compiles" "args       -cc1" "source     1 WORK/a" "file       2 /h" "read       3 WORK/a" "end        7" > "$W/v/a/b-1.txt"; }
p() { echo "$1" > "$W/l"; problems "$W/l" "$W/v"; }
good; is "a good record passes" "$(p "a/b-1 # why")" ""
is "a package without a record is noticed" "$(p a/c-1)" "a/c-1: no record"
for l in 'a/b' 'a/*' '=a/b-1' 'a/b-1*'; do is "\"$l\" is noticed" "$(p "$l")" "$l: not an exact version"; done
while IFS='|' read -r change says; do good; sed -i "$change" "$W/v/a/b-1.txt"; is "$says" "$(p a/b-1)" "a/b-1: $says"; done <<'T'
s/^result .*/result     fail/|the record is for another package, or didn't pass
s/a.b-1/a\/b-2/|the record is for another package, or didn't pass
s/abc/abc-dirty/|not recorded with a committed version of hemod
s/^plan .*/plan       0 of 4/|not every planned compile used a PCH
s/by 3/by 2/|not every planned compile used a PCH
s/^objects.*/objects    3 compared, 0 differ in the build ID, 1 in anything else/|objects differ
s/^installed.*//|installed differ
s/variables, 0 changed/variables, 1 changed/|calls changed
s/symbols, 0 changed/symbols, 10 changed/|dynamic symbols changed
s/^lock .*/lock       1/|no complete lock
/^read/d|no complete lock
$d|no complete lock
s/^read .*/file       3 x/|no complete lock
T
finish
