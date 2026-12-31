#!/bin/bash
# Tests hemod-plan and hemocc++ together on small Ninja projects, with the real
# Clang. Needs clang and ninja. Takes about 15 seconds.
. "$(dirname "$0")/lib.sh"
export LC_ALL=C
build_hemod || exit 1
W=$(mktemp -d) && SHM=$(mktemp -d /dev/shm/hemodtest-XXXXXX) || exit 1
trap 'rm -rf "$W" "$SHM"' EXIT; cd "$W" || exit 1
unset HEMOD_DIR HEMOD_REAL_CC HEMOD_REAL_CXX; export CCACHE_DISABLE=1

# A compiler that notes which sources got a PCH.
mkdir log; cat > cxx <<C
#!/bin/bash
for a; do [[ \$a == *.cpp && \$a != *.empty.cpp ]] && f=\${a##*/}; [[ \$a == -include-pch ]] && p=1; done
[[ -z \$p || -z \$f ]] || touch "$W/log/\$f"
exec clang++ "\$@"
C
chmod +x cxx; export HEMOD_REAL_CXX=$W/cxx # for the plan too: it is part of the key

# project DIR FLAGS SOURCES...: a build.ninja that compiles them all
project() {
	local d=$1 flags=$2 s; shift 2; mkdir -p "$d/b"
	{ printf 'cxx = %s\nrule cxx\n  command = $cxx %s -MD -MF $out.d -c $in -o $out\n  depfile = $out.d\n  deps = gcc\n' "$BIN/hemocc++" "$flags"
	  printf 'rule gen\n  command = sleep 0.2; echo "#define _GLIBCXX_ASSERTIONS 1" > ../gen.h; cp ../gen.h ../untold.h\nbuild ../gen.h: gen\n'
	  for s; do printf 'build %s.o: cxx ../%s || ../gen.h\n' "${s%.cpp}" "$s"; done; } > "$d/b/build.ninja"
}
# plan DIR [OPTIONS]: plan it into $SHM/DIR
plan() { local d=$1; shift; mkdir -p "$SHM/$d" "$W/$d/headers"; "$PLAN" --dir "$SHM/$d" --headers "$W/$d/headers" --work "$W/$d" --build-dir "$W/$d/b" -j 8 "${@:---no-record}" > "$W/$d/plan.log" 2>&1; }
planned() { [[ -e $SHM/$1/index ]] && tail -n +3 "$SHM/$1/index" | cut -f2 | xargs -n1 basename | sort | tr '\n' ' '; }
sums() { (cd "$1/b" && sha256sum $(ls *.o | grep -vx timed.o)); }
clean() { rm -f "$1"/b/*.o "$1"/b/.ninja_* "$1/gen.h" "$1/untold.h"; }
build() { ninja -C "$1/b" -k 0 > "$1/log" 2>&1; }

echo "one trap for each safety rule"
mkdir one; cd one || exit 1
for f in a b c d e; do printf '#include <vector>\n#include <string>\n#include <map>\n#include "own.h"\nint %s(std::vector<int> &v, std::map<int, std::string> &m) { m[1] = "x"; return v[2] + v.back() + own(); }\n' $f > $f.cpp; done
printf '#pragma once\n#include <memory>\ninline int own() { return *std::make_unique<int>(3); }\n' > own.h
body='int f(std::vector<int> &v) { return v[2]; }'
# Each of these compiles to something else if the macro isn't seen by <vector>.
printf '#define _GLIBCXX_ASSERTIONS 1\n#include <vector>\n%s\n' "$body" > macro.cpp
printf '#include "config.h"\n#include <vector>\n%s\n' "$body" > config.cpp; echo '#define _GLIBCXX_ASSERTIONS 1' > config.h
printf '#include "sets.h"\n#include <vector>\n%s\n' "$body" > header.cpp; echo '#define _GLIBCXX_ASSERTIONS 1' > sets.h
printf '#include "gen.h"\n#include <vector>\n%s\n' "$body" > generated.cpp
printf '#include "untold.h"\n#include <vector>\n%s\n' "$body" > untold.cpp
printf '#define H "sets.h"\n#include H\n#include <vector>\n%s\n' "$body" > computed.cpp
# These would see names that they don't include.
printf '#ifdef NEVER\n#include <vector>\n#endif\n#if __has_include(<vector>) && defined _GLIBCXX_VECTOR\nint seen;\n#endif\nint none;\n' > unrelated.cpp
printf 'namespace n {\n#include <stddef.h>\n}\nn::size_t braces;\n' > braces.cpp
printf '#pragma clang optimize off\n#include <vector>\n#include <string>\nvoid f(std::vector<int> &v) { v.push_back(1); }\n' > pragma.cpp
printf '#ifdef A\n#else\n#include "deep.h"\n#endif\n#include <vector>\n%s\n' "$body" > hidden.cpp; echo '#include "sets.h"' > deep.h
printf '#include <vector>\n#ifdef _GLIBCXX_MAP\nint has_map;\n#endif\n%s\n' "$body" > tests.cpp
mkdir -p inc third; echo '#define _GLIBCXX_ASSERTIONS 1' > inc/opts.h; echo > third/opts.h # Clang takes the first one, whatever the order of the options
printf '#include <opts.h>\n#include <vector>\n%s\n' "$body" > order.cpp
printf '%%:define _GLIBCXX_ASSERTIONS 1\n#include <vector>\n%s\n' "$body" > digraph.cpp
printf '\357\273\277#define _GLIBCXX_ASSERTIONS 1\n#include <vector>\n%s\n' "$body" > mark.cpp # a byte order mark comes first
printf '#include "ui_own.h"\n#include <vector>\n%s\n' "$body" > ui.cpp; echo '#define _GLIBCXX_ASSERTIONS 1' > ui_own.h # not made from a .ui file
printf '#include <vector>\nconst char *built() { return __TIME__; }\n%s\n' "$body" > timed.cpp
printf '#include <vector>\n#include <iostream>\n%s\n' "$body" > stream.cpp; for i in 1 2 3; do cp stream.cpp stream$i.cpp; done
cd .. || exit 1
traps="macro config header generated untold computed unrelated braces pragma hidden tests order digraph mark ui"
project one "-O2 -isystem ../third -I../inc" one/{a,b,c,d,e}.cpp $(for t in $traps; do echo one/$t.cpp; done) one/stream{,1,2,3}.cpp
sed -i 's#\.\./one/#../#; s#^build one/#build #' one/b/build.ninja
sed -i "s#^rule gen#build timed.o: cxx ../timed.cpp || ../gen.h\n&#" one/b/build.ninja # not a trap: only ccache would give another object
build one; is "without a plan: no PCH is used" "$(ls log | wc -l)" 0; sums one > ref; no "the traps matter: these objects would differ" cmp -s one/b/macro.o one/b/a.o
clean one; yes "the plan succeeds" plan one
is "only safe sources are in the index" "$(planned one)" "a.cpp b.cpp c.cpp d.cpp e.cpp stream.cpp stream1.cpp stream2.cpp stream3.cpp "
no "<iostream> stays out of the PCH" grep -q iostream one/headers/*.h
yes "the other common headers are in it" grep -q '<vector>' one/headers/*.h
is "the index is read-only" "$(stat -c %a "$SHM/one/index")" 444
is "nothing else is left in /dev/shm" "$(ls "$SHM/one" | sed 's/^[0-9a-f]*\.pch/PCH/' | tr '\n' ' ')" "PCH index "
HEMOD_DIR=$SHM/one build one; is "each of them is compiled with the PCH" "$(ls log | tr '\n' ' ')" "$(planned one)"
is "every object is the same as without hemod" "$(sums one | diff ref - | wc -l)" 0
no "nothing had to be repeated" test -e "$SHM/one/failed"
cp "$SHM/one/index" index1; clean one; build one; rm -rf "$SHM/one"; plan one
yes "the same plan when the generated files already exist" cmp index1 "$SHM/one/index"
rm -rf "$SHM/one"; is "deleting the PCHs doesn't make Ninja rebuild" "$(ninja -C one/b -n | tail -1)" "ninja: no work to do."
# Each trap has to be real: with a hand-made index that lists it, the object changes or the compile is repeated.
plan one; key=$(sed -n 3p "$SHM/one/index" | cut -f1); { head -2 "$SHM/one/index"; for t in $traps; do printf '%s\t../%s.cpp\t-\n' "$key" $t; done; } > forced; mv -f forced "$SHM/one/index"
clean one; HEMOD_DIR=$SHM/one build one; differ=$(sums one | diff ref - | grep '^>' | awk '{print $3}'; cut -f1 "$SHM/one/failed" 2>/dev/null | xargs -rn1 basename)
for t in $traps; do has "the trap works: $t" "$differ" "$t."; done

echo "when things go wrong"
copy() { cp -r one "$1"; clean "$1"; rm -rf "${W:?}/$1/headers" "$SHM/$1"; }
same() { sums "$1" | diff ref - >/dev/null; }
( copy bad; plan bad; for p in "$SHM"/bad/*.pch; do head -c 5000 "$p" > half; mv -f half "$p"; done; HEMOD_DIR=$SHM/bad build bad; echo $? > bad/rc ) &
( copy gone; plan gone; rm "$SHM"/gone/*.pch; HEMOD_DIR=$SHM/gone build gone; echo $? > gone/rc ) &
( copy changed; plan changed; cp changed/own.h changed/own2; sed -i 's/(3)/(4)/' changed/own.h; HEMOD_DIR=$SHM/changed build changed; echo $? > changed/rc ) &
( copy inside; HEMOD_DIR=$SHM/inside; export HEMOD_DIR; mkdir -p "$SHM/inside/planning"; exec {l}<"$SHM/inside/planning/."; flock -x $l; plan inside; echo $? > inside/rc ) &
( copy tools; mkdir tools/bin; ln -s "$(type -P clang++)" tools/bin/; "$PLAN" --dir "$SHM" --headers "$W" --work "$W" --no-record > tools/none 2>&1; echo $? > tools/rc
  mkdir -p tools/headers "$SHM/tools"; PATH=$W/tools/bin "$PLAN" --dir "$SHM/tools" --headers "$W/tools/headers" --work "$W/tools" --build-dir "$W/tools/b" --no-record > tools/plan.log 2>&1; echo $? >> tools/rc ) &
wait
is "a damaged PCH: the build succeeds" "$(cat bad/rc)" 0; yes "a damaged PCH: same objects" same bad
is "a damaged PCH: each repeated compile is noted, with Clang's error" "$(grep -c 'error: ' "$SHM/bad/failed")" 9
is "a missing PCH: the build succeeds" "$(cat gone/rc)" 0; yes "a missing PCH: same objects" same gone
is "a project header that changes after the plan: the build succeeds" "$(cat changed/rc)" 0
is "a planner inside the build's own lock doesn't wait for itself" "$(cat inside/rc)" 0
is "no build directory, or no ninja: an error, no crash" "$(tr '\n' ' ' < tools/rc)" "0 1 "

echo "compile errors"
copy err; echo 'int broken = "text";' >> err/a.cpp; plan err; HEMOD_DIR=$SHM/err build err
is "an error in the source is shown once, and the rest is built" "$(grep -c 'error: cannot init' err/log) $(ls err/b/*.o | wc -l)" "1 24"
printf '#warning look\n' >> err/b.cpp; rm -f log/*; HEMOD_DIR=$SHM/err build err; has "warnings are shown" "$(cat err/log)" "warning: look"; yes "... with the PCH" test -e log/b.cpp

echo "the build doesn't wait longer than it has to"
( # a planner that is slow
	copy slow; mkdir -p "$SHM/slow/planning"; exec {l}<"$SHM/slow/planning/."; flock -x $l; rm -f log/*
	( sleep 1; plan slow ) & exec {l}<&-; HEMOD_DIR=$SHM/slow build slow; wait; ls log | wc -l > slow/used )
is "compiles wait for a slow planner" "$(cat slow/used)" 9; is "... without Ninja building them again later" "$(ninja -C slow/b -n | tail -1)" "ninja: no work to do."; yes "... and give the same objects" same slow
( # a planner that is killed
	copy killed; mkdir -p "$SHM/killed/planning"; exec {l}<"$SHM/killed/planning/."; flock -x $l
	sleep 60 & p=$!; exec {l}<&-; ( sleep 0.5; kill -9 $p ) & HEMOD_DIR=$SHM/killed timeout 30 ninja -C killed/b > killed/log 2>&1; echo $? > killed/rc ) 2>/dev/null
is "a killed planner frees the build" "$(cat killed/rc)" 0; yes "... with the same objects" same killed

echo "a full /dev/shm"
copy full; mkdir small
cat > full.sh <<S
mount -t tmpfs -o size=\$1 tmpfs small || exit 9
"$PLAN" --dir "$W/small" --headers "$W/full/headers" --work "$W/full" --build-dir "$W/full/b" -j 8 --no-record > full/plan.log 2>&1; echo "\$? \$(ls small | wc -l)"
HEMOD_DIR=$W/small ninja -C full/b > full/log 2>&1; echo \$?
S
for size in 4k 2m 16m; do
	mkdir -p full/headers; clean full; rm -f log/*; [[ $size == 16m ]] && want="0 2 0 9" what="room for the PCH" || want="0 0 0 0" what="no PCH, nothing left, and the build works"
	is "$size: $what" "$(unshare --map-root-user -m bash full.sh $size | tr '\n' ' ')$(ls log | wc -l)" "$want"; yes "$size: same objects" same full
	[[ $size == 16m ]] || has "$size: says why" "$(cat full/plan.log)" "No space left on device"
done

echo "headers that add code to every file"
mkdir -p adds sys; printf '#pragma once\nint start();\ntemplate <class T> struct Auto { static int id; };\ntemplate <class T> int Auto<T>::id = start();\ntemplate struct Auto<int>;\n' > sys/adds.h
printf '#pragma once\n#include <vector>\nconstexpr int counted = __COUNTER__;\n' > sys/counts.h
for h in adds counts; do
	mkdir -p $h; for f in a b c d; do printf '#include <%s.h>\n#include <vector>\n#include <string>\n%s\n' $h "$body" > $h/$f.cpp; done
	printf '#include <vector>\nint n() { return __COUNTER__; }\n%s\n' "$body" > $h/plain.cpp
	project $h "-O2 -isystem $W/sys" $h/{a,b,c,d,plain}.cpp; sed -i "s#\.\./$h/#../#; s#^build $h/#build #" $h/b/build.ninja
	build $h; sums $h > ref.$h; clean $h; plan $h; HEMOD_DIR=$SHM/$h build $h
	is "<$h.h>: no PCH, and the same objects" "$(planned $h)$(grep -c 'add something to every object' $h/plan.log) $(sums $h | diff ref.$h - | wc -l)" "1 0"
done
mkdir -p rare; printf '#pragma once\n#ifdef PATH_MAX\ninline int rare() { return 1; }\n#else\ninline int rare() { return 2; }\n#endif\n' > sys/rare.h; echo '#include <nowhere.h>' > sys/broken.h; echo '#error not here' > sys/stop.h
for f in a b c d; do printf '#include <limits.h>\n#include <vector>\n%s\n' "$body" > rare/$f.cpp; done
printf '#include <vector>\n#include <rare.h>\nint r() { return rare(); }\n%s\n' "$body" > rare/e.cpp
printf '#include <vector>\n#include <limits.h>\n#include <rare.h>\nint r() { return rare(); }\n%s\n' "$body" > rare/f.cpp
printf '#include <vector>\n#ifdef NEVER\n#include <broken.h>\n#endif\n%s\n' "$body" > rare/g.cpp
printf '#include <vector>\n#ifdef __linux__\n#include <rare.h>\nint r() { return rare(); }\n#endif\n%s\n' "$body" > rare/h.cpp
sed 's/broken/stop/' rare/g.cpp > rare/i.cpp
project rare "-O2 -isystem $W/sys" rare/{a,b,c,d,e,f,g,h}.cpp; sed -i "s#\.\./rare/#../#; s#^build rare/#build #" rare/b/build.ninja
build rare; sums rare > ref.rare; clean rare; plan rare
is "a rare header that tests a macro of the PCH: only with the header that sets it" "$(planned rare)" "a.cpp b.cpp c.cpp d.cpp f.cpp g.cpp "
HEMOD_DIR=$SHM/rare build rare; is "... and the same objects" "$(sums rare | diff ref.rare - | wc -l)" 0
sed -i 's#^build a.o#build i.o: cxx ../i.cpp || ../gen.h\n&#' rare/b/build.ninja; clean rare; plan rare
is "a rare header that doesn't work only costs its own source" "$(planned rare)" "a.cpp b.cpp c.cpp d.cpp f.cpp g.cpp "
mkdir -p checks; for f in a b c d; do printf '#include <chrono>\n#include <vector>\n%s\n' "$body" > checks/$f.cpp; done; printf '#include <vector>\n%s\n' "$body" > checks/plain.cpp
project checks "-O2 -std=c++20 -D_GLIBCXX_ASSERTIONS" checks/{a,b,c,d,plain}.cpp; sed -i "s#\.\./checks/#../#; s#^build checks/#build #" checks/b/build.ninja; plan checks
is "no PCH with libstdc++'s assertions" "$(planned checks)$(grep -c "checks libstdc++'s assertions" checks/plan.log)" 1
is "the test files are gone" "$(ls adds/headers | grep -c empty)" 0

echo "what the planner's programs see"
mkdir stub; printf '#!/bin/bash\necho "ninja [$HEMOD_DIR]" >> "%s/env"\nexec %s "$@"\n' "$W" "$(type -P ninja)" > stub/ninja
printf '#!/bin/bash\necho "clang [$HEMOD_DIR] $CCACHE_DISABLE" >> "%s/env"\nexec clang++ "$@"\n' "$W" > stub/cxx; chmod +x stub/*; copy env1
( unset CCACHE_DISABLE; PATH=$W/stub:$PATH HEMOD_REAL_CXX=$W/stub/cxx HEMOD_DIR=/nonexistent plan env1 )
is "no HEMOD_DIR, and no ccache for the PCH" "$(sort -u env | tr '\n' ' ')" "clang [] 1 ninja [] "

echo "debug info"
copy debug; sed -i "s/ -O2 / -O2 -g /" debug/b/build.ninja; plan debug
is "no PCH with -g, because it would change the debug info" "$(planned debug)$(grep -c "makes debug info" debug/plan.log)" 1

echo "several build directories, as a multilib package has"
y=-m32; echo '#include <vector>' | clang++ -m32 -fsyntax-only -x c++ - 2>/dev/null || y=-DY=1 # no 32-bit headers here
for d in x y; do
	mkdir -p "multi/$d"; cp one/{a,b,c,d,e}.cpp one/own.h "multi/$d/"; project "multi/$d" "-O2 $([[ $d == y ]] && echo "$y")" multi/$d/{a,b,c,d,e}.cpp
	sed -i "s#\.\./multi/$d/#../#; s#^build multi/$d/#build #" "multi/$d/b/build.ninja"; build multi/$d; sums multi/$d > ref.$d; clean multi/$d
done
mkdir -p "$SHM/multi" multi/headers; rm -f log/*; "$PLAN" --dir "$SHM/multi" --headers "$W/multi/headers" --work "$W/multi" --build-dir "$W/multi/x/b" --build-dir "$W/multi/y/b" -j 8 --no-record > multi/log
is "each set of flags gets its own PCH ($y)" "$(ls "$SHM"/multi/*.pch | wc -l) $(tail -n +3 "$SHM/multi/index" | wc -l)" "2 10"
for d in x y; do HEMOD_DIR=$SHM/multi build multi/$d; is "directory $d: every compile uses it, with the same objects" "$(ls log | wc -l) $(sums multi/$d | diff ref.$d - | wc -l) $(ls "$SHM/multi" | grep -c failed)" "5 0 0"; rm -f log/*; done

echo "records"
# Three headers outside the project: two that go in the PCH, and one that only a.cpp includes.
mkdir -p sys2 locked; printf '#pragma once\ninline int pick(int) { return 2; }\n' > sys2/common.h; printf '#pragma once\n#include <vector>\n' > sys2/second.h
printf '#pragma once\ninline int pick(long) { return 1; }\ninline int rare() { return 1; }\n' > sys2/rare.h
for f in a b c d e; do printf '#include <common.h>\n#include <second.h>\n#include "own.h"\n#include "made.h"\nint %s() { return pick(1) + own(); }\n' $f > locked/$f.cpp; done
echo 'inline int helper() { return 4; }' > locked/moc_helper.h; echo '#include "moc_helper.h"' >> locked/c.cpp # only named like a generated file
sed -i '1i #include <rare.h>' locked/a.cpp; echo 'int r() { return rare(); }' >> locked/a.cpp; sed -i '/made.h/d' locked/b.cpp
echo 'inline int own() { return 3; }' > locked/own.h; echo "#define TOP \"$W/locked\"" > locked/made.h # as configure does
project locked "-O2 -isystem $W/sys2" locked/{a,b,c,d,e}.cpp; sed -i 's#\.\./locked/#../#; s#^build locked/#build #' locked/b/build.ninja
# built DIR: builds it, and keeps that and what its compiles read in DIR.built and DIR.deps, for its record.
built() { build "$1"; { echo "build-dir $W/$1/b"; ninja -C "$1/b" -t deps; } > "$1.deps"; rm -rf "$1.built"; cp -r "$1" "$1.built"; }
lock() { clean "$1"; plan "$1" --deps "$W/$1.deps" --built "$W/$1.built" --write-record "$W/$2"; }
built locked
lock locked rec; is "a record is written" "$? $(planned locked)" "0 a.cpp b.cpp c.cpp d.cpp e.cpp "; cp "$SHM/locked/index" index2; cp "$SHM"/locked/*.pch.d locked.list
yes "it has every file that Clang read, and no path of this place" test "$(grep -c '^file .*sys2/\(common\|second\).h$' rec) $(grep -c '^read .* \(WORK/[a-e].cpp\|WORK/own.h\|WORK/made.h\|/.*/sys2/rare.h\)$' rec) $(grep -c "$W/locked" rec) $(grep -c 'gen.h' rec)" = "2 8 0 0"
is "... and for each source what its compile read, as hemocc++ will find it" "$(grep -cE '^source     [0-9a-f]{64} WORK/[a-e].cpp$' rec) $(grep -c '^made ' rec)" "5 0"
is "... and Clang itself, not only its small program" "$(grep -c '^program .*/libclang-cpp' rec) $(sed -n 's/^program    \([0-9a-f]*\) \(.*\)/\1  \2/p' rec | sha256sum -c 2>/dev/null | grep -c OK)" "1 $(grep -c ^program rec)"
rm -rf "$SHM/locked"; plan locked --record "$W/rec"; yes "the same plan with the record" cmp index2 "$SHM/locked/index"
mkdir else; cp -r locked else/; sed -i "s#$W/locked#$W/else/locked#" else/locked/made.h; clean else/locked; plan else/locked --record "$W/rec"
is "... also in another directory, with a date, and with a Clang that prints colours" "$(planned else/locked)$(rm -rf "$SHM/locked"; SOURCE_DATE_EPOCH=9 NO_COLOR=1 plan locked --record "$W/rec"; planned locked)" "a.cpp b.cpp c.cpp d.cpp e.cpp a.cpp b.cpp c.cpp d.cpp e.cpp "
printf '#!/bin/bash\nexec clang++ -DFROM_CONFIG "$@"\n' > config; sed 's/exec clang++/exec clang++ -march=x86-64-v3/' config > cpu; chmod +x config cpu
# drift NAME REASON COMMAND: change something in a copy, and plan and build it there
drift() {
	local n=$1 why=$2; mkdir -p "drift/$n"; cp -r locked rec sys2 "drift/$n/"; (
		cd "drift/$n" || exit 1; sed -i "s#$W/sys2#$W/drift/$n/sys2#g" locked/b/build.ninja rec; sed -i "s#$W/locked#$W/drift/$n/locked#" locked/made.h; clean locked
		a=$(printf '%s\0' "$PWD" "$W/locked.list" 4 locked/{a.cpp,own.h,made.h} sys2/rare.h | "$BIN/hemod-key" --reads "$PWD/locked" "$PWD/locked" "$PWD/locked" | head -1); sed -i "s#^source .* WORK/a.cpp#source     $a WORK/a.cpp#" rec # because of the other path to sys2
		eval "$3"; mkdir -p "$SHM/drift-$n" locked/headers; echo old > "$SHM/drift-$n/index"; echo old > "$SHM/drift-$n/x.pch"
		"$PLAN" --dir "$SHM/drift-$n" --headers "$PWD/locked/headers" --work "$PWD/locked" --build-dir "$PWD/locked/b" -j 4 --record "$PWD/rec" > log 2>&1; echo "$?" > rc; grep '^  stale: ' log > why
		HEMOD_DIR=$SHM/drift-$n ninja -C locked/b >> log 2>&1; sums locked > with; clean locked; env -u HEMOD_DIR ninja -C locked/b >> log 2>&1; sums locked | diff - with > differs ); }
cases=(
	"none||:"
	"patch|WORK/a.cpp changed|echo 'int more;' >> locked/a.cpp"
	"own|WORK/own.h changed|echo '// more' >> locked/own.h"
	"made|WORK/made.h changed|echo '#define MORE' >> locked/made.h"
	"outside|sys2/rare.h changed|sed -i 's/{ return 1; }\$/{ return pick(0); }/' sys2/rare.h"
	"inside|sys2/common.h changed|echo '// more' >> sys2/common.h"
	"gone|sys2/second.h is gone|rm sys2/second.h; sed -i '/second/d' locked/*.cpp"
	"more|sys2/new.h is new in a PCH|echo > sys2/new.h; echo '#include <new.h>' >> sys2/second.h; sed -i \"s/^file .*second.h/file       \$(sha256sum < sys2/second.h | cut -c1-64) \${PWD//\\//\\\\/}\\/sys2\\/second.h/\" rec"
	"helper|WORK/moc_helper.h changed|sed -i 's/4/5/' locked/moc_helper.h"
	"lto|other flags (new: |sed -i 's/ -O2 / -O2 -flto=thin /' locked/b/build.ninja"
	"flags|other flags (new: -O3; gone: -O2)|sed -i 's/ -O2 / -O3 /' locked/b/build.ninja"
	"config|other flags (new: -D, FROM_CONFIG)|export HEMOD_REAL_CXX=$W/config"
	"cpu|other flags (new: |export HEMOD_REAL_CXX=$W/cpu"
	"source|other sources that use a PCH (gone: WORK/e.cpp)|sed -i '/^build e.o/d' locked/b/build.ninja"
	"clang|another build of Clang with the same version (/|sed -i 's/^\(program    \)..../\10000/' rec"
	"version|Clang is now |sed -i 's/^compiler .*/compiler   clang version 1/' rec"
	"cut|the record isn't complete|sed -i '\$d' rec"
	"empty|the record has no lock|: > rec"
	"lost|the record can't be read|rm rec"
)
export HEMOD_REAL_CXX=$W/cxx; mkdir drift
for c in "${cases[@]}"; do IFS='|' read -r n why cmd <<<"$c"; drift "$n" "$why" "$cmd" & (( ++running % 6 )) || wait; done; wait
is "nothing changed: all get their PCH, and read the same" "$(cat drift/none/rc drift/none/why drift/none/differs) $(wc -l < "$SHM/drift-none/index") $(ls "$SHM/drift-none" | grep -c changed)" "0 7 0"
for c in "${cases[@]:1}"; do IFS='|' read -r n why cmd <<<"$c"
	has "drift ($n): says why" "$(cat "drift/$n/why")" "$why"
	is "... no PCH, nothing left, and the same objects as Clang alone" "$(cat "drift/$n/rc") $(ls "$SHM/drift-$n" | wc -l) $(wc -l < "drift/$n/differs") $(wc -l < "drift/$n/with")" "0 0 0 $([[ $n == source ]] && echo 4 || echo 5)"
done
# Two targets can compile the same source, with other headers. And CMake's own step reads all sources before that.
cp -r locked twice; clean twice; sed -i "s#$W/locked#$W/twice#" twice/made.h; printf '#ifdef TWICE\n#include "twice.h"\n#endif\n' >> twice/d.cpp; echo 'inline int twice() { return 5; }' > twice/twice.h; echo > sys2/tool.h
{ sed -n '/^rule cxx/,/deps = gcc/p' twice/b/build.ninja | sed 's/^rule cxx/rule two/; s/ -O2 / -O2 -DTWICE /'; for f in a b c d e; do echo "build two_$f.o: two ../$f.cpp || ../gen.h"; done
  printf 'rule auto\n  command = echo "x_autogen/stamp: ../a.cpp ../b.cpp ../c.cpp ../d.cpp ../e.cpp %s" > $out.d; touch $out\n  depfile = $out.d\n  deps = gcc\nbuild x_autogen/stamp: auto\nbuild ../gen.h2: phony x_autogen/stamp\n' "$W/sys2/tool.h"; } >> twice/b/build.ninja
ninja -C twice/b x_autogen/stamp a.o b.o c.o d.o e.o > twice/log 2>&1; built twice; lock twice rec.twice
is "a source in two targets: the record has what each of them reads, and nothing that only other steps read" "$(planned twice | wc -w) $(grep -c '^read .*WORK/twice.h' rec.twice) $(grep -c tool.h rec.twice) $(grep -c 'tool.h' twice.deps)" "10 1 0 1"
plan twice --record "$W/rec.twice"; rm -f log/*; HEMOD_DIR=$SHM/twice build twice; is "... and all read the same in a build" "$(ls log | wc -l) $(ls "$SHM/twice" | grep -c 'changed\|failed')" "5 0"; clean twice
echo '// more' >> twice/twice.h; plan twice --record "$W/rec.twice"; has "... and a change in either is noticed" "$(planned twice)$(< twice/plan.log)" "0 of 10 C++ compiles can use a PCH, because the package's record is stale"
# With fewer jobs there are fewer PCHs. That isn't drift, and each compile still has one that was compared.
for d in x y; do built multi/$d; done; cat multi/{x,y}.deps > deps.multi; mkdir multi.built; mv multi/{x,y}.built multi.built/; mv multi.built/x.built multi.built/x; mv multi.built/y.built multi.built/y
multi() { rm -rf "$SHM/multi"; mkdir "$SHM/multi"; "$PLAN" --dir "$SHM/multi" --headers "$W/multi/headers" --work "$W/multi" --build-dir "$W/multi/x/b" --build-dir "$W/multi/y/b" "$@" > multi/log; echo "$? $(ls "$SHM"/multi/*.pch 2>/dev/null | wc -l) $(grep -c stale multi/log)"; }
is "a record of two PCHs, made with one job" "$(multi -j 1 --deps "$W/deps.multi" --built "$W/multi.built" --write-record "$W/rec.multi") $(grep -c '^pch ' rec.multi)" "0 2 0 2"
is "... with two jobs both are used, with one job one, and it isn't stale" "$(multi -j 2 --record "$W/rec.multi"), $(multi -j 1 --record "$W/rec.multi")" "0 2 0, 0 1 0"
is "... --pchs sets the number instead, and 0 means as many as jobs" "$(multi -j 1 --pchs 2 --record "$W/rec.multi"), $(multi -j 2 --pchs 1 --record "$W/rec.multi"), $(multi -j 1 --pchs 0 --record "$W/rec.multi")" "0 2 0, 0 1 0, 0 1 0"
is "... but without the second directory, it is" "$("$PLAN" --dir "$SHM/multi" --headers "$W/multi/headers" --work "$W/multi" --build-dir "$W/multi/x/b" -j 2 --record "$W/rec.multi" | grep -c 'stale: no PCH any more for ')" 1
printf '#!/bin/bash\n[[ ! ${CCACHE_NODISABLE+set} && $CCACHE_DISABLE == 1 && ! ${CCACHE_PREFIX-none} ]] || echo "$*" >> %s/cached\nexec clang++ "$@"\n' "$W" > nocache; chmod +x nocache
rm -rf "$SHM/locked"; HEMOD_REAL_CXX=$W/nocache CCACHE_NODISABLE=1 plan locked --record "$W/rec"; is "the planner's own compiles never go to ccache" "$(planned locked | wc -w) $(cat cached 2>/dev/null)" "5 "
for a in "--deps $W/locked.deps" "--record $W/rec --no-record" "--write-record $W/x" "--write-record $W/x --deps $W/locked.deps" "--record rec"; do plan locked $a; is "options \"${a//$W\//}\": refused" "$? $(ls x 2>/dev/null)" "1 "; done

echo "what only shows during the build"
# Five sources that share headers, and r.cpp, which reads one more. After the comparison,
# that one asks if std::map is complete, which it only is through the PCH. So a wrong
# answer gives another object, without any message.
printf '#pragma once\ninline int rare() { return 1; }\n' > rare.h; inc='#include <vector>\n#include <string>\n'
use='int r(std::vector<int> &v, std::string &m) { m += "x"; return v[2] + rare(); }\n'
ask='namespace std { template <class K, class V, class C, class A> class map; }
template <class T, class = decltype(sizeof(T))> int pick(T *) { return 2; }
int pick(...);
using M = std::map<int, int, std::less<int>, std::allocator<std::pair<const int, int>>>;
inline int rare() { return pick(static_cast<M *>(nullptr)); }\n'
late() { # late NAME DEPFLAG [INPUTS]: such a project
	mkdir -p "$1"/{b,sys,local}
	for f in a b c d e; do printf '#include <vector>\n#include <string>\n#include <map>\nint %s(std::vector<int> &v, std::map<int, std::string> &m) { m[1] = "x"; return v[2] + v.back(); }\n' $f > "$1/$f.cpp"; done
	{ printf 'rule cxx\n  command = %s -O2 -isystem ../local -isystem ../sys -I.. -I. %s -MF $out.d -c $in -o $out\n  depfile = $out.d\n  deps = gcc\n' "$BIN/hemocc++" "$2"
	  for f in a b c d e; do printf 'build %s.o: cxx ../%s.cpp || r.o\n' $f $f; done; printf 'build r.o: cxx ../r.cpp%s\n' "$3"; } > "$1/b/build.ninja" # r.o first
}
late hides -MD; cp rare.h hides/sys/; printf "$inc#include <rare.h>\n$use" > hides/r.cpp
late found -MD; printf "$inc#if __has_include(<rare.h>)\n#include <rare.h>\n#else\ninline int rare() { return 1; }\n#endif\n$use" > found/r.cpp
late moc -MD ' | r.moc'; printf "$inc#include \"r.moc\"\n$use" > moc/r.cpp; printf 'rule moc\n  command = sh ../moc.sh > $out\nbuild r.moc: moc ../r.cpp\n' >> moc/b/build.ninja; echo 'cat ../../rare.h' > moc/moc.sh
late untold -MD ' | stamp'; printf "$inc#if 1\n#include \"untold.h\"\n#endif\n$use" > untold/r.cpp; printf 'rule gen\n  command = sh ../gen.sh; touch $out\nbuild stamp: gen\n' >> untold/b/build.ninja; echo 'cat ../../rare.h > ../untold.h' > untold/gen.sh
late linked -MD; mkdir -p linked/common/compat; ln -s common/compat linked/compat; echo '#include "../settings.h"' > linked/compat/rare.h; cp rare.h linked/settings.h; cp rare.h linked/common/; mv linked/common/{rare,settings}.h; printf "$inc#include \"compat/rare.h\"\n$use" > linked/r.cpp
late mmd -MMD; cp rare.h mmd/sys/; cp hides/r.cpp mmd/
wash() { rm -rf "$1"/b/{*.o,.ninja*,*.moc,stamp} "$1/untold.h"; }
change_hides() { printf "$ask" > hides/local/rare.h; }; change_found() { printf "$ask" > found/sys/rare.h; }
change_linked() { printf "$ask" > linked/common/settings.h; }; change_moc() { printf "$ask" > moc/next; echo 'cat ../next' > moc/moc.sh; }; change_untold() { printf "$ask" > untold/next; echo 'cat ../next > ../untold.h' > untold/gen.sh; }
for n in hides found moc untold linked mmd; do (
	wash $n; built $n; wash $n; plan $n --deps "$W/$n.deps" --built "$W/$n.built" --write-record "$W/$n.rec"; planned $n > $n/first; [[ $n != mmd ]] || exit
	rm -rf "$SHM/$n"; plan $n --record "$W/$n.rec"; HEMOD_DIR=$SHM/$n build $n; ls "$SHM/$n" | grep -c changed > $n/same
	rm -rf "$SHM/$n"; change_$n; wash $n; build $n; sums $n > $n/right; wash $n; plan $n --record "$W/$n.rec"; grep -c '^  stale' $n/plan.log > $n/stale; planned $n > $n/again; cp "$SHM/$n/index" $n/index
	mkdir $n/log2; sed "s#$W/log#$W/$n/log2#" cxx > $n/cxx; chmod +x $n/cxx # part of the key, so it needs its own plan
	rm -rf "$SHM/$n"; export HEMOD_REAL_CXX=$W/$n/cxx; plan $n --record "$W/$n.rec"; HEMOD_DIR=$SHM/$n build $n; sums $n | diff $n/right - | wc -l > $n/differs; ls $n/log2 | tr '\n' ' ' > $n/used; ls "$SHM/$n" | sed 's/^[0-9a-f]*[.]/KEY./' | sort | tr '\n' ' ' > $n/left
) & done; wait
all="a.cpp b.cpp c.cpp d.cpp e.cpp r.cpp "
says() { case $1 in hides) echo "a new header hides an old one";; found) echo "__has_include finds a new header";; moc) echo "a build step makes another file";; untold) echo "... also one that Ninja doesn't know about";; esac; }
for n in hides found moc untold; do
	is "$(says $n): the planner can't know yet" "$(cat $n/first $n/same $n/stale $n/again)" "$all"$'0\n0\n'"$all"
	is "... but the compile notices. All objects are as without hemod, and no later one uses the PCH" "$(cat $n/differs $n/used $n/left)" $'0\n'"r.cpp KEY.pch KEY.pch.d changed "
done
is "a header behind a linked directory and ..: Ninja names another one" "$(cat linked/first linked/stale linked/again) $(grep -c '^read .* WORK/settings.h$' linked.rec) $(grep -c 'common/settings.h' linked.rec)" "$all"$'0\n'"$all 1 0"
is "... so this compile never keeps its PCH, changed or not" "$(cat linked/same linked/differs linked/used linked/left)" $'1\n0\n'"r.cpp KEY.pch KEY.pch.d changed "
is "the record has what the build makes" "$(sed -n 's/^made       [0-9a-f]\{64\} //p' moc.rec untold.rec | tr '\n' ' ')$(grep -c '^made' hides.rec)" "WORK/b/r.moc WORK/untold.h 0"
is "with -MMD, which leaves out system headers: no PCH at all" "$(cat mmd/first)$(grep -c "6, has an option hemod doesn't know to be safe: -MMD" mmd/plan.log)" 1
finish
