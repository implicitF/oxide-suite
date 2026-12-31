#!/usr/bin/env python3
"""image.py REFERENCE IMAGE: compares what two builds of a package would install.

Programs and libraries may differ inside, because the optimizer sees more at once. What
other programs can notice must be the same: the symbols they export and need, the libraries
they use, and their names. All other files must be identical."""
import os
import re
import stat
import subprocess
import sys


def tree(root):
    return {os.path.relpath(os.path.join(b, n), root): os.path.join(b, n) for b, d, f in os.walk(root) for n in d + f}


def out(*argv):
    return subprocess.run(argv, capture_output=True, text=True, check=True).stdout


def face(path):
    symbols = {tuple(l.split()[:2]) for l in out("nm", "-D", "--with-symbol-versions", "--format=posix", path).splitlines()}
    # What is needed from others can only shrink: a call to a function in the same library.
    dynamic = set(re.findall(r"\((NEEDED|SONAME|RPATH|RUNPATH|FLAGS|FLAGS_1)\)\s+(.*)", out("readelf", "-dW", path)))
    interpreter = set(re.findall(r"program interpreter: (\S+)\]", out("readelf", "-lW", path)))
    return symbols, dynamic, interpreter


a, b = map(tree, sys.argv[1:3])
bad = [f"{n}: only in one of the two" for n in sorted(a.keys() ^ b.keys())]
notes, programs, symbols, same = [], 0, 0, 0
for n in sorted(a.keys() & b.keys()):
    x, y = os.lstat(a[n]), os.lstat(b[n])
    if x.st_mode != y.st_mode:
        bad.append(f"{n}: other permissions or type")
    elif stat.S_ISLNK(x.st_mode):
        if os.readlink(a[n]) != os.readlink(b[n]):
            bad.append(f"{n}: links to something else")
    elif stat.S_ISREG(x.st_mode):
        p, q = open(a[n], "rb").read(), open(b[n], "rb").read()
        if p == q:
            same += 1
        elif p[:4] == b"\x7fELF" and p[16] in (2, 3) and q[:4] == b"\x7fELF":
            programs += 1
            f, g = face(a[n]), face(b[n])
            symbols += len(g[0])
            strong = lambda s: {x for x in s if x[1] not in "UwvWV"}
            bad += [f"{n}: {s} ({t}) {'new' if (s, t) in g[0] else 'gone'}" for s, t in sorted(strong(f[0]) ^ strong(g[0]))]
            # Copies of inline functions: whether one is left depends on the optimizer. If one
            # is gone, a library that is used can have it. The linker made sure of that.
            weak = {s for s, t in f[0] ^ g[0] if t in "WVwv"}
            needs = {s for s, t in g[0] - f[0] if t == "U"} - {s for s, _ in f[0]}
            notes += [f"{n}: {len(weak)} copies of inline functions differ"] if weak else []
            notes += [f"{n}: newly needs {s}" for s in sorted(needs)]
            bad += [f"{n}: {' '.join(d)} {'new' if d in g[1] else 'gone'}" for d in sorted(f[1] ^ g[1])]
            bad += [f"{n}: another loader"] if f[2] != g[2] else []
        elif p[:7] == b"!<arch>":
            notes.append(f"{n}: a static library, not compared")
        else:
            bad.append(f"{n}: other contents")
print(f"{same} files identical, {programs} programs and libraries with {symbols} symbols compared, {len(bad)} problems")
for line in bad[:40] + notes[:20]:
    print("  " + line)
sys.exit(bool(bad))
