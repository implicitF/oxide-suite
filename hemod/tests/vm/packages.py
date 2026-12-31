#!/usr/bin/env python3
"""Lists the installed packages that a small Gentoo system needs to build the given ones.

    packages.py =CATEGORY/PACKAGE-VERSION...

That is the profile's system set, what the given packages need to be built, and everything
those need to run. Prints one =CATEGORY/PACKAGE-VERSION per line. The packages themselves
aren't in it, unless another one needs them.
"""
import sys
import portage
from portage.dep import Atom, use_reduce

vdb = portage.db[portage.root]["vartree"].dbapi
settings = portage.config(clone=portage.settings)

def atoms(cpv, kinds):
    values = vdb.aux_get(cpv, [*kinds, "USE", "EAPI"])
    use, eapi = values[-2].split(), values[-1]
    for text in values[:-2]:
        # Every installed package of an any-of group will do no harm.
        for a in use_reduce(text, uselist=use, eapi=eapi, flat=True, token_class=Atom, is_valid_flag=lambda f: True):
            if isinstance(a, Atom) and not a.blocker:
                yield a

def installed(atom):
    found = vdb.match(atom)
    if found or not atom.cp.startswith("virtual/"):
        return found
    return []

todo, seen = [], set()
for a in settings.packages:
    todo += installed(Atom(a.lstrip("*")))
for extra in ("llvm-core/clang", "dev-util/ccache", "app-portage/gentoolkit"):
    todo += installed(Atom(extra))
for name in sys.argv[1:]: # may not be installed here itself, or in another version
    cpv = name.lstrip("=")
    settings.setcpv(cpv, mydb=portage.portdb)
    for text in portage.portdb.aux_get(cpv, ["DEPEND", "BDEPEND", "RDEPEND", "PDEPEND", "IDEPEND"]):
        for a in use_reduce(text, uselist=settings["PORTAGE_USE"].split(), eapi=settings["EAPI"], flat=True, token_class=Atom, is_valid_flag=lambda f: True):
            if isinstance(a, Atom) and not a.blocker:
                todo += installed(a)
while todo:
    cpv = todo.pop()
    if cpv in seen:
        continue
    seen.add(cpv)
    for a in atoms(cpv, ["RDEPEND", "PDEPEND", "IDEPEND"]):
        todo += installed(a)
print("\n".join(sorted("=" + c for c in seen)))
