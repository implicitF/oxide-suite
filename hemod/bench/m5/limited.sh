#!/bin/bash
# Runs a command as if this computer had fewer cores and less memory. Needs no root
# rights: the limits come from the user's own systemd.
#
#     limited.sh CORES MEMORY COMMAND...      for example: limited.sh 4 8G bench.sh FILE.ebuild
#
# Each core comes with both of its threads, so 4 cores are 8 threads. If the processor
# has several L3 caches, the cores are from the one with the smallest, because the
# computers that hemod is for have little. FIRST overrides the first core to use.
# The command sees MEMORY in /proc/meminfo, and what it writes to /dev/shm counts.
#
# What this can't do: make the cores themselves slower, or the cache smaller.
cores=$1 memory=$2; shift 2
[[ $cores == [1-9]* && $memory == [1-9]*G && $# -gt 0 ]] || { echo "usage: limited.sh CORES MEMORY(G) COMMAND..."; exit 1; }
cpu=/sys/devices/system/cpu
kb() { local s; read -r s < "$cpu/cpu$1/cache/index3/size" && echo "${s%K}"; }
cpus() { python3 - "$1" <<'P'
import sys
for part in open(sys.argv[1]).read().strip().split(","):
    a, _, b = part.partition("-")
    print(*range(int(a), int(b or a) + 1), sep="\n")
P
}
if [[ -z $FIRST ]]; then
	FIRST=0; for c in $(cpus $cpu/online); do (( $(kb "$c") < $(kb "$FIRST") )) && FIRST=$c; done
fi
l3=$cpu/cpu$FIRST/cache/index3/shared_cpu_list; [[ -e $l3 ]] || l3=$cpu/online
list=() n=0; for c in $(cpus "$l3"); do # both threads of a core at once, however they are numbered
	((n < cores && c >= FIRST)) && [[ " ${list[*]} " != *" $c "* ]] || continue
	mapfile -t -O ${#list[@]} list < <(cpus $cpu/cpu$c/topology/thread_siblings_list); n=$((n + 1))
done
((n == cores)) || { echo "limited.sh: only $n cores share the L3 cache of processor $FIRST"; exit 1; }
info=$(mktemp) || exit 1; trap 'rm -f "$info"' EXIT
sed "s/^\(MemTotal\|MemFree\|MemAvailable\): .*/\1:       $((${memory%G} * 1024 * 1024)) kB/" /proc/meminfo > "$info"
echo "limited to processors $(IFS=,; echo "${list[*]}"), $(kb "$FIRST" 2>/dev/null || echo 0) KB of L3 cache, $memory of memory" >&2
LIMITED=1 systemd-run --user --quiet --scope -p MemoryMax="$memory" -p MemorySwapMax=2G \
	taskset -c "$(IFS=,; echo "${list[*]}")" bwrap --dev-bind / / --ro-bind "$info" /proc/meminfo "$@"
