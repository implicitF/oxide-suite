#!/bin/bash
# Tests hemocc, hemocc++ and hemod-key on their own. Needs clang. Takes a few seconds.
. "$(dirname "$0")/lib.sh"
build_hemod || exit 1
W=$(mktemp -d) && trap 'rm -rf "$W"' EXIT && cd "$W" || exit 1

cat > show.c <<'C'
#include <stdio.h>
extern char **environ;
int main(int c, char **v) { for (int i = 0; i < c; i++) printf("[%s]", v[i]); puts("");
	for (char **e = environ; *e; e++) puts(*e); return 42; }
C
cat > spawn.c <<'C'
#include <spawn.h>
#include <stdio.h>
#include <sys/wait.h>
#include <time.h>
extern char **environ;
int main(int c, char **v) { struct timespec a, b; pid_t p; (void)c; clock_gettime(CLOCK_MONOTONIC, &a);
	for (int i = 0; i < 2000; i++) { if (posix_spawn(&p, v[1], 0, 0, v + 1, environ)) return 1; waitpid(p, 0, 0); }
	clock_gettime(CLOCK_MONOTONIC, &b);
	printf("%ld\n", ((b.tv_sec - a.tv_sec) * 1000000000L + b.tv_nsec - a.tv_nsec) / 2000 / 1000); }
C
echo 'int main(void) { return 0; }' > nop.c
printf '#include <unistd.h>\nint main(int c, char **v) { (void)c; execv(v[1], v + 1); return 1; }\n' > empty.c # a wrapper that does nothing
cc -o show show.c && cc -o spawn spawn.c && cc -O2 -o nop nop.c && cc -O2 -o empty empty.c || exit 1
mkdir p1 p2 && cp show p1/clang++ && cp show p1/clang && cp show p2/clang++ && cp show p2/other

echo "wrapper"
unset HEMOD_REAL_CC HEMOD_REAL_CXX CPATH CPLUS_INCLUDE_PATH CLANG_NO_DEFAULT_CONFIG SOURCE_DATE_EPOCH CCC_OVERRIDE_OPTIONS
run() { PATH=$W/p1:$W/p2:$PATH "$@" 2>&1 | head -1; }
is "hemocc++ runs clang++ with the same arguments" "$(run "$BIN/hemocc++" -c 'a b.cpp' '' '-DX="q r"' '*')" '[clang++][-c][a b.cpp][][-DX="q r"][*]'
is "hemocc runs clang" "$(run "$BIN/hemocc" x)" '[clang][x]'
is "HEMOD_REAL_CXX as a name" "$(HEMOD_REAL_CXX=other run "$BIN/hemocc++" x)" '[other][x]'
is "HEMOD_REAL_CXX as a path" "$(HEMOD_REAL_CXX=$W/p2/other run "$BIN/hemocc++" x)" "[$W/p2/other][x]"
is "HEMOD_REAL_CC doesn't affect C++" "$(HEMOD_REAL_CC=other run "$BIN/hemocc++" x)" '[clang++][x]'
PATH=$W/p1:$PATH "$BIN/hemocc++" >/dev/null; is "exit status is passed on" $? 42
is "environment is unchanged" "$(env -i A=1 "PATH=$W/p1" B=2 "$BIN/hemocc++" | tail -n +2 | tr '\n' ' ')" "A=1 PATH=$W/p1 B=2 "
out=$(HEMOD_REAL_CXX=missing-compiler "$BIN/hemocc++" -c a.cpp 2>&1); rc=$?
is "missing compiler: exit status" $rc 1
has "missing compiler: clear message" "$out" 'can'\''t find the real compiler "missing-compiler" in PATH; set HEMOD_REAL_CXX'
has "a path that doesn't exist" "$(HEMOD_REAL_CXX=/nope/clang++ "$BIN/hemocc++" 2>&1)" "is set to /nope/clang++, which isn't a program"
mkdir self && ln -s "$BIN/hemocc" self/clang++
is "skips itself in PATH, so it can't loop" "$(PATH=$W/self:$W/p1:$PATH timeout 5 "$BIN/hemocc++" x | head -1)" '[clang++][x]'
has "refuses a path to itself" "$(HEMOD_REAL_CXX=$W/self/clang++ timeout 5 "$BIN/hemocc++" 2>&1)" "points back to"

cp "$BIN/hemocc" self2 && mkdir c1 c2 && cp self2 c1/clang++ && cp self2 c2/clang++
has "copies of itself named clang++ can't loop" "$(PATH=$W/c1:$W/c2:$PATH timeout 5 "$BIN/hemocc++" 2>&1)" 'called as "clang++"'
ln -s "$BIN/hemocc" hemocc++-23; has "refuses names it doesn't support" "$(./hemocc++-23 2>&1)" 'called as "hemocc++-23"'
has "refuses a compiler with options" "$(HEMOD_REAL_CXX='clang++ -m32' "$BIN/hemocc++" 2>&1)" "can't find the real compiler"
[[ ${HEMOD_SHIM:-rust} != c ]] || yes "builds with the user's own CPPFLAGS" make -s -C "$ROOT/shim-c" B="$W/b" CPPFLAGS=-DX

echo "real compiler"
printf '#include <vector>\nint f(int n) { return (int)std::vector<int>(n).size(); }\n' > a.cpp; echo 'int g(void) { return 1; }' > b.c
for f in "-O2" "-O2 -g" "-O0 -fPIC"; do
	clang++ $f -c a.cpp -o a.o && mv a.o plain.o && "$BIN/hemocc++" $f -c a.cpp -o a.o
	yes "same C++ object with $f" cmp -s plain.o a.o
done
clang -O2 -c b.c -o b.o && mv b.o plain.o && "$BIN/hemocc" -O2 -c b.c -o b.o; yes "same C object" cmp -s plain.o b.o
is "source on standard input" "$(echo 'int x = __cplusplus > 0;' | "$BIN/hemocc++" -E -P -x c++ - )" "int x = $(clang++ -dM -E -x c++ /dev/null | awk '/__cplusplus/{print $3}') > 0;"
if [[ -e /usr/lib/ccache/bin/clang++ ]]; then
	export CCACHE_DIR=$W/ccache; unset CCACHE_DISABLE; hits() { ccache --print-stats | awk '/^direct_cache_hit|^preprocessed_cache_hit/{s+=$2} END{print s+0}'; }
	PATH=/usr/lib/ccache/bin:$PATH clang++ -O2 -c a.cpp -o c1.o; before=$(hits)
	PATH=/usr/lib/ccache/bin:$PATH "$BIN/hemocc++" -O2 -c a.cpp -o c1.o
	is "ccache: hemocc++ reuses what clang++ stored" "$before $(hits)" "0 1"
fi
# On a busy machine, starting any program takes longer, and a wrapper is one more. So
# this takes off the time of a wrapper that does nothing, from the same round. The middle
# one of three rounds counts.
own() { local e; e=$(./spawn "$W/empty" "$W/nop"); echo "$(($(HEMOD_REAL_CXX=$W/nop ./spawn "$BIN/hemocc++") - e)) $((e - $(./spawn "$W/nop")))"; }
read -r mine any < <(for _ in 1 2 3; do own; done | sort -n | sed -n 2p)
echo "        time per call: $mine microseconds, and $any for any wrapper"
yes "its own time per call is under 1 ms" test "$mine" -lt 1000

echo "key"
key() { local c=$1; shift; "$BIN/hemod-key" -- "$c" -MD -MF x.d "$@"; } # every compile that may use a PCH has these two
k=$(key hemocc++ -O2 -DA=1 -Iinc -c x.cpp -o x.o); K=${k%%$'\t'*}
is "matches the documented format" "$K" "$(printf '%s\0' hemod-key-1 "$(pwd -P)" CPATH CPLUS_INCLUDE_PATH CLANG_NO_DEFAULT_CONFIG "HOME=$HOME" SOURCE_DATE_EPOCH HEMOD_REAL_CXX -O2 -DA=1 -Iinc | sha256sum | cut -d' ' -f1)"
is "prints the source as written" "${k#*$'\t'}" x.cpp
long=$(printf 'x%.0s' {1..500}); is "arguments longer than a hash block" "$(key hemocc++ -c "-D$long" x.cpp | cut -f1)" "$(printf '%s\0' hemod-key-1 "$(pwd -P)" CPATH CPLUS_INCLUDE_PATH CLANG_NO_DEFAULT_CONFIG "HOME=$HOME" SOURCE_DATE_EPOCH HEMOD_REAL_CXX "-D$long" | sha256sum | cut -d' ' -f1)"
same() { local n=$1; shift; is "same key: $n" "$(key "$@" | cut -f1)" "$K"; }
same "another source and output" hemocc++ -O2 -DA=1 -Iinc -c other/y.cc -o y.o
same "dependency options" hemocc++ -O2 -DA=1 -Iinc -MP -MT x.o -MQ x.o -MF y.d -o x.o -c x.cpp
same "called through the wrapper" /usr/bin/hemocc++ -O2 -DA=1 -Iinc -o x.o -c x.cpp
differs() { local n=$1 r; shift; r=$("$@" | cut -f1); if [[ ${#r} == 64 && $r != "$K" ]]; then ok "different key: $n"; else bad "different key: $n" "got: $r"; fi; }
differs "extra macro" key hemocc++ -O2 -DA=1 -DB -Iinc -c x.cpp
differs "macro value" key hemocc++ -O2 -DA=2 -Iinc -c x.cpp
differs "missing macro" key hemocc++ -O2 -Iinc -c x.cpp
differs "option order" key hemocc++ -O2 -Iinc -DA=1 -c x.cpp
differs "include path" key hemocc++ -O2 -DA=1 -Iinc2 -c x.cpp
differs "hardening macro" key hemocc++ -O2 -DA=1 -Iinc -D_GLIBCXX_ASSERTIONS -c x.cpp
differs "split differently" key hemocc++ -O2 -D A=1 -Iinc -c x.cpp
differs "working directory" "$BIN/hemod-key" -C / -- hemocc++ -MD -MF x.d -O2 -DA=1 -Iinc -c x.cpp
differs "CPATH set but empty" env CPATH= "$BIN/hemod-key" -- hemocc++ -MD -MF x.d -O2 -DA=1 -Iinc -c x.cpp
mkdir real && ln -s real link
is "a link to the working directory gives the same key" "$("$BIN/hemod-key" -C link -- hemocc++ -MD -MF x.d -c x.cpp)" "$("$BIN/hemod-key" -C real -- hemocc++ -MD -MF x.d -c x.cpp)"
for v in CLANG_NO_DEFAULT_CONFIG SOURCE_DATE_EPOCH HOME HEMOD_REAL_CXX; do
	differs "$v" env "$v=1" "$BIN/hemod-key" -- hemocc++ -MD -MF x.d -O2 -DA=1 -Iinc -c x.cpp
done
refused() { local r=$1; shift; is "refused: $*" "$(key "$@")" "-"$'\t'"$r"; }
refused "not called as hemocc++" clang++ -c x.cpp
refused "not called as hemocc++" hemocc -c x.cpp
refused "not a C++ source file" hemocc++ -c x.c
refused "not a C++ source file" hemocc++ -c x.S
refused "more than one input file" hemocc++ -c x.cpp y.cpp
refused "not a plain compile to an object file" hemocc++ x.cpp -o x
refused "not a plain compile to an object file" hemocc++ -O2 -c
refused "an option is missing its value" hemocc++ -c x.cpp -o
refused "an option is missing its value" hemocc++ -c x.cpp -D
refused "an option is missing its value" hemocc++ -c x.cpp -MF
for o in "" "-MD" "-MF x.d" "-MD -MT x.o"; do is "refused: \"$o\" doesn't say everything that a compile reads" "$("$BIN/hemod-key" -- hemocc++ $o -c x.cpp)" "-"$'\t'"doesn't list what it reads, with -MD and -MF"; done
# Anything not on the list, including every known way around the safety rules.
for o in -MMD -E -S -M -MM -x - -- -### -emit-llvm -emit-ast --preprocess --assemble --precompile --analyze -Wp,-E \
	-include -includeconf.h --include=conf.h -imacros -Wp,-include,conf.h -Wp,-DA,-include,conf.h -Wp,-D -Wp,-DA,-U -Wp,-imacros,conf.h \
	-include-pch -emit-pch -fpch-codegen -Xclang -Xclang=-include --config=p.cfg --config-user-dir=x --no-default-config -mcpu=help -mtune=help -frounding-math -ftrapping-math \
	-fcheck-new -fcxx-exceptions -fno-cxx-module -fmodules -fmodule-file=x -fcxx-modules -fprebuilt-module-path=. -fsyntax-only -fplugin=x.so -fsanitize=undefined -fsanitize-ignorelist=x \
	-fprofile-use=x -save-temps --save-temps -save-temps=obj -no-integrated-cpp -mllvm -ObjC++ -ox.o -MFx.d -B/x --made-up; do
	is "refused: $o" "$(key hemocc++ -O2 "$o" -c x.cpp)" "-"$'\t'"has an option hemod doesn't know to be safe: $o"
done
for o in @x.modmap "-o @x" "-MF @x" "-MT @x" "-I @x" "-D @x" -I@x -D@x --sysroot=@x; do
	is "refused: $o" "$(key hemocc++ -O2 $o -c x.cpp)" "-"$'\t'"reads options from a file: ${o##* }"
done
is "refused: a line break in the file name" "$(key hemocc++ -c $'x\n0000\ty.cpp')" "-"$'\t'"a tab or line break in the file name"
is "refused: a tab in the file name" "$(key hemocc++ -c $'x\ty.cpp')" "-"$'\t'"a tab or line break in the file name"
is "a line break in an option still gives one line" "$(key hemocc++ $'-fbad\nKEY\tevil.cpp' -c t.cpp)" "-"$'\t'"has an option hemod doesn't know to be safe: -fbad?KEY?evil.cpp"
is "refused: CCC_OVERRIDE_OPTIONS" "$(CCC_OVERRIDE_OPTIONS='+-DX' key hemocc++ -c x.cpp)" "-"$'\t'"CCC_OVERRIDE_OPTIONS is set"
for v in CPATH CPLUS_INCLUDE_PATH; do is "refused: $v" "$(env "$v=/x" "$BIN/hemod-key" -- hemocc++ -c x.cpp)" "-"$'\t'"CPATH or CPLUS_INCLUDE_PATH is set"; done
accepted() { local r; r=$(key "$@"); if [[ $r == ????????????????????????????????????????????????????????????????$'\t'* ]]; then ok "accepted: ${*:0:60}"; else bad "accepted: $*" "$r"; fi; }
# The real flags of kde-frameworks/kwidgetsaddons on this kind of system.
accepted hemocc++ -DKF6WidgetsAddons_EXPORTS -DQT_DEPRECATED_WARNINGS_SINCE=0x70000 -I/b/src -isystem /usr/include/qt6 -DQT_NO_DEBUG \
	-march=znver5 -mno-rdseed -mshstk -O2 -pipe -fno-operator-names -fno-exceptions -Wno-gnu-zero-variadic-macro-arguments -Wall \
	-Werror=undef -Wdate-time -pedantic -fdiagnostics-color=always -std=c++20 -fPIC -fvisibility=hidden -fvisibility-inlines-hidden \
	-fno-direct-access-external-data -MD -MT a.o -MF a.d -o a.o -c /s/a.cpp
accepted hemocc++ -fno-cxx-modules -fno-check-new -fno-cxx-exceptions -c a.cc
accepted hemocc++ -fno-rounding-math -mno-rtm -DMAIL=me@example.org -mfpmath=sse -fpermissive -g -ggdb3 -Wp,-D_FORTIFY_SOURCE=3,-UX -flto=thin -fstack-protector-strong -pthread -D_GLIBCXX_ASSERTIONS -c a.cc
# Every listed option must be one Clang knows. A typo here would only cost speed, but should not go unnoticed.
yes "options that take a value agree with Clang" test -z "$(touch value.cpp real.cpp; for o in -D -U -I -isystem -iquote -idirafter; do
	clang++ -### -c "$o" value.cpp real.cpp 2>&1 | grep '"-main-file-name" "value.cpp"'; done)"

echo "keys for the planner"
is "--flags lists what the key covers, and nothing else" "$("$BIN/hemod-key" --flags -- hemocc++ -O2 -MD -MF x.d -I inc -DA='b c' -o x.o -c x.cpp | tr '\0' '|')" "-O2|-I|inc|-DA=b c|"
"$BIN/hemod-key" --flags -- hemocc++ -O2 -E x.cpp >/dev/null 2>&1; is "--flags fails for a refused compile" $? 2
record() { local d=$1; shift; printf '%s\0' "$d" $# "$@"; }
one=$("$BIN/hemod-key" -C /tmp -- hemocc++ -O2 -MD -MF x.d -c x.cpp)
is "--batch gives the same keys, in order" "$({ record /tmp hemocc++ -O2 -MD -MF x.d -c x.cpp; record /tmp hemocc++ -E x.cpp; record / hemocc++ -O2 -MD -MF x.d -c x.cpp; } | "$BIN/hemod-key" --batch)" \
	"$one"$'\n'"$("$BIN/hemod-key" -C /tmp -- hemocc++ -E x.cpp)"$'\n'"$("$BIN/hemod-key" -C / -- hemocc++ -O2 -MD -MF x.d -c x.cpp)"
is "--batch without input prints nothing" "$("$BIN/hemod-key" --batch < /dev/null)" ""
no "--batch refuses half a record" bash -c 'printf "/tmp\0003\0hemocc++\0" | "$1" --batch 2>/dev/null' _ "$BIN/hemod-key"

echo "using a PCH"
cat > logs <<'C'
#!/bin/bash
echo compile >> "$LOG.all"
[[ $* != *-include-pch* || -z $DURING ]] || { echo pch >> "$LOG"; clang++ "$@" && eval "$DURING"; exit; }
[[ $* != *-include-pch* ]] || { echo pch >> "$LOG"; echo "[$CCACHE_DISABLE] [${CCACHE_NODISABLE-none}] [$CCACHE_SLOPPINESS] [${CCACHE_PREFIX-none}]" >> "$LOG.ccache"; [[ -z $KILLME ]] || kill -$KILLME $$; [[ -z $FAILPCH ]] || { echo "x.cpp:1:1: error: only with the PCH" >&2; exit 1; }; }
exec clang++ "$@"
C
chmod +x logs; export LOG=$W/uses HEMOD_REAL_CXX=$W/logs CCACHE_DISABLE=1; H="$BIN/hemocc++ -O2 -MD -MF a.d"
echo 'int use(const std::vector<int> &v) { return (int)v.size(); }' > needs.cpp # compiles only with the PCH
echo '#include <vector>' > u.h; mkdir d; k=$("$BIN/hemod-key" -- $H -c a.cpp | cut -f1)
clang++ -O2 -Xclang -fno-pch-timestamp -c -x c++-header u.h -MD -MF d/$k.pch.d -o d/$k.pch
index() { { printf 'hemod-index-2\nwork\t%s\t%s\n' "$W" "$W"; printf "$k\t%s\t${sum:--}\n" "$@"; } > d/index; rm -f "$LOG"* d/failed d/changed; } # "-" is for tests without a record
uses() { cat "$LOG" 2>/dev/null | wc -l; }
index a.cpp needs.cpp; $H -c a.cpp -o plain.o; HEMOD_DIR=d $H -c a.cpp -o a.o
is "a listed compile uses the PCH, and gives the same object" "$(uses) $(cmp plain.o a.o && echo same)" "1 same"
index a.cpp needs.cpp; HEMOD_DIR=d $H -c needs.cpp -o n.o; is "the PCH is really read" "$? $(uses)" "0 1"
index a.cp aa.cpp; HEMOD_DIR=d $H -c a.cpp -o a.o; is "a source that isn't listed doesn't" "$(uses)" 0
index a.cpp; cp a.cpp a.cp; HEMOD_DIR=d $H -c a.cp -o a.o; is "a source whose name is the start of a listed one doesn't" "$(uses)" 0
index a.cpp; HEMOD_DIR=d $H -DX -c a.cpp -o a.o; is "other flags don't" "$(uses)" 0
index a.cpp; HEMOD_DIR=d $H -E a.cpp > /dev/null; is "other modes don't" "$(uses)" 0
index a.cpp; sed -i 1s/2/1/ d/index; HEMOD_DIR=d $H -c a.cpp -o a.o; is "an index of another version doesn't" "$(uses)" 0
: > d/index; HEMOD_DIR=d $H -c a.cpp -o a.o; is "an empty index doesn't" "$(uses)" 0
index a.cpp; HEMOD_DIR=d HEMOD_REAL_CC=$W/logs "$BIN/hemocc" -O2 -c a.cpp -o a.o; is "hemocc doesn't" "$(uses)" 0
rm d/index; HEMOD_DIR=d $H -c a.cpp -o a.o; is "no index: works" "$? $(uses)" "0 0"
index a.cpp; out=$(FAILPCH=1 HEMOD_DIR=d $H -c a.cpp -o a.o 2>&1); is "a compile that fails with the PCH runs again without it" "$? $(uses) [$out] $(cmp plain.o a.o && echo same)" "0 1 [] same"
is "... and is noted" "$(cat d/failed)" "a.cpp"$'\t'"error: only with the PCH"
index a.cpp; mkdir d/failed; out=$(FAILPCH=1 HEMOD_DIR=d $H -c a.cpp -o a.o 2>&1); is "... or not, without a word about it" "$? [$out] $(cmp plain.o a.o && echo same)" "0 [] same"; rmdir d/failed
index broken.cpp; echo 'int x = "";' > broken.cpp; out=$(HEMOD_DIR=d $H -c broken.cpp -o b.o 2>&1); is "a real error is shown once, with its exit status" "$? $(grep -c 'error: cannot init' <<<"$out")" "1 1"
index a.cpp; printf '#include <vector>\n#warning look\nint w;\n' > warn.cpp; index warn.cpp; has "warnings are passed on" "$(HEMOD_DIR=d $H -c warn.cpp -o w.o 2>&1)" "warning: look"
index a.cpp; rm -f a.o; ( KILLME=TERM HEMOD_DIR=d $H -c a.cpp -o a.o ) 2>/dev/null; is "a killed compile isn't repeated" "$? $(test -e a.o || echo none)" "143 none"
index a.cpp; ( unset CCACHE_DISABLE; CCACHE_NODISABLE=1 CCACHE_SLOPPINESS=locale CCACHE_PREFIX=distcc HEMOD_DIR=d $H -c a.cpp -o a.o ); is "ccache is off for a compile with a PCH, whatever the user set" "$(cat "$LOG.ccache")" "[1] [none] [locale] []"

echo "what a compile read"
# sum_reads DIR SOURCE LIST: what a record would say about a compile, from Clang's list of it, and the lines behind that.
sum_reads() { local f; mapfile -t f < <(sed '1s/^[^:]*: //; s/ \\$//' "$3" | tr -s ' ' '\n' | grep .); printf '%s\0' "$W/$1" "$W/d/$k.pch.d" ${#f[@]} "${f[@]}" | "$BIN/hemod-key" --reads "$W" "$W" "$W"; }
mkdir inc sys; echo "const char dir[] = \"$W/x\";" > inc/own.h; echo 'inline int rare() { return 1; }' > sys/rare.h
printf '#include <vector>\n#include <rare.h>\n#include "own.h"\n#if __has_include(<maybe.h>)\n#endif\nint f(std::vector<int> &v) { return v[1] + rare(); }\n' > r.cpp
K0=$k; I="-isystem $W/first -isystem $W/sys -Iinc"; k=$("$BIN/hemod-key" -- $H $I -c r.cpp | cut -f1); cp d/$K0.pch.d d/$k.pch.d; clang++ -O2 $I -Xclang -fno-pch-timestamp -c -x c++-header u.h -o d/$k.pch
clang++ -O2 $I -MD -MF r.d -c r.cpp -o right.o; sum_reads . r.cpp r.d > lines; sum=$(head -1 lines)
is "is every file outside the PCH, without the work directory" "$(sed 's/^[0-9a-f]\{64\} /SUM /' lines | tail -n +2 | sort)" $'SUM WORK/inc/own.h\nSUM WORK/r.cpp\nSUM WORK/sys/rare.h'
is "... and is the checksum of these lines" "$sum" "$(tail -n +2 lines | sha256sum | cut -d' ' -f1)"
is "... in which the work directory has a fixed name" "$(sed -n 's/ .*own.h//p' lines)" "$(printf 'const char dir[] = "\0WORK\0/x";\n' | sha256sum | cut -d' ' -f1)"
is "... and a file outside it has no checksum" "$(printf '%s\0' "$W" "$W/d/$k.pch.d" 2 sys/rare.h own.h | "$BIN/hemod-key" --reads "$W/inc" "$W/inc" "$W/inc" | tail -n +2)" $'- '"$W/own.h"$'\n- '"$W/sys/rare.h"
h() { rm -f r.o; eval "$BEFORE"; HEMOD_DIR=d $H $I $more -c r.cpp -o r.o 2> err; echo "$? $(uses) $(cmp -s right.o r.o && echo same) $(test -e d/index && echo index)$(test -e d/changed && echo " changed")"; }
index r.cpp; is "the same files: the PCH is used" "$(h)" "0 1 same index"
# another WHAT CHANGE: after this change, the compile has to be done again without the PCH, and no other one starts with it.
another() { cp -r inc sys r.cpp keep/; eval "$2"; clang++ -O2 $I -c r.cpp -o right.o 2>/dev/null; index r.cpp; is "$1: compiled again without the PCH, and the index is gone" "$(h)" "0 1 same  changed"; rm -rf inc sys first; cp -r keep/* .; rm -rf keep/*; }
mkdir keep
another "a new header hides an old one" 'mkdir first; echo "inline int rare() { return 2; }" > first/rare.h'
another "a header changed" 'echo "// more" >> inc/own.h'
has "... which is noted, with what the compile read" "$(head -1 d/changed) $(cut -d' ' -f2 d/changed | tail -n +2 | sort | tr '\n' ' ')" "r.cpp WORK/inc/own.h WORK/r.cpp WORK/sys/rare.h "
another "__has_include finds a file now" 'echo > sys/maybe.h'
another "the source changed" 'echo "int more;" >> r.cpp'
another "warnings come once, from the second compile" 'echo "#warning look" >> r.cpp'; is "... once" "$(grep -c 'warning: look' err)" 1
clang++ -O2 $I -c r.cpp -o right.o; index r.cpp; mv d/$k.pch.d x; is "no list for the PCH: the same" "$(h)" "0 1 same  changed"; mv x d/$k.pch.d
index r.cpp; is "a second work directory name: the same files" "$(sed -i "2s#.*#work\t/none\t$W#" d/index; h)" "0 1 same index"
index r.cpp; more=-MP; is "with rules for each header, from -MP: the same" "$(h) $(grep -c '^inc/own.h:' a.d)" "0 1 same index 1"; more=
# Without a check of the time, this keeps an object with rare() == 2, which nobody would get now.
cp sys/rare.h x; echo 'inline int rare() { return 2; }' > sys/rare.h; index r.cpp
is "a header that changes during the compile: again without the PCH, but others can use theirs" "$(DURING='cat x > sys/rare.h' h) $(wc -l < "$LOG.all")" "0 1 same index 2"
echo 'inline int rare() { return 2; }' > sys/rare.h; index r.cpp; is "... also if another file takes its place" "$(DURING='mv x sys/rare.h' h) $(wc -l < "$LOG.all")" "0 1 same index 2"
is "a header made right before the compile is no such case" "$(for _ in {1..20}; do cp inc/own.h x; cp x inc/own.h; index r.cpp; echo "$(h) $(wc -l < "$LOG.all")"; done | sort | uniq -c | xargs)" "20 0 1 same index 1"
# Since Linux 6.13, a file that somebody looked at since its last change gets the exact time, not the one of the last
# clock step. That clock can be some milliseconds behind, how many depends on luck. Here it is always 20.
cat > late.c <<'C'
#include <sys/syscall.h>
#include <time.h>
#include <unistd.h>
int clock_gettime(clockid_t c, struct timespec *t) { long n; if (c != CLOCK_REALTIME_COARSE) return (int)syscall(SYS_clock_gettime, c, t);
	syscall(SYS_clock_gettime, CLOCK_REALTIME, t); n = (t->tv_sec * 1000000000 + t->tv_nsec) / 4000000 * 4000000 - 20000000; t->tv_sec = n / 1000000000; t->tv_nsec = n % 1000000000; return 0; }
C
clang -O2 -shared -fPIC -o late.so late.c
own=$(< inc/own.h); is "... also if its time is exact" "$(export LD_PRELOAD=$W/late.so; for _ in {1..5}; do index r.cpp; echo "$(BEFORE='stat inc/own.h > /dev/null; echo "$own" > inc/own.h' h) $(wc -l < "$LOG.all")"; done | sort | uniq -c | xargs)" "5 0 1 same index 1"
index r.cpp; mkfifo pipe; cat pipe > got & more="-MF pipe" out=$(more="-MF pipe"; timeout 10 bash -c "HEMOD_DIR=d $H $I $more -c r.cpp -o r.o"; echo "$? $(uses)"); wait $!; is "a list that goes to a pipe: no PCH, and it doesn't hang" "$out $(grep -c 'r.cpp' got) $(ls d | grep -c 'index\|changed')" "0 0 1 1"
for f in - /dev/null; do index r.cpp; more="-MF $f"; is "... to $f: no PCH" "$(h > out; tail -1 out) $(grep -c '^r.o:' out)" "0 0 same index $([[ $f == - ]] && echo 1 || echo 0)"; done; more=
sum=; k=$K0
printf 'a\\ b.o c.o: x\\ y.h ../z.h \\\n  %s/./inc/../s\\#t$$.h\n\nx\\ y.h:\n' "$W" > odd.d; echo 'x' > 'x y.h'; echo > 's#t$.h'
is "odd names in a list, and phony rules after it" "$({ printf '%s\0' "$W/sub" "$W/none.d" 0; } | "$BIN/hemod-key" --reads "$W" "$W" "$W" 2>&1; printf '%s\0' "$W/sub" "$W/odd.d" 4 'x y.h' ../z.h "$W/s#t\$.h" /q/other.h | "$BIN/hemod-key" --reads "$W" "$W" "$W" | tail -n +2)" "hemod-key: can't read $W/none.d"$'\n'"- /q/other.h"
ln -s sys/deep linkdir; mkdir sys/deep; echo > sys/z.h; echo > z.h; sums() { printf 'a.o: %s\n' "$1" > l.d; printf '%s\0' "$W/inc" "$W/l.d" 1 ../z.h | "$BIN/hemod-key" --reads "$W" "$W" "$W" 2>&1 | grep -c "can't read"; }
is "a linked directory and .. in a list: refused if that is another file" "$(sums ../linkdir/../z.h) $(sums "$W/linkdir/../z.h") $(sums ../inc/../z.h) $(sums ./.././sys/deep/../../z.h)" "1 1 0 0"
no "a directory that isn't absolute is refused" bash -c 'printf "a\0/l\0000\0" | "$1" --reads /w /w /w 2>/dev/null' _ "$BIN/hemod-key"
is "a file that is gone" "$(printf '%s\0' "$W" "$W/odd.d" 1 gone.h | "$BIN/hemod-key" --reads "$W" "$W" "$W" 2>&1; echo $?)" "hemod-key: can't read $W/gone.h"$'\n'2
no "half a list is refused" bash -c 'printf "/w\0/l\0003\0a\0" | "$1" --reads /w /w /w 2>/dev/null' _ "$BIN/hemod-key"

echo "waiting for the planner"
index a.cpp; mkdir d/planning; exec {l}<d/planning/.; flock -x $l; ( exec {l}<&-; HEMOD_DIR=d $H -c a.cpp -o a.o; echo done > d/end ) & sleep 0.3
is "waits while the planner holds its lock" "$(cat d/end 2>/dev/null)" ""; ( HEMOD_DIR=d timeout 5 $H -E a.cpp > /dev/null ); is "... but not for a compile that can't use a PCH" $? 0
out=$(HEMOD_LONGEST_WAIT=1 HEMOD_DIR=d timeout 5 $H -c a.cpp -o a.o 2>&1); has "... but not for good, even if this compile holds the lock itself" "$? $out" "0 hemocc++: hemod-plan takes too long"
index a.cpp; exec {l}<&-; wait; is "... and goes on when it ends" "$(cat d/end) $(uses)" "done 1"
rm -r d/planning; mkfifo d/planning; ( HEMOD_DIR=d timeout 5 $H -c a.cpp -o a.o ); is "a pipe in place of the lock can't hang it" $? 0
if [[ -e /usr/lib/ccache/bin/clang++ ]]; then
	unset CCACHE_DISABLE; export CCACHE_DIR=$W/cc2 HEMOD_REAL_CXX=/usr/lib/ccache/bin/clang++; rm d/planning
	n=$("$BIN/hemod-key" -- $H -c a.cpp | cut -f1); mv d/$k.pch d/$n.pch; k=$n # the compiler is part of the key
	count() { ccache --print-stats | awk -v names=" $* " 'index(names, " " $1 " ") { n += $2 } END { print n + 0 }'; } # how often ccache counted these
	index a.cpp; for i in 1 2; do rm -f a.o; CCACHE_NODISABLE=1 HEMOD_DIR=d $H -c a.cpp -o a.o; done
	is "ccache: compiles with a PCH don't reach it" "$(count cache_miss direct_cache_hit preprocessed_cache_hit could_not_use_precompiled_header) $(cmp plain.o a.o && echo same)" "0 same"
	index other.cpp; for i in 1 2; do rm -f a.o; HEMOD_DIR=d $H -c a.cpp -o a.o; done
	is "ccache: a compile that isn't in the plan is cached, and found again" "$(count cache_miss) $(count direct_cache_hit) $(cmp plain.o a.o && echo same)" "1 1 same"
	index a.cpp; head -c 5000 d/$k.pch > half; mv -f half d/$k.pch; rm -f a.o; HEMOD_DIR=d $H -c a.cpp -o a.o
	is "ccache: the repeat without a damaged PCH finds it too" "$(count cache_miss) $(count direct_cache_hit) $(wc -l < d/failed) $(cmp plain.o a.o && echo same)" "1 2 1 same"
fi
finish
