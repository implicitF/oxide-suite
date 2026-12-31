#!/bin/bash
# Makes the disk image of a Gentoo system for tests/vm.sh, from this system's binary
# packages (FEATURES=buildpkg) and a copy of its Portage configuration. Runs as a
# normal user: it is root only inside a private user namespace, with no rights on
# the real system.
#
#     build.sh DIR
#
# DIR/base.img will have what the packages in inside.sh need to be built, their sources, the
# ebuild repository and hemod, but not hemod's configuration. DIR/root is only there to
# make the image again faster. DIR has to be on a real disk with about 15 GB free.
set -e
ROOT=$(cd "$(dirname "$0")/../.." && pwd)
if [[ $1 != --inside ]]; then
	[[ $EUID != 0 && $# == 1 ]] || { echo "usage (as a normal user): build.sh DIR"; exit 1; }
	case $ROOT/ in /tmp/* | /var/tmp/*) echo "build.sh: hemod itself can't be in /tmp or /var/tmp, because they are hidden while this runs"; exit 1 ;; esac
	mkdir -p "$1"; D=$(readlink -f "$1")
	[[ -e $D/.hemod-vm || -z $(ls -A "$D") ]] || { echo "$D has other files. Use a new directory, because this one deletes and replaces some."; exit 1; }
	touch "$D/.hemod-vm"
	eval "$(grep '^WIDGETS=' "$ROOT/tests/vm/inside.sh")"; set -- "=$WIDGETS" "=$SOLID" "=$ABSEIL" "=$OTHER"
	"$ROOT/tests/vm/packages.py" "$@" > "$D/packages"
	pkgdir=$(portageq envvar PKGDIR)
	while IFS= read -r p; do # can't be merged without its binary package
		c=${p#=}; n=${c#*/}; compgen -G "$pkgdir/${c%/*}/*/$n-[0-9]*.gpkg.tar" > /dev/null || compgen -G "$pkgdir/$c.*" > /dev/null || { echo "left out, no binary package: $c" >&2; continue; }
		echo "$p"
	done < "$D/packages" > "$D/packages.use"
	# The sources of the packages to test, from this system's DISTDIR.
	rm -rf "$D/sources"; mkdir "$D/sources"
	python3 - "$D/sources" "$@" <<'P'
import os, shutil, sys, portage
db, dirs = portage.portdb, [portage.settings["DISTDIR"], *portage.settings.get("PORTAGE_RO_DISTDIRS", "").split()]
for name in sys.argv[2:]:
    for f in db.getFetchMap(name.lstrip("=")):
        src = next((p for d in dirs if os.path.exists(p := os.path.join(d, f))), None)
        if not src:
            sys.exit(f"{f} for {name} isn't in {' or '.join(dirs)}. Get it with: ebuild FILE.ebuild fetch")
        shutil.copy(src, sys.argv[1])
P
	# The system is only merged again if something that it comes from has changed.
	# stat and find may fail: a package has only one of the two names, and some files are private.
	{ while IFS= read -r p; do c=${p#=}; echo "package $c"; stat -c '%n %Y %s' "$pkgdir/${c%/*}"/*/"${c#*/}"-[0-9]*.gpkg.tar "$pkgdir/$c".* 2>/dev/null || :; done < "$D/packages.use"
	  echo "profile $(readlink -f /etc/portage/make.profile)"
	  find -L /etc/portage -type f -not -path '*/gnupg/*' -exec sha256sum {} + 2>/dev/null | sort -k2 || :
	  for r in $(portageq get_repos /); do echo "repository $r"; find -L "$(portageq get_repo_path / "$r")" -name .git -prune -o -type f -printf '%p %T@ %s\n' 2>/dev/null | sort || :; done; echo end; } > "$D/state"
	[[ $(tail -1 "$D/state") == end ]] && grep -q ' /etc/portage/make.conf' "$D/state" || { echo "$D/state isn't complete"; exit 1; }
	exec unshare --map-root-user --map-auto -m -p -f --kill-child --mount-proc "$(readlink -f "$0")" --inside "$D"
fi
D=$2 R=$2/root
for d in /var/tmp/*/ /var/cache/edb /var/log /tmp; do [[ $D/ == "${d%/}"/* ]] || mount -t tmpfs -o mode=1777 tmpfs "$d"; done
chmod 755 /var/log
if ! cmp -s "$D/state" "$D/merged"; then
rm -f "$D/merged"; rm -rf --one-file-system "$R"; mkdir -p "$R"
echo "merging $(wc -l < "$D/packages.use") packages"
for l in bin sbin lib lib64 usr/sbin; do # the profile insists on the merged layout
	[[ ! -L /$l ]] || { mkdir -p "$R/usr/$(basename "$(readlink -f "/$l")")"; ln -s "$(readlink "/$l")" "$R/$l"; }
done
# Configuration first, because packages look at the profile while they are merged.
mkdir -p "$R/etc/portage" "$R/var/db/repos"
tar -C /etc/portage -ch --exclude=./gnupg --exclude=./make.profile . | tar -C "$R/etc/portage" -x --no-same-owner # not the keys that sign packages
ln -s "$(readlink -f /etc/portage/make.profile)" "$R/etc/portage/make.profile"
xargs -a "$D/packages.use" env FEATURES="-buildpkg -ccache -news -merge-wait parallel-install -pid-sandbox -network-sandbox -ipc-sandbox" \
	emerge --root="$R" --nodeps --oneshot --usepkgonly --binpkg-respect-use=n --jobs=24 --load-average=40 --color=n --quiet=y > "$D/merge.log" 2>&1 < /dev/null || { tail -40 "$D/merge.log"; exit 1; }
for r in $(portageq get_repos /); do cp -r --no-preserve=ownership "$(portageq get_repo_path / "$r")" "$R/var/db/repos/$r"; done
echo "merged: $(ls -d "$R"/var/db/pkg/*/*/ | wc -l) packages, $(du -sh "$R" | cut -f1)"
cp "$D/state" "$D/merged"
fi
exec "$ROOT/tests/vm/image.sh" "$D" "$ROOT/tests/vm/inside.sh"
