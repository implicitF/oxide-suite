#!/bin/bash
# Runs as root in the virtual slower computer that tests/target.sh starts. See there.
# It only has records that another computer made for it.
R=/var/log/hemod-vm; mkdir -p "$R"; exec 3> "$R/tests"
say() { echo "$*" >&3; echo "$*"; }
trap 'say "$passed passed, $failed failed"; tar -C "$R" -cf /dev/vdb . ; sync' EXIT
passed=0 failed=0
is() { if [[ $2 == "$3" ]]; then passed=$((passed + 1)); say "  ok    $1"; else failed=$((failed + 1)); say "  FAIL  $1"; say "        expected: $3 | got: ${2:0:400}"; fi; }
SHARE=/usr/local/share/hemod P=/etc/portage
export LC_ALL=C.UTF-8 NO_COLOR=1; unset CC CXX
mapfile -t packages < <(cd /root/records && printf '%s\n' */*.txt | sed 's/\.txt$//'); SMALL=${packages[0]}
say "system: $(grep -m1 'model name' /proc/cpuinfo | cut -d: -f2-), $(nproc) threads, $(awk '/MemTotal/ { print int($2 / 1000000 + 0.5) }' /proc/meminfo) GB, $(portageq envvar CXXFLAGS), $(clang++ --version | head -1 | cut -d' ' -f1-3)"

U=/tmp/hemod-used; mkdir -m 1777 $U # as in tests/vm/inside.sh: notes the compiles that really use a PCH
cat > /usr/local/bin/clang++-noted <<'C'
#!/bin/bash
clang++ "$@" || { rc=$?; ((rc <= 128)) || kill -$((rc - 128)) $$; exit $rc; }
[[ " $* " != *" -include-pch "* || " $* " == *".empty.cpp "* ]] || echo "$PWD" >> /tmp/hemod-used/$UID
C
chmod 755 /usr/local/bin/clang++-noted
# m NAME ATOM: emerge from source. The seconds are in $R/NAME.s
m() { rm -f $U/*; local s=$SECONDS; emerge --oneshot --nodeps --quiet-build=n --color=n "=$2" > "$R/$1.log" 2>&1 < /dev/null; echo $? > "$R/$1.rc"; echo $((SECONDS - s)) > "$R/$1.s"; cat $U/* 2>/dev/null | wc -l > "$R/$1.used"; }
files() { awk '$1 == "obj" { print $2 }' "/var/db/pkg/$1/CONTENTS" | grep -v '^/usr/lib/debug' | sort | xargs -d '\n' sha256sum; }
stale() { grep -A1 'is stale, so' "$R/$1.log" | tail -1 | sed 's/^[ *]*//' | cut -c1-200; }
use() { printf "=%s $1 date.conf\n" "${packages[@]}" > $P/package.env/zz-hemod; }
mkdir -p $P/package.env $P/env; printf 'CC="clang"\nCXX="clang++"\n' > $P/env/clang.conf; echo 'SOURCE_DATE_EPOCH="1767225600"' > $P/env/date.conf # so that builds can be compared
cp $P/make.conf /root/make.conf; sed -i '/^MAKEOPTS=/d' $P/make.conf; echo "MAKEOPTS=\"-j$(nproc)\"" >> $P/make.conf

echo "source $SHARE/bashrc" >> $P/bashrc
sed 's/^HEMOD_REAL_CXX=.*/HEMOD_REAL_CXX="clang++-noted"/' $SHARE/hemod.conf > $P/env/hemod.conf
printf '%s\n' "${packages[@]}" > $P/hemod.allow; cp -r /root/records $P/hemod.verified
for p in "${packages[@]}"; do
	n=${p#*/}
	use clang.conf; m "$n-clang" "$p"; files "$p" > "$R/$n.sums"
	use hemod.conf; m "$n-hemod" "$p"
	is "$p builds, with and without hemod" "$(cat "$R/$n-clang.rc" "$R/$n-hemod.rc" | paste -sd' ')" "0 0"
	is "... the record from the other computer holds" "$(stale "$n-hemod")" ""
	is "... as many compiles used a PCH as it says" "$(cat "$R/$n-clang.used" "$R/$n-hemod.used" | paste -sd' ')" "0 $(sed -n 's/^plan *\([0-9]*\) of .*/\1/p' "/root/records/$p.txt")"
	is "... the installed files are the same" "$(diff "$R/$n.sums" <(files "$p") | head -5)" ""
	say "        $(cat "$R/$n-clang.s") s with Clang alone, $(cat "$R/$n-hemod.s") s with hemod, emerge and all"
done

# What a record must not survive, one change at a time
refused() { local n=$1 why; m "$n" $SMALL; is "$2: builds, without a PCH" "$(cat "$R/$n.rc" "$R/$n.used" | paste -sd' ')" "0 0"; why=$(stale "$n"); say "        $why"; [[ $why != *"$3"* ]] || why=named; is "... and says why" "$why" named; }
sed -i 's/-march=[^ "]*/-march=native/' $P/make.conf; refused native "-march=native" "flags"; sed -i "s/-march=native/$(grep -o -m1 -e '-march=[^ "]*' /root/make.conf)/" $P/make.conf
h=/usr/include/assert.h; cp -p $h /root/assert.h; echo '/* changed */' >> $h; refused header "another version of a system header" "assert.h"; cp -p /root/assert.h $h
m again $SMALL; is "everything as before: PCHs again" "$(cat "$R/again.used")" "$(sed -n 's/^plan *\([0-9]*\) of .*/\1/p' "/root/records/$SMALL.txt")"
is "nothing left in /dev/shm" "$(find /dev/shm -mindepth 1 -name 'hemod*' | wc -l)" 0
say "all checks were made"
