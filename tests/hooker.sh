# A stand-in for another tool that adds its hooks to those that are there, as hemod does.
_other_hook() {
	local name=$1 function=$2 old
	old=$(declare -f "${name}")
	if [[ -z ${old} ]]; then
		eval "${name}() { : other-hook; ${function}; }"
	elif [[ ${old} != *": other-hook;"* ]]; then
		eval "_other_user_${old}"
		if [[ ${name} == pre_* ]]; then
			eval "${name}() { : other-hook; _other_user_${name}; ${function}; }"
		else
			eval "${name}() { : other-hook; ${function}; _other_user_${name}; }"
		fi
	fi
}
other_before() { echo "other tool: before"; }
other_after() { echo "other tool: after"; }
_other_hook pre_src_compile other_before
_other_hook post_src_compile other_after
