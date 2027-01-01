#!/bin/bash
# Tests alloy with a small project: which files it groups, and that a build comes out right
# when something isn't as it was when the groups were checked.
cd "$(dirname "$0")/.." || exit 1
ROOT=$PWD BIN=$PWD/build; W=$(mktemp -d "/var/tmp/alloy test.XXXXXX") || exit 1; trap 'rm -rf --one-file-system "$W"' EXIT
passed=0 failed=0
ok() { passed=$((passed + 1)); echo "  ok    $1"; }; bad() { failed=$((failed + 1)); echo "  FAIL  $1: ${2:0:500}"; }
is() { if [[ $2 == "$3" ]]; then ok "$1"; else bad "$1" "expected $3 | got $2"; fi; }
has() { if [[ $2 == *"$3"* ]]; then ok "$1"; else bad "$1" "expected to find $3 | in $2"; fi; }
export CCACHE_DISABLE=1; unset ALLOY_DIR ALLOY_CXX

# A library of files a to h, a static library, and a program that shows what it does.
project() {
	mkdir -p "$1/src/first" "$1/src/second" "$1/b"; cd "$1/src" || exit 1
	printf '#pragma once\n#include <string>\n#include <vector>\nvoid note(const char *);\nstruct Early { Early(const char *n) { note(n); } };\ninline int twice(int x) { return 2 * x; }\n' > common.h
	printf 'static int counter;\ninline int count() { return ++counter; }\n' > counter.h
	echo '#define VALUE 5' > second/value.h
	echo '#include "common.h"
#include <cstdio>
void note(const char *n) { std::printf("%s\n", n); }' > a.cpp                                                # the others need it
	printf '#include "common.h"\nstatic int helper() { return 1; }\nint fb() { return helper(); }\n' > b.cpp
	printf '#include "common.h"\nstatic int helper() { return 2; }\nint fc() { return helper(); }\n' > c.cpp   # clashes with b
	printf '#include "common.h"\n#include "counter.h"\nint fd() { return count(); }\n' > d.cpp                 # d and e each have a counter
	printf '#include "common.h"\n#include "counter.h"\nint fe() { return count() + count(); }\n' > e.cpp
	printf '#include "common.h"\n#include <value.h>\nstatic Early early("f starts");\nint ff() { return VALUE; }\n' > f.cpp
	printf '#include "common.h"\n#include "made.h"\n#define HALF 1\nint fg() { return MADE + HALF; }\n' > g.cpp # made.h is written by the build
	printf '#include "common.h"\nstatic Early early2("h starts");\n#ifndef HALF\nint fh() { return 8; }\n#else\nint fh() { return 9; }\n#endif\n' > h.cpp
	printf '#include "common.h"\nint fs() { return 1; }\n' > s.cpp
	printf '#include "common.h"\nstatic Early early3("t starts");\nint ft() { return 1; }\n' > t.cpp          # nobody needs it
	printf '#include "common.h"\nint fu() { return 1; }\n' > u.cpp
	echo '#include <cstdio>
int fb(); int fc(); int fd(); int fe(); int ff(); int fg(); int fh(); int fs();
int main() { std::printf("%d %d %d %d %d %d %d %d\n", fb(), fc(), fd(), fe(), ff(), fg(), fh(), fs()); }' > main.cpp
	local s=${1// /\$ } f
	{
		printf 'rule cxx\n  command = "%s" $flags -O2 -fPIC "-I%s/src/first" "-I%s/src/second" -I. -MD -MT $out -MF $out.d -o $out -c "%s/src/$name.cpp"\n  depfile = $out.d\n  deps = gcc\n' "$BIN/alloycc++" "$1" "$1" "$1"
		printf 'rule link\n  command = clang++ -shared -o $out $in\nrule ar\n  command = rm -f $out && ar rcs $out $in\nrule exe\n  command = clang++ -o $out $in -Wl,-rpath,.\nrule gen\n  command = echo "#define MADE 7" > $out\n'
		# CMake names such a file after the whole path of the build directory.
		printf 'rule auto\n  command = touch $out && echo "$out: %s/src/a.cpp" > $depfile\n  depfile = CMakeFiles/d/%s.d\nbuild auto.stamp: auto\n' "$s" "$(sha256sum <<< "$1" | cut -d' ' -f1)"
		# as KDE's translations do
		printf 'build pofiles-%s: phony auto.stamp\n' "$(md5sum <<< "$1" | cut -d' ' -f1)"
		echo "build made.h: gen"; mkdir -p "$1/b/CMakeFiles/d"
		for f in a b c d e f g h s t u main; do printf 'build %s.o: cxx %s/src/%s.cpp || made.h\n  name = %s\n' $f "$s" $f $f; done
		echo "build lib.so: link a.o b.o c.o d.o e.o f.o g.o h.o"; echo "build libs.a: ar s.o t.o u.o"; echo "build prog: exe main.o lib.so libs.a"
	} > "$1/b/build.ninja"
	cd - > /dev/null || exit 1
}
fresh() { rm -rf "$W/w"; project "$W/w"; rm -rf "$W/to"; }
plan() { "$BIN/alloy" plan --work "$W/w" --record "$W/record" --to "$W/to" 2>&1; }
build() { (cd "$W/w/b" && ALLOY_DIR="$W/to" ninja -k0 2>&1); }
run() { (cd "$W/w/b" && ./prog); }
calls() { ls "$W/to" | grep -c '\.cpp$'; } # the groups that were compiled, and empty.cpp

fresh; build > "$W/plain.log" || cat "$W/plain.log"; good=$(run)
is "the project works" "$(tail -1 <<< "$good")" "1 2 1 3 5 8 8 1"
out=$("$BIN/alloy" learn --work "$W/w" --record "$W/record" --package a/b-1 --limit 1000 "$W/w/b" 2>&1) || echo "$out"
with() { awk -v f="$1.o" '/^group/ { g = "" } /^(member|lead)/ { g = g " " $2; gsub("\x27", "", g); if (index(g " ", " " f " ")) hit = 1 } /^(group|read)/ { if (hit) print last; hit = 0 } { last = g }' "$W/record" | tail -1; }
no_pair() { [[ " $(with "$2") " == *" $3.o "* ]] && bad "$1" "$(with "$2")" || ok "$1"; }
no_pair "files with the same static function are apart" b c
no_pair "files that each have a variable from a header are apart" d e
is "a file that starts something is alone in a static library" "$(with t)" ""
is "... and the others there are together" "$(with s)" " s.o u.o"

fresh; has "a fresh build: the record fits" "$(plan)" " files in "
out=$(build) || echo "$out"; is "... it does the same as without groups, in the same order" "$(run)" "$good"
is "... no group was compiled file by file" "$(cat "$W/to/singly" 2>/dev/null)" ""
is "... groups were used" "$([[ $(calls) -gt 1 ]] && echo yes)" yes
touch "$W/w/src/common.h"; build > /dev/null; is "everything compiled again later: still the same" "$(run)" "$good"
lead=$(awk '/^lead/ { gsub("\x27", ""); print $2; exit }' "$W/record"); rm "$W/w/b/$lead"; build > /dev/null; is "one object made again: still the same" "$(run)" "$good"

# Portage builds in another directory than compare-package.sh.
(W="$W/another place/that is deeper"; mkdir -p "$W"; project "$W/w"; cp "${W%/*/*}/record" "$W/record"; plan; build > "$W/log" || tail -5 "$W/log"; run > "$W/run"; ls "$W/to" | grep -c '\.cpp$' > "$W/calls"; cat "$W/to/singly" 2>/dev/null) > "$W/elsewhere" 2>&1
E="$W/another place/that is deeper"; has "in another directory: the record fits" "$(< "$W/elsewhere")" " files in "
is "... it does the same" "$(cat "$E/run")" "$good"; is "... with groups" "$([[ $(cat "$E/calls") -gt 1 ]] && echo yes)" yes
is "... and none compiled file by file" "$(grep -vc ' files in ' "$W/elsewhere")" 0; rm -rf "$W/another place"

refused() { local out; out=$(plan); [[ ! -e $W/to/out ]] && has "$1" "$out" "$2" || bad "$1" "$out"; }
fresh; echo '// more' >> "$W/w/src/common.h"; refused "a changed header" "the record is stale: WORK/src/common.h changed"
fresh; sed -i 's/ -O2/ -O1/' "$W/w/b/build.ninja"; refused "other options" "build.ninja changed"
fresh; sed -i 's/link a.o b.o/link b.o a.o/' "$W/w/b/build.ninja"; refused "another order of objects" "build.ninja changed"
fresh; cp "$W/record" "$W/good"; sed -i '0,/^program [0-9a-f]\{8\}/s//program 00000000/' "$W/record"; refused "another compiler" "the compiler changed"
cp "$W/good" "$W/record"; sed -i '0,/^flags [0-9a-f]\{8\}/s//flags 00000000/' "$W/record"; refused "other settings of Clang" "are different"
head -n -1 "$W/good" > "$W/record"; refused "a record without its last line" "it isn't complete"
head -c 3000 "$W/good" > "$W/record"; refused "a record that ends within a line" "$W/record: "
rm "$W/record"; refused "no record" "there is no record"; cp "$W/good" "$W/record"

# From here on, the record fits at first, and something is different when the files compile.
singly() { # NAME REASON [WANTED]
	local out; out=$(build) || { bad "$1" "$out"; return; }
	is "$1: the program is right" "$(run)" "${3-$good}"; has "... because the group's files were compiled one by one" "$(cat "$W/to/singly" 2>/dev/null)" "$2"
}
fresh; plan > /dev/null; sed -i 's/MADE 7/MADE 70/' "$W/w/b/build.ninja"; singly "a header from the build has other contents" "made.h isn't what it was" "$(sed 's/ 8 8 1$/ 71 8 1/' <<< "$good")"
fresh; plan > /dev/null; echo '#define VALUE 50' > "$W/w/src/first/value.h"; singly "a new header hides another" "it read other files" "$(sed 's/ 5 8 8 1$/ 50 8 8 1/' <<< "$good")"
fresh; plan > /dev/null; mkdir -p "$W/bin"
printf '#!/bin/bash\n[[ "${!#}" =~ /to/[0-9]+[.]cpp$ ]] && { echo "x.cpp:1:1: error: on purpose" >&2; exit 1; }\nexec clang++ "$@"\n' > "$W/bin/clang++"; chmod +x "$W/bin/clang++"
ALLOY_CXX="$W/bin/clang++" singly "no group compiles" "on purpose"
fresh; plan > /dev/null; echo 'int broken( { }' >> "$W/w/src/b.cpp"; out=$(build) && bad "an error in a file: the build fails" "$out" || has "an error in a file: the build fails, and shows it" "$out" "b.cpp:4"

# Meson and others write ../src/a.cpp, and not the whole path.
relative() {
	rm -rf "$W/w" "$W/to"; project "$W/w"; local n="$W/w/b/build.ninja" s
	s=$(< "$n"); s=${s//"$W/w/src"/../src}; s=${s//"${W// /\$ }/w/src"/../src}; echo "$s" > "$n"
	echo 'inline const char *header() { return __FILE__; }' >> "$W/w/src/common.h"
	for f in b f u; do echo "const char *file_$f() { return __FILE__; } const char *header_$f() { return header(); }" >> "$W/w/src/$f.cpp"; done
}
names() { (cd "$W/w/b" && strings -a lib.so libs.a | grep '\.\./src/' | sort -u); }
relative; build > "$W/relative.log" || cat "$W/relative.log"; wanted=$(names)
is "relative names: the project uses them" "$(paste -sd' ' <<< "$wanted")" "../src/b.cpp ../src/common.h ../src/f.cpp ../src/u.cpp"
mv "$W/record" "$W/absolute"; "$BIN/alloy" learn --work "$W/w" --record "$W/record" --package a/b-1 --limit 1000 "$W/w/b" > "$W/relative.log" 2>&1 || cat "$W/relative.log"
relative; has "... there are groups, too" "$(plan)" " files in "; build > /dev/null
is "... the program is right" "$(run)" "$good"; is "... no group was compiled file by file" "$(cat "$W/to/singly" 2>/dev/null)" ""
is "... and __FILE__ is as always" "$(names)" "$wanted"
mv "$W/absolute" "$W/record"

# Files that the build makes late, and code that depends on the order of the files. Nothing
# here waits for more than it has to, as in a real project.
late() {
	rm -rf "$W/w" "$W/to"; mkdir -p "$W/w/src" "$W/w/b"; cd "$W/w/src" || exit 1; local s=${W// /\$ }/w f
	printf '#pragma once\n#include <cstdio>\nstruct Early { Early(const char *n) { std::puts(n); } };\ninline int pick(long) { return 1; }\n' > common.h
	src() { printf '#include "common.h"\n%b\n' "$2" > "$1.cpp"; }
	# With another order, fo() would take the other pick().
	src o 'int fo() { return pick(1); }'; src p '#include "late.h"\n#include "aside.h"\ninline int pick(int) { return 2; }\nstatic Early p1("p starts");\nint fp() { return LATE + ASIDE + pick(1); }'
	# Two sources that are made on their own, and one that waits for neither.
	src q 'int fq() { return 1; }'
	# r would have to lead, because of x, which is compiled with other options. But t waits for more.
	# It names late.h by its whole path, which Ninja only knows from ${wd}late.h.
	src r 'static Early r1("r starts");\nint fr() { return 1; }'; src x 'static Early x1("x starts");\nint fx() { return 1; }'; src t '#include "late.h"\nint ft() { return LATE; }'
	# c is C, and runs something between u and v.
	src u 'static Early u1("u starts");\nint fu() { return 1; }'; printf '#include <stdio.h>\n__attribute__((constructor)) static void c(void) { puts("c starts"); }\n' > c.c; src v 'static Early v1("v starts");\nint fv() { return 1; }'
	# y and z go into two libraries, and only one of them has x between them.
	src y 'static Early y1("y starts");\nint fy() { return 1; }'; src z 'static Early z1("z starts");\nint fz() { return 1; }'
	# Two groups side by side: g with i, which waits, and h with j. None may pass the other.
	src g 'static Early g1("g starts");\nint fg() { return 1; }'; src h 'int fh() { return 1; }'; src i '#include "late.h"\nint fi() { return LATE; }'; src j 'static Early j1("j starts");\nint fj() { return 1; }'
	# w waits, and comes before k, which runs something. It can't lead, or k would run sooner.
	src w '#include "late.h"\nint fw() { return LATE; }'; src k 'static Early k1("k starts");\nint fk() { return 1; }'
	echo '#include <cstdio>
int fg(); int fh(); int fi(); int fj(); int fw(); int fk(); int more() { return fg() + fh() + fi() + fj() + fw() + fk(); }
int fo(); int fp(); int fq(); int fm1(); int fm2(); int fr(); int ft(); int fu(); int fv(); int fy(); int fz();
int main() { std::printf("%d %d %d %d %d %d %d %d %d %d %d %d\n", more(), fo(), fp(), fq(), fm1(), fm2(), fr(), ft(), fu(), fv(), fy(), fz()); }' > main.cpp
	{
		printf 'rule cxx\n  command = "%s" $more -O2 -fPIC "-I%s/w/src" -I. -MD -MT $out -MF $out.d -o $out -c "$file"\n  depfile = $out.d\n  deps = gcc\nrule cc\n  command = clang -fPIC -o $out -c $in\n' "$BIN/alloycc++" "$W"
		printf 'rule link\n  command = clang++ -shared -o $out $in\nrule exe\n  command = clang++ -o $out $in -Wl,-rpath,.\n'
		printf 'rule header\n  command = sleep 0.7; echo "#define LATE 5" > late.h; echo "#define ASIDE 6" > aside.h\nwd = %s/w/b/\nbuild late.h | ${wd}late.h: header\nbuild headers: phony ${wd}late.h\n' "$W"
		printf 'rule made\n  command = sleep $wait; echo "int f$name() { return 3; }" > $name.cpp\nbuild m1.cpp: made\n  name = m1\n  wait = 0.5\nbuild m2.cpp: made\n  name = m2\n  wait = 0.9\n'
		one() { printf 'build %s.o: cxx %s%s\n  file = %s\n  more = %s\n' "$1" "$2" "$3" "${2//\$ / }" "$4"; }
		for f in o q r u v y z k main; do one $f "$s/src/$f.cpp"; done
		one x "$s/src/x.cpp" "" -DOTHER; one p "$s/src/p.cpp" " || headers"; one t "$s/src/t.cpp" " | $s/b/late.h"; one m1 m1.cpp; one m2 m2.cpp
		one g "$s/src/g.cpp" "" -DONE; one h "$s/src/h.cpp" "" -DTWO; one i "$s/src/i.cpp" " || headers" -DONE; one j "$s/src/j.cpp" "" -DTWO; one w "$s/src/w.cpp" " || headers"
		echo "build 7.so: link g.o h.o i.o j.o"; echo "build 8.so: link w.o k.o"
		echo "build c.o: cc $s/src/c.c"
		echo "build 1.so: link o.o p.o"; echo "build 2.so: link q.o m1.o m2.o"; echo "build 3.so: link r.o x.o t.o"; echo "build 4.so: link u.o c.o v.o"
		echo "build 5.so: link y.o z.o"; echo "build 6.so: link y.o x.o z.o"; echo "build prog: exe main.o 1.so 2.so 3.so 4.so 5.so 7.so 8.so"
	} > "$W/w/b/build.ninja"
	cd - > /dev/null || exit 1
}
late; build > "$W/late.log" || cat "$W/late.log"; starts=$(run)
is "late files: the project works" "$(tail -1 <<< "$starts")" "14 1 13 1 3 3 1 5 1 1 1 1"
mv "$W/record" "$W/absolute"; "$BIN/alloy" learn --work "$W/w" --record "$W/record" --package a/b-1 --limit 1000 "$W/w/b" > "$W/late.log" 2>&1 || cat "$W/late.log"
leads() { awk -v f="$1.o" '/^group/ { g = ""; n = 0 } /^(member|lead)/ { gsub("\x27", ""); g = g " " ($1 == "lead" ? "[" $2 "]" : $2); if ($2 == f) print_it = 1 } /^(group|read)/ { if (print_it) print last; print_it = 0 } { last = g }' "$W/record" | tail -1; }
is "... a file that waits for more leads, and stays where it was" "$(leads p)" " o.o [p.o]"
is "... a source that is made late leads" "$(leads q)" " q.o [m1.o]"
is "... two sources that are made on their own are apart" "$(leads m2)" ""
is "... apart, if who waits longest can't lead" "$(leads t)$(leads r)" ""
is "... apart, if C code between them runs something before main" "$(leads u)$(leads v)" ""
is "... apart, if only one of two libraries has something between them" "$(leads y)$(leads z)" ""
is "... two groups side by side don't pass each other" "$(leads g)$(leads h)" " g.o [i.o] h.o [j.o]"
is "... apart, if who waits comes before who runs something" "$(leads w)$(leads k)" ""
for j in 32 1; do
	late; has "... with $j jobs: the record fits" "$(plan)" "8 files in 4 groups"
	(cd "$W/w/b" && ALLOY_DIR="$W/to" ninja -j$j > "$W/late.log" 2>&1) || tail -5 "$W/late.log"; is "... it does the same as without groups" "$(run)" "$starts"
	is "... no group was compiled file by file" "$(cat "$W/to/singly" 2>/dev/null)" ""; has "... and Ninja finds nothing that could be missing" "$(ninja -C "$W/w/b" -t missingdeps 2>&1)" "No missing dependencies on generated files found"
done
late; plan > /dev/null; ALLOY_CXX="$W/bin/clang++" singly "late files, and no group compiles" "on purpose" "$starts"
# The wrapper doesn't trust that it puts the files together as in the check.
late; plan > /dev/null; t=$(grep -l 'p[.]o' "$W"/to/*.task); { head -3 "$t"; tail -n +4 "$t" | tac; } > "$W/task"; cp "$W/task" "$t"; singly "a group in another order" "aren't put together as in the check" "$(tail -n +1 <<< "$starts")"
sed 's/^lead /member /; s/^alloy 3$/alloy 2/' "$W/record" > "$W/old"; mv "$W/old" "$W/record"; late; refused "a record of an older alloy" "isn't a record of this version"
mv "$W/absolute" "$W/record"

# The hook.
hook() { T="$W/T" WORKDIR="$W/w" CATEGORY=a PF=${PF-b-1} ALLOY="$BIN/alloy" ALLOY_ENABLE=${ENABLE-yes} ALLOY_ALLOWLIST="$W/allow" ALLOY_VERIFIED="$W/verified" bash -c 'einfo() { echo "info: $*"; }; ewarn() { echo "warn: $*"; }; . "$1/portage/alloy.bashrc"; alloy_start; echo "dir=[${ALLOY_DIR#$T}]"; [[ ! $LOG ]] || echo "$LOG" > "$ALLOY_DIR/singly"; alloy_report' _ "$ROOT" 2>&1; }
mkdir -p "$W/T" "$W/verified/a"; cp "$W/good" "$W/verified/a/b-1.txt"; cp "$W/good" "$W/verified/a/b-2.txt"; echo a/b-1 > "$W/allow"
fresh; has "hook: a listed package gets its groups" "$(hook)" "dir=[/alloy]"
has "hook: another version doesn't" "$(PF=b-2 hook)" "no groups, because a/b-2 isn't in"
is "hook: not turned on" "$(ENABLE= hook)" "dir=[]"
has "hook: says so if files were compiled one by one" "$(LOG="x.o: why" hook)" "warn: alloy: 1 groups were compiled file by file. The first: x.o: why"
echo '// more' >> "$W/w/src/common.h"; has "hook: a stale record is a warning" "$(hook)" "warn: alloy: building a/b-1 without groups. the record is stale"
echo "alloy.sh: $passed passed, $failed failed"; [[ $failed == 0 ]]
