# Shared by the scripts that build real packages. Everything happens in a scratch directory,
# as a normal user. Nothing is installed, and /etc/portage is only read.
ROOT=$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)
BIN=$ROOT/build

# package_config EBUILD: copies this system's Portage configuration to $W/config, and makes
# one env file per way of building: "plain" is Clang alone, "alloy" adds unity groups.
package_config() {
	E=$1 PF=$(basename "$1" .ebuild) CAT=$(basename "$(dirname "$(dirname "$1")")")
	C=$W/config; mkdir -p "$C/etc"; cp -rL /etc/portage "$C/etc/portage" 2>/dev/null
	rm -rf "$C/etc/portage/make.profile" "$C/etc/portage/bashrc"; ln -s "$(readlink -f /etc/portage/make.profile)" "$C/etc/portage/make.profile"
	mkdir -p "$C/etc/portage/env"; echo "source '$ROOT/portage/bashrc'" > "$C/etc/portage/bashrc"
	[[ ! $MARCH ]] || grep -rlZ -e '-march=native' "$C/etc/portage" | xargs -0r sed -i "s/-march=native/-march=$MARCH/g"
	printf 'CC="clang"\nCXX="clang++"\nHEMOD_ENABLE=""\n' > "$C/etc/portage/env/plain-test.conf"
	# "wrapper" has alloy's compiler, but no groups: the same build in every other way.
	printf 'CC="clang"\nCXX="%s"\nHEMOD_ENABLE=""\n' "$BIN/alloycc++" | tee "$C/etc/portage/env/wrapper-test.conf" > "$C/etc/portage/env/alloy-test.conf"
	printf 'ALLOY_ENABLE="yes"\nALLOY="%s"\nALLOY_ALLOWLIST="%s"\nALLOY_VERIFIED="%s"\n' "$BIN/alloy" "$C/allow" "$C/verified" >> "$C/etc/portage/env/alloy-test.conf"
	echo "$CAT/$PF" > "$C/allow"; mkdir -p "$C/verified/$CAT"
	PE=$C/etc/portage/package.env/zz-oxide-test
	[[ -d ${PE%/*} ]] || { mv "${PE%/*}" "$C/pe" 2>/dev/null; mkdir -p "${PE%/*}"; [[ ! -f $C/pe ]] || mv "$C/pe" "${PE%/*}/system"; }
	B=$W/tmp/portage/$CAT/$PF
}
# with VARIANT PHASES...
with() {
	echo "=$CAT/$PF $1-test.conf" > "$PE"; shift
	PORTAGE_CONFIGROOT=$C PORTAGE_TMPDIR=$W/tmp PORTAGE_USERNAME=$(id -un) PORTAGE_GRPNAME=$(id -gn) MAKEOPTS=-j${JOBS:-$(nproc)} CCACHE_DISABLE=1 SOURCE_DATE_EPOCH=1767225600 \
	FEATURES="-ccache -distcc -icecream -buildpkg -userpriv -usersandbox -network-sandbox -ipc-sandbox -pid-sandbox -userfetch -xattr -test -merge-sync" ebuild "$E" "$@"
}
