#!/bin/bash
# Builds a package twice, with Clang directly and through hemocc, and compares
# every object file, library and installed file. Then checks that the precompiled
# headers don't change what any function calls (symbols.py). Runs as a normal user
# in a scratch directory. Nothing is installed and /etc/portage is not changed.
#
# The second build needs a record, as every build with hemod does. So the planner
# first writes one for the configured package, from what the first build read.
#
#     compare-package.sh [--record | --use RECORD] /var/db/repos/gentoo/CATEGORY/PACKAGE/PACKAGE-VERSION.ebuild
#
# --record keeps it as verified/CATEGORY/PACKAGE-VERSION.txt, with the result, if all
# is well and the package got a PCH. Otherwise it leaves no record, not even an older
# one, unless the package doesn't build with Clang alone, so that there was nothing to
# compare. Every package in portage/hemod.allow needs one.
#
# --use takes a record that is already there, for example one that a faster computer made
# with tests/target/record.sh, and also checks that this system accepts it.
#
# The package's build dependencies and source tarball must already be there.
. "$(dirname "$0")/lib.sh"
[[ $1 == --record ]] && record=1 && shift
given=; [[ $1 == --use ]] && { given=$(readlink -f "$2"); [[ -f $given ]] || { echo "compare-package.sh: no record $2"; exit 1; }; shift 2; }
E=$1 JOBS=${JOBS:-$(nproc)}
[[ -f $E && $EUID != 0 ]] || { echo "usage (as a normal user): compare-package.sh [--record] FILE.ebuild"; exit 1; }
build_hemod || exit 1
W=$(mktemp -d /tmp/hemod-compare.XXXXXX) || exit 1
trap 'rm -rf "$(readlink "$W/shm")" "$W"' EXIT
package_config
R=${VERIFIED:-$ROOT/verified}/$CAT/$PF.txt
# A compiler that notes each compile that really uses a PCH.
cat > "$W/clang++" <<'C'
#!/bin/bash
[[ " $* " != *" -include-pch "* || " $* " == *".empty.cpp "* ]] || echo "$PWD $*" >> "$T/hemod-used.log"
exec clang++ "$@"
C
chmod +x "$W/clang++"; sed -i "s#^HEMOD_REAL_CXX=.*#HEMOD_REAL_CXX=\"$W/clang++\"#" "$C/etc/portage/env/hemod-test.conf"
# Some files hold the time they were built. Give both builds the same one.
export SOURCE_DATE_EPOCH=1767225600
printf 'SOURCE_DATE_EPOCH="%s"\n' $SOURCE_DATE_EPOCH | tee -a "$C/etc/portage/env/hemod-test.conf" >> "$C/etc/portage/env/clang-test.conf"
B=$W/tmp/portage/$CAT/$PF draft=$C/verified/$CAT/$PF.txt

# build VARIANT NAME: leaves the build in $B, and its checksums in $W/NAME.sums
build() {
	{ with "$1" clean configure && { [[ $1 != hemod ]] || if [[ $given ]]; then install -Dm644 "$given" "$draft"; else write_record "$draft" "$W/clang" || touch "$W/norecord"; fi; } && with "$1" compile && touch "$W/compiled" && with "$1" install; } > "$W/$2.log" 2>&1 || { tail -40 "$W/$2.log"; echo "$2 build failed"; exit 1; }
	( cd "$B" && find work image -type f \( -path 'image/*' -o -name '*.o' -o -name '*.so*' \) -print0 | sort -z | xargs -0 sha256sum -z | tr '\0' '\n'
	  find image -printf '%y %m %l  links and permissions of %p\n' | sort
	  # Static libraries also store timestamps, so compare what is in them.
	  find work -type f -name '*.a' -print | sort | while read -r a; do
		[[ $(head -c 7 "$a") == "!<arch>" ]] && echo "$( { ar t "$a"; ar p "$a"; } | sha256sum | cut -d' ' -f1)  $a"; done ) > "$W/$2.sums"
	find "$B/work" -name '*.o' -newer "$W/compiled" | wc -l > "$W/$2.again" # a few packages do this with any compiler
	grep -rlF "$BIN/hemocc++" --include=build.ninja --include=Makefile --include='*.cmake' "$B/work" | wc -l > "$W/$2.uses"
}
# differ NAME: the files that differ from the first build, in $W/NAME and $W/clang
differ() { diff "$W/clang.sums" "$W/$1.sums" | sed -n '/^[<>] /{s/^[<>] [0-9a-f]\{64\}  //; s/^[<>] [a-z] [0-7]* .*  links and/links and/; p}' | sort -u; }
# only_id FILE: is the build ID the only difference? It is a checksum of the rest.
only_id() {
	local v
	for v in clang hemod; do objcopy --remove-section=.note.gnu.build-id --remove-section=.gnu_debuglink "$W/$v/$1" "$W/$v.id" 2>/dev/null || return 1; done
	cmp -s "$W/clang.id" "$W/hemod.id"
}
mkdir "$W/tmp"
build clang clang; save_deps "$B"; mv "$B" "$W/clang"; s1=$SECONDS
[[ ! $record ]] || rm -f "$R" # from here on, only a new one counts
build hemod hemod; s2=$SECONDS
cp "$B/temp/hemod-plan.log" "$W/plan" 2>/dev/null; cp "$B/temp/hemod-failed.log" "$W/failed" 2>/dev/null; cp "$B/temp/hemod-changed.log" "$W/changed" 2>/dev/null; sort -u "$B/temp/hemod-used.log" > "$W/used" 2>/dev/null

planned=0 calls="none, no PCH was used"
if [[ -s $W/plan ]]; then
	read -r planned _ < "$W/plan"
	if [[ $planned -gt 0 ]]; then # the same plan again, because its PCHs are gone
		dirs=(); while IFS= read -r f; do dirs+=("${f%/*}"); done < <(find "$B/work" -name build.ninja -type f)
		args=(); for d in "${dirs[@]}"; do args+=(--build-dir "$d"); done
		mkdir -p "$W/again" "$W/headers"; export HEMOD_REAL_CXX=clang++
		"$PLAN" --dir "$W/again" --headers "$W/headers" --work "$B/work" "${args[@]}" -j "$JOBS" --record "$draft" > "$W/again.log"
		calls=$(JOBS=$JOBS "$ROOT/tests/symbols.py" calls "$W/again" "${dirs[@]}"); calls_rc=$?
	fi
fi
mv "$B" "$W/hemod"
if [[ $planned -gt 0 && -e $draft ]]; then # a real build doesn't have our fixed date, and configures again
	sed -i '/^SOURCE_DATE_EPOCH=/d' "$C/etc/portage/env/hemod-test.conf"; mkdir -p "$W/fresh"
	(unset SOURCE_DATE_EPOCH; with hemod clean configure) > "$W/fresh.log" 2>&1
	"$PLAN" --dir "$W/fresh" --headers "$W/headers" --work "$B/work" "${args[@]}" -j "$JOBS" --record "$draft" > "$W/fresh.plan" 2>&1
fi
exports=$("$ROOT/tests/symbols.py" exports "$W/clang/image" "$W/hemod/image"); exports_rc=$?

objects=$(grep -c '\.o$' "$W/hemod.sums") installed=$(grep -c '^[0-9a-f]*  image/' "$W/hemod.sums")
echo "$CAT/$PF: $objects objects, $installed installed files, ${s1}s and $((s2 - s1))s"
[[ ! -s $W/plan ]] || { cut -c1-300 "$W/plan"; no "no compile had to be repeated" test -s "$W/failed"; [[ ! -s $W/failed ]] || cut -c1-400 "$W/failed" | head -5
	no "every compile with a PCH read the same files as without" test -e "$W/changed"; [[ ! -e $W/changed ]] || grep "hemod:   " "$W/hemod.log" | head -5; }
[[ $given ]] || no "the planner could write a record" test -e "$W/norecord"; [[ ! -e $W/norecord ]] || tail -3 "$W/draft/log"
no "... and the build found everything as in it" grep "^  stale: " "$W/plan"
[[ ! -e $W/fresh.plan ]] || is "... and so does a build at another time" "$(grep "^  stale: " "$W/fresh.plan"; read -r n _ < "$W/fresh.plan"; echo "$n")" "$planned"
[[ ! $given ]] || is "the record fits this system" "$planned" "$(sed -n 's/^plan *\([0-9]*\) of .*/\1/p' "$given")"
yes "built objects" test "$objects" -gt 0
yes "only the second build used hemocc++" test "$(cat "$W/clang.uses")" = 0 -a "$(cat "$W/hemod.uses")" -gt 0
different=() ids=() unstable=()
while IFS= read -r f; do
	[[ -z $f ]] || if only_id "$f"; then ids+=("$f"); else different+=("$f"); fi
done < <(differ hemod)
if ((${#different[@]})); then # see what also differs without hemod
	build clang second; mv "$B" "$W/second"; again=$(differ second); d=("${different[@]}"); different=()
	for f in "${d[@]}"; do if grep -qxF -- "$f" <<<"$again"; then unstable+=("$f"); else different+=("$f"); fi; done
fi
((${#ids[@]} == 0)) || printf '  only the build ID differs: %s\n' "${ids[@]}"
((${#unstable[@]} == 0)) || printf '  also differs between two builds with Clang alone: %s\n' "${unstable[@]}"
is "every file is identical" "$(printf '%s\n' "${different[@]}" | head -20)" ""
if [[ $planned -gt 0 ]]; then
	is "every compile in the plan really used its PCH" "$(wc -l < "$W/used")" "$planned"
	is "the calls were compared for every compile that got a PCH" "${calls%% *}" "$planned"
	headers() { sed -n 's/^  [0-9a-f]\{64\}: //p' "$1" | sort; } # the keys depend on the environment
	is "... with the PCHs of the build" "$(headers "$W/again.log")" "$(headers "$W/plan")"
	is "no function calls something else because of a PCH" "${calls_rc}" 0
fi
is "the dynamic symbols are the same" "$exports_rc" 0
is "installing compiles nothing that it doesn't compile with Clang alone" "$(cat "$W/hemod.again")" "$(cat "$W/clang.again")"
is "nothing left in /dev/shm" "$(ls "$SHM/")" ""
echo "calls: $calls" | cut -c1-600; echo "exports: $exports"

if [[ $record ]]; then
	if [[ $failed != 0 || $planned == 0 || ${#unstable[@]} != 0 ]]; then
		bad "recorded" "only a package that got a PCH and passed everything, without files that always differ, gets a record"
	else
		info() { cat "$W/hemod/build-info/$1" 2>/dev/null; }
		use=$(comm -12 <(info USE | tr ' ' '\n' | sort -u) <(info IUSE | tr ' ' '\n' | sed 's/^[+-]//' | sort -u) | tr '\n' ' ')
		mkdir -p "${R%/*}"
		{
			echo "package    $CAT/$PF"
			echo "result     pass"
			echo "date       $(date -u +%F)"
			echo "hemod      ${HEMOD_COMMIT:-$(git -C "$ROOT" describe --always --abbrev=12 2>/dev/null)$(git -C "$ROOT" diff --quiet HEAD -- . ':!verified' 2>/dev/null || echo -dirty)}" # records don't count
			echo "clang      $(clang++ -dumpversion), libstdc++ from GCC $(clang++ -v 2>&1 | sed -n 's/^Selected GCC.*\///p')"
			echo "flags      $(info CXXFLAGS)"
			use=${use% }; echo "use        ${use:-none}"
			echo "plan       $(sed '1!d; s/, [0-9]* ms)/)/' "$W/plan")"
			echo "used       by $(wc -l < "$W/used") compiles"
			echo "objects    $objects compared, $(printf '%s\n' "${ids[@]}" | grep -c '\.o$') differ in the build ID, 0 in anything else"
			echo "installed  $installed compared, $(printf '%s\n' "${ids[@]}" | grep -c '^image/') differ in the build ID, 0 in anything else"
			echo "calls      ${calls%%$'\n'*}"
			echo "exports    $exports"
			echo; cat "$draft"
		} > "$R"
		ok "recorded in ${R#"$ROOT/"}"
	fi
fi
finish
