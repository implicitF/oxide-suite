#!/bin/bash
# Runs tests/compare-package.sh on many packages, ATONCE at a time (3 by default).
#
#     compare-all.sh OUT FILE.ebuild...
#
# Keeps what each printed in OUT/log, and the records of those that passed in
# OUT/verified. Adds one line for each package to OUT/compared.tsv. Packages that are
# in there already are skipped, so it can be stopped and started again.
here=$(readlink -f "$(dirname "$0")")
if [[ $1 != --one ]]; then
	out=$1; shift; mkdir -p "$out/log" "$out/verified"
	(. "$here/../../tests/lib.sh"; build_hemod) || exit 1
	printf '%s\0' "$@" | xargs -0 -n1 -P"${ATONCE:-3}" "$0" --one "$out"
	exit
fi
out=$2 E=$3 PF=$(basename "$3" .ebuild) CAT=$(basename "$(dirname "$(dirname "$3")")")
! grep -qP "^\Q$CAT/$PF\E\t" "$out/compared.tsv" 2>/dev/null || exit 0
log=$out/log/${CAT}_$PF start=$SECONDS
VERIFIED=$out/verified "$here/../../tests/compare-package.sh" --record "$E" > "$log" 2>&1 < /dev/null; rc=$?
why=$(grep '^  FAIL' "$log" | grep -v 'FAIL  recorded$' | sed 's/^  FAIL  //' | paste -sd';')
if [[ $rc == 0 ]]; then result=pass
elif grep -q ' build failed$' "$log"; then result=$(grep -o '[a-z]* build failed$' "$log" | tail -1)
elif ! grep -q '^compare-package.sh: ' "$log"; then result=stopped why=$(tail -1 "$log")
elif [[ -z $why ]]; then result="no record" why=$(grep -A1 'FAIL  recorded$' "$log" | tail -1 | sed 's/^ *//')
else result=fail; fi
printf '%s\t%s\t%s\t%s\n' "$CAT/$PF" "$result" "$((SECONDS - start))" "$why" >> "$out/compared.tsv"
