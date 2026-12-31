# alloy: hooks for Portage's bashrc. A package that was checked compiles its C++ files in
# groups. Needs CXX="alloycc++" and ALLOY_ENABLE="yes" for the package, a line with
# CATEGORY/PACKAGE-VERSION in the allowlist, and a record that still fits.

alloy_start() {
	unset ALLOY_DIR
	[[ ${ALLOY_ENABLE} == yes && -d ${T} ]] || return 0
	local list=${ALLOY_ALLOWLIST:-/etc/portage/alloy.allow} records=${ALLOY_VERIFIED:-/etc/portage/alloy.verified} out
	rm -rf -- "${T}/alloy"
	if ! grep -qsxF -- "${CATEGORY}/${PF}" "${list}"; then
		einfo "alloy: no groups, because ${CATEGORY}/${PF} isn't in ${list}"
	elif out=$("${ALLOY:-alloy}" plan --work "${WORKDIR}" --record "${records}/${CATEGORY}/${PF}.txt" --to "${T}/alloy" 2>&1); then
		# It stays until the build directory is cleaned. A file that is compiled again in a
		# later phase needs it, or its object would miss the code of the others.
		export ALLOY_DIR=${T}/alloy
		einfo "alloy: ${out}"
	else
		rm -rf -- "${T}/alloy"
		ewarn "alloy: building ${CATEGORY}/${PF} without groups. ${out#alloy: }"
	fi
	return 0
}

alloy_report() {
	[[ ${ALLOY_DIR} && -s ${ALLOY_DIR}/singly ]] || return 0
	ewarn "alloy: $(wc -l < "${ALLOY_DIR}/singly") groups were compiled file by file. The first: $(head -n 1 "${ALLOY_DIR}/singly")"
}
