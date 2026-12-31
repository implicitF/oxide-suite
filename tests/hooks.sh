#!/bin/bash
# Tests how the hooks get along with the user's own and with other tools' over several phases.
# Portage saves all functions after each phase, and loads them and then bashrc for the next.
cd "$(dirname "$0")/.." || exit 1
W=$(mktemp -d /var/tmp/oxide-hooks.XXXXXX) || exit 1; trap 'rm -rf --one-file-system "$W"' EXIT
passed=0 failed=0
is() { if [[ $2 == "$3" ]]; then passed=$((passed + 1)); echo "  ok    $1"; else failed=$((failed + 1)); echo "  FAIL  $1: expected $3 | got ${2:0:300}"; fi; }
user='pre_src_compile() { echo user; }; post_src_compile() { echo user; }'
ours='source portage/bashrc' other='source tests/hooker.sh' hemod='source hemod/portage/bashrc'
run() { # BASHRC HOOK: what the hook does in the first, second and fifth phase
	local n; echo "$1" > "$W/bashrc"; : > "$W/functions"
	for n in 1 2 3 4 5; do
		[[ $n == [34] ]] || echo -n "$n: "
		bash -c 'register_die_hook() { :; }; source "$1/functions"; source "$1/bashrc"; declare -f > "$1/functions"
			[[ $3 != [34] ]] || exit; alloy_start() { echo ours; }; lockjaw_start() { :; }; lockjaw_stop() { :; }; alloy_report() { echo ours; }
			hemod_setup() { echo hemod; }; hemod_cleanup() { echo hemod; }
			ulimit -s 1024; FUNCNEST=50; "$2"' _ "$W" "$2" "$n" 2>&1 | sed 's/other tool: .*/other/' | sort | uniq -c | awk '{ printf "%s%s ", $2, (($1 > 1 && $2 != "other") ? "(" $1 ")" : "") }'
	done
}
for h in pre_src_compile post_src_compile; do
	is "$h: alone" "$(run "$ours" $h)" "1: ours 2: ours 5: ours "
	is "$h: with the user's own" "$(run "$user; $ours" $h)" "1: ours user 2: ours user 5: ours user "
	is "$h: before another tool" "$(run "$ours; $other" $h)" "1: other ours 2: other ours 5: other ours "
	is "$h: after another tool" "$(run "$other; $ours" $h)" "1: other ours 2: other ours 5: other ours "
	is "$h: with the user's own, before another tool" "$(run "$user; $ours; $other" $h)" "1: other ours user 2: other ours user 5: other ours user "
	is "$h: with the user's own, after another tool" "$(run "$user; $other; $ours" $h)" "1: other ours user 2: other ours user 5: other ours user "
	is "$h: before the real hemod" "$(run "$ours; $hemod" $h)" "1: hemod ours 2: hemod ours 5: hemod ours "
	is "$h: with the user's own, before the real hemod" "$(run "$user; $ours; $hemod" $h)" "1: hemod ours user 2: hemod ours user 5: hemod ours user "
	is "$h: a package replaces the hook in each phase" "$(run "$ours; $other; $h() { echo package; }" $h)" "1: package 2: package 5: package "
done
echo "hooks.sh: $passed passed, $failed failed"; [[ $failed == 0 ]]
