#!/bin/bash
# Compares lockjaw with a fixed number of jobs when memory is short. Each build runs in its
# own control group with a memory limit and no swap, so the rest of the computer is safe.
#
#     tests/lockjaw-memory.sh [LIMIT_MB] [JOBS] [COUNT]
cd "$(dirname "$0")/.." || exit 1
LIMIT=${1:-4096} JOBS=${2:-16} COUNT=${3:-64} BIN=$PWD/target/release/lockjaw
W=$(mktemp -d /var/tmp/lockjaw-memory.XXXXXX) || exit 1; D=$(mktemp -d /dev/shm/lockjawtest-XXXXXX)
trap 'rm -rf --one-file-system "$W" "$D"' EXIT
# A stand-in for a compiler: grows to so many MB over a second, then works on for a while.
cat > "$W/job.py" <<'P'
import sys, time
mb, keep = int(sys.argv[1]), []
for _ in range(10):
    keep.append(bytearray(b"x") * (mb * 104857)); time.sleep(0.1)
time.sleep(0.5)
P
# Most compiles are small. Every fourth one is large.
{ printf 'all:'; for ((i = 0; i < COUNT; i++)); do printf ' t%d' $i; done; echo
  for ((i = 0; i < COUNT; i++)); do printf 't%d:\n\t@python3 -I %s/job.py %d && echo done\n' $i "$W" $((i % 4 == 3 ? 1000 : 150)); done; } > "$W/Makefile"
cat > "$W/run.sh" <<R
#!/bin/bash
cd "$W"
if [[ \$1 == lockjaw ]]; then
	out=\$("$BIN" join --dir "$D/pool\$2" --jobs $JOBS --watch \$\$ --report "$W/report\$2" \${3:+--expect "\$3"}) || exit 1
	MAKEFLAGS=" -j$JOBS --jobserver-auth=fifo:\${out#* }" make -k; rc=\$?
	"$BIN" leave \${out%% *}; exit \$rc
fi
make -k -j\$1
R
one() { # NAME ARGS...: how one way of building does
	local n=$1 s=$EPOCHREALTIME e rc log; shift; log=$W/log.${n//[^a-z0-9]/_}
	systemd-run --user --quiet --scope -p MemoryMax=${LIMIT}M -p MemorySwapMax=0 -p OOMPolicy=continue bash "$W/run.sh" "$@" > "$log" 2>&1; rc=$?; e=$EPOCHREALTIME
	printf '%-28s %5d.%d s   %3d of %d jobs finished   rc %d\n' "$n" $(((${e/./} - ${s/./}) / 1000000)) $(((${e/./} - ${s/./}) / 100000 % 10)) "$(grep -c '^done' "$log")" "$COUNT" $rc
	[[ $1 != lockjaw ]] || sed -n '2s/^/    /p' "$W/report$2"
}
echo "$COUNT jobs, a quarter of them 1000 MB and the rest 150 MB, with $LIMIT MB of memory:"
# They mostly sleep, and each has its own limit, so all can run at once.
(($(awk '/MemAvailable/ { print int($2 / 1024) }' /proc/meminfo) > LIMIT * 6)) || { echo "not enough memory for this test"; exit 1; }
one "fixed -j$JOBS" $JOBS & one "fixed -j$((JOBS / 2))" $((JOBS / 2)) & one "fixed -j$((JOBS / 4))" $((JOBS / 4)) &
{ one "lockjaw, first time" lockjaw 1; one "lockjaw, second time" lockjaw 2 "$(sed -n 1p "$W/report1")"; } &
wait
echo "left over: $(ls "$D" | wc -l)"
