#!/bin/bash
# Copies another computer's system over ssh, so that this one can make records for it with
# record.sh. Only reads there. Runs as a normal user.
#
#     copy.sh HOST ROOT        run it again after each update of the other computer
#
# Takes what a build reads: programs, libraries, headers, Portage's settings, the list of
# installed packages and the package repositories. Leaves out home directories, firmware,
# kernels, documentation, and everything in /etc that isn't named below. If HOST logs in
# as root, set AS to a normal user there. That user does the reading, so that files which
# only root may read, such as passwords and keys, are never copied.
HOST=$1 R=$2
[[ $EUID != 0 && $HOST && $HOST != -* && $R ]] || { echo "usage (as a normal user): copy.sh HOST ROOT"; exit 1; }
[[ ! -e $R || -e $R/.hemod-copy || -z $(ls -A "$R") ]] || { echo "$R has other files. Use a new directory, because this one deletes and replaces some."; exit 1; }
who=$(ssh -o BatchMode=yes "$HOST" ${AS:+runuser -u "$AS" --} id -u) || exit 1
[[ $who != 0 ]] || { echo "copy.sh: $HOST logs in as root. Set AS to a normal user there"; exit 1; }
mkdir -p "$R"/{dev,proc,tmp,etc,var/{tmp,cache/distfiles,db}} && touch "$R/.hemod-copy" || exit 1
ETC=(portage clang ssl/certs ssl/openssl.cnf ca-certificates.conf env.d python-exec ld.so.conf ld.so.conf.d ld.so.cache profile profile.env profile.d bash locale.conf locale.gen localtime passwd group nsswitch.conf os-release gentoo-release sandbox.conf sandbox.d xdg xml sgml)
OUT=(/usr/lib/{firmware,modules,debug} /usr/src /usr/share/{doc,man,info,locale,fonts,icons,wallpapers,sounds} /etc/portage/gnupg)
err=$(mktemp) || exit 1; trap 'rm -f "$err"' EXIT
sync() { # prints what differs
	local x=(); for o in "${OUT[@]}"; do x+=(--exclude="$o"); done
	rsync -rlptH --relative --delete --ignore-errors --ignore-missing-args --no-implied-dirs --chmod=Du+rwx,Fu+r --out-format='%o %n' ${AS:+--rsync-path="runuser -u $AS -- rsync"} "$@" "${x[@]}" \
		"$HOST":/{bin,sbin,lib,lib64,lib32,usr} "${ETC[@]/#/:/etc/}" :/var/db/{pkg,repos} "$R/" 2> "$err"
	local rc=$?
	# 23: some files couldn't be read. That is meant to happen, but nothing else. Without
	# --ignore-errors, no old file would be deleted then.
	[[ $rc == 0 ]] || { [[ $rc == 23 ]] && ! grep -vE 'Permission denied \(13\)$|^rsync error: some files|^$' "$err"; }
}
list=$(sync) || { cat "$err"; echo "copy.sh: copying failed"; exit 1; }
closed=$(sed -n 's/.*"\/\(.*\)"\( failed\)\?: Permission denied (13)$/recv \1/p' "$err")
new=$(grep -vxF -e "$closed" <<<"$list" | grep -c .)
echo "$new files and directories copied or removed, $(grep -c . <<<"$closed") left out that only root may read"
# An update that ran in the meantime would leave a mix of two systems.
[[ -z $(sync -n | grep -vxF -e "$closed") ]] || { echo "copy.sh: something changed on $HOST in the meantime. Run this again"; exit 1; }
echo "$(ls -d "$R"/var/db/pkg/*/*/ | wc -l) packages, $(du -sh "$R" | cut -f1)"
