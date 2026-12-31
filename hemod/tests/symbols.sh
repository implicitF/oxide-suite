#!/bin/bash
# Tests symbols.py: it has to notice when a PCH changes what a function calls, and
# when dynamic symbols change or collide. Takes a few seconds.
. "$(dirname "$0")/lib.sh"
export LC_ALL=C CCACHE_DISABLE=1 HEMOD_REAL_CXX=clang++; unset HEMOD_DIR
build_hemod || exit 1
W=$(mktemp -d) && SHM=$(mktemp -d /dev/shm/hemodtest-XXXXXX) || exit 1
trap 'rm -rf "$W" "$SHM"' EXIT; cd "$W" || exit 1

# check SOURCE: plans it together with four sources that include <cmath> and
# <vector>, and prints what symbols.py says about it
check() {
	local d=$1; rm -rf p "$SHM/p"; mkdir -p p/b p/h "$SHM/p"; cp "$1" p/e.cpp
	for f in a b c d; do printf '#include <cmath>\n#include <vector>\nint %s(std::vector<int> &v) { return v[2]; }\n' $f > p/$f.cpp; done
	{ printf 'rule cxx\n  command = %s -O2 -MD -MF $out.d -c $in -o $out\n  depfile = $out.d\n  deps = gcc\n' "$BIN/hemocc++"
	  for f in a b c d e; do echo "build $f.o: cxx ../$f.cpp"; done; } > p/b/build.ninja
	"$PLAN" --dir "$SHM/p" --headers "$W/p/h" --work "$W/p" --build-dir "$W/p/b" -j 8 --no-record > p/log
	"$ROOT/tests/symbols.py" calls "$SHM/p" p/b; echo "rc $?"
}
# object FLAGS: does the object of e.cpp stay the same with the PCH?
object() { clang++ -O2 -w -c p/e.cpp -o e1.o; clang++ -O2 -w -include-pch "$SHM"/p/*.pch -c p/e.cpp -o e2.o; cmp -s e1.o e2.o && echo same || echo different; }

echo "calls"
printf '#include <vector>\nint e(std::vector<int> &v) { return v[1]; }\nconst char *s() { return "text"; }\n' > plain.cpp
out=$(check plain.cpp); has "nothing changes" "$out" "5 compiles with a PCH, "; has "... and it says so" "$out" ", 0 changed"$'\n'"rc 0"
mkdir p/data; echo "rule cxx" > p/data/build.ninja; out=$("$ROOT/tests/symbols.py" calls "$SHM/p" p/b p/data; echo "rc $?")
has "a broken build.ninja, such as a package's test data, is left out" "$out" "5 compiles with a PCH, "; has "... and does no harm" "$out" ", 0 changed"$'\n'"rc 0"
printf '#include <vector>\nstatic float fabs(float x) { return x < 0 ? -x : x; }\nfloat f(double v) { return fabs(v); }\n' > own.cpp
out=$(check own.cpp); has "a function that loses to one from the C library" "$out" "f(double): uses llvm.fabs.f64 with the PCH, and fabs(float)"; has "... fails" "$out" "rc 1"
is "... and the object differs too" "$(object)" different
printf '#include <vector>\nstatic float fabs(float x) { return __builtin_fabsf(x); }\nbool g(short v) { return fabs((double)v) != 0; }\n' > hidden.cpp
out=$(check hidden.cpp); has "the same, but hidden by the optimizer" "$out" "g(short): uses llvm.fabs.f64 with the PCH"; is "... so the object doesn't show it" "$(object)" same
printf '#include <vector>\ntemplate <class T, class = void> struct Has { static constexpr const char *is = "no"; };\ntemplate <class T> struct Has<T, decltype(void(fabs(T())))> { static constexpr const char *is = "yes"; };\nconst char *h() { return Has<double>::is; }\n' > visible.cpp
out=$(check visible.cpp); has "a template that asks what is visible" "$out" "rc 1"; has "... shows the text that changed" "$out" 'c"yes\00"'
check plain.cpp > /dev/null; sed -i 's/^build e.o.*//' p/b/build.ninja; out=$("$ROOT/tests/symbols.py" calls "$SHM/p" p/b; echo "rc $?")
has "a compile it can't find" "$out" "e.cpp: not found in the build directories"; has "... fails" "$out" "rc 1"
rm -f "$SHM/p/index"; printf 'hemod-index-2\nwork\t/w\t/w\n' > "$SHM/p/index"; has "an empty index fails" "$("$ROOT/tests/symbols.py" calls "$SHM/p" p/b; echo "rc $?")" "rc 1"

ir() { python3 - "$ROOT/tests" "$1" "$2" <<'P'
import sys
sys.path.insert(0, sys.argv[1]); sys.dont_write_bytecode = True
from symbols import references
a, b = (references(open(f).read()) for f in sys.argv[2:])
print("same" if a == b else "changed", len(a))
P
}
cat > n1.ll <<'L'
@.str = private unnamed_addr constant [2 x i8] c"a\00", align 1
@"_ZN1n3$_0E" = internal global ptr @"_ZNK1n3$_0clEv", align 8
define internal void @"_ZNK1n3$_0clEv"(ptr %0) #1 {
  call void @_Z4usedPKc(ptr @.str)
}
define internal void @"_ZNK1n3$_1clEv"(ptr %0) #1 {
  call void @_Z5otherv()
}
L
sed 's/3\$_0/4$_15/g; s/3\$_1/3$_0/g; s/@\.str/@.str.7/g' n1.ll > n2.ll; is "only the numbers of unnamed types and texts differ" "$(ir n1.ll n2.ll)" "same 3"
sed 's/_Z5otherv/_Z5thirdv/' n1.ll > n3.ll; is "one of two unnamed functions calls something else" "$(ir n1.ll n3.ll)" "changed 3"
printf 'define internal void @caller() {\n  call void @"_ZNK1n3$_0clEv"(ptr null)\n}\n' | cat n1.ll - > n4.ll; sed '/^define.*caller/,$s/_0clEv/_1clEv/' n4.ll > n5.ll
is "a function calls the other one of two unnamed functions" "$(ir n4.ll n5.ll) $(diff n4.ll n5.ll | grep -c '^>')" "changed 4 1"
sed 's/c"a/c"b/' n1.ll > n3.ll; is "another text" "$(ir n1.ll n3.ll)" "changed 3"
sed '/_1clEv/,/^}/d' n1.ll > n3.ll; is "one of two unnamed functions is gone" "$(ir n1.ll n3.ll)" "changed 3"

echo "exports"
lib() { local o=$1; shift; mkdir -p "${o%/*}"; printf '%s\n' "$1" | clang++ -shared -fPIC -x c++ - -x none "${@:2}" -Wl,-soname,"${o##*/}" -o "$o" 2>/dev/null; }
for v in one two; do lib $v/libdep.so 'int clash() { return 1; } int only() { return 2; }'; done
lib one/libown.so 'int only(); int mine() { return only(); }' one/libdep.so; cp one/libown.so two/
x() { "$ROOT/tests/symbols.py" exports one two; echo "rc $?"; }
out=$(x); has "the same libraries" "$out" "2 programs and libraries, "; has "... pass" "$out" " 0 changed, 0 also in a library they use"$'\n'"rc 0"
lib two/libown.so 'int only(); int mine() { return only(); } int more() { return 1; }' two/libdep.so
out=$(x); has "a new export" "$out" "libown.so: _Z4morev (T) only with hemod"; has "... fails" "$out" "rc 1"
for v in one two; do lib $v/libown.so 'int only(); int mine() { return only(); } int clash() { return 3; }' $v/libdep.so; done
has "a name that a library it uses has too" "$(x)" "libown.so: _Z5clashv is also in libdep.so"
rm two/libdep.so; has "a missing library fails" "$(x)" "libdep.so: only in one of the two builds"
finish
