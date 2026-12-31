#!/bin/bash
# Runs as root in the virtual system that tests/vm.sh starts. See there. The versions
# below have to be in this system's ebuild repository, and their sources in DISTDIR.
R=/var/log/hemod-vm; mkdir -p "$R"; exec 3> "$R/tests"
say() { echo "$*" >&3; echo "$*"; }
trap 'say "$passed passed, $failed failed"; tar -C "$R" -cf /dev/vdb . ; sync' EXIT
passed=0 failed=0
ok() { passed=$((passed + 1)); say "  ok    $1"; }
bad() { failed=$((failed + 1)); say "  FAIL  $1"; [[ -z ${2-} ]] || say "        $2"; }
is() { if [[ $2 == "$3" ]]; then ok "$1"; else bad "$1" "expected: $3 | got: ${2:0:400}"; fi; }
has() { if [[ $2 == *"$3"* ]]; then ok "$1"; else bad "$1" "expected to find: $3 | in: $(tail -c 400 <<<"$2")"; fi; }

SHARE=/usr/local/share/hemod P=/etc/portage
WIDGETS=kde-frameworks/kwidgetsaddons-6.32.0 SOLID=kde-frameworks/solid-6.32.0 ABSEIL=dev-cpp/abseil-cpp-20260107.1 OTHER=kde-frameworks/kio-6.32.0-r1
export LC_ALL=C.UTF-8 NO_COLOR=1
unset CC CXX

# Every compile that really uses a PCH is noted in $R/NAME.used, by a script that
# hemocc++ runs instead of clang++.
U=/tmp/hemod-used; mkdir -m 1777 $U
cat > /usr/local/bin/clang++-noted <<'C'
#!/bin/bash
# If it fails, hemocc++ repeats it without the PCH, but not if a signal ended it.
clang++ "$@" || { rc=$?; ((rc <= 128)) || kill -$((rc - 128)) $$; exit $rc; }
[[ " $* " != *" -include-pch "* || " $* " == *".empty.cpp "* ]] || echo "$PWD" >> /tmp/hemod-used/$UID
C
chmod 755 /usr/local/bin/clang++-noted
# m NAME ATOM...: emerge from source, as a user would. With --jobs, the output of the builds is only in Portage's own logs, in $R/NAME.d
m() { local log=$R/$1.log d=$R/$1.d; shift; mkdir -p "$d"; rm -f $U/*; chown portage:portage "$d"; PORTAGE_LOGDIR=$d emerge --oneshot --nodeps --quiet-build=n --color=n "${opts[@]}" "${@/#/=}" > "$log" 2>&1 < /dev/null; echo "$?" > "$log.rc"; cat $U/* > "${log%.log}.used" 2>/dev/null; }
rc() { cat "$R/$1.log.rc"; }; log() { cat "$R/$1.log"; }
said() { grep -rhoE 'hemod: [0-9]+ of [0-9]+ C\+\+ compiles can use a PCH' "$R/$1.d" | cut -d' ' -f2-4 | sort -u | paste -sd,; }
# used NAME ATOM...: how many compiles of each package used a PCH
used() { local n=$1 p; shift; for p; do grep -cF "/$p/" "$R/$n.used"; done | paste -sd,; }
# planned ATOM...: what the records say, as "85 of 92"
planned() { local p; for p; do sed -n 's/^plan *\([0-9]* of [0-9]*\) .*/\1/p' "$P/hemod.verified/$p.txt"; done | sort | paste -sd,; }
count() { local p; for p; do planned "$p" | cut -d' ' -f1; done | paste -sd,; }
# What a package installed: every file's checksum, without debug files
files() { local p; for p; do awk '$1 == "obj" { print $2 }' "/var/db/pkg/$p/CONTENTS" | grep -v '^/usr/lib/debug' | sort | xargs -d '\n' sha256sum; done; }
same() { is "$1" "$(diff "$R/$2.sums" <(files "${@:3}") | head -5)" ""; }
left() { find /dev/shm -mindepth 1 -maxdepth 1 -name 'hemod-*' | wc -l; }
use() { printf "=$WIDGETS $1\n=$SOLID $1\n=$ABSEIL $1\n=$OTHER $1\n" | sed 's/$/ date.conf/' > "$P/package.env/zz-hemod"; }
# in_scope NAME ATOM: emerge in its own cgroup, until its PCHs are ready
{ declare -f m; echo "R=$R U=$U opts=(); m \"\$@\""; } > /run/m.sh
in_scope() { systemd-run -q --scope --unit="$1" bash /run/m.sh "$1" "$2" & for _ in {1..1200}; do compgen -G '/dev/shm/hemod-*/index' > /dev/null && return; sleep 0.1; done; bad "$1: PCHs in time"; }

say "system: Portage $(portageq --version 2>/dev/null | head -1 | grep -o '[0-9.]*$'), $(clang++ --version 2>/dev/null | head -1 | cut -d' ' -f1-3), $(nproc) CPUs, FEATURES=$(portageq envvar FEATURES | tr ' ' '\n' | grep -xE 'ccache|sandbox|userpriv|usersandbox|network-sandbox|pid-sandbox|ipc-sandbox|parallel-install' | paste -sd,)"
mkdir -p $P/package.env $P/env
[[ -d $P/package.accept_keywords ]] && k=$P/package.accept_keywords/zz-hemod || k=$P/package.accept_keywords; printf '=%s **\n' $WIDGETS $SOLID $ABSEIL $OTHER >> $k
sed -i '/^MAKEOPTS=/d; /^EMERGE_DEFAULT_OPTS=/d' $P/make.conf; echo "MAKEOPTS=\"-j$(nproc)\"" >> $P/make.conf
echo "$ABSEIL abi_x86_32" | sed 's/^/=/' > $P/package.use/zz-hemod
echo 'SOURCE_DATE_EPOCH="1767225600"' > $P/env/date.conf # so that builds can be compared
printf 'CC="clang"\nCXX="clang++"\n' > $P/env/clang.conf

# 1. Clang alone, without anything of hemod's in /etc/portage
use clang.conf; m clang $WIDGETS $SOLID $ABSEIL
is "Clang alone: three packages build" "$(rc clang)" 0
files $WIDGETS > "$R/widgets.sums"; files $SOLID > "$R/solid.sums"; files $ABSEIL > "$R/abseil.sums"
files $WIDGETS $SOLID $ABSEIL > "$R/all.sums"

# 2. Turned on as the README says, with the records that come with hemod. They were
# made on a system with more packages. libstdc++ uses the headers of some if they are
# there, so the records don't fit here.
echo "source $SHARE/bashrc" >> $P/bashrc
sed 's/^HEMOD_REAL_CXX=.*/HEMOD_REAL_CXX="clang++-noted"/' $SHARE/hemod.conf > $P/env/hemod.conf; cp $SHARE/hemod.allow $P/; cp -r $SHARE/verified $P/hemod.verified
grep -qx $ABSEIL $P/hemod.allow || echo $ABSEIL >> $P/hemod.allow
use hemod.conf; m foreign $WIDGETS
is "a record from another system: builds" "$(rc foreign)" 0
has "... without a PCH, and says that the record is stale" "$(log foreign)" "hemod: the record of $WIDGETS is stale"
say "        $(grep -m1 -A1 'is stale, so' "$R/foreign.log" | tail -1)"
is "... no compile used one" "$(used foreign $WIDGETS)" 0
same "... the same files" widgets $WIDGETS

# Records of its own, made by a normal user
for p in $WIDGETS $SOLID $ABSEIL; do
	n=${p%-[0-9]*}; e=$(portageq get_repo_path / gentoo)/$n/${p#*/}.ebuild
	runuser -u tester -- /home/tester/hemod/tests/compare-package.sh --record "$e" > "$R/compare-${p#*/}.log" 2>&1 < /dev/null
	is "compare-package.sh --record $p" "$(tail -1 "$R/compare-${p#*/}.log" | grep -o '[0-9]* failed')" "0 failed"
done
rm -r $P/hemod.verified; cp -r /home/tester/hemod/verified $P/hemod.verified; cp -r $P/hemod.verified "$R/"

opts=(--jobs=3); m on $WIDGETS $SOLID $ABSEIL; opts=()
is "with its own records, three packages at once: they build" "$(rc on)" 0
is "... with the PCHs of the records" "$(said on)" "$(planned $WIDGETS $SOLID $ABSEIL)"
is "... and as many compiles really used one" "$(used on $WIDGETS $SOLID $ABSEIL)" "$(count $WIDGETS $SOLID $ABSEIL)"
same "... and install exactly the same files" all $WIDGETS $SOLID $ABSEIL
is "... no sandbox violation" "$(cat "$R"/on.log $(find "$R/on.d" -type f) | grep -ci 'access violation')" 0
is "... nothing left in /dev/shm" "$(left)" 0

# 3. A package that isn't in the list
m other $OTHER
is "not in the allowlist: builds" "$(rc other)" 0
is "... without a PCH" "$(said other) $(used other $OTHER)" " 0"

# 4. No room in /dev/shm
mount -o remount,size=20M /dev/shm; m small $WIDGETS
is "/dev/shm with room for no PCH: builds" "$(rc small) $(used small $WIDGETS)" "0 0"
same "... the same files" widgets $WIDGETS
is "... nothing left" "$(left)" 0
head -c 20M /dev/zero > /dev/shm/filler 2>/dev/null; m full $WIDGETS
is "/dev/shm completely full: builds" "$(rc full) $(used full $WIDGETS)" "0 0"
same "... the same files" widgets $WIDGETS
rm -f /dev/shm/filler; mount -o remount,size=50% /dev/shm
is "... nothing left" "$(left)" 0

# 5. Builds that are stopped or killed
in_scope stopped $SOLID; systemctl kill -s TERM stopped.scope; wait
is "stopped with SIGTERM: cleans up" "$(sleep 1; left)" 0
in_scope killed $SOLID; systemctl kill -s KILL killed.scope; wait
is "killed, emerge and all: leaves its directory" "$(sleep 1; left)" 1
m next $WIDGETS
is "... which the next build removes" "$(rc next) $(left)" "0 0"
is "... and uses its PCHs" "$(used next $WIDGETS)" "$(count $WIDGETS)"
same "... and it installs the same files" widgets $WIDGETS

# 6. Something on the system changed after the record was made
h=$(awk '$1 == "read" && $3 ~ "^/usr/include/" { print $3; exit }' $P/hemod.verified/$WIDGETS.txt); cp -a "$h" /root/header; echo "/* updated */" >> "$h"
m stale $WIDGETS; cp -a /root/header "$h"
is "a changed system header ($h): builds" "$(rc stale)" 0
has "... without a PCH, and says why" "$(log stale)" "hemod:   $h changed"
is "... no compile used one" "$(used stale $WIDGETS)" 0
same "... the same files" widgets $WIDGETS
m again $WIDGETS
is "... changed back: PCHs again" "$(used again $WIDGETS)" "$(count $WIDGETS)"

# 7. hemod removed, but not from /etc/portage
mv $SHARE /root/share; use clang.conf; m gone $WIDGETS
is "hemod's files are gone, bashrc still names them: other builds work" "$(rc gone)" 0
mv /root/share $SHARE; use hemod.conf; mv /usr/local/bin/hemocc++ /root/; m nowrapper $WIDGETS; mv /root/hemocc++ /usr/local/bin/
has "no hemocc++: stops with a clear message" "$(rc nowrapper) $(log nowrapper)" 'hemod is enabled for this package, but "hemocc++" can'
is "no compile failed with a PCH and was repeated, in any of these builds" "$(find "$R" -path '*.d/*' -type f -exec cat {} + | grep -c 'failed with a PCH')" 0
is "nothing left in /dev/shm at the end" "$(left)" 0
dmesg --level=err,crit,alert,emerg > "$R/dmesg" 2>&1
say "all checks were made"
