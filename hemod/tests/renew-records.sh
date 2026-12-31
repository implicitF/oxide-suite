#!/bin/bash
# Looks for records that no longer fit this system, for example after an update, and
# compares those packages again. Runs as a normal user. Nothing is installed and
# /etc/portage is not changed.
#
#     renew-records.sh [--check] [--root COPY] [CATEGORY/PACKAGE-VERSION...]
#
# Without names, it takes every record in verified/. --check only looks, which takes a
# few seconds. It compares the checksums of Clang and of every header on the system. A
# record can also be stale for a reason that only shows in a build, such as other flags or
# USE flags. A package that is named is compared again even if its record looks right.
#
# --root is for the records of another, slower computer, in the directory VERIFIED. COPY is
# the copy of its system that tests/target/copy.sh made. Bring that up to date first.
#
# If a comparison fails, that package has no record any more. If it couldn't start, for
# example because the source isn't there, the old record stays.
. "$(dirname "$0")/lib.sh"
check= sys=
while [[ $1 == --check || $1 == --root ]]; do
	if [[ $1 == --check ]]; then check=1; shift; continue; fi
	sys=$(readlink -f "$2"); shift 2
	[[ -e $sys/.hemod-copy && $VERIFIED ]] || { echo "renew-records.sh: --root needs a copy from tests/target/copy.sh, and that computer's records in VERIFIED"; exit 1; }
done
V=$(readlink -f "${VERIFIED:-$ROOT/verified}")
[[ $EUID != 0 && -d $V && $1 != -* ]] || { echo "usage (as a normal user): renew-records.sh [--check] [--root COPY] [CATEGORY/PACKAGE-VERSION...]"; exit 1; }
named=$# list=("$@")
((named)) || mapfile -t list < <(cd "$V" && find . -name '*.txt' -printf '%P\n' | sed 's/\.txt$//' | sort)
((${#list[@]})) || { echo "no records in $V"; exit 1; }
repo=${REPO:-$([[ $sys ]] || portageq get_repo_path / gentoo)}; repo=${repo:-$sys/var/db/repos/gentoo}
# in_system COMMAND...: links in the copy have to lead to files in the copy
in_system() { if [[ $sys ]]; then bwrap --unshare-all --die-with-parent --ro-bind "$sys" / --dev /dev --proc /proc --chdir / "$@"; else "$@"; fi; }
compare() { if [[ $sys ]]; then "$ROOT/tests/target/record.sh" "$sys" "$V" "$1"; else VERIFIED=$V "$ROOT/tests/compare-package.sh" --record "$2"; fi; }

# changed RECORD: the files on this system that aren't as in the record
changed() { sed -nE 's/^(program|file|read) +([0-9a-f]{64}) (\/.*)/\2  \3/p' "$1" | LC_ALL=C in_system sha256sum -c --quiet 2>/dev/null | sed 's/: FAILED.*//'; }
field() { sed -n "s/^$1 \+//p" "$2" | head -1; }

where="on this system"; [[ ! $sys ]] || where="in the copy"
stale=() rc=0
for p in "${list[@]}"; do
	r=$V/$p.txt
	if [[ ! -f $r ]]; then echo "$p: no record"; ((named)) && [[ ! $check ]] && stale+=("$p") || rc=1; continue; fi
	mapfile -t files < <(changed "$r")
	if ((${#files[@]})); then echo "$p: stale, ${#files[@]} files $where changed, such as ${files[0]}"; stale+=("$p"); [[ ! $check ]] || rc=1
	elif ! grep -q '^program ' "$r"; then echo "$p: the record has no checksums"; stale+=("$p"); [[ ! $check ]] || rc=1
	else echo "$p: no file $where changed"; ((named)) && stale+=("$p"); fi
done
[[ ! $check ]] || exit $rc

W=$(mktemp -d /tmp/hemod-renew.XXXXXX) || exit 1; trap 'rm -rf "$W"' EXIT
new=()
for p in "${stale[@]}"; do
	r=$V/$p.txt e=$(compgen -G "$repo/${p%/*}/*/${p#*/}.ebuild")
	if [[ ! -f $e ]]; then echo "$p: not compared, because $repo doesn't have this version any more"; rc=1; continue; fi
	rm -f "$W/old"; cp "$r" "$W/old" 2>/dev/null
	echo "$p: comparing"
	if compare "$p" "$e" > "$W/log" 2>&1; then
		echo "$p: passed, $(field plan "$r")"; new+=("$p")
		for f in use plan; do
			[[ ! -f $W/old ]] || o=$(field $f "$W/old") n=$(field $f "$r")
			[[ ! -f $W/old || ${o%% (*} == "${n%% (*}" ]] || echo "  not as before: \"$f\" was \"${o%% (*}\", and is now \"${n%% (*}\""
		done
	else
		rc=1; grep -A2 FAIL "$W/log" || tail -5 "$W/log"
		if [[ -f $r ]]; then echo "$p: not compared, and the old record is still there"; else echo "$p: failed, so it has no record now"; fi
	fi
done
if ((${#new[@]})); then
	echo "Portage only uses a new record once it is in /etc/portage/hemod.verified${sys:+ on the other computer}. As root:"
	for p in "${new[@]}"; do echo "  install -Dm644 '$V/$p.txt' '/etc/portage/hemod.verified/$p.txt'"; done
fi
exit $rc
