# Sourced by bench/m4/bench.sh -p, after its builds: runs the planner alone in the
# configured package, with the package's record, as at the start of every build. If no
# build made a record, then without one, which leaves out checking it.
s=$W/stats; mkdir -p "$s/bin"
clang -O2 -Wall -Wextra -o "$s/bin/stats" "$ROOT/bench/m5/stats.c" || exit 1
for n in clang++ ninja sha256sum; do ln -s stats "$s/bin/$n"; done # what the planner runs through PATH
rm -rf "$B"; cp -a "$W/hemod" "$B"; dirs=(); while IFS= read -r d; do dirs+=(--build-dir "$d"); done < <(find "$B/work" -name build.ninja -type f -printf '%h\n')
record=(--record "$C/verified/$CAT/$PF.txt"); [[ -e ${record[1]} ]] || record=(--no-record)
for ((i = 0; i <= runs; i++)); do # the first one doesn't count
	d=$(readlink "$SHM")/planner; rm -rf "$d" "$s/headers"; mkdir "$d" "$s/headers"; memory_start
	HEMOD_STATS=$s/run.$i PATH=$s/bin:$PATH "$s/bin/stats" "$PLAN" --dir "$d" --headers "$s/headers" --work "$B/work" "${dirs[@]}" -j "$JOBS" "${record[@]}" > "$s/plan" 2>&1
	memory_end; echo "peak	${mem% *}" >> "$s/run.$i"
	[[ $(< "$s/plan") == [1-9]* ]] || { cat "$s/plan"; fail "the planner alone gave no PCH"; }
	rm -rf "$d"
done
rm "$s/run.0"; "$ROOT/bench/m5/planner.py" "$CAT/$PF" "$JOBS" "$out" "$s"/run.*
