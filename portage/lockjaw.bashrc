# lockjaw: hooks for Portage's bashrc. All packages that are being compiled share one pool
# of job slots, and no more jobs start than there is memory for.
#
# Set LOCKJAW_ENABLE="yes" for a package, or in make.conf for all. The number of jobs is
# the one in MAKEOPTS. GNU Make 4.4, Ninja 1.13 and Cargo take their slots from the pool.
# Other build tools still see the number of jobs, and use that as before.

lockjaw_start() {
	[[ ${LOCKJAW_ENABLE} == yes && -d ${T} ]] || return 0
	lockjaw_stop
	if [[ ${MAKEFLAGS} == *--jobserver-auth=* ]]; then
		einfo "lockjaw: off, because MAKEFLAGS already names a pool of job slots"
		return 0
	fi
	local jobs out expect args=() phase=${BASHPID} # not the same inside $( )
	jobs=$(sed -nE 's/.*(^|[[:space:]])(-j|--jobs[= ])[[:space:]]*([0-9]+).*/\3/p' <<< "${MAKEOPTS}")
	# Without a number, or with 1, there is nothing to share.
	[[ ${jobs:-0} -gt 1 ]] || return 0
	expect=$(sed -n 1p "${LOCKJAW_HISTORY:-/var/cache/lockjaw}/${CATEGORY}/${PN}" 2>/dev/null)
	[[ ! ${expect} =~ ^[0-9]+$ ]] || args+=(--expect "${expect}")
	[[ ${EUID} != 0 ]] || args+=(--owner "$(id -u "${PORTAGE_USERNAME:-portage}"):$(id -g "${PORTAGE_USERNAME:-portage}")")
	if ! out=$("${LOCKJAW:-lockjaw}" join --dir "${LOCKJAW_SHM_ROOT:-/dev/shm}/lockjaw" --jobs "${jobs}" --watch ${phase} --report "${T}/lockjaw.report" "${args[@]}" 2>&1); then
		ewarn "lockjaw: building without it: ${out}"
		return 0
	fi
	_LOCKJAW_PID=${out%% *} _LOCKJAW_MAKEOPTS=${MAKEOPTS} _LOCKJAW_NINJAOPTS=${NINJAOPTS-unset} _LOCKJAW_MAKEFLAGS=${MAKEFLAGS-unset}
	# make and ninja ignore the pool if they get -j on their command line. In MAKEFLAGS both
	# may stand together, as make itself does it. Other tools find the number there.
	MAKEOPTS=$(_lockjaw_without_jobs "${MAKEOPTS}")
	[[ ! ${NINJAOPTS+set} ]] || NINJAOPTS=$(_lockjaw_without_jobs "${NINJAOPTS}")
	export MAKEFLAGS="${MAKEFLAGS} -j${jobs} --jobserver-auth=fifo:${out#* }"
}

_lockjaw_without_jobs() {
	sed -E 's/(^|[[:space:]])(-j|--jobs[= ]?)[[:space:]]*[0-9]*//g; s/^[[:space:]]+//' <<< "$1"
}

lockjaw_stop() {
	[[ ${_LOCKJAW_PID} ]] || return 0
	"${LOCKJAW:-lockjaw}" leave "${_LOCKJAW_PID}"
	MAKEOPTS=${_LOCKJAW_MAKEOPTS}
	if [[ ${_LOCKJAW_NINJAOPTS} == unset ]]; then unset NINJAOPTS; else NINJAOPTS=${_LOCKJAW_NINJAOPTS}; fi
	if [[ ${_LOCKJAW_MAKEFLAGS} == unset ]]; then unset MAKEFLAGS; else export MAKEFLAGS=${_LOCKJAW_MAKEFLAGS}; fi
	unset _LOCKJAW_PID _LOCKJAW_MAKEOPTS _LOCKJAW_NINJAOPTS _LOCKJAW_MAKEFLAGS
	[[ ! -s ${T}/lockjaw.report ]] || einfo "lockjaw: $(sed -n 2p "${T}/lockjaw.report")"
	return 0
}

# Keeps what one job of this package needed, for its next build. Runs as root, just before
# the package is installed, because src_compile can't write outside of its own directory.
lockjaw_remember() {
	local need file=${LOCKJAW_HISTORY:-/var/cache/lockjaw}/${CATEGORY}/${PN}
	[[ ${LOCKJAW_ENABLE} == yes && -s ${T}/lockjaw.report ]] || return 0
	need=$(sed -n 1p "${T}/lockjaw.report")
	[[ ${need} =~ ^[0-9]+$ ]] || return 0
	mkdir -p "${file%/*}" && echo "${need}" > "${file}.new" && mv -f "${file}.new" "${file}" || ewarn "lockjaw: can't write ${file}"
	return 0
}
