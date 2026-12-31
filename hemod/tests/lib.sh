# Shared by the test scripts.
ROOT=$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)
# The programs to test. HEMOD_SHIM=c and HEMOD_PLANNER=blood take the earlier versions, one
# or both, to compare them with the ones in Rust.
case ${HEMOD_SHIM:-rust} in rust) BIN=$ROOT/rust/build ;; c) BIN=$ROOT/shim-c/build ;; *) echo "HEMOD_SHIM is rust or c"; exit 1 ;; esac
case ${HEMOD_PLANNER:-rust} in rust) PLAN=$ROOT/rust/build/hemod-plan ;; blood) PLAN=$ROOT/planner-blood/build/hemod-plan ;; *) echo "HEMOD_PLANNER is rust or blood"; exit 1 ;; esac
build_hemod() { make -s -C "${BIN%/build}" && make -s -C "${PLAN%/build/*}"; }
passed=0 failed=0
ok() { passed=$((passed + 1)); printf '  ok    %s\n' "$1"; }
bad() { failed=$((failed + 1)); printf '  FAIL  %s\n' "$1"; [[ -z ${2-} ]] || printf '        %s\n' "$2"; }
is() { if [[ $2 == "$3" ]]; then ok "$1"; else bad "$1" "expected: $3 | got: $2"; fi; }
has() { if [[ $2 == *"$3"* ]]; then ok "$1"; else bad "$1" "expected to find: $3 | in: ${2:0:400}"; fi; }
yes() { local n=$1; shift; if "$@"; then ok "$n"; else bad "$n" "failed: $*"; fi; }
no() { local n=$1; shift; if "$@"; then bad "$n" "should have failed: $*"; else ok "$n"; fi; }
finish() { printf '%s: %d passed, %d failed\n' "$(basename "$0")" "$passed" "$failed"; [[ $failed == 0 ]]; }

# save_deps TREE: notes in $W/deps what every compile of a finished build read.
# TREE is where the build that was made in $B is now.
save_deps() {
	local d
	while IFS= read -r d; do echo "build-dir $B${d#"$1"}"; (cd "$d" && ninja -t deps); done < <(find "$1/work" -name build.ninja -type f -printf '%h\n') > "$W/deps"
}
# write_record FILE BUILT: plans the configured build in $B, and writes the lock of its
# record. BUILT is where the finished one is that save_deps looked at. If no compile gets a
# PCH, there is none. What went wrong is in $W/draft/log.
write_record() {
	local args=() d rc
	# The finished build was moved, so a link to its old place would now lead to the new one.
	while IFS= read -r d; do ln -sfn "$2${d#*$'\t'}" "${d%%$'\t'*}"; done < <([[ $2 == "$B" ]] || find "$2/work" -type l -lname "$B/*" -printf '%p\t%l\n' | awk -F'\t' -v n=${#B} '{ print $1 "\t" substr($2, n + 1) }')
	while IFS= read -r d; do args+=(--build-dir "$d"); done < <(find "$B/work" -name build.ninja -type f -printf '%h\n')
	rm -rf "$W/draft"; mkdir -p "${1%/*}" "$W/draft/pch" "$W/draft/headers"
	((${#args[@]} == 0)) || "$PLAN" --dir "$W/draft/pch" --headers "$W/draft/headers" --work "$B/work" "${args[@]}" -j "${JOBS:-8}" --deps "$W/deps" --built "$2/work" --write-record "$1" > "$W/draft/log" 2>&1
	rc=$?; rm -rf "$W/draft/pch"; return $rc
}

# Makes a Portage configuration in $C and an overlay with small test packages in
# $O, both under $W: "on" uses hemod, "off" doesn't, "own" has a package file
# that replaces hemod's cleanup, and "nin" builds with Ninja, so it gets a PCH.
scratch_portage() {
C=$W/config; O=$W/overlay
mkdir -p "$C"/etc/portage/{env,package.env,repos.conf} "$O"/{metadata,profiles,test-hemod/{on,off,own,nin}}
ln -s "$(readlink -f /etc/portage/make.profile)" "$C/etc/portage/make.profile"
printf 'masters = gentoo\nthin-manifests = true\n' > "$O/metadata/layout.conf"; echo hemodtest > "$O/profiles/repo_name"; echo test-hemod > "$O/profiles/categories"
printf '[DEFAULT]\nmain-repo = gentoo\n[gentoo]\nlocation = %s\nauto-sync = no\n[hemodtest]\nlocation = %s\nauto-sync = no\n' "$(portageq get_repo_path / gentoo)" "$O" > "$C/etc/portage/repos.conf/r.conf"
{ # a user's bashrc that already has hooks
	echo 'pre_src_configure() { echo "user pre configure"; }; post_src_compile() { echo "user post compile"; }'
	echo "source '$ROOT/portage/bashrc'"
} > "$C/etc/portage/bashrc"
mkdir -p "$C/etc/portage/env/test-hemod"; echo 'post_src_compile() { echo "replaced"; }' > "$C/etc/portage/env/test-hemod/own"
# A planner that can be slow, fail, damage its PCH, or not be there.
cat > "$W/planner" <<P
#!/bin/bash
case \$HEMODTEST in *slowplan*) sleep 1 ;; *badplan*) echo "hemod-plan: on purpose"; exit 1 ;; esac
"$PLAN" "\$@"; rc=\$?
[[ \$HEMODTEST != *badpch* ]] || for p in "\$2"/*.pch; do head -c 5000 "\$p" > "\$p.x"; mv -f "\$p.x" "\$p"; done
exit \$rc
P
chmod 755 "$W/planner"
sed "s#=\"hemocc#=\"$BIN/hemocc#; s#=\"hemod-plan#=\"$W/planner#; s#^\(HEMOD_ALLOWLIST\)=.*#\1=\"$C/allow\"#; s#^\(HEMOD_VERIFIED\)=.*#\1=\"$C/verified\"#" "$ROOT/portage/env/hemod.conf" > "$C/etc/portage/env/hemod.conf"
printf '=test-hemod/%s hemod.conf\n' on-1 own-1 nin-1 nin-2 > "$C/etc/portage/package.env/hemod"
printf 'test-hemod/%s-1\n' on own nin > "$C/allow" # not nin-2
cat > "$O/test-hemod/on/on-1.ebuild" <<'B'
EAPI=8
DESCRIPTION="hemod test"
HOMEPAGE="https://example.org"
LICENSE="MIT"
SLOT="0"
KEYWORDS="amd64"
S=${WORKDIR}
inherit toolchain-funcs
src_configure() { tc-is-clang && echo "type=clang" || echo "type=other"; $(tc-getCXX) --version || die "compiler doesn't run"; }
src_compile() {
	echo "uid=${EUID} dir=[${HEMOD_DIR}] target=[$(readlink "${T}/hemod")]"
	readlink "${T}/hemod" > "${T}/target"; echo ${BASHPID} > "${T}/pid"; touch "${T}/started"
	echo 'int f() { return 1; }' > a.cpp; $(tc-getCXX) -c a.cpp -o a.o || die
	case ${HEMODTEST} in
		die) die "on purpose" ;;
		selfkill) kill -KILL ${BASHPID} ;;
		subshell) ( die "on purpose" ) ;;
		emake) printf 'all:\n\tfalse\n' > Makefile; emake ;;
		wait) for i in {1..300}; do [[ -e ${T}/go ]] && break; sleep 0.1; done ;;
	esac
}
src_install() {
	echo "install dir=[${HEMOD_DIR}] headers=$([[ -d ${T}/hemod-headers ]] && echo yes)"
	$(tc-getCXX) -c a.cpp -o b.o || die; insinto /usr/share/hemodtest; doins a.o
}
B
cp "$O/test-hemod/on/on-1.ebuild" "$O/test-hemod/off/off-1.ebuild"; cp "$O/test-hemod/on/on-1.ebuild" "$O/test-hemod/own/own-1.ebuild"
cat > "$O/test-hemod/nin/nin-1.ebuild" <<'B'
EAPI=8
DESCRIPTION="hemod test"
HOMEPAGE="https://example.org"
LICENSE="MIT"
SLOT="0"
KEYWORDS="amd64"
S=${WORKDIR}
inherit toolchain-funcs
src_configure() {
	local f; mkdir b || die
	printf 'rule cxx\n  command = %s -O2 -MD -MF $out.d -c $in -o $out\n  depfile = $out.d\n  deps = gcc\n' "$(tc-getCXX)" > b/build.ninja || die
	for f in a b c d e f; do
		printf '#include <vector>\n#include <string>\nint %s(std::vector<int> &v) { return v[2]; }\n' ${f} > ${f}.cpp || die
		echo "build ${f}.o: cxx ../${f}.cpp" >> b/build.ninja || die
	done
	[[ ${HEMODTEST} != *patched* ]] || echo "int more;" >> a.cpp || die # as if by a user's patch
}
src_compile() {
	echo "children=[$(jobs -p)]"; readlink "${T}/hemod" > "${T}/target"; touch "${T}/started"
	[[ ${HEMODTEST} != *early* ]] || die "on purpose"
	ninja -C b || die
	echo "after: $(cd "${T}/hemod/" 2>/dev/null && ls | sed 's/^[0-9a-f]*[.]/KEY./' | tr '\n' ' ')"
}
src_install() {
	insinto /usr/share/hemodtest; doins b/*.o; ninja -C b
}
B
cp "$O/test-hemod/nin/nin-1.ebuild" "$O/test-hemod/nin/nin-2.ebuild"
# Its record, made in a directory that no test uses.
local B=$W/record/portage/test-hemod/nin-1; mkdir -p "$W/record"
PORTAGE_CONFIGROOT=$C PORTAGE_TMPDIR=$W/record PORTAGE_USERNAME=$(id -un) PORTAGE_GRPNAME=$(id -gn) FEATURES="-ccache -userpriv -usersandbox -network-sandbox -ipc-sandbox -pid-sandbox -userfetch -xattr" \
	ebuild "$O/test-hemod/nin/nin-1.ebuild" clean configure > "$W/record/log" 2>&1 && ninja -C "$B/work/b" >> "$W/record/log" 2>&1 && save_deps "$B" &&
	write_record "$C/verified/test-hemod/nin-1.txt" "$B" || { echo "no record for the tests:"; tail -20 "$W/record/log" "$W/draft/log"; exit 1; }
}

# Makes a copy of this system's Portage configuration in $W/config, for building
# the ebuild $E with hemod ("hemod") or with Clang alone ("clang").
package_config() {
PF=$(basename "$E" .ebuild) CAT=$(basename "$(dirname "$(dirname "$E")")")

C=$W/config; mkdir -p "$C/etc"; cp -rL /etc/portage "$C/etc/portage" 2>/dev/null
rm -rf "$C/etc/portage/make.profile"; ln -s "$(readlink -f /etc/portage/make.profile)" "$C/etc/portage/make.profile"
# With MARCH=skylake, for example, builds as if this system named its processor.
[[ ! $MARCH ]] || grep -rlZ -e '-march=native' "$C/etc/portage" | xargs -0r sed -i "s/-march=native/-march=$MARCH/g"
mkdir -p "$C/etc/portage/env"; echo "source '$ROOT/portage/bashrc'" >> "$C/etc/portage/bashrc"
sed "s#=\"hemocc#=\"$BIN/hemocc#; s#=\"hemod-plan#=\"$PLAN#; s#^\(HEMOD_ALLOWLIST\)=.*#\1=\"$C/allow\"#; s#^\(HEMOD_VERIFIED\)=.*#\1=\"$C/verified\"#" "$ROOT/portage/env/hemod.conf" > "$C/etc/portage/env/hemod-test.conf"
# Not just the compiler: this system's own settings may have hemod on for the package.
printf 'CC="clang"\nCXX="clang++"\nHEMOD_ENABLE=""\n' > "$C/etc/portage/env/clang-test.conf"
echo "$CAT/$PF" > "$C/allow"
if [[ -d $C/etc/portage/package.env ]]; then PE=$C/etc/portage/package.env/zz-hemod-test; else PE=$C/etc/portage/package.env; fi

[[ -f $PE ]] && cp "$PE" "$C/package.env.orig"
SHM=$W/shm; ln -sT "$(mktemp -d /dev/shm/hemodtest-XXXXXX)" "$SHM"
}
# hemod_ran LOG: whether its hooks said anything in a build. Portage colours the star.
hemod_ran() { grep -qE '^ [^ ]*\*[^ ]* hemod: ' "$1"; }

# with VARIANT PHASES...: run the ebuild as a normal user. Both variants build in
# the same path, because it can end up in the files.
with() {
	local variant=$1; shift
	# Only this variant's line. Portage would apply those of earlier variants, too.
	rm -f "$PE"; [[ ! -f $C/package.env.orig ]] || cp "$C/package.env.orig" "$PE"
	echo "=$CAT/$PF $variant-test.conf" >> "$PE"
	PORTAGE_CONFIGROOT=$C PORTAGE_TMPDIR=$W/tmp PORTAGE_USERNAME=$(id -un) PORTAGE_GRPNAME=$(id -gn) MAKEOPTS=-j$JOBS NINJAOPTS=-j$JOBS CCACHE_DISABLE=1 HEMOD_SHM_ROOT=$(readlink "$SHM") \
	FEATURES="-ccache -distcc -distcc-pump -icecream -buildpkg -userpriv -usersandbox -network-sandbox -ipc-sandbox -pid-sandbox -userfetch -xattr -test" ebuild "$E" "$@"
}
